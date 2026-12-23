// streaming: capture + encoder + pusher + D3D11 preview

pub mod error;
pub mod traits;
pub mod capture;
/// 实时音频电平监控（源面板迷你条 + 设置弹窗全量程电平表的数据源；仅采集不编码）
pub mod audio_level;
#[cfg(feature = "live")]
pub mod encoder;
#[cfg(feature = "live")]
pub mod probe;
#[cfg(feature = "live")]
pub mod pusher;
#[cfg(feature = "live")]
pub mod video_file;
#[cfg(target_os = "windows")]
pub mod desktop_audio;
#[cfg(target_os = "windows")]
pub mod dshow;
pub mod image_source;
pub mod text_source;
/// 混音总线：多路原始 PCM 求和成一条总线（各源增益 + 主音量）。
pub mod mixer;
#[cfg(feature = "live")]
pub mod preview;
#[cfg(feature = "live")]
pub mod recorder;
#[cfg(feature = "live")]
pub mod recorder_engine;

pub use error::StreamingError;

#[cfg(feature = "live")]
use std::path::PathBuf;

#[cfg(feature = "live")]
use crate::streaming::traits::AudioGrabber;
#[cfg(feature = "live")]
use crate::streaming::mixer::{AudioGainState, MixerBus};
#[cfg(feature = "live")]
use ffmpeg_next as ffmpeg;
#[cfg(feature = "live")]
use ffmpeg::codec;
#[cfg(feature = "live")]
use capture::MicCapture;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

/// Frame from capture source (BGRA format)
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub timestamp_ms: u64,
}

/// Encoded output packet
#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
    pub timestamp_ms: u64,
    pub kind: PacketKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PacketKind {
    Video,
    Audio,
}

/// 共享合成画布（OBS 式单次采集 + 单次合成的核心载体）。
///
/// 全进程只有一份：Compositor 每合成一帧写入 `bgra` 并自增 `version`；
/// 预览（PreviewCanvasView）与推流引擎（StreamingEngine）都从它读取同一张图——
/// 预览显示的是这张图、编码推流的也是这张图（所见即所推），且摄像头/屏幕只被
/// 采集一次（采集在 UI 侧 CamPreview/ScreenPreview 完成，绝不在引擎里二次开设备）。
///
/// 该结构仅依赖 std，无 ffmpeg/D3D 依赖，故不门控 feature，UI 与引擎均可安全引用。
pub struct LiveCanvas {
    bgra: Mutex<Option<Arc<Vec<u8>>>>,
    width: Mutex<u32>,
    height: Mutex<u32>,
    version: AtomicU64,
}

impl LiveCanvas {
    pub fn new(w: u32, h: u32) -> Arc<Self> {
        Arc::new(Self {
            bgra: Mutex::new(None),
            width: Mutex::new(w),
            height: Mutex::new(h),
            version: AtomicU64::new(0),
        })
    }

    /// Compositor 写入最新一帧（BGRA，固定推流分辨率）。调用方已持有 Arc，入参直接吃 Arc，
    /// 省去每次 publish 时 `Arc::new(Vec)` 的 ~8MB 分配；静态画面复用同一 Arc 仅克隆引用（O(1)）。
    pub fn publish(&self, bgra: Arc<Vec<u8>>, w: u32, h: u32) {
        if let Ok(mut g) = self.bgra.lock() {
            *g = Some(bgra);
        }
        if let Ok(mut g) = self.width.lock() {
            *g = w;
        }
        if let Ok(mut g) = self.height.lock() {
            *g = h;
        }
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// 读取最新一帧。返回 (BGRA 字节, 宽, 高)。无帧时返回 None。
    pub fn latest(&self) -> Option<(Arc<Vec<u8>>, u32, u32)> {
        let b = self.bgra.lock().ok()?.clone()?;
        let w = *self.width.lock().ok()?;
        let h = *self.height.lock().ok()?;
        Some((b, w, h))
    }

    /// 当前版本号（Compositor 每次合成自增）。引擎据此判断是否有新帧。
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }
}

/// 录制参数（随直播引擎启动一次性快照；录制开关由 `flag` 在引擎线程内实时读取）。
///
/// 说明：录制复用直播已转码流，因此录制生命周期绑定在直播会话内——开始直播后才可录制。
#[cfg(feature = "live")]
pub struct RecordingParams {
    /// 录制开关（与主线程 PcpushApp::rec_flag 共享；true=录制中）。
    pub flag: Arc<AtomicBool>,
    /// 录制输出目录（默认系统视频库下的 firepush 子目录）。
    pub out_dir: PathBuf,
    /// 目标封装格式显示名（MP4 / MKV / FLV / TS）。
    pub target_format: String,
    /// 视频编码模式：自定义编码 | 使用直播编码器（由用户在录制设置中显式选择，不再有「自动」自动解析）。
    pub video_enc_mode: String,
    /// 音频编码模式：自定义编码 | 使用直播编码器（与视频编码模式相互独立）。
    pub audio_enc_mode: String,
    /// 自定义编码时的视频编码参数（使用直播编码器时忽略）。
    pub video: VideoEncodingSettings,
    pub video_bitrate_kbps: u32,
    pub audio_encoder: String,
    pub audio_bitrate_kbps: u32,
}

