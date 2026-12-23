//! Capture sources: Camera (nokhwa), Screen (windows-capture), Mic (cpal)

use crate::streaming::{EncodedPacket, PacketKind, StreamingError, VideoFrame};
use crate::streaming::traits::{AudioGrabber, VideoSourceTrait};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};

// ═══════ Camera Info ═══════

/// 摄像头后端：MF（nokhwa 原生，物理摄像头）+ DirectShow（虚拟摄像头补漏）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CameraBackend {
    Mf,
    #[cfg(target_os = "windows")]
    Ds,
}

impl CameraBackend {
    pub fn prefix(self) -> &'static str {
        match self {
            CameraBackend::Mf => "mf:",
            #[cfg(target_os = "windows")]
            CameraBackend::Ds => "ds:",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CameraInfo {
    /// 稳定设备 key：`mf:<index>` 或 `ds:<moniker path>`
    pub index: String,
    pub name: String,
    pub resolutions: Vec<(u32, u32)>,
    pub backend: CameraBackend,
}

/// 解析设备 key → (backend, MF 索引或 DS 路径)。旧配置里的纯数字按 `mf:` 兼容。
pub fn parse_camera_key(key: &str) -> (CameraBackend, &str) {
    if let Some(rest) = key.strip_prefix("mf:") {
        (CameraBackend::Mf, rest)
    } else if let Some(rest) = key.strip_prefix("ds:") {
        #[cfg(target_os = "windows")]
        { (CameraBackend::Ds, rest) }
        #[cfg(not(target_os = "windows"))]
        { (CameraBackend::Mf, rest) }
    } else {
        (CameraBackend::Mf, key)
    }
}

/// 把旧配置里的纯数字索引归一化为新的 `mf:<index>` 形式。
pub fn normalize_camera_key(key: &str) -> String {
    if key.starts_with("mf:") || key.starts_with("ds:") {
        key.to_string()
    } else {
        format!("mf:{}", key)
    }
}

pub fn list_cameras() -> Result<Vec<CameraInfo>, StreamingError> {
    let mut list = Vec::new();
    let mut mf_count = 0usize;
    let mut ds_count = 0usize;

    // 1) Media Foundation（nokhwa 原有路径）
    match nokhwa::query(nokhwa::utils::ApiBackend::Auto) {
        Ok(devices) => {
            mf_count = devices.len();
            for (idx, info) in devices.into_iter().enumerate() {
                list.push(CameraInfo {
                    index: format!("mf:{}", idx),
                    name: info.human_name().to_string(),
                    resolutions: vec![(1920, 1080), (1280, 720), (640, 480)],
                    backend: CameraBackend::Mf,
                });
            }
        }
        Err(e) => log::warn!("[camera] Media Foundation 枚举失败: {}", e),
    }

    // 2) DirectShow 补漏（MF 看不到的虚拟摄像头，如 OBS Virtual Camera）
    #[cfg(target_os = "windows")]
    match super::dshow::list_dshow_cameras() {
        Ok(devices) => {
            ds_count = devices.len();
            for dev in devices {
                let name = if list.iter().any(|c| c.name == dev.name) {
                    format!("{} (DirectShow)", dev.name)
                } else {
                    dev.name
                };
                list.push(CameraInfo {
                    index: format!("ds:{}", dev.path),
                    name,
                    resolutions: vec![(1920, 1080), (1280, 720), (640, 480)],
                    backend: CameraBackend::Ds,
                });
            }
        }
        Err(e) => log::warn!("[camera] DirectShow 枚举失败: {}", e),
    }

    log::info!(
        "[camera] 视频设备枚举完成: MF={} DirectShow={} 合计={}",
        mf_count,
        ds_count,
        list.len()
    );
    Ok(list)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

pub fn list_microphones() -> Result<Vec<AudioDeviceInfo>, StreamingError> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let mut list = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for device in devices {
            if let Ok(name) = device.name() {
                list.push(AudioDeviceInfo {
                    is_default: Some(&name) == default_name.as_ref(),
                    name,
                });
            }
        }
    }
    Ok(list)
}

// ═══════ Frame helpers ═══════

/// 把带「行填充(stride/row_pitch)」的 BGRA 缓冲逐行拷贝成「紧密 BGRA」。
///
/// D3D staging 纹理（windows-capture 的 FrameBuffer::as_raw_buffer）每行末尾常有
/// 对齐填充，`row_pitch >= width*4`，整段长度 = `height * row_pitch`。
/// 下游 `ImageBuffer::from_raw` 要求长度精确 = `width*height*4`，否则返回 None → 黑屏。
/// 本函数按 row_pitch 逐行截取前 `width*4` 字节拼成紧密缓冲，保证长度精确匹配。
///
/// 行数据不足（越界）时跳过该行，返回的长度可能小于满帧（调用方据 width/height 校验）。
pub fn strip_row_padding(raw: &[u8], width: usize, height: usize, row_pitch: usize) -> Vec<u8> {
    let row_bytes = width * 4; // Bgra8
    // 无填充快路径：直接切前 width*height*4 字节。
    if row_pitch == row_bytes && raw.len() >= row_bytes * height {
        return raw[..row_bytes * height].to_vec();
    }
    let mut tight = Vec::with_capacity(row_bytes * height);
    for y in 0..height {
        let start = y * row_pitch;
        if start + row_bytes <= raw.len() {
            tight.extend_from_slice(&raw[start..start + row_bytes]);
        }
    }
    tight
}

/// 屏幕采集诊断：改走统一日志（tracing / log::），自动带时间戳与级别，
/// 集中在 %APPDATA%/firepush/logs，便于无控制台时排查黑屏。
fn screen_diag(msg: impl AsRef<str>) {
    log::warn!("{}", msg.as_ref());
}

// ═══════ Monitor Enumeration (multi-display) ═══════

/// 一台物理显示器的描述，供屏幕采集对话框选择。
#[derive(Debug, Clone)]
pub struct MonitorInfo {
    /// 枚举顺序索引（0 基），即 ScreenProps.screen_index / ScreenCapture::new 的 monitor_index
    pub index: usize,
    /// 设备名，如 `\\.\DISPLAY1`
    pub name: String,
    /// 给 UI 用的可读标签，例如 `主显示器 · 显示器 1 (2560×1440)`
    pub label: String,
    /// 虚拟屏幕坐标（左上角）
    pub x: i32,
    pub y: i32,
    /// 物理分辨率
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

#[cfg(target_os = "windows")]
pub fn list_monitors() -> Vec<MonitorInfo> {
    // 必须与 ScreenCapture::new 使用同一枚举源(windows_capture::monitor::Monitor::enumerate)，
    // 否则下拉框 index 与真实采集的显示器对不上 → 可能采到关屏/错误显示器 → 黑屏。
    use windows_capture::monitor::Monitor;
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    if let Ok(list) = Monitor::enumerate() {
        for (index, m) in list.into_iter().enumerate() {
            let name = m
                .name()
                .unwrap_or_else(|_| format!("\\\\.\\DISPLAY{}", index + 1));
            let width = m.width().unwrap_or(1920);
            let height = m.height().unwrap_or(1080);
            // windows_capture 枚举首项即主显示器
            let is_primary = index == 0;
            let prefix = if is_primary { "主显示器 · " } else { "" };
            monitors.push(MonitorInfo {
                index,
                name,
                label: format!("{}显示器 {} ({}×{})", prefix, index + 1, width, height),
                x: 0,
                y: 0,
                width,
                height,
                is_primary,
            });
        }
    }
    monitors
}

#[cfg(not(target_os = "windows"))]
pub fn list_monitors() -> Vec<MonitorInfo> {
    vec![]
}

// ═══════ Camera Capture (nokhwa + flume) ═══════

struct MfCameraCapture {
    frame_recv: flume::Receiver<VideoFrame>,
    camera: nokhwa::CallbackCamera,
    width: u32,
    height: u32,
    running: Arc<AtomicBool>,
}

impl MfCameraCapture {
    fn new(index: u32, width: u32, height: u32, _fps: u32) -> Result<Self, StreamingError> {
        let (tx, rx) = flume::bounded::<VideoFrame>(30);
        let running = Arc::new(AtomicBool::new(true));
        let r = running.clone();
        // 用 Closest 而非 AbsoluteHighestResolution：避免相机出 4K/超大帧，
        // 否则每帧上传大纹理 + 后台逐像素转换会把主线程重绘拖垮（界面卡死）。
        let res = nokhwa::utils::Resolution::new(width, height);
        let cam_fmt = nokhwa::utils::CameraFormat::new(
            res,
            nokhwa::utils::FrameFormat::MJPEG,
            _fps.max(15),
        );
        let format = nokhwa::utils::RequestedFormat::new::<nokhwa::pixel_format::RgbFormat>(
            nokhwa::utils::RequestedFormatType::Closest(cam_fmt),
        );
        let start = std::time::Instant::now();
        let callback = move |buffer: nokhwa::Buffer| {
            if !r.load(Ordering::Relaxed) {
                return;
            }
            let res = buffer.resolution();
            match buffer.decode_image::<nokhwa::pixel_format::RgbFormat>() {
                Ok(decoded) => {
                    // 在回调线程(nokhwa 线程)把 RGB(3字节) 转 BGRA(4字节)，
                    // 避免主线程逐像素转换导致 UI 卡死。VideoFrame.data 现为 BGRA。
                    let raw = decoded.into_raw();
                    let n = (res.width_x as usize) * (res.height_y as usize);
                    let mut bgra = Vec::with_capacity(n * 4);
                    if raw.len() >= n * 3 {
                        for i in 0..n {
                            bgra.push(raw[i * 3 + 2]); // B
                            bgra.push(raw[i * 3 + 1]); // G
                            bgra.push(raw[i * 3]);     // R
                            bgra.push(255);             // A
                        }
                    }
                    let _ = tx.send(VideoFrame {
                        data: bgra,
                        width: res.width_x,
                        height: res.height_y,
                        timestamp_ms: start.elapsed().as_millis() as u64,
                    });
                }
                Err(e) => {
                    log::warn!(
                        "[CameraCapture] decode error at {}x{}: {}",
                        res.width_x,
                        res.height_y,
                        e
                    );
                }
            }
        };
        let mut camera = nokhwa::CallbackCamera::new(
            nokhwa::utils::CameraIndex::Index(index),
            format,
            callback,
        )
        .map_err(|e| StreamingError::Capture(format!("Camera open: {}", e)))?;
        // 启动取流：open_stream 会 spawn 回调线程，每帧回调推 VideoFrame 到 flume。
        // 不调则回调永不触发，grab() 永远空。
        camera
            .open_stream()
            .map_err(|e| StreamingError::Capture(format!("Camera open_stream: {}", e)))?;
        Ok(Self {
            frame_recv: rx,
            camera,
            width,
            height,
            running,
        })
    }

