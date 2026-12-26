use gpui::*;
// 主题感知的 rgb/rgba，显式导入覆盖 gpui::* 的同名函数
use crate::pcpush_ui::theme::{rgb, rgba};
use gpui::Focusable;
use gpui::CursorStyle;
use gpui::Anchor;
use gpui::{anchored, deferred};
use gpui::prelude::FluentBuilder as _;
use gpui_component::input::{Enter, Escape, Input, InputState};
use gpui_component::{Icon, IconName};
use gpui_component::StyledExt as _;
use gpui_component::ThemeStyled as _;
use gpui_component::slider::{Slider, SliderState};
use gpui_component::scroll::ScrollableElement;
use super::types::*;
use super::dialogs::*;
use super::config::{load_session, save_session, save_window_geom, save_output_audio, save_encoding_settings, save_recording_settings, save_reconnect_settings, save_preview_scale_mode, load_custom_push_urls, save_custom_push_urls, http_get_json, http_post_json, read_server_base_url, token_is_expired, Session};
use super::source_props::open_source_props_window;
use super::audio_props::open_audio_props_window;
use crate::streaming::audio_level::{AudioMonitor, AudioKind, AudioLevel, kind_of_source_type};
use crate::pcpush_ui::audio_meter::AudioMeterView;
use crate::pcpush_ui::preview_view::PreviewCanvasView;
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImageRgba};
use crate::streaming::capture::{normalize_camera_key, CameraCapture, ScreenCapture};
use crate::streaming::image_source::{decode_image_to_bgra, placeholder_frame};
use crate::streaming::text_source::render_text_to_bgra;
use crate::streaming::traits::VideoSourceTrait;
use crate::streaming::VideoFrame;
use crate::streaming::LiveCanvas;
use crate::compositor::{CompositorManager, ComposeSource};
use crate::streaming::{ReconnectPolicy, StreamSnapshot};
#[cfg(feature = "live")]
use crate::streaming::{RecordingParams, StreamStatus, StreamingConfig, StreamingEngine, VideoSource};
#[cfg(feature = "live")]
use crate::streaming::video_file::{self as video_file, VideoFileHandle};
use crate::streaming::mixer::AudioGainState;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AOrdering};
use std::time::Duration;
use futures::channel::oneshot;
use uuid::Uuid;

// ── 面板列表滚动视口（源 / 场景 / 混音器）──
// 设计见 doc/ai-tmp/panel-scrollbar-fix-plan.md：
// - 视口 flex_1().min_h(0) + overflow_y_scrollbar()，配合全局 ScrollbarMode::Always，仅在溢出时显示细滚动条
// - padding 放内层内容 div（gpui-component 滚动条覆盖层忽略滚动容器自身 padding）
// - 三个面板显式独立 id，滚动位置互不串扰
const PANEL_SCROLL_IDS: [&str; 3] = ["scene-list-scroll", "source-list-scroll", "mixer-list-scroll"];

/// 统一面板滚动容器：返回 (视口, 内层内容容器)。
/// `scrollbar_gutter` 为 overlay 滚动条宽度的留白补偿，使卡片右缘距滚动条左缘 = 左 padding。
fn panel_scroll_container_with_gutter(
    id: &'static str,
    padding: f32,
    scrollbar_gutter: f32,
) -> (impl ParentElement + IntoElement, Div) {
    (
        div().flex_1().min_h(px(0.0)).overflow_y_scrollbar().id(id),
        div().pl(px(padding)).pr(px(padding + scrollbar_gutter)).pt(px(padding)).pb(px(padding)),
    )
}

fn panel_scroll_container(id: &'static str, padding: f32) -> (impl ParentElement + IntoElement, Div) {
    panel_scroll_container_with_gutter(id, padding, 0.0)
}

// ── 启动拉取推流 URL ──
// 已登录且已选房间：若 token 已过期 → 弹框提示「登录时间太长，请重新登录」，
// 由用户手动重新登录（不再静默续期）；token 有效则直接拉取最新推流 URL。

/// 启动入口：检查 token 是否过期。
/// 过期 → 弹框提示重新登录；未过期 → 拉取最新推流 URL 覆盖本地旧值。
pub(crate) fn ensure_push_urls(
    app_weak: WeakEntity<PcpushApp>,
    room_id: i64,
    room_name: String,
    account: String,
    token: String,
    cx: &App,
) {
    if token_is_expired(&token) {
        let app_weak2 = app_weak.clone();
        cx.spawn(async move |cx| {
            cx.update(|app| { open_token_expired_dialog(app, app_weak2.clone()); });
        }).detach();
        return;
    }
    let mut ax = cx.to_async();
    fetch_and_apply(app_weak, room_id, room_name, account, token, &mut ax);
}

/// 用指定 token 拉取推流 URL；成功则更新并写回，失败提示仍用旧 URL。
pub(crate) fn fetch_and_apply(
    app_weak: WeakEntity<PcpushApp>,
    room_id: i64,
    room_name: String,
    account: String,
    token: String,
    cx: &mut AsyncApp,
) {
    let base = read_server_base_url();
    let (tx, rx) = oneshot::channel::<Result<RoomUrlsResp, String>>();
    http_get_json(format!("{}/live-rooms/{}/urls", base, room_id), token.clone(), tx);
    cx.spawn(async move |cx| {
        match rx.await {
            Ok(Ok(resp)) if resp.code == 0 && resp.data.is_some() => {
                apply_and_save(app_weak.clone(), room_id, room_name, account, token, resp, cx);
            }
            _ => {
                // token 有效但拉取失败（网络/后端问题）→ 仍用旧 URL，提示拉取失败。
                app_weak.update(cx, |app, cx| {
                    app.notice = Some("拉取新的推流url失败，现在用的是旧的推流url".into());
                    cx.notify();
                }).ok();
            }
        }
    }).detach();
}

/// 拉取成功：刷新主应用 token/URL 并写回 session。
fn apply_and_save(
    app_weak: WeakEntity<PcpushApp>,
    room_id: i64,
    room_name: String,
    account: String,
    token: String,
    resp: RoomUrlsResp,
    cx: &mut AsyncApp,
) {
    let urls = resp.data.unwrap();
    let env = urls.env.clone();
    let push = urls.push_urls.clone();
    app_weak.update(cx, |app, cx| {
        app.token = token.clone(); // 关键：同步刷新主应用 token，避免后续请求仍用过期 token
        app.push_urls = push.clone();
        app.push_env = env.clone();
        app.notice = Some("已更新推流地址".into());
        cx.notify();
    }).ok();
    // 成功提示 3 秒后自动清除
    let app_weak3 = app_weak.clone();
    cx.spawn(async move |cx| {
        smol::Timer::after(std::time::Duration::from_secs(3)).await;
        app_weak3.update(cx, |app, cx| { app.notice = None; cx.notify(); }).ok();
    });
    save_session_keep_layout(Session {
        account: account.clone(),
        token,
        status: true,
        room_id,
        room_name,
        env,
        push_urls: push,
        ..Session::default()
    });
}

/// 预览缩放档位：仅 FitWindow 有菜单入口（「缩放至预览窗口」），Canvas 档保留供历史配置兼容。
/// firepush 合成/推流/录制共用一套分辨率（stream_out_w×h），不存在独立输出缩放分辨率，
/// 故 OBS 的「缩放至输出」在此等价「缩放至画布」，省略不重复。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PreviewScaleMode {
    /// 缩放至预览窗口（默认）：整幅输出画布 contain 铺满预览框；菜单点击时先把选中源适配画布。
    FitWindow,
    /// 历史画布档：保留滚轮缩放 / 中键平移 / 双击还原，不再提供菜单入口。
    Canvas,
}

impl PreviewScaleMode {
    fn from_u8(v: u8) -> Self { if v == 1 { PreviewScaleMode::Canvas } else { PreviewScaleMode::FitWindow } }
    fn as_u8(self) -> u8 { match self { PreviewScaleMode::FitWindow => 0, PreviewScaleMode::Canvas => 1 } }
}

/// 可拖拽的分隔线类型（决定改哪个布局尺寸、横向还是纵向）
#[derive(Clone, Copy, PartialEq)]
enum DragKind { Chat, Bottom, Scene, Source, Control, Mixer }

/// 预览区源拖动值（on_drag 携带）
#[derive(Clone)]
struct SourceDragMove { id: String }
#[derive(Clone)]
struct SourceDragResize { id: String, handle: ResizeHandle }

/// on_drag 需要的拖拽 overlay 实体（空渲染）
struct DragOverlay;
impl Render for DragOverlay {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement { div() }
}

/// 摄像头源预览状态：**后台线程**打开相机 + 采集 + 转帧，主线程只读 `latest`。
///
/// ⚠️ 之前在主线程 `CameraCapture::new`（打开相机设备 + open_stream 都是阻塞操作），
/// 且失败时每帧重试 → 主线程被相机初始化反复阻塞 → 界面完全卡死。
/// 改为后台线程后，主线程绝不触碰相机设备，绝不阻塞。
struct CamPreview {
    /// 当前打开的采集参数（设备 key `mf:<i>` / `ds:<path>` + 分辨率 + 帧率）；变更时重建线程
    device: String,
    width: u32,
    height: u32,
    fps: u32,
    /// 后台线程写入的最新**原始帧**（BGRA 字节，未做缩放/alpha 处理）；主线程 lock+clone 读取（cheap）。
    /// 注意：缩放 + alpha 兜底 + GPU 上传全部推迟到合成阶段（composite_preview）一次性完成，
    /// 采集线程本身零像素处理，避免每帧逐像素循环吃掉 CPU。
    latest: Arc<Mutex<Option<Arc<VideoFrame>>>>,
    /// 后台线程每成功更新一帧置 true；合成器探测到才重绘。
    updated: Arc<AtomicBool>,
    /// 停止标志（drop 时置 true，后台线程轮询后退出）。
    stop: Arc<AtomicBool>,
    /// 后台线程 handle（drop 时不再 join，靠 stop 标志让线程自行退出）。
    _thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for CamPreview {
    fn drop(&mut self) {
        self.stop.store(true, AOrdering::Relaxed);
    }
}

impl CamPreview {
    /// 在后台线程打开相机 + 循环采集；主线程立即返回（不阻塞）。
    /// 相机打开失败只记日志并让线程退出，绝不阻塞或重试主线程。
    fn spawn(dev: &str, w: u32, h: u32, fps: u32) -> CamPreview {
        let dev_key = dev.to_string();
        let spawner_key = dev_key.clone();
        let preview_key = dev_key.clone();
        let latest: Arc<Mutex<Option<Arc<VideoFrame>>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let latest_c = latest.clone();
        let stop_c = stop.clone();
        let updated = Arc::new(AtomicBool::new(false));
        let updated_c = updated.clone();
        let thread = std::thread::Builder::new()
            .name(format!("cam-cap-{}", spawner_key))
            .spawn(move || {
                // 后台线程打开相机（阻塞不影响主线程）
                let mut cap = match CameraCapture::new(&dev_key, w, h, fps) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!(
                            "[CamPreview] CameraCapture::new failed (dev={} {}x{}@{}): {}",
                            dev_key, w, h, fps, e
                        );
                        return;
                    }
                };
                log::info!("[CamPreview] capture started (dev={} {}x{}@{})", dev_key, w, h, fps);
                // CPU 优化关键：采集线程**只把原始帧存入共享区并置 updated 标志**，
                // 不做任何缩放/alpha/GPU 上传（这些推迟到合成阶段一次性完成）。
                // 因此每帧成本仅一次 Arc 封装 + 一次原子置位，几乎零 CPU。
                while !stop_c.load(AOrdering::Relaxed) {
                    // drain 到最新一帧（grab 是 try_recv 非阻塞）
                    let mut latest_vf: Option<VideoFrame> = None;
                    while let Ok(Some(vf)) = cap.grab() {
                        latest_vf = Some(vf);
                    }
                    if let Some(vf) = latest_vf {
                        *latest_c.lock().unwrap() = Some(Arc::new(vf));
                        updated_c.store(true, AOrdering::Relaxed);
                    }
                    // 无论有无新帧都短暂休眠，避免空转；无帧时更长休眠。
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                log::info!("[CamPreview] capture thread exiting (dev={})", dev_key);
            })
            .ok();
        CamPreview { device: preview_key, width: w, height: h, fps, latest, updated, stop, _thread: thread }
    }

    /// 暴露共享最新帧句柄（供合成器读取原始帧）。
    fn latest_arc(&self) -> Arc<Mutex<Option<Arc<VideoFrame>>>> { self.latest.clone() }
    /// 暴露新帧标志句柄（供合成器探测）。
    fn updated_arc(&self) -> Arc<AtomicBool> { self.updated.clone() }
}

/// 屏幕采集源预览状态：**后台线程**启动 GraphicsCaptureApiHandler + 采集，主线程只读 `latest`。
///
/// 与 CamPreview 同构；屏幕采集走 `windows-capture`，分辨率由所选显示器物理分辨率决定
/// （ScreenCapture::new 内部用 Monitor::enumerate 取真实尺寸），请求的 w/h 仅作提示。
/// 1 秒 = 1000 毫秒（单位换算常数，非帧率参数）。采集/发布间隔一律由 `output_fps()` 推导，
/// 不写死任何毫秒值，故用户改 30↔60fps 后下一 tick 自动生效。
pub(crate) const MS_PER_SEC: u64 = 1000;

struct ScreenPreview {
    /// 采集目标签名（屏幕索引或窗口标题；变化时重建采集线程）
    key: String,
    latest: Arc<Mutex<Option<Arc<VideoFrame>>>>,
    updated: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    /// 采集节流间隔句柄（毫秒），随推流状态在 125/33 间切换（见 sync_screen_capture_interval）。
    cap_interval_ms: Arc<AtomicU64>,
    _thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ScreenPreview {
    fn drop(&mut self) {
        self.stop.store(true, AOrdering::Relaxed);
    }
}

impl ScreenPreview {
    fn spawn(source_id: &str, screen_index: usize) -> ScreenPreview {
        let key = format!("monitor:{}", screen_index);
        let latest: Arc<Mutex<Option<Arc<VideoFrame>>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let latest_c = latest.clone();
        let stop_c = stop.clone();
        let updated = Arc::new(AtomicBool::new(false));
        let updated_c = updated.clone();
        // 采集节流句柄在 UI 侧创建（ScreenCapture::new 在后台线程里构造，句柄须先于线程存在）。
        // 初始为预览态 8fps（125ms）；激活态（直播/录制）由 sync_screen_capture_interval 调到视频设置帧率对应间隔。
        let cap_interval_ms = Arc::new(AtomicU64::new(MS_PER_SEC / 8));
        let cap_interval_c = cap_interval_ms.clone();
        let sid = source_id.to_string();
        let thread = std::thread::Builder::new()
            .name(format!("scr-cap-{}", sid))
            .spawn(move || {
                // screen_index 0 视为「默认/主显示器」→ None；其余视为枚举中的第 N 块屏。
                let monitor_index = if screen_index == 0 { None } else { Some(screen_index) };
                let mut cap = match ScreenCapture::new(monitor_index, 0, 0, 30, Some(cap_interval_c)) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!(
                            "[ScreenPreview] ScreenCapture::new failed (sid={} screen_index={}): {}",
                            sid, screen_index, e
                        );
                        return;
                    }
                };
                log::info!("[ScreenPreview] capture started (sid={} screen_index={})", sid, screen_index);
                // 与 CamPreview 同：采集线程只存原始帧 + 置 updated，零像素处理。
                while !stop_c.load(AOrdering::Relaxed) {
                    let mut latest_vf: Option<VideoFrame> = None;
                    while let Ok(Some(vf)) = cap.grab() {
                        latest_vf = Some(vf);
                    }
                    if let Some(vf) = latest_vf {
                        *latest_c.lock().unwrap() = Some(Arc::new(vf));
                        updated_c.store(true, AOrdering::Relaxed);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                log::info!("[ScreenPreview] capture thread exiting (sid={})", sid);
            })
            .ok();
        ScreenPreview { key, latest, updated, stop, cap_interval_ms, _thread: thread }
    }

    /// 按窗口标题采集单个顶层窗口（与 ScreenPreview 共享节流与合成协议）。
    fn spawn_for_window(source_id: &str, title: &str, fps: u32) -> ScreenPreview {
        let key = format!("window:{}", title);
        let latest: Arc<Mutex<Option<Arc<VideoFrame>>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let latest_c = latest.clone();
        let stop_c = stop.clone();
        let updated = Arc::new(AtomicBool::new(false));
        let updated_c = updated.clone();
        let cap_interval_ms = Arc::new(AtomicU64::new(MS_PER_SEC / 8));
        let cap_interval_c = cap_interval_ms.clone();
        let sid = source_id.to_string();
        let t = title.to_string();
        let thread = std::thread::Builder::new()
            .name(format!("win-cap-{}", sid))
            .spawn(move || {
                let mut cap = match ScreenCapture::for_window(&t, fps, Some(cap_interval_c)) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!("[WindowPreview] ScreenCapture::for_window failed (sid={} title={}): {}", sid, t, e);
                        return;
                    }
                };
                while !stop_c.load(AOrdering::Relaxed) {
                    let mut latest_vf: Option<VideoFrame> = None;
                    while let Ok(Some(vf)) = cap.grab() {
                        latest_vf = Some(vf);
                    }
                    if let Some(vf) = latest_vf {
                        *latest_c.lock().unwrap() = Some(Arc::new(vf));
                        updated_c.store(true, AOrdering::Relaxed);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                log::info!("[WindowPreview] capture thread exiting (sid={})", sid);
            })
            .ok();
        ScreenPreview { key, latest, updated, stop, cap_interval_ms, _thread: thread }
    }

    /// 暴露共享最新帧句柄（供合成器读取原始帧）。
    fn latest_arc(&self) -> Arc<Mutex<Option<Arc<VideoFrame>>>> { self.latest.clone() }
    /// 暴露新帧标志句柄（供合成器探测）。
    fn updated_arc(&self) -> Arc<AtomicBool> { self.updated.clone() }
    /// 设置采集节流间隔（毫秒）。
    fn set_capture_interval_ms(&self, ms: u64) { self.cap_interval_ms.store(ms, AOrdering::Relaxed); }
}

/// 静态帧源预览（本地图片 / 文本）：内容变化时后台生成一次 BGRA 帧并缓存，
/// 与 CamPreview / ScreenPreview 共享 `latest` / `updated` 协议，供 `composite_preview` 统一合成。
/// 常态零 CPU：只在内容签名变化时起一次性后台线程重绘，其余 tick 仅比较字符串 key。
struct StaticFramePreview {
    key: String,
    latest: Arc<Mutex<Option<Arc<VideoFrame>>>>,
    updated: Arc<AtomicBool>,
    _thread: Option<std::thread::JoinHandle<()>>,
}

impl StaticFramePreview {
    fn spawn(key: String, build: impl FnOnce() -> Result<VideoFrame, String> + Send + 'static) -> Self {
        let latest: Arc<Mutex<Option<Arc<VideoFrame>>>> = Arc::new(Mutex::new(None));
        let updated = Arc::new(AtomicBool::new(false));
        let latest_c = latest.clone();
        let updated_c = updated.clone();
        let log_key = key.clone();
        let thread = std::thread::Builder::new()
            .name("static-frame".into())
            .spawn(move || match build() {
                Ok(vf) => {
                    *latest_c.lock().unwrap() = Some(Arc::new(vf));
                    updated_c.store(true, AOrdering::Relaxed);
                }
                Err(e) => log::warn!("[StaticFramePreview] {} 生成失败: {}", log_key, e),
            })
            .ok();
        Self { key, latest, updated, _thread: thread }
    }

    fn latest_arc(&self) -> Arc<Mutex<Option<Arc<VideoFrame>>>> { self.latest.clone() }
    fn updated_arc(&self) -> Arc<AtomicBool> { self.updated.clone() }
}

/// 合成器：把当前活动场景下所有视频源（摄像头 / 屏幕 / 窗口 / 视频 / 图片 / 文本）**合成到一张图**。
///
/// - 输出尺寸固定为预览合成分辨率（16:9，典型显示尺寸）：每路源按其在 1920×1080 虚拟画布上的
///   (x, y, width, height) 摆放并最近邻采样——即「采集后什么样子就按真实显示比例画出来」，清晰不模糊，
///   也不像之前那样把 1080p 强缩到 360 导致糊。
/// - 单次遍历完成采样 + alpha=255 兜底（windows-capture 的 D3D 帧 alpha 可能为 0 → 黑屏）。
/// - 整张图只上传 GPU **1 次**，预览区只重绘这一块，主界面其余部分因 GPUI 保留模式缓存复用而零重绘。
///   这正是 OBS 预览低功耗的核心：N 路视频 → 1 张图 → 1 次上传/帧（此前是 N 路各自上传）。

impl PcpushApp {
    /// 输出帧率（fps）。激活态（直播 / 录制）取视频设置帧率，空闲预览态固定 8fps。
    /// 每次调用实时读取 `stream_fps`，用户改 30↔60 后下一 tick 立即生效——不写死帧率。
    pub fn output_fps(&self) -> u32 {
        if self.is_streaming || self.is_recording {
            self.stream_fps.max(1)
        } else {
            8
        }
    }

    /// 把所有屏幕采集源的节流间隔与当前激活态对齐：取「视频设置帧率」对应间隔
    /// （30fps→33ms、60fps→16ms），空闲预览态 8fps→125ms。由预览定时器每 tick 调用
    /// （幂等、原子 store 开销可忽略），天然覆盖直播/录制开、关、失败回退等全部切换路径。
    pub fn sync_screen_capture_interval(&self) {
        let fps = self.output_fps() as u64;
        let ms = (MS_PER_SEC / fps).max(8); // 下限 8ms，避免极端 fps 导致采集间隔过小
        for sp in self.screen_previews.values() {
            sp.set_capture_interval_ms(ms);
        }
        for wp in self.window_previews.values() {
            wp.set_capture_interval_ms(ms);
        }
    }

    /// 场景结构发生变化时调用：递增版本号，使预览合成器在「结构变化」时也重合成。
    /// 集中在此一处自增，避免散落 `scene_rev = ...` 导致漏置脏（回归风险）。
    fn bump_scene_rev(&mut self) {
        self.scene_rev = self.scene_rev.wrapping_add(1);
        // 结构变化即持久化场景布局（增删源/场景、显隐、锁定、排序、切场景、改名等）。
        crate::pcpush_ui::config::save_scenes(&self.scenes, &self.active_scene_id);
    }
}

pub fn composite_preview(app: &mut PcpushApp, want_preview: bool) -> Option<Arc<RenderImage>> {
    let scene = app.scenes.iter().find(|sc| sc.id == app.active_scene_id)?;
    // 收集视频源（含布局），并消费 updated 标志探测是否有新帧
    let mut video_srcs: Vec<(Arc<Mutex<Option<Arc<VideoFrame>>>>, f32, f32, f32, f32)> = Vec::new();
    let mut any_updated = false;
    for s in &scene.sources {
        if !s.visible { continue; }
        let (latest, updated) = match s.source_type {
            SourceType::Camera => {
                let Some(cp) = app.cam_previews.get(&s.id) else { continue };
                (cp.latest_arc(), cp.updated_arc())
            }
            SourceType::Screen => {
                let Some(sp) = app.screen_previews.get(&s.id) else { continue };
                (sp.latest_arc(), sp.updated_arc())
            }
            SourceType::Window => {
                let Some(wp) = app.window_previews.get(&s.id) else { continue };
                (wp.latest_arc(), wp.updated_arc())
            }
            SourceType::Image => {
                let Some(ip) = app.image_previews.get(&s.id) else { continue };
                (ip.latest_arc(), ip.updated_arc())
            }
            SourceType::Text => {
                let Some(tp) = app.text_previews.get(&s.id) else { continue };
                (tp.latest_arc(), tp.updated_arc())
            }
            #[cfg(feature = "live")]
            SourceType::Video => {
                let Some(vp) = app.video_previews.get(&s.id) else { continue };
                (vp.video.clone(), vp.updated.clone())
            }
            _ => continue,
        };
        // 消费式探测：任意一路有新帧才需要重绘
        if updated.swap(false, AOrdering::Relaxed) { any_updated = true; }
        video_srcs.push((latest, s.x, s.y, s.width as f32, s.height as f32));
    }
    // 空场景（删空源 / 全部隐藏）：标记 empty 且不合成、不渲染，让预览区显示深底。
    let empty = video_srcs.is_empty();
    app.last_composite_empty = empty;

    let active = app.is_streaming || app.is_recording;

    // 空场景：无可见视频源，不合成不发布，预览区显深底。
    if empty {
        app.last_composite_rev = app.scene_rev;
        return None;
    }

    // 是否本 tick 需要重新合成：场景结构变化 / 有新帧 / 尚无缓存帧（首次或分辨率切换后）。
    // 否则为静态画面：激活态下仍要 publish 以保持画布版本号前进（见下），但不重新合成，省 CPU。
    let need_composite = app.scene_rev != app.last_composite_rev
        || any_updated
        || app.last_bgra.is_none();

    if !need_composite {
        // 静态画面：仅 Arc 克隆复用上一帧再发布一次（零拷贝），画布版本号自增 →
        // 直播/录制引擎每 tick 都拿到帧，杜绝「静止画面 0 帧」。预览侧不重绘（返回 None）。
        if active {
            if let Some(b) = app.last_bgra.clone() {
                app.live_canvas.publish(b, app.stream_out_w, app.stream_out_h);
            }
        }
        return None;
    }

    // 输出尺寸固定为推流输出分辨率：预览与推流共用同一张画布（所见即所推，OBS 式单次合成）。
    let W = app.stream_out_w.max(1);
    let H = app.stream_out_h.max(1);
    // 复用合成缓冲：尺寸变化才重新分配；否则交给 compositor 原地清黑（仅 rgb，alpha 保持 255），
    // 避免每帧 `vec![0u8; W*H*4]` 反复申请/释放 ~3.6MB 大块，降低内存碎片与分配抖动。
    // 占位尺寸用 (0,0)，确保首次（或尺寸变化）进入时 buf.0 != W，必然走重新分配分支。
    let buf = app.composite_buf.get_or_insert_with(|| (0u32, 0u32, Vec::new()));
    if buf.0 != W || buf.1 != H {
        buf.0 = W; buf.1 = H;
        buf.2 = crate::compositor::new_composite_buffer(W, H);
    }
    // 锁住每源最新帧，构造合成器输入（guard 存活到 compose 结束，借用帧 data 零拷贝）。
    let guards: Vec<_> = video_srcs.iter()
        .map(|(latest, x, y, w, h)| (latest.lock().ok(), *x, *y, *w, *h))
        .collect();
    let mut sources: Vec<ComposeSource<'_>> = Vec::new();
    for (guard, x, y, w, h) in &guards {
        let Some(g) = guard else { continue };
        let Some(vf) = g.as_ref() else { continue };
        sources.push(ComposeSource {
            data: &vf.data, sw: vf.width as i32, sh: vf.height as i32,
            x: *x, y: *y, w: *w, h: *h,
        });
    }
    // P1/P2/P3：走合成后端管理器（D3D11 优先，失败自动降级 CPU，行为零变化）。
    // 先结束对 composite_buf 的借用，再借 compositor_manager（两个字段，互不冲突）。
    let out_buf = &mut buf.2;
    let _ = app.compositor_manager.compose(W, H, &sources, out_buf);
    let canvas_bgra: Vec<u8> = buf.2.clone();
    let img = match ImageBuffer::<ImageRgba<u8>, Vec<u8>>::from_raw(W, H, canvas_bgra) {
        Some(img) => img,
        None => return None,
    };
    // 缓存最近合成帧（一次 8MB 克隆，与旧实现 publish 处等价），静态时零拷贝重发。
    let arc_bgra = Arc::new(img.as_raw().to_vec());
    app.last_bgra = Some(arc_bgra.clone());
    // 发布到共享画布：仅激活态（直播/录制）才发布——空闲预览态无引擎在读这张画布，
    // publish 的整画布拷贝纯属白做；门控后空闲态每帧少一次大拷贝。
    // 引擎启动后最迟一个合成周期即拿到首帧，无感知延迟。
    if active {
        app.live_canvas.publish(arc_bgra, W, H);
    }
    app.last_composite_rev = app.scene_rev;
    // 预览按调用方 want_preview 节流（8fps）：被节流跳过的 tick 不构建 RenderImage，
    // 但画布已在上面 publish，录制/直播照常拿满帧率。
    if want_preview {
        Some(Arc::new(RenderImage::new(vec![ImageFrame::new(img)])))
    } else {
        None
    }
}

/// 单一低频后台心跳（~30fps 定时器，由 `PcpushApp::new` 启动一次）：
/// - 摄像头 / 屏幕采集：仅当存在活跃采集源时才轮询取帧（有新帧才 notify 重绘）；
/// - 音频监控生命周期编排：4Hz 足矣，且**绝不对根 app 调 notify**（电平表由各自独立实体自驱）；
/// - 实时 CPU 采样：1Hz 才 notify 一次刷新左上角读数。
///
/// 关键：不使用 `on_next_frame` 永续帧循环（那会强制整窗以刷新率 60fps 永不停、每帧做一遍轮询工作），
/// 改用 `smol::Timer` 低速定时器。无摄像头、电平静默时，除 1Hz 一次极轻的整窗重绘外，主线程近乎空闲，
/// 这是把 CPU 从 10%+ 压到 5% 内的核心改动（对齐 OBS：电平/预览持续跳动但整机占用 < 5%）。
fn spawn_background_tick(cx: &mut Context<PcpushApp>) {
    let weak = cx.entity().downgrade();
    cx.spawn(async move |_this, cx| {
        let mut tick: u32 = 0;
        let mut last_geom: Option<(i64, i64, i64, i64)> = None;
        loop {
            smol::Timer::after(Duration::from_millis(33)).await;
            let Some(app) = weak.upgrade() else { break };
            tick += 1;
            let _ = app.update(cx, |app, cx| {
                // ~4Hz 低频心跳块：仅做「生命周期编排」与采样，绝不每帧重绘整窗。
                if tick % 8 == 0 {
                    // 摄像头 / 屏幕预览实体 spawn / 回收（判定依据是「场景是否含视频源」，
                    // 否则预览永无从创建；具体取帧/重绘由预览实体自身独立驱动，见 preview_view.rs）。
                    if app.active_scene_has_video() {
                        app.poll_cameras(cx);
                    }
                    // 音频监控启停 / 音量同步：电平条由各自独立实体自驱，这里不触发整窗重绘。
                    app.poll_audio(cx);
                    app.sample_cpu();
                }
                // 1Hz 刷新左上角 CPU 读数（整窗重绘一次，开销可忽略）。与 4Hz 块解耦：
                // 旧实现把它嵌在 4Hz 块内、因 30 非 8 的整数倍而永不触发，这里是修复。
                if tick % 30 == 0 {
                    // 录制计时走字（状态栏 record_dur）。
                    match app.rec_start {
                        Some(start) if app.is_recording => {
                            let secs = start.elapsed().as_secs();
                            app.record_dur = format!(
                                "{:02}:{:02}:{:02}",
                                secs / 3600,
                                (secs % 3600) / 60,
                                secs % 60
                            );
                        }
                        _ => {
                            if app.record_dur != "00:00:00" {
                                app.record_dur = "00:00:00".into();
                            }
                        }
                    }
                    // 推流计时走字（状态栏 stream_dur）。
                    match app.stream_start {
                        Some(start) if app.is_streaming => {
                            let secs = start.elapsed().as_secs();
                            app.stream_dur = format!(
                                "{:02}:{:02}:{:02}",
                                secs / 3600,
                                (secs % 3600) / 60,
                                secs % 60
                            );
                        }
                        _ => {
                            if app.stream_dur != "00:00:00" {
                                app.stream_dur = "00:00:00".into();
                            }
                        }
                    }
                    // 同步直播引擎实时遥测快照（状态栏渲染用）。
                    #[cfg(feature = "live")]
                    if let Some(st) = &app.live_stats {
                        if let Ok(s) = st.lock() {
                            app.live_snapshot = Some(s.clone());
                        }
                    }
                    cx.notify();
                }
                // ~每 60s 记录一次进程内存 + 关键集合规模，用于追踪长运行内存增长（3GB 问题可观测）。
                // mem 来自 4Hz 的 sample_cpu（PrivateWorkingSetSize，MB），与任务管理器一致。
                if tick % 1800 == 0 {
                    let scene_sources: usize = app.scenes.iter().map(|s| s.sources.len()).sum();
                    // 【内存诊断】本地视频音频队列条目数 + 总字节（未推流时只 push 不 drain 的嫌疑源）。
                    #[cfg(feature = "live")]
                    let (audio_pkts, audio_bytes) = app.video_previews.values().fold((0usize, 0usize), |(n, b), h| {
                        match h.audio.lock() {
                            Ok(q) => (n + q.len(), b + q.iter().map(|p| p.data.len()).sum::<usize>()),
                            Err(_) => (n, b),
                        }
                    });
                    #[cfg(not(feature = "live"))]
                    let (audio_pkts, audio_bytes) = (0usize, 0usize);
                    let img_created = super::preview_view::DIAG_IMG_CREATED.load(std::sync::atomic::Ordering::Relaxed);
                    let img_dropped = super::preview_view::DIAG_IMG_DROPPED.load(std::sync::atomic::Ordering::Relaxed);
                    log::info!(
                        "[memwatch] mem={:.1}MB chat={} cam_previews={} screen_previews={} scenes={} scene_sources={} | audio_pkts={} audio_MB={:.1} img_created={} img_dropped={}",
                        app.mem,
                        app.messages.len(),
                        app.cam_previews.len(),
                        app.screen_previews.len(),
                        app.scenes.len(),
                        scene_sources,
                        audio_pkts,
                        audio_bytes as f64 / (1024.0 * 1024.0),
                        img_created,
                        img_dropped,
                    );
                }
                // ~2Hz 节流：持久化主窗口位置/尺寸（下次启动恢复，避免每次开在屏幕左上角）。
                // 仅在位置真正变化时才落盘，减少无谓写盘。
                if tick % 60 == 0 {
                    if let Some(h) = cx.windows().into_iter().next() {
                        if let Ok(b) = h.update(cx, |_v, w, _c| w.bounds()) {
                            let g = (
                                b.origin.x.as_f32().round() as i64,
                                b.origin.y.as_f32().round() as i64,
                                b.size.width.as_f32().round() as i64,
                                b.size.height.as_f32().round() as i64,
                            );
                            if last_geom != Some(g) {
                                last_geom = Some(g);
                                save_window_geom(g.0 as f64, g.1 as f64, g.2 as f64, g.3 as f64);
                            }
                        }
                    }
                }
            });
        }
    })
    .detach();
}

/// 拖拽监听的“单一真相”注册点。
///
/// ⚠️ 反模式（旧实现，会卡死）：在 mouse-move *事件* 处理函数里递归调用 on_mouse_event 续订。
/// 由于一帧内常到达多个 mouse-move 事件，每触发一次就新增一个监听器，监听器数量按帧
/// 指数膨胀，最终占满主线程 → 程序卡死（与“点击按钮无响应”同属事件循环阻塞）。
///
/// ✅ 正确做法：每个拖拽只注册一对（move + up）全局监听器，并通过 `on_next_frame`
/// **每帧仅续订一次**（on_next_frame 的回调本身每帧只触发一次）。这样无论一帧内到达多少
/// mouse-move 事件，监听器数量始终恒定（每帧 1 个 move + 1 个 up），拖拽结束（drag 为 None）即停止续订。
fn arm_drag(window: &mut Window, weak: gpui::WeakEntity<PcpushApp>) {
    // 全局 mouse-move：根据当前拖拽状态更新对应面板尺寸
    let move_weak = weak.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, _phase, _window, mcx| {
        if let Some(app) = move_weak.upgrade() {
            app.update(mcx, |app, cx| {
                if let Some((kk, start_cursor, start_size)) = app.drag {
                    let cur = if kk == DragKind::Bottom { ev.position.y.as_f32() } else { ev.position.x.as_f32() };
                    let delta = cur - start_cursor;
                    let next = match kk {
                        DragKind::Chat => (start_size - delta).clamp(200.0, 600.0),
                        DragKind::Bottom => (start_size - delta).clamp(140.0, 400.0),
                        DragKind::Scene => (start_size + delta).clamp(120.0, 360.0),
                        DragKind::Source => (start_size + delta).clamp(140.0, 480.0),
                        DragKind::Control => (start_size + delta).clamp(100.0, 280.0),
                        DragKind::Mixer => (start_size + delta).clamp(160.0, 400.0),
                    };
                    match kk {
                        DragKind::Chat => app.right_width = next,
                        DragKind::Bottom => app.bottom_height = next,
                        DragKind::Scene => app.scene_w = next,
                        DragKind::Source => app.source_w = next,
                        DragKind::Control => app.control_w = next,
                        DragKind::Mixer => app.mixer_w = next,
                    }
                    cx.notify();
                }
            });
        }
    });
    // 全局 mouse-up：松手即结束拖拽并持久化布局 / 场景
    let up_weak = weak.clone();
    window.on_mouse_event(move |_ev: &MouseUpEvent, _phase, _window, mcx| {
        if let Some(app) = up_weak.upgrade() {
            app.update(mcx, |app, _cx| {
                let mut persist_layout = false;
                let mut persist_scenes = false;
                if app.drag.is_some() {
                    app.drag = None;
                    persist_layout = true;
                }
                // 源拖动（移动/缩放）结束：清除 drag_state 并落盘场景布局
                // （高频 update_source_rect 不落盘，此处松手收尾一次，避免位置/尺寸丢失）
                if app.drag_state.is_some() {
                    app.drag_state = None;
                    persist_scenes = true;
                }
                if persist_layout { app.persist_layout(); }
                if persist_scenes { crate::pcpush_ui::config::save_scenes(&app.scenes, &app.active_scene_id); }
            });
        }
    });
    // 关键：用 on_next_frame 每帧只续订一次，且拖拽未结束才续订
    window.on_next_frame(move |window, mcx| {
        let active = weak.upgrade().map_or(false, |a| a.read(mcx).drag.is_some());
        if active {
            arm_drag(window, weak.clone());
        }
    });
}