/// Streaming configuration
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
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

    /// 视频编码精细化参数（编码器 / 速率控制 / 关键帧 / preset / profile / tune / x264选项）
    pub video_encoding: VideoEncodingSettings,

    pub microphone_device: Option<String>,
    pub desktop_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub audio_bitrate_kbps: u32,
    /// 音频编码器名称（如 "aac"/"libopus"/"libmp3lame"），由录制/推流设置决定，传给 AudioEncoder::new。
    pub audio_encoder: String,

    pub rtmp_primary_url: String,
    pub rtmp_backup_url: Option<String>,

    /// 自测用：无真实音源时注入合成正弦波，验证「采集→转码→推流」音频整链。
    pub test_tone: bool,
    /// 推流自动重连策略（开播时传入引擎；达到写失败阈值后按此策略重建 RTMP 连接恢复推流）。
    pub reconnect: ReconnectPolicy,
    /// 本地视频源音轨（开播时从视频解码器收集，接入 MixerBus 混流）
    #[cfg(feature = "live")]
    #[serde(default)]
    pub video_audio_sources: Vec<video_file::VideoAudioSource>,
}

/// 推流自动重连策略（设置 → 高级）。
///
/// - enabled：总开关（默认 true，opt-out）。
/// - max_retries：链路判定断开后最多尝试重建 RTMP 连接的次数（建议 1..=10）。
/// - interval_secs：每次重连之间的等待秒数（建议 1..=60）。
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct ReconnectPolicy {
    pub enabled: bool,
    pub max_retries: u32,
    pub interval_secs: u32,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            max_retries: 3,
            interval_secs: 5,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type")]
pub enum VideoSource {
    Camera,
    Screen,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            video_source: VideoSource::Camera,
            monitor_index: None,
            camera_index: None,
            camera_width: 1920,
            camera_height: 1080,
            output_width: 1280,
            output_height: 720,
            fps: 30,
            video_bitrate_kbps: 2500,
            video_encoding: VideoEncodingSettings::default(),
            microphone_device: None,
            desktop_audio: true,
            audio_sample_rate: 44100,
            audio_channels: 2,
            audio_bitrate_kbps: 48,
            audio_encoder: "aac".to_string(),
            rtmp_primary_url: String::new(),
            rtmp_backup_url: None,
            test_tone: false,
            reconnect: ReconnectPolicy::default(),
            #[cfg(feature = "live")]
            video_audio_sources: vec![],
        }
    }
}

/// 推流视频编码参数（视频编码参数页 → VideoEncoder::new）
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct VideoEncodingSettings {
    /// 编码器名（libx264 / libx265 / h264_nvenc / hevc_nvenc / h264_qsv / hevc_qsv /
    /// h264_amf / hevc_amf / h264_mf / h264_videotoolbox ...）
    pub encoder: String,
    /// 速率控制：CBR / ABR / VBR / CRF
    pub rate_control: String,
    /// 关键帧间隔（秒）；0=自动（退化为 fps*2）
    pub keyframe_interval: u32,
    /// 软件编码 CPU 预设（ultrafast→veryslow）；硬件编码器忽略
    pub cpu_preset: String,
    /// profile（baseline / main / high）；仅软编码
    pub profile: String,
    /// tune（film / animation / grain / stillimage / fastdecode / zerolatency）；仅软编码
    pub tune: String,
    /// x264 选项（空格分隔 k=v），如 `bframes=0 tune=zerolatency`
    pub x264_options: String,
}

/// Stream statistics
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StreamStats {
    pub video_fps: f64,
    pub video_kbps: f64,
    pub audio_kbps: f64,
    pub dropped_frames: u64,
    pub elapsed_secs: u64,
    pub primary_connected: bool,
    pub secondary_connected: bool,
}

/// 单路推流的实时遥测（供状态栏按路显示）。
#[derive(Debug, Clone, Default)]
pub struct StreamStat {
    /// 显示名：推流1 / 推流2 …
    pub name: String,
    /// 实时帧率（编码器实际产出）
    pub fps: f64,
    /// 累计丢帧总数
    pub dropped_total: u64,
    /// 丢帧率（%）= 丢帧 / (产出 + 丢帧)
    pub drop_rate: f64,
    /// 该路是否已连接
    pub connected: bool,
}

/// 转码（旁路录制）片段的实时显示信息。
#[derive(Debug, Clone, Default)]
pub struct RecordingStat {
    pub bitrate_kbps: u32,
    pub format: String,
}

/// 引擎实时快照：状态栏每 1Hz 从 UI 侧读取它来渲染。
#[derive(Debug, Clone, Default)]
pub struct StreamSnapshot {
    /// 每路推流（主 + 备）
    pub streams: Vec<StreamStat>,
    /// 转码片段（仅录制激活时 Some）
    pub recording: Option<RecordingStat>,
    /// 实际生效的视频编码器名（如 libx264）
    pub encoder: String,
}

/// 推流引擎实时状态（供 UI 轮询，避免"按钮变停止直播但实际没推流"的误导）。
#[derive(Clone, Debug, PartialEq)]
pub enum StreamStatus {
    /// 正在初始化 / 连接中
    Connecting,
    /// 已与服务器建立 RTMP 连接（write_header 成功）
    Connected,
    /// 连接/初始化失败（含原因），引擎线程已退出
    Failed(String),
    /// 已正常停止
    Stopped,
    /// 正在自动重连（第 attempt/max 次）；UI 可据此显示「正在重连…」
    Reconnecting(u32, u32),
}