    pub fn supported_controls(&self) -> Result<Vec<String>, StreamingError> {
        let controls = self
            .camera
            .supported_camera_controls()
            .map_err(|e| StreamingError::Capture(format!("Controls: {}", e)))?;
        Ok(controls.iter().map(|c| format!("{:?}", c)).collect())
    }

    pub fn get_all_properties(&self) -> Result<Vec<CameraPropertyInfo>, StreamingError> {
        let controls = self
            .camera
            .camera_controls()
            .map_err(|e| StreamingError::Capture(format!("Get props: {}", e)))?;
        Ok(controls
            .iter()
            .filter_map(|cc| {
                let name = format!("{:?}", cc.control());
                let (value, min, max, step, default) = match cc.description() {
                    nokhwa::utils::ControlValueDescription::Integer {
                        value,
                        default,
                        step,
                    } => (
                        *value as f64,
                        *value as f64,
                        *value as f64,
                        *step as f64,
                        *default as f64,
                    ),
                    nokhwa::utils::ControlValueDescription::IntegerRange {
                        min,
                        max,
                        value,
                        step,
                        default,
                    } => (
                        *value as f64,
                        *min as f64,
                        *max as f64,
                        *step as f64,
                        *default as f64,
                    ),
                    nokhwa::utils::ControlValueDescription::Float {
                        value,
                        default,
                        step,
                    } => (*value, *value, *value, *step, *default),
                    nokhwa::utils::ControlValueDescription::FloatRange {
                        min,
                        max,
                        value,
                        step,
                        default,
                    } => (*value, *min, *max, *step, *default),
                    _ => return None,
                };
                Some(CameraPropertyInfo {
                    name,
                    value,
                    min,
                    max,
                    step,
                    default,
                    active: cc.active(),
                })
            })
            .collect())
    }

