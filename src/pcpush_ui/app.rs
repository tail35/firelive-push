use gpui::*;
use gpui::CursorStyle;
use gpui::Anchor;
use gpui::{anchored, deferred};
use gpui::prelude::FluentBuilder as _;
use gpui_component::input::{Input, InputState};
use gpui_component::{Icon, IconName};
use gpui_component::StyledExt as _;
use super::types::*;
use super::dialogs::*;
use super::config::{load_session, save_session};
use super::source_props::open_source_props_window;
use super::audio_props::open_audio_props_window;
use crate::streaming::audio_level::{AudioMonitor, AudioKind, AudioLevel, kind_of_source_type};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImageRgba};
use crate::streaming::capture::{CameraCapture, ScreenCapture};
use crate::streaming::traits::VideoSourceTrait;
use crate::streaming::VideoFrame;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering as AOrdering};

/// 可拖拽的分隔线类型（决定改哪个布局尺寸、横向还是纵向）
#[derive(Clone, Copy, PartialEq)]
enum DragKind { Chat, Bottom, Scene, Source, Control }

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
    /// 后台线程写入的最新帧；主线程 lock+clone 读取（cheap）。
    latest: Arc<Mutex<Option<Arc<RenderImage>>>>,
    /// 后台线程每成功更新一帧置 true；主线程 poll 时 swap(false) 探测，仅真有新帧才 notify。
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
    fn spawn(dev: u32, w: u32, h: u32, fps: u32) -> CamPreview {
        let latest: Arc<Mutex<Option<Arc<RenderImage>>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let latest_c = latest.clone();
        let stop_c = stop.clone();
        let updated = Arc::new(AtomicBool::new(false));
        let updated_c = updated.clone();
        let thread = std::thread::Builder::new()
            .name(format!("cam-cap-{}", dev))
            .spawn(move || {
                // 后台线程打开相机（阻塞不影响主线程）
                let mut cap = match CameraCapture::new(dev, w, h, fps) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!(
                            "[CamPreview] CameraCapture::new failed (dev={} {}x{}@{}): {}",
                            dev, w, h, fps, e
                        );
                        return;
                    }
                };
                log::info!("[CamPreview] capture started (dev={} {}x{}@{})", dev, w, h, fps);
                while !stop_c.load(AOrdering::Relaxed) {
                    // drain 到最新一帧（grab 是 try_recv 非阻塞）
                    let mut latest_vf: Option<VideoFrame> = None;
                    while let Ok(Some(vf)) = cap.grab() {
                        latest_vf = Some(vf);
                    }
                    if let Some(vf) = latest_vf {
                        if let Some(r) = frame_to_render(vf) {
                            *latest_c.lock().unwrap() = Some(r);
                            updated_c.store(true, AOrdering::Relaxed);
                        }
                    } else {
                        // 没新帧，短暂休眠避免空转（30fps ≈ 33ms/帧）
                        std::thread::sleep(std::time::Duration::from_millis(8));
                    }
                }
                log::info!("[CamPreview] capture thread exiting (dev={})", dev);
            })
            .ok();
        CamPreview { latest, updated, stop, _thread: thread }
    }
}

/// VideoFrame(BGRA 4字节, 回调线程已转换) → GPUI RenderImage（直接包装，无逐像素循环）。
fn frame_to_render(vf: VideoFrame) -> Option<Arc<RenderImage>> {
    let n = (vf.width as usize) * (vf.height as usize);
    if vf.data.len() < n * 4 { return None; }
    let mut buf = ImageBuffer::<ImageRgba<u8>, Vec<u8>>::from_raw(vf.width, vf.height, vf.data)?;
    // 强制不透明：windows-capture 的 D3D 映射帧 alpha 可能为 0，GPUI 会按透明合成，
    // 黑色画布背景透出 → 屏幕采集黑屏。摄像头回调已置 A=255，这里统一兜底。
    for px in buf.pixels_mut() {
        px.0[3] = 255;
    }
    Some(Arc::new(RenderImage::new(vec![ImageFrame::new(buf)])))
}