// ════════════ THEME ════════════
pub const BG_PRIMARY:    u32 = 0x1a1a2e;
pub const BG_SECONDARY:  u32 = 0x16213e;
pub const BG_INPUT:      u32 = 0x1e2a4a;
pub const BG_ACTIVE:     u32 = 0x3a4a6c;
pub const BG_DANGER:     u32 = 0xe74c3c;
pub const BG_SUCCESS:    u32 = 0x2ecc71;
pub const BG_WARNING:    u32 = 0xf39c12;

// 控制按钮三态伴生色（hover 加深 ~8%，active 加深 ~15%）——语义色只调明度不换色相。
// 派生自 BG_SUCCESS / BG_DANGER / BG_INPUT，改主色时同步调整这里。
pub const BG_SUCCESS_HOVER:  u32 = 0x29b765;
pub const BG_SUCCESS_ACTIVE: u32 = 0x239a55;
pub const BG_DANGER_HOVER:   u32 = 0xd44637;
pub const BG_DANGER_ACTIVE:  u32 = 0xc0392b;
pub const BG_INPUT_ACTIVE:   u32 = 0x16203a;

pub const TEXT_PRIMARY:  u32 = 0xecf0f1;
pub const TEXT_SECONDARY:u32 = 0xbdc3c7;
pub const TEXT_MUTED:    u32 = 0x7f8c8d;

pub const BORDER:        u32 = 0x2c3e6b;
pub const ACCENT:        u32 = 0x3498db;
pub const ACCENT_HOVER:  u32 = 0x5dade2;
pub const BG_HOVER:      u32 = 0x223152;

/// 预览舞台底色：深色下为近黑，浅色下映射为中性浅灰 `#e5e5e5` 以衬托炭黑画布边框。
pub const PREVIEW_BG:    u32 = 0x0a0a14;

/// 聊天记录保留上限：超出后丢弃最早的，避免长直播弹幕/系统消息持续 push 导致 `messages` 只增不减、内存线性上涨。
const MAX_CHAT_MESSAGES: usize = 500;

// 混音器音量滑块配色：gpui-component 的 Slider 用同一个 bar_color 画「已填充」(1.0)
// 与「未填充轨道」(0.2)，选较亮的蓝灰可让右侧未填充槽在深色面板上仍清晰可见。
pub const SLIDER_BAR:    u32 = 0x88b8ec;

pub const TITLEBAR_H:    f32 = 36.0;
pub const STATUSBAR_H:   f32 = 25.0;
pub const BOTTOMBAR_H:   f32 = 180.0;
pub const RIGHT_W:       f32 = 300.0;

fn src_dot(t: &SourceType) -> Rgba {
    match t {
        SourceType::Camera  => rgb(0x2980b9),
        SourceType::Audio   => rgb(0x27ae60),
        SourceType::Video   => rgb(0x8e44ad),
        SourceType::Image   => rgb(0xe67e22),
        SourceType::Text    => rgb(0xf1c40f),
        SourceType::Browser => rgb(0x1abc9c),
        SourceType::Window  => rgb(0xe91e63),
        SourceType::Screen  => rgb(0xe74c3c),
        SourceType::Mic         => rgb(0x16a085),
        SourceType::SystemAudio => rgb(0x2c9e6b),
        SourceType::Game        => rgb(0x9b59b6),
        SourceType::Color       => rgb(0x95a5a6),
        SourceType::Scene       => rgb(0x34495e),
        SourceType::AiAvatar    => rgb(0xe84393),
    }
}

/// 源类型左侧图标：摄像头/屏幕采集用语义图标（随类型色着色），其余类型保留彩色圆点兜底。
fn src_type_icon(t: &SourceType, muted: bool) -> AnyElement {
    let c = if muted { rgb(TEXT_MUTED) } else { src_dot(t) };
        match t {
            SourceType::Camera => Icon::empty().path("icons/camera.svg").text_color(c).size(px(15.0)).into_any_element(),
            SourceType::Screen => Icon::empty().path("icons/monitor.svg").text_color(c).size(px(15.0)).into_any_element(),
            SourceType::Mic => Icon::empty().path("icons/mic.svg").text_color(c).size(px(15.0)).into_any_element(),
            SourceType::SystemAudio => Icon::empty().path("icons/volume-2.svg").text_color(c).size(px(15.0)).into_any_element(),
            _ => div().w(px(10.0)).h(px(10.0)).rounded_sm().bg(c).flex_shrink_0().into_any_element(),
        }
}

/// 菜单里每个源类型对应的图标（全部用语义图标，含 gpui-component 自带与补充 SVG）。
fn menu_icon(t: SourceType) -> Icon {
    let c = src_dot(&t);
    match t {
        SourceType::Camera => Icon::empty().path("icons/camera.svg").text_color(c),
        SourceType::Screen => Icon::empty().path("icons/monitor.svg").text_color(c),
        SourceType::Window => Icon::empty().path("icons/window.svg").text_color(c),
        SourceType::Game   => Icon::empty().path("icons/gamepad.svg").text_color(c),
        SourceType::Video  => Icon::empty().path("icons/film.svg").text_color(c),
        SourceType::Image  => Icon::empty().path("icons/image.svg").text_color(c),
        SourceType::Text   => Icon::empty().path("icons/type.svg").text_color(c),
        SourceType::Browser => Icon::new(IconName::Globe).text_color(c),
        SourceType::Mic      => Icon::empty().path("icons/mic.svg").text_color(c),
        SourceType::SystemAudio => Icon::empty().path("icons/volume-2.svg").text_color(c),
        SourceType::Color   => Icon::new(IconName::Palette).text_color(c),
        SourceType::Scene   => Icon::empty().path("icons/layers.svg").text_color(c),
        SourceType::AiAvatar => Icon::new(IconName::Bot).text_color(c),
        SourceType::Audio   => Icon::empty().path("icons/volume-2.svg").text_color(c),
    }
}

/// 各源类型创建时的默认名称与画布尺寸（音频类尺寸仅作占位）。
fn default_src(t: &SourceType, n: usize) -> (String, u32, u32) {
    let (base, w, h) = match t {
        SourceType::Camera  => ("摄像头", 640, 480),
        SourceType::Audio   => ("音频", 320, 80),
        SourceType::Video   => ("本地视频", 640, 360),
        SourceType::Image   => ("本地图片", 800, 600),
        SourceType::Text    => ("文本", 600, 160),
        SourceType::Browser => ("浏览器源", 800, 600),
        SourceType::Window  => ("窗口采集", 1280, 720),
        SourceType::Screen  => ("屏幕采集", 1920, 1080),
        SourceType::Mic         => ("麦克风", 320, 80),
        SourceType::SystemAudio => ("系统声音", 320, 80),
        SourceType::Game        => ("游戏采集", 1280, 720),
        SourceType::Color       => ("色源", 1920, 1080),
        SourceType::Scene       => ("嵌套场景", 1280, 720),
        SourceType::AiAvatar    => ("AI数字人", 480, 640),
    };
    // 首位（n==1）不带数字；第二位起直接拼序号（摄像头 / 摄像头2 / 摄像头3 ...）
    let name = if n <= 1 { base.to_string() } else { format!("{}{}", base, n) };
    (name, w, h)
}

// ════════════ STATE ════════════
pub struct PcpushApp {
    right_width: f32, bottom_height: f32,
    scene_w: f32, source_w: f32, control_w: f32,
    drag: Option<(DragKind, f32, f32)>,
    pub is_streaming: bool, pub is_recording: bool,
    pub is_logged_in: bool, pub user_name: String,
    pub account: String, pub token: String,
    pub active_room: Option<ActiveRoom>, pub push_urls: PushUrls, pub custom_push_urls: Vec<PushUrlEntry>, pub push_env: String,
    chat_tab: u8,
    scenes: Vec<PcpushScene>, active_scene_id: String, active_source_id: Option<String>,
    messages: Vec<ChatMessage>, announcement: String,
    chat_input: Option<Entity<InputState>>,
    online: usize, msg_count: usize,
    cpu: f64, mem: f64,
    stream_dur: String, record_dur: String,
    /// 推流开始时刻（用于状态栏 stream_dur 走字；None=未在推流）
    stream_start: Option<std::time::Instant>,
    /// 直播引擎实时遥测快照（引擎 Arc，供 1Hz 心跳读取；非 live 构建下恒为 None）
    live_stats: Option<Arc<Mutex<StreamSnapshot>>>,
    /// 状态栏渲染用的遥测克隆副本（每 1Hz 从 live_stats 同步）
    live_snapshot: Option<StreamSnapshot>,
    /// 源面板「+」添加菜单是否展开
    src_menu_open: bool,
    /// 「+」点击处的屏幕坐标，用作浮层锚点
    src_menu_pos: Point<Pixels>,
    /// 源项右键菜单（手动浮层）
    ctx_menu: Option<CtxMenuState>,
    /// 正在重命名的源 id（inline 编辑）
    renaming_source_id: Option<String>,
    rename_ent: Option<Entity<InputState>>,
    /// 重命名输入框失焦时的提交订阅（仅作 Tab/键盘切焦点的补充；
    /// 主路径「点外部提交」由合并容器上的 on_mouse_down_out 负责）。
    rename_blur_sub: Option<Subscription>,
    /// 启动拉取推流 URL 失败时的提示（状态栏显示，提示用户当前用的是旧 URL）。
    notice: Option<String>,
    /// 预览区源拖拽/缩放进行中状态
    drag_state: Option<DragState>,
    /// P4 OBS 对齐：鼠标悬停命中的源 id（画蓝色 hover 框，无手柄；选中态仍走 active_source_id）。
    hover_source_id: Option<String>,
    /// 摄像头源预览：source_id → CamPreview（持有 CameraCapture + 最新帧）
    cam_previews: HashMap<String, CamPreview>,
    /// 预览画布（合成器单图）实体：整条预览流水线只有这一个实体，按 ~8fps 把各视频源
    /// 合成为一张图并上传，仅重绘自身。取代此前「每路视频一个预览实体」的 N 次上传方案。
    preview_canvas: Option<Entity<PreviewCanvasView>>,
    /// 预览框真实像素尺寸（由主 render 依据窗口 content size 与布局常量算出，每帧刷新）。
    /// 合成器据此 1:1 输出，避免写死 1280×720 再被 GPU 拉伸导致的糊；也满足「原生尺寸、不降采样」。
    preview_box_size: Size<Pixels>,
    /// 预览缩放档位（FitWindow / 历史 Canvas 档，持久化到 prefs.json）。
    preview_scale_mode: PreviewScaleMode,
    /// 预览区右键一级菜单浮层（复用 CtxMenuState，source_id 固定为空表示预览区菜单）。
    preview_scale_menu: Option<CtxMenuState>,
    /// 缩放至画布档：视口平移偏移（像素，画布 1:1 坐标）与缩放倍率（1.0=100%）。
    canvas_pan_x: f32,
    canvas_pan_y: f32,
    canvas_zoom: f32,
    /// 空格 + 左键拖拽平移的起点：(起始鼠标 x/y, 起始 pan x/y)。
    canvas_pan_drag: Option<(f32, f32, f32, f32)>,
    /// 启动恢复为画布档时，构造期只有默认预览框尺寸，需首帧拿到真实尺寸后再居中。
    canvas_view_pending_center: bool,
    /// 空格键是否按下（用于画布档的平移手势；由输入框之外的捕获订阅维护）。
    canvas_space_down: bool,
    /// 预览框视口左上角在窗口坐标中的位置（render 期间按布局算好，供滚轮缩放锚点用）。
    preview_box_origin_x: f32,
    preview_box_origin_y: f32,
    /// 屏幕采集源预览：source_id → ScreenPreview（持有 ScreenCapture + 最新帧）
    screen_previews: HashMap<String, ScreenPreview>,
    /// 窗口采集源预览：source_id → ScreenPreview（复用 WGC Handler 按 HWND 采集）
    window_previews: HashMap<String, ScreenPreview>,
    /// 本地图片静态帧缓存：source_id → StaticFramePreview
    image_previews: HashMap<String, StaticFramePreview>,
    /// 文本静态帧缓存：source_id → StaticFramePreview
    text_previews: HashMap<String, StaticFramePreview>,
    /// 本地视频源预览：source_id → VideoFileHandle（ffmpeg 解码线程 + 最新帧 + 音频队列）
    #[cfg(feature = "live")]
    video_previews: HashMap<String, VideoFileHandle>,
    /// 共享合成画布（OBS 式单次采集+单次合成：预览与推流共用同一张图）
    live_canvas: Arc<LiveCanvas>,
    /// 合成器复用缓冲（W, H, BGRA 像素）：按输出分辨率一次性分配，每帧原地清黑+覆写，
    /// 避免 `composite_preview` 每帧 `vec![0u8; W*H*4]` 反复申请/释放 ~3.6MB 大块，减少内存碎片与分配抖动。
    composite_buf: Option<(u32, u32, Vec<u8>)>,
    /// P1/P2/P3：合成后端管理器（D3D11 优先，失败自动降级 CPU，推流不中断）。
    compositor_manager: CompositorManager,
    /// 场景结构版本号：任何改动场景源集合/可见性/布局/选场景/合成分辨率的操作都 +1，
    /// 让预览合成器在「结构变化」时也重合成（解决删空源后旧画面残留）。
    scene_rev: u64,
    /// 合成器上次合成时的场景版本号；相等且无新帧则不重合成（省 CPU）。
    last_composite_rev: u64,
    /// 上次合成判定：当前活动场景是否无可见视频源（删空/全隐藏）。预览侧据此把 frame 置 None。
    pub(crate) last_composite_empty: bool,
    /// 上一合成帧的 BGRA 缓存（Arc 共享）：激活态（直播/录制）下静态画面不重新合成，
    /// 直接复用该 Arc 再 publish 一次（仅 Arc 克隆 + 版本号 +1，零 8MB 拷贝），让画布版本号
    /// 持续自增，杜绝「静止画面录制/直播 0 帧」；同时作为 LiveCanvas::publish 的零拷贝数据源。
    last_bgra: Option<Arc<Vec<u8>>>,
    /// 推流输出分辨率（合成器与编码器统一用此分辨率；所见即所推）
    pub stream_out_w: u32,
    pub stream_out_h: u32,
    /// 推流引擎句柄（仅 live feature 下存在）
    #[cfg(feature = "live")]
    stream_engine: Option<StreamingEngine>,
    /// 独立录制引擎句柄（仅 live feature 下存在；未开播时由 toggle_record 启动/停止）。
    #[cfg(feature = "live")]
    rec_engine: Option<crate::streaming::recorder_engine::RecorderEngine>,
    /// 录制计时起点（用于状态栏 record_dur 走字；None=未在录制）。
    rec_start: Option<std::time::Instant>,
    /// 音频源实时监控：id → AudioMonitor（cpal 后台流，持续写入电平）。
    /// key 兼容「全局混音通道 id」与「源面板音频源 id」。
    audio_monitors: HashMap<String, AudioMonitor>,
    /// 启动失败的音频监控 id（设备不存在 / 无回环设备等），避免每帧重试枚举设备浪费 CPU。
    audio_monitor_failed: HashSet<String>,
    /// 全局混音器通道（麦克风 / 系统声音常驻，切场景不中断）。
    audio_channels: Vec<AudioChannel>,
    /// 混音器每通道的音量滑块状态：id → SliderState。
    audio_sliders: HashMap<String, Entity<SliderState>>,
    /// 混音器通道三点菜单浮层（重命名 / 滤镜 / 设置）。
    audio_menu: Option<CtxMenuState>,
    /// 右上角头像/账户下拉菜单浮层（退出登录 / 账户信息）。
    account_menu: Option<CtxMenuState>,
    /// 每路通道的电平表独立实体（自驱刷新，只重绘自身，不触发整窗重绘）。
    audio_meter_views: HashMap<String, Entity<AudioMeterView>>,
    /// CPU 采样状态（仅用于左上角实时 CPU% 显示，方便核对功耗优化效果）。
    cpu_last: Option<(i64, std::time::Instant)>,
    /// 混音器面板宽度（固定，不随 divider 拖动 / 不持久化）。
    mixer_w: f32,
    /// 输出帧率（fps），视频项设置，写入 StreamingConfig。
    pub stream_fps: u32,
    /// 混音采样率（Hz），音频项设置。
    pub audio_mix_rate: u32,
    /// 混音声道数，音频项设置。
    pub audio_mix_channels: u16,
    // ── 推流编码参数（视频编码参数 / 音频编码设置；下次开播生效）──
    pub video_encoder: String,
    pub rate_control: String,
    pub keyframe_interval: u32,
    pub cpu_preset: String,
    pub video_profile: String,
    pub video_tune: String,
    pub x264_options: String,
    pub audio_encoder: String,
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    // ── 硬件编码器专属参数（仅硬件编码器生效）──
    pub hw_preset: String,
    pub hw_tune: String,
    // ── 录制设置（录制参数 / 视频编码参数 / 音频编码参数；下次录制生效）──
    pub rec_format: String,
    pub rec_path: String,
    // 录制编码模式（视频/音频各自独立）：自动 | 自定义编码 | 使用直播编码器
    pub rec_video_enc_mode: String,
    pub rec_audio_enc_mode: String,
    pub rec_video_encoder: String,
    pub rec_rate_control: String,
    pub rec_keyframe_interval: u32,
    pub rec_cpu_preset: String,
    pub rec_video_profile: String,
    pub rec_video_tune: String,
    pub rec_x264_options: String,
    pub rec_audio_encoder: String,
    pub rec_video_bitrate_kbps: u32,
    pub rec_audio_bitrate_kbps: u32,
    pub rec_hw_preset: String,
    pub rec_hw_tune: String,
    /// 自动重连策略（持久化到 prefs.json；下次开播生效）。
    pub reconnect: ReconnectPolicy,
    /// 录制开关（与直播引擎线程共享；true=录制中）。UI 的 is_recording 与之同步。
    pub rec_flag: Arc<AtomicBool>,
    /// 混音增益状态（实时供引擎线程读取：各源音量/静音）。
    audio_gain: Arc<Mutex<AudioGainState>>,
}