    pub fn set_property(&mut self, name: &str, value: f64) -> Result<(), StreamingError> {
        let control = parse_control_name(name)
            .ok_or_else(|| StreamingError::Capture(format!("Unknown control: {}", name)))?;
        self.camera
            .set_camera_control(
                control,
                nokhwa::utils::ControlValueSetter::Integer(value as i64),
            )
            .map_err(|e| StreamingError::Capture(format!("Set {}: {}", name, e)))?;
        Ok(())
    }

    pub fn current_format(&self) -> (u32, u32, u32) {
        (self.width, self.height, 30)
    }

    pub fn list_formats(index: u32) -> Result<Vec<CameraFormatInfo>, StreamingError> {
        let mut camera = nokhwa::Camera::new(
            nokhwa::utils::CameraIndex::Index(index),
            nokhwa::utils::RequestedFormat::new::<nokhwa::pixel_format::RgbFormat>(
                nokhwa::utils::RequestedFormatType::AbsoluteHighestResolution,
            ),
        )
        .map_err(|e| StreamingError::Capture(format!("Open camera {}: {}", index, e)))?;
        let formats = camera
            .compatible_camera_formats()
            .map_err(|e| StreamingError::Capture(format!("Formats: {}", e)))?;
        Ok(formats
            .iter()
            .map(|f| CameraFormatInfo {
                width: f.width(),
                height: f.height(),
                fps: f.format().to_string(),
            })
            .collect())
    }
}

/// 统一摄像头采集器：MF 走 nokhwa，DS 走 DirectShow（OBS 虚拟摄像头等）。
pub enum CameraCapture {
    Mf(MfCameraCapture),
    #[cfg(target_os = "windows")]
    Ds(super::dshow::DshowCapture),
}

impl CameraCapture {
    /// `device_key` 形如 `mf:0` / `ds:<moniker path>`；旧纯数字按 `mf:` 兼容。
    pub fn new(device_key: &str, width: u32, height: u32, fps: u32) -> Result<Self, StreamingError> {
        let (backend, id) = parse_camera_key(device_key);
        match backend {
            CameraBackend::Mf => {
                let idx = id.parse::<u32>().unwrap_or(0);
                Ok(Self::Mf(MfCameraCapture::new(idx, width, height, fps)?))
            }
            #[cfg(target_os = "windows")]
            CameraBackend::Ds => {
                let cap = super::dshow::DshowCapture::open(id, width, height, fps)
                    .map_err(|e| StreamingError::Capture(format!("DS camera open: {}", e)))?;
                Ok(Self::Ds(cap))
            }
        }
    }

    pub fn get_all_properties(&self) -> Result<Vec<CameraPropertyInfo>, StreamingError> {
        match self {
            Self::Mf(c) => c.get_all_properties(),
            #[cfg(target_os = "windows")]
            Self::Ds(_) => Ok(Vec::new()), // DS 设备暂不提供硬件属性控制
        }
    }

    pub fn supported_controls(&self) -> Result<Vec<String>, StreamingError> {
        match self {
            Self::Mf(c) => c.supported_controls(),
            #[cfg(target_os = "windows")]
            Self::Ds(_) => Ok(Vec::new()),
        }
    }

