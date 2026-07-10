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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PushUrls(pub Vec<PushUrlEntry>);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushUrlEntry {
    pub provider: String,
    pub url: String,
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