impl PcpushApp {
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_input.is_some() { return; }
        self.chat_input = Some(cx.new(|cx| InputState::new(window, cx).placeholder("输入弹幕...").submit_on_enter(true)));
    }

    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = load_session();
        let layout = session.as_ref().map(|s| {
            (s.right_width, s.bottom_height, s.scene_w, s.source_w, s.control_w)
        }).unwrap_or((RIGHT_W, BOTTOMBAR_H, 180.0, 200.0, 140.0));
        let (is_logged_in, user_name, account, token, active_room, push_urls, push_env) = match &session {
            Some(s) => (
                s.status,
                if s.status { s.account.clone() } else { String::new() },
                s.account.clone(),
                s.token.clone(),
                if s.status && s.room_id > 0 { Some(ActiveRoom { id: s.room_id, name: s.room_name.clone() }) } else { None },
                s.push_urls.clone(),
                s.env.clone(),
            ),
            None => (false, String::new(), String::new(), String::new(), None, PushUrls::default(), "production".into()),
        };
        // 本地自定义推流地址（与登录态解耦，未登录也持久化）
        let custom_push_urls = load_custom_push_urls();
        // 预览画布（合成器单图）实体：整条预览流水线只有一个，自驱 ~8fps 合成各视频源。
        let app_weak = cx.entity().downgrade();

        // 后台预加载 ffmpeg：首次加载 7 个共享 DLL 较重，放到非 UI 线程。
        // 这样点击「开始直播 / 录制」时 init_ffmpeg 已是 Once 后的空操作，
        // 不再在 UI 线程同步加载 DLL、卡住事件循环触发系统忙光标（IDC_APPSTARTING）。
        #[cfg(feature = "live")]
        {
            std::thread::spawn(|| {
                let _ = crate::streaming::init_ffmpeg();
            });
        }
        // 内联重命名：回车提交 / Esc 取消（仅当处于重命名态）。与「失焦提交」互补，
        // 让输入框在编辑期间稳定聚焦，不会被任何命中框误判关掉。
        {
            let w = app_weak.clone();
            App::on_action(cx, move |_a: &Enter, cx: &mut App| {
                if let Some(e) = w.upgrade() {
                    e.update(cx, |app, cx| { if app.renaming_source_id.is_some() { app.commit_rename(cx); } });
                }
            });
            let w = app_weak.clone();
            App::on_action(cx, move |_a: &Escape, cx: &mut App| {
                if let Some(e) = w.upgrade() {
                    e.update(cx, |app, cx| { if app.renaming_source_id.is_some() { app.cancel_rename(cx); } });
                }
            });
        }
        let preview_canvas = cx.new({
            let app_weak = app_weak.clone();
            move |cx| {
                let v = PreviewCanvasView::new(app_weak.clone());
                PreviewCanvasView::start(app_weak.clone(), cx);
                v
            }
        });

            // 启动拉取：已登录且已选房间 → 重新向服务器拉取推流 URL（覆盖本地缓存的旧值）。
        // 若 token 已过期 → 弹框提示「登录时间太长，请重新登录」，由用户手动重新登录。
        if is_logged_in && active_room.is_some() {
            let room_id = active_room.as_ref().unwrap().id;
            let room_name = active_room.as_ref().unwrap().name.clone();
            ensure_push_urls(app_weak.clone(), room_id, room_name, account.clone(), token.clone(), cx);
        }

        // 视频/音频输出设置（持久化于 Session，缺省回退）
        let out_w = session.as_ref().map(|s| s.out_w).unwrap_or(1280);
        let out_h = session.as_ref().map(|s| s.out_h).unwrap_or(720);
        let out_fps = session.as_ref().map(|s| s.stream_fps).unwrap_or(30);
        let preview_scale_mode = PreviewScaleMode::from_u8(session.as_ref().map(|s| s.preview_scale_mode).unwrap_or(0));
        let out_sr = session.as_ref().map(|s| s.audio_mix_rate).unwrap_or(44100);
        let out_ch = session.as_ref().map(|s| s.audio_mix_channels).unwrap_or(2);

        // 推流编码参数（持久化于 Session，缺省回退）
        let video_encoder = session.as_ref().map(|s| s.video_encoder.clone()).unwrap_or_else(|| "libx264".to_string());
        let rate_control = session.as_ref().map(|s| s.rate_control.clone()).unwrap_or_else(|| "CBR".to_string());
        let keyframe_interval = session.as_ref().map(|s| s.keyframe_interval).unwrap_or(2);
        let cpu_preset = session.as_ref().map(|s| s.cpu_preset.clone()).unwrap_or_else(|| "medium".to_string());
        let video_profile = session.as_ref().map(|s| s.video_profile.clone()).unwrap_or_else(|| "main".to_string());
        let video_tune = session.as_ref().map(|s| s.video_tune.clone()).unwrap_or_else(|| "film".to_string());
        let x264_options = session.as_ref().map(|s| s.x264_options.clone()).unwrap_or_else(|| "bframes=0".to_string());
        let audio_encoder = session.as_ref().map(|s| s.audio_encoder.clone()).unwrap_or_else(|| "aac".to_string());
        let video_bitrate = session.as_ref().map(|s| s.video_bitrate_kbps).unwrap_or(2500);
        let audio_bitrate = session.as_ref().map(|s| s.audio_bitrate_kbps).unwrap_or(48);
        let hw_preset = session.as_ref().map(|s| s.hw_preset.clone()).unwrap_or_else(|| "p4（默认）".to_string());
        let hw_tune = session.as_ref().map(|s| s.hw_tune.clone()).unwrap_or_else(|| "hq".to_string());

        // 录制设置（持久化于 Session，缺省回退；视频/音频编码模式默认为「自定义编码」，相互独立）
        let rec_format = session.as_ref().map(|s| s.rec_format.clone()).unwrap_or_else(|| "MP4".to_string());
        let rec_path = session.as_ref().map(|s| s.rec_path.clone()).unwrap_or_else(|| crate::pcpush_ui::config::default_rec_dir());
        let rec_video_enc_mode = session.as_ref().map(|s| s.rec_video_enc_mode.clone()).unwrap_or_else(|| "自定义编码".to_string());
        let rec_audio_enc_mode = session.as_ref().map(|s| s.rec_audio_enc_mode.clone()).unwrap_or_else(|| "自定义编码".to_string());
        let rec_video_encoder = session.as_ref().map(|s| s.rec_video_encoder.clone()).unwrap_or_else(|| "libx264".to_string());
        let rec_rate_control = session.as_ref().map(|s| s.rec_rate_control.clone()).unwrap_or_else(|| "CBR".to_string());
        let rec_keyframe_interval = session.as_ref().map(|s| s.rec_keyframe_interval).unwrap_or(2);
        let rec_cpu_preset = session.as_ref().map(|s| s.rec_cpu_preset.clone()).unwrap_or_else(|| "medium".to_string());
        let rec_video_profile = session.as_ref().map(|s| s.rec_video_profile.clone()).unwrap_or_else(|| "main".to_string());
        let rec_video_tune = session.as_ref().map(|s| s.rec_video_tune.clone()).unwrap_or_else(|| "film".to_string());
        let rec_x264_options = session.as_ref().map(|s| s.rec_x264_options.clone()).unwrap_or_else(|| "bframes=0".to_string());
        let rec_audio_encoder = session.as_ref().map(|s| s.rec_audio_encoder.clone()).unwrap_or_else(|| "aac".to_string());
        let rec_video_bitrate = session.as_ref().map(|s| s.rec_video_bitrate_kbps).unwrap_or(2500);
        let rec_audio_bitrate = session.as_ref().map(|s| s.rec_audio_bitrate_kbps).unwrap_or(48);
        let rec_hw_preset = session.as_ref().map(|s| s.rec_hw_preset.clone()).unwrap_or_else(|| "p4（默认）".to_string());
        let rec_hw_tune = session.as_ref().map(|s| s.rec_hw_tune.clone()).unwrap_or_else(|| "hq".to_string());
        let reconnect = session.as_ref().map(|s| s.reconnect).unwrap_or_default();

        // 场景布局持久化：优先加载 scenes.json；无文件/损坏时回落到内置默认场景（首次启动体验不变）。
        let (scenes_init, active_scene_init) = match crate::pcpush_ui::config::load_scenes() {
            Some(d) => {
                // 校验活动场景 id：若指向已被删除的场景，回落到第一个有效场景
                let aid = if d.scenes.iter().any(|s| s.id == d.active_scene_id) {
                    d.active_scene_id
                } else {
                    d.scenes.first().map(|s| s.id.clone()).unwrap_or_else(|| "s1".into())
                };
                (d.scenes, aid)
            }
            None => (
                vec![
                    PcpushScene { id: "s1".into(), name: "场景 1".into(), sources: vec![
                        PcpushSource { id: "src1".into(), name: "摄像头".into(), source_type: SourceType::Camera, visible: true, locked: false, x: 0.0, y: 0.0, width: 640, height: 480, config: serde_json::Value::Null },
                    ]},
                    PcpushScene { id: "s2".into(), name: "场景 2".into(), sources: vec![] },
                ],
                "s1".into(),
            ),
        };
        let mut app_self = Self {
            right_width: layout.0, bottom_height: layout.1,
            scene_w: layout.2, source_w: layout.3, control_w: layout.4,
            drag: None,
            notice: None,
            is_streaming: false, is_recording: false,
            is_logged_in, user_name,
            account, token,
            active_room, push_urls, custom_push_urls: custom_push_urls.clone(), push_env,
            chat_tab: 0,
            scenes: scenes_init,
            active_scene_id: active_scene_init, active_source_id: None,
            messages: vec![
                ChatMessage { id: "m1".into(), msg_type: MessageType::Notice, user: "系统".into(), content: "欢迎来到直播间！".into(), time: "12:30".into() },
                ChatMessage { id: "m2".into(), msg_type: MessageType::Chat, user: "观众001".into(), content: "主播好！".into(), time: "12:31".into() },
                ChatMessage { id: "m3".into(), msg_type: MessageType::Chat, user: "观众002".into(), content: "画质清晰".into(), time: "12:32".into() },
            ],
            announcement: String::new(), chat_input: None,
            online: 128, msg_count: 3,
            cpu: 0.0, mem: 0.0,
            stream_dur: "00:00:00".into(), record_dur: "00:00:00".into(),
            stream_start: None,
            live_stats: None,
            live_snapshot: None,
            src_menu_open: false,
            src_menu_pos: Point::default(),
            ctx_menu: None,
            renaming_source_id: None,
            rename_ent: None,
            rename_blur_sub: None,
            drag_state: None,
            hover_source_id: None,
            cam_previews: HashMap::new(),
            preview_canvas: Some(preview_canvas),
            preview_box_size: Size::new(px(1280.0), px(720.0)),
            preview_scale_mode,
            preview_scale_menu: None,
            canvas_pan_x: 0.0,
            canvas_pan_y: 0.0,
            canvas_zoom: 1.0,
            canvas_pan_drag: None,
            canvas_view_pending_center: preview_scale_mode == PreviewScaleMode::Canvas,
            canvas_space_down: false,
            preview_box_origin_x: 0.0,
            preview_box_origin_y: 0.0,
            screen_previews: HashMap::new(),
            window_previews: HashMap::new(),
            image_previews: HashMap::new(),
            text_previews: HashMap::new(),
            #[cfg(feature = "live")]
            video_previews: HashMap::new(),
            live_canvas: LiveCanvas::new(out_w, out_h),
            composite_buf: None,
            compositor_manager: CompositorManager::new(out_w, out_h),
            scene_rev: 0,
            last_composite_rev: 0,
            last_composite_empty: false,
            last_bgra: None,
            stream_out_w: out_w,
            stream_out_h: out_h,
            #[cfg(feature = "live")]
            stream_engine: None,
            #[cfg(feature = "live")]
            rec_engine: None,
            rec_start: None,
            audio_monitors: HashMap::new(),
            audio_monitor_failed: HashSet::new(),
            audio_channels: vec![
                AudioChannel { id: "gmic".into(), name: "麦克风".into(), source_type: SourceType::Mic, device: String::new(), volume: 50.0, muted: false },
                AudioChannel { id: "gsys".into(), name: "系统声音".into(), source_type: SourceType::SystemAudio, device: String::new(), volume: 50.0, muted: false },
            ],
            audio_sliders: HashMap::new(),
            audio_menu: None,
            account_menu: None,
            audio_meter_views: HashMap::new(),
            cpu_last: None,
            mixer_w: 240.0,
            stream_fps: out_fps,
            audio_mix_rate: out_sr,
            audio_mix_channels: out_ch,
            video_encoder,
            rate_control,
            keyframe_interval,
            cpu_preset,
            video_profile,
            video_tune,
            x264_options,
            audio_encoder,
            video_bitrate_kbps: video_bitrate,
            audio_bitrate_kbps: audio_bitrate,
            hw_preset,
            hw_tune,
            // ── 录制设置 ──
            rec_format,
            rec_path,
            rec_video_enc_mode,
            rec_audio_enc_mode,
            rec_video_encoder,
            rec_rate_control,
            rec_keyframe_interval,
            rec_cpu_preset,
            rec_video_profile,
            rec_video_tune,
            rec_x264_options,
            rec_audio_encoder,
            rec_video_bitrate_kbps: rec_video_bitrate,
            rec_audio_bitrate_kbps: rec_audio_bitrate,
            rec_hw_preset,
            rec_hw_tune,
            reconnect,
            rec_flag: Arc::new(AtomicBool::new(false)),
            audio_gain: Arc::new(Mutex::new(AudioGainState::default())),
        };

        // 用默认通道初始化混音增益表（引擎实时读取：各源音量/静音）
        {
            let mut g = app_self.audio_gain.lock().unwrap();
            for c in &app_self.audio_channels {
                g.per_source.insert(c.id.clone(), (c.volume, c.muted));
            }
        }

        // 启动单一低频后台心跳（摄像头取帧 + 音频监控编排 + CPU 采样）。
        spawn_background_tick(cx);

        app_self
    }

    /// 开始/停止直播：真正启动或停止推流引擎（OBS 式管线）。
    /// 引擎复用 UI 已持有的采集与共享画布，绝不在引擎内二次开摄像头/屏幕。
    fn toggle_stream(&mut self, cx: &mut Context<Self>) {
        self.is_streaming = !self.is_streaming;
        #[cfg(feature = "live")]
        {
            if self.is_streaming {
                // 防御：若上一次推流引擎因异常未回收，先强制回收，避免重复打开 ffmpeg muxer 导致内存翻倍。
                // 线程回收（join）放到后台，避免阻塞点击处理。
                if let Some(old) = self.stream_engine.take() {
                    std::thread::spawn(move || {
                        let mut old = old;
                        old.stop_and_join(std::time::Duration::from_secs(5));
                    });
                }
                // 若独立录制正在跑，开播前先停掉，避免音源（麦克风/系统声音）被两边重复打开。
                if let Some(reng) = self.rec_engine.take() {
                    std::thread::spawn(move || {
                        let mut reng = reng;
                        reng.stop_and_join(std::time::Duration::from_secs(5));
                    });
                    self.is_recording = false;
                    self.rec_flag.store(false, AOrdering::Relaxed);
                    self.rec_start = None;
                }
                // 构造录制参数快照（录制绑定在直播会话内，随引擎启动传入；
                // 录制开关由共享原子标志 rec_flag 驱动，可中途开关）。
                let rec_params = self.build_recording_params();
                match self.build_stream_config() {
                    Some(cfg) => match StreamingEngine::start(cfg, self.live_canvas.clone(), self.audio_gain.clone(), Some(rec_params)) {
                        Ok(eng) => {
                            let st = eng.status.clone();
                            let stats = eng.stats.clone();
                            self.stream_engine = Some(eng);
                            self.stream_start = Some(std::time::Instant::now());
                            self.live_stats = Some(stats);
                            self.notice = None;
                            log::info!("[toggle_stream] 推流已启动，等待服务器连接确认...");
                            // 后台轮询真实连接状态：连上则提示"已连接"，失败则回退按钮并提示原因。
                            let app_weak = cx.weak_entity();
                            cx.spawn(async move |_this, cx| {
                                let mut waited: u64 = 0;
                                loop {
                                    let done = {
                                        let s = st.lock().unwrap().clone();
                                        match s {
                                            StreamStatus::Connected => 1i32,
                                            StreamStatus::Failed(_) => -1i32,
                                            _ => 0,
                                        }
                                    };
                                    if done == 1 {
                                        app_weak.update(cx, |app, cx| {
                                            app.notice = Some("已连接到推流服务器".into());
                                            cx.notify();
                                        }).ok();
                                        let app_weak2 = app_weak.clone();
                                        let _ = cx.spawn(async move |cx| {
                                            smol::Timer::after(std::time::Duration::from_secs(3)).await;
                                            app_weak2.update(cx, |app, cx| { app.notice = None; cx.notify(); }).ok();
                                        });
                                        break;
                                    } else if done == -1 {
                                        let reason = st.lock().unwrap().clone();
                                        let msg = match reason {
                                            StreamStatus::Failed(m) => m,
                                            _ => "未知错误".to_string(),
                                        };
                                        app_weak.update(cx, |app, cx| {
                                            app.is_streaming = false;
                                            app.notice = Some(format!("推流连接失败：{}", msg));
                                            app.stream_engine = None;
                                            cx.notify();
                                        }).ok();
                                        break;
                                    }
                                    if waited >= 10000 { break; }
                                    smol::Timer::after(std::time::Duration::from_millis(300)).await;
                                    waited += 300;
                                }
                            }).detach();
                        }
                        Err(e) => {
                            self.is_streaming = false;
                            self.notice = Some(format!("推流启动失败：{}", e));
                            log::error!("[toggle_stream] 启动失败: {}", e);
                        }
                    },
                    None => {
                        self.is_streaming = false;
                        self.notice = Some("未配置推流地址，无法开始直播".into());
                    }
                }
            } else if self.stream_engine.is_some() {
                // 停止直播：先即时复位 UI 状态，再把引擎线程 join（含 flush/清理）放到后台，
                // 避免同步 join 阻塞 UI 线程、触发系统忙光标（IDC_APPSTARTING）。
                let stream_eng = self.stream_engine.take();
                let rec_eng = self.rec_engine.take();
                log::info!("[toggle_stream] 推流停止中（后台回收线程）");
                self.stream_start = None;
                self.live_stats = None;
                self.live_snapshot = None;
                self.is_recording = false;
                self.rec_flag.store(false, AOrdering::Relaxed);
                self.rec_start = None;
                self.notice = Some("正在停止直播…".into());
                let app_weak = cx.weak_entity();
                let (tx, rx) = flume::bounded::<()>(1);
                std::thread::spawn(move || {
                    if let Some(mut e) = stream_eng {
                        e.stop_and_join(std::time::Duration::from_secs(5));
                    }
                    if let Some(mut r) = rec_eng {
                        r.stop_and_join(std::time::Duration::from_secs(5));
                    }
                    let _ = tx.send(());
                });
                cx.spawn(async move |_this, cx| {
                    let _ = rx.recv_async().await;
                    let _ = app_weak.update(cx, |app, cx| {
                        app.notice = None;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        #[cfg(not(feature = "live"))]
        {
            // 默认构建不支持推流：仅切换标志位（UI 状态变化），不计实际推流。
            if !self.is_streaming {
                self.notice = Some("当前为默认构建，未启用推流功能（需 --features live）".into());
            }
        }
        cx.notify();
    }

    /// 有效的推流地址 = 服务端系统地址 ∪ 本地自定义地址（去重）。
    /// 显示与开播均应使用此合并结果，确保未登录添加的自定义地址可用、可见。
    pub fn effective_push_urls(&self) -> PushUrls {
        let mut v = self.push_urls.0.clone();
        for c in &self.custom_push_urls {
            if !v.iter().any(|e| e.url == c.url) {
                let mut e = c.clone();
                e.is_custom = true; // 合并时强制打标，兼容旧 custom_push_urls.json（缺省为 false）
                v.push(e);
            }
        }
        PushUrls(v)
    }

    /// 由当前 push_urls 与输出分辨率构建引擎配置（live 专用）。
    #[cfg(feature = "live")]
    fn build_stream_config(&self) -> Option<StreamingConfig> {
        let eff = self.effective_push_urls();
        let urls = &eff.0;
        if urls.is_empty() || urls[0].url.is_empty() {
            return None;
        }
        let primary = urls[0].url.clone();
        let backup = if urls.len() > 1 && !urls[1].url.is_empty() {
            Some(urls[1].url.clone())
        } else {
            None
        };
        Some(StreamingConfig {
            video_source: VideoSource::Camera, // 引擎读共享画布，此项不再决定采集
            monitor_index: None,
            camera_index: None,
            camera_width: self.stream_out_w,
            camera_height: self.stream_out_h,
            output_width: self.stream_out_w,
            output_height: self.stream_out_h,
            fps: self.stream_fps,
            video_bitrate_kbps: self.video_bitrate_kbps,
            video_encoding: crate::streaming::VideoEncodingSettings {
                encoder: self.video_encoder.clone(),
                rate_control: self.rate_control.clone(),
                keyframe_interval: self.keyframe_interval,
                cpu_preset: self.cpu_preset.clone(),
                profile: self.video_profile.clone(),
                tune: self.video_tune.clone(),
                x264_options: self.x264_options.clone(),
            },
            microphone_device: None,
            desktop_audio: true,
            audio_sample_rate: self.audio_mix_rate,
            audio_channels: self.audio_mix_channels,
            audio_bitrate_kbps: self.audio_bitrate_kbps,
            audio_encoder: self.audio_encoder.clone(),
            rtmp_primary_url: primary,
            rtmp_backup_url: backup,
            test_tone: false,
            reconnect: self.reconnect,
            #[cfg(feature = "live")]
            video_audio_sources: self.video_previews.iter()
                .map(|(src_id, h)| crate::streaming::video_file::VideoAudioSource {
                    rate: h.audio_rate,
                    channels: h.audio_channels,
                    // 用源 id，使 MixerBus 按 AudioGainState.per_source[源 id] 应用音量/静音
                    id: src_id.clone(),
                    queue: Some(h.audio.clone()),
                })
                .collect(),
            #[cfg(not(feature = "live"))]
            video_audio_sources: vec![],
        })
    }
    /// 开始/停止录制。两种模式：
    /// - 开播时：录制托管在直播引擎（其 main_loop 读 rec_flag），本函数仅同步标志与计时。
    /// - 未开播时：启动/停止独立录制引擎（RecorderEngine），自带编码器+音源，不推 RTMP。
    #[cfg(feature = "live")]
    fn toggle_record(&mut self, cx: &mut Context<Self>) {
        self.is_recording = !self.is_recording;
        // 录制开关同步到与录制引擎共享的原子标志（引擎线程据此启动/停止录制）。
        self.rec_flag.store(self.is_recording, AOrdering::Relaxed);
        if self.is_streaming {
            // 开播：录制由直播引擎托管，仅维护 UI 计时。
            self.rec_start = if self.is_recording { Some(std::time::Instant::now()) } else { None };
        } else if self.is_recording {
            // 未开播 + 上升沿：启动独立录制引擎。
            let rec = self.build_recording_params();
            let cfg = self.build_record_config();
            match crate::streaming::recorder_engine::RecorderEngine::start(
                self.live_canvas.clone(),
                self.audio_gain.clone(),
                rec,
                cfg,
            ) {
                Ok(eng) => {
                    self.rec_engine = Some(eng);
                    self.rec_start = Some(std::time::Instant::now());
                    self.notice = None;
                    log::info!("[toggle_record] 独立录制已启动");
                }
                Err(e) => {
                    // 启动失败：回退标志，避免 UI 与真实状态不一致。
                    self.is_recording = false;
                    self.rec_flag.store(false, AOrdering::Relaxed);
                    self.rec_start = None;
                    self.notice = Some(format!("录制启动失败：{}", e));
                    log::error!("[toggle_record] 启动失败: {}", e);
                }
            }
            } else if self.rec_engine.is_some() {
                // 未开播 + 下降沿：停止独立录制引擎（线程内 flush+remux 后退出）。
                // remux（ffmpeg -c copy）可能耗时，把 join 放到后台线程，点击即时返回并显示
                // 「正在保存录制…」，完成后清除提示，避免同步 join 阻塞 UI 触发系统忙光标。
                let eng = self.rec_engine.take();
                self.rec_start = None;
                self.notice = Some("正在保存录制…".into());
                let app_weak = cx.weak_entity();
                let (tx, rx) = flume::bounded::<()>(1);
                std::thread::spawn(move || {
                    if let Some(mut e) = eng {
                        e.stop_and_join(std::time::Duration::from_secs(5));
                    }
                    let _ = tx.send(());
                });
                cx.spawn(async move |_this, cx| {
                    let _ = rx.recv_async().await;
                    let _ = app_weak.update(cx, |app, cx| {
                        app.notice = None;
                        cx.notify();
                    });
                })
                .detach();
                log::info!("[toggle_record] 独立录制停止中（后台回收线程）");
            }
        cx.notify();
    }

    #[cfg(not(feature = "live"))]
    fn toggle_record(&mut self, _cx: &mut Context<Self>) {
        // 默认构建不支持录制：仅切换标志位（UI 状态变化），不启动任何引擎。
        self.is_recording = !self.is_recording;
        self.rec_flag.store(self.is_recording, AOrdering::Relaxed);
        if self.is_recording {
            self.notice = Some("当前为默认构建，未启用录制功能（需 --features live）".into());
        }
    }

    /// 录制编码模式自动决策：
    /// - 未开播（独立录制）：无直播编码器可复用 → 恒「自定义编码」。
    /// 录制视频编码模式（直接采用用户明确选择的值：「使用直播编码器」或「自定义编码」）。
    #[cfg(feature = "live")]
    fn resolve_video_enc_mode(&self) -> String {
        self.rec_video_enc_mode.clone()
    }

    /// 录制音频编码模式（直接采用用户明确选择的值：「使用直播编码器」或「自定义编码」）。
    #[cfg(feature = "live")]
    fn resolve_audio_enc_mode(&self) -> String {
        self.rec_audio_enc_mode.clone()
    }

    /// 构造录制参数快照（独立录制与直播托管录制共用）。录制开关由 self.rec_flag 承载。
    #[cfg(feature = "live")]
    fn build_recording_params(&self) -> RecordingParams {
        let rec_dir = if self.rec_path.trim().is_empty() {
            crate::pcpush_ui::config::default_rec_dir()
        } else {
            self.rec_path.clone()
        };
        let rec_video = crate::streaming::VideoEncodingSettings {
            encoder: self.rec_video_encoder.clone(),
            rate_control: self.rec_rate_control.clone(),
            keyframe_interval: self.rec_keyframe_interval,
            cpu_preset: self.rec_cpu_preset.clone(),
            profile: self.rec_video_profile.clone(),
            tune: self.rec_video_tune.clone(),
            x264_options: self.rec_x264_options.clone(),
        };
        RecordingParams {
            flag: self.rec_flag.clone(),
            out_dir: std::path::PathBuf::from(rec_dir),
            target_format: self.rec_format.clone(),
            video_enc_mode: self.resolve_video_enc_mode(),
            audio_enc_mode: self.resolve_audio_enc_mode(),
            video: rec_video,
            video_bitrate_kbps: self.rec_video_bitrate_kbps,
            audio_encoder: self.rec_audio_encoder.clone(),
            audio_bitrate_kbps: self.rec_audio_bitrate_kbps,
        }
    }

    /// 构造独立录制用的 StreamingConfig（不推 RTMP：rtmp url 留空）。视频编码用录制参数页设置，
    /// 分辨率/帧率/音源采样沿用推流与混音设置。
    #[cfg(feature = "live")]
    fn build_record_config(&self) -> StreamingConfig {
        StreamingConfig {
            video_source: VideoSource::Camera,
            monitor_index: None,
            camera_index: None,
            camera_width: self.stream_out_w,
            camera_height: self.stream_out_h,
            output_width: self.stream_out_w,
            output_height: self.stream_out_h,
            fps: self.stream_fps,
            video_bitrate_kbps: self.rec_video_bitrate_kbps,
            video_encoding: crate::streaming::VideoEncodingSettings {
                encoder: self.rec_video_encoder.clone(),
                rate_control: self.rec_rate_control.clone(),
                keyframe_interval: self.rec_keyframe_interval,
                cpu_preset: self.rec_cpu_preset.clone(),
                profile: self.rec_video_profile.clone(),
                tune: self.rec_video_tune.clone(),
                x264_options: self.rec_x264_options.clone(),
            },
            microphone_device: None,
            desktop_audio: true,
            audio_sample_rate: self.audio_mix_rate,
            audio_channels: self.audio_mix_channels,
            audio_bitrate_kbps: self.rec_audio_bitrate_kbps,
            audio_encoder: self.rec_audio_encoder.clone(),
            rtmp_primary_url: String::new(),
            rtmp_backup_url: None,
            reconnect: self.reconnect,
            test_tone: false,
            video_audio_sources: self.video_previews.iter()
                .map(|(src_id, h)| crate::streaming::video_file::VideoAudioSource {
                    rate: h.audio_rate,
                    channels: h.audio_channels,
                    // 用源 id，使 MixerBus 按 AudioGainState.per_source[源 id] 应用音量/静音
                    id: src_id.clone(),
                    queue: Some(h.audio.clone()),
                })
                .collect(),
        }
    }
    fn add_scene(&mut self, cx: &mut Context<Self>) { let i = self.scenes.len() + 1; self.scenes.push(PcpushScene { id: format!("s{}", i), name: format!("场景 {}", i), sources: vec![] }); self.bump_scene_rev(); cx.notify(); }
    fn del_scene(&mut self, cx: &mut Context<Self>) { if self.scenes.len() <= 1 { return; } self.scenes.retain(|s| s.id != self.active_scene_id); self.active_scene_id = self.scenes[0].id.clone(); self.bump_scene_rev(); cx.notify(); }
    /// 读取源的配置（供源属性对话框初始化）。返回 (类型, 名称, config, x, y, w, h)。
    pub fn read_source(&self, id: &str) -> Option<(SourceType, String, serde_json::Value, f32, f32, u32, u32)> {
        for sc in &self.scenes {
            if let Some(s) = sc.sources.iter().find(|s| s.id == id) {
                return Some((s.source_type, s.name.clone(), s.config.clone(), s.x, s.y, s.width, s.height));
            }
        }
        None
    }
    /// 把对话框写回的 (名称, config, x, y, w, h) 应用到指定源。
    pub fn update_source(&mut self, id: &str, name: String, config: serde_json::Value, x: f32, y: f32, w: u32, h: u32) {
        for sc in &mut self.scenes {
            for s in &mut sc.sources {
                if s.id == id { s.name = name.clone(); s.config = config.clone(); s.x = x; s.y = y; s.width = w; s.height = h; }
            }
        }
        self.active_source_id = Some(id.to_string());
        // 属性保存后立刻递增场景版本号并持久化：静态图片/文本重绘、预览与推流即时刷新。
        self.bump_scene_rev();
    }
    /// 预览拖动/缩放写回源矩形（虚拟坐标）。
    pub fn update_source_rect(&mut self, id: &str, x: f32, y: f32, w: f32, h: f32) {
        // round 而非截断：等比缩放产生的 f32 宽高（如 191.2）截断会引入 1px 抖动、破坏比例观感。
        let w = w.max(32.0).round() as u32;
        let h = h.max(32.0).round() as u32;
        for sc in &mut self.scenes {
            for s in &mut sc.sources {
                if s.id == id { s.x = x; s.y = y; s.width = w; s.height = h; }
            }
        }
    }

    /// 轮询所有摄像头源：为新增源 spawn 后台采集，移除已删源，有源时持续 notify 刷新画面。
    /// **主线程绝不触碰 CameraCapture**（相机设备打开/取流都在后台线程），避免阻塞 UI。
    /// 当前活动场景是否包含摄像头 / 屏幕采集源（决定是否启动相机轮询）。
    fn active_scene_has_video(&self) -> bool {
        self.scenes
            .iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| {
                sc.sources
                    .iter()
                    .any(|s| s.source_type.is_menu_supported())
            })
            .unwrap_or(false)
    }

    fn poll_cameras(&mut self, cx: &mut Context<Self>) {
        // 1. 收集当前活动场景的摄像头源信息
        let cam_infos: Vec<(String, String, u32, u32, u32)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Camera {
                    let p: CameraProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    Some((s.id.clone(), normalize_camera_key(&p.device_index), p.width, p.height, p.fps))
                } else { None }
            }).collect())
            .unwrap_or_default();
        let live_ids: std::collections::HashSet<String> = cam_infos.iter().map(|(id, _, _, _, _)| id.clone()).collect();

        // 收集当前活动场景的屏幕采集源信息（screen_index）
        let screen_infos: Vec<(String, usize)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Screen {
                    let p: ScreenProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    Some((s.id.clone(), p.screen_index))
                } else { None }
            }).collect())
            .unwrap_or_default();
        let screen_live_ids: std::collections::HashSet<String> = screen_infos.iter().map(|(id, _)| id.clone()).collect();

        // 本地视频源信息（path + loop），仅 live feature 下解码
        #[cfg(feature = "live")]
        let video_infos: Vec<(String, String, bool)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Video {
                    let p: VideoProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    Some((s.id.clone(), p.path, p.loop_play))
                } else { None }
            }).collect())
            .unwrap_or_default();
        #[cfg(feature = "live")]
        let video_live_ids: std::collections::HashSet<String> = video_infos.iter().map(|(id, _, _)| id.clone()).collect();

        // 本地图片源：内容签名（路径 + fit + 翻转 + 目标尺寸）；仅在签名变化时解码一次
        let image_infos: Vec<(String, String, ImageProps, u32, u32)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Image {
                    let p: ImageProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    let key = format!("img|{}|{}|{}|{}|{}|{}", p.path, p.fit, p.flip_h, p.flip_v, s.width, s.height);
                    Some((s.id.clone(), key, p, s.width, s.height))
                } else { None }
            }).collect())
            .unwrap_or_default();
        let image_live_ids: std::collections::HashSet<String> = image_infos.iter().map(|(id, ..)| id.clone()).collect();

        // 文本源：内容签名（全部 TextProps + 目标尺寸）；仅在签名变化时 GDI 重绘一次
        let text_infos: Vec<(String, String, TextProps, u32, u32)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Text {
                    let p: TextProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    let key = serde_json::to_string(&(&p, s.width, s.height)).unwrap_or_default();
                    Some((s.id.clone(), key, p, s.width, s.height))
                } else { None }
            }).collect())
            .unwrap_or_default();
        let text_live_ids: std::collections::HashSet<String> = text_infos.iter().map(|(id, ..)| id.clone()).collect();

        // 窗口采集源：按窗口标题采集
        let window_infos: Vec<(String, String, u32)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Window {
                    let p: WindowProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    Some((s.id.clone(), p.title, p.fps))
                } else { None }
            }).collect())
            .unwrap_or_default();
        let window_live_ids: std::collections::HashSet<String> = window_infos.iter().map(|(id, _, _)| id.clone()).collect();

        // 2. 为新摄像头源 spawn 后台采集（主线程不阻塞，相机在后台线程打开）。
        //    注意：不再为每路创建独立预览实体——所有视频源由唯一的 PreviewCanvasView
        //    合成器按 ~8fps 合成为一张图并上传，N 路 → 1 次上传。
        for (id, dev, w, h, fps) in &cam_infos {
            // 设备 key / 分辨率 / 帧率变化都重建采集线程（避免改设备后仍采旧设备）
            if let Some(p) = self.cam_previews.get(id) {
                if p.device == *dev && p.width == *w && p.height == *h && p.fps == *fps {
                    continue;
                }
            }
            self.cam_previews.remove(id); // CamPreview::drop 置 stop 标志，旧线程自行退出
            self.cam_previews.insert(id.clone(), CamPreview::spawn(dev, *w, *h, *fps));
        }
        // 2b. 为新屏幕采集源 spawn 后台采集（windows-capture 在后台线程运行，不阻塞 UI）。
        for (id, screen_index) in &screen_infos {
            if let Some(p) = self.screen_previews.get(id) {
                if p.key == format!("monitor:{}", screen_index) { continue; }
            }
            self.screen_previews.remove(id);
            self.screen_previews.insert(id.clone(), ScreenPreview::spawn(&id, *screen_index));
        }
        // 2b-2. 窗口采集源（按标题，标题变化即重建）
        for (id, title, fps) in &window_infos {
            if title.is_empty() { continue; }
            let key = format!("window:{}", title);
            if let Some(p) = self.window_previews.get(id) {
                if p.key == key { continue; }
            }
            self.window_previews.remove(id);
            self.window_previews.insert(id.clone(), ScreenPreview::spawn_for_window(&id, title, *fps));
        }
        // 2b-3. 本地图片静态帧（签名变化才解码一次）
        for (id, key, p, tw, th) in &image_infos {
            if let Some(existing) = self.image_previews.get(id) {
                if existing.key == *key { continue; }
            }
            let path = p.path.clone();
            let fit = p.fit.clone();
            let fh = p.flip_h;
            let fv = p.flip_v;
            let (tw, th) = (*tw, *th);
            let k = key.clone();
            self.image_previews.insert(id.clone(), StaticFramePreview::spawn(k, move || {
                match decode_image_to_bgra(&path, tw, th, &fit, fh, fv) {
                    Ok(vf) => Ok(vf),
                    Err(e) => {
                        log::warn!("[ImagePreview] {}: {}", path, e);
                        Ok(placeholder_frame(tw, th))
                    }
                }
            }));
        }
        // 2b-4. 文本静态帧（签名变化才 GDI 重绘一次）
        for (id, key, p, tw, th) in &text_infos {
            if let Some(existing) = self.text_previews.get(id) {
                if existing.key == *key { continue; }
            }
            let props = p.clone();
            let (tw, th) = (*tw, *th);
            let k = key.clone();
            self.text_previews.insert(id.clone(), StaticFramePreview::spawn(k, move || {
                match render_text_to_bgra(&props, tw, th) {
                    Ok(vf) => Ok(vf),
                    Err(e) => {
                        log::warn!("[TextPreview] 文本渲染失败: {}", e);
                        Ok(placeholder_frame(tw, th))
                    }
                }
            }));
        }
        // 2c. 为本地视频源 spawn ffmpeg 解码线程（后台，不阻塞 UI）
        #[cfg(feature = "live")]
        let mut video_changed = false;
        #[cfg(feature = "live")]
        for (id, path, loop_play) in &video_infos {
            if path.is_empty() { continue; }
            if let Some(existing) = self.video_previews.get(id) {
                // 路径或循环状态变化 → 重启解码器
                if existing.path == *path && existing.loop_play == *loop_play { continue; }
                existing.stop();
                self.video_previews.remove(id);
                // 解码器重启：丢弃旧电平句柄，由 poll_audio 注入新解码线程的共享电平
                self.audio_monitors.remove(id);
                self.audio_meter_views.remove(id);
                video_changed = true;
            }
            match video_file::spawn_video_file(path.clone(), *loop_play) {
                Ok(mut h) => {
                    h.path = path.clone();
                    h.loop_play = *loop_play;
                    log::info!("[VideoPreview] started: {}", path);
                    self.video_previews.insert(id.clone(), h);
                    video_changed = true;
                }
                Err(e) => log::error!("[VideoPreview] spawn failed: {}", e),
            }
        }
        // 3. 移除已不存在的源采集（drop → stop 标志 → 后台线程自行退出）。
        self.cam_previews.retain(|id, _| live_ids.contains(id));
        self.screen_previews.retain(|id, _| screen_live_ids.contains(id));
        self.window_previews.retain(|id, _| window_live_ids.contains(id));
        self.image_previews.retain(|id, _| image_live_ids.contains(id));
        self.text_previews.retain(|id, _| text_live_ids.contains(id));
        // 仅在视频解码器集合变化时 notify 根 app（让混音器媒体通道及时出现/消失）；
        // 常态帧循环仍不 notify，合成器实体自驱感知新帧 → CPU 稳定在 5% 内（对齐 OBS）。
        #[cfg(feature = "live")]
        {
            let before = self.video_previews.len();
            self.video_previews.retain(|id, _| video_live_ids.contains(id));
            if self.video_previews.len() != before { video_changed = true; }
            if video_changed { cx.notify(); }
        }
    }

    /// 轮询混音器所有音频通道：全局麦克风/系统声音 + 当前场景加的音频源。
    /// 为每路 spawn/retain 后台电平监控与音量滑块，移除已删项。
    /// 电平表动画靠 notify 刷新；但改为「仅在电平可见变化且当前无拖拽时」才 notify，
    /// 否则空闲（电平恒定）时整树每帧重绘会占满主线程、卡死分隔线拖拽。
    fn poll_audio(&mut self, cx: &mut Context<Self>) {
        let rows = collect_mixer_channels(self);
        // 设备型通道（麦克风/系统声音）：(id, kind, device)
        let mut infos: Vec<(String, AudioKind, String)> = Vec::new();
        for r in &rows {
            if let Some(kind) = kind_of_source_type(r.source_type) {
                let device = if let Some(c) = self.audio_channels.iter().find(|c| c.id == r.id) {
                    c.device.clone()
                } else {
                    self.scenes.iter().find(|s| s.id == self.active_scene_id)
                        .and_then(|sc| sc.sources.iter().find(|s| s.id == r.id))
                        .and_then(|s| serde_json::from_value::<AudioProps>(s.config.clone()).ok())
                        .map(|p| p.device).unwrap_or_default()
                };
                infos.push((r.id.clone(), kind, device));
            }
        }
        let live: std::collections::HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
        // 为每路设备通道起/retain 后台电平监控（保证不推流时电平条照常跳动，可自检麦克风/扬声器）
        for (id, kind, dev) in &infos {
            if !self.audio_monitors.contains_key(id) && !self.audio_monitor_failed.contains(id) {
                self.restart_audio_monitor(id, *kind, dev);
            }
        }
        // 媒体源：复用解码线程写入的共享电平，无需 WASAPI 监控
        for r in rows.iter().filter(|r| r.is_media) {
            #[cfg(feature = "live")]
            if !self.audio_monitors.contains_key(&r.id) {
                if let Some(h) = self.video_previews.get(&r.id) {
                    self.audio_monitors.insert(r.id.clone(), AudioMonitor::from_shared(h.audio_level.clone()));
                }
            }
        }
        self.audio_monitors.retain(|id, _| live.contains(id));
        self.audio_monitor_failed.retain(|id| live.contains(id));
        // 为每路通道（含媒体源）确保一个音量滑块，初值取各自持久化配置
        for r in &rows {
            if !self.audio_sliders.contains_key(&r.id) {
                let v = r.volume;
                let ent = cx.new(|_| SliderState::new().min(0.0).max(100.0).step(1.0).default_value(v));
                self.audio_sliders.insert(r.id.clone(), ent);
            }
        }
        self.audio_sliders.retain(|id, _| live.contains(id));
        // 将滑块当前值同步回通道音量（用户拖动后持久化到 AudioChannel / AudioProps）
        let vols: Vec<(String, f32)> = self
            .audio_sliders
            .iter()
            .map(|(id, ent)| (id.clone(), ent.read(cx).value().start()))
            .collect();
        for (id, v) in vols {
            self.set_audio_volume(&id, v);
        }
        // 电平表刷新：不再由根 app 每帧 notify 重绘整窗。改为把共享电平句柄注入各通道的
        // 独立 AudioMeterView 实体，由实体内部低速定时器自驱刷新（仅重绘自身那一小块）。
        // 因此这里完全不调用 cx.notify()——主线程/整窗可在无交互时彻底空闲。
        for id in &live {
            if let (Some(m), Some(e)) = (self.audio_monitors.get(id), self.audio_meter_views.get(id)) {
                let arc = m.level_arc();
                e.update(cx, |v, _| v.set_level(arc));
            }
        }
        // 清理已删除通道的电平表实体；drop 后其自驱任务会因 weak 升级失败而自动退出。
        self.audio_meter_views.retain(|id, _| live.contains(id));
    }

    /// 混音器：将某通道音量写回数据模型（兼容全局通道与场景音频源）。
    fn set_audio_volume(&mut self, id: &str, volume: f32) {
        if let Some(c) = self.audio_channels.iter_mut().find(|c| c.id == id) {
            c.volume = volume;
        } else {
            for sc in &mut self.scenes {
                for s in &mut sc.sources {
                    if s.id == id {
                        if s.source_type == SourceType::Video {
                            let mut p: VideoProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                            if (p.volume - volume).abs() > f32::EPSILON {
                                p.volume = volume;
                                s.config = serde_json::to_value(&p).unwrap_or(serde_json::Value::Null);
                            }
                        } else if kind_of_source_type(s.source_type).is_some() {
                            let mut p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                            if (p.volume - volume).abs() > f32::EPSILON {
                                p.volume = volume;
                                s.config = serde_json::to_value(&p).unwrap_or(serde_json::Value::Null);
                            }
                        }
                    }
                }
            }
        }
        // 同步到混音增益表（引擎实时读取）
        if let Ok(mut g) = self.audio_gain.lock() {
            g.per_source.insert(id.to_string(), (volume, self.audio_is_muted(id)));
        }
    }

    /// 混音器：某通道当前是否静音（兼容全局通道与场景音频源）。
    fn audio_is_muted(&self, id: &str) -> bool {
        if let Some(c) = self.audio_channels.iter().find(|c| c.id == id) {
            return c.muted;
        }
        for sc in &self.scenes {
            if let Some(s) = sc.sources.iter().find(|s| s.id == id) {
                if s.source_type == SourceType::Video {
                    let p: VideoProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    return p.muted;
                }
                let p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                return p.muted;
            }
        }
        false
    }

    /// 混音器：切换某通道静音。
    fn audio_toggle_mute(&mut self, id: &str, cx: &mut Context<Self>) {
        let muted = if let Some(c) = self.audio_channels.iter_mut().find(|c| c.id == id) {
            c.muted = !c.muted;
            if let Some(e) = self.audio_meter_views.get(id) {
                let m = c.muted;
                e.update(cx, |v, _| v.set_muted(m));
            }
            c.muted
        } else {
            let mut res = false;
            for sc in &mut self.scenes {
                for s in &mut sc.sources {
                    if s.id == id {
                        let new_muted = if s.source_type == SourceType::Video {
                            let mut p: VideoProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                            p.muted = !p.muted;
                            s.config = serde_json::to_value(&p).unwrap_or(serde_json::Value::Null);
                            p.muted
                        } else if kind_of_source_type(s.source_type).is_some() {
                            let mut p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                            p.muted = !p.muted;
                            s.config = serde_json::to_value(&p).unwrap_or(serde_json::Value::Null);
                            p.muted
                        } else {
                            continue;
                        };
                        if let Some(e) = self.audio_meter_views.get(id) {
                            e.update(cx, |v, _| v.set_muted(new_muted));
                        }
                        res = new_muted;
                    }
                }
            }
            res
        };
        // 同步到混音增益表（引擎实时读取）
        if let Ok(mut g) = self.audio_gain.lock() {
            if let Some(e) = g.per_source.get_mut(&id.to_string()) {
                e.1 = muted;
            } else {
                g.per_source.insert(id.to_string(), (100.0, muted));
            }
        }
        cx.notify();
    }

    /// 视频项：设置画布分辨率 + 帧率（下次开播生效），并持久化。
    pub fn apply_video_settings(&mut self, w: u32, h: u32, fps: u32) {
        self.stream_out_w = w;
        self.stream_out_h = h;
        self.stream_fps = fps;
        self.bump_scene_rev();
        save_output_audio(
            self.stream_out_w,
            self.stream_out_h,
            self.stream_fps,
            self.audio_mix_rate,
            self.audio_mix_channels,
        );
    }

    /// 音频项：设置混音采样率 + 声道（下次开播生效），并持久化。
    pub fn apply_audio_settings(&mut self, rate: u32, channels: u16) {
        self.audio_mix_rate = rate;
        self.audio_mix_channels = channels;
        save_output_audio(
            self.stream_out_w,
            self.stream_out_h,
            self.stream_fps,
            self.audio_mix_rate,
            self.audio_mix_channels,
        );
    }

    /// 推流编码参数：视频编码参数 + 音频编码设置（下次开播生效），并持久化。
    pub fn apply_encoding_settings(
        &mut self,
        video_encoder: String,
        rate_control: String,
        keyframe_interval: u32,
        cpu_preset: String,
        video_profile: String,
        video_tune: String,
        x264_options: String,
        audio_encoder: String,
        video_bitrate_kbps: u32,
        audio_bitrate_kbps: u32,
        hw_preset: String,
        hw_tune: String,
    ) {
        self.video_encoder = video_encoder;
        self.rate_control = rate_control;
        self.keyframe_interval = keyframe_interval;
        self.cpu_preset = cpu_preset;
        self.video_profile = video_profile;
        self.video_tune = video_tune;
        self.x264_options = x264_options;
        self.audio_encoder = audio_encoder;
        self.video_bitrate_kbps = video_bitrate_kbps;
        self.audio_bitrate_kbps = audio_bitrate_kbps;
        self.hw_preset = hw_preset;
        self.hw_tune = hw_tune;
        save_encoding_settings(
            &self.video_encoder,
            &self.rate_control,
            self.keyframe_interval,
            &self.cpu_preset,
            &self.video_profile,
            &self.video_tune,
            &self.x264_options,
            &self.audio_encoder,
            self.video_bitrate_kbps,
            self.audio_bitrate_kbps,
            &self.hw_preset,
            &self.hw_tune,
        );
    }

    /// 录制设置：录制参数 + 视频编码参数 + 音频编码参数（下次录制生效），并持久化。
    pub fn apply_recording_settings(
        &mut self,
        rec_format: String,
        rec_path: String,
        rec_video_enc_mode: String,
        rec_audio_enc_mode: String,
        rec_video_encoder: String,
        rec_rate_control: String,
        rec_keyframe_interval: u32,
        rec_cpu_preset: String,
        rec_video_profile: String,
        rec_video_tune: String,
        rec_x264_options: String,
        rec_audio_encoder: String,
        rec_video_bitrate_kbps: u32,
        rec_audio_bitrate_kbps: u32,
        rec_hw_preset: String,
        rec_hw_tune: String,
    ) {
        self.rec_format = rec_format;
        self.rec_path = rec_path;
        self.rec_video_enc_mode = rec_video_enc_mode;
        self.rec_audio_enc_mode = rec_audio_enc_mode;
        self.rec_video_encoder = rec_video_encoder;
        self.rec_rate_control = rec_rate_control;
        self.rec_keyframe_interval = rec_keyframe_interval;
        self.rec_cpu_preset = rec_cpu_preset;
        self.rec_video_profile = rec_video_profile;
        self.rec_video_tune = rec_video_tune;
        self.rec_x264_options = rec_x264_options;
        self.rec_audio_encoder = rec_audio_encoder;
        self.rec_video_bitrate_kbps = rec_video_bitrate_kbps;
        self.rec_audio_bitrate_kbps = rec_audio_bitrate_kbps;
        self.rec_hw_preset = rec_hw_preset;
        self.rec_hw_tune = rec_hw_tune;
        save_recording_settings(
            &self.rec_format,
            &self.rec_path,
            &self.rec_video_enc_mode,
            &self.rec_audio_enc_mode,
            &self.rec_video_encoder,
            &self.rec_rate_control,
            self.rec_keyframe_interval,
            &self.rec_cpu_preset,
            &self.rec_video_profile,
            &self.rec_video_tune,
            &self.rec_x264_options,
            &self.rec_audio_encoder,
            self.rec_video_bitrate_kbps,
            self.rec_audio_bitrate_kbps,
            &self.rec_hw_preset,
            &self.rec_hw_tune,
        );
    }

    /// 自动重连设置：更新重连策略并持久化到 prefs.json（下次开播生效）。
    pub fn apply_reconnect_settings(
        &mut self,
        enabled: bool,
        max_retries: u32,
        interval_secs: u32,
    ) {
        self.reconnect = ReconnectPolicy { enabled, max_retries, interval_secs };
        save_reconnect_settings(&self.reconnect);
    }

    /// 采样本进程 CPU 占用率（%）写入 `self.cpu`，供左上角实时显示，便于核对功耗优化效果。
    #[cfg(target_os = "windows")]
    fn sample_cpu(&mut self) {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
        };
        use windows::Win32::System::Threading::{
            GetActiveProcessorCount, GetCurrentProcess, GetProcessTimes, ALL_PROCESSOR_GROUPS,
        };
        let mut _c = FILETIME::default();
        let mut _e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        unsafe {
            if GetProcessTimes(GetCurrentProcess(), &mut _c, &mut _e, &mut k, &mut u).is_ok() {
                let kt = ((k.dwHighDateTime as i64) << 32) | k.dwLowDateTime as i64;
                let ut = ((u.dwHighDateTime as i64) << 32) | u.dwLowDateTime as i64;
                let now_cpu = kt + ut; // 单位 100ns
                let now = std::time::Instant::now();
                let num_cores = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS).max(1) as f64;
                if let Some((prev_cpu, prev_t)) = self.cpu_last {
                    let dt_cpu = (now_cpu - prev_cpu) as f64 / 10_000_000.0;
                    let dt_wall = now.saturating_duration_since(prev_t).as_secs_f64();
                    if dt_wall > 0.05 {
                        // 归一化到整机所有逻辑核心，使其与任务管理器「详细信息」CPU 列一致
                        self.cpu = (dt_cpu / dt_wall * 100.0 / num_cores).clamp(0.0, 100.0);
                    }
                }
                self.cpu_last = Some((now_cpu, now));
            }
            // 进程自身内存占用（专用工作集 PrivateWorkingSetSize，单位 MB）：与任务管理器「详细信息」内存列一致
            let mut pmc = PROCESS_MEMORY_COUNTERS_EX2::default();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            if GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                pmc.cb,
            )
            .is_ok()
            {
                self.mem = pmc.PrivateWorkingSetSize as f64 / (1024.0 * 1024.0);
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn sample_cpu(&mut self) {}

    /// 混音器/设置对话框：读取某音频通道的 (名称, 种类, 设备)。
    pub fn audio_meta(&self, id: &str) -> Option<(String, AudioKind, String)> {
        if let Some(c) = self.audio_channels.iter().find(|c| c.id == id) {
            return kind_of_source_type(c.source_type).map(|k| (c.name.clone(), k, c.device.clone()));
        }
        for sc in &self.scenes {
            if let Some(s) = sc.sources.iter().find(|s| s.id == id) {
                let p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                return kind_of_source_type(s.source_type).map(|k| (s.name.clone(), k, p.device));
            }
        }
        None
    }

    /// 设置对话框写回：更新设备并据变化重启监控。
    pub fn set_audio_device(&mut self, id: &str, device: String) {
        let mut kind = None;
        if let Some(c) = self.audio_channels.iter_mut().find(|c| c.id == id) {
            c.device = device.clone();
            kind = kind_of_source_type(c.source_type);
        } else {
            for sc in &mut self.scenes {
                for s in &mut sc.sources {
                    if s.id == id {
                        let mut p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                        p.device = device.clone();
                        s.config = serde_json::to_value(&p).unwrap_or(serde_json::Value::Null);
                        kind = kind_of_source_type(s.source_type);
                    }
                }
            }
        }
        if let Some(k) = kind {
            self.restart_audio_monitor(id, k, &device);
        }
    }

    // ── 预览缩放（右键菜单 + 画布档视口交互）──

    /// 预览区右键：直接打开一级菜单（唯一项「缩放至预览窗口」）。
    fn open_preview_scale_menu(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.preview_scale_menu = Some(CtxMenuState {
            source_id: String::new(),
            x: e.position.x.as_f32(),
            y: e.position.y.as_f32(),
            retired: false,
        });
        cx.notify();
    }

    /// 「缩放至窗口」= OBS「适配画布」：把选中源（无选中时取最上层可见帧源）
    /// 按固有宽高比 contain 放大到铺满 1920×1080 虚拟画布，再切回整幅画布预览。
    /// 16:9 源正好铺满蓝框，非 16:9 源贴一边并留黑边——都不裁切、不变形。
    fn fit_active_source_to_canvas(&mut self, cx: &mut Context<Self>) {
        let sid = self.active_scene_id.clone();
        let target = {
            let scene = self.scenes.iter().find(|s| s.id == sid);
            let chosen = match &self.active_source_id {
                Some(aid) => scene.and_then(|sc| sc.sources.iter().find(|s| s.id.as_str() == aid.as_str())),
                None => scene.and_then(|sc| sc.sources.iter().rev()
                    .find(|s| s.visible && matches!(s.source_type, SourceType::Camera | SourceType::Screen | SourceType::Video))
                    .or_else(|| sc.sources.iter().rev().find(|s| s.visible))),
            };
            chosen.map(|s| (s.id.clone(), source_aspect(self, s)))
        };
        if let Some((id, aspect)) = target {
            let (x, y, w, h) = fit_source_to_canvas_rect(aspect);
            self.update_source_rect(&id, x, y, w, h);
        }
        self.set_preview_scale_mode(PreviewScaleMode::FitWindow, cx);
    }

    /// 切换预览缩放档位并持久化；切到画布档时重置视口到 100% 居中。
    fn set_preview_scale_mode(&mut self, mode: PreviewScaleMode, cx: &mut Context<Self>) {
        if self.preview_scale_mode != mode {
            self.preview_scale_mode = mode;
            self.canvas_zoom = 1.0;
            if mode == PreviewScaleMode::Canvas {
                self.center_canvas_view();
            } else {
                self.canvas_pan_x = 0.0;
                self.canvas_pan_y = 0.0;
            }
            save_preview_scale_mode(mode.as_u8());
        }
        self.preview_scale_menu = None;
        cx.notify();
    }

    /// 画布档：把 contain 铺满的画布按当前 zoom 居中。
    /// pan 是变换容器相对预览框左上角的屏幕像素偏移，故中心对齐为 (视口 - 容器尺寸)/2；
    /// 100% 时容器 = 视口，pan=0（无黑矩形）；放大后 pan 为负、四周被裁但中心对准。
    fn center_canvas_view(&mut self) {
        let vw = self.preview_box_size.width.as_f32();
        let vh = self.preview_box_size.height.as_f32();
        let fit = canvas_fit_scale(self);
        let ow = self.stream_out_w.max(1) as f32;
        let oh = self.stream_out_h.max(1) as f32;
        let zw = ow * fit * self.canvas_zoom;
        let zh = oh * fit * self.canvas_zoom;
        self.canvas_pan_x = (vw - zw) / 2.0;
        self.canvas_pan_y = (vh - zh) / 2.0;
    }

    /// 画布档：滚轮围绕鼠标位置缩放（连续 ×1.15 步进，clamp 25%~800%）。
    fn canvas_wheel_zoom(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let dy = match e.delta {
            ScrollDelta::Pixels(p) => p.y.as_f32(),
            ScrollDelta::Lines(p) => p.y * 16.0,
        };
        if dy.abs() < 0.001 { return; }
        // GPUI 中向上滚动 delta.y 为正 → 放大；向下为负 → 缩小。
        let factor = if dy > 0.0 { 1.15 } else { 1.0 / 1.15 };
        // 以鼠标位置为锚点：缩放前后鼠标指到的画布像素保持不变。
        let mx = e.position.x.as_f32();
        let my = e.position.y.as_f32();
        let old = self.canvas_zoom;
        let new = (old * factor).clamp(0.25, 8.0);
        if (new - old).abs() < 0.0001 { return; }
        // pan 是视口左上角在「画布 1:1 像素坐标」中的偏移；鼠标处画布坐标 = pan + 屏幕偏移/zoom。
        let rel_x = mx - self.preview_box_origin_x;
        let rel_y = my - self.preview_box_origin_y;
        // pan 为「内层画布 div 相对视口的屏幕像素偏移」；鼠标处画布 1:1 像素 = (rel - pan)/zoom。
        let img_x = (rel_x - self.canvas_pan_x) / old;
        let img_y = (rel_y - self.canvas_pan_y) / old;
        self.canvas_pan_x = rel_x - img_x * new;
        self.canvas_pan_y = rel_y - img_y * new;
        self.canvas_zoom = new;
        cx.notify();
    }

    /// 画布档：双击还原 100% 并居中。
    fn canvas_reset_view(&mut self, cx: &mut Context<Self>) {
        self.canvas_zoom = 1.0;
        self.center_canvas_view();
        cx.notify();
    }

    /// 打开某音频通道的三点菜单浮层（重命名 / 滤镜 / 设置）。
    fn open_audio_menu(&mut self, id: String, x: f32, y: f32, cx: &mut Context<Self>) {
        self.audio_menu = Some(CtxMenuState { source_id: id.clone(), x, y, retired: false });
        self.active_source_id = Some(id);
        cx.notify();
    }

    /// 打开右上角头像/账户下拉菜单浮层。
    fn open_account_menu(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        self.account_menu = Some(CtxMenuState { source_id: String::new(), x, y, retired: false });
        cx.notify();
    }

    /// 退出登录：清掉 session 的登录态与凭证，并复位内存中的登录相关字段。
    fn do_logout(&mut self, cx: &mut Context<Self>) {
        save_session_keep_layout(Session {
            account: String::new(),
            token: String::new(),
            status: false,
            room_id: 0,
            room_name: String::new(),
            env: self.push_env.clone(),
            push_urls: PushUrls::default(),
            ..Default::default()
        });
        self.is_logged_in = false;
        self.user_name = String::new();
        self.account = String::new();
        self.token = String::new();
        self.active_room = None;
        self.push_urls = PushUrls::default();
        self.account_menu = None;
        self.messages.clear();
        cx.notify();
    }

    /// 停止旧的、启动一路新的音频监控（换设备时调用）。
    fn restart_audio_monitor(&mut self, id: &str, kind: AudioKind, device: &str) {
        // 运行时开关：FIREPUSH_AUDIO=off 完全禁用音频监控（电平条不动），
        // 用于排查 cpal 占用问题或低性能机器回退。默认开启。
        if std::env::var("FIREPUSH_AUDIO").map(|v| v.eq_ignore_ascii_case("off")).unwrap_or(false) {
            return;
        }
        self.audio_monitors.remove(id);
        match AudioMonitor::start(kind, device) {
            Some(m) => { self.audio_monitors.insert(id.to_string(), m); }
            None => {
                log::warn!("[audio] 无法启动监控 id={id} kind={kind:?} device={device:?}");
                self.audio_monitor_failed.insert(id.to_string());
            }
        }
    }

    /// 读取某音频源的实时电平快照（无监控时返回 None）。
    pub fn audio_level_of(&self, id: &str) -> Option<AudioLevel> {
        self.audio_monitors.get(id).map(|m| m.level())
    }

    /// 写回音频源属性（名称 + AudioProps）并据设备变化重启监控。
    pub fn apply_audio_props(&mut self, id: &str, name: String, props: AudioProps) {
        for sc in &mut self.scenes {
            for s in &mut sc.sources {
                if s.id == id {
                    s.name = name.clone();
                    s.config = serde_json::to_value(&props).unwrap_or(serde_json::Value::Null);
                }
            }
        }
        if let Some(sc) = self.scenes.iter().find(|s| s.id == self.active_scene_id) {
            if let Some(s) = sc.sources.iter().find(|s| s.id == id) {
                if let Some(kind) = kind_of_source_type(s.source_type) {
                    self.restart_audio_monitor(id, kind, &props.device);
                }
            }
        }
    }

    fn add_source_of_type(&mut self, t: SourceType, cx: &mut Context<Self>) {
        // 已下线类型不再提供创建入口（仅兼容历史 scenes.json 的读取与删除）
        if t.is_retired() { return; }
        for sc in &mut self.scenes {
            if sc.id == self.active_scene_id {
                // 同类计数：新源在「已添加的同类源」里排第几（首位不带数字）
                let same = sc.sources.iter().filter(|s| s.source_type == t).count() + 1;
                let (name, w, h) = default_src(&t, same);
                // 内部 id 用 UUID v4，与显示名 / 排序彻底解耦，永不碰撞
                let id = Uuid::new_v4().to_string();
                let x = ((1920 - w) as f32) / 2.0;
                let y = ((1080 - h) as f32) / 2.0;
                let config = match t {
                    SourceType::Camera => serde_json::to_value(CameraProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Image => serde_json::to_value(ImageProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Text => serde_json::to_value(TextProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Window => serde_json::to_value(WindowProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Video => serde_json::to_value(VideoProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Mic | SourceType::SystemAudio => serde_json::to_value(AudioProps::default()).unwrap_or(serde_json::Value::Null),
                    _ => serde_json::Value::Null,
                };
                sc.sources.push(PcpushSource { id: id.clone(), name, source_type: t, visible: true, locked: false, x, y, width: w, height: h, config });
                self.active_source_id = Some(id.clone());
                break;
            }
        }
        self.src_menu_open = false;
        self.bump_scene_rev();
        cx.notify();
    }
    fn toggle_src_menu(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.src_menu_open { self.src_menu_open = false; }
        else { self.src_menu_pos = e.position; self.src_menu_open = true; }
        cx.notify();
    }
    fn close_src_menu(&mut self, cx: &mut Context<Self>) { self.src_menu_open = false; cx.notify(); }
    /// 是否有右键菜单 / 弹层处于打开状态（此时点菜单项不触发「预览框外取消选中」）。
    fn any_context_menu_open(&self) -> bool {
        self.ctx_menu.is_some()
            || self.preview_scale_menu.is_some()
            || self.src_menu_open
            || self.audio_menu.is_some()
            || self.account_menu.is_some()
    }
    /// 菜单打开时点击「菜单以外」的普通左键 → 清源选中态（与预览框外点击规则一致）。
    fn clear_selection_on_menu_dismiss(&mut self, button: MouseButton) {
        if menu_outside_left_click_deselects(button) {
            self.active_source_id = None;
        }
    }
    fn del_source(&mut self, cx: &mut Context<Self>) { if let Some(ref aid) = self.active_source_id.clone() { for sc in &mut self.scenes { if sc.id == self.active_scene_id { sc.sources.retain(|s| s.id != *aid); break; } } self.active_source_id = None; self.bump_scene_rev(); } cx.notify(); }
    fn toggle_vis(&mut self, id: &str, cx: &mut Context<Self>) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { for s in &mut sc.sources { if s.id == id { s.visible = !s.visible; break; } } break; } } self.bump_scene_rev(); cx.notify(); }
    fn toggle_lock(&mut self, id: &str, cx: &mut Context<Self>) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { for s in &mut sc.sources { if s.id == id { s.locked = !s.locked; break; } } break; } } self.bump_scene_rev(); cx.notify(); }

    fn set_active_scene(&mut self, id: String, cx: &mut Context<Self>) { self.active_scene_id = id; self.bump_scene_rev(); cx.notify(); }
    fn set_chat_tab(&mut self, tab: u8, cx: &mut Context<Self>) { self.chat_tab = tab; cx.notify(); }

    // 场景上移/下移：在场景列表里与相邻项交换位置
    fn move_scene_up(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.scenes.iter().position(|s| s.id == self.active_scene_id) {
            if i > 0 { self.scenes.swap(i, i - 1); self.bump_scene_rev(); cx.notify(); }
        }
    }
    fn move_scene_down(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.scenes.iter().position(|s| s.id == self.active_scene_id) {
            if i + 1 < self.scenes.len() { self.scenes.swap(i, i + 1); self.bump_scene_rev(); cx.notify(); }
        }
    }
    // 源上移/下移：在选中场景的源列表里与相邻项交换位置
    fn move_source_up(&mut self, cx: &mut Context<Self>) {
        if let Some(aid) = self.active_source_id.clone() {
            for sc in &mut self.scenes {
                if sc.id == self.active_scene_id {
                    if let Some(i) = sc.sources.iter().position(|s| s.id == aid) {
                        if i > 0 { sc.sources.swap(i, i - 1); self.bump_scene_rev(); cx.notify(); }
                    }
                    break;
                }
            }
        }
    }
    fn move_source_down(&mut self, cx: &mut Context<Self>) {
        if let Some(aid) = self.active_source_id.clone() {
            for sc in &mut self.scenes {
                if sc.id == self.active_scene_id {
                    if let Some(i) = sc.sources.iter().position(|s| s.id == aid) {
                        if i + 1 < sc.sources.len() { sc.sources.swap(i, i + 1); self.bump_scene_rev(); cx.notify(); }
                    }
                    break;
                }
            }
        }
    }
    fn set_active_source(&mut self, id: String, cx: &mut Context<Self>) {
        // 正在重命名该源时，点击它（含输入框、图标等任意子区域）一律不响应。
        // 这是 stop_propagation 之外的双保险：若输入框外层 div 因布局收缩导致
        // hitbox 未覆盖 Input，stop_propagation 可能不触发，此处直接拦截，避免
        // 任何重绘冲掉输入焦点。
        if self.renaming_source_id.as_deref() == Some(id.as_str()) {
            return;
        }
        // 同 id 重复点击：无状态变化，跳过重绘。
        if self.active_source_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.active_source_id = Some(id.clone());
        // 切换选中源时取消正在进行的重命名
        if self.renaming_source_id.as_deref() != Some(&id) {
            self.renaming_source_id = None;
            self.rename_ent = None;
            self.rename_blur_sub = None;
        }
        cx.notify();
    }
    /// 开始重命名：创建 InputState 并填入当前源名，立即把光标聚焦进输入框。
    fn start_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.audio_channels.iter().find(|c| c.id == id).map(|c| c.name.clone())
            .or_else(|| self.read_source(&id).map(|(_, n, _, _, _, _, _)| n))
            .unwrap_or_default();
        let ent = cx.new(|cx| InputState::new(window, cx).placeholder("源名称"));
        ent.update(cx, |st, c| { st.set_value(cur, window, c); });
        self.renaming_source_id = Some(id.clone());
        self.rename_ent = Some(ent.clone());
        cx.notify();
        // 打开重命名即聚焦：焦点挂在稳定的实体句柄上，之后 set_active_source / 整窗
        // 重绘都不会丢焦（之前只靠点击自动聚焦，被同一次点击触发的同步重绘冲掉）。
        let fh = ent.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        // 「点输入框之外任意处 = 提交」改用失焦提交：输入框失去焦点（点外部/点其它按钮/
        // 切焦点）时自动提交。基于 focus handle，不依赖任何命中框判断，绝不会把「点输入框
        // 本身」误判为外部而误提交，从而根除点击输入框失焦的 bug。
        let sub = cx.on_blur(&fh, window, |app, _w, cx| {
            if app.renaming_source_id.is_some() {
                app.commit_rename(cx);
            }
        });
        self.rename_blur_sub = Some(sub);
    }
    /// 提交重命名：读 Input 值写回源名。
    fn commit_rename(&mut self, cx: &mut Context<Self>) {
        self.rename_blur_sub = None;
        if let (Some(id), Some(ent)) = (self.renaming_source_id.clone(), self.rename_ent.clone()) {
            let v = ent.read(cx).value().to_string();
            if !v.is_empty() {
                if let Some(c) = self.audio_channels.iter_mut().find(|c| c.id == id) {
                    c.name = v.clone();
                } else {
                    for sc in &mut self.scenes {
                        for s in &mut sc.sources {
                            if s.id == id { s.name = v.clone(); }
                        }
                    }
                }
            }
        }
        self.bump_scene_rev();
        self.renaming_source_id = None;
        self.rename_ent = None;
        cx.notify();
    }
    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.rename_blur_sub = None;
        self.renaming_source_id = None;
        self.rename_ent = None;
        cx.notify();
    }

    fn send_msg(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let txt: String = self.chat_input.as_ref().unwrap().read(cx).value().to_string();
        if !txt.is_empty() {
            self.messages.push(ChatMessage { id: format!("m{}", self.messages.len()+1), msg_type: MessageType::Chat, user: "我".into(), content: txt, time: "12:33".into() });
            self.msg_count += 1;
            Self::trim_chat_messages(&mut self.messages);
        }
    }
    fn send_announce(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let txt: String = self.chat_input.as_ref().unwrap().read(cx).value().to_string();
        if !txt.is_empty() {
            self.announcement = txt.clone();
            self.messages.push(ChatMessage { id: format!("m{}", self.messages.len()+1), msg_type: MessageType::Notice, user: "主播".into(), content: txt, time: "12:33".into() });
            Self::trim_chat_messages(&mut self.messages);
        }
    }

    /// 聊天记录只保留最近 `MAX_CHAT_MESSAGES` 条：超出则丢弃最早的，避免长直播弹幕/系统消息
    /// 持续 push 导致 `messages` 只增不减、内存线性上涨（3GB 增长的主因之一）。
    fn trim_chat_messages(v: &mut Vec<ChatMessage>) {
        let n = v.len();
        if n > MAX_CHAT_MESSAGES {
            v.drain(0..n - MAX_CHAT_MESSAGES);
        }
    }

    /// 拖拽结束后把布局尺寸写回 login.json（保留登录态等其它字段）
    fn persist_layout(&self) {
        let mut s = load_session().unwrap_or_default();
        s.right_width = self.right_width;
        s.bottom_height = self.bottom_height;
        s.scene_w = self.scene_w;
        s.source_w = self.source_w;
        s.control_w = self.control_w;
        save_session(&s);
    }
}