    pub fn set_property(&mut self, name: &str, value: f64) -> Result<(), StreamingError> {
        match self {
            Self::Mf(c) => c.set_property(name, value),
            #[cfg(target_os = "windows")]
            Self::Ds(_) => Err(StreamingError::Capture("DS camera has no property control".into())),
        }
    }

    pub fn current_format(&self) -> (u32, u32, u32) {
        match self {
            Self::Mf(c) => c.current_format(),
            #[cfg(target_os = "windows")]
            Self::Ds(c) => {
                let (w, h) = c.resolution();
                (w, h, 30)
            }
        }
    }

    pub fn list_formats(index: u32) -> Result<Vec<CameraFormatInfo>, StreamingError> {
        MfCameraCapture::list_formats(index)
    }
}

impl VideoSourceTrait for CameraCapture {
    fn grab(&mut self) -> Result<Option<VideoFrame>, StreamingError> {
        match self {
            Self::Mf(c) => c.grab(),
            #[cfg(target_os = "windows")]
            Self::Ds(c) => c.grab().map_err(StreamingError::Capture),
        }
    }

    fn resolution(&self) -> (u32, u32) {
        match self {
            Self::Mf(c) => c.resolution(),
            #[cfg(target_os = "windows")]
            Self::Ds(c) => c.resolution(),
        }
    }

