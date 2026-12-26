use serde::{Deserialize, Serialize};

/// 聊天消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub msg_type: MessageType,
    pub user: String,
    pub content: String,
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageType {
    Chat,
    Notice,
    Gift,
    Follow,
    Like,
}

/// 预览源配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSourceConfig {
    pub source_id: String,
    pub source_type: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
    pub z_order: i32,
    pub device_index: u32,
}

/// 摄像头格式信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraFormatInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub pixel_format: String,
}

/// 摄像头属性信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraPropertyInfo {
    pub key: String,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub default_value: f64,
}

/// 摄像头设备信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraDeviceInfo {
    pub name: String,
    pub index: i32,
    pub is_available: bool,
}

/// 麦克风设备信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicDeviceInfo {
    pub name: String,
    pub index: i32,
    pub is_default: bool,
}

/// 推流配置（对接 StreamingEngine）
#[derive(Debug, Clone)]
pub struct StreamingConfig {
    pub video_source: VideoSource,
    pub monitor_index: Option<usize>,
    pub camera_index: Option<u32>,
    pub camera_width: u32,
    pub camera_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub fps: u32,
    pub video_bitrate_kbps: u32,
    pub microphone_device: Option<String>,
    pub desktop_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub audio_bitrate_kbps: u32,
    pub rtmp_primary_url: String,
    pub rtmp_backup_url: Option<String>,
}

/// 视频源
#[derive(Debug, Clone, PartialEq)]
pub enum VideoSource {
    Camera,
    Screen,
}

/// 推流统计
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamStats {
    pub video_fps: f64,
    pub video_kbps: f64,
    pub audio_kbps: f64,
    pub dropped_frames: u64,
    pub elapsed_secs: u64,
}

/// 场景 (gpui 有同名结构体，别名避免歧义)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PcpushScene {
    pub id: String,
    pub name: String,
    pub sources: Vec<PcpushSource>,
}

/// 单个源
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PcpushSource {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub source_type: SourceType,
    pub visible: bool,
    pub locked: bool,
    pub x: f32,
    pub y: f32,
    pub width: u32,
    pub height: u32,
    pub config: serde_json::Value,
}

/// 画面/变换公共属性（位置 x/y 不在此处，统一存 PcpushSource.x/y）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// 缩放百分比，默认 100
    pub scale: f32,
    /// 旋转角度，默认 0
    pub rotate: f32,
    /// 对齐九宫格 0..8，默认 4（居中）
    pub align: u8,
    /// 不透明度百分比，默认 100
    pub opacity: f32,
    pub crop_left: u32,
    pub crop_right: u32,
    pub crop_top: u32,
    pub crop_bottom: u32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            scale: 100.0, rotate: 0.0, align: 4,
            opacity: 100.0, crop_left: 0, crop_right: 0, crop_top: 0, crop_bottom: 0,
        }
    }
}

/// 摄像头源属性（对接 nokhwa 真实后端）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraProps {
    /// 设备 key（对应 CameraInfo.index）：`mf:<index>` / `ds:<moniker path>`；
    /// 旧配置里的纯数字会在读取时归一化为 `mf:<index>`。
    pub device_index: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub pixel_format: String,
    pub transform: Transform,
    /// 硬件控制项（亮度/对比度/…），name 取 nokhwa KnownCameraControl
    pub controls: Vec<CameraControlValue>,
    pub flip_h: bool,
    pub flip_v: bool,
    pub deinterlace: bool,
    /// 色彩范围：partial / full
    pub color_range: String,
    pub capture_mic: bool,
    /// 音量百分比 0..100
    pub volume: f32,
}

impl Default for CameraProps {
    fn default() -> Self {
        Self {
            device_index: "mf:0".into(), name: String::new(), width: 640, height: 480,
            fps: 30, pixel_format: "NV12".into(), transform: Transform::default(),
            controls: vec![], flip_h: false, flip_v: false, deinterlace: false,
            color_range: "partial".into(), capture_mic: false, volume: 100.0,
        }
    }
}