impl Render for PcpushApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 计算预览框真实像素尺寸，供合成器单图 1:1 输出（不再写死 1280×720、不再 GPU 拉伸糊）。
        // 布局：标题栏(36) + 行(宽=内容宽, 高=内容高-36) → 预览列(flex1) | 聊天分隔(5) | 聊天面板(right_width)
        // 预览列：预览面板(flex1) | 底栏分隔(5) | 底栏(bottom_height) | 状态栏(25)
        // 预览面板内：10px 内边距 → 16:9 居中的预览框(w_full, max_h_full)
        let cs = window.bounds().size;
        let cw = cs.width.as_f32();
        let ch = cs.height.as_f32();
        let col_w = (cw - self.right_width - 5.0).max(1.0);
        let col_h = (ch - TITLEBAR_H).max(1.0);
        let panel_h = (col_h - 5.0 - self.bottom_height - STATUSBAR_H).max(1.0);
        let inner_w = (col_w - 20.0).max(1.0);
        let inner_h = (panel_h - 20.0).max(1.0);
        let mut bw = inner_w;
        let mut bh = bw * 9.0 / 16.0;
        if bh > inner_h { bh = inner_h; bw = bh * 16.0 / 9.0; }
        self.preview_box_size = Size::new(px(bw), px(bh));
        // 启动恢复为画布档时，构造期没有真实预览框尺寸，首帧在此补做居中。
        if self.canvas_view_pending_center {
            if self.preview_scale_mode == PreviewScaleMode::Canvas {
                self.center_canvas_view();
            }
            self.canvas_view_pending_center = false;
        }
        // 预览框视口左上角在窗口坐标中的位置（预览面板 left=0，10px 内边距，flex 居中）。
        self.preview_box_origin_x = 10.0 + (inner_w - bw) / 2.0;
        self.preview_box_origin_y = TITLEBAR_H + 10.0 + (inner_h - bh) / 2.0;
        self.ensure_inputs(window, cx);
        let cm_overlay = self.ctx_menu.as_ref().map(|cm| ctx_menu_overlay(cm, cx));
        let am_overlay = self.audio_menu.as_ref().map(|cm| audio_menu_overlay(cm, cx));
        let account_overlay = self.account_menu.as_ref().map(|cm| account_menu_overlay(cm, cx));
        let preview_scale_overlay = self.preview_scale_menu.as_ref()
            .map(|cm| preview_scale_menu_overlay(cm, cx));
        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(title_bar(self, cx))
            .child(div().flex_1().relative().flex().flex_row().overflow_hidden()
                .child(div().flex_1().flex().flex_col().overflow_hidden()
                    .child(preview_panel(self, cx))
                    .child(divider(DragKind::Bottom, cx))
                    .child(bottom_bar(self, cx))
                    .child(status_bar(self)))
                .child(divider(DragKind::Chat, cx))
                .child(chat_panel(self, cx)))
            .when_some(cm_overlay, |w, el| w.child(el))
            .when_some(am_overlay, |w, el| w.child(el))
            .when_some(account_overlay, |w, el| w.child(el))
            .when_some(preview_scale_overlay, |w, el| w.child(el))
    }
}