    fn stop(&mut self) {
        match self {
            Self::Mf(c) => c.stop(),
            #[cfg(target_os = "windows")]
            Self::Ds(c) => c.stop(),
        }
    }
}

fn parse_control_name(name: &str) -> Option<nokhwa::utils::KnownCameraControl> {
    use nokhwa::utils::KnownCameraControl::*;
    match name {
        "Brightness" => Some(Brightness),
        "Contrast" => Some(Contrast),
        "Hue" => Some(Hue),
        "Saturation" => Some(Saturation),
        "Sharpness" => Some(Sharpness),
        "Gamma" => Some(Gamma),
        "WhiteBalance" => Some(WhiteBalance),
        "BacklightComp" => Some(BacklightComp),
        "Gain" => Some(Gain),
        "Pan" => Some(Pan),
        "Tilt" => Some(Tilt),
        "Zoom" => Some(Zoom),
        "Exposure" => Some(Exposure),
        "Iris" => Some(Iris),
        "Focus" => Some(Focus),
        _ => None,
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CameraPropertyInfo {
    pub name: String,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub default: f64,
    pub active: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CameraFormatInfo {
    pub width: u32,
    pub height: u32,
    pub fps: String,
}

impl VideoSourceTrait for MfCameraCapture {
    fn grab(&mut self) -> Result<Option<VideoFrame>, StreamingError> {
        let open = self.camera.is_stream_open().unwrap_or(false);
        if !open {
            log::warn!("[CameraCapture] stream not open, trying open_stream");
            self.camera
                .open_stream()
                .map_err(|e| StreamingError::Capture(format!("open_stream: {}", e)))?;
            log::info!("[CameraCapture] stream opened from grab");
        }
        match self.frame_recv.try_recv() {
            Ok(f) => {
                log::debug!("[CameraCapture] grab {}x{}", f.width, f.height);
                Ok(Some(f))
            }
            Err(flume::TryRecvError::Empty) => Ok(None),
            Err(flume::TryRecvError::Disconnected) => {
                Err(StreamingError::Capture("Camera disconnected".to_string()))
            }
        }
    }
    fn resolution(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        let _ = self.camera.stop_stream();
    }
}

// ═══════ Screen Capture (windows-capture v2) ═══════

#[cfg(target_os = "windows")]
pub mod screen_impl {
    use super::*;
    use windows_capture::{
        capture::{Context, GraphicsCaptureApiHandler},
        frame::Frame,
        graphics_capture_api::InternalCaptureControl,
        monitor::Monitor,
        window::Window,
        settings::{
            ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
            MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
        },
    };

    pub struct ScreenCapture {
        frame_recv: flume::Receiver<VideoFrame>,
        width: u32,
        height: u32,
        stop: Arc<AtomicBool>,
        /// 客户端节流：两帧之间的最小间隔（毫秒），0=不限速。
        /// 运行时可调（预览态 ~125ms，推流态 ~33ms）——见 min_interval_handle()。
        min_interval_ms: Arc<AtomicU64>,
        _thread: Option<std::thread::JoinHandle<()>>,
    }

    /// 经 Settings.flags 传入后台采集线程的初始化数据。
    /// windows-capture 的 Handler 由内部 start() 调用 new(ctx) 构造，
    /// 只能从 ctx.flags 拿初始化数据（发送端、停止标志）。
    struct ScreenFlags {
        tx: flume::Sender<VideoFrame>,
        stop: Arc<AtomicBool>,
        min_interval_ms: Arc<AtomicU64>,
    }

    struct Handler {
        tx: flume::Sender<VideoFrame>,
        start_time: std::time::Instant,
        stop: Arc<AtomicBool>,
        diag_logged: std::sync::atomic::AtomicBool,
        /// 节流间隔句柄（与 ScreenCapture.min_interval_ms 共享，UI 侧运行时调整）。
        min_interval_ms: Arc<AtomicU64>,
        /// 上一次实际发出帧的时刻（节流基准）。
        last_emit: Option<std::time::Instant>,
    }

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = ScreenFlags;
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self {
                tx: ctx.flags.tx,
                start_time: std::time::Instant::now(),
                stop: ctx.flags.stop,
                diag_logged: std::sync::atomic::AtomicBool::new(false),
                min_interval_ms: ctx.flags.min_interval_ms,
                last_emit: None,
            })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            _ctrl: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            // ── 客户端节流（CPU 优化核心）────────────────────────────────
            // WGC 在屏幕有变化时以显示器刷新率（通常 60fps）出帧，而预览只消费 ~8fps，
            // ~87% 的帧会被白采白拷后丢弃。这里在 **frame.buffer() 之前** 按最小间隔跳帧：
            // 被跳过的帧完全不触发 D3D staging 纹理 GPU→CPU 回读拷贝（1440p 一帧 ≈14MB），
            // 这是本函数最贵的一步。
            // 注意：不用 MinimumUpdateIntervalSettings::Custom —— windows-capture 对非
            // Default 值会先跑系统能力检测，不支持时 start() 直接失败 → 黑屏（同上方
            // 光标/边框设置的兼容性坑）。客户端跳帧效果等同且零兼容性风险。
            let min_ms = self.min_interval_ms.load(Ordering::Relaxed);
            if min_ms > 0 {
                if let Some(last) = self.last_emit {
                    if (last.elapsed().as_millis() as u64) < min_ms {
                        return Ok(()); // 未到间隔：整帧跳过，零拷贝零处理
                    }
                }
            }
            let ts = self.start_time.elapsed().as_millis() as u64;
            if let Ok(mut buf) = frame.buffer() {
                // ⚠️ D3D staging 纹理的每行有对齐填充(padding)，raw_buffer 长度 =
                //    height * row_pitch（> width*height*4）。必须按 row_pitch 逐行拷贝出
                //    「紧密 BGRA」(width*height*4)，否则下游 ImageBuffer::from_raw 因长度不符
                //    返回 None → 帧被丢弃 → 预览黑屏。
                // 先取出标量（不可变借用），再取 raw buffer（可变借用），避免借用冲突。
                let row_pitch = buf.row_pitch() as usize;
                let w = buf.width() as usize;
                let h = buf.height() as usize;
                let raw = buf.as_raw_buffer();
                let tight = super::strip_row_padding(raw, w, h, row_pitch);
                // 首帧诊断：记录尺寸与非零像素比例，黑屏时据此判断是“采到黑帧”还是“未出帧”。
                if !self.diag_logged.swap(true, Ordering::Relaxed) {
                    let nz = tight.iter().filter(|&&b| b != 0).count();
                    let ratio = nz as f64 / tight.len().max(1) as f64;
                    super::screen_diag(format!(
                        "first screen frame: {}x{} bytes={} non_zero_ratio={:.3} (1.0=正常内容, 0.0=全黑帧)",
                        w, h, tight.len(), ratio
                    ));
                }
                // try_send：通道满时直接丢帧（视频丢帧无害），绝不阻塞 WGC 回调线程
                //（bounded 满时 send 会阻塞，卡住采集回调 → 系统级卡顿）。
                let _ = self.tx.try_send(VideoFrame {
                    data: tight,
                    width: w as u32,
                    height: h as u32,
                    timestamp_ms: ts,
                });
                self.last_emit = Some(std::time::Instant::now());
            }
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            self.stop.store(true, Ordering::Relaxed);
            Ok(())
        }
    }

    impl ScreenCapture {
        /// `min_interval_ms`：客户端节流间隔句柄（毫秒，0=不限速），由调用方创建并持有，
        /// 可在运行时调整（如预览态 125ms / 推流态 33ms）。传 None 则按 fps 内部派生（1000/fps）。
        pub fn new(
            monitor_index: Option<usize>,
            width: u32,
            height: u32,
            fps: u32,
            min_interval_ms: Option<Arc<AtomicU64>>,
        ) -> Result<Self, StreamingError> {
            // ⚡ 内存优化：通道容量 60 → 8。1440p 一帧 ≈14MB，60 帧最坏积压 ≈840MB。
            // 消费端（ScreenPreview 线程）以 125Hz drain，正常永远不会积压；容量 8
            // 已够 30fps 推流态 ~266ms 抖动缓冲，同时把最坏内存封顶压到 ≈112MB。
            // 满时 send 失败丢帧（视频源丢帧无害，下一帧即覆盖）。
            let (tx, rx) = flume::bounded::<VideoFrame>(8);
            let stop = Arc::new(AtomicBool::new(false));
            let stop2 = stop.clone();
            let min_interval_ms = min_interval_ms.unwrap_or_else(|| {
                Arc::new(AtomicU64::new(if fps == 0 { 0 } else { 1000 / fps.max(1) as u64 }))
            });

            let monitors = Monitor::enumerate().map_err(|e| {
                super::screen_diag(format!("Enumerate monitors failed: {}", e));
                StreamingError::Capture(format!("Enumerate monitors: {}", e))
            })?;
            let monitor = match monitor_index {
                Some(i) => monitors.into_iter().nth(i).ok_or_else(|| {
                    super::screen_diag(format!("Monitor index {} not found", i));
                    StreamingError::Capture(format!("Monitor {} not found", i))
                })?,
                None => monitors.into_iter().next().ok_or_else(|| {
                    super::screen_diag("No monitor found".to_string());
                    StreamingError::Capture("No monitor found".to_string())
                })?,
            };

            let real_w = monitor.width().unwrap_or(1920) as u32;
            let real_h = monitor.height().unwrap_or(1080) as u32;
            log::info!(
                "[ScreenCapture] Monitor: {} {}x{} -> {}x{}",
                monitor.name().unwrap_or_else(|_| "Unknown".to_string()),
                real_w,
                real_h,
                width,
                height
            );

            // ⚠️ 关键: windows-capture 对非 Default 的可选设置会先跑系统能力检测，
            // 不支持就直接返回 Unsupported(如 BorderConfigUnsupported) 导致 start() 失败 → 黑屏。
            // 为兼容性最稳，光标/边框都用 Default(系统默认即含光标、无边框)，跳过能力检测。
            let settings = Settings::new(
                monitor,
                CursorCaptureSettings::Default,
                DrawBorderSettings::Default,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                ScreenFlags {
                    tx: tx.clone(),
                    stop: stop2.clone(),
                    min_interval_ms: min_interval_ms.clone(),
                },
            );

            super::screen_diag(format!(
                "ScreenCapture start: monitor={} {}x{} (requested {}x{})",
                monitor.name().unwrap_or_else(|_| "?".to_string()),
                real_w, real_h, width, height
            ));

            let thread = std::thread::spawn(move || match Handler::start(settings) {
                Ok(()) => {
                    log::info!("[ScreenCapture] Stopped");
                    super::screen_diag("ScreenCapture stopped normally");
                }
                Err(e) => {
                    log::error!("[ScreenCapture] {:?}", e);
                    super::screen_diag(format!("ScreenCapture error: {:?}", e));
                }
            });

            Ok(Self {
                frame_recv: rx,
                width: real_w,
                height: real_h,
                stop,
                min_interval_ms,
                _thread: Some(thread),
            })
        }

        /// 节流间隔句柄：UI 侧按推流状态运行时调整（预览 ~125ms / 推流 ~33ms），0=不限速。
        pub fn min_interval_handle(&self) -> Arc<AtomicU64> {
            self.min_interval_ms.clone()
        }
    }

    impl VideoSourceTrait for ScreenCapture {
        fn grab(&mut self) -> Result<Option<VideoFrame>, StreamingError> {
            match self.frame_recv.try_recv() {
                Ok(f) => Ok(Some(f)),
                Err(flume::TryRecvError::Empty) => Ok(None),
                Err(flume::TryRecvError::Disconnected) => Ok(None),
            }
        }
        fn resolution(&self) -> (u32, u32) {
            (self.width, self.height)
        }
        fn stop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// 枚举可见顶层窗口，过滤无标题窗口与 firepush 自身（避免递归反馈画面）。
    pub fn list_capture_windows() -> Result<Vec<super::WindowInfo>, String> {
        let windows = Window::enumerate().map_err(|e| format!("枚举窗口失败: {}", e))?;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for w in windows {
            let title = w.title().unwrap_or_default();
            if title.trim().is_empty() { continue; }
            let process_name = w.process_name().unwrap_or_default();
            if process_name.to_lowercase().contains("firepush") { continue; }
            if !seen.insert(title.clone()) { continue; }
            out.push(super::WindowInfo { title, process_name });
        }
        Ok(out)
    }

    impl ScreenCapture {
        /// 按窗口标题采集单个顶层窗口（复用屏幕采集的 WGC Handler 与节流机制）。
        pub fn for_window(
            title: &str,
            fps: u32,
            min_interval_ms: Option<Arc<AtomicU64>>,
        ) -> Result<Self, StreamingError> {
            let window = Window::from_name(title).map_err(|e| {
                StreamingError::Capture(format!("查找窗口 '{}' 失败: {}", title, e))
            })?;
            let real_w = window.width().unwrap_or(1280).max(1) as u32;
            let real_h = window.height().unwrap_or(720).max(1) as u32;
            let (tx, rx) = flume::bounded::<VideoFrame>(8);
            let stop = Arc::new(AtomicBool::new(false));
            let min_interval_ms = min_interval_ms.unwrap_or_else(|| {
                Arc::new(AtomicU64::new(if fps == 0 { 0 } else { 1000 / fps.max(1) as u64 }))
            });
            let settings = Settings::new(
                window,
                CursorCaptureSettings::Default,
                DrawBorderSettings::Default,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                ScreenFlags { tx, stop: stop.clone(), min_interval_ms: min_interval_ms.clone() },
            );
            let t = title.to_string();
            let thread = std::thread::spawn(move || match Handler::start(settings) {
                Ok(()) => log::info!("[WindowCapture] Stopped: {}", t),
                Err(e) => log::error!("[WindowCapture] failed ({}): {:?}", t, e),
            });
            log::info!("[WindowCapture] started: '{}' {}x{}", title, real_w, real_h);
            Ok(Self { frame_recv: rx, width: real_w, height: real_h, stop, min_interval_ms, _thread: Some(thread) })
        }
    }
}

pub use screen_impl::list_capture_windows;

#[cfg(not(target_os = "windows"))]
pub mod screen_impl {
    use super::*;
    pub struct ScreenCapture;
    impl ScreenCapture {
        pub fn new(_i: Option<usize>, _w: u32, _h: u32, _f: u32) -> Result<Self, StreamingError> {
            Err(StreamingError::Capture("Screen capture requires Windows".to_string()))
        }
    }
    impl VideoSourceTrait for ScreenCapture {
        fn grab(&mut self) -> Result<Option<VideoFrame>, StreamingError> { Ok(None) }
        fn resolution(&self) -> (u32, u32) { (0, 0) }
        fn stop(&mut self) {}
    }
}

/// 可采集的顶层窗口信息（用于窗口采集属性对话框）。
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub title: String,
    pub process_name: String,
}

#[cfg(not(target_os = "windows"))]
pub fn list_capture_windows() -> Result<Vec<WindowInfo>, String> {
    Ok(Vec::new())
}

pub use screen_impl::ScreenCapture;

// ═══════ Mic Capture (cpal) ═══════

pub struct MicCapture {
    _stream: cpal::Stream,
    sample_recv: flume::Receiver<f32>,
    running: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
    buffer: Vec<f32>,
}

impl MicCapture {
    pub fn new(device_name: Option<&str>, channels: u16) -> Result<Self, StreamingError> {
        let host = cpal::default_host();
        let device = match device_name {
            Some(name) => host
                .input_devices()
                .map_err(|e| StreamingError::Capture(format!("cpal: {}", e)))?
                .find(|d| d.name().map(|n| n == name).unwrap_or(false))
                .ok_or_else(|| StreamingError::Capture(format!("Mic not found: {}", name)))?,
            None => host
                .default_input_device()
                .ok_or_else(|| StreamingError::Capture("No default mic".to_string()))?,
        };
        let config = device
            .default_input_config()
            .map_err(|e| StreamingError::Capture(format!("config: {}", e)))?;
        let sample_rate = config.sample_rate().0;
        let stream_config: cpal::StreamConfig = config.into();
        let (tx, rx) = flume::bounded(sample_rate as usize * channels as usize * 2);
        let running = Arc::new(AtomicBool::new(true));
        let r = running.clone();
        let stream = device
            .build_input_stream(
                &stream_config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    if r.load(Ordering::Relaxed) {
                        for &s in data {
                            let _ = tx.try_send(s);
                        }
                    }
                },
                |err| log::error!("[Mic] {}", err),
                None,
            )
            .map_err(|e| StreamingError::Capture(format!("stream: {}", e)))?;
        stream
            .play()
            .map_err(|e| StreamingError::Capture(format!("play: {}", e)))?;
        Ok(Self {
            _stream: stream,
            sample_recv: rx,
            running,
            sample_rate,
            channels,
            buffer: Vec::with_capacity(sample_rate as usize * channels as usize / 10),
        })
    }

