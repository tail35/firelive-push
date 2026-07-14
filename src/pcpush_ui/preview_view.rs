//! 摄像头 / 屏幕捕获预览视图（独立实体，自驱刷新）。
//!
//! 设计要点（CPU 优化核心，与 AudioMeterView 同套路）：
//! - 每个视频源（摄像头 / 屏幕）的预览是一个**独立 gpui 实体**，只重绘自己那一块图像，
//!   绝不触发整窗（聊天 / 场景其余部分 / 混音器）重绘。
//! - 刷新由实体内部的低速定时器驱动：读共享帧 → 仅在新帧到达（`updated` 原子位置位）时
//!   把最新 `RenderImage` 存入自身并 `cx.notify()` 自己。无新帧时 0 重绘、≈0% CPU。
//! - 这样整窗帧循环可在无交互时**彻底空闲**，即便两个视频源都在持续跳动也压在 5% 内，
//!   对齐 OBS（视频预览是独立 surface，只更新自己）。

use std::sync::atomic::{AtomicBool, Ordering as AOrdering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::*;

/// 单路视频源的预览视图。
pub struct SourcePreviewView {
    /// 共享最新帧（由采集线程写入）。
    latest: Arc<Mutex<Option<Arc<gpui::RenderImage>>>>,
    /// 新帧到达标志（采集线程每产一帧置位一次）。
    updated: Arc<AtomicBool>,
    /// 当前显示帧；初始为 None（尚未收到首帧）。
    frame: Option<Arc<gpui::RenderImage>>,
    /// 占位文案（首帧到达前显示）。
    placeholder: SharedString,
}

impl SourcePreviewView {
    pub fn new(
        latest: Arc<Mutex<Option<Arc<gpui::RenderImage>>>>,
        updated: Arc<AtomicBool>,
        placeholder: SharedString,
    ) -> Self {
        Self {
            latest,
            updated,
            frame: None,
            placeholder,
        }
    }

    /// 启动自驱刷新：低速轮询新帧标志，仅在有新帧时重绘自身这一块。
    pub fn start(cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_this, cx| {
            loop {
                // ~10Hz 轮询（标志位粘滞，不会漏帧）；仅在新帧到达时真正重绘自身。
                // 与采集线程 10fps 上传对齐，避免无谓唤醒；监控级预览 10fps 足够顺滑。
                smol::Timer::after(Duration::from_millis(100)).await;
                let Some(ent) = weak.upgrade() else {
                    // 实体已被移除 → 任务自动退出，不泄露。
                    break;
                };
                let _ = ent.update(cx, |this, cx| {
                    // 消费新帧标志；无新帧则直接返回，零重绘。
                    if !this.updated.swap(false, AOrdering::Relaxed) {
                        return;
                    }
                    let f = this.latest.lock().ok().and_then(|g| g.clone());
                    // 极端情况下标志置位但帧尚未写入，跳过本次。
                    let Some(f) = f else { return };
                    this.frame = Some(f);
                    cx.notify(); // 仅重绘该预览实体，不影响整窗
                });
            }
        })
        .detach();
    }
}

impl Render for SourcePreviewView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.frame {
            Some(f) => gpui::img(f.clone()).w_full().h_full().into_any_element(),
            None => div()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x888888))
                .text_xs()
                .child(self.placeholder.clone())
                .into_any_element(),
        }
    }
}