// ════════════ TITLEBAR ════════════
fn title_bar(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let main_app = cx.entity().downgrade();
    div().id("title-bar").h(px(TITLEBAR_H)).bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgba(0xffffff0f))
        .flex().items_center().flex_shrink_0()
        .child(div().flex().items_center().h_full().pl(px(12.0)).gap(px(8.0)).flex_shrink_0()
            .child(div().text_color(rgb(ACCENT)).text_xs().child("🔥"))
            .child(div().text_color(rgba(0xffffffd9)).text_sm().child("firelive Ai主播")))
        .child(div().id("title-drag").h_full().flex_1().window_control_area(WindowControlArea::Drag))
        .child(div().flex().items_center().h_full().gap(px(6.0)).flex_shrink_0()
            .child(            if app.is_logged_in {
                let un = app.user_name.clone();
                let rl = match &app.active_room {
                    Some(r) => r.name.clone(),
                    None => "请选直播id".into(),
                };
                let main_app2 = main_app.clone();
                div().flex().items_center().gap(px(6.0)).flex_shrink_0()
                    .child(div().px(px(10.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgba(0xffffff33))
                        .text_color(rgba(0xffffffd9)).text_xs().cursor_pointer().child(format!("📺 {}", rl))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                            open_room_window(cx, main_app2.clone());
                        })))
                    .child(div().w(px(1.0)).h(px(20.0)).bg(rgba(0xffffff1a)))
                    .child(div().flex().items_center().gap(px(6.0)).cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                            app.open_account_menu(e.position.x.as_f32(), e.position.y.as_f32(), cx);
                        }))
                        .child(div().w(px(22.0)).h(px(22.0)).rounded_full().bg(rgb(ACCENT))
                            .flex().items_center().justify_center().text_xs().text_color(rgb(0xffffff))
                            .child(un.chars().next().unwrap_or('U').to_string()))
                        .child(div().text_color(rgba(0xffffffd9)).text_xs().child(un)))
                    .into_any_element()
            } else {
                let main_app2 = main_app.clone();
                let main_app3 = main_app.clone();
                div().flex().items_center().gap(px(6.0)).flex_shrink_0()
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0x60A5FA)).text_xs().cursor_pointer().child("登录")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                            open_login_window(cx, main_app2.clone());
                        })))
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().bg(rgb(0x3B82F6)).border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("注册")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                            open_register_window(cx, main_app3.clone());
                        })))
                    .into_any_element()
            })
            .child(div().w(px(36.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("⚙")
                .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                    open_settings_window(cx, main_app.clone());
                }))))
        .child(div().flex().items_center().h_full().flex_shrink_0()
            .child(div().id("win-min").w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("─").window_control_area(WindowControlArea::Min)
                .hover(|s| s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff))))
            .child(div().id("win-max").w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("□").window_control_area(WindowControlArea::Max)
                .hover(|s| s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff))))
            .child(div().id("win-close").w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("✕").window_control_area(WindowControlArea::Close)
                .hover(|s| s.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff)))))
}

/// OBS `GetScaleAndCenterPos` 等价：把合成图（stream_out_w×h）contain 铺满蓝框视口。
/// 返回 contain 基准 scale（合成图像素 → 屏幕逻辑像素）；zoom 在此基准上叠乘。
/// 两档共用它，合成图边界 = 视口边界，消除此前「小矩形嵌蓝框、四周露深蓝底」的黑矩形。
fn canvas_fit_scale(app: &PcpushApp) -> f32 {
    contain_fit_scale(app.preview_box_size.width.as_f32(), app.preview_box_size.height.as_f32(),
        app.stream_out_w.max(1) as f32, app.stream_out_h.max(1) as f32)
}

/// 纯函数版 contain 基准 scale，供单元测试直接验证几何。
fn contain_fit_scale(vw: f32, vh: f32, ow: f32, oh: f32) -> f32 {
    if vw < 1.0 || vh < 1.0 || ow < 1.0 || oh < 1.0 { return 1.0; }
    (vw / ow).min(vh / oh)
}

/// 纯函数版变换几何：返回 (left, top, width, height)。
/// contain 档（zoom=1）时 w=ow*fit、h=oh*fit，居中于 (vw,vh)，边界贴视口 → 无黑矩形。
/// canvas 档叠 zoom 与 pan。
fn contain_geom(vw: f32, vh: f32, ow: f32, oh: f32, zoom: f32, pan_x: Option<f32>, pan_y: Option<f32>) -> (f32, f32, f32, f32) {
    let fit = contain_fit_scale(vw, vh, ow, oh);
    let w = ow * fit * zoom;
    let h = oh * fit * zoom;
    let x = pan_x.unwrap_or((vw - w) / 2.0);
    let y = pan_y.unwrap_or((vh - h) / 2.0);
    (x, y, w, h)
}

/// OBS 对齐：判定一次预览区左键按下是否应「取消选中」（点画面内空白）。
///
/// - `mx/my` 为窗口坐标；`box_ox/box_oy` 为蓝框原点；`gx/gy/gw/gh` 为画面变换几何。
/// - `sources` 为当前场景可见源的 `(x, y, w, h)`（虚拟坐标），按逆序（最上层在前）。
/// - 命中任一源 → 返回 false（源/手柄 handler 已 stop_propagation，此处为双保险）。
/// - 点在画面有效区外（黑边/留白）→ 返回 false。
/// - 点在画面内空白 → 返回 true。
fn blank_click_deselects(
    mx: f32, my: f32,
    box_ox: f32, box_oy: f32,
    gx: f32, gy: f32, gw: f32, gh: f32,
    sources: &[(f32, f32, f32, f32)],
) -> bool {
    let scale = gw / 1920.0;
    if scale < 0.001 || gw < 1.0 || gh < 1.0 { return false; }
    let vx = (mx - box_ox - gx) / scale;
    let vy = (my - box_oy - gy) / scale;
    // 画面有效区（虚拟坐标）：0..1920 × 0..(gh/gw*1920)，排除黑边/留白。
    let canvas_w = gw / scale;              // 恒 1920
    let canvas_h = gh / scale;              // 随视口比例，16:9 视口下为 1080
    if vx < 0.0 || vx > canvas_w || vy < 0.0 || vy > canvas_h { return false; }
    // 命中任一可见源 → 不取消（与 OBS DoSelect 的 hit-test 一致）。
    if sources.iter().any(|&(x, y, w, h)| vx >= x && vx <= x + w && vy >= y && vy <= y + h) {
        return false;
    }
    true
}

/// 判定「预览框外」的普通左键按下是否应取消源选中（见 doc/ai-tmp/preview-deselect-outside-preview.md）。
///
/// 由预览框的 `on_mouse_down_out`（capture 阶段）调用，天然保证落点在预览框外，
/// 且只清选中态、不拦截原事件（标题栏拖动 / 聊天框 / 按钮照常工作）。
/// - 仅普通左键：右键 / 中键不触发。
/// - 菜单打开期间不触发：右键菜单项本身也是左键点击，不能误清选中态。
fn outside_left_click_deselects(button: MouseButton, any_menu_open: bool) -> bool {
    button == MouseButton::Left && !any_menu_open
}

/// 菜单浮层打开时，点击「菜单以外」的普通左键是否应取消源选中。
///
/// 菜单 overlay 的 `on_mouse_down_out` 只在落点位于菜单外时触发；
/// 点菜单项不会触发本判定，因此菜单项点击始终不会清掉选中态。
fn menu_outside_left_click_deselects(button: MouseButton) -> bool {
    button == MouseButton::Left
}

/// 预览区右键一级菜单的唯一项文案（无二级子菜单）。
const PREVIEW_SCALE_MENU_LABEL: &str = "缩放至预览窗口";

/// "缩放至窗口"档：整幅输出画布 contain 等比缩放进蓝框视口，与 OBS 画布预览一致。
///
/// 所见即整幅 1920×1080 合成画布，不裁切任何源、不拉伸变形；源按其在画布中的真实矩形显示，
/// 因此选中红框 / hover 蓝框都在画布内，不会溢出蓝框，也不存在「源铺满后无空白可点」的死角。
/// 返回变换容器几何 (left, top, width, height)，与 contain_geom 同格式，供三层结构共用。
fn fit_window_geom(vw: f32, vh: f32, ow: f32, oh: f32) -> (f32, f32, f32, f32) {
    contain_geom(vw, vh, ow, oh, 1.0, None, None)
}

/// 「缩放至窗口」的源适配：按固有宽高比 contain 放进 1920×1080 虚拟画布，居中返回 (x, y, w, h)。
/// 与 OBS「适配画布 / Fit to Screen」一致：16:9 源铺满整幅画布，非 16:9 源贴一边、另一轴留黑边，
/// 不裁切、不变形。非法比例回退 16:9。
fn fit_source_to_canvas_rect(aspect: f32) -> (f32, f32, f32, f32) {
    const CW: f32 = 1920.0;
    const CH: f32 = 1080.0;
    let a = if aspect.is_finite() && aspect > 0.01 { aspect } else { CW / CH };
    let (w, h) = if a >= CW / CH { (CW, CW / a) } else { (CH * a, CH) };
    ((CW - w) / 2.0, (CH - h) / 2.0, w, h)
}

/// 预览变换几何：返回 (left, top, width, height)，相对蓝框左上角、屏幕逻辑像素。
/// 画面层 / 交互虚影层 / 实色层三层共用，保证严格对齐。
/// - 预览框档：整幅合成图 contain 铺满蓝框（zoom=1，居中，无 pan）——所见即整幅输出，与推流一致。
/// - 画布档：contain 基准 × zoom，位置由 canvas_pan_x/y 给出（默认居中，可滚轮缩放/中键平移）。
fn preview_geom(app: &PcpushApp, mode: PreviewScaleMode) -> (f32, f32, f32, f32) {
    let vw = app.preview_box_size.width.as_f32();
    let vh = app.preview_box_size.height.as_f32();
    let ow = app.stream_out_w.max(1) as f32;
    let oh = app.stream_out_h.max(1) as f32;
    match mode {
        PreviewScaleMode::FitWindow => fit_window_geom(vw, vh, ow, oh),
        PreviewScaleMode::Canvas => contain_geom(vw, vh, ow, oh, app.canvas_zoom,
            Some(app.canvas_pan_x), Some(app.canvas_pan_y)),
    }
}

/// 把若干元素装进「相对蓝框左上角」的绝对定位变换容器。
fn wrap_preview_transform(children: Vec<AnyElement>, gx: f32, gy: f32, gw: f32, gh: f32) -> AnyElement {
    div().absolute().left(px(gx)).top(px(gy)).w(px(gw)).h(px(gh))
        .children(children).into_any_element()
}

/// 源拖拽/缩放的坐标基准：返回 (屏幕像素/虚拟像素 的 scale, 参考原点 x, y)。
/// 虚拟画布恒为 1920×1080；变换容器尺寸 = preview_geom 的 (gw, gh)。
/// 两档统一：scale = gw/1920（容器宽对应整幅虚拟画布），原点 = 预览框左上角 + 容器偏移。
fn drag_coord_basis(app: &PcpushApp, bounds: Bounds<Pixels>) -> (f32, f32, f32) {
    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let (gx, gy, gw, _gh) = preview_geom(app, app.preview_scale_mode);
    (gw / 1920.0, ox + gx, oy + gy)
}

/// 取源在等比缩放时应锁定的宽高比 (w/h)。
/// - Camera/Screen/Video：优先取最新视频帧的真实分辨率比例（源固有比例，不随拉框变形）。
/// - Image/Color/Text 等：无固有比例，回退到当前源的 (w/h)。
/// 取不到帧或比例非法时也回退到当前矩形比例。
fn source_aspect(app: &PcpushApp, s: &PcpushSource) -> f32 {
    let frame_wh: Option<(u32, u32)> = match s.source_type {
        SourceType::Camera => app.cam_previews.get(&s.id)
            .and_then(|c| c.latest.lock().ok())
            .and_then(|g| g.as_ref().map(|f| (f.width, f.height))),
        SourceType::Screen => app.screen_previews.get(&s.id)
            .and_then(|c| c.latest.lock().ok())
            .and_then(|g| g.as_ref().map(|f| (f.width, f.height))),
        #[cfg(feature = "live")]
        SourceType::Video => app.video_previews.get(&s.id)
            .and_then(|v| v.video.lock().ok())
            .and_then(|g| g.as_ref().map(|f| (f.width, f.height))),
        _ => None,
    };
    if let Some((w, h)) = frame_wh {
        if w > 0 && h > 0 { return w as f32 / h as f32; }
    }
    s.width as f32 / s.height.max(1) as f32
}

fn preview_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    let srcs: Vec<PcpushSource> = app.scenes.iter().filter(|s| s.id == sid).flat_map(|s| s.sources.iter()).cloned().collect();
    let active_id = app.active_source_id.clone();
    let mode = app.preview_scale_mode;
    let zoom = app.canvas_zoom;
    // 三层共用同一变换几何（相对蓝框左上角、屏幕像素），保证画面/标记严格对齐。
    let (gx, gy, gw, gh) = preview_geom(app, mode);
    // 三层源栈：画面内容（Image/Color/占位）/ 交互虚影标记 / 框内实色标记。
    let stack_picture = build_source_stack(app, &srcs, &active_id, cx, StackLayer::Picture);
    let stack_ghost = build_source_stack(app, &srcs, &active_id, cx, StackLayer::Ghost);
    let stack_solid = build_source_stack(app, &srcs, &active_id, cx, StackLayer::Solid);
    // 层1 内容 = 合成图（Camera/Screen 统一绘制）+ Picture 源内容。
    let mut layer1: Vec<AnyElement> = vec![if let Some(c) = &app.preview_canvas {
        div().absolute().inset_0().child(c.clone()).into_any_element()
    } else {
        div().into_any_element()
    }];
    layer1.extend(stack_picture);
    div().flex_1().bg(rgb(PREVIEW_BG)).overflow_hidden().flex().flex_col()
        .child(div().flex_1().flex().p(px(10.0)).min_h_0()
            .child(div().flex_1().flex().items_center().justify_center().min_h_0()
                .child(div().aspect_ratio(16.0 / 9.0).w_full().max_h_full()
                    .bg(rgb(BG_SECONDARY))
                    .border_1().border_color(rgb(ACCENT))
                    .rounded_sm().relative()
                    // ── 三层结构（z 从下到上）：画面裁在蓝框内，标记可溢出蓝框、越界段显示虚影 ──
                    // 层1 画面层：合成图 + 源内容，严格裁在蓝框内（overflow_hidden），输出范围不变。
                    .child(div().absolute().inset_0().overflow_hidden()
                        .child(wrap_preview_transform(layer1, gx, gy, gw, gh)))
                    // 层2 交互虚影层：不裁切，整层半透明 → 溢出蓝框的标记显示为虚影；
                    //     交互命中和拖拽 handler 挂在这一层，框外手柄也能拖。
                    .child(div().absolute().inset_0().opacity(0.38)
                        .child(wrap_preview_transform(stack_ghost, gx, gy, gw, gh)))
                    // 层3 实色层：裁在蓝框内、无交互，框内实色盖住层2 虚影；框外层3 被裁 → 只剩虚影。
                    .child(div().absolute().inset_0().overflow_hidden()
                        .child(wrap_preview_transform(stack_solid, gx, gy, gw, gh)))
                    // 缩放倍率角标（仅画布档）；合成后端降级状态已改为写日志，不在预览框内显示
                    .when(mode == PreviewScaleMode::Canvas, |d| d.child(
                        div().absolute().bottom(px(22.0)).right(px(6.0))
                            .px(px(6.0)).py(px(2.0)).rounded_sm()
                            .bg(gpui::rgba(0x0a0a14cc)).text_xs().text_color(gpui::rgb(0xffffff))
                            .child(format!("{}% · 中键平移", (zoom * 100.0).round() as i32))
                    ))
                    // ── 通用交互：预览框外取消选中 / 右键菜单 / 滚轮缩放 / 中键平移 / 双击还原 ──
                    // 预览框外普通左键点击（标题栏、聊天框、侧栏、按钮等）→ 取消选中。
                    // on_mouse_down_out 为 capture 阶段、只检查落点是否在预览框外，
                    // 不 stop_propagation，原有按钮/标题栏操作不受影响。
                    .on_mouse_down_out(cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        if outside_left_click_deselects(e.button, app.any_context_menu_open())
                            && app.active_source_id.take().is_some()
                        {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        app.open_preview_scale_menu(e, cx);
                    }))
                    .on_scroll(cx.listener(|app, e: &ScrollEvent, _w, cx| {
                        if app.preview_scale_mode == PreviewScaleMode::Canvas {
                            app.canvas_wheel_zoom(e, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        if app.preview_scale_mode == PreviewScaleMode::Canvas {
                            app.canvas_pan_drag = Some((e.position.x.as_f32(), e.position.y.as_f32(), app.canvas_pan_x, app.canvas_pan_y));
                        }
                    }))
                    .on_mouse_move(cx.listener(|app, e: &MouseMoveEvent, _w, cx| {
                        if app.preview_scale_mode == PreviewScaleMode::Canvas {
                            if let Some((mx0, my0, px0, py0)) = app.canvas_pan_drag {
                                // pan 单位就是屏幕像素，随鼠标 1:1 移动。
                                app.canvas_pan_x = px0 + (e.position.x.as_f32() - mx0);
                                app.canvas_pan_y = py0 + (e.position.y.as_f32() - my0);
                                cx.notify();
                            }
                        }
                        // P4 OBS 对齐：hover 蓝框命中。用坐标换算而非 on_hover，
                        // 避免 GPUI 键盘抑制 hover 的 modality 行为干扰；逆序取最上层命中源。
                        let (gx, gy, gw, _) = preview_geom(app, app.preview_scale_mode);
                        let scale = gw / 1920.0;
                        let new_hover = if scale > 0.001 {
                            let vx = (e.position.x.as_f32() - app.preview_box_origin_x - gx) / scale;
                            let vy = (e.position.y.as_f32() - app.preview_box_origin_y - gy) / scale;
                            let sid = app.active_scene_id.clone();
                            app.scenes.iter().find(|s| s.id == sid)
                                .and_then(|scene| scene.sources.iter().rev().find(|s| {
                                    s.visible && vx >= s.x && vx <= s.x + s.width as f32
                                        && vy >= s.y && vy <= s.y + s.height as f32
                                }))
                                .map(|s| s.id.clone())
                        } else { None };
                        if app.hover_source_id != new_hover {
                            app.hover_source_id = new_hover;
                            cx.notify();
                        }
                    }))
                    .on_mouse_exit(cx.listener(|app, _e, _w, cx| {
                        if app.hover_source_id.take().is_some() { cx.notify(); }
                    }))
                    .on_mouse_up(MouseButton::Middle, cx.listener(|app, _e, _w, cx| {
                        app.canvas_pan_drag = None; cx.notify();
                    }))
                    .on_mouse_up_out(MouseButton::Middle, cx.listener(|app, _e, _w, cx| {
                        app.canvas_pan_drag = None; cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        // 双击还原 100%（点在源上会被源 handler 拦截，点空白处生效）。
                        if app.preview_scale_mode == PreviewScaleMode::Canvas && e.click_count >= 2 {
                            app.canvas_reset_view(cx);
                        }
                        // OBS 对齐：点击预览画面内空白 → 取消选中（红框 + 手柄消失）。
                        // 命中源/手柄时其 handler 已 stop_propagation，不会冒泡到本 handler。
                        // 本层再按坐标判定一次（双保险），并排除黑边/留白。
                        let (gx, gy, gw, gh) = preview_geom(app, app.preview_scale_mode);
                        let sid = app.active_scene_id.clone();
                        let vis_srcs: Vec<(f32, f32, f32, f32)> = app.scenes.iter()
                            .find(|s| s.id == sid)
                            .map(|sc| sc.sources.iter().filter(|s| s.visible)
                                .map(|s| (s.x, s.y, s.width as f32, s.height as f32)).collect())
                            .unwrap_or_default();
                        let mx = e.position.x.as_f32(); let my = e.position.y.as_f32();
                        if blank_click_deselects(mx, my,
                            app.preview_box_origin_x, app.preview_box_origin_y,
                            gx, gy, gw, gh, &vis_srcs) && app.active_source_id.is_some() {
                            app.active_source_id = None;
                            cx.notify();
                        }
                    }))
                    // 拖动移动
                    .on_drag_move::<SourceDragMove>(cx.listener(|app, e: &DragMoveEvent<SourceDragMove>, _w, cx| {
                        if let Some(ds) = app.drag_state.clone() {
                            if matches!(ds.mode, DragMode::Move) {
                                let (scale, ox, oy) = drag_coord_basis(app, e.bounds);
                                if scale < 0.001 { return; }
                                let cur_vx = (e.event.position.x.as_f32() - ox) / scale;
                                let cur_vy = (e.event.position.y.as_f32() - oy) / scale;
                                let start_vx = (ds.start_mx - ox) / scale;
                                let start_vy = (ds.start_my - oy) / scale;
                                app.update_source_rect(&ds.source_id, ds.orig_x + (cur_vx - start_vx), ds.orig_y + (cur_vy - start_vy), ds.orig_w, ds.orig_h);
                                cx.notify();
                            }
                        }
                    }))
                    // 拖动缩放
                    .on_drag_move::<SourceDragResize>(cx.listener(|app, e: &DragMoveEvent<SourceDragResize>, _w, cx| {
                        if let Some(ds) = app.drag_state.clone() {
                            if let DragMode::Resize(h) = ds.mode {
                                let (scale, ox, oy) = drag_coord_basis(app, e.bounds);
                                if scale < 0.001 { return; }
                                let cur_vx = (e.event.position.x.as_f32() - ox) / scale;
                                let cur_vy = (e.event.position.y.as_f32() - oy) / scale;
                                let start_vx = (ds.start_mx - ox) / scale;
                                let start_vy = (ds.start_my - oy) / scale;
                                let dx = cur_vx - start_vx; let dy = cur_vy - start_vy;
                                // OBS 规则：所有红手柄（四角 + 四边）默认等比缩放；
                                // 按住 Shift 临时解锁为自由拉伸（与 OBS 的 Shift 一致）。
                                let lock_aspect = !e.event.modifiers.shift;
                                let (nx, ny, nw, nh) = compute_resize_rect(
                                    h, ds.aspect,
                                    (ds.orig_x, ds.orig_y, ds.orig_w, ds.orig_h),
                                    dx, dy, lock_aspect,
                                );
                                app.update_source_rect(&ds.source_id, nx, ny, nw, nh);
                                cx.notify();
                            }
                        }
                    })))))
}