    pub fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        while let Ok(s) = self.sample_recv.try_recv() {
            self.buffer.push(s);
        }
        let frame_samples = 1024 * self.channels as usize;
        let mut pkts = Vec::new();
        while self.buffer.len() >= frame_samples {
            let chunk: Vec<f32> = self.buffer.drain(..frame_samples).collect();
            pkts.push(EncodedPacket {
                data: bytemuck::cast_slice(&chunk).to_vec(),
                is_keyframe: true,
                timestamp_ms: 0,
                kind: PacketKind::Audio,
            });
        }
        Ok(pkts)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl AudioGrabber for MicCapture {
    fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        MicCapture::grab_packets(self)
    }
    fn stop(&mut self) {
        MicCapture::stop(self);
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn source_id(&self) -> &str {
        "gmic"
    }
}

// ═══════ Synthetic Tone (self-test audio source) ═══════

/// 自测用合成音源：生成 440Hz 正弦波（交错 f32 PCM），实现 AudioGrabber。
/// 在没有真实麦克风/系统声音的设备上，用它验证「采集→转码(AAC)→推流」整链是否通畅。
pub struct SyntheticTone {
    sample_rate: u32,
    channels: u16,
    frame_samples: usize,
    phase: f64,
    freq: f64,
}

impl SyntheticTone {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            sample_rate,
            channels,
            frame_samples: 1024,
            phase: 0.0,
            freq: 440.0,
        }
    }