/// 推流计数器（供自测/状态展示断言"是否真的写出了数据"）。
#[derive(Default)]
pub struct StreamCounters {
    pub video: AtomicU64,
    pub audio: AtomicU64,
    pub errors: AtomicU64,
}

/// 推流写包错误限速打印：前 5 次全打印，之后每 300 次打印一次，避免刷屏。
fn log_push_err(count: &mut u32, msg: &str) {
    *count += 1;
    if *count <= 5 || *count % 300 == 0 {
        log::error!("[RTMP] {} (累计第{}次)", msg, *count);
    }
}

/// Streaming engine (background thread)
pub struct StreamingEngine {
    pub running: Arc<AtomicBool>,
    /// 实时连接状态（UI 轮询）
    pub status: Arc<Mutex<StreamStatus>>,
    /// 推流计数（自测/状态展示用）
    pub counters: Arc<StreamCounters>,
    /// 实时遥测快照（状态栏读取）
    pub stats: Arc<Mutex<StreamSnapshot>>,
    _handle: Option<std::thread::JoinHandle<()>>,
}

/// Initialize FFmpeg DLL with search paths
#[cfg(feature = "live")]
pub fn init_ffmpeg() -> Result<(), StreamingError> {
    // try system PATH first
    if ffmpeg_next::init().is_ok() {
        log::info!("[FFmpeg] Initialized (from PATH)");
        return Ok(());
    }

    // search common paths
    let search_paths = [
        "D:\\installgreen\\ffmpeg-8.0-full_build-shared\\bin",
        "C:\\ffmpeg\\bin",
        "C:\\Program Files\\ffmpeg\\bin",
        ".\\ffmpeg\\bin",
        "..\\ffmpeg\\bin",
    ];

    let path_var = std::env::var("PATH").unwrap_or_default();
    for search in &search_paths {
        let full = format!("{}{}{}", search, std::path::MAIN_SEPARATOR, path_var);
        unsafe { std::env::set_var("PATH", &full); }
        if ffmpeg_next::init().is_ok() {
            log::info!("[FFmpeg] Initialized from: {}", search);
            return Ok(());
        }
    }

    // restore PATH
    unsafe { std::env::set_var("PATH", &path_var); }

    // try FFMPEG_DIR env var
    if let Ok(dir) = std::env::var("FFMPEG_DIR") {
        let full = format!("{}{}{}", dir, std::path::MAIN_SEPARATOR, path_var);
        unsafe { std::env::set_var("PATH", &full); }
        if ffmpeg_next::init().is_ok() {
            log::info!("[FFmpeg] Initialized from: FFMPEG_DIR={}", dir);
            return Ok(());
        }
        unsafe { std::env::set_var("PATH", &path_var); }
    }

    Err(StreamingError::Encoder(
        "FFmpeg DLL not found. Put them in ffmpeg/bin or set PATH/FFMPEG_DIR.".to_string(),
    ))
}

/// 尝试一次自动重连：重建主/备 RTMP 连接（不清编码器、不重新采集设备、不重启录制）。
/// 返回 true=重连成功（调用方应清零连续失败计数并继续推流）；
/// false=不允许重连 / 次数用尽 / 用户中途停止（调用方应终止推流）。
#[cfg(feature = "live")]
fn try_reconnect(
    primary: &mut pusher::RtmpPusher,
    secondary: &mut Option<pusher::RtmpPusher>,
    config: &StreamingConfig,
    status: &Arc<Mutex<StreamStatus>>,
    policy: &ReconnectPolicy,
    attempt: &mut u32,
    running: &AtomicBool,
    video_ctx: &codec::Context,
    audio_ctx: &codec::Context,
) -> bool {
    if !policy.enabled {
        return false;
    }
    if *attempt >= policy.max_retries {
        return false;
    }
    *attempt += 1;
    *status.lock().unwrap() = StreamStatus::Reconnecting(*attempt, policy.max_retries);
    log::warn!("[push] 第 {}/{} 次尝试重连", *attempt, policy.max_retries);
    primary.disconnect();
    if let Some(s) = secondary {
        s.disconnect();
    }
    // 等待间隔：用「短睡 + 轮询 running」实现，保证用户点「停止」能立刻中止重连循环。
    let deadline = Instant::now() + Duration::from_secs(policy.interval_secs as u64);
    while Instant::now() < deadline && running.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
    if !running.load(Ordering::Relaxed) {
        return false; // 用户中途停止，放弃重连
    }
    if primary
        .reconnect(&config.rtmp_primary_url, video_ctx, Some(audio_ctx))
        .is_err()
    {
        return false;
    }
    if let Some(s) = secondary {
        let url = config.rtmp_backup_url.as_deref().unwrap_or("");
        let _ = s.reconnect(url, video_ctx, Some(audio_ctx));
    }
    *status.lock().unwrap() = StreamStatus::Connected;
    log::info!("[push] 第 {} 次重连成功，恢复推流", *attempt);
    true
}