/// 摄像头单个硬件控制项
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CameraControlValue {
    pub name: String,
    pub value: f64,
}

/// 图片源属性
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageProps {
    pub path: String,
    pub transform: Transform,
    /// 适配方式：fit / fill / stretch / original
    pub fit: String,
    /// 圆角 px
    pub radius: u32,
    pub border_w: u32,
    pub border_color: String,
    /// 混合模式：normal / overlay / screen
    pub blend: String,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for ImageProps {
    fn default() -> Self {
        Self {
            path: String::new(), transform: Transform::default(), fit: "fit".into(),
            radius: 0, border_w: 0, border_color: "#000000".into(),
            blend: "normal".into(), flip_h: false, flip_v: false,
        }
    }
}

/// 本地视频源属性：文件路径 + 循环播放（随 scenes.json 的 source.config 持久化）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoProps {
    pub path: String,
    pub loop_play: bool,
    /// 媒体源音轨在混音器中的音量（0..100，仅带音轨视频生效）
    pub volume: f32,
    /// 媒体源音轨是否静音
    pub muted: bool,
}

impl Default for VideoProps {
    fn default() -> Self {
        Self { path: String::new(), loop_play: true, volume: 100.0, muted: false }
    }
}

/// 文本源属性（价格牌 / 优惠贴片 / 课程标题），GDI 渲染为 BGRA 帧进合成图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TextProps {
    /// 支持换行
    pub text: String,
    pub font_family: String,
    /// 像素字号
    pub font_size: u32,
    /// #RRGGBB 或 #RRGGBBAA
    pub color: String,
    /// #RRGGBB 或 #RRGGBBAA；全透明时渲染为深色卡片（合成器为不透明覆盖语义）
    pub bg_color: String,
    pub bold: bool,
    /// left / center / right
    pub align: String,
    pub transform: Transform,
}

impl Default for TextProps {
    fn default() -> Self {
        Self {
            text: "限时优惠 ¥99".into(),
            font_family: "Microsoft YaHei".into(),
            font_size: 40,
            color: "#FFFFFF".into(),
            bg_color: "#00000000".into(),
            bold: true,
            align: "center".into(),
            transform: Transform::default(),
        }
    }
}

/// 窗口采集源属性（按窗口标题选中单个顶层窗口，避免暴露整个桌面）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowProps {
    pub title: String,
    pub capture_cursor: bool,
    pub fps: u32,
}

impl Default for WindowProps {
    fn default() -> Self {
        Self { title: String::new(), capture_cursor: false, fps: 30 }
    }
}

/// 屏幕采集源属性（捕获模式 / 区域 / 光标 / 帧率）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenProps {
    /// 捕获模式：全屏 / 自定义区域
    pub capture_mode: String,
    /// 选择的显示器索引（多屏电脑用，0 基；对应 System::EnumDisplayMonitors 顺序）
    pub screen_index: usize,
    /// 自定义区域（虚拟坐标，对应预览坐标系 1920×1080）
    pub region_x: u32,
    pub region_y: u32,
    pub region_w: u32,
    pub region_h: u32,
    /// 是否包含鼠标光标
    pub capture_cursor: bool,
    /// 帧率
    pub fps: u32,
    pub transform: Transform,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for ScreenProps {
    fn default() -> Self {
        Self {
            capture_mode: "全屏".into(),
            screen_index: 0,
            region_x: 0, region_y: 0, region_w: 1920, region_h: 1080,
            capture_cursor: true,
            fps: 30,
            transform: Transform::default(),
            flip_h: false, flip_v: false,
        }
    }
}

/// 音频源属性（麦克风 / 系统声音共用）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioProps {
    /// 设备名，空字符串表示「系统默认设备」
    pub device: String,
    /// 音量百分比 0..100
    pub volume: f32,
    /// 是否开启降噪
    pub denoise: bool,
    /// 是否静音（源面板加的音频源在混音器里的静音态）
    pub muted: bool,
}

