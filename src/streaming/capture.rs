//! Capture sources: Camera (nokhwa), Screen (windows-capture), Mic (cpal)

use crate::streaming::{EncodedPacket, PacketKind, StreamingError, VideoFrame};
use crate::streaming::traits::{AudioGrabber, VideoSourceTrait};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

// ═══════ Camera Info ═══════

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CameraInfo {
    pub index: String,
    pub name: String,
    pub resolutions: Vec<(u32, u32)>,
}

pub fn list_cameras() -> Result<Vec<CameraInfo>, StreamingError> {
    let devices = nokhwa::query(nokhwa::utils::ApiBackend::Auto)
        .map_err(|e| StreamingError::Capture(format!("Query cameras: {}", e)))?;
    Ok(devices
        .into_iter()
        .enumerate()
        .map(|(idx, info)| CameraInfo {
            index: idx.to_string(),
            name: info.human_name().to_string(),
            resolutions: vec![(1920, 1080), (1280, 720), (640, 480)],
        })
        .collect())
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
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
#[cfg(target_os = "windows")]
const MONITORINFOF_PRIMARY: u32 = 1;

#[cfg(target_os = "windows")]
pub fn list_monitors() -> Vec<MonitorInfo> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            0 as HDC,
            std::ptr::null(),
            Some(monitor_enum_proc),
            &mut monitors as *mut Vec<MonitorInfo> as LPARAM,
        );
    }
    monitors
}

#[cfg(not(target_os = "windows"))]
pub fn list_monitors() -> Vec<MonitorInfo> {
    vec![]
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn monitor_enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprc_clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let monitors = unsafe { &mut *(lparam as *mut Vec<MonitorInfo>) };
    let index = monitors.len();
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    unsafe {
        if GetMonitorInfoW(hmonitor, &mut info as *mut _ as *mut MONITORINFO) != 0 {
            let rc = info.monitorInfo.rcMonitor;
            let width = (rc.right - rc.left) as u32;
            let height = (rc.bottom - rc.top) as u32;
            let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            let raw = info.szDevice;
            let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            let name = String::from_utf16_lossy(&raw[..len]);
            let prefix = if is_primary { "主显示器 · " } else { "" };
            monitors.push(MonitorInfo {
                index,
                name,
                label: format!("{}显示器 {} ({}×{})", prefix, index + 1, width, height),
                x: rc.left,
                y: rc.top,
                width,
                height,
                is_primary,
            });
        }
    }
    1
}

// ═══════ Camera Capture (nokhwa + flume) ═══════

pub struct CameraCapture {
    frame_recv: flume::Receiver<VideoFrame>,
    camera: nokhwa::CallbackCamera,
    width: u32,
    height: u32,
    running: Arc<AtomicBool>,
}

impl CameraCapture {
    pub fn new(index: u32, width: u32, height: u32, _fps: u32) -> Result<Self, StreamingError> {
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

impl VideoSourceTrait for CameraCapture {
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
        _thread: Option<std::thread::JoinHandle<()>>,
    }

    struct Handler {
        tx: flume::Sender<VideoFrame>,
        width: u32,
        height: u32,
        start_time: std::time::Instant,
        stop: Arc<AtomicBool>,
    }

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = ();
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(_ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Err("use start()".into())
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            _ctrl: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let ts = self.start_time.elapsed().as_millis() as u64;
            if let Ok(mut buf) = frame.buffer() {
                let _ = self.tx.send(VideoFrame {
                    data: buf.as_raw_buffer().to_vec(),
                    width: self.width,
                    height: self.height,
                    timestamp_ms: ts,
                });
            }
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            self.stop.store(true, Ordering::Relaxed);
            Ok(())
        }
    }

    impl ScreenCapture {
        pub fn new(
            monitor_index: Option<usize>,
            width: u32,
            height: u32,
            _fps: u32,
        ) -> Result<Self, StreamingError> {
            let (tx, rx) = flume::bounded::<VideoFrame>(60);
            let stop = Arc::new(AtomicBool::new(false));
            let stop2 = stop.clone();

            let monitors = Monitor::enumerate()
                .map_err(|e| StreamingError::Capture(format!("Enumerate monitors: {}", e)))?;
            let monitor = match monitor_index {
                Some(i) => monitors
                    .into_iter()
                    .nth(i)
                    .ok_or_else(|| StreamingError::Capture(format!("Monitor {} not found", i)))?,
                None => monitors
                    .into_iter()
                    .next()
                    .ok_or_else(|| StreamingError::Capture("No monitor found".to_string()))?,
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

            let settings = Settings::new(
                monitor,
                CursorCaptureSettings::WithCursor,
                DrawBorderSettings::WithoutBorder,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                (),
            );

            let start_time = std::time::Instant::now();
            let handler = Handler {
                tx: tx.clone(),
                width,
                height,
                start_time,
                stop: stop2.clone(),
            };

            let thread = std::thread::spawn(move || match Handler::start(settings) {
                Ok(()) => log::info!("[ScreenCapture] Stopped"),
                Err(e) => log::error!("[ScreenCapture] {:?}", e),
            });

            Ok(Self {
                frame_recv: rx,
                width,
                height,
                stop,
                _thread: Some(thread),
            })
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
}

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
}

pub use crate::streaming::desktop_audio::DesktopAudioCapture;
