//! 麦克风 / 系统声音 / 媒体源电平表视图（独立实体，自驱刷新）。
//!
//! 设计要点（CPU 优化核心）：
//! - 每路通道的 dB 表是**独立 gpui 实体**，只重绘自己这一小块，
//!   绝不触发整窗（聊天 / 场景 / 混音器其余部分）重绘。
//! - 刷新由实体内部的低速定时器（160ms）驱动：读共享电平 → 量化 L/R 指纹 →
//!   仅在「可见变化」时 `cx.notify()`。空闲（电平恒定）时 0 重绘、≈0% CPU。
//! - 展示：实时峰值 dB 读数（静音 `-∞`）+ 0~-60 dB 刻度 + L/R 双声道
//!   绿/黄/红阈值条 + 白色峰值保持线；配色全走 theme::rgb() 主题令牌。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::*;
use gpui::prelude::FluentBuilder as _;
use crate::pcpush_ui::theme::rgb;

use super::app::{BG_DANGER, BG_PRIMARY, BG_SUCCESS, BG_WARNING, TEXT_MUTED, TEXT_SECONDARY};
use crate::streaming::audio_level::AudioLevel;

/// -12 dB 以下绿、-12..-3 dB 黄、接近 0 dB 红（与 AudioLevel::norm 的 -60..0 映射一致）
const GREEN_END: f32 = 0.8;
const YELLOW_END: f32 = 0.95;
const TICKS: [i32; 6] = [0, -12, -24, -36, -48, -60];

/// 单路通道的 dB 电平表视图。
pub struct AudioMeterView {
    /// 共享电平（由采集线程 / 视频解码线程写入）。初始可能为 None。
    level: Option<Arc<Mutex<AudioLevel>>>,
    /// 静音：静音时读数显示 -∞、双条归零。
    muted: bool,
    /// 缓存快照，仅在可见变化时更新并重绘。
    snapshot: AudioLevel,
    /// 上一帧量化指纹；用于迟滞判断，吸收本底噪声微抖。
    sig: u64,
}

impl AudioMeterView {
    pub fn new(level: Option<Arc<Mutex<AudioLevel>>>, muted: bool) -> Self {
        Self {
            level,
            muted,
            snapshot: AudioLevel::default(),
            sig: u64::MAX,
        }
    }

    /// 采集/解码线程就绪后注入共享电平句柄（幂等）。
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
                // ~6fps 足够 dB 读数可读性；进一步压低重绘频率以省 CPU。
                smol::Timer::after(Duration::from_millis(160)).await;
                let Some(ent) = weak.upgrade() else {
                    // 实体已被移除 → 任务自动退出，不泄露。
                    break;
                };
                let _ = ent.update(cx, |this, cx| {
                    let Some(level) = &this.level else {
                        return;
                    };
                    let snap = level.lock().map(|l| *l).unwrap_or_default();
                    let quant = |v: f32| (v.clamp(0.0, 1.0) * 20.0).round() as u64;
                    let cur = quant(snap.left.peak_norm())
                        | (quant(snap.left.peak_hold_norm()) << 5)
                        | (quant(snap.right.peak_norm()) << 10)
                        | (quant(snap.right.peak_hold_norm()) << 15);
                    if cur == this.sig {
                        return;
                    }
                    let diff = (cur as i64 - this.sig as i64).abs();
                    if diff < 2 && this.sig != u64::MAX {
                        return;
                    }
                    this.sig = cur;
                    this.snapshot = snap;
                    cx.notify(); // 仅重绘本实体，不影响整窗
                });
            }
        })
        .detach();
    }
}

impl Render for AudioMeterView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        draw_db_meter(if self.muted { None } else { Some(self.snapshot) }, self.muted)
    }
}

/// 格式化 dB 读数（静音底显示 -∞）
pub fn format_db(db: f32) -> String {
    if db <= -59.5 {
        "-∞".to_string()
    } else {
        let s = format!("{:.1} dB", db.clamp(-60.0, 0.0));
        if s == "-0.0 dB" { "0.0 dB".to_string() } else { s }
    }
}

