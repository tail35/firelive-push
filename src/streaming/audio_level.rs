//! 实时音频电平监控（仅采集 + 计算 RMS/Peak dB，不编码、不推流）。
//!
//! 供「源面板迷你电平条」与「设置弹窗全量程电平表」作为数据源。
//! 后台 cpal 输入流回调里持续把瞬时电平写入 `Arc<Mutex<AudioLevel>>`，UI 随时读取。
//!
//! - `AudioKind::Mic`        取系统默认输入设备（或指定设备名）。
//! - `AudioKind::SystemAudio`取回环设备（Stereo Mix / Loopback / 混音 / 立体声），
//!   找不到时回退到默认输入设备。

use crate::streaming::capture::list_microphones;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

/// 音频源种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioKind {
    /// 麦克风（音频输入）
    Mic,
    /// 系统声音（音频输出 loopback）
    SystemAudio,
}

/// 一帧瞬时电平（dBFS，通常 -60..0）
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioLevel {
    /// RMS 电平（dBFS）
    pub rms_db: f32,
    /// 峰值电平（dBFS）
    pub peak_db: f32,
    /// 峰值保持（dBFS），缓慢回落
    pub peak_hold_db: f32,
}

impl AudioLevel {
    /// 把 dBFS 归一化到 0..1（静音底 -60 → 0，满幅 0 → 1）
    pub fn norm(db: f32) -> f32 {
        ((db + 60.0) / 60.0).clamp(0.0, 1.0)
    }
    /// RMS 归一化值
    pub fn rms_norm(&self) -> f32 {
        Self::norm(self.rms_db)
    }
    /// 峰值归一化值
    pub fn peak_norm(&self) -> f32 {
        Self::norm(self.peak_db)
    }
    /// 峰值保持归一化值
    pub fn peak_hold_norm(&self) -> f32 {
        Self::norm(self.peak_hold_db)
    }
}

/// 回环设备名匹配关键字（Windows WASAPI 常见命名）
const LOOPBACK_KEYWORDS: &[&str] = &[
    "Stereo Mix",
    "Wave Out",
    "Loopback",
    "混音",
    "立体声",
];

fn is_loopback(name: &str) -> bool {
    LOOPBACK_KEYWORDS.iter().any(|k| name.contains(k))
}

/// 在 cpal 输入设备里按名查找设备
fn find_input_device_by_name(name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    host.input_devices()
        .ok()?
        .find(|d| d.name().map(|n| n == name).unwrap_or(false))
        .or_else(|| host.default_input_device())
}

/// 后台监控器：持有一条 cpal 输入流，持续写入电平。
pub struct AudioMonitor {
    _stream: cpal::Stream,
    level: Arc<Mutex<AudioLevel>>,
    running: Arc<AtomicBool>,
}