    pub fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        let ch = self.channels as usize;
        let total = self.frame_samples * ch;
        let mut samples = vec![0f32; total];
        let step = 2.0 * std::f64::consts::PI * self.freq / self.sample_rate as f64;
        for i in 0..self.frame_samples {
            let v = (self.phase + step * i as f64).sin() * 0.2;
            for c in 0..ch {
                samples[i * ch + c] = v as f32;
            }
        }
        self.phase =
            (self.phase + step * self.frame_samples as f64) % (2.0 * std::f64::consts::PI);
        Ok(vec![EncodedPacket {
            data: bytemuck::cast_slice(&samples).to_vec(),
            is_keyframe: true,
            timestamp_ms: 0,
            kind: PacketKind::Audio,
        }])
    }

    pub fn stop(&mut self) {}
}

impl AudioGrabber for SyntheticTone {
    fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        SyntheticTone::grab_packets(self)
    }
    fn stop(&mut self) {
        SyntheticTone::stop(self)
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn source_id(&self) -> &str {
        "synth"
    }
}

pub use crate::streaming::desktop_audio::DesktopAudioCapture;

#[cfg(test)]
mod tests {
    use super::*;

    /// 有行填充：row_pitch(16) > width*4(8)。应去掉每行末尾 8 字节填充，
    /// 得到紧密 BGRA，长度精确 = width*height*4，可被 ImageBuffer::from_raw 接受。
    #[test]
    fn strip_row_padding_removes_stride() {
        let width = 2usize; // 每行有效 2px * 4 = 8 字节
        let height = 3usize;
        let row_pitch = 16usize; // 每行末尾多 8 字节填充
        // 构造 3 行，每行前 8 字节为真实像素(值=行号+1)，后 8 字节为填充(0xFF)
        let mut raw = Vec::new();
        for y in 0..height {
            for _ in 0..8 { raw.push((y as u8) + 1); }   // 有效像素
            for _ in 0..8 { raw.push(0xFF); }             // 填充
        }
        let tight = strip_row_padding(&raw, width, height, row_pitch);
        // 长度精确匹配紧密 BGRA
        assert_eq!(tight.len(), width * height * 4);
        // 每行内容应为对应行号值，且不含 0xFF 填充
        assert_eq!(&tight[0..8], &[1u8; 8]);
        assert_eq!(&tight[8..16], &[2u8; 8]);
        assert_eq!(&tight[16..24], &[3u8; 8]);
        assert!(!tight.contains(&0xFF), "填充字节不应残留");
    }