/// 屏幕采集源预览状态：**后台线程**启动 GraphicsCaptureApiHandler + 采集，主线程只读 `latest`。
///
/// 与 CamPreview 同构；屏幕采集走 `windows-capture`，分辨率由所选显示器物理分辨率决定
/// （ScreenCapture::new 内部用 Monitor::enumerate 取真实尺寸），请求的 w/h 仅作提示。
struct ScreenPreview {
    latest: Arc<Mutex<Option<Arc<RenderImage>>>>,
    updated: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    _thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ScreenPreview {
    fn drop(&mut self) {
        self.stop.store(true, AOrdering::Relaxed);
    }
}

impl ScreenPreview {
    fn spawn(source_id: &str, screen_index: usize) -> ScreenPreview {
        let latest: Arc<Mutex<Option<Arc<RenderImage>>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let latest_c = latest.clone();
        let stop_c = stop.clone();
        let updated = Arc::new(AtomicBool::new(false));
        let updated_c = updated.clone();
        let sid = source_id.to_string();
        let thread = std::thread::Builder::new()
            .name(format!("scr-cap-{}", sid))
            .spawn(move || {
                // screen_index 0 视为「默认/主显示器」→ None；其余视为枚举中的第 N 块屏。
                let monitor_index = if screen_index == 0 { None } else { Some(screen_index) };
                let mut cap = match ScreenCapture::new(monitor_index, 0, 0, 30) {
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
                while !stop_c.load(AOrdering::Relaxed) {
                    let mut latest_vf: Option<VideoFrame> = None;
                    while let Ok(Some(vf)) = cap.grab() {
                        latest_vf = Some(vf);
                    }
                    if let Some(vf) = latest_vf {
                        if let Some(r) = frame_to_render(vf) {
                            *latest_c.lock().unwrap() = Some(r);
                            updated_c.store(true, AOrdering::Relaxed);
                        }
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(8));
                    }
                }
                log::info!("[ScreenPreview] capture thread exiting (sid={})", sid);
            })
            .ok();
        ScreenPreview { latest, updated, stop, _thread: thread }
    }
}

/// 摄像头帧轮询：每帧 on_next_frame 调用，取最新帧并 notify 刷新。
fn arm_cam_poll(window: &mut Window, weak: gpui::WeakEntity<PcpushApp>) {
    window.on_next_frame(move |window, mcx| {
        if let Some(app) = weak.upgrade() {
            app.update(mcx, |app, cx| { app.poll_cameras(cx); app.poll_audio(cx); });
            arm_cam_poll(window, weak.clone());
        }
    });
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
                    };
                    match kk {
                        DragKind::Chat => app.right_width = next,
                        DragKind::Bottom => app.bottom_height = next,
                        DragKind::Scene => app.scene_w = next,
                        DragKind::Source => app.source_w = next,
                        DragKind::Control => app.control_w = next,
                    }
                    cx.notify();
                }
            });
        }
    });
    // 全局 mouse-up：松手即结束拖拽并持久化布局
    let up_weak = weak.clone();
    window.on_mouse_event(move |_ev: &MouseUpEvent, _phase, _window, mcx| {
        if let Some(app) = up_weak.upgrade() {
            app.update(mcx, |app, _cx| {
                if app.drag.is_some() {
                    app.drag = None;
                    app.persist_layout();
                }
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

pub const TEXT_PRIMARY:  u32 = 0xecf0f1;
pub const TEXT_SECONDARY:u32 = 0xbdc3c7;
pub const TEXT_MUTED:    u32 = 0x7f8c8d;

pub const BORDER:        u32 = 0x2c3e6b;
pub const ACCENT:        u32 = 0x3498db;
pub const ACCENT_HOVER:  u32 = 0x5dade2;
pub const BG_HOVER:      u32 = 0x223152;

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
fn src_type_icon(t: &SourceType) -> AnyElement {
    let c = src_dot(t);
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
        SourceType::Text    => ("文本", 400, 120),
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
    (format!("{} {}", base, n), w, h)
}

// ════════════ STATE ════════════
pub struct PcpushApp {
    right_width: f32, bottom_height: f32,
    scene_w: f32, source_w: f32, control_w: f32,
    drag: Option<(DragKind, f32, f32)>,
    pub is_streaming: bool, pub is_recording: bool,
    pub is_logged_in: bool, pub user_name: String,
    pub account: String, pub token: String,
    pub active_room: Option<ActiveRoom>, pub push_urls: PushUrls, pub push_env: String,
    chat_tab: u8,
    scenes: Vec<PcpushScene>, active_scene_id: String, active_source_id: Option<String>,
    messages: Vec<ChatMessage>, announcement: String,
    chat_input: Option<Entity<InputState>>,
    online: usize, msg_count: usize,
    stream_n: usize, total_n: usize,
    cpu: f64, mem: f64, fps_drop: u32,
    stream_dur: String, record_dur: String,
    /// 源面板「+」添加菜单是否展开
    src_menu_open: bool,
    /// 「+」点击处的屏幕坐标，用作浮层锚点
    src_menu_pos: Point<Pixels>,
    /// 源项右键菜单（手动浮层）
    ctx_menu: Option<CtxMenuState>,
    /// 正在重命名的源 id（inline 编辑）
    renaming_source_id: Option<String>,
    rename_ent: Option<Entity<InputState>>,
    /// 预览区源拖拽/缩放进行中状态
    drag_state: Option<DragState>,
    /// 摄像头源预览：source_id → CamPreview（持有 CameraCapture + 最新帧）
    cam_previews: HashMap<String, CamPreview>,
    /// 屏幕采集源预览：source_id → ScreenPreview（持有 ScreenCapture + 最新帧）
    screen_previews: HashMap<String, ScreenPreview>,
    /// 音频源实时监控：source_id → AudioMonitor（cpal 后台流，持续写入电平）
    audio_monitors: HashMap<String, AudioMonitor>,
    /// cam 轮询是否已 armed（render 首次触发）
    cam_armed: bool,
}

impl PcpushApp {
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_input.is_some() { return; }
        self.chat_input = Some(cx.new(|cx| InputState::new(window, cx).placeholder("输入弹幕...").submit_on_enter(true)));
    }

    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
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
        Self {
            right_width: layout.0, bottom_height: layout.1,
            scene_w: layout.2, source_w: layout.3, control_w: layout.4,
            drag: None,
            is_streaming: false, is_recording: false,
            is_logged_in, user_name,
            account, token,
            active_room, push_urls, push_env,
            chat_tab: 0,
            scenes: vec![
                PcpushScene { id: "s1".into(), name: "场景 1".into(), sources: vec![
                    PcpushSource { id: "src1".into(), name: "摄像头".into(), source_type: SourceType::Camera, visible: true, locked: false, x: 0.0, y: 0.0, width: 640, height: 480, config: serde_json::Value::Null },
                PcpushSource { id: "src2".into(), name: "屏幕采集".into(), source_type: SourceType::Screen, visible: true, locked: true, x: 0.0, y: 0.0, width: 1920, height: 1080, config: serde_json::Value::Null },
                PcpushSource { id: "src3".into(), name: "麦克风".into(), source_type: SourceType::Mic, visible: true, locked: false, x: 0.0, y: 0.0, width: 320, height: 80, config: serde_json::to_value(AudioProps::default()).unwrap_or(serde_json::Value::Null) },
                PcpushSource { id: "src4".into(), name: "系统声音".into(), source_type: SourceType::SystemAudio, visible: true, locked: false, x: 0.0, y: 0.0, width: 320, height: 80, config: serde_json::to_value(AudioProps::default()).unwrap_or(serde_json::Value::Null) },
            ]},
                PcpushScene { id: "s2".into(), name: "场景 2".into(), sources: vec![] },
            ],
            active_scene_id: "s1".into(), active_source_id: Some("src1".into()),
            messages: vec![
                ChatMessage { id: "m1".into(), msg_type: MessageType::Notice, user: "系统".into(), content: "欢迎来到直播间！".into(), time: "12:30".into() },
                ChatMessage { id: "m2".into(), msg_type: MessageType::Chat, user: "观众001".into(), content: "主播好！".into(), time: "12:31".into() },
                ChatMessage { id: "m3".into(), msg_type: MessageType::Chat, user: "观众002".into(), content: "画质清晰".into(), time: "12:32".into() },
            ],
            announcement: String::new(), chat_input: None,
            online: 128, msg_count: 3, stream_n: 0, total_n: 2,
            cpu: 0.0, mem: 0.0, fps_drop: 0,
            stream_dur: "00:00:00".into(), record_dur: "00:00:00".into(),
            src_menu_open: false,
            src_menu_pos: Point::default(),
            ctx_menu: None,
            renaming_source_id: None,
            rename_ent: None,
            drag_state: None,
            cam_previews: HashMap::new(),
            screen_previews: HashMap::new(),
            audio_monitors: HashMap::new(),
            cam_armed: false,
        }
    }

    fn toggle_stream(&mut self, _cx: &mut Context<Self>) { self.is_streaming = !self.is_streaming; _cx.notify(); }
    fn toggle_record(&mut self, _cx: &mut Context<Self>) { self.is_recording = !self.is_recording; _cx.notify(); }
    fn add_scene(&mut self, cx: &mut Context<Self>) { let i = self.scenes.len() + 1; self.scenes.push(PcpushScene { id: format!("s{}", i), name: format!("场景 {}", i), sources: vec![] }); cx.notify(); }
    fn del_scene(&mut self, cx: &mut Context<Self>) { if self.scenes.len() <= 1 { return; } self.scenes.retain(|s| s.id != self.active_scene_id); self.active_scene_id = self.scenes[0].id.clone(); cx.notify(); }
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
    }
    /// 预览拖动/缩放写回源矩形（虚拟坐标）。
    pub fn update_source_rect(&mut self, id: &str, x: f32, y: f32, w: f32, h: f32) {
        let w = w.max(32.0) as u32;
        let h = h.max(32.0) as u32;
        for sc in &mut self.scenes {
            for s in &mut sc.sources {
                if s.id == id { s.x = x; s.y = y; s.width = w; s.height = h; }
            }
        }
    }

    /// 轮询所有摄像头源：为新增源 spawn 后台采集，移除已删源，有源时持续 notify 刷新画面。
    /// **主线程绝不触碰 CameraCapture**（相机设备打开/取流都在后台线程），避免阻塞 UI。
    fn poll_cameras(&mut self, cx: &mut Context<Self>) {
        // 1. 收集当前活动场景的摄像头源信息
        let cam_infos: Vec<(String, u32, u32, u32, u32)> = self.scenes.iter()
            .find(|sc| sc.id == self.active_scene_id)
            .map(|sc| sc.sources.iter().filter_map(|s| {
                if s.source_type == SourceType::Camera {
                    let p: CameraProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    Some((s.id.clone(), p.device_index.parse::<u32>().unwrap_or(0), p.width, p.height, p.fps))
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

        // 2. 为新摄像头源 spawn 后台采集（主线程不阻塞，相机在后台线程打开）
        for (id, dev, w, h, fps) in &cam_infos {
            if !self.cam_previews.contains_key(id) {
                self.cam_previews.insert(id.clone(), CamPreview::spawn(*dev, *w, *h, *fps));
            }
        }
        // 2b. 为新屏幕采集源 spawn 后台采集（windows-capture 在后台线程运行，不阻塞 UI）
        for (id, screen_index) in &screen_infos {
            if !self.screen_previews.contains_key(id) {
                self.screen_previews.insert(id.clone(), ScreenPreview::spawn(&id, *screen_index));
            }
        }
        // 3. 移除已不存在的源采集（drop → stop 标志 → 后台线程自行退出）
        self.cam_previews.retain(|id, _| live_ids.contains(id));
        self.screen_previews.retain(|id, _| screen_live_ids.contains(id));

        // 4. 仅当后台线程真的更新了新帧才 notify。
        //    相机/屏幕采集打开失败或暂时无新帧时 updated 永不变 → 零重绘 → 主线程绝不空转，
        //    界面始终响应；有帧时每帧 notify 才是正常视频预览。
        let mut dirty = false;
        for cp in self.cam_previews.values() {
            if cp.updated.swap(false, AOrdering::Relaxed) { dirty = true; }
        }
        for sp in self.screen_previews.values() {
            if sp.updated.swap(false, AOrdering::Relaxed) { dirty = true; }
        }
        if dirty { cx.notify(); }
    }

    /// 轮询活动场景的音频源：为 Mic/SystemAudio 源 spawn/retain 后台电平监控，移除已删源。
    /// 只要有监控在跑就持续 notify，让源面板迷你条与设置弹窗电平表保持「一闪一闪」。
    fn poll_audio(&mut self, cx: &mut Context<Self>) {
        let mut infos: Vec<(String, AudioKind, String)> = Vec::new();
        if let Some(sc) = self.scenes.iter().find(|s| s.id == self.active_scene_id) {
            for s in &sc.sources {
                if let Some(kind) = kind_of_source_type(s.source_type) {
                    let p: AudioProps = serde_json::from_value(s.config.clone()).unwrap_or_default();
                    infos.push((s.id.clone(), kind, p.device));
                }
            }
        }
        let live: std::collections::HashSet<String> = infos.iter().map(|(id, _, _)| id.clone()).collect();
        for (id, kind, dev) in &infos {
            if !self.audio_monitors.contains_key(id) {
                self.restart_audio_monitor(id, *kind, dev);
            }
        }
        self.audio_monitors.retain(|id, _| live.contains(id));
        if !self.audio_monitors.is_empty() {
            cx.notify();
        }
    }

    /// 停止旧的、启动一路新的音频监控（换设备时调用）。
    fn restart_audio_monitor(&mut self, id: &str, kind: AudioKind, device: &str) {
        self.audio_monitors.remove(id);
        match AudioMonitor::start(kind, device) {
            Some(m) => { self.audio_monitors.insert(id.to_string(), m); }
            None => log::warn!("[audio] 无法启动监控 id={id} kind={kind:?} device={device:?}"),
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
        for sc in &mut self.scenes {
            if sc.id == self.active_scene_id {
                let n = sc.sources.len() + 1;
                let (name, w, h) = default_src(&t, n);
                let id = format!("ns{}", n + 10);
                let x = ((1920 - w) as f32) / 2.0;
                let y = ((1080 - h) as f32) / 2.0;
                let config = match t {
                    SourceType::Camera => serde_json::to_value(CameraProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Image => serde_json::to_value(ImageProps::default()).unwrap_or(serde_json::Value::Null),
                    SourceType::Mic | SourceType::SystemAudio => serde_json::to_value(AudioProps::default()).unwrap_or(serde_json::Value::Null),
                    _ => serde_json::Value::Null,
                };
                sc.sources.push(PcpushSource { id: id.clone(), name, source_type: t, visible: true, locked: false, x, y, width: w, height: h, config });
                self.active_source_id = Some(id.clone());
                break;
            }
        }
        self.src_menu_open = false;
        cx.notify();
    }
    fn toggle_src_menu(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.src_menu_open { self.src_menu_open = false; }
        else { self.src_menu_pos = e.position; self.src_menu_open = true; }
        cx.notify();
    }
    fn close_src_menu(&mut self, cx: &mut Context<Self>) { self.src_menu_open = false; cx.notify(); }
    fn del_source(&mut self, cx: &mut Context<Self>) { if let Some(ref aid) = self.active_source_id.clone() { for sc in &mut self.scenes { if sc.id == self.active_scene_id { sc.sources.retain(|s| s.id != *aid); break; } } self.active_source_id = None; } cx.notify(); }
    fn toggle_vis(&mut self, id: &str, cx: &mut Context<Self>) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { for s in &mut sc.sources { if s.id == id { s.visible = !s.visible; break; } } break; } } cx.notify(); }
    fn toggle_lock(&mut self, id: &str, cx: &mut Context<Self>) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { for s in &mut sc.sources { if s.id == id { s.locked = !s.locked; break; } } break; } } cx.notify(); }

    fn set_active_scene(&mut self, id: String, cx: &mut Context<Self>) { self.active_scene_id = id; cx.notify(); }
    fn set_chat_tab(&mut self, tab: u8, cx: &mut Context<Self>) { self.chat_tab = tab; cx.notify(); }

    // 场景上移/下移：在场景列表里与相邻项交换位置
    fn move_scene_up(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.scenes.iter().position(|s| s.id == self.active_scene_id) {
            if i > 0 { self.scenes.swap(i, i - 1); cx.notify(); }
        }
    }
    fn move_scene_down(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.scenes.iter().position(|s| s.id == self.active_scene_id) {
            if i + 1 < self.scenes.len() { self.scenes.swap(i, i + 1); cx.notify(); }
        }
    }
    // 源上移/下移：在选中场景的源列表里与相邻项交换位置
    fn move_source_up(&mut self, cx: &mut Context<Self>) {
        if let Some(aid) = self.active_source_id.clone() {
            for sc in &mut self.scenes {
                if sc.id == self.active_scene_id {
                    if let Some(i) = sc.sources.iter().position(|s| s.id == aid) {
                        if i > 0 { sc.sources.swap(i, i - 1); cx.notify(); }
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
                        if i + 1 < sc.sources.len() { sc.sources.swap(i, i + 1); cx.notify(); }
                    }
                    break;
                }
            }
        }
    }
    fn set_active_source(&mut self, id: String, cx: &mut Context<Self>) {
        self.active_source_id = Some(id.clone());
        // 切换选中源时取消正在进行的重命名
        if self.renaming_source_id.as_deref() != Some(&id) {
            self.renaming_source_id = None;
            self.rename_ent = None;
        }
        cx.notify();
    }
    /// 开始重命名：创建 InputState 并填入当前源名。
    fn start_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.read_source(&id).map(|(_, n, _, _, _, _, _)| n).unwrap_or_default();
        let ent = cx.new(|cx| InputState::new(window, cx).placeholder("源名称"));
        ent.update(cx, |st, c| { st.set_value(cur, window, c); });
        self.renaming_source_id = Some(id);
        self.rename_ent = Some(ent);
        cx.notify();
    }
    /// 提交重命名：读 Input 值写回源名。
    fn commit_rename(&mut self, cx: &mut Context<Self>) {
        if let (Some(id), Some(ent)) = (self.renaming_source_id.clone(), self.rename_ent.clone()) {
            let v = ent.read(cx).value().to_string();
            if !v.is_empty() {
                for sc in &mut self.scenes {
                    for s in &mut sc.sources {
                        if s.id == id { s.name = v.clone(); }
                    }
                }
            }
        }
        self.renaming_source_id = None;
        self.rename_ent = None;
        cx.notify();
    }
    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.renaming_source_id = None;
        self.rename_ent = None;
        cx.notify();
    }

    fn send_msg(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let txt: String = self.chat_input.as_ref().unwrap().read(cx).value().to_string();
        if !txt.is_empty() {
            self.messages.push(ChatMessage { id: format!("m{}", self.messages.len()+1), msg_type: MessageType::Chat, user: "我".into(), content: txt, time: "12:33".into() });
            self.msg_count += 1;
        }
    }
    fn send_announce(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let txt: String = self.chat_input.as_ref().unwrap().read(cx).value().to_string();
        if !txt.is_empty() {
            self.announcement = txt.clone();
            self.messages.push(ChatMessage { id: format!("m{}", self.messages.len()+1), msg_type: MessageType::Notice, user: "主播".into(), content: txt, time: "12:33".into() });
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
        self.ensure_inputs(window, cx);
        if !self.cam_armed {
            self.cam_armed = true;
            arm_cam_poll(window, cx.weak_entity());
        }
        let cm_overlay = self.ctx_menu.as_ref().map(|cm| ctx_menu_overlay(cm, cx));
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
                    .child(div().flex().items_center().gap(px(6.0))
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

fn preview_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    let srcs: Vec<PcpushSource> = app.scenes.iter().filter(|s| s.id == sid).flat_map(|s| s.sources.iter()).cloned().collect();
    let active_id = app.active_source_id.clone();
    let frames: HashMap<String, Arc<RenderImage>> = app.cam_previews.iter()
        .filter_map(|(id, cp)| {
            cp.latest.lock().ok().and_then(|g| g.clone().map(|f| (id.clone(), f)))
        })
        .chain(app.screen_previews.iter().filter_map(|(id, sp)| {
            sp.latest.lock().ok().and_then(|g| g.clone().map(|f| (id.clone(), f)))
        }))
        .collect();
    div().flex_1().bg(rgb(0x0a0a14)).overflow_hidden().flex().flex_col()
        .child(div().flex_1().flex().p(px(10.0)).min_h_0()
            .child(div().flex_1().flex().items_center().justify_center().min_h_0()
                .child(div().aspect_ratio(16.0 / 9.0).w_full().max_h_full()
                    .bg(rgb(0x000000))
                    .border_1().border_color(rgb(ACCENT))
                    .rounded_sm().overflow_hidden().relative()
                    .children(build_source_stack(&srcs, &active_id, cx, &frames))
                    // 拖动移动
                    .on_drag_move::<SourceDragMove>(cx.listener(|app, e: &DragMoveEvent<SourceDragMove>, _w, cx| {
                        if let Some(ds) = app.drag_state.clone() {
                            if matches!(ds.mode, DragMode::Move) {
                                let scale = e.bounds.size.width.as_f32() / 1920.0;
                                if scale < 0.001 { return; }
                                let ox = e.bounds.origin.x.as_f32(); let oy = e.bounds.origin.y.as_f32();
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
                                let scale = e.bounds.size.width.as_f32() / 1920.0;
                                if scale < 0.001 { return; }
                                let ox = e.bounds.origin.x.as_f32(); let oy = e.bounds.origin.y.as_f32();
                                let cur_vx = (e.event.position.x.as_f32() - ox) / scale;
                                let cur_vy = (e.event.position.y.as_f32() - oy) / scale;
                                let start_vx = (ds.start_mx - ox) / scale;
                                let start_vy = (ds.start_my - oy) / scale;
                                let dx = cur_vx - start_vx; let dy = cur_vy - start_vy;
                                let (mut nx, mut ny, mut nw, mut nh) = (ds.orig_x, ds.orig_y, ds.orig_w, ds.orig_h);
                                if matches!(h, ResizeHandle::R | ResizeHandle::TR | ResizeHandle::BR) { nw = ds.orig_w + dx; }
                                if matches!(h, ResizeHandle::L | ResizeHandle::TL | ResizeHandle::BL) { nx = ds.orig_x + dx; nw = ds.orig_w - dx; }
                                if matches!(h, ResizeHandle::B | ResizeHandle::BL | ResizeHandle::BR) { nh = ds.orig_h + dy; }
                                if matches!(h, ResizeHandle::T | ResizeHandle::TL | ResizeHandle::TR) { ny = ds.orig_y + dy; nh = ds.orig_h - dy; }
                                app.update_source_rect(&ds.source_id, nx, ny, nw, nh);
                                cx.notify();
                            }
                        }
                    })))))
}

/// 预览画布内的源栈：逆序渲染（index0 最后画=最上层），选中项叠加红框、四边间距线、8 缩放手柄。
fn build_source_stack(srcs: &[PcpushSource], active_id: &Option<String>, cx: &mut Context<PcpushApp>, frames: &HashMap<String, Arc<RenderImage>>) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = Vec::new();
    if srcs.is_empty() {
        v.push(div().text_color(rgb(TEXT_MUTED)).text_xs().child("等待摄像头/D3D11 帧数据注入...").into_any_element());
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
        if selected { boxdiv = boxdiv.border_1().border_color(rgb(0xe74c3c)); }
        // 内容层：拖动移动
        let idc = s.id.clone();
        let content = div().id(SharedString::from(format!("sc-{}", s.id))).size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(move |app, e: &MouseDownEvent, _w, cx| {
                app.active_source_id = Some(idc.clone());
                app.drag_state = Some(DragState {
                    source_id: idc.clone(), mode: DragMode::Move,
                    start_mx: e.position.x.as_f32(), start_my: e.position.y.as_f32(),
                    orig_x: sx, orig_y: sy, orig_w: sw, orig_h: sh,
                });
                // 关键: GPUI 的 on_mouse_down 默认不阻止冒泡, 重叠源的底层 handler 也会触发
                // 并覆盖 drag_state(冒泡顺序使底层后跑). 这里 stop 掉, 让最顶层(视觉在上)源独占点击.
                cx.stop_propagation();
                cx.notify();
            }))
            .on_drag(SourceDragMove { id: s.id.clone() }, |_v, _off, _w, cx| { cx.new(|_| DragOverlay) })
            .child(source_preview_content(s, frames));
        boxdiv = boxdiv.child(content);
        // 选中时叠加 8 缩放手柄
        if selected {
            for (handle, (hl, ht)) in [
                (ResizeHandle::TL, (0.0, 0.0)), (ResizeHandle::TR, (1.0, 0.0)),
                (ResizeHandle::BL, (0.0, 1.0)), (ResizeHandle::BR, (1.0, 1.0)),
                (ResizeHandle::T, (0.5, 0.0)), (ResizeHandle::B, (0.5, 1.0)),
                (ResizeHandle::L, (0.0, 0.5)), (ResizeHandle::R, (1.0, 0.5)),
            ] {
                let idh = s.id.clone();
                let cur = match handle {
                    ResizeHandle::TL | ResizeHandle::BR => CursorStyle::ResizeUpLeftDownRight,
                    ResizeHandle::TR | ResizeHandle::BL => CursorStyle::ResizeUpRightDownLeft,
                    ResizeHandle::T | ResizeHandle::B => CursorStyle::ResizeUpDown,
                    ResizeHandle::L | ResizeHandle::R => CursorStyle::ResizeLeftRight,
                };
                boxdiv = boxdiv.child(
                    div().id(SharedString::from(format!("hd-{}-{:?}", s.id, handle)))
                        .absolute().left(relative(hl)).top(relative(ht))
                        .ml(px(-5.0)).mt(px(-5.0))
                        .w(px(10.0)).h(px(10.0))
                        .border_2().border_color(rgb(0xe74c3c))
                        .cursor(cur)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |app, e: &MouseDownEvent, _w, cx| {
                            app.active_source_id = Some(idh.clone());
                            app.drag_state = Some(DragState {
                                source_id: idh.clone(), mode: DragMode::Resize(handle),
                                start_mx: e.position.x.as_f32(), start_my: e.position.y.as_f32(),
                                orig_x: sx, orig_y: sy, orig_w: sw, orig_h: sh,
                            });
                            // 同上: 点缩放手柄时阻止冒泡, 避免底层源 body 的 Move handler 也触发
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_drag(SourceDragResize { id: s.id.clone(), handle }, |_v, _off, _w, cx| { cx.new(|_| DragOverlay) })
                );
            }
        }
        v.push(boxdiv.into_any_element());
        if selected {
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
                    .bg(rgb(0x0a0a14)).text_xs().text_color(red)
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

fn source_preview_content(s: &PcpushSource, frames: &HashMap<String, Arc<RenderImage>>) -> AnyElement {
    let placeholder = |txt: &str| -> AnyElement {
        div().w_full().h_full().flex().items_center().justify_center()
            .text_color(rgb(TEXT_MUTED)).text_xs().child(txt.to_string()).into_any_element()
    };
    match s.source_type {
        SourceType::Image => {
            let path = serde_json::from_value::<ImageProps>(s.config.clone()).map(|p| p.path).unwrap_or_default();
            if path.is_empty() {
                placeholder("图片源（未选择文件）")
            } else {
                gpui::img(std::path::PathBuf::from(&path)).w_full().h_full().into_any_element()
            }
        }
        SourceType::Color => div().w_full().h_full().bg(src_dot(&s.source_type)).into_any_element(),
        SourceType::Camera => {
            if let Some(frame) = frames.get(&s.id) {
                gpui::img(frame.clone()).w_full().h_full().into_any_element()
            } else {
                div().w_full().h_full().flex().items_center().justify_center()
                    .text_color(rgb(TEXT_MUTED)).text_xs().child(format!("{} · 等待摄像头...", s.name)).into_any_element()
            }
        }
        SourceType::Screen => {
            if let Some(frame) = frames.get(&s.id) {
                gpui::img(frame.clone()).w_full().h_full().into_any_element()
            } else {
                div().w_full().h_full().flex().items_center().justify_center()
                    .text_color(rgb(TEXT_MUTED)).text_xs().child(format!("{} · 等待屏幕采集...", s.name)).into_any_element()
            }
        }
        _ => placeholder(&s.name),
    }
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
        .child(control_panel(app, cx))
        .child(divider(DragKind::Control, cx))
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
const SRC_MENU_VISUAL: &[SrcMenuItem] = &[
    SrcMenuItem { id: "mi-camera",  label: "视频设备采集", typ: SourceType::Camera },
    SrcMenuItem { id: "mi-screen",  label: "屏幕采集",     typ: SourceType::Screen },
    SrcMenuItem { id: "mi-window",  label: "窗口采集",     typ: SourceType::Window },
    SrcMenuItem { id: "mi-game",    label: "游戏采集",     typ: SourceType::Game },
    SrcMenuItem { id: "mi-video",   label: "本地视频",     typ: SourceType::Video },
    SrcMenuItem { id: "mi-image",   label: "本地图片",     typ: SourceType::Image },
    SrcMenuItem { id: "mi-text",    label: "文本",         typ: SourceType::Text },
    SrcMenuItem { id: "mi-browser", label: "浏览器源",     typ: SourceType::Browser },
    SrcMenuItem { id: "mi-color",   label: "色源",         typ: SourceType::Color },
];
const SRC_MENU_AUDIO: &[SrcMenuItem] = &[
    SrcMenuItem { id: "mi-mic",   label: "麦克风",     typ: SourceType::Mic },
    SrcMenuItem { id: "mi-sysau", label: "系统声音",   typ: SourceType::SystemAudio },
];
const SRC_MENU_COMBO: &[SrcMenuItem] = &[
    SrcMenuItem { id: "mi-scene", label: "嵌套场景",   typ: SourceType::Scene },
    SrcMenuItem { id: "mi-ai",    label: "AI 数字人",  typ: SourceType::AiAvatar },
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
    deferred(
        anchored()
            .position(pos)
            .snap_to_window_with_margin(px(8.))
            .anchor(Anchor::TopLeft)
            .child(
                div()
                    .id("src-ctx-menu")
                    .occlude()
                    .on_mouse_down_out(cx.listener(|app, _e, _w, cx| { app.ctx_menu = None; cx.notify(); }))
                    .min_w(px(150.0))
                    .popover_style(cx)
                    .p_1().rounded_sm()
                    .text_color(rgb(TEXT_SECONDARY))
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
                    .child(div().h(px(1.0)).my(px(2.0)).mx(px(4.0)).bg(rgb(BORDER)))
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
                    .on_mouse_down_out(cx.listener(|app, _e, _w, cx| app.close_src_menu(cx)))
                    .min_w(px(190.0))
                    .popover_style(cx)
                    .p_1().rounded_sm()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(menu_section("画面来源", SRC_MENU_VISUAL, cx))
                    .child(div().h(px(1.0)).my(px(4.0)).mx(px(4.0)).bg(rgb(BORDER)))
                    .child(menu_section("音频来源", SRC_MENU_AUDIO, cx))
                    .child(div().h(px(1.0)).my(px(4.0)).mx(px(4.0)).bg(rgb(BORDER)))
                    .child(menu_section("组合 / AI", SRC_MENU_COMBO, cx))
            )
    ).with_priority(1).into_any_element()
}

fn scene_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    div().w(px(app.scene_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("场景"))
        .child(div().flex_1().overflow_hidden().p(px(4.0))
            .children(app.scenes.iter().map(|s| {
                let sel = s.id == sid;
                let id = s.id.clone();
                div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(6.0)).rounded_sm()
                    .bg(if sel { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
                    .text_color(if sel { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                    .text_sm().cursor_pointer().child(s.name.clone())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.set_active_scene(id.clone(), cx)))
            })))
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
    div().w(px(app.source_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("源"))
        .child(div().flex_1().overflow_hidden().p(px(4.0))
            .children(if srcs.is_empty() {
                vec![div().flex().items_center().justify_center().text_color(rgb(TEXT_MUTED)).text_xs().child("无源").into_any_element()]
            } else {
                let rename_ent = app.rename_ent.clone();
                srcs.iter().map(|s| {
                    let id_v = s.id.clone(); let id_l = s.id.clone(); let id_a = s.id.clone(); let id_r = s.id.clone();
                    let id_g = s.id.clone();
                    let nm = s.name.clone(); let vis = s.visible; let lk = s.locked;
                    let active = app.active_source_id.as_ref().map_or(false, |a| a == &s.id);
                    let renaming = app.renaming_source_id.as_deref() == Some(s.id.as_str());
                    let is_audio = kind_of_source_type(s.source_type).is_some();
                    let lvl = app.audio_level_of(&s.id);
                    div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(5.0)).rounded_sm()
                        .bg(if active { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
                        .text_color(if !vis { rgb(TEXT_MUTED) } else if active { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) }).text_xs()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.set_active_source(id_a.clone(), cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |a, e: &MouseDownEvent, _w, cx| {
                            a.ctx_menu = Some(CtxMenuState { source_id: id_r.clone(), x: e.position.x.as_f32(), y: e.position.y.as_f32() });
                            a.active_source_id = Some(id_r.clone());
                            cx.notify();
                        }))
                        .child(src_type_icon(&s.source_type))
                        .when(is_audio, |w| w.child(mini_audio_meter(lvl)))
                        .child(div().flex_1().child(
                            if renaming {
                                Input::new(rename_ent.as_ref().unwrap()).into_any_element()
                            } else {
                                div().child(nm).into_any_element()
                            }
                        ))
                        .when(renaming, |w| w
                            .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center().rounded_sm()
                                .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                .child(Icon::new(IconName::Check).text_color(rgb(BG_SUCCESS)).size(px(14.0)))
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.commit_rename(cx))))
                            .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center().rounded_sm()
                                .cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                .child(Icon::new(IconName::Close).text_color(rgb(TEXT_MUTED)).size(px(14.0)))
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.cancel_rename(cx)))))
                        .when(!renaming, |w| w
                            .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                                .rounded_sm().cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                .child(Icon::new(if vis { IconName::Eye } else { IconName::EyeOff }).text_color(rgb(if vis { TEXT_SECONDARY } else { TEXT_MUTED })).size(px(14.0)))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.toggle_vis(&id_v, cx))))
                            .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                                .rounded_sm().cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                .child(Icon::empty().path(if lk { "icons/lock.svg" } else { "icons/unlock.svg" }).text_color(rgb(if lk { ACCENT } else { TEXT_MUTED })).size(px(14.0)))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, cx| a.toggle_lock(&id_l, cx))))
                            .when(is_audio, |w| w.child(
                                div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center().rounded_sm().cursor_pointer().hover(|h| h.bg(rgb(BG_HOVER)))
                                    .child(Icon::new(IconName::Settings).text_color(rgb(TEXT_MUTED)).size(px(14.0)))
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| { let weak = cx.entity().downgrade(); open_audio_props_window(cx, weak, id_g.clone()); }))
                            )))
                        .into_any_element()
                }).collect()
            }))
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

