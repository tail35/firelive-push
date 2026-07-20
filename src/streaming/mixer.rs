//! 混音总线：把多路原始 PCM 音频源按各自增益求和成一条总线，再乘主音量输出。
//!
//! 设计要点：
//! - 各源 `grab_packets()` 返回交错 f32 PCM（见 `traits::AudioGrabber`）。
//! - 不同源可能以不同采样率采集（麦克风走设备原生率，系统声音被钳到混音率），
//!   求和前必须统一到混音率 → 这里用纯 Rust 线性插值重采样（避开 ffmpeg 重采样 API 风险）。
//! - 各源音量(0..100)/静音在 UI 侧已存在，经 `AudioGainState` 传入，在此相乘。
//! - 主音量在求和之后乘，控制整条混音输出的总响度（嵌套乘法，见 README 设计稿）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::streaming::traits::AudioGrabber;
use bytemuck;

/// 混音增益状态（UI 实时更新，引擎线程读取）。
/// - `per_source`: 源 id -> (音量 0..100, 是否静音)
/// - `master`: 主音量 0..1
#[derive(Default, Clone)]
pub struct AudioGainState {
    pub per_source: HashMap<String, (f32, bool)>,
    pub master: f32,
}

/// 跨线程共享的混音增益状态句柄。
pub type SharedAudioGain = Arc<Mutex<AudioGainState>>;

/// 混音总线：持有混音率/声道与跨次拉取残差，负责把多源 PCM 求和成一条总线。
pub struct MixerBus {
    mix_rate: u32,
    mix_channels: u16,
    /// 跨次拉取保留的不足一帧的样本（保证不丢样本、连续编码）
    residual: Vec<f32>,
}

impl MixerBus {
    pub fn new(mix_rate: u32, mix_channels: u16) -> Self {
        Self {
            mix_rate,
            mix_channels,
            residual: Vec::new(),
        }
    }

    /// 拉取所有活跃源、重采样 + 增益 + 求和，返回整帧对齐的混音 PCM 字节。
    /// 若累积样本不足一帧则返回 `None`（残差保留到下次）。
    pub fn mix_once(
        &mut self,
        sources: &mut [&mut dyn AudioGrabber],
        gains: &AudioGainState,
        frame_samples: usize,
    ) -> Option<Vec<u8>> {
        let mut acc = std::mem::take(&mut self.residual);
        for g in sources.iter_mut() {
            let id = g.source_id().to_string();
            let (vol, muted) = gains
                .per_source
                .get(&id)
                .cloned()
                .unwrap_or((100.0, false));
            if let Ok(pkts) = g.grab_packets() {
                for pkt in &pkts {
                    let samples: &[f32] = bytemuck::cast_slice(&pkt.data);
                    let mixed = self.source_to_mix(samples, g.sample_rate(), g.channels(), vol, muted);
                    for (i, v) in mixed.into_iter().enumerate() {
                        if i < acc.len() {
                            acc[i] += v;
                        } else {
                            acc.push(v);
                        }
                    }
                }
            }
        }
        let step = frame_samples * self.mix_channels as usize;
        if acc.len() < step {
            self.residual = acc;
            return None;
        }
        let encodable = acc.len() - acc.len() % step;
        // 主音量在求和之后施加；clamp 防止多源叠加削波爆音（硬限幅，非软削波）
        let master = gains.master.clamp(0.0, 1.0);
        let out: Vec<f32> = acc[..encodable]
            .iter()
            .map(|s| (s * master).clamp(-1.0, 1.0))
            .collect();
        self.residual = acc[encodable..].to_vec();
        Some(bytemuck::cast_slice(&out).to_vec())
    }

    fn source_to_mix(
        &self,
        samples: &[f32],
        src_rate: u32,
        src_ch: u16,
        vol: f32,
        muted: bool,
    ) -> Vec<f32> {
        let adapted = self.adapt_channels(samples, src_ch);
        let resampled = if src_rate == self.mix_rate {
            adapted
        } else {
            self.resample(&adapted, src_rate)
        };
        let gain = if muted { 0.0 } else { vol / 100.0 };
        resampled.into_iter().map(|s| s * gain).collect()
    }

    /// 把源声道数适配到混音声道数：少→复制，多→下混平均。
    fn adapt_channels(&self, samples: &[f32], src_ch: u16) -> Vec<f32> {
        let sch = src_ch as usize;
        let mch = self.mix_channels as usize;
        if sch == mch || sch == 0 {
            return samples.to_vec();
        }
        let frames = samples.len() / sch;
        let mut out = vec![0f32; frames * mch];
        for i in 0..frames {
            if mch < sch {
                // 下混：平均所有源声道
                for c in 0..mch {
                    let mut sum = 0.0f32;
                    for k in 0..sch {
                        sum += samples[i * sch + k];
                    }
                    out[i * mch + c] = sum / sch as f32;
                }
            } else {
                // 上混：复制最后一个源声道
                for c in 0..mch {
                    let src = if c < sch {
                        samples[i * sch + c]
                    } else {
                        samples[i * sch + (sch - 1)]
                    };
                    out[i * mch + c] = src;
                }
            }
        }
        out
    }

    /// 纯 Rust 线性插值重采样（src_rate -> mix_rate），声道数已适配为 mix_channels。
    fn resample(&self, samples: &[f32], src_rate: u32) -> Vec<f32> {
        let ch = self.mix_channels as usize;
        let in_frames = samples.len() / ch.max(1);
        if in_frames == 0 {
            return Vec::new();
        }
        let ratio = self.mix_rate as f64 / src_rate as f64;
        let out_frames = (in_frames as f64 * ratio).round() as usize;
        let mut out = vec![0f32; out_frames * ch];
        for c in 0..ch {
            for i in 0..out_frames {
                let pos = i as f64 / ratio;
                let i0 = pos.floor() as usize;
                let i1 = (i0 + 1).min(in_frames - 1);
                let frac = (pos - i0 as f64) as f32;
                let s0 = samples[i0 * ch + c];
                let s1 = samples[i1 * ch + c];
                out[i * ch + c] = s0 + (s1 - s0) * frac;
            }
        }
        out
    }
}