#[cfg(feature = "live")]
impl StreamingEngine {
    pub fn start(
        config: StreamingConfig,
        canvas: Arc<LiveCanvas>,
        audio_gain: Arc<Mutex<AudioGainState>>,
        recording: Option<RecordingParams>,
    ) -> Result<Self, StreamingError> {
        init_ffmpeg()?;
        let running = Arc::new(AtomicBool::new(true));
        let status = Arc::new(Mutex::new(StreamStatus::Connecting));
        let counters = Arc::new(StreamCounters::default());
        let stats = Arc::new(Mutex::new(StreamSnapshot::default()));
        let r = running.clone();
        let st = status.clone();
        let ctr = counters.clone();
        let st_snap = stats.clone();

        // 编码器/音源/推流连接在子线程 main_loop 内创建（编码器含 ffmpeg 非 Send 的
        // sws/scaler 原始指针，必须在子线程内出生，不能跨线程 move）。
        let handle = std::thread::spawn(move || {
            Self::main_loop(config, r, canvas, st, ctr, audio_gain, recording, st_snap);
        });

        Ok(Self {
            running,
            status,
            counters,
            stats,
            _handle: Some(handle),
        })
    }

    /// 阻塞等待直到连接成功 / 失败 / 超时。供自测断言"推流是否真的建立"。
    pub fn wait_connected(&self, timeout: Duration) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let s = self.status.lock().unwrap().clone();
            match s {
                StreamStatus::Connected => return Ok(()),
                StreamStatus::Failed(m) => return Err(m),
                _ => {}
            }
            if start.elapsed() > timeout {
                return Err("连接超时（服务器无响应或地址无效）".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn video_packets(&self) -> u64 {
        self.counters.video.load(Ordering::Relaxed)
    }
    pub fn audio_packets(&self) -> u64 {
        self.counters.audio.load(Ordering::Relaxed)
    }
    pub fn push_error_count(&self) -> u64 {
        self.counters.errors.load(Ordering::Relaxed)
    }

    fn main_loop(
        config: StreamingConfig,
        running: Arc<AtomicBool>,
        canvas: Arc<LiveCanvas>,
        status: Arc<Mutex<StreamStatus>>,
        counters: Arc<StreamCounters>,
        audio_gain: Arc<Mutex<AudioGainState>>,
        recording: Option<RecordingParams>,
        stats: Arc<Mutex<StreamSnapshot>>,
    ) {
        *status.lock().unwrap() = StreamStatus::Connecting;
        let start_time = Instant::now();

        // ★ OBS 式：视频不做二次采集。画布 LiveCanvas 由 UI 侧 CamPreview/ScreenPreview
        //   单次采集 + Compositor 合成后写入；引擎只读取这张画布，绝不打开摄像头/屏幕设备。
        //   输入尺寸 = 推流输出尺寸（与 Compositor 输出分辨率一致）。
        let (input_w, input_h) = (config.output_width, config.output_height);
        log::info!(
            "[StreamingEngine] Video source: shared canvas (no device open), {}x{}",
            input_w, input_h
        );
        // ── 录制状态：旁路把已编码包写入 .ts 中间文件，停止时 remux 到目标格式 ──
        // 录制生命周期绑定在直播会话内（复用直播已转码流），故随引擎一起创建。
        let mut recorder: Option<recorder::Recorder> = None;
        let mut rec_video_enc2: Option<encoder::VideoEncoder> = None;
        let mut rec_audio_enc2: Option<encoder::AudioEncoder> = None;
        let mut was_recording = false;

        // init mic
        let mut mic = match MicCapture::new(
            config.microphone_device.as_deref(),
            config.audio_channels,
        ) {
            Ok(m) => Some(m),
            Err(e) => {
                log::warn!("[StreamingEngine] Mic error: {}", e);
                None
            }
        };

        // init desktop audio
        #[cfg(target_os = "windows")]
        let mut desktop_audio = if config.desktop_audio {
            match desktop_audio::DesktopAudioCapture::new(
                config.audio_sample_rate,
                config.audio_channels,
            ) {
                Ok(d) => {
                    log::info!("[StreamingEngine] Desktop audio {}Hz", d.sample_rate());
                    Some(d)
                }
                Err(e) => {
                    log::warn!("[StreamingEngine] Desktop audio error: {}", e);
                    None
                }
            }
        } else {
            None
        };
        #[cfg(not(target_os = "windows"))]
        let mut desktop_audio: Option<()> = None;

        // init video encoder
        let mut video_enc = match encoder::VideoEncoder::new(
            input_w,
            input_h,
            config.output_width,
            config.output_height,
            config.fps,
            config.video_encoding.clone(),
            config.video_bitrate_kbps,
        ) {
            Ok(e) => e,
            Err(e) => {
                log::error!("[StreamingEngine] Video encoder error: {}", e);
                *status.lock().unwrap() = StreamStatus::Failed(e.to_string());
                return;
            }
        };

        // 混音总线：所有源统一重采样/求和到混音率（即设置里的混音采样率）。
        let mut mixer = MixerBus::new(config.audio_sample_rate, config.audio_channels);

        // 自测合成音源：无真实音源且开启 test_tone 时，注入正弦波验证「采集→转码→推流」音频整链。
        // 直接以混音率生成，省去重采样。
        let has_real_audio = mic.is_some()
            || {
                #[cfg(target_os = "windows")]
                {
                    desktop_audio.is_some()
                }
                #[cfg(not(target_os = "windows"))]
                {
                    false
                }
            };
        let mut synth = if config.test_tone && !has_real_audio {
            Some(capture::SyntheticTone::new(
                config.audio_sample_rate,
                config.audio_channels,
            ))
        } else {
            None
        };

        // 本地视频音轨 grabbers（开播时从 config 收集的解码音源）
        let mut video_grabbers: Vec<video_file::VideoAudioGrabber> = config.video_audio_sources.iter()
            .filter_map(video_file::VideoAudioGrabber::new)
            .collect();
        if !video_grabbers.is_empty() {
            log::info!("[StreamingEngine] 本地视频音轨 {} 路接入混流", video_grabbers.len());
        }

        let mut audio_enc = match encoder::AudioEncoder::new(
            &config.audio_encoder,
            config.audio_sample_rate,
            config.audio_channels,
            config.audio_bitrate_kbps,
        ) {
            Ok(e) => e,
            Err(e) => {
                log::error!("[StreamingEngine] Audio encoder error: {}", e);
                *status.lock().unwrap() = StreamStatus::Failed(e.to_string());
                return;
            }
        };

        // 连接主推流地址（ffmpeg muxer：在 write_header 前需要已打开的编码器上下文以拷 codecpar）。
        let mut primary = match pusher::RtmpPusher::connect(
            &config.rtmp_primary_url,
            video_enc.context(),
            Some(audio_enc.context()),
        ) {
            Ok(p) => p,
            Err(e) => {
                log::error!("[StreamingEngine] Primary RTMP connect failed: {}", e);
                *status.lock().unwrap() = StreamStatus::Failed(e.to_string());
                return;
            }
        };
        log::info!("[StreamingEngine] Primary RTMP connected");
        *status.lock().unwrap() = StreamStatus::Connected;

        // 备份地址（可选，失败仅告警不阻断）。
        let mut secondary: Option<pusher::RtmpPusher> = match &config.rtmp_backup_url {
            Some(url) if !url.is_empty() => {
                match pusher::RtmpPusher::connect(
                    url,
                    video_enc.context(),
                    Some(audio_enc.context()),
                ) {
                    Ok(p) => {
                        log::info!("[StreamingEngine] Backup RTMP connected");
                        Some(p)
                    }
                    Err(e) => {
                        log::warn!("[StreamingEngine] Backup RTMP connect failed: {}", e);
                        None
                    }
                }
            }
            _ => None,
        };

        let frame_interval =
            std::time::Duration::from_nanos(1_000_000_000 / config.fps as u64);
        let mut next_frame_time = Instant::now();
        let mut audio_packet_count: u64 = 0;
        let mut video_err_log: u32 = 0;
        let mut audio_err_log: u32 = 0;
        let mut last_stats = Instant::now();
        let mut first_video = true;
        let mut consecutive_write_errors: u32 = 0; // 连续写失败计数：超阈值判定链路断开并主动退出
        let mut reconnect_attempt: u32 = 0; // 自动重连已尝试次数（跨视频/音频分支共享）

        // 实时遥测累计（供状态栏按路显示帧率/丢帧）
        let backup_connected = secondary.is_some();
        let mut window_expected: u64 = 0; // 本窗口内「应推帧槽」数（按 fps 节奏）
        let mut window_encoded: u64 = 0; // 本窗口内实际编码并推送成功的帧数
        let mut encoded_total: u64 = 0; // 累计已编码帧数（算丢帧率分母）
        let mut drop_primary_total: u64 = 0; // 主推流累计丢帧（画布卡顿 + 主写失败）
        let mut drop_secondary_total: u64 = 0; // 备推流累计丢帧
        let mut window_prim_err: u64 = 0; // 本窗口主推流写失败次数
        let mut window_sec_err: u64 = 0; // 本窗口备推流写失败次数

        log::info!(
            "[StreamingEngine] Starting {}x{} -> {}x{} @{}fps",
            input_w,
            input_h,
            config.output_width,
            config.output_height,
            config.fps
        );

        'main: while running.load(Ordering::Relaxed) {
            let now = Instant::now();

            // ── 录制开关边沿检测：上升沿启动录制，下降沿停止并 remux ──
            let rec_on = recording
                .as_ref()
                .map(|r| r.flag.load(Ordering::Relaxed))
                .unwrap_or(false);
            if rec_on && !was_recording {
                if let Some(r) = recording.as_ref() {
                    match start_recording(r, &config, &video_enc, &audio_enc) {
                        Ok((rec, v2, a2)) => {
                            recorder = Some(rec);
                            rec_video_enc2 = v2;
                            rec_audio_enc2 = a2;
                            log::info!(
                                "[Recorder] 录制已启动（视频={} 音频={}）",
                                r.video_enc_mode, r.audio_enc_mode
                            );
                        }
                        Err(e) => log::error!("[Recorder] 启动失败：{}", e),
                    }
                }
            } else if !rec_on && was_recording {
                finalize_recording(&mut recorder, &mut rec_video_enc2, &mut rec_audio_enc2);
            }
            was_recording = rec_on;

            // video: 从共享画布读取（绝不二次采集设备）
            // 每 tick 固定节奏编码「画布最新帧」：不再用版本号门控，避免画布发布时钟与推流时钟
            // 相位漂移导致掉帧（同录制管线已修的 21fps 掉帧根因）。画布发布节奏 = output_fps = config.fps，
            // 同频下每 tick 拿到新帧；相位错位时编码上一帧（重复帧）也好过丢帧，保证 fps 与音视频同步。
            if now >= next_frame_time {
                window_expected += 1;
                if let Some((bgra, w, h)) = canvas.latest() {
                        let frame = VideoFrame {
                            data: (*bgra).clone(),
                            width: w,
                            height: h,
                            timestamp_ms: start_time.elapsed().as_millis() as u64,
                        };
                        match video_enc.encode(&frame) {
                            Ok(packets) => {
                                for pkt in &packets {
                                    let data = &pkt.data;
                                    let ts = pkt.timestamp_ms as u32;
                                    let kf = pkt.is_keyframe;
                                    match primary.push_video(data, ts, kf) {
                                        Ok(()) => {
                                            consecutive_write_errors = 0;
                                            counters.video.fetch_add(1, Ordering::Relaxed);
                                            if first_video {
                                                log::info!("[RTMP] 首个视频包写出成功");
                                                first_video = false;
                                            }
                                        }
                                        Err(e) => {
                                            counters.errors.fetch_add(1, Ordering::Relaxed);
                                            window_prim_err += 1;
                                            log_push_err(&mut video_err_log, &format!("push_video: {}", e));
                                            consecutive_write_errors += 1;
                                            if consecutive_write_errors >= 3 {
                                                if try_reconnect(
                                                    &mut primary, &mut secondary, &config, &status,
                                                    &config.reconnect, &mut reconnect_attempt, &running,
                                                    video_enc.context(), audio_enc.context(),
                                                ) {
                                                    consecutive_write_errors = 0;
                                                    continue 'main;
                                                }
                                                log::error!("[push] 连续写失败超阈值，主动终止推流");
                                                *status.lock().unwrap() = StreamStatus::Failed(
                                                    "连续推流写失败超过阈值，已主动终止推流（链路可能已断开）".into(),
                                                );
                                                running.store(false, Ordering::Relaxed);
                                            }
                                        }
                                    }
                                    if let Some(s) = secondary.as_mut() {
                                        if s.push_video(data, ts, kf).is_err() {
                                            window_sec_err += 1;
                                        }
                                    }
                                }
                                // 录制：旁路写视频包到 .ts（自定义编码模式则对录制专属编码器二次编码）
                                if let Some(rec) = recorder.as_mut() {
                                    let use_live = recording
                                        .as_ref()
                                        .map(|r| r.video_enc_mode == "使用直播编码器")
                                        .unwrap_or(true);
                                    if use_live {
                                        for pkt in &packets {
                                            let _ = rec.write_video(&pkt.data, pkt.timestamp_ms as u32, pkt.is_keyframe);
                                        }
                                    } else if let Some(v2) = rec_video_enc2.as_mut() {
                                        match v2.encode(&frame) {
                                            Ok(rp) => for p in &rp {
                                                let _ = rec.write_video(&p.data, p.timestamp_ms as u32, p.is_keyframe);
                                            },
                                            Err(e) => log::error!("[Recorder] 自定义视频编码失败：{}", e),
                                        }
                                    }
                                }
                                window_encoded += 1;
                            }
                            Err(e) => log::error!("[VideoEncoder] {}", e),
                        }
                    }
                next_frame_time = now + frame_interval;
            }

            // 混音管线：把所有活跃音源（麦克风/系统声音/自测音）求和成一条总线，
            // 再统一编码推送一次（取代「逐源各自编码进同一条流」）。
            if mic.is_some() || desktop_audio.is_some() || synth.is_some() || !video_grabbers.is_empty() {
                let mut srcs: Vec<&mut dyn AudioGrabber> = Vec::new();
                if let Some(m) = mic.as_mut() {
                    srcs.push(m);
                }
                #[cfg(target_os = "windows")]
                if let Some(d) = desktop_audio.as_mut() {
                    srcs.push(d);
                }
                if let Some(s) = synth.as_mut() {
                    srcs.push(s);
                }
                for g in video_grabbers.iter_mut() {
                    srcs.push(g);
                }
                let gs = audio_gain.lock().unwrap();
                if let Some(mixed) = mixer.mix_once(&mut srcs, &gs, audio_enc.frame_samples()) {
                    match audio_enc.encode_raw_aac(&mixed) {
                        Ok(aac_packets) => {
                            for apkt in &aac_packets {
                                match primary.push_audio(&apkt.data, apkt.timestamp_ms as u32) {
                                    Ok(()) => {
                                        consecutive_write_errors = 0;
                                        counters.audio.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Err(e) => {
                                        counters.errors.fetch_add(1, Ordering::Relaxed);
                                        log_push_err(&mut audio_err_log, &format!("push_audio: {}", e));
                                        consecutive_write_errors += 1;
                                        if consecutive_write_errors >= 3 {
                                            if try_reconnect(
                                                &mut primary, &mut secondary, &config, &status,
                                                &config.reconnect, &mut reconnect_attempt, &running,
                                                video_enc.context(), audio_enc.context(),
                                            ) {
                                                consecutive_write_errors = 0;
                                                continue 'main;
                                            }
                                            log::error!("[push] 连续写失败超阈值，主动终止推流");
                                            *status.lock().unwrap() = StreamStatus::Failed(
                                                "连续推流写失败超过阈值，已主动终止推流（链路可能已断开）".into(),
                                            );
                                            running.store(false, Ordering::Relaxed);
                                        }
                                    }
                                }
                                if let Some(s) = secondary.as_mut() {
                                    let _ = s.push_audio(&apkt.data, apkt.timestamp_ms as u32);
                                }
                            }
                            // 录制：旁路写音频包到 .ts（自定义编码模式则用录制专属音频编码器）
                            if let Some(rec) = recorder.as_mut() {
                                let use_live = recording
                                    .as_ref()
                                    .map(|r| r.audio_enc_mode == "使用直播编码器")
                                    .unwrap_or(true);
                                if use_live {
                                    for apkt in &aac_packets {
                                        let _ = rec.write_audio(&apkt.data, apkt.timestamp_ms as u32);
                                    }
                                } else if let Some(a2) = rec_audio_enc2.as_mut() {
                                    match a2.encode_raw_aac(&mixed) {
                                        Ok(rap) => for p in &rap {
                                            let _ = rec.write_audio(&p.data, p.timestamp_ms as u32);
                                        },
                                        Err(e) => log::error!("[Recorder] 自定义音频编码失败：{}", e),
                                    }
                                }
                            }
                            audio_packet_count += 1;
                        }
                        Err(e) => log::error!("[AudioEncoder] {}", e),
                    }
                }
            }

            // log stats + 更新实时遥测快照（状态栏读取）
            let elapsed = last_stats.elapsed().as_secs_f64();
            if elapsed >= 2.0 {
                let fps = window_encoded as f64 / elapsed;
                let canvas_drop = window_expected.saturating_sub(window_encoded);
                let prim_drop = canvas_drop + window_prim_err;
                let sec_drop = canvas_drop + window_sec_err;
                drop_primary_total += prim_drop;
                drop_secondary_total += sec_drop;
                encoded_total += window_encoded;
                let prim_rate = if encoded_total + drop_primary_total > 0 {
                    drop_primary_total as f64 / (encoded_total + drop_primary_total) as f64 * 100.0
                } else {
                    0.0
                };
                let sec_rate = if encoded_total + drop_secondary_total > 0 {
                    drop_secondary_total as f64 / (encoded_total + drop_secondary_total) as f64 * 100.0
                } else {
                    0.0
                };
                log::info!(
                    "[StreamingEngine] Video: {:.1}fps | Audio: {:.1}/s | 丢帧(主/备): {}/{} | Elapsed {}s",
                    fps,
                    audio_packet_count as f64 / elapsed,
                    drop_primary_total,
                    drop_secondary_total,
                    start_time.elapsed().as_secs(),
                );
                // 写入状态栏快照
                let mut snap = StreamSnapshot::default();
                snap.encoder = config.video_encoding.encoder.clone();
                let mut streams = vec![StreamStat {
                    name: "推流1".to_string(),
                    fps,
                    dropped_total: drop_primary_total,
                    drop_rate: prim_rate,
                    connected: true,
                }];
                if backup_connected {
                    streams.push(StreamStat {
                        name: "推流2".to_string(),
                        fps,
                        dropped_total: drop_secondary_total,
                        drop_rate: sec_rate,
                        connected: true,
                    });
                }
                snap.streams = streams;
                if rec_on {
                    if let Some(r) = recording.as_ref() {
                        snap.recording = Some(RecordingStat {
                            bitrate_kbps: r.video_bitrate_kbps,
                            format: r.target_format.clone(),
                        });
                    }
                }
                *stats.lock().unwrap() = snap;
                window_expected = 0;
                window_encoded = 0;
                window_prim_err = 0;
                window_sec_err = 0;
                audio_packet_count = 0;
                last_stats = Instant::now();
            }

            let sleep = next_frame_time.saturating_duration_since(Instant::now());
            std::thread::sleep(sleep);
        }

        // cleanup
        log::info!("[StreamingEngine] Stopping...");
        let _ = video_enc.flush();
        let _ = audio_enc.flush();
        // 若停止直播时仍在录制，收尾录制（flush 自定义编码器并 remux 到目标格式）
        if recorder.is_some() {
            finalize_recording(&mut recorder, &mut rec_video_enc2, &mut rec_audio_enc2);
        }
        if let Some(m) = mic.as_mut() {
            m.stop();
        }
        #[cfg(target_os = "windows")]
        if let Some(mut d) = desktop_audio {
            d.stop();
        }
        primary.disconnect();
        if let Some(s) = secondary.as_mut() {
            s.disconnect();
        }
        log::info!(
            "[StreamingEngine] 停止：共写出 video={} audio={} errors={}（运行时长 {}s）",
            counters.video.load(Ordering::Relaxed),
            counters.audio.load(Ordering::Relaxed),
            counters.errors.load(Ordering::Relaxed),
            start_time.elapsed().as_secs()
        );
        *status.lock().unwrap() = StreamStatus::Stopped;
        log::info!("[StreamingEngine] Stopped");
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }

    /// 请求停止并在超时内 join 工作线程。返回是否成功回收（false=超时，线程可能仍阻塞）。
    /// 回收成功意味着引擎持有的 ffmpeg muxer / 编码器 / 画布 Arc 等内存被释放——这是修复
    /// 「停止推流后内存不下降」的关键：若不 join，drop(JoinHandle) 只是 detach 线程，
    /// 线程函数未返回则内部内存常驻。
    pub fn stop_and_join(&mut self, timeout: Duration) -> bool {
        self.running.store(false, Ordering::Relaxed);
        if let Some(h) = self._handle.take() {
            join_with_timeout(h, timeout)
        } else {
            true
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
}

/// 在超时内 join 一个线程（std 的 `JoinHandle` 无超时，用 watch 线程 + channel 实现）。
/// 返回 true=线程已结束；false=超时（线程可能仍阻塞，依靠 rw_timeout 让清理最终返回）。
pub(crate) fn join_with_timeout(handle: std::thread::JoinHandle<()>, dur: Duration) -> bool {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    let watcher = std::thread::spawn(move || {
        let _ = handle.join();
        let _ = tx.send(());
    });
    match rx.recv_timeout(dur) {
        Ok(_) => {
            let _ = watcher.join();
            true
        }
        Err(_) => {
            log::warn!("[engine] join 超时，线程可能仍阻塞（依赖 rw_timeout 释放内存）");
            false
        }
    }
}

/// 启动录制：创建 .ts 中间文件 muxer。
/// - 「使用直播编码器」：直接复用直播已转码流（用直播编码器上下文）。
/// - 「自定义编码」：创建录制专属第二套编码器（失败则回退使用直播编码器）。
#[cfg(feature = "live")]
fn start_recording(
    r: &RecordingParams,
    config: &StreamingConfig,
    video_enc: &encoder::VideoEncoder,
    audio_enc: &encoder::AudioEncoder,
) -> Result<
    (
        recorder::Recorder,
        Option<encoder::VideoEncoder>,
        Option<encoder::AudioEncoder>,
    ),
    StreamingError,
> {
    let (ts_path, target_path) = recorder::make_recording_paths(&r.out_dir, &r.target_format);
    let ffmt = recorder::ffmpeg_format_of(&r.target_format);
    // 注意：先以编码器上下文开 .ts muxer（借用 v/a 的 context），再把 v/a 整体 move 出去
    // 作为第二套编码器（自定义编码模式用）。这样避免「先借 context 再 move 自身」的冲突。
    let video_use_live = r.video_enc_mode == "使用直播编码器";
    let audio_use_live = r.audio_enc_mode == "使用直播编码器";

    // 视频 / 音频各自的「自定义编码」第二套编码器，按需独立创建（失败则该路回退到直播对应流）。
    let mut v2 = if !video_use_live {
        match encoder::VideoEncoder::new(
            config.output_width,
            config.output_height,
            config.output_width,
            config.output_height,
            config.fps,
            r.video.clone(),
            r.video_bitrate_kbps,
        ) {
            Ok(v) => Some(v),
            Err(e) => {
                log::warn!("[Recorder] 录制视频自定义编码器创建失败，回退直播视频流：{}", e);
                None
            }
        }
    } else {
        None
    };

    let mut a2 = if !audio_use_live {
        match encoder::AudioEncoder::new(
            &r.audio_encoder,
            config.audio_sample_rate,
            config.audio_channels,
            r.audio_bitrate_kbps,
        ) {
            Ok(a) => Some(a),
            Err(e) => {
                log::warn!("[Recorder] 录制音频自定义编码器创建失败，回退直播音频流：{}", e);
                None
            }
        }
    } else {
        None
    };

    // 时钟对齐：当某一路实际走直播旁路、另一路为自定义时，把自定义流对齐到旁路流的同源时钟，
    // 避免混合模式（如视频=直播、音频=自定义）下录出来音视频存在恒定偏移。
    if let Some(a) = a2.as_mut() {
        if v2.is_none() {
            a.set_rendered_samples(audio_enc.rendered_samples());
        }
    }
    if let Some(v) = v2.as_mut() {
        if a2.is_none() {
            v.set_start_time(video_enc.start_time());
        }
    }

    let v_ctx = v2.as_ref().map(|e| e.context()).unwrap_or_else(|| video_enc.context());
    let a_ctx = a2.as_ref().map(|e| e.context()).unwrap_or_else(|| audio_enc.context());
    let rec = recorder::Recorder::start(&ts_path, &target_path, ffmt, v_ctx, Some(a_ctx))?;
    if v2.is_some() || a2.is_some() {
        log::info!(
            "[Recorder] 编码模式 视频={} 音频={}（实际：视频{} 音频{}）",
            r.video_enc_mode, r.audio_enc_mode,
            if v2.is_some() { "自定义" } else { "直播旁路" },
            if a2.is_some() { "自定义" } else { "直播旁路" },
        );
    }
    Ok((rec, v2, a2))
}

/// 停止录制：flush 自定义编码器尾部包后，写 trailer 并 remux 到目标格式、删除中间 .ts。
#[cfg(feature = "live")]
fn finalize_recording(
    recorder: &mut Option<recorder::Recorder>,
    rec_video_enc2: &mut Option<encoder::VideoEncoder>,
    rec_audio_enc2: &mut Option<encoder::AudioEncoder>,
) {
    if let Some(mut rec) = recorder.take() {
        if let Some(v2) = rec_video_enc2.as_mut() {
            if let Ok(rp) = v2.flush() {
                for p in &rp {
                    let _ = rec.write_video(&p.data, p.timestamp_ms as u32, p.is_keyframe);
                }
            }
        }
        if let Some(a2) = rec_audio_enc2.as_mut() {
            if let Ok(rap) = a2.flush() {
                for p in &rap {
                    let _ = rec.write_audio(&p.data, p.timestamp_ms as u32);
                }
            }
        }
        if let Err(e) = rec.finalize() {
            log::error!("[Recorder] 停止/转换失败：{}", e);
        }
        *rec_video_enc2 = None;
        *rec_audio_enc2 = None;
    }
}
