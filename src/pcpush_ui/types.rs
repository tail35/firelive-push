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
    /// 设备索引（对应 CameraInfo.index）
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
            device_index: "0".into(), name: String::new(), width: 640, height: 480,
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
}

impl Default for VideoProps {
    fn default() -> Self {
        Self { path: String::new(), loop_play: true }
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
}

/// 右键菜单状态（手动浮层菜单）
#[derive(Debug, Clone)]
pub struct CtxMenuState {
    pub source_id: String,
    pub x: f32,
    pub y: f32,
}