impl Default for AudioProps {
    fn default() -> Self {
        Self {
            device: String::new(),
            volume: 50.0,
            denoise: true,
            muted: false,
        }
    }
}

/// 全局混音器通道：麦克风 / 系统声音常驻，切换场景不中断采集。
/// 与源面板加的音频源（PcpushSource）一起在底部混音器渲染为通道条。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioChannel {
    pub id: String,
    pub name: String,
    /// 仅 Mic / SystemAudio 两种
    #[serde(rename = "type")]
    pub source_type: SourceType,
    /// 设备名，空=系统默认
    pub device: String,
    /// 音量百分比 0..100
    pub volume: f32,
    /// 静音开关
    pub muted: bool,
}

/// 源类型
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    Camera,
    Audio,
    Video,
    Image,
    Text,
    Browser,
    Window,
    Screen,
    /// 麦克风（音频输入）
    Mic,
    /// 系统声音（音频输出）
    SystemAudio,
    /// 游戏采集
    Game,
    /// 色源（纯色背景）
    Color,
    /// 嵌套场景
    Scene,
    /// AI 数字人
    AiAvatar,
}

impl SourceType {
    /// 「添加源」菜单提供的 6 个画面源（教育 / 电商 / 带货定位）。
    pub fn is_menu_supported(self) -> bool {
        matches!(self, Self::Camera | Self::Screen | Self::Window | Self::Video | Self::Image | Self::Text)
    }

    /// 历史 scenes.json 中残留的已下线类型：保留反序列化数据，不提供新建入口，
    /// 源面板显示「已下线」灰色提示并允许删除。
    pub fn is_retired(self) -> bool {
        !self.is_menu_supported()
    }
}

/// 直播间
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveRoom {
    pub id: i64,
    pub room_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub description: Option<String>,
    pub status: String,
    pub live_type: String,
    pub is_chat_enabled: bool,
    pub player_url: String,
}

/// 当前选中的直播间（仅携带渲染与拉流所需的 id/name）
#[derive(Debug, Clone, Default)]
pub struct ActiveRoom {
    pub id: i64,
    pub name: String,
}