/// 源栈渲染层次：画面层只画内容、虚影交互层画标记+交互、实色视觉层只画标记（框内盖住虚影）。
#[derive(Clone, Copy, PartialEq)]
enum StackLayer { Picture, Ghost, Solid }

/// 预览画布内的源栈：逆序渲染（index0 最后画=最上层），选中项叠加红框、四边间距线、8 缩放手柄。
/// layer 控制渲染哪些部分与是否挂交互，避免三层重复 id/handler。
fn build_source_stack(app: &PcpushApp, srcs: &[PcpushSource], active_id: &Option<String>, cx: &mut Context<PcpushApp>, layer: StackLayer) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = Vec::new();
    if srcs.is_empty() {
        // 空场景：零占位文字，预览区只显示深底。
        return v;
    }
    for s in srcs.iter().rev() {
        if !s.visible { continue; }
        let left = s.x / 1920.0;
        let top = s.y / 1080.0;
        let wpct = s.width as f32 / 1920.0;
        let hpct = s.height as f32 / 1080.0;
        let selected = active_id.as_ref().map_or(false, |a| a == &s.id);
        let sx = s.x; let sy = s.y; let sw = s.width as f32; let sh = s.height as f32;
        let mut boxdiv = div().absolute()
            .left(relative(left)).top(relative(top))
            .w(relative(wpct)).h(relative(hpct));
        // 选中框只画在标记层（Ghost/Solid），画面层（Picture）不画。
        // P4 OBS 对齐：恒定 2px 实线（百分比定位 + px 边框，不随 zoom 变粗）。
        if selected && layer != StackLayer::Picture {
            boxdiv = boxdiv.border_2().border_color(rgb(0xe74c3c));
        } else if !selected && layer != StackLayer::Picture
            && app.hover_source_id.as_ref().map_or(false, |h| h == &s.id) {
            // P4 OBS 对齐：hover 蓝色框（无手柄），选中态优先画红框。
            boxdiv = boxdiv.border_2().border_color(rgb(0x4a9eff));
        }
        // 内容层：画面层画源画面（无交互）；虚影层画透明命中盒+交互；实色层不画内容（让画面层透出）。
        let idc = s.id.clone();
        let content: AnyElement = if layer == StackLayer::Picture {
            div().size_full().child(source_preview_content(app, s)).into_any_element()
        } else if layer == StackLayer::Ghost {
            div().size_full().id(SharedString::from(format!("sc-{}", s.id)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |app, e: &MouseDownEvent, _w, cx| {
                    app.active_source_id = Some(idc.clone());
                    app.drag_state = Some(DragState {
                        source_id: idc.clone(), mode: DragMode::Move,
                        start_mx: e.position.x.as_f32(), start_my: e.position.y.as_f32(),
                        orig_x: sx, orig_y: sy, orig_w: sw, orig_h: sh,
                        aspect: 1.0, // Move 模式忽略 aspect
                    });
                    // 关键: GPUI 的 on_mouse_down 默认不阻止冒泡, 重叠源的底层 handler 也会触发
                    // 并覆盖 drag_state(冒泡顺序使底层后跑). 这里 stop 掉, 让最顶层(视觉在上)源独占点击.
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_drag(SourceDragMove { id: s.id.clone() }, |_v, _off, _w, cx| { cx.new(|_| DragOverlay) })
                .into_any_element()
        } else {
            div().size_full().into_any_element()
        };
        boxdiv = boxdiv.child(content);
        // 选中时叠加 8 缩放手柄：Ghost 层挂 id+交互（框外也能拖），Solid 层纯视觉（无 id，避免重复）。
        if selected && layer != StackLayer::Picture {
            for (handle, (hl, ht)) in [
                (ResizeHandle::TL, (0.0, 0.0)), (ResizeHandle::TR, (1.0, 0.0)),
                (ResizeHandle::BL, (0.0, 1.0)), (ResizeHandle::BR, (1.0, 1.0)),
                (ResizeHandle::T, (0.5, 0.0)), (ResizeHandle::B, (0.5, 1.0)),
                (ResizeHandle::L, (0.0, 0.5)), (ResizeHandle::R, (1.0, 0.5)),
            ] {
                let idh = s.id.clone();
                let src_aspect = source_aspect(app, s);
                let cur = match handle {
                    ResizeHandle::TL | ResizeHandle::BR => CursorStyle::ResizeUpLeftDownRight,
                    ResizeHandle::TR | ResizeHandle::BL => CursorStyle::ResizeUpRightDownLeft,
                    ResizeHandle::T | ResizeHandle::B => CursorStyle::ResizeUpDown,
                    ResizeHandle::L | ResizeHandle::R => CursorStyle::ResizeLeftRight,
                };
                // P4 OBS 对齐：8 手柄改红色实心方块（8px），不再用空心 border。
                let hd_base = div().absolute().left(relative(hl)).top(relative(ht))
                    .ml(px(-4.0)).mt(px(-4.0))
                    .w(px(8.0)).h(px(8.0))
                    .bg(rgb(0xe74c3c))
                    .cursor(cur);
                let hd: AnyElement = if layer == StackLayer::Ghost {
                    hd_base.id(SharedString::from(format!("hd-{}-{:?}", s.id, handle)))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |app, e: &MouseDownEvent, _w, cx| {
                            app.active_source_id = Some(idh.clone());
                            app.drag_state = Some(DragState {
                                source_id: idh.clone(), mode: DragMode::Resize(handle),
                                start_mx: e.position.x.as_f32(), start_my: e.position.y.as_f32(),
                                orig_x: sx, orig_y: sy, orig_w: sw, orig_h: sh,
                                aspect: src_aspect,
                            });
                            // 同上: 点缩放手柄时阻止冒泡, 避免底层源 body 的 Move handler 也触发
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_drag(SourceDragResize { id: s.id.clone(), handle }, |_v, _off, _w, cx| { cx.new(|_| DragOverlay) })
                        .into_any_element()
                } else {
                    hd_base.into_any_element()
                };
                boxdiv = boxdiv.child(hd);
            }
        }
        v.push(boxdiv.into_any_element());
        if selected && layer != StackLayer::Picture {
            let cx_pct = (s.x + s.width as f32 / 2.0) / 1920.0;
            let cy_pct = (s.y + s.height as f32 / 2.0) / 1080.0;
            let bot_pct = (s.y + s.height as f32) / 1080.0;
            let right_pct = (s.x + s.width as f32) / 1920.0;
            let red = rgb(0xe74c3c);
            v.push(div().absolute().left(relative(cx_pct)).top(relative(0.0)).w(px(1.0)).h(relative(top)).bg(red).into_any_element());
            v.push(div().absolute().left(relative(cx_pct)).top(relative(bot_pct)).w(px(1.0)).h(relative(1.0 - bot_pct)).bg(red).into_any_element());
            v.push(div().absolute().left(relative(0.0)).top(relative(cy_pct)).w(relative(left)).h(px(1.0)).bg(red).into_any_element());
            v.push(div().absolute().left(relative(right_pct)).top(relative(cy_pct)).w(relative(1.0 - right_pct)).h(px(1.0)).bg(red).into_any_element());
            // 四边间距距离标注（虚拟坐标 px）
            let dist_label = |mx: f32, my: f32, txt: String| -> AnyElement {
                div().absolute().left(relative(mx)).top(relative(my))
                    .ml(px(-22.0)).mt(px(-8.0)).w(px(44.0)).h(px(16.0))
                    .flex().items_center().justify_center()
                    .bg(gpui::rgb(0x0a0a14)).text_xs().text_color(red)
                    .child(txt).into_any_element()
            };
            v.push(dist_label(cx_pct, top / 2.0, format!("{}px", s.y as i32)));
            v.push(dist_label(cx_pct, (bot_pct + 1.0) / 2.0, format!("{}px", (1080.0 - (s.y + s.height as f32)) as i32)));
            v.push(dist_label(left / 2.0, cy_pct, format!("{}px", s.x as i32)));
            v.push(dist_label((right_pct + 1.0) / 2.0, cy_pct, format!("{}px", (1920.0 - (s.x + s.width as f32)) as i32)));
        }
    }
    v
}

/// 该类型的源是否由合成图统一绘制、此处应返回透明 div 透传（而非画占位盒盖住画面）。
/// 6 个菜单源全部是「帧源」，画面由 preview_canvas 合成；缺一就会无画面。
fn preview_passthrough(t: SourceType) -> bool {
    t.is_menu_supported()
}

fn source_preview_content(_app: &PcpushApp, s: &PcpushSource) -> AnyElement {
    let placeholder = |txt: &str| -> AnyElement {
        div().w_full().h_full().flex().items_center().justify_center()
            .text_color(rgb(TEXT_MUTED)).text_xs().child(txt.to_string()).into_any_element()
    };
    // 帧源由唯一合成图 preview_canvas 绘制，此处透明透传；
    // 选中框 / 缩放手柄仍由 build_source_stack 叠加在该透明盒子上，交互完全保留。
    if preview_passthrough(s.source_type) {
        return div().w_full().h_full().into_any_element();
    }
    // 历史 scenes.json 残留的已下线类型：保留数据可删除，不参与合成。
    if s.source_type.is_retired() {
        return placeholder("该源类型已下线");
    }
    placeholder(&s.name)
}

// ════════════ DRAGGABLE DIVIDER ════════════
/// 通用可拖拽分隔线：横向(col-resize)调面板宽，纵向(row-resize)调高度。
/// 拖动时用 window.capture_pointer 捕获指针，mouse_up 时写回 Session。
fn divider(kind: DragKind, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let id = match kind {
        DragKind::Chat => "div-chat",
        DragKind::Bottom => "div-bottom",
        DragKind::Scene => "div-scene",
        DragKind::Source => "div-source",
        DragKind::Control => "div-control",
        DragKind::Mixer => "div-mixer",
    };
    let row = kind == DragKind::Bottom;
    // 外层保留 5px 命中区便于抓取；内层只画 1.5px 可见细线（视觉 1.5px，拖拽手感不变）
    div()
        .id(id)
        .flex_shrink_0()
        .flex().justify_center().items_center()
        .when(row, |d| d.h(px(5.0)).w_full())
        .when(!row, |d| d.w(px(5.0)).h_full())
        .cursor(if row { CursorStyle::ResizeUpDown } else { CursorStyle::ResizeLeftRight })
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, e: &MouseDownEvent, w, cx| {
            let sc = if row { e.position.y.as_f32() } else { e.position.x.as_f32() };
            let size = match kind {
                DragKind::Chat => a.right_width,
                DragKind::Bottom => a.bottom_height,
                DragKind::Scene => a.scene_w,
                DragKind::Source => a.source_w,
                DragKind::Control => a.control_w,
                DragKind::Mixer => a.mixer_w,
            };
            a.drag = Some((kind, sc, size));
            arm_drag(w, cx.weak_entity());
        }))
        .child(div()
            .when(row, |d| d.h(px(1.5)).w_full())
            .when(!row, |d| d.w(px(1.5)).h_full())
            .bg(rgb(BORDER)))
}

// ════════════ BOTTOM BAR ════════════
fn bottom_bar(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    div().h(px(app.bottom_height)).flex().flex_row().bg(rgb(BG_PRIMARY))
        .overflow_hidden().flex_shrink_0()
        .child(scene_panel(app, cx))
        .child(divider(DragKind::Scene, cx))
        .child(source_panel(app, cx))
        .child(divider(DragKind::Source, cx))
        .child(mixer_panel(app, cx))
        .child(divider(DragKind::Mixer, cx))
        .child(control_panel(app, cx))
        .child(divider(DragKind::Control, cx))
        .child(notice_bar(app, cx))
}

/// 推流/系统通知横幅：渲染在 bottom_bar 末尾——即「控制面板右侧、聊天面板左侧」那块空地。
/// 报错红色高亮，普通提示琥珀色；无通知时显示就绪状态。失败报错会一直挂着，不随 toast 自动消失。
fn notice_bar(app: &PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    div().flex_1().h_full().min_w_0().flex().items_center().px(px(10.0)).gap(px(8.0))
        .when_some(app.notice.clone(), |this, msg| {
            let lower = msg.to_lowercase();
            let is_err = lower.contains("失败")
                || lower.contains("错误")
                || lower.contains("invalid")
                || lower.contains("error")
                || lower.contains("failed")
                || lower.contains("fail");
            let fg = if is_err { rgb(0xef4444) } else { rgb(0xf59e0b) };
            let fg2 = if is_err { rgb(0xfca5a5) } else { rgb(0xfcd34d) };
            let label = if is_err { "⚠ 出错" } else { "ℹ 提示" }.to_string();
            let msg_for_copy = msg.clone();
            this.child(
                div().flex().items_center().gap(px(8.0))
                    .child(div().text_color(fg).text_xs().child(label))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_color(fg2).text_xs().child(msg))
                    .child(div().size(px(18.0)).flex().flex_none().items_center().justify_center().rounded_sm().cursor_pointer()
                        .hover(|h| h.bg(rgba(0xffffff20)))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_app, _e, _w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(msg_for_copy.clone()));
                        }))
                        .child(div().text_color(fg2).text_xs().child("📋")))
            )
        })
        .when(app.notice.is_none(), |this| {
            this.child(div().flex().items_center().gap(px(6.0))
                .child(div().size(px(7.0)).rounded_full().bg(rgb(BG_SUCCESS)))
                .child(div().text_color(rgb(BG_SUCCESS)).text_xs().child("就绪")))
        })
}

fn panel_header(title: &str) -> impl IntoElement {
    div().flex().items_center().justify_between().px(px(12.0)).py(px(8.0))
        .bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgb(BORDER))
        .text_xs().text_color(rgb(TEXT_PRIMARY)).child(title.to_string())
}

/// 统一的图标按钮外观（用于场景/源面板的添加/上移/下移/删除）。
/// `id` 必须唯一且稳定：GPUI 的 hover 依赖持久 element_state，只有带稳定 id 的
/// Stateful 元素才能在 hover 时正确注册并触发重绘（纯 div() 无 id 不会触发 hover）。
/// `filled` = 强调色填充（添加）；`danger` = 危险操作（删除，hover 变红）。
fn icon_button(id: &'static str, icon: Icon, filled: bool, danger: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(if filled { rgb(ACCENT) } else { rgb(BORDER) })
        .when(filled, |d| d.bg(rgb(ACCENT)).hover(|h| h.bg(rgb(ACCENT_HOVER))))
        .when(!filled && !danger, |d| d.hover(|h| h.bg(rgb(BG_HOVER))))
        .when(!filled && danger, |d| d.text_color(rgb(TEXT_SECONDARY)).hover(|h| h.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff))))
        .child(icon)
}

// ════════════ 源添加菜单 ════════════
struct SrcMenuItem { id: &'static str, label: &'static str, typ: SourceType }
/// 教育 / 电商 / 带货直播定位：仅保留 6 个真实可进推流画布的画面源。
/// 音频统一由底部混音器全局通道管理，不再作为源菜单项。
const SRC_MENU_VISUAL: &[SrcMenuItem] = &[
    SrcMenuItem { id: "mi-camera", label: "摄像头",   typ: SourceType::Camera },
    SrcMenuItem { id: "mi-screen", label: "屏幕采集", typ: SourceType::Screen },
    SrcMenuItem { id: "mi-window", label: "窗口采集", typ: SourceType::Window },
    SrcMenuItem { id: "mi-video",  label: "本地视频", typ: SourceType::Video },
    SrcMenuItem { id: "mi-image",  label: "本地图片", typ: SourceType::Image },
    SrcMenuItem { id: "mi-text",   label: "文本",     typ: SourceType::Text },
];

/// 单个菜单项：图标 + 文字，hover 高亮，点击创建对应源并关闭菜单。
fn menu_row(item: &SrcMenuItem, cx: &mut Context<PcpushApp>) -> AnyElement {
    let t = item.typ;
    div().id(item.id)
        .flex().items_center().gap(px(8.0))
        .px(px(8.0)).py(px(5.0)).rounded_sm()
        .cursor_pointer()
        .text_color(rgb(TEXT_SECONDARY))
        .hover(|h| h.bg(rgb(BG_HOVER)))
        .child(menu_icon(t).size(px(15.0)))
        .child(div().text_xs().child(item.label.to_string()))
        .on_mouse_down(MouseButton::Left, cx.listener(move |app, _e, _w, cx| app.add_source_of_type(t, cx)))
        .into_any_element()
}

/// 一个分组：小标题 + 若干菜单项。
fn menu_section(title: &str, items: &[SrcMenuItem], cx: &mut Context<PcpushApp>) -> AnyElement {
    div().flex().flex_col().gap_y_0p5()
        .child(div().px(px(8.0)).py(px(2.0)).text_xs().text_color(rgb(TEXT_MUTED)).child(title.to_string()))
        .children(items.iter().map(|it| menu_row(it, cx)))
        .into_any_element()
}

/// 源面板「+」弹出的分类菜单浮层（窗口级，可逃出面板 overflow 裁剪；点外部自动关闭）。
/// 源项右键菜单浮层（设置 / 重命名）。
fn ctx_menu_overlay(cm: &CtxMenuState, cx: &mut Context<PcpushApp>) -> AnyElement {
    let pos = Point::new(px(cm.x), px(cm.y));
    let retired = cm.retired;
    deferred(
        anchored()
            .position(pos)
            .snap_to_window_with_margin(px(8.))
            .anchor(Anchor::TopLeft)
            .child(
                div()
                    .id("src-ctx-menu")
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        app.clear_selection_on_menu_dismiss(e.button);
                        app.ctx_menu = None; cx.notify();
                    }))
                    .min_w(px(150.0))
                    .popover_style(cx)
                    .p_1().rounded_sm()
                    .text_color(rgb(TEXT_SECONDARY))
                    .when(!retired, |d| d
                        .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                            .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                            .child(Icon::new(IconName::Settings).text_color(rgb(TEXT_SECONDARY)).size(px(14.0)))
                            .child(div().text_xs().child("设置"))
                            .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, w, cx| {
                                let (id, is_audio) = match app.ctx_menu.as_ref() {
                                    Some(c) => {
                                        let t = app.read_source(&c.source_id).map(|r| r.0);
                                        (Some(c.source_id.clone()), t.map_or(false, |t| kind_of_source_type(t).is_some()))
                                    }
                                    None => (None, false),
                                };
                                app.ctx_menu = None;
                                if let Some(id) = id {
                                    let weak = cx.entity().downgrade();
                                    if is_audio { open_audio_props_window(cx, weak, id); }
                                    else { open_source_props_window(cx, weak, id); }
                                }
                                cx.notify();
                            })))
                        .child(div().h(px(1.0)).my(px(2.0)).mx(px(4.0)).bg(rgb(BORDER))))
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(Icon::empty().path("icons/type.svg").text_color(rgb(TEXT_SECONDARY)).size(px(14.0)))
                        .child(div().text_xs().child("重命名"))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, w, cx| {
                            let id = app.ctx_menu.as_ref().map(|c| c.source_id.clone());
                            app.ctx_menu = None;
                            if let Some(id) = id { app.start_rename(id, w, cx); } else { cx.notify(); }
                        })))
            )
    ).with_priority(1).into_any_element()
}

/// 预览区右键一级菜单：唯一项「缩放至预览窗口」，点击执行 OBS 适配画布。
/// 历史 Canvas 档代码保留（滚轮缩放 / 中键平移 / 双击还原），但不再提供菜单入口。
fn preview_scale_menu_overlay(
    cm: &CtxMenuState,
    cx: &mut Context<PcpushApp>,
) -> AnyElement {
    let pos = Point::new(px(cm.x), px(cm.y));
    deferred(
        anchored()
            .position(pos)
            .snap_to_window_with_margin(px(8.))
            .anchor(Anchor::TopLeft)
            .child(
                div()
                    .id("preview-scale-menu")
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        app.clear_selection_on_menu_dismiss(e.button);
                        app.preview_scale_menu = None;
                        cx.notify();
                    }))
                    .min_w(px(176.0))
                    .popover_style(cx)
                    .p_1().rounded_sm()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(div().text_xs().child(PREVIEW_SCALE_MENU_LABEL))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, _w, cx| {
                            app.fit_active_source_to_canvas(cx);
                        })))
            )
    ).with_priority(1).into_any_element()
}

fn src_add_overlay(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let pos = app.src_menu_pos;
    deferred(
        anchored()
            .position(pos)
            .snap_to_window_with_margin(px(8.))
            .anchor(Anchor::TopLeft)
            .child(
                div()
                    .id("src-add-menu")
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        app.clear_selection_on_menu_dismiss(e.button);
                        app.close_src_menu(cx);
                    }))
                    .min_w(px(190.0))
                    .popover_style(cx)
                    .p_1().rounded_sm()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(menu_section("画面来源", SRC_MENU_VISUAL, cx))
            )
    ).with_priority(1).into_any_element()
}

fn scene_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    let (viewport, list) = panel_scroll_container(PANEL_SCROLL_IDS[0], 4.0);
    div().w(px(app.scene_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("场景"))
        .child(viewport.child(list
                .children(app.scenes.iter().map(|s| {
                    let sel = s.id == sid;
                    let id = s.id.clone();
                    div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(6.0)).rounded_sm()
                        .bg(if sel { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
                        .text_color(if sel { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                        .text_sm().cursor_pointer().child(s.name.clone())
                        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.set_active_scene(id.clone(), cx)))
                }))))
        .child({
            let sidx = app.scenes.iter().position(|s| s.id == app.active_scene_id);
            let up_dis = sidx == Some(0);
            let down_dis = sidx.map_or(true, |i| i + 1 >= app.scenes.len());
            let del_dis = app.scenes.len() <= 1;
            div().flex().items_center().justify_center().gap(px(6.0)).px(px(8.0)).py(px(6.0))
                .border_t_1().border_color(rgb(BORDER)).bg(rgb(BG_SECONDARY)).rounded_b_sm()
                .child(icon_button("scene-add", Icon::new(IconName::Plus).text_color(rgb(0xffffff)).size(px(16.0)), true, false)
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.add_scene(cx))))
                .child(icon_button("scene-up", Icon::new(IconName::ArrowUp).text_color(rgb(ACCENT)).size(px(16.0)), false, false)
                    .when(!up_dis, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.move_scene_up(cx))))
                    .when(up_dis, |d| d.opacity(0.35).cursor(CursorStyle::Arrow)))
                .child(icon_button("scene-down", Icon::new(IconName::ArrowDown).text_color(rgb(ACCENT)).size(px(16.0)), false, false)
                    .when(!down_dis, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.move_scene_down(cx))))
                    .when(down_dis, |d| d.opacity(0.35).cursor(CursorStyle::Arrow)))
                .child(icon_button("scene-del", Icon::new(IconName::Close).size(px(16.0)), false, true)
                    .when(!del_dis, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.del_scene(cx))))
                    .when(del_dis, |d| d.opacity(0.35).cursor(CursorStyle::Arrow)))
        })
}

fn source_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    let srcs: Vec<PcpushSource> = app.scenes.iter().filter(|s| s.id == sid).flat_map(|s| s.sources.iter()).cloned().collect();
    let (viewport, list) = panel_scroll_container(PANEL_SCROLL_IDS[1], 4.0);
    div().w(px(app.source_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("源"))
        .child(viewport.child(list
                .children(if srcs.is_empty() {
                // 空列表：零占位文字，保持空白面板。
                Vec::new()
            } else {
                let rename_ent = app.rename_ent.clone();
                srcs.iter().map(|s| {
                    let id_v = s.id.clone(); let id_l = s.id.clone(); let id_a = s.id.clone(); let id_r = s.id.clone();
                    let nm = s.name.clone(); let vis = s.visible; let lk = s.locked;
                    let active = app.active_source_id.as_ref().map_or(false, |a| a == &s.id);
                    let renaming = app.renaming_source_id.as_deref() == Some(s.id.as_str());
                    let is_audio = kind_of_source_type(s.source_type).is_some();
                    let retired = s.source_type.is_retired();
                        div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(5.0)).rounded_sm()
                        .bg(if active { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
                        .text_color(if !vis { rgb(TEXT_MUTED) } else if active { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) }).text_xs()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.set_active_source(id_a.clone(), cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |a, e: &MouseDownEvent, _w, cx| {
                            let retired = a.read_source(&id_r).map_or(false, |(t, ..)| t.is_retired());
                            a.ctx_menu = Some(CtxMenuState { source_id: id_r.clone(), x: e.position.x.as_f32(), y: e.position.y.as_f32(), retired });
                            a.active_source_id = Some(id_r.clone());
                            cx.notify();
                        }))
                        .child(src_type_icon(&s.source_type, !vis))
                        .child(if renaming {
                            div()
                                .id(SharedString::from(format!("rename-input-{}", s.id)))
                                .flex_1().min_w(px(0.0))
                                .flex().items_center().gap(px(4.0))
                                // 点该容器「之外」任意处（其它面板/预览/滑块/场景栏等）= 提交收起；
                                // 点输入框/✓/✗ 属「内部」不触发，按钮各自提交/取消。
                                .on_mouse_down_out(cx.listener(|a, _e, _w, cx| if a.renaming_source_id.is_some() { a.commit_rename(cx); }))
                                .child(Input::new(rename_ent.as_ref().unwrap()).text_color(rgb(0x000000)).into_any_element())
                                .child(div().w(px(20.0)).h(px(20.0)).flex().items_center().justify_center().rounded_sm()
                                    .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                    .child(Icon::new(IconName::Check).text_color(rgb(BG_SUCCESS)).size(px(14.0)))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.commit_rename(cx))))
                                .child(div().w(px(20.0)).h(px(20.0)).flex().items_center().justify_center().rounded_sm()
                                    .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                    .child(Icon::new(IconName::Close).text_color(rgb(TEXT_MUTED)).size(px(14.0)))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.cancel_rename(cx))))
                                .into_any_element()
                        } else {
                            div().flex_1().min_w(px(0.0)).flex().items_center().gap(px(4.0))
                                .child(nm)
                                .when(retired, |d| d.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("已下线")))
                                .into_any_element()
                        })
                        .when(!renaming && !is_audio && !retired, |w| w
                            .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                                .rounded_sm().cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                .child(Icon::new(if vis { IconName::Eye } else { IconName::EyeOff })
                                    .text_color(rgb(if vis { TEXT_SECONDARY } else { TEXT_MUTED })).size(px(14.0)))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.toggle_vis(&id_v, cx))))
                        )
                        .when(!is_audio && !retired, |w| w
                            .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                                .rounded_sm().cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                .child(Icon::empty().path(if lk { "icons/lock.svg" } else { "icons/unlock.svg" }).text_color(rgb(if lk { ACCENT } else { TEXT_MUTED })).size(px(14.0)))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.toggle_lock(&id_l, cx))))
                        )
                        .into_any_element()
                }).collect()
                })))
        .child({
            let (up_dis, down_dis, del_dis) = {
                let sc = app.scenes.iter().find(|s| s.id == app.active_scene_id);
                match (sc, &app.active_source_id) {
                    (Some(sc), Some(aid)) => {
                        let i = sc.sources.iter().position(|s| s.id == *aid);
                        let n = sc.sources.len();
                        (i == Some(0), i.map_or(true, |i| i + 1 >= n), n == 0)
                    }
                    _ => (true, true, true),
                }
            };
            div().flex().items_center().justify_center().gap(px(6.0)).px(px(8.0)).py(px(6.0))
                .border_t_1().border_color(rgb(BORDER)).bg(rgb(BG_SECONDARY)).rounded_b_sm()
                .child({
                    let add_btn = icon_button("source-add", Icon::new(IconName::Plus).text_color(rgb(0xffffff)).size(px(16.0)), true, false)
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, e: &MouseDownEvent, _w, cx| a.toggle_src_menu(e, cx)));
                    div().id("source-add-wrap").relative()
                        .child(add_btn)
                        .when(app.src_menu_open, |w| w.child(src_add_overlay(app, cx)))
                })
                .child(icon_button("source-up", Icon::new(IconName::ArrowUp).text_color(rgb(ACCENT)).size(px(16.0)), false, false)
                    .when(!up_dis, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.move_source_up(cx))))
                    .when(up_dis, |d| d.opacity(0.35).cursor(CursorStyle::Arrow)))
                .child(icon_button("source-down", Icon::new(IconName::ArrowDown).text_color(rgb(ACCENT)).size(px(16.0)), false, false)
                    .when(!down_dis, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.move_source_down(cx))))
                    .when(down_dis, |d| d.opacity(0.35).cursor(CursorStyle::Arrow)))
                .child(icon_button("source-del", Icon::new(IconName::Close).size(px(16.0)), false, true)
                    .when(!del_dis, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.del_source(cx))))
                    .when(del_dis, |d| d.opacity(0.35).cursor(CursorStyle::Arrow)))
        })
}