impl AudioMonitor {
    /// 启动一路监控。
    /// - `kind`：麦克风 / 系统声音。
    /// - `device_query`：指定设备名；空字符串表示「系统默认设备」。
    /// 失败返回 `None`（如无任何输入设备）。
    pub fn start(kind: AudioKind, device_query: &str) -> Option<Self> {
        let host = cpal::default_host();

        let device = match kind {
            AudioKind::Mic => {
                if device_query.is_empty() {
                    host.default_input_device()
                } else {
                    find_input_device_by_name(device_query)
                }
            }
            AudioKind::SystemAudio => {
                // 优先回环设备；指定了名字则优先按名字（可能就是某个回环设备）
                let loopback = host
                    .input_devices()
                    .ok()?
                    .find(|d| d.name().map(|n| is_loopback(&n)).unwrap_or(false));
                if device_query.is_empty() {
                    loopback.or_else(|| host.default_input_device())
                } else {
                    find_input_device_by_name(device_query)
                        .or(loopback)
                        .or_else(|| host.default_input_device())
                }
            }
        }?;

        let dev_name = device.name().unwrap_or_else(|_| "Unknown".to_string());
        log::info!("[AudioMonitor] {kind:?} device: {dev_name}");

        let supported = match device.default_input_config() {
            Ok(c) => c,
            Err(e) => {
                log::error!("[AudioMonitor] default_input_config failed: {e}");
                return None;
            }
        };
        // WASAPI 默认 f32，沿用 desktop_audio 的成功做法：构造 f32 流配置。
        let stream_config: cpal::StreamConfig = supported.into();

        let level: Arc<Mutex<AudioLevel>> = Arc::new(Mutex::new(AudioLevel::default()));
        let running = Arc::new(AtomicBool::new(true));
        let lvl = level.clone();
        let run = running.clone();

        let stream = match device.build_input_stream(
            &stream_config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                if !run.load(Ordering::Relaxed) {
                    return;
                }
                let mut sum_sq = 0.0f32;
                let mut peak = 0.0f32;
                for &s in data {
                    let v = s as f32;
                    sum_sq += v * v;
                    let a = v.abs();
                    if a > peak {
                        peak = a;
                    }
                }
                let n = data.len() as f32;
                let rms = if n > 0.0 { (sum_sq / n).sqrt() } else { 0.0 };
                let rms_db = if rms > 1e-7 {
                    20.0 * rms.log10()
                } else {
                    -60.0
                };
                let peak_db = if peak > 1e-7 {
                    20.0 * peak.log10()
                } else {
                    -60.0
                };
                if let Ok(mut l) = lvl.lock() {
                    l.rms_db = rms_db;
                    l.peak_db = peak_db;
                    if peak_db >= l.peak_hold_db {
                        l.peak_hold_db = peak_db;
                    } else {
                        // 峰值保持缓慢回落（每次回调 -0.4dB，约 50ms 级）
                        l.peak_hold_db = (l.peak_hold_db - 0.4).max(peak_db).max(-60.0);
                    }
                }
            },
            |err| log::error!("[AudioMonitor] stream error: {err}"),
            None,
        ) {
            Ok(s) => s,
            Err(e) => {
                log::error!("[AudioMonitor] build_input_stream failed: {e}");
                return None;
            }
        };

        if let Err(e) = stream.play() {
            log::error!("[AudioMonitor] play failed: {e}");
            return None;
        }

        Some(Self {
            _stream: stream,
            level,
            running,
        })
    }

    /// 读取当前电平快照
    pub fn level(&self) -> AudioLevel {
        self.level.lock().map(|l| *l).unwrap_or_default()
    }

    /// 取出共享电平句柄（弹窗可直接读，免去绕道 app）
    pub fn level_arc(&self) -> Arc<Mutex<AudioLevel>> {
        self.level.clone()
    }
}

impl Drop for AudioMonitor {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// 枚举某类音频源可选设备名（用于设置弹窗下拉框）
pub fn list_audio_devices(kind: AudioKind) -> Vec<String> {
    let host = cpal::default_host();
    match kind {
        AudioKind::Mic => list_microphones()
            .map(|v| v.into_iter().map(|d| d.name).collect())
            .unwrap_or_default(),
        AudioKind::SystemAudio => host
            .input_devices()
            .map(|devs| {
                devs.filter_map(|d| d.name().ok())
                    .filter(|n| is_loopback(n))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// 把 AudioKind 对应到 SourceType（补齐映射，避免散落字符串判断）
pub fn source_type_of(kind: AudioKind) -> crate::pcpush_ui::types::SourceType {
    match kind {
        AudioKind::Mic => crate::pcpush_ui::types::SourceType::Mic,
        AudioKind::SystemAudio => crate::pcpush_ui::types::SourceType::SystemAudio,
    }
}

/// 由 SourceType 反推 AudioKind（仅对 Mic / SystemAudio 有意义）
pub fn kind_of_source_type(t: crate::pcpush_ui::types::SourceType) -> Option<AudioKind> {
    match t {
        crate::pcpush_ui::types::SourceType::Mic => Some(AudioKind::Mic),
        crate::pcpush_ui::types::SourceType::SystemAudio => Some(AudioKind::SystemAudio),
        _ => None,
    }
}

/// 设备「系统默认」占位文案对应空字符串；反之把空字符串渲染成默认文案时给 UI 用。
pub const DEFAULT_DEVICE_LABEL: &str = "系统默认设备";

/// 给 UI 的刷新间隔（电平表轮询节奏）
pub const METER_POLL_INTERVAL: Duration = Duration::from_millis(50);