/// 直播间 URL 信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveRoomUrls {
    pub room_id: String,
    pub env: String,
    pub push_urls: PushUrls,
    pub play_urls: PlayUrls,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PushUrls(pub Vec<PushUrlEntry>);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PushUrlEntry {
    pub provider: String,
    pub url: String,
    /// 是否为用户本地自定义地址（与登录态解耦）。旧 JSON 缺少该字段时反序列化为 false。
    #[serde(default)]
    pub is_custom: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayUrls(pub Vec<PlayUrlEntry>);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayUrlEntry {
    pub provider: String,
    pub flv: String,
    pub hls: String,
    pub rtmp: String,
    pub webrtc: String,
}

// ── 预览拖动 / 缩放手柄 / 右键菜单（UI7）──

/// 缩放手柄方位
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResizeHandle {
    TL, TR, BL, BR, T, B, L, R,
}

impl ResizeHandle {
    /// 四角手柄（对角锚点固定；四边手柄为对边锚点固定 + 另一轴居中）。
    pub fn is_corner(self) -> bool {
        matches!(self, ResizeHandle::TL | ResizeHandle::TR | ResizeHandle::BL | ResizeHandle::BR)
    }
}

/// 等比缩放最小边长（虚拟坐标），与 `PcpushApp::update_source_rect` 的 `max(32.0)` 对齐。
pub const RESIZE_MIN_SIZE: f32 = 32.0;

/// 把 (w, h) 校正到满足 `w/h == aspect` 且两边都不小于 `RESIZE_MIN_SIZE`。
fn fit_aspect(mut w: f32, aspect: f32) -> (f32, f32) {
    let mut h = w / aspect;
    if h < RESIZE_MIN_SIZE {
        h = RESIZE_MIN_SIZE;
        w = h * aspect;
    }
    (w.max(RESIZE_MIN_SIZE), h)
}

/// 计算拖拽缩放后的源矩形（纯函数，无 GPUI 依赖，便于单元测试）。
///
/// - `handle`: 被拖的手柄
/// - `aspect`: 锁定的宽高比 `w/h`；<=0.001 时回退为起始矩形比例，再回退 16:9
/// - `orig`: 拖拽起始矩形 `(x, y, w, h)`，1920×1080 虚拟坐标
/// - `dx`, `dy`: 鼠标位移（虚拟坐标，调用方已按 scale 换算）
/// - `lock`: true=等比（UI 默认，四角 + 四边手柄全部等比）；false=自由拉伸（按住 Shift 临时解锁）
///
/// 返回 `(nx, ny, nw, nh)`。等比时严格保证 `nw/nh == aspect`，且对角/对边锚点不漂移。
/// 四角手柄：对角锚点固定；四边手柄：对边锚点固定，另一轴以中心为锚点。
pub fn compute_resize_rect(
    handle: ResizeHandle,
    aspect: f32,
    orig: (f32, f32, f32, f32),
    dx: f32,
    dy: f32,
    lock: bool,
) -> (f32, f32, f32, f32) {
    let (ox, oy, ow, oh) = orig;
    let right = matches!(handle, ResizeHandle::R | ResizeHandle::TR | ResizeHandle::BR);
    let left = matches!(handle, ResizeHandle::L | ResizeHandle::TL | ResizeHandle::BL);
    let bottom = matches!(handle, ResizeHandle::B | ResizeHandle::BL | ResizeHandle::BR);
    let top = matches!(handle, ResizeHandle::T | ResizeHandle::TL | ResizeHandle::TR);

    // 自由拉伸：完全保持改造前的行为（含 min clamp），不改变任何用户预期。
    if !lock {
        let (mut nx, mut ny, mut nw, mut nh) = (ox, oy, ow, oh);
        if right { nw = ow + dx; }
        if left { nx = ox + dx; nw = ow - dx; }
        if bottom { nh = oh + dy; }
        if top { ny = oy + dy; nh = oh - dy; }
        return (nx, ny, nw.max(RESIZE_MIN_SIZE), nh.max(RESIZE_MIN_SIZE));
    }

    let aspect = if aspect > 0.001 { aspect } else { ow / oh.max(1.0) };
    let aspect = if aspect > 0.001 { aspect } else { 16.0 / 9.0 };

    if handle.is_corner() {
        // 对角锚点固定：取相对变化更大的轴作为主导，避免只沿一个方向拖时缩不动。
        let want_w = (ow + if right { dx } else { -dx }).max(RESIZE_MIN_SIZE);
        let want_h = (oh + if bottom { dy } else { -dy }).max(RESIZE_MIN_SIZE);
        let sx = want_w / ow.max(1.0);
        let sy = want_h / oh.max(1.0);
        let scale = if (sx - 1.0).abs() >= (sy - 1.0).abs() { sx } else { sy };
        let (nw, nh) = fit_aspect(ow * scale, aspect);
        let nx = if right { ox } else { ox + ow - nw };
        let ny = if bottom { oy } else { oy + oh - nh };
        (nx, ny, nw, nh)
    } else if left || right {
        // 左右手柄等比：改宽，高按 aspect 推导，垂直中心不动。
        let want_w = (ow + if right { dx } else { -dx }).max(RESIZE_MIN_SIZE);
        let (nw, nh) = fit_aspect(want_w, aspect);
        let nx = if right { ox } else { ox + ow - nw };
        let ny = oy + (oh - nh) / 2.0;
        (nx, ny, nw, nh)
    } else {
        // 上下手柄等比：改高，宽按 aspect 推导，水平中心不动。
        let want_h = (oh + if bottom { dy } else { -dy }).max(RESIZE_MIN_SIZE);
        let (nw, nh) = fit_aspect(want_h * aspect, aspect);
        let nx = ox + (ow - nw) / 2.0;
        let ny = if bottom { oy } else { oy + oh - nh };
        (nx, ny, nw, nh)
    }
}

/// 拖拽模式
#[derive(Debug, Clone, Copy)]
pub enum DragMode {
    Move,
    Resize(ResizeHandle),
}

/// 拖拽进行中状态（on_mouse_down 初始化，on_mouse_move 读取，on_mouse_up 清除）
#[derive(Debug, Clone)]
pub struct DragState {
    pub source_id: String,
    pub mode: DragMode,
    /// 拖拽起始鼠标【窗口像素】坐标
    pub start_mx: f32,
    pub start_my: f32,
    /// 拖拽起始源矩形（虚拟坐标）
    pub orig_x: f32,
    pub orig_y: f32,
    pub orig_w: f32,
    pub orig_h: f32,
    /// 等比缩放锁定的宽高比 (w/h)，拖拽开始时一次性算好，整段拖拽保持不变。
    /// 优先取视频源真实帧比例，Image/Color 等回退到起始矩形比例。Move 模式忽略此字段。
    pub aspect: f32,
}

/// 右键菜单状态（手动浮层菜单）
#[derive(Debug, Clone)]
pub struct CtxMenuState {
    pub source_id: String,
    pub x: f32,
    pub y: f32,
    /// 已下线源：右键菜单不显示「设置」（避免 render 期间再读 PcpushApp 触发 GPUI 借用 panic）
    pub retired: bool,
}

// ════════════ 等比缩放单元测试 + 人工模拟拖拽测试 ════════════
#[cfg(test)]
mod resize_aspect_tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool { (a - b).abs() < 0.01 }

    /// 通用断言：宽高比锁定 + 两边不小于最小尺寸
    fn assert_aspect(rect: (f32, f32, f32, f32), aspect: f32) {
        let (_, _, w, h) = rect;
        assert!(w >= RESIZE_MIN_SIZE - 0.01, "w={} < min", w);
        assert!(h >= RESIZE_MIN_SIZE - 0.01, "h={} < min", h);
        assert!(close(w / h, aspect), "w/h={} != aspect={}", w / h, aspect);
    }

    // ── 自动化测试：四角手柄等比 + 对角锚点固定 ──
    #[test]
    fn corner_br_locks_aspect_and_anchors_top_left() {
        let orig = (100.0, 100.0, 320.0, 180.0); // 16:9
        let a = 16.0 / 9.0;
        // 只向右拖 180（水平位移主导）→ 等比放大，左上角不动
        let r = compute_resize_rect(ResizeHandle::BR, a, orig, 180.0, 0.0, true);
        assert_aspect(r, a);
        assert!(close(r.0, 100.0) && close(r.1, 100.0), "BR 锚点应固定在左上: {:?}", r);
        assert!(r.2 > 320.0, "应变宽: {:?}", r);

        // 只向下拖 90（垂直位移主导）→ 等比放大，左上角不动
        let r2 = compute_resize_rect(ResizeHandle::BR, a, orig, 0.0, 90.0, true);
        assert_aspect(r2, a);
        assert!(close(r2.0, 100.0) && close(r2.1, 100.0), "BR 锚点应固定在左上: {:?}", r2);
        assert!(r2.3 > 180.0, "应变高: {:?}", r2);
    }

    #[test]
    fn corner_tl_locks_aspect_and_anchors_bottom_right() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        let a = 16.0 / 9.0;
        let r = compute_resize_rect(ResizeHandle::TL, a, orig, -160.0, 0.0, true);
        assert_aspect(r, a);
        // 右下角固定：x+w == 420, y+h == 280
        assert!(close(r.0 + r.2, 420.0), "TL 右下锚点 x 漂移: {:?}", r);
        assert!(close(r.1 + r.3, 280.0), "TL 右下锚点 y 漂移: {:?}", r);
    }

    #[test]
    fn corner_tr_bl_anchors_opposite_corner() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        let a = 16.0 / 9.0;
        // TR：左下角固定 (x, y+h)
        let r = compute_resize_rect(ResizeHandle::TR, a, orig, 160.0, 0.0, true);
        assert_aspect(r, a);
        assert!(close(r.0, 100.0) && close(r.1 + r.3, 280.0), "TR 锚点漂移: {:?}", r);
        // BL：右上角固定 (x+w, y)
        let r = compute_resize_rect(ResizeHandle::BL, a, orig, 0.0, 90.0, true);
        assert_aspect(r, a);
        assert!(close(r.0 + r.2, 420.0) && close(r.1, 100.0), "BL 锚点漂移: {:?}", r);
    }

    // ── 自动化测试：四边手柄默认等比（对边固定 + 另一轴居中）──
    #[test]
    fn edge_r_locks_aspect_and_keeps_vertical_center() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        let a = 16.0 / 9.0;
        let r = compute_resize_rect(ResizeHandle::R, a, orig, 180.0, 0.0, true);
        assert_aspect(r, a);
        assert!(close(r.1 + r.3 / 2.0, 190.0), "R 垂直中心应不变: {:?}", r);
        assert!(close(r.0, 100.0), "R 左边应固定: {:?}", r);
    }

    #[test]
    fn edge_t_locks_aspect_and_keeps_horizontal_center() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        let a = 16.0 / 9.0;
        let r = compute_resize_rect(ResizeHandle::T, a, orig, 0.0, -90.0, true);
        assert_aspect(r, a);
        assert!(close(r.0 + r.2 / 2.0, 260.0), "T 水平中心应不变: {:?}", r);
        // 上边 y 应变小（向上扩）
        assert!(r.1 < 100.0, "T 应向上扩: {:?}", r);
    }

    // ── 自动化测试：自由拉伸回归（lock=false 保持旧行为）──
    #[test]
    fn free_resize_keeps_legacy_behavior() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        let a = 16.0 / 9.0;
        let r = compute_resize_rect(ResizeHandle::BR, a, orig, 100.0, 50.0, false);
        assert!(close(r.2, 420.0) && close(r.3, 230.0), "自由拉伸应各轴独立: {:?}", r);
        // 自由模式不要求比例
        assert!(!close(r.2 / r.3, a));
    }

    // ── 自动化测试：全部 8 个手柄默认等比 + 锚点不漂移 ──
    #[test]
    fn all_eight_handles_lock_aspect_by_default() {
        let a = 16.0 / 9.0;
        let orig = (400.0, 200.0, 640.0, 360.0); // 右下锚点 (1040, 560)，中心 (720, 380)
        let cases: [(ResizeHandle, f32, f32); 8] = [
            (ResizeHandle::TL, -100.0, -56.25),
            (ResizeHandle::TR,  100.0, -56.25),
            (ResizeHandle::BL, -100.0,  56.25),
            (ResizeHandle::BR,  100.0,  56.25),
            (ResizeHandle::L,  -100.0,   0.0),
            (ResizeHandle::R,   100.0,   0.0),
            (ResizeHandle::T,     0.0, -56.25),
            (ResizeHandle::B,     0.0,  56.25),
        ];
        for (h, dx, dy) in cases {
            let r = compute_resize_rect(h, a, orig, dx, dy, true);
            assert_aspect(r, a);
            assert!(r.2 > orig.2 - 0.01 && r.3 > orig.3 - 0.01, "{:?} 应放大: {:?}", h, r);
            match h {
                ResizeHandle::TL => assert!(close(r.0 + r.2, 1040.0) && close(r.1 + r.3, 560.0), "{:?} 对角锚点漂移: {:?}", h, r),
                ResizeHandle::TR => assert!(close(r.0, 400.0) && close(r.1 + r.3, 560.0), "{:?} 对角锚点漂移: {:?}", h, r),
                ResizeHandle::BL => assert!(close(r.0 + r.2, 1040.0) && close(r.1, 200.0), "{:?} 对角锚点漂移: {:?}", h, r),
                ResizeHandle::BR => assert!(close(r.0, 400.0) && close(r.1, 200.0), "{:?} 对角锚点漂移: {:?}", h, r),
                ResizeHandle::L => assert!(close(r.0 + r.2, 1040.0) && close(r.1 + r.3 / 2.0, 380.0), "{:?} 对边/中心锚点漂移: {:?}", h, r),
                ResizeHandle::R => assert!(close(r.0, 400.0) && close(r.1 + r.3 / 2.0, 380.0), "{:?} 对边/中心锚点漂移: {:?}", h, r),
                ResizeHandle::T => assert!(close(r.1 + r.3, 560.0) && close(r.0 + r.2 / 2.0, 720.0), "{:?} 对边/中心锚点漂移: {:?}", h, r),
                ResizeHandle::B => assert!(close(r.1, 200.0) && close(r.0 + r.2 / 2.0, 720.0), "{:?} 对边/中心锚点漂移: {:?}", h, r),
            }
        }
    }

    // ── 自动化测试：边手柄等比缩小 ──
    #[test]
    fn edge_handles_shrink_with_aspect_locked() {
        let a = 16.0 / 9.0;
        let orig = (400.0, 200.0, 640.0, 360.0);
        // R 向左拖 → 等比缩小，左边固定、垂直中心不变
        let r = compute_resize_rect(ResizeHandle::R, a, orig, -300.0, 0.0, true);
        assert_aspect(r, a);
        assert!(r.2 < orig.2, "R 缩小失败: {:?}", r);
        assert!(close(r.0, 400.0) && close(r.1 + r.3 / 2.0, 380.0), "R 锚点漂移: {:?}", r);
        // B 向上拖 → 等比缩小，上边固定、水平中心不变
        let r2 = compute_resize_rect(ResizeHandle::B, a, orig, 0.0, -180.0, true);
        assert_aspect(r2, a);
        assert!(r2.3 < orig.3, "B 缩小失败: {:?}", r2);
        assert!(close(r2.1, 200.0) && close(r2.0 + r2.2 / 2.0, 720.0), "B 锚点漂移: {:?}", r2);
    }

    // ── 自动化测试：按住 Shift 时任意手柄都临时自由拉伸 ──
    #[test]
    fn shift_unlocks_any_handle_to_free_resize() {
        let a = 16.0 / 9.0;
        let orig = (100.0, 100.0, 320.0, 180.0);
        // 边手柄 Shift 自由：只改宽，高不动
        let r = compute_resize_rect(ResizeHandle::R, a, orig, 100.0, 50.0, false);
        assert!(close(r.2, 420.0) && close(r.3, 180.0), "Shift 边手柄应自由: {:?}", r);
        // 角手柄 Shift 自由：宽高各轴独立
        let r2 = compute_resize_rect(ResizeHandle::BR, a, orig, 100.0, 50.0, false);
        assert!(close(r2.2, 420.0) && close(r2.3, 230.0), "Shift 角手柄应自由: {:?}", r2);
    }

    // ── 自动化测试：最小尺寸 + 比例回退 ──
    #[test]
    fn min_size_clamp_never_breaks_aspect() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        let a = 16.0 / 9.0;
        // 极端缩小
        let r = compute_resize_rect(ResizeHandle::BR, a, orig, -10000.0, -10000.0, true);
        assert_aspect(r, a);
        // 极端放大
        let r2 = compute_resize_rect(ResizeHandle::TL, a, orig, 10000.0, 10000.0, true);
        assert_aspect(r2, a);
    }

    #[test]
    fn aspect_falls_back_to_orig_ratio_then_16_9() {
        let orig = (100.0, 100.0, 320.0, 180.0);
        // aspect 非法 → 回退到 orig 比例 16:9
        let r = compute_resize_rect(ResizeHandle::BR, 0.0, orig, 100.0, 100.0, true);
        assert_aspect(r, 320.0 / 180.0);
        // orig 也拿不到合法比例（w=0）→ 回退 16:9
        let bad = (0.0, 0.0, 0.0, 180.0);
        let r2 = compute_resize_rect(ResizeHandle::BR, 0.0, bad, 100.0, 100.0, true);
        assert_aspect(r2, 16.0 / 9.0);
    }

    // ── 存储取整后比例仍在容差内（对应 update_source_rect 的 round() as u32）──
    #[test]
    fn rounded_u32_storage_keeps_aspect_within_tolerance() {
        let a = 16.0 / 9.0;
        let orig = (400.0, 200.0, 640.0, 360.0);
        for &(dx, dy) in &[(317.0, 0.0), (0.0, 179.0), (-283.0, 0.0), (123.0, 70.0)] {
            let r = compute_resize_rect(ResizeHandle::BR, a, orig, dx, dy, true);
            let w = r.2.round() as u32;
            let h = r.3.round() as u32;
            let rounded = w as f32 / h as f32;
            assert!((rounded - a).abs() < 0.02, "取整后比例偏差过大: {}x{} = {}", w, h, rounded);
        }
    }

    // ── 人工模拟测试：模拟真实鼠标逐帧拖拽 BR 手柄 ──
    // 场景：源 640×360 @ (400,200)，用户从手柄按下后逐帧移动鼠标向右下，
    // 每帧只给出增量位移（相对拖拽起点），验证整段拖拽中比例恒定、锚点不漂移、单调放大。
    #[test]
    fn simulated_drag_br_monotonic_and_aspect_stable() {
        let a = 16.0 / 9.0;
        let orig = (400.0, 200.0, 640.0, 360.0);
        let mut last_w = orig.2;
        // 模拟鼠标路径（相对起点的累计位移）：先右下放大，再略回收
        let path: [(f32, f32); 8] = [
            (20.0, 5.0), (60.0, 20.0), (120.0, 50.0), (200.0, 90.0),
            (280.0, 140.0), (350.0, 190.0), (300.0, 170.0), (260.0, 150.0),
        ];
        for &(dx, dy) in &path {
            let r = compute_resize_rect(ResizeHandle::BR, a, orig, dx, dy, true);
            assert_aspect(r, a);
            assert!(close(r.0, 400.0) && close(r.1, 200.0), "BR 锚点漂移: {:?}", r);
            assert!(r.2 >= RESIZE_MIN_SIZE, "宽异常: {:?}", r);
        }
        // 放大段单调性
        let big = compute_resize_rect(ResizeHandle::BR, a, orig, 350.0, 190.0, true);
        assert!(big.2 > last_w);
        last_w = big.2;
        let back = compute_resize_rect(ResizeHandle::BR, a, orig, 260.0, 150.0, true);
        assert!(back.2 < last_w && back.2 > orig.2, "回收后应仍大于原尺寸且小于峰值");
    }

    // ── 人工模拟测试：只沿单轴拖（最容易暴露"缩不动"的 bug）──
    #[test]
    fn simulated_drag_single_axis_shrink_works() {
        let a = 16.0 / 9.0;
        let orig = (400.0, 200.0, 640.0, 360.0);
        // 只水平向左拖，缩到很小：应真实缩小而非卡住
        let r = compute_resize_rect(ResizeHandle::BR, a, orig, -500.0, 0.0, true);
        assert_aspect(r, a);
        assert!(r.2 < orig.2, "单轴缩小失败: {:?}", r);
        // 只垂直向下拖（TL 手柄向下 = 缩小），同样缩小
        let r2 = compute_resize_rect(ResizeHandle::TL, a, orig, 0.0, 300.0, true);
        assert_aspect(r2, a);
        assert!(r2.3 < orig.3, "单轴缩小失败: {:?}", r2);
    }
}