// ════════════ 混音器（OBS 通道条）════════════

/// 混音器通道汇总项（UI 与 poll_audio 共用，避免两处口径漂移）。
#[derive(Clone)]
struct MixerChannelInfo {
    id: String,
    name: String,
    source_type: SourceType,
    volume: f32,
    muted: bool,
    is_media: bool,
}

/// 汇总当前混音器应展示的通道：全局麦克风/系统声音 + 当前场景的音频源 + 带音轨的本地视频源。
fn collect_mixer_channels(app: &PcpushApp) -> Vec<MixerChannelInfo> {
    let mut rows = Vec::new();
    for c in &app.audio_channels {
        rows.push(MixerChannelInfo {
            id: c.id.clone(), name: c.name.clone(), source_type: c.source_type,
            volume: c.volume, muted: c.muted, is_media: false,
        });
    }
    if let Some(sc) = app.scenes.iter().find(|s| s.id == app.active_scene_id) {
        for s in &sc.sources {
            if kind_of_source_type(s.source_type).is_some() {
                let p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                rows.push(MixerChannelInfo {
                    id: s.id.clone(), name: s.name.clone(), source_type: s.source_type,
                    volume: p.volume, muted: p.muted, is_media: false,
                });
            } else if s.source_type == SourceType::Video {
                #[cfg(feature = "live")]
                {
                    // 无音轨视频的 audio_rate/audio_channels 仍为默认值，须以 has_audio 为准
                    if app.video_previews.get(&s.id).is_some_and(|h| h.has_audio) {
                        let p: VideoProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                        rows.push(MixerChannelInfo {
                            id: s.id.clone(), name: s.name.clone(), source_type: s.source_type,
                            volume: p.volume, muted: p.muted, is_media: true,
                        });
                    }
                }
            }
        }
    }
    rows
}

/// 混音器面板：全局麦克风/系统声音 + 当前场景的音频源 / 带音轨媒体源。
fn mixer_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let rows = collect_mixer_channels(app);
    let active_id = app.active_source_id.clone();
    let renaming_id = app.renaming_source_id.clone();
    let rename_ent = app.rename_ent.clone();

    // 滚动条为 overlay 覆盖层（常态 6px、不占布局宽度，且自身距容器右缘约 5px 内缩）：
    // 右侧 padding = 左 6px + 11px 补偿，实测通道卡片右缘距滚动条左缘 = 左缘距面板边界线；
    // 颜色/主题切换仍走全局主题令牌，不新增设置项、不写盘。
    let (viewport, inner) = panel_scroll_container_with_gutter(PANEL_SCROLL_IDS[2], 6.0, 11.0);
    div().w(px(app.mixer_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("混音器"))
        .child(viewport
            .child(inner.flex().flex_col().gap(px(6.0))
                    .children(rows.into_iter().map(|row| {
                        let MixerChannelInfo { id, name, source_type: st, muted, is_media, .. } = row;
                        let slider = app.audio_sliders.get(&id).cloned();
                        let active = active_id.as_deref() == Some(id.as_str());
                        let renaming = renaming_id.as_deref() == Some(id.as_str());
                        // 确保该通道的电平表独立实体存在（自驱刷新，只重绘自身，不重绘整窗）
                        if !app.audio_meter_views.contains_key(&id) {
                            let level_arc = app.audio_monitors.get(&id).map(|m| m.level_arc());
                            let ent = cx.new(move |cx| {
                                let v = AudioMeterView::new(level_arc, muted);
                                AudioMeterView::start(cx);
                                v
                            });
                            app.audio_meter_views.insert(id.clone(), ent);
                        }
                        let meter = app.audio_meter_views.get(&id).cloned().unwrap();
                        mixer_channel(&id, &name, st, muted, active, renaming, rename_ent.clone(), meter, slider, is_media, cx)
                    }))))

}

/// 单条 OBS 式通道条（纵向三行）：
/// ① 名称 + 三点菜单；② 分贝电平条；③ 静音图标 + 音量滑块 + 三点菜单。
#[allow(clippy::too_many_arguments)]
fn mixer_channel(
    id: &str,
    name: &str,
    st: SourceType,
    muted: bool,
    active: bool,
    renaming: bool,
    rename_ent: Option<Entity<InputState>>,
    meter: Entity<AudioMeterView>,
    slider: Option<Entity<SliderState>>,
    is_media: bool,
    cx: &mut Context<PcpushApp>,
) -> AnyElement {
    let id_menu1 = id.to_string();
    let id_mute = id.to_string();
    let id_sel = id.to_string();
    // 静音开关图标（mic/speaker，静音时用带斜杠版 + 灰）
    let mute_icon_path = match st {
        SourceType::SystemAudio => if muted { "icons/volume-x.svg" } else { "icons/volume-2.svg" },
        _ => if muted { "icons/mic-off.svg" } else { "icons/mic.svg" },
    };
    let mute_col = if muted { BG_DANGER } else { ACCENT };

    div().flex().flex_col().gap(px(4.0)).px(px(8.0)).py(px(6.0)).rounded_sm()
        .bg(rgb(BG_SECONDARY))
        .border_1().border_color(rgb(if active { ACCENT } else { BORDER }))
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.set_active_source(id_sel.clone(), cx)))
        // ① 名称 + 三点菜单
        .child(div().flex().items_center().gap(px(6.0))
            .child(div().flex_1().min_w(px(0.0)).text_xs()
                .text_color(rgb(if muted { TEXT_MUTED } else { TEXT_PRIMARY }))
                .child(if renaming {
                    div()
                        .id(SharedString::from(format!("rename-input-{}", id)))
                        .flex_1().min_w(px(0.0))
                        .flex().items_center().gap(px(4.0))
                        // 点该容器「之外」任意处（其它面板/预览/滑块/三点菜单等）= 提交收起；
                        // 点输入框/✓/✗ 属「内部」不触发，按钮各自提交/取消。
                        .on_mouse_down_out(cx.listener(|a, _e, _w, cx| if a.renaming_source_id.is_some() { a.commit_rename(cx); }))
                        .child(Input::new(rename_ent.as_ref().unwrap()).text_color(rgb(0x000000)).into_any_element())
                        .child(div().w(px(20.0)).h(px(20.0)).flex().items_center().justify_center().rounded_sm()
                            .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                            .child(Icon::new(IconName::Check).text_color(rgb(BG_SUCCESS)).size(px(14.0)))
                            .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.commit_rename(cx))))
                        .child(div().w(px(20.0)).h(px(20.0)).flex().items_center().justify_center().rounded_sm()
                            .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                            .child(Icon::new(IconName::Close).text_color(rgb(TEXT_MUTED)).size(px(14.0)))
                            .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.cancel_rename(cx))))
                        .into_any_element()
                } else {
                    div().flex().items_center().gap(px(4.0)).overflow_hidden()
                        .child(div().overflow_hidden().child(name.to_string()))
                        .when(is_media, |d| d.child(
                            div().px(px(4.0)).rounded_sm().bg(rgb(ACCENT).alpha(0.22))
                                .text_xs().text_color(rgb(ACCENT)).child("媒体")
                        ))
                        .into_any_element()
                }))
            .child(dots_button("mixmenu-top", id_menu1, cx)))
        // ② 分贝电平条（独立实体，自驱刷新，只重绘自身）
        .child(meter)
        // ③ 静音图标 + 音量滑块 + 三点菜单
        .child(div().flex().items_center().gap(px(6.0))
            .child(div().id(SharedString::from(format!("mixmute-{}", id_mute)))
                .w(px(22.0)).h(px(22.0)).flex().items_center().justify_center().rounded_sm()
                .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                .child(Icon::empty().path(mute_icon_path).text_color(rgb(mute_col)).size(px(15.0)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.audio_toggle_mute(&id_mute, cx))))
            .child(div().flex_1().min_w(px(0.0)).when_some(slider, |d, s| d.child(Slider::new(&s).horizontal().bg(rgb(SLIDER_BAR))))))
        .into_any_element()
}

/// 三点菜单按钮（⋮）：点击在点击处打开通道菜单。
/// 方案 B+C：改用 more-vertical.svg 实心圆点图标（笔画饱满、与静音图标同渲染路径）；
/// 常驻淡底 + 默认提亮，hover 变 ACCENT 蓝底白点，静止状态也明确可点。
fn dots_button(prefix: &'static str, id: String, cx: &mut Context<PcpushApp>) -> Stateful<Div> {
    let id_open = id.clone();
    div().id(SharedString::from(format!("{}-{}", prefix, id)))
        .w(px(22.0)).h(px(22.0)).flex().items_center().justify_center().rounded_sm()
        .bg(rgb(BG_HOVER))
        .cursor_pointer().text_color(rgb(TEXT_SECONDARY))
        .hover(|h| h.bg(rgb(ACCENT)).text_color(rgb(0xffffff)))
        .child(Icon::empty().path("icons/more-vertical.svg").size(px(15.0)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, e: &MouseDownEvent, _w, cx| {
            a.open_audio_menu(id_open.clone(), e.position.x.as_f32(), e.position.y.as_f32(), cx);
        }))
}

/// 混音器通道三点菜单浮层：重命名 / 滤镜 / 设置。
fn audio_menu_overlay(cm: &CtxMenuState, cx: &mut Context<PcpushApp>) -> AnyElement {
    let pos = Point::new(px(cm.x), px(cm.y));
    deferred(
        anchored().position(pos).snap_to_window_with_margin(px(8.)).anchor(Anchor::TopLeft)
            .child(
                div().id("audio-ctx-menu").occlude()
                    .on_mouse_down_out(cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        app.clear_selection_on_menu_dismiss(e.button);
                        app.audio_menu = None; cx.notify();
                    }))
                    .min_w(px(140.0)).popover_style(cx).p_1().rounded_sm().text_color(rgb(TEXT_SECONDARY))
                    // 重命名
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(Icon::empty().path("icons/type.svg").text_color(rgb(TEXT_SECONDARY)).size(px(14.0)))
                        .child(div().text_xs().child("重命名"))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, w, cx| {
                            let id = app.audio_menu.as_ref().map(|c| c.source_id.clone());
                            app.audio_menu = None;
                            if let Some(id) = id { app.start_rename(id, w, cx); } else { cx.notify(); }
                        })))
                    // 滤镜（留位）
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(Icon::empty().path("icons/layers.svg").text_color(rgb(TEXT_SECONDARY)).size(px(14.0)))
                        .child(div().text_xs().child("滤镜"))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, _w, cx| { app.audio_menu = None; cx.notify(); })))
                    .child(div().h(px(1.0)).my(px(2.0)).mx(px(4.0)).bg(rgb(BORDER)))
                    // 设置（设备）
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(Icon::new(IconName::Settings).text_color(rgb(TEXT_SECONDARY)).size(px(14.0)))
                        .child(div().text_xs().child("设置"))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, _w, cx| {
                            let id = app.audio_menu.as_ref().map(|c| c.source_id.clone());
                            app.audio_menu = None;
                            if let Some(id) = id {
                                let weak = cx.entity().downgrade();
                                open_audio_props_window(cx, weak, id);
                            }
                            cx.notify();
                        })))
            )
    ).with_priority(1).into_any_element()
}

/// 右上角头像/账户下拉菜单浮层：退出登录、账户信息。
fn account_menu_overlay(cm: &CtxMenuState, cx: &mut Context<PcpushApp>) -> AnyElement {
    let pos = Point::new(px(cm.x), px(cm.y));
    deferred(
        anchored().position(pos).snap_to_window_with_margin(px(8.)).anchor(Anchor::TopLeft)
            .child(
                div().id("account-ctx-menu").occlude()
                    .on_mouse_down_out(cx.listener(|app, e: &MouseDownEvent, _w, cx| {
                        app.clear_selection_on_menu_dismiss(e.button);
                        app.account_menu = None; cx.notify();
                    }))
                    .min_w(px(140.0)).popover_style(cx).p_1().rounded_sm().text_color(rgb(TEXT_SECONDARY))
                    // 账户信息
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(div().text_xs().child("👤 账户信息"))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, _w, cx| {
                            // 在 app 可变借用内快照字段，避免窗口内再 update 同实体触发借用 panic。
                            let acc = app.account.clone();
                            let env = app.push_env.clone();
                            let room = app.active_room.as_ref().map(|r| r.name.clone()).unwrap_or_default();
                            app.account_menu = None;
                            open_account_window(cx, acc, env, room);
                        })))
                    .child(div().h(px(1.0)).my(px(2.0)).mx(px(4.0)).bg(rgb(BORDER)))
                    // 退出登录
                    .child(div().flex().items_center().gap(px(8.0)).px(px(10.0)).py(px(6.0)).rounded_sm()
                        .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                        .child(div().text_xs().text_color(rgb(0xef4444)).child("🚪 退出登录"))
                        .on_mouse_down(MouseButton::Left, cx.listener(|app, _e, _w, cx| {
                            app.do_logout(cx);
                        })))
            )
    ).with_priority(1).into_any_element()
}

/// 控制面板按钮统一三态（doc/con.txt 方案）：
/// 常态 → hover（同色相加深/提亮）→ press（更深 + 内容下沉 1px）→ release（.active 撤销即上浮，
/// on_click 翻转状态后下一帧渲染对面语义色 = 变色）。三个按钮共用，开始/停止形态完全对称。
fn ctrl_btn(
    id: &'static str,
    label: String,
    bg: u32,
    hover_bg: u32,
    active_bg: u32,
    bordered: bool,
    fg: u32,
) -> Stateful<Div> {
    div()
        .id(id) // on_click / .active() 需要稳定 id
        .flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
        .rounded_sm().bg(rgb(bg)).text_color(rgb(fg)).text_xs().cursor_pointer()
        .when(bordered, |d| d.border_1().border_color(rgb(BORDER)))
        .hover(move |s| s.bg(rgb(hover_bg)))
        // 下沉 1px：pt+1 / pb-1，外框高度不变，仅内容下移；松开自动撤销 = 上浮
        .active(move |s| s.bg(rgb(active_bg)).pt(px(9.0)).pb(px(7.0)))
        .child(label)
}

fn control_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    // 直播按钮：空闲绿（主 CTA）/ 直播中红，各带同色相 hover/active 伴生色
    let (sl, s_bg, s_hv, s_ac) = if app.is_streaming {
        ("⏹ 停止直播", BG_DANGER, BG_DANGER_HOVER, BG_DANGER_ACTIVE)
    } else {
        ("▶ 开始直播", BG_SUCCESS, BG_SUCCESS_HOVER, BG_SUCCESS_ACTIVE)
    };
    // 录制按钮：空闲深底描边（hover 提亮）/ 录制中红（hover 加深）
    let (rl, r_bg, r_hv, r_ac) = if app.is_recording {
        ("⏹ 停止录制", BG_DANGER, BG_DANGER_HOVER, BG_DANGER_ACTIVE)
    } else {
        ("⏺ 开始录制", BG_INPUT, BG_HOVER, BG_INPUT_ACTIVE)
    };
    div().w(px(app.control_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("控制"))
        .child(div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0))
            // on_click（而非 on_mouse_down）：按住移出再松开 = 取消，符合桌面惯例；
            // toggle_stream/toggle_record 首行同步翻转状态位，release 同帧切换语义色无空窗
            .child(ctrl_btn("ctrl-stream", sl.to_string(), s_bg, s_hv, s_ac, false, 0xffffff)
                .on_click(cx.listener(|a, _e, _w, cx| a.toggle_stream(cx))))
            .child(ctrl_btn("ctrl-record", rl.to_string(), r_bg, r_hv, r_ac, true, TEXT_PRIMARY)
                .on_click(cx.listener(|a, _e, _w, cx| a.toggle_record(cx))))
            // 截图暂无动作（保持原状），仅统一按压手感
            .child(ctrl_btn("ctrl-snapshot", "📷 截图".to_string(), BG_INPUT, BG_HOVER, BG_INPUT_ACTIVE, true, TEXT_PRIMARY)))
}

// ════════════ STATUS BAR ════════════
fn status_bar(app: &PcpushApp) -> impl IntoElement {
    let live = app.is_streaming;
    let idle = !live && !app.is_recording;
    // 直播 LIVE 与空闲「就绪」均用主题成功绿 BG_SUCCESS（与「开始直播」按钮同色）；转码中用灰
    let sd = if live || idle { rgb(BG_SUCCESS) } else { rgb(0x6b7280) };
    // 「就绪」文字用绿色，其余状态保持原白字
    let st_fg = if idle { rgb(BG_SUCCESS) } else { rgba(0xffffff8c) };
    let status_text = if live {
        "LIVE"
    } else if app.is_recording {
        "转码中"
    } else {
        "就绪"
    };
    let dur = if live {
        app.stream_dur.clone()
    } else if app.is_recording {
        app.record_dur.clone()
    } else {
        String::new()
    };

    // 转码片段（仅录制激活时）：直播场景取引擎实时快照，仅转码场景取 UI 设置
    let rec_seg: Option<(u32, String)> = if app.is_recording {
        if let Some(snap) = app.live_snapshot.as_ref() {
            if let Some(r) = &snap.recording {
                Some((r.bitrate_kbps, r.format.clone()))
            } else {
                Some((app.rec_video_bitrate_kbps, app.rec_format.clone()))
            }
        } else {
            Some((app.rec_video_bitrate_kbps, app.rec_format.clone()))
        }
    } else {
        None
    };

    let sep = || {
        div().text_color(rgba(0xffffff33))
            .text_xs()
            .child("|")
    };

    let mut bar = div()
        .h(px(STATUSBAR_H))
        .flex()
        .items_center()
        .px(px(6.0))
        .gap(px(6.0))
        .flex_shrink_0()
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(sd))
        .child(div().text_color(st_fg).text_sm().child(status_text.to_string()));
    if !dur.is_empty() {
        bar = bar
            .child(sep())
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(dur));
    }

    // 每路推流的实时帧率 / 丢帧总数 / 丢帧率（仅直播态）
    if let Some(snap) = app.live_snapshot.as_ref() {
        for s in &snap.streams {
            let drop_color = if s.drop_rate > 10.0 {
                rgb(0xed4245)
            } else {
                rgba(0xffffff8c)
            };
            bar = bar
                .child(sep())
                .child(
                    div().text_color(rgba(0xffffff8c)).text_sm().child(format!(
                        "{} 实时帧率 {:.0}fps",
                        s.name, s.fps
                    )),
                )
                .child(
                    div().text_color(drop_color).text_sm().child(format!(
                        "丢帧总数 {} 丢帧率 {:.0}%",
                        s.dropped_total, s.drop_rate
                    )),
                );
        }
    }

    // 转码片段
    if let Some((br, fmt)) = rec_seg {
        bar = bar
            .child(sep())
            .child(
                div().text_color(rgba(0xffffff8c)).text_sm().child(format!("转码 {}kbps {}", br, fmt)),
            );
    }

    // 进程自身 CPU / 内存
    bar.child(sep())
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("CPU:{:.0}%", app.cpu)))
        .child(sep())
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("内存:{:.0}MB", app.mem)))
}

// ════════════ CHAT PANEL ════════════
fn chat_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let ct = app.chat_tab;
    let msgs: Vec<ChatMessage> = app.messages.iter().filter(|m| m.msg_type == MessageType::Chat || m.msg_type == MessageType::Notice).cloned().collect();
    let ann = app.announcement.clone();
    let has_ann = !ann.is_empty();
    let online = app.online; let mc = app.msg_count;
    let cit = app.chat_input.as_ref().unwrap().clone();

    div().w(px(app.right_width)).flex_shrink_0().flex().flex_col().overflow_hidden().bg(rgb(BG_SECONDARY))
        .child(div().flex().flex_row().border_b_1().border_color(rgb(BORDER)).flex_shrink_0()
            .child(chat_tab_btn("💬 聊天", ct == 0, cx, 0))
            .child(chat_tab_btn("📢 公告", ct == 1, cx, 1))
            .child(chat_tab_btn("⭐ 互动", ct == 2, cx, 2)))
        // 推流/系统通知横幅已移至 bottom_bar 末尾（控制面板右侧、聊天面板左侧），见 notice_bar。
        .child(div().flex_1().flex().flex_col().overflow_hidden()
            .child(if ct == 0 {
                div().flex_1().overflow_hidden().p(px(8.0)).flex().flex_col().gap(px(2.0))
                    .children(msgs.iter().enumerate().map(|(i, m)| {
                        div().flex().flex_wrap().items_baseline().px(px(4.0)).py(px(3.0)).rounded_sm()
                            .bg(if i % 2 == 1 { rgba(0xffffff05) } else { rgba(0x00000000) }).text_xs()
                            .child(if m.msg_type == MessageType::Notice {
                                div().text_color(rgb(TEXT_MUTED)).child(m.content.clone()).into_any_element()
                            } else {
                                div().flex().items_baseline()
                                    .child(div().text_color(rgb(ACCENT)).child(m.user.clone()))
                                    .child(div().text_color(rgb(TEXT_MUTED)).child(":"))
                                    .child(div().text_color(rgb(TEXT_PRIMARY)).flex_1().child(m.content.clone()))
                                    .child(div().text_color(rgb(TEXT_MUTED)).text_xs().child(m.time.clone()))
                                    .into_any_element()
                            }).into_any_element()
                    })).into_any_element()
            } else if ct == 1 {
                div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0)).overflow_hidden()
                    .child(if has_ann {
                        div().p(px(8.0)).rounded_sm().bg(rgba(0xffffff0a)).border_1().border_color(rgb(BORDER))
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("上次公告:"))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(ann)).into_any_element()
                    } else { div().text_xs().text_color(rgb(TEXT_MUTED)).child("暂无公告").into_any_element() })
                    .child(Input::new(&cit))
                    .child(div().flex().items_center().justify_center().py(px(6.0)).rounded_sm()
                        .bg(rgb(ACCENT)).text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("发送公告")
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.send_announce(w, cx))))
                    .into_any_element()
            } else {
                div().flex_1().flex().items_center().justify_center()
                    .text_color(rgb(TEXT_MUTED)).text_xs().child("暂无互动消息").into_any_element()
            }))
        .child(if ct == 0 {
            div().flex().gap(px(6.0)).px(px(8.0)).py(px(4.0)).flex_shrink_0()
                .child(div().flex_1().child(Input::new(&cit)))
                .child(div().px(px(12.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("发送")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.send_msg(w, cx))))
                .into_any_element()
        } else { div().into_any_element() })
        .child(div().flex().items_center().justify_center().gap(px(16.0)).w_full().bg(rgba(0x00000026)).flex_shrink_0().py(px(2.0))
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("在线:{}", online)))
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("消息:{}", mc))))
}
fn chat_tab_btn(label: &str, active: bool, cx: &mut Context<PcpushApp>, tab: u8) -> impl IntoElement {
    div().flex_1().flex().items_center().justify_center().gap(px(4.0)).py(px(7.0)).border_b_2()
        .border_color(if active { rgb(ACCENT) } else { rgba(0x00000000) })
        .text_color(if active { rgb(ACCENT) } else { rgb(TEXT_MUTED) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.set_chat_tab(tab, cx)))
}

// ════════════ 单元测试：P4 OBS 对齐几何 ════════════
#[cfg(test)]
mod p4_geometry_tests {
    use super::{blank_click_deselects, contain_fit_scale, contain_geom, fit_source_to_canvas_rect, fit_window_geom, menu_outside_left_click_deselects, outside_left_click_deselects, preview_passthrough, PREVIEW_SCALE_MENU_LABEL, MouseButton, SourceType};

    #[test]
    fn fit_scale_contains_without_letterbox() {
        // 16:9 视口 1280×720，输出 1280×720 → fit=1，几何严格铺满，零留白（黑矩形消失）。
        let (vw, vh, ow, oh) = (1280.0, 720.0, 1280.0, 720.0);
        let fit = contain_fit_scale(vw, vh, ow, oh);
        assert!((fit - 1.0).abs() < 1e-6, "fit={}", fit);
        let (x, y, w, h) = contain_geom(vw, vh, ow, oh, 1.0, None, None);
        assert!((x - 0.0).abs() < 1e-6 && (y - 0.0).abs() < 1e-6);
        assert!((w - vw).abs() < 1e-6 && (h - vh).abs() < 1e-6);
    }

    #[test]
    fn fit_scale_smaller_viewport_scales_down_uniformly() {
        // 视口 800×450，输出 1920×1080 → fit=800/1920，等比缩放后正好铺满视口。
        let (vw, vh, ow, oh) = (800.0, 450.0, 1920.0, 1080.0);
        let fit = contain_fit_scale(vw, vh, ow, oh);
        let expected = 800.0 / 1920.0;
        assert!((fit - expected).abs() < 1e-6, "fit={} expected={}", fit, expected);
        let (x, y, w, h) = contain_geom(vw, vh, ow, oh, 1.0, None, None);
        assert!((w - vw).abs() < 1e-5 && (h - vh).abs() < 1e-5, "w={} h={}", w, h);
        assert!(x.abs() < 1e-5 && y.abs() < 1e-5);
    }

    #[test]
    fn non_16_9_output_letterboxes_centered() {
        // 竖屏输出 720×1280 放进 16:9 视口 1280×720 → 按高缩放，左右留黑边（OBS 行为），居中。
        let (vw, vh, ow, oh) = (1280.0, 720.0, 720.0, 1280.0);
        let (x, y, w, h) = contain_geom(vw, vh, ow, oh, 1.0, None, None);
        assert!((h - vh).abs() < 1e-5, "h={}", h);
        assert!((w - 720.0 * (720.0 / 1280.0)).abs() < 1e-5, "w={}", w);
        assert!((x - (vw - w) / 2.0).abs() < 1e-6 && y.abs() < 1e-6);
    }

    #[test]
    fn canvas_zoom_scales_about_center_and_drag_scale_matches() {
        // Canvas 档 zoom=2：容器宽 = 视口宽*2，pan 居中为负；拖拽 scale = 容器宽/1920。
        let (vw, vh, ow, oh) = (1000.0, 562.5, 1280.0, 720.0);
        let (x, y, w, h) = contain_geom(vw, vh, ow, oh, 2.0, None, None);
        assert!((w - vw * 2.0).abs() < 1e-5, "w={}", w);
        assert!((h - vh * 2.0).abs() < 1e-5, "h={}", h);
        assert!((x + vw / 2.0).abs() < 1e-5, "x={}", x); // pan = (1000-2000)/2 = -500
        // drag_coord_basis 的 scale = gw/1920；虚拟画布 1920 宽映射到容器宽 w。
        let drag_scale = w / 1920.0;
        assert!((drag_scale - (ow * contain_fit_scale(vw, vh, ow, oh) * 2.0) / 1920.0).abs() < 1e-8);
    }

    #[test]
    fn explicit_pan_overrides_center() {
        let (vw, vh, ow, oh) = (1000.0, 562.5, 1280.0, 720.0);
        let (x, y, _, _) = contain_geom(vw, vh, ow, oh, 1.5, Some(-100.0), Some(-50.0));
        assert!((x + 100.0).abs() < 1e-6 && (y + 50.0).abs() < 1e-6);
    }

    // ── "缩放至窗口"：contain 显示整幅画布，OBS 对齐、不裁切 ──
    fn close(a: f32, b: f32) -> bool { (a - b).abs() < 1e-3 }

    /// 把源矩形经预览变换几何映射回视口坐标（虚拟画布 1920×1080 → 容器 (gw, gh)）。
    fn map_src_to_viewport(_vw: f32, _vh: f32, src: (f32, f32, f32, f32), geom: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (ox, oy, gw, _) = geom;
        let (fx, fy, fw, fh) = src;
        let sx = gw / 1920.0;
        let sy = sx; // 等比
        (ox + fx * sx, oy + fy * sy, fw * sx, fh * sy)
    }

    #[test]
    fn fit_window_geom_is_whole_canvas_contain() {
        let (vw, vh, ow, oh) = (1000.0, 562.5, 1280.0, 720.0); // 16:9 视口 + 16:9 输出
        let g = fit_window_geom(vw, vh, ow, oh);
        assert!(close(g.0, 0.0) && close(g.1, 0.0), "整幅画布应贴视口左上: {:?}", g);
        assert!(close(g.2, vw) && close(g.3, vh), "16:9 画布应铺满蓝框: {:?}", g);
        // 选中源在画布中央 640×360 → 不放大、保持在画布中的真实比例与位置。
        let src = (640.0, 360.0, 640.0, 360.0);
        let (mx, my, mw, mh) = map_src_to_viewport(vw, vh, src, g);
        assert!(close(mw, vw / 3.0) && close(mh, vh / 3.0), "源不应被放大: {}x{}", mw, mh);
        assert!(close(mx, vw / 3.0) && close(my, vh / 3.0), "源应居中: ({}, {})", mx, my);
    }

    #[test]
    fn fit_window_geom_never_crops_any_source() {
        let (vw, vh, ow, oh) = (800.0, 450.0, 1280.0, 720.0);
        let g = fit_window_geom(vw, vh, ow, oh);
        // 竖屏 9:16 源（旧版 cover 会放大裁切）与右下角 16:9 源：都必须完整落在视口内。
        for src in [(780.0, 220.0, 360.0, 640.0), (960.0, 540.0, 640.0, 360.0)] {
            let (mx, my, mw, mh) = map_src_to_viewport(vw, vh, src, g);
            assert!(mx >= -1e-3 && my >= -1e-3, "源不得超出视口左上: ({}, {})", mx, my);
            assert!(mx + mw <= vw + 1e-3 && my + mh <= vh + 1e-3,
                "源不得被裁切或溢出蓝框: ({}+{}, {}+{}) vs ({}x{})", mx, mw, my, mh, vw, vh);
        }
    }

