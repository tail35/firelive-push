//! 麦克风 / 扬声器电平条视图（独立实体，自驱刷新）。
//!
//! 设计要点（CPU 优化核心）：
//! - 每个通道的电平条是一个**独立 gpui 实体**，只重绘自己这一小块，
//!   绝不触发整窗（聊天 / 场景 / 混音器其余部分）重绘。
//! - 刷新由实体内部的低速定时器（~30fps）驱动：读共享电平 → 量化指纹 →
//!   仅在「可见变化」时 `cx.notify()`。空闲（电平恒定）时 0 重绘、≈0% CPU。
//! - 这样主线程/整窗帧循环可以在无交互、无摄像头时**彻底空闲**，
//!   对齐 OBS（电平表持续跳动但 CPU < 5%）。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::*;
use crate::pcpush_ui::theme::rgb;

use super::app::{BG_DANGER, BG_PRIMARY, BG_SUCCESS, BG_WARNING};
use crate::streaming::audio_level::AudioLevel;

/// 单路通道的电平条视图。
pub struct AudioMeterView {
    /// 共享电平（由采集线程写入）。初始可能为 None（监控尚未就绪）。
    level: Option<Arc<Mutex<AudioLevel>>>,
    /// 静音：静音时电平条显示为空。
    muted: bool,
    /// 缓存的归一化峰值 / 峰值保持，仅在变化时更新并重绘。
    peak_norm: f32,
    peak_hold_norm: f32,
    /// 上一帧量化指纹；用于迟滞判断，避免背景噪声微抖导致无意义的重绘。
    sig: u64,
}

impl AudioMeterView {
    pub fn new(level: Option<Arc<Mutex<AudioLevel>>>, muted: bool) -> Self {
        Self {
            level,
            muted,
            peak_norm: 0.0,
            peak_hold_norm: 0.0,
            sig: u64::MAX,
        }
    }

    /// 采集线程就绪后注入共享电平句柄（幂等）。
    pub fn set_level(&mut self, level: Arc<Mutex<AudioLevel>>) {
        self.level = Some(level);
    }

    /// 同步静音状态（用户点击静音开关时由主 app 调用）。
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// 启动自驱刷新：低速定时器读取共享电平，仅在可见变化时重绘自身。
    pub fn start(cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_this, cx| {
            loop {
                // ~10fps：电平条为监控指示，10fps 已足够顺滑；进一步压低重绘频率以省 CPU。
                smol::Timer::after(Duration::from_millis(160)).await;
                let Some(ent) = weak.upgrade() else {
                    // 实体已被移除 → 任务自动退出，不泄露。
                    break;
                };
                let _ = ent.update(cx, |this, cx| {
                    let Some(level) = &this.level else {
                        return;
                    };
                    let (pn, phn) = {
                        let l = level.lock().unwrap();
                        (l.peak_norm(), l.peak_hold_norm())
                    };
                    let quant = |v: f32| (v.clamp(0.0, 1.0) * 20.0).round() as u64;
                    let cur = quant(pn) | (quant(phn) << 32);
                    // 量化后子段内的微抖（<1 段）不会改变 cur，本就过滤；
                    // 再加 2 段迟滞，进一步吸收本底噪声的缓慢漂移。
                    if cur == this.sig {
                        return;
                    }
                    let diff = (cur as i64 - this.sig as i64).abs();
                    if diff < 2 && this.sig != u64::MAX {
                        return;
                    }
                    this.sig = cur;
                    this.peak_norm = pn;
                    this.peak_hold_norm = phn;
                    cx.notify(); // 仅重绘本实体，不影响整窗
                });
            }
        })
        .detach();
    }
}

impl Render for AudioMeterView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let level = if self.muted {
            None
        } else {
            Some((self.peak_norm, self.peak_hold_norm))
        };
        draw_meter(level)
    }
}

/// 绘制电平条（连续填充 + 超阈值变色 + 白色峰值保持线）。
///
/// CPU 优化：原实现每路用 20 个独立 div 表示分段 → 整窗每次重绘都要布局 20 个
/// element。现改为单填充条（背景槽 + 已点亮层 + 峰值线 = 3 个 div），整窗重绘的
/// 布局成本大幅下降（GPUI 无脏矩形，每次 notify 都整窗 relayout，element 越少越省）。
/// 阈值语义与原分段版完全一致（peak>=1.0 红、>=0.8 黄、其余绿）。
pub fn draw_meter(level: Option<(f32, f32)>) -> AnyElement {
    let (peak, peak_hold) = level.unwrap_or((0.0, 0.0));
    let peak = peak.clamp(0.0, 1.0);
    let peak_hold = peak_hold.clamp(0.0, 1.0);
    let col = if peak >= 1.0 {
        rgb(BG_DANGER)
    } else if peak >= 0.8 {
        rgb(BG_WARNING)
    } else {
        rgb(BG_SUCCESS)
    };
    div()
        .relative()
        .w_full()
        .h(px(10.0))
        .rounded_sm()
        .overflow_hidden()
        .bg(rgb(BG_PRIMARY))
        .child(
            div()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(px(0.0))
                .w(relative(peak))
                .bg(col),
        )
        .child(
            div()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(relative(peak_hold))
                .w(px(2.0))
                .bg(rgb(0xffffff))
                .opacity(if peak_hold > 0.02 { 0.85 } else { 0.0 }),
        )
        .into_any_element()
}