    /// 无填充快路径：row_pitch == width*4，应原样返回前 width*height*4 字节。
    #[test]
    fn strip_row_padding_no_padding_fastpath() {
        let width = 4usize;
        let height = 2usize;
        let row_pitch = width * 4; // 16，无填充
        let raw: Vec<u8> = (0..(row_pitch * height) as u8).collect();
        let tight = strip_row_padding(&raw, width, height, row_pitch);
        assert_eq!(tight.len(), width * height * 4);
        assert_eq!(tight, raw);
    }

    /// 结果长度必须能被 image::ImageBuffer::from_raw 接受（这是黑屏 bug 的直接判据）。
    #[test]
    fn strip_row_padding_output_fits_image_buffer() {
        use image::{ImageBuffer, Rgba};
        let width = 5usize;
        let height = 4usize;
        let row_pitch = 24usize; // 5*4=20，末尾 4 字节填充
        let raw = vec![7u8; row_pitch * height];
        let tight = strip_row_padding(&raw, width, height, row_pitch);
        let buf = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width as u32, height as u32, tight);
        assert!(buf.is_some(), "紧密 BGRA 长度应能被 ImageBuffer::from_raw 接受");
    }

    #[test]
    fn camera_key_parse_and_normalize() {
        assert_eq!(parse_camera_key("mf:0"), (CameraBackend::Mf, "0"));
        assert_eq!(parse_camera_key("0"), (CameraBackend::Mf, "0"), "旧纯数字按 MF 兼容");
        #[cfg(target_os = "windows")]
        assert_eq!(
            parse_camera_key("ds:@device:sw:{CLSID}\\{FILTER}"),
            (CameraBackend::Ds, "@device:sw:{CLSID}\\{FILTER}")
        );
        assert_eq!(normalize_camera_key("0"), "mf:0");
        assert_eq!(normalize_camera_key("mf:2"), "mf:2");
        assert_eq!(normalize_camera_key("ds:moniker"), "ds:moniker");
        assert_eq!(CameraBackend::Mf.prefix(), "mf:");
        #[cfg(target_os = "windows")]
        assert_eq!(CameraBackend::Ds.prefix(), "ds:");
    }

    /// 模拟人工点击：右键源 → 设置 → 外观页不是这里；这里是「源属性 → 设备」下拉的
    /// 数据链路：枚举 → 选中 DS 设备 → 保存配置 → 预览轮询解析 key → 分派采集。
    #[test]
    fn simulated_click_select_virtual_camera() {
        #[cfg(target_os = "windows")]
        let _guard = super::super::dshow::DS_DEVICE_TEST_LOCK
            .lock().unwrap_or_else(|e| e.into_inner());
        let cameras = list_cameras().expect("list_cameras should not fail");
        let ds = cameras
            .iter()
            .find(|c| c.backend == CameraBackend::Ds && c.name.contains("OBS Virtual Camera"));
        let Some(ds) = ds else {
            println!("[test] 本机未枚举到 OBS Virtual Camera，跳过 DS 链路断言");
            return;
        };
        assert!(ds.index.starts_with("ds:"), "DS 设备 key 必须带 ds: 前缀");

        // 用户在下拉里选中该项 → 保存进 CameraProps.device_index
        let saved_key = ds.index.clone();
        // 主窗口 poll_cameras 归一化并解析
        let normalized = normalize_camera_key(&saved_key);
        assert_eq!(normalized, saved_key);
        let (backend, id) = parse_camera_key(&normalized);
        assert_eq!(backend, CameraBackend::Ds);
        assert!(!id.is_empty());

        // 分派到 DirectShow 采集并取帧（真实设备，非 mock）
        let mut cap = CameraCapture::new(&normalized, 640, 480, 30)
            .expect("open OBS Virtual Camera via ds: key");
        use crate::streaming::traits::VideoSourceTrait;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let frame = loop {
            let f = cap.grab().expect("grab");
            if let Some(f) = f { break f; }
            assert!(std::time::Instant::now() < deadline, "5s 内未从 DirectShow 取到帧");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(frame.data.len() as u32, frame.width * frame.height * 4);
        println!(
            "[test] 模拟点击链路通过：{} → {}x{} BGRA {} bytes",
            saved_key, frame.width, frame.height, frame.data.len()
        );
    }
}