    #[test]
    fn fit_window_geom_letterboxes_centered_for_non_16_9_output() {
        // 竖屏输出 720×1280 放进 16:9 视口 → 左右留黑边、居中，不拉伸不裁切。
        let (vw, vh, ow, oh) = (1280.0, 720.0, 720.0, 1280.0);
        let (x, y, w, h) = fit_window_geom(vw, vh, ow, oh);
        assert!(close(h, vh) && close(w, 720.0 * (720.0 / 1280.0)), "w={} h={}", w, h);
        assert!(close(x, (vw - w) / 2.0) && close(y, 0.0), "x={} y={}", x, y);
    }

    #[test]
    fn fit_source_to_canvas_fills_canvas_for_16_9() {
        // 16:9 源 → 铺满 1920×1080 画布（再经整幅 contain 预览即铺满蓝框），无裁切无变形。
        let (x, y, w, h) = fit_source_to_canvas_rect(16.0 / 9.0);
        assert!(close(x, 0.0) && close(y, 0.0) && close(w, 1920.0) && close(h, 1080.0),
            "16:9 源应铺满画布: ({},{},{},{})", x, y, w, h);
    }

    #[test]
    fn fit_source_to_canvas_letterboxes_for_non_16_9() {
        // 竖屏 9:16 源 → 高贴满、宽居中留黑边，比例保持。
        let (x, y, w, h) = fit_source_to_canvas_rect(9.0 / 16.0);
        assert!(close(h, 1080.0) && close(w, 1080.0 * 9.0 / 16.0), "w={} h={}", w, h);
        assert!(close(x, (1920.0 - w) / 2.0) && close(y, 0.0), "x={} y={}", x, y);
        assert!(close(w / h, 9.0 / 16.0), "不得变形: w/h={}", w / h);
        // 宽银幕 21:9 源 → 宽贴满、高居中留黑边。
        let (x, y, w, h) = fit_source_to_canvas_rect(21.0 / 9.0);
        assert!(close(w, 1920.0) && close(h, 1920.0 * 9.0 / 21.0), "w={} h={}", w, h);
        assert!(close(x, 0.0) && close(y, (1080.0 - h) / 2.0), "x={} y={}", x, y);
    }

    // ── 模拟手工测试：6 个菜单源必须全部走合成图透传（回归：曾漏掉导致无画面）──
    #[test]
    fn local_video_source_passes_through_composite_canvas() {
        for t in [SourceType::Camera, SourceType::Screen, SourceType::Window,
                  SourceType::Video, SourceType::Image, SourceType::Text] {
            assert!(preview_passthrough(t), "{:?} 应透传", t);
        }
        // 已下线类型不走合成图，显示灰色「该源类型已下线」提示。
        for t in [SourceType::Color, SourceType::Game, SourceType::Browser,
                  SourceType::Scene, SourceType::AiAvatar, SourceType::Mic,
                  SourceType::SystemAudio, SourceType::Audio] {
            assert!(!preview_passthrough(t), "已下线 {:?} 不应透传", t);
            assert!(t.is_retired(), "{:?} 应标记为已下线", t);
        }
    }

    #[test]
    fn src_menu_only_contains_supported_sources() {
        let labels: Vec<&str> = super::SRC_MENU_VISUAL.iter().map(|i| i.label).collect();
        assert_eq!(labels, vec!["摄像头", "屏幕采集", "窗口采集", "本地视频", "本地图片", "文本"]);
        for item in super::SRC_MENU_VISUAL {
            assert!(item.typ.is_menu_supported(), "{:?} 不应出现在菜单", item.typ);
            assert!(preview_passthrough(item.typ), "{:?} 必须进合成图", item.typ);
        }
    }

    #[test]
    fn legacy_source_types_deserialize_without_panic() {
        let json = r#"[
            {"id":"1","name":"游戏采集","type":"game","visible":true,"locked":false,"x":0,"y":0,"width":1280,"height":720,"config":null},
            {"id":"2","name":"浏览器源","type":"browser","visible":true,"locked":false,"x":0,"y":0,"width":800,"height":600,"config":null},
            {"id":"3","name":"色源","type":"color","visible":true,"locked":false,"x":0,"y":0,"width":1920,"height":1080,"config":null},
            {"id":"4","name":"嵌套场景","type":"scene","visible":true,"locked":false,"x":0,"y":0,"width":1280,"height":720,"config":null},
            {"id":"5","name":"AI数字人","type":"ai_avatar","visible":true,"locked":false,"x":0,"y":0,"width":480,"height":640,"config":null},
            {"id":"6","name":"麦克风","type":"mic","visible":true,"locked":false,"x":0,"y":0,"width":320,"height":80,"config":{}},
            {"id":"7","name":"系统声音","type":"system_audio","visible":true,"locked":false,"x":0,"y":0,"width":320,"height":80,"config":{}}
        ]"#;
        let srcs: Vec<super::PcpushSource> = serde_json::from_str(json).expect("旧场景应能反序列化");
        assert_eq!(srcs.len(), 7);
        assert!(srcs.iter().all(|s| s.source_type.is_retired()), "旧类型应全部降级标记");
    }

    #[test]
    fn static_frame_source_caches() {
        use super::{StaticFramePreview, VideoFrame};
        use std::sync::atomic::{AtomicUsize, Ordering as AOrdering};
        let key = "img|demo.png|fit|false|false|400|120".to_string();
        let builds = std::sync::Arc::new(AtomicUsize::new(0));
        let b = builds.clone();
        let p = StaticFramePreview::spawn(key.clone(), move || {
            b.fetch_add(1, AOrdering::Relaxed);
            Ok(VideoFrame { data: vec![0x33; 400 * 120 * 4], width: 400, height: 120, timestamp_ms: 0 })
        });
        let mut cache = std::collections::HashMap::new();
        cache.insert("s1", p);
        // 模拟 poll_cameras：相同签名不重建
        assert_eq!(cache.get("s1").unwrap().key, key);
        let updated = cache["s1"].updated_arc();
        for _ in 0..50 {
            if updated.load(AOrdering::Relaxed) { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(updated.load(AOrdering::Relaxed), "静态帧后台生成应完成");
        {
            let arc = cache["s1"].latest_arc();
            let g = arc.lock().unwrap();
            assert_eq!((g.as_ref().unwrap().width, g.as_ref().unwrap().height), (400, 120));
        }
        assert_eq!(builds.load(AOrdering::Relaxed), 1, "相同签名只解码一次");
        // 修改 fit 后签名变化 → 触发重建
        let new_key = "img|demo.png|fill|false|false|400|120".to_string();
        assert_ne!(cache["s1"].key, new_key, "fit 变化必须重建缓存");
    }

    #[test]
    fn simulated_click_scale_to_window_fits_source_to_canvas() {
        // 模拟人工操作：选中 16:9 源 A（默认 640×360 居画布中央）→ 右键 → 直接点一级菜单「缩放至预览窗口」→ 点预览框外左键。
        let (vw, vh, ow, oh) = (1000.0, 562.5, 1280.0, 720.0);
        let src_before = (640.0, 360.0, 640.0, 360.0);
        let geom = fit_window_geom(vw, vh, ow, oh);
        let before_rect = map_src_to_viewport(vw, vh, src_before, geom);
        assert!(close(before_rect.2, vw / 3.0), "点击前源宽应为视口 1/3: {}", before_rect.2);

        let mut active: Option<&'static str> = Some("A");
        // 点菜单项（左键、菜单打开）→ 选中态保持；源按固有比例适配画布，预览仍为整幅画布 contain。
        dispatch_click(ClickZone::MenuItem, MouseButton::Left, true, &mut active);
        assert_eq!(active, Some("A"), "点菜单项不应取消选中");
        let src_after = fit_source_to_canvas_rect(16.0 / 9.0); // update_source_rect 写回的值
        let after_rect = map_src_to_viewport(vw, vh, src_after, geom);
        assert!(close(src_after.0, 0.0) && close(src_after.1, 0.0)
            && close(src_after.2, 1920.0) && close(src_after.3, 1080.0),
            "16:9 源应适配并铺满画布: {:?}", src_after);
        assert!(close(geom.2, vw) && close(geom.3, vh), "整幅画布应铺满蓝框: {:?}", geom);
        assert!(close(after_rect.0, 0.0) && close(after_rect.1, 0.0)
            && close(after_rect.2, vw) && close(after_rect.3, vh),
            "适配后视频应铺满蓝框且不裁切: {:?}", after_rect);
        assert!(after_rect.0 >= 0.0 && after_rect.1 >= 0.0
            && after_rect.0 + after_rect.2 <= vw + 1e-3
            && after_rect.1 + after_rect.3 <= vh + 1e-3,
            "源矩形必须完全在蓝框内，不溢出、无框外蓝线");

        // 点预览框外普通左键 → 选中态仍可退。
        dispatch_click(ClickZone::Outside, MouseButton::Left, false, &mut active);
        assert_eq!(active, None, "点预览框外左键应取消选中");
    }

    // ── 点击预览空白取消选中（OBS DoSelect 对齐）──
    // 视口：蓝框原点 (100, 60)，画面几何 gx=0 gy=0 gw=960 gh=540（scale=0.5）。
    // 画面有效区虚拟坐标 0..1920 × 0..1080。
    const BO: (f32, f32) = (100.0, 60.0);
    const G: (f32, f32, f32, f32) = (0.0, 0.0, 960.0, 540.0);
    // 一个源：虚拟 (400,200,640,360) → 屏幕 (100+400*0.5, 60+200*0.5) = (300,160) 起 320×180。
    fn one_src() -> Vec<(f32, f32, f32, f32)> { vec![(400.0, 200.0, 640.0, 360.0)] }

    #[test]
    fn blank_click_empty_area_deselects() {
        // 画面内、源外的空白（虚拟 100,100 → 屏幕 150,110）。
        let mx = BO.0 + 100.0 * 0.5; let my = BO.1 + 100.0 * 0.5;
        assert!(blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &one_src()));
    }

    #[test]
    fn blank_click_on_source_keeps_selection() {
        // 点在源中心（虚拟 720,380 → 屏幕 460,250）。
        let mx = BO.0 + 720.0 * 0.5; let my = BO.1 + 380.0 * 0.5;
        assert!(!blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &one_src()));
    }

    #[test]
    fn blank_click_on_source_edge_keeps_selection() {
        // 点源边界（含等号，虚拟 400,200 → 屏幕 300,160）。
        let mx = BO.0 + 400.0 * 0.5; let my = BO.1 + 200.0 * 0.5;
        assert!(!blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &one_src()));
    }

    #[test]
    fn blank_click_outside_canvas_keeps_selection() {
        // 画面外黑边（虚拟 -50 → 屏幕 75），在蓝框内但画面区外。
        let mx = BO.0 + (-50.0) * 0.5; let my = BO.1 + 100.0 * 0.5;
        assert!(!blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &one_src()));
        // 画面下方黑边（虚拟 y=1100 > 1080）。
        let mx = BO.0 + 100.0 * 0.5; let my = BO.1 + 1100.0 * 0.5;
        assert!(!blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &one_src()));
    }

    #[test]
    fn blank_click_with_no_visible_source_deselects() {
        // 无可见源时，画面内任意点都应取消（空场景）。
        let mx = BO.0 + 960.0 * 0.5; let my = BO.1 + 540.0 * 0.5;
        assert!(blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &[]));
    }

    #[test]
    fn blank_click_zero_size_geometry_keeps_selection() {
        // 几何非法（未布局）时不误清。
        assert!(!blank_click_deselects(200.0, 200.0, BO.0, BO.1, 0.0, 0.0, 0.0, 0.0, &[]));
    }

    #[test]
    fn blank_click_with_offset_geometry_deselects() {
        // Canvas 档缩放/平移后 gx/gy/gw 有偏移：模拟 gx=50 gy=20 gw=800 gh=450（scale=800/1920）。
        let (ox, oy, gwx, ghy, gww, ghw) = (BO.0, BO.1, 50.0, 20.0, 800.0, 450.0);
        let scale = gww / 1920.0;
        // 画面内空白（虚拟 100,100）。
        let mx = ox + gwx + 100.0 * scale; let my = oy + ghy + 100.0 * scale;
        assert!(blank_click_deselects(mx, my, ox, oy, gwx, ghy, gww, ghw, &one_src()));
        // 源中心（虚拟 720,380）。
        let mx = ox + gwx + 720.0 * scale; let my = oy + ghy + 380.0 * scale;
        assert!(!blank_click_deselects(mx, my, ox, oy, gwx, ghy, gww, ghw, &one_src()));
    }

    // ── 模拟人工点击序列：完整状态流转（选中 → 取消 → 再选中 → 边界/黑边 → 切档）──
    // 模拟真实 UI 的左键分发：命中源 → 源 handler 选中并 stop_propagation；
    // 未命中源 → 外层 handler 用 blank_click_deselects 判定是否取消。
    #[test]
    fn simulated_manual_click_sequence_deselect_state_machine() {
        // 两个源：A=(100,100,400,300)、B=(1200,600,500,400)，均可见。
        let srcs: Vec<(f32, f32, f32, f32, &str)> = vec![
            (100.0, 100.0, 400.0, 300.0, "A"),
            (1200.0, 600.0, 500.0, 400.0, "B"),
        ];
        let rects: Vec<(f32, f32, f32, f32)> = srcs.iter().map(|&(x,y,w,h,_)| (x,y,w,h)).collect();
        // 视口/几何（scale=0.5，蓝框原点 BO）。
        let (ox, oy, gx, gy, gw, gh) = (BO.0, BO.1, G.0, G.1, G.2, G.3);
        let scale = gw / 1920.0;

        // 模拟状态：active = 当前选中的源名（None = 无红框）。
        let mut active: Option<&str> = None;
        // 一次"人工点击"：vx/vy 为虚拟坐标。
        let mut click = |vx: f32, vy: f32, active: &mut Option<&str>| {
            // ① 命中源（逆序，最上层优先）→ 选中该源（源 handler 拦截，不取消）。
            if let Some(&(_, _, _, _, name)) = srcs.iter().rev().find(|&&(x,y,w,h,_)|
                vx >= x && vx <= x + w && vy >= y && vy <= y + h) {
                *active = Some(name);
                return;
            }
            // ② 未命中源 → 外层 handler 判定。
            let mx = ox + gx + vx * scale;
            let my = oy + gy + vy * scale;
            if blank_click_deselects(mx, my, ox, oy, gx, gy, gw, gh, &rects) {
                *active = None;
            }
        };

        // 序列 1：点源 A 中心 → 选中 A（红框出现）。
        click(300.0, 250.0, &mut active);
        assert_eq!(active, Some("A"), "点源A中心应选中A");
        // 序列 2：点画面内空白（虚拟 800,300，不在任何源内）→ 取消选中（红框消失）。
        click(800.0, 300.0, &mut active);
        assert_eq!(active, None, "点画面空白应取消选中");
        // 序列 3：再点源 B 中心 → 选中 B（红框转移到 B）。
        click(1450.0, 800.0, &mut active);
        assert_eq!(active, Some("B"), "点源B中心应选中B");
        // 序列 4：点源 B 边界（含等号）→ 保持 B（不能取消）。
        click(1200.0, 600.0, &mut active);
        assert_eq!(active, Some("B"), "点源B边界应保持选中");
        // 序列 5：点画面左黑边（虚拟 -50）→ 保持 B（黑边不触发取消）。
        click(-50.0, 300.0, &mut active);
        assert_eq!(active, Some("B"), "点黑边应保持选中");
        // 序列 6：点源 B 内部 → 保持 B。
        click(1400.0, 700.0, &mut active);
        assert_eq!(active, Some("B"), "点源B内部应保持");
        // 序列 7：再点画面内空白（虚拟 700,900）→ 取消选中。
        click(700.0, 900.0, &mut active);
        assert_eq!(active, None, "再次点空白应取消选中");
        // 序列 8：无选中态下点空白 → 仍无选中（幂等，不报错）。
        click(700.0, 900.0, &mut active);
        assert_eq!(active, None, "无选中时点空白应保持无选中");
    }

    // ── 预览框外普通左键取消选中（见 doc/ai-tmp/preview-deselect-outside-preview.md）──
    #[test]
    fn outside_left_click_deselects_rule() {
        assert!(outside_left_click_deselects(MouseButton::Left, false), "预览框外普通左键应取消");
        assert!(!outside_left_click_deselects(MouseButton::Right, false), "右键不触发");
        assert!(!outside_left_click_deselects(MouseButton::Middle, false), "中键不触发");
        assert!(!outside_left_click_deselects(MouseButton::Left, true), "菜单打开期间不触发（避免误清菜单项点击）");
    }

    #[test]
    fn menu_outside_left_click_deselects_rule() {
        assert!(menu_outside_left_click_deselects(MouseButton::Left), "菜单打开时点菜单外左键应取消");
        assert!(!menu_outside_left_click_deselects(MouseButton::Right), "右键不触发");
        assert!(!menu_outside_left_click_deselects(MouseButton::Middle), "中键不触发");
    }

    #[test]
    fn preview_scale_menu_is_single_first_level_item() {
        // 右键菜单收敛为一级单入口（不再有「预览缩放 ›」二级子菜单）。
        assert_eq!(PREVIEW_SCALE_MENU_LABEL, "缩放至预览窗口");
        assert!(!PREVIEW_SCALE_MENU_LABEL.contains('›'), "不得再出现二级展开箭头");
    }

    #[derive(Clone, Copy)]
    enum ClickZone {
        /// 预览框外的普通区域（标题栏 / 聊天框 / 侧栏 / 按钮）
        Outside,
        /// 右键菜单项（本身是左键，但在菜单内）
        MenuItem,
        /// 右键菜单打开时点菜单外区域
        MenuOutside,
        /// 预览框内源主体
        Source,
        /// 预览框内缩放手柄
        Handle,
        /// 预览框内画面空白
        Blank,
    }

    /// 模拟真实事件分发顺序：capture 阶段两个 on_mouse_down_out → bubble 阶段预览框内元素。
    fn dispatch_click(zone: ClickZone, button: MouseButton, menu_open: bool, active: &mut Option<&'static str>) {
        // ① capture：菜单 overlay 的 on_mouse_down_out（落点在菜单外才触发）
        if menu_open && !matches!(zone, ClickZone::MenuItem)
            && menu_outside_left_click_deselects(button) {
            *active = None;
        }
        // ② capture：预览框的 on_mouse_down_out（落点在预览框外才触发）
        if matches!(zone, ClickZone::Outside | ClickZone::MenuOutside | ClickZone::MenuItem)
            && outside_left_click_deselects(button, menu_open) {
            *active = None;
        }
        // ③ bubble：预览框内元素（源/手柄 stop_propagation，不走到取消）
        match zone {
            ClickZone::Source => *active = Some("A"),
            ClickZone::Handle => { /* 手柄缩放：保持选中 */ }
            ClickZone::Blank => {
                // 虚拟 (100,100)：在画面内、one_src()=(400,200,640,360) 之外。
                let mx = BO.0 + 100.0 * 0.5;
                let my = BO.1 + 100.0 * 0.5;
                if blank_click_deselects(mx, my, BO.0, BO.1, G.0, G.1, G.2, G.3, &one_src()) {
                    *active = None;
                }
            }
            _ => {}
        }
    }

    #[test]
    fn simulated_manual_click_outside_preview_deselects_state_machine() {
        let mut active: Option<&'static str> = None;
        let L = MouseButton::Left;
        let R = MouseButton::Right;

        // 1. 点预览框内源主体 → 选中 A（红框出现）
        dispatch_click(ClickZone::Source, L, false, &mut active);
        assert_eq!(active, Some("A"));
        // 2. 点标题栏 → 取消选中
        dispatch_click(ClickZone::Outside, L, false, &mut active);
        assert_eq!(active, None, "点标题栏应取消选中");
        // 3. 再选中，点聊天框 → 取消选中
        dispatch_click(ClickZone::Source, L, false, &mut active);
        dispatch_click(ClickZone::Outside, L, false, &mut active);
        assert_eq!(active, None, "点聊天框应取消选中");
        // 4. 再选中，点侧栏或按钮（同样属于预览框外）→ 取消选中
        dispatch_click(ClickZone::Source, L, false, &mut active);
        dispatch_click(ClickZone::Outside, L, false, &mut active);
        assert_eq!(active, None, "点侧栏/按钮应取消选中");
        // 5. 再选中，在预览框外点右键 → 不取消
        dispatch_click(ClickZone::Source, L, false, &mut active);
        dispatch_click(ClickZone::Outside, R, false, &mut active);
        assert_eq!(active, Some("A"), "预览框外右键不应取消选中");
        // 6. 打开右键菜单后点菜单项（左键）→ 不取消
        dispatch_click(ClickZone::MenuItem, L, true, &mut active);
        assert_eq!(active, Some("A"), "点右键菜单项不应取消选中");
        // 7. 菜单仍打开时点菜单外左键（标题栏）→ 取消选中
        dispatch_click(ClickZone::MenuOutside, L, true, &mut active);
        assert_eq!(active, None, "菜单打开时点菜单外普通左键应取消选中");
        // 8. 再选中源 A，再点源 A 主体 → 仍选中（不能反转点源语义）
        dispatch_click(ClickZone::Source, L, false, &mut active);
        dispatch_click(ClickZone::Source, L, false, &mut active);
        assert_eq!(active, Some("A"), "点已选中源主体必须保持选中");
        // 9. 点缩放手柄 → 仍选中
        dispatch_click(ClickZone::Handle, L, false, &mut active);
        assert_eq!(active, Some("A"), "点手柄应保持选中");
        // 10. FitWindow contain 整幅画布下点源主体仍选中，点预览框外（聊天框）→ 取消选中
        dispatch_click(ClickZone::Source, L, false, &mut active);
        dispatch_click(ClickZone::Outside, L, false, &mut active);
        assert_eq!(active, None, "缩放至窗口后点预览框外仍能退红框");
        // 11. 无选中态下点预览框外 → 幂等
        dispatch_click(ClickZone::Outside, L, false, &mut active);
        assert_eq!(active, None);
        // 12. 再选中后点预览框内空白 → 仍可取消（原有行为保留）
        dispatch_click(ClickZone::Source, L, false, &mut active);
        dispatch_click(ClickZone::Blank, L, false, &mut active);
        assert_eq!(active, None, "预览框内点空白仍应取消选中");
    }
}

// ════════════ 单元测试：面板滚动视口与滚动条 ════════════
#[cfg(test)]
mod panel_scroll_tests {
    use super::PANEL_SCROLL_IDS;
    use crate::pcpush_ui::theme::panel_scrollbar_mode;
    use gpui_component::scroll::ScrollbarMode;

    /// 与 gpui-base Scrollbar 的溢出判定一致：仅在内容高度 > 视口高度时绘制滚动条。
    fn scrollbar_visible(viewport: f32, content: f32) -> bool {
        content > viewport && panel_scrollbar_mode() == ScrollbarMode::Always
    }

    /// 模拟滚轮事件：内容不足时偏移始终为 0，溢出时按可滚区间钳制。
    fn wheel_offset(offset: f32, delta_y: f32, viewport: f32, content: f32) -> f32 {
        let max = (content - viewport).max(0.0);
        (offset - delta_y).clamp(0.0, max)
    }

    #[test]
    fn panel_scroll_viewport_contract() {
        // 三个面板使用独立滚动容器 id，避免滚动位置串扰
        assert_eq!(PANEL_SCROLL_IDS, ["scene-list-scroll", "source-list-scroll", "mixer-list-scroll"]);
        assert_eq!(panel_scrollbar_mode(), ScrollbarMode::Always);

        // 源码契约：场景/源面板共用 panel_scroll_container，混音器使用带滚动条留白补偿的 helper
        let src = include_str!("app.rs");
        assert!(src.contains("panel_scroll_container(PANEL_SCROLL_IDS[0], 4.0)"), "场景列表须为滚动视口");
        assert!(src.contains("panel_scroll_container(PANEL_SCROLL_IDS[1], 4.0)"), "源列表须为滚动视口");
        assert!(src.contains("panel_scroll_container_with_gutter(PANEL_SCROLL_IDS[2], 6.0, 11.0)"),
            "混音器右侧须补偿滚动条宽度与覆盖层内缩，使左右边距对称");

        // 公共 helper 必须包含 flex_1 + min_h(0) + overflow_y_scrollbar + 内层 padding
        let helper = src.split("fn panel_scroll_container_with_gutter").nth(1).unwrap()
            .split('}').next().unwrap();
        assert!(helper.contains("flex_1()"), "视口须占满剩余高度");
        assert!(helper.contains("min_h(px(0.0))"), "视口须允许被 flex 压缩到剩余高度");
        assert!(helper.contains("overflow_y_scrollbar()"), "视口须带滚动条覆盖层");
        assert!(helper.contains("pl(px(padding))"), "padding 须放内层，避免覆盖层忽略容器 padding");
        assert!(helper.contains("pr(px(padding + scrollbar_gutter))"), "右侧 padding 须叠加滚动条宽度补偿");
    }

    #[test]
    fn mixer_channel_left_and_right_gutter_are_symmetric() {
        // 从真实调用处取参数，避免测试公式与实现脱节
        let src = include_str!("app.rs");
        let args = src.split("let (viewport, inner) = panel_scroll_container_with_gutter(PANEL_SCROLL_IDS[2], ")
            .nth(1).unwrap().split(')').next().unwrap();
        let nums: Vec<f32> = args.split(',').map(|s| s.trim().parse().unwrap()).collect();
        assert_eq!(nums, vec![6.0, 11.0], "混音器左 padding 6px + 滚动条/内缩补偿 11px");
        let (padding, gutter) = (nums[0], nums[1]);

        // 实测几何（深色与浅色一致）：左侧空隙 = padding + 边框 2px = 8px；
        // 覆盖层滚动条宽 6px 且距容器右缘内缩 5px → 右侧空隙 = gutter - 3px。
        let left_gap = padding + 2.0;
        let right_gap = gutter - 3.0;
        assert_eq!(right_gap, left_gap, "卡片右缘距滚动条左缘须与左缘距面板边界线相等");
        // hover 时滚动条加宽到 8px，留白收窄但不应被压到卡片上
        let right_gap_hover = gutter - 5.0;
        assert!(right_gap_hover >= 6.0, "hover 态仍须保留可见留白");
        assert_eq!(panel_scrollbar_mode(), ScrollbarMode::Always, "滚动条策略不随主题变化");
    }

    #[test]
    fn mixer_media_channel_contract() {
        let src = include_str!("app.rs");
        // 通道汇总统一走 collect_mixer_channels，且以 has_audio 判定有无音轨
        assert!(src.contains("fn collect_mixer_channels(app: &PcpushApp)"));
        assert!(src.contains("app.video_previews.get(&s.id).is_some_and(|h| h.has_audio)"),
            "带音轨判定须以 has_audio 为准");
        assert!(src.contains("is_media: true"), "媒体通道须标记 is_media");
        assert!(src.contains("AudioMonitor::from_shared(h.audio_level.clone())"),
            "媒体源电平须复用解码线程共享句柄");
        assert!(src.contains("id: src_id.clone()"), "VideoAudioSource.id 须为源 id 以对齐 MixerBus 增益");
        assert!(!src.contains("format!(\"video-{}\", h.path)"), "不再使用路径作为混音增益 key");
        // 媒体徽标与实时 dB 读数
        assert!(src.contains("is_media, cx)"), "mixer_channel 须接收 is_media 标记");

        // VideoProps 新旧配置兼容（缺省 volume=100 / muted=false）
        let old: super::super::types::VideoProps =
            serde_json::from_str(r#"{"path":"a.mp4","loop_play":true}"#).unwrap();
        assert_eq!(old.path, "a.mp4");
        assert_eq!(old.volume, 100.0);
        assert!(!old.muted);
    }

    #[test]
    fn poll_audio_media_lifecycle() {
        // 模拟 poll_audio 的 live 集合回收：媒体源加入后 sliders/meters/monitors 同步，删除后一并回收
        let mut live = std::collections::HashSet::from(["gmic".to_string(), "gsys".to_string()]);
        let mut sliders = std::collections::HashSet::from(["gmic".to_string(), "gsys".to_string()]);
        let mut meters = sliders.clone();
        let mut monitors = sliders.clone();
        let media_id = "src-media-1";

        live.insert(media_id.to_string());
        sliders.insert(media_id.to_string());
        meters.insert(media_id.to_string());
        monitors.insert(media_id.to_string());
        assert!(sliders.contains(media_id) && meters.contains(media_id) && monitors.contains(media_id));

        live.remove(media_id);
        sliders.retain(|id| live.contains(id));
        meters.retain(|id| live.contains(id));
        monitors.retain(|id| live.contains(id));
        assert!(!sliders.contains(media_id) && !meters.contains(media_id) && !monitors.contains(media_id));
        assert_eq!(sliders.len(), 2, "设备通道不受媒体源增删影响");
    }

    #[test]
    fn simulated_click_wheel_scroll_source_and_mixer() {
        // 源面板：视口 200px，30 个源 × 30px + 上下 padding 8px = 908px > 200px
        let (viewport, row_h, rows, padding) = (200.0f32, 30.0f32, 30.0f32, 8.0f32);
        let content = rows * row_h + padding;
        assert!(scrollbar_visible(viewport, content), "源列表溢出时应显示细滚动条");

        let mut offset = 0.0f32;
        offset = wheel_offset(offset, -250.0, viewport, content);
        assert_eq!(offset, 250.0, "滚轮向下应带动列表滚动 250px");
        offset = wheel_offset(offset, -1000.0, viewport, content);
        assert_eq!(offset, content - viewport, "滚到底偏移应钳制在最大可滚距离");
        assert!(content - offset <= viewport, "滚到底后最后一个源应完整进入视口");
        offset = wheel_offset(offset, 2000.0, viewport, content);
        assert_eq!(offset, 0.0, "滚轮向上应回到列表顶部");

        // 混音器：视口 200px，20 条通道 × 68px + 12px = 1372px，静止也常驻滚动条
        let mix_content = 20.0f32 * 68.0 + 12.0;
        assert!(scrollbar_visible(viewport, mix_content), "混音器溢出时静止状态也应显示滚动条");
        let mix_offset = wheel_offset(0.0, -500.0, viewport, mix_content);
        assert_eq!(mix_offset, 500.0);
    }

    #[test]
    fn no_overflow_no_scrollbar() {
        // 3 个源 × 30px + 8px = 98px < 200px 视口 → 无溢出，不滚动也不显示滚动条
        let (viewport, content) = (200.0f32, 3.0f32 * 30.0 + 8.0);
        assert!(!scrollbar_visible(viewport, content), "未溢出时不应出现多余滚动条");
        assert_eq!(wheel_offset(0.0, -250.0, viewport, content), 0.0, "未溢出时滚轮不应产生偏移");
    }
}