/// 绘制单条声道电平：绿/黄/红阈值分段 + 白色峰值保持线。
fn meter_bar(peak: f32, hold: f32) -> AnyElement {
    let peak = peak.clamp(0.0, 1.0);
    let hold = hold.clamp(0.0, 1.0);
    div()
        .relative()
        .w_full()
        .h(px(7.0))
        .rounded_sm()
        .overflow_hidden()
        .bg(rgb(BG_PRIMARY))
        .child(
            div()
                .absolute()
                .top(px(0.0)).bottom(px(0.0)).left(px(0.0))
                .w(relative(peak.min(GREEN_END)))
                .bg(rgb(BG_SUCCESS)),
        )
        .when(peak > GREEN_END, |d| d.child(
            div()
                .absolute()
                .top(px(0.0)).bottom(px(0.0)).left(relative(GREEN_END))
                .w(relative((peak - GREEN_END).min(YELLOW_END - GREEN_END)))
                .bg(rgb(BG_WARNING)),
        ))
        .when(peak > YELLOW_END, |d| d.child(
            div()
                .absolute()
                .top(px(0.0)).bottom(px(0.0)).left(relative(YELLOW_END))
                .w(relative(peak - YELLOW_END))
                .bg(rgb(BG_DANGER)),
        ))
        .child(
            div()
                .absolute()
                .top(px(0.0)).bottom(px(0.0)).left(relative(hold))
                .w(px(2.0))
                .bg(rgb(0xffffff))
                .opacity(if hold > 0.02 { 0.85 } else { 0.0 }),
        )
        .into_any_element()
}

/// 绘制横向 dB 栏：实时读数 + 0~-60 刻度 + L/R 双声道阈值条。
pub fn draw_db_meter(level: Option<AudioLevel>, muted: bool) -> AnyElement {
    let l = level.map(|x| x.left).unwrap_or_default();
    let r = level.map(|x| x.right).unwrap_or_default();
    let peak_db = level.map(|x| x.peak_db).unwrap_or(-60.0);
    let readout = if muted { "-∞".to_string() } else { format_db(peak_db) };
    let (peak_l, hold_l) = if muted { (0.0, 0.0) } else { (l.peak_norm(), l.peak_hold_norm()) };
    let (peak_r, hold_r) = if muted { (0.0, 0.0) } else { (r.peak_norm(), r.peak_hold_norm()) };

    div().w_full().flex().flex_col().gap(px(2.0))
        .child(div().w_full().flex().justify_end()
            .child(div().text_xs()
                .text_color(rgb(if muted { TEXT_MUTED } else { TEXT_SECONDARY }))
                .child(readout)))
        .child(div().w_full().flex().justify_between()
            .children(TICKS.iter().map(|db| {
                div().text_xs().text_color(rgb(TEXT_MUTED)).child(db.to_string())
            })))
        .child(meter_bar(peak_l, hold_l))
        .child(meter_bar(peak_r, hold_r))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // 显式导入，避免 use super::* 带入 gpui::test 宏遮蔽内置 #[test]
    use super::{AudioLevel, GREEN_END, TICKS, YELLOW_END, draw_db_meter, format_db};
    use crate::streaming::audio_level::ChannelLevel;

    fn level(l_peak: f32, r_peak: f32, hold: f32) -> AudioLevel {
        AudioLevel {
            rms_db: l_peak.max(r_peak) - 3.0,
            peak_db: l_peak.max(r_peak),
            peak_hold_db: hold,
            left: ChannelLevel { rms_db: l_peak - 3.0, peak_db: l_peak, peak_hold_db: hold },
            right: ChannelLevel { rms_db: r_peak - 3.0, peak_db: r_peak, peak_hold_db: hold },
        }
    }

    #[test]
    fn format_db_shows_readout_and_negative_infinity() {
        assert_eq!(format_db(-60.0), "-∞");
        assert_eq!(format_db(-0.04), "0.0 dB");
        assert_eq!(format_db(-14.25), "-14.2 dB");
    }

    #[test]
    fn db_threshold_segments_follow_level() {
        assert!(GREEN_END < YELLOW_END && YELLOW_END < 1.0);
        // -12 dB 与 -3 dB 的归一化位置
        assert!((AudioLevel::norm(-12.0) - GREEN_END).abs() < 1e-6);
        assert!((AudioLevel::norm(-3.0) - YELLOW_END).abs() < 1e-6);
        assert_eq!(TICKS, [0, -12, -24, -36, -48, -60]);
    }

    #[test]
    fn draw_db_meter_handles_none_muted_and_stereo() {
        let _empty = draw_db_meter(None, false);
        let _muted = draw_db_meter(Some(level(-6.0, -9.0, -3.0)), true);
        let _stereo = draw_db_meter(Some(level(-6.0, -9.0, -3.0)), false);
    }
}