/// 源面板音频行旁的迷你电平条：按峰值 dB 填充，颜色随电平变化（绿→黄→红），常驻感知「在采/采多响」。
fn mini_audio_meter(level: Option<AudioLevel>) -> AnyElement {
    let peak = level.map(|l| l.peak_norm()).unwrap_or(0.0);
    let peak_db = level.map(|l| l.peak_db).unwrap_or(-60.0);
    let col = if peak_db >= 0.0 {
        rgb(BG_DANGER)
    } else if peak_db >= -12.0 {
        rgb(BG_WARNING)
    } else {
        rgb(BG_SUCCESS)
    };
    div().w(px(46.0)).h(px(10.0)).rounded_sm().bg(rgb(BG_ACTIVE)).overflow_hidden().flex().items_center()
        .child(div().h_full().w(relative(peak)).bg(col))
        .into_any_element()
}

fn control_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sl = if app.is_streaming { "⏹ 停止直播" } else { "▶ 开始直播" };
    let rl = if app.is_recording { "⏹ 停止录制" } else { "⏺ 开始录制" };
    let sb = if app.is_streaming { rgb(BG_DANGER) } else { rgb(BG_SUCCESS) };
    let rb = if app.is_recording { rgb(BG_DANGER) } else { rgb(BG_INPUT) };
    div().w(px(app.control_w)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("控制"))
        .child(div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(sb).text_color(rgb(0xffffff)).text_xs().cursor_pointer().child(sl.to_string())
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.toggle_stream(cx))))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(rb).border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_PRIMARY)).text_xs().cursor_pointer().child(rl.to_string())
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, cx| a.toggle_record(cx))))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(rgb(BG_INPUT)).border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_PRIMARY)).text_xs().cursor_pointer().child("📷 截图")))
}

// ════════════ STATUS BAR ════════════
fn status_bar(app: &PcpushApp) -> impl IntoElement {
    let sd = if app.is_streaming { rgb(0xef4444) } else { rgb(0x6b7280) };
    let rd = if app.is_recording { rgb(0xef4444) } else { rgb(0x6b7280) };
    let nd = if app.is_streaming { if app.fps_drop > 5 { rgb(0xf59e0b) } else { rgb(0x22c55e) } } else { rgb(0x6b7280) };
    div().h(px(STATUSBAR_H)).flex().items_center().px(px(6.0)).gap(px(3.0)).flex_shrink_0()
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(sd))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("推流:{}", app.stream_dur)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rd))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("录制:{}", app.record_dur)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("推流{}/{}", app.stream_n, app.total_n)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("CPU:{:.0}%", app.cpu)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("丢帧:{}%", app.fps_drop)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("内存:{:.0}%", app.mem)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("H.264"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("1920×1080"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("60fps"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(nd))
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
