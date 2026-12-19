//! 预览画布视图（合成器单图，独立实体，自驱刷新）。
//!
//! 设计要点（CPU 优化核心，对齐 OBS）：
//! - 整条预览流水线**只有这一个实体**。它按 ~8fps 把当前活动场景下所有视频源
//!   （摄像头 / 屏幕）合成为**一张图**（各源按 1920×1080 虚拟画布上的 x/y/w/h 摆放，
//!   最近邻采样 + alpha 兜底），整张图只上传 GPU **1 次**。
//! - 上传次数从「每路视频各上传 1 次」降为「全部合成后上传 1 次」；逐像素处理也只在
//!   合成这一步做 1 次（此前每路每帧都跑一遍缩放 + alpha 循环）。
//! - 新图到达时仅 `cx.notify()` **自身这一块**，主界面其余部分（聊天 / 场景 / 混音器）
//!   因 GPUI 保留模式缓存复用而零重绘 → 只重绘预览区，不重排整窗。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::*;

use super::app::{composite_preview, PcpushApp, MS_PER_SEC};

/// 【内存诊断】预览 RenderImage 创建 / drop 累计数，用于判断 GPUI sprite atlas 是否泄漏。
/// 正常应始终相等（差值为当前在用的 1 帧）；若 DROP 远小于 CREATE 即为泄漏。
pub static DIAG_IMG_CREATED: AtomicU64 = AtomicU64::new(0);
pub static DIAG_IMG_DROPPED: AtomicU64 = AtomicU64::new(0);

/// 预览画布（合成器单图）。
pub struct PreviewCanvasView {
    /// 指向主 app 的弱引用：自驱定时器据此读取各视频源最新帧并合成。
    app: WeakEntity<PcpushApp>,
    /// 合成后的最新整图（由自驱定时器写入）。
    frame: Option<Arc<gpui::RenderImage>>,
    /// 上次预览重绘时刻：预览节流到 8fps 用——与「发布到画布」的帧率解耦，
    /// 发布按视频设置帧率（如 30fps），预览只每 >=125ms 重绘一次，省 GPU 上传。
    last_preview_update: Instant,
}

impl PreviewCanvasView {
    pub fn new(app: WeakEntity<PcpushApp>) -> Self {
        Self {
            app,
            frame: None,
            last_preview_update: Instant::now(),
        }
    }

    /// 启动自驱刷新：~8fps 低频定时器，读取 app 中各视频源最新帧 → 合成单图 → 仅重绘自身。
    pub fn start(app: WeakEntity<PcpushApp>, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_this, cx| {
            loop {
                // 推流进行中按推流帧率（~30fps）合成，确保共享画布喂够帧率给编码器；
                // 否则 8fps 省 CPU。合成产物由 composite_preview 写入 live_canvas。
                let interval = {
                    let Some(app_ent) = app.upgrade() else { break; };
                    app_ent.update(cx, |a, _cx| {
                        // 顺带把屏幕采集节流间隔与激活态对齐（每 tick 幂等 store，
                        // 覆盖直播/录制开、关、失败回退等全部状态切换路径）。
                        a.sync_screen_capture_interval();
                        let fps = a.output_fps() as u64;
                        (MS_PER_SEC / fps).max(8)
                    })
                };
                smol::Timer::after(Duration::from_millis(interval)).await;
                let Some(ent) = weak.upgrade() else {
                    // 实体已被移除 → 任务自动退出，不泄露。
                    break;
                };
                let Some(app_ent) = app.upgrade() else {
                    // 主 app 已销毁，停止。
                    break;
                };
                // 预览节流：距上次预览重绘 >=125ms 才允许本 tick 出图（预览恒 8fps），
                // 与「发布到画布」的帧率解耦——发布按视频设置帧率，预览只抽样显示省 GPU。
                let want_preview = ent.update(cx, |this, _cx| {
                    Instant::now().duration_since(this.last_preview_update) >= Duration::from_millis(125)
                });
                // 读 app 判定的「当前场景是否空」并合成；空场景 composite_preview 会设 last_composite_empty=true。
                let (empty, img) = app_ent.update(cx, |a, _cx| {
                    let img = composite_preview(a, want_preview);
                    (a.last_composite_empty, img)
                });
                let _ = ent.update(cx, |this, cx| {
                    if empty {
                        // 删空源/全部隐藏：不合成、不渲染，预览区显深底（父容器 BG_SECONDARY），无占位文字。
                        if let Some(old) = this.frame.take() {
                            // ⚠️ 内存泄漏修复：GPUI sprite atlas 按 image_id 缓存纹理，
                            // 只能显式 drop_image 释放。不释放 → 每帧 ~8MB 纹理永久滞留，
                            // 长时间运行内存涨到数 GB（实测 3GB 的根因）。
                            cx.drop_image(old, None);
                            DIAG_IMG_DROPPED.fetch_add(1, Ordering::Relaxed);
                        }
                        this.last_preview_update = Instant::now(); // 复位：内容恢复时下一 tick 立即出图
                        cx.notify();
                    } else if let Some(img) = img {
                        DIAG_IMG_CREATED.fetch_add(1, Ordering::Relaxed);
                        // 换帧前释放旧帧的图集纹理（同上：不释放即泄漏）。
                        if let Some(old) = this.frame.replace(img) {
                            cx.drop_image(old, None);
                            DIAG_IMG_DROPPED.fetch_add(1, Ordering::Relaxed);
                        }
                        this.last_preview_update = Instant::now();
                        cx.notify(); // 仅重绘该预览画布实体，不影响整窗
                    }
                    // 静态画面 / 被 8fps 节流跳过的 tick：composite_preview 返回 None，
                    // 不 notify，不触发任何重绘 —— 但画布已在内部 publish，录制/直播照常拿帧。
                });
            }
        })
        .detach();
    }
}

impl Render for PreviewCanvasView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.frame {
            Some(f) => gpui::img(f.clone()).w_full().h_full().into_any_element(),
            None => div().w_full().h_full().into_any_element(),
        }
    }
}
