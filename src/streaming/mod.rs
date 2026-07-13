// streaming: capture + encoder + pusher + D3D11 preview

pub mod error;
pub mod traits;
pub mod capture;
/// 实时音频电平监控（源面板迷你条 + 设置弹窗全量程电平表的数据源；仅采集不编码）
pub mod audio_level;
#[cfg(feature = "live")]
pub mod encoder;
#[cfg(feature = "live")]
pub mod pusher;
#[cfg(target_os = "windows")]
pub mod desktop_audio;
#[cfg(feature = "live")]
pub mod preview;

pub use error::StreamingError;

#[cfg(feature = "live")]
use crate::streaming::traits::{VideoSourceTrait, AudioGrabber};
#[cfg(feature = "live")]
use capture::{CameraCapture, ScreenCapture, MicCapture};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;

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

    pub microphone_device: Option<String>,
    pub desktop_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub audio_bitrate_kbps: u32,

    pub rtmp_primary_url: String,
    pub rtmp_backup_url: Option<String>,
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
            microphone_device: None,
            desktop_audio: true,
            audio_sample_rate: 44100,
            audio_channels: 2,
            audio_bitrate_kbps: 128,
            rtmp_primary_url: String::new(),
            rtmp_backup_url: None,
        }
    }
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

/// Streaming engine (background thread)
pub struct StreamingEngine {
    pub running: Arc<AtomicBool>,
    _handle: std::thread::JoinHandle<()>,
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

fn extract_stream_key(url: &str) -> String {
    url.rsplit('/').next().unwrap_or("stream").to_string()
}

#[cfg(feature = "live")]
impl StreamingEngine {
    pub fn start(config: StreamingConfig) -> Result<Self, StreamingError> {
        init_ffmpeg()?;
        let running = Arc::new(AtomicBool::new(true));
        let r = running.clone();

        let stream_key = extract_stream_key(&config.rtmp_primary_url);
        let backup_key = config
            .rtmp_backup_url
            .as_ref()
            .map(|u| extract_stream_key(u));

        // connect primary RTMP
        let primary =
            pusher::RtmpPusher::connect(&config.rtmp_primary_url, "live", &stream_key)?;
        log::info!("[StreamingEngine] Primary RTMP connected");

        let secondary: Option<pusher::RtmpPusher> = match &config.rtmp_backup_url {
            Some(url) if !url.is_empty() => {
                let bk = backup_key.unwrap_or_else(|| "stream".to_string());
                match pusher::RtmpPusher::connect(url, "live", &bk) {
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

        let handle = std::thread::spawn(move || {
            Self::main_loop(config, r, primary, secondary);
        });

        Ok(Self {
            running,
            _handle: handle,
        })
    }

    fn main_loop(
        config: StreamingConfig,
        running: Arc<AtomicBool>,
        mut primary: pusher::RtmpPusher,
        mut secondary: Option<pusher::RtmpPusher>,
    ) {
        let start_time = Instant::now();

        // init video source
        let (input_w, input_h);
        let mut video_source: Box<dyn VideoSourceTrait>;

        match config.video_source {
            VideoSource::Camera => {
                let idx = config.camera_index.unwrap_or(0);
                (input_w, input_h) = (config.camera_width, config.camera_height);
                match CameraCapture::new(idx, input_w, input_h, config.fps) {
                    Ok(c) => {
                        log::info!("[StreamingEngine] Camera {}x{}", input_w, input_h);
                        video_source = Box::new(c);
                    }
                    Err(e) => {
                        log::error!("[StreamingEngine] Camera error: {}", e);
                        return;
                    }
                }
            }
            VideoSource::Screen => {
                (input_w, input_h) = (config.camera_width, config.camera_height);
                match ScreenCapture::new(config.monitor_index, input_w, input_h, config.fps) {
                    Ok(c) => {
                        log::info!("[StreamingEngine] Screen {}x{}", input_w, input_h);
                        video_source = Box::new(c);
                    }
                    Err(e) => {
                        log::error!("[StreamingEngine] Screen error: {}", e);
                        return;
                    }
                }
            }
        }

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
            config.video_bitrate_kbps,
        ) {
            Ok(e) => e,
            Err(e) => {
                log::error!("[StreamingEngine] Video encoder error: {}", e);
                return;
            }
        };

        let audio_sr = match (&mic, &desktop_audio) {
            (Some(m), _) => m.sample_rate(),
            #[cfg(target_os = "windows")]
            (_, Some(d)) => d.sample_rate(),
            _ => config.audio_sample_rate,
        };

        let mut audio_enc = match encoder::AudioEncoder::new(
            audio_sr,
            config.audio_channels,
            config.audio_bitrate_kbps,
        ) {
            Ok(e) => e,
            Err(e) => {
                log::error!("[StreamingEngine] Audio encoder error: {}", e);
                return;
            }
        };

        let frame_interval =
            std::time::Duration::from_nanos(1_000_000_000 / config.fps as u64);
        let mut next_frame_time = Instant::now();
        let mut frame_count: u64 = 0;
        let mut audio_packet_count: u64 = 0;
        let mut last_stats = Instant::now();

        log::info!(
            "[StreamingEngine] Starting {}x{} -> {}x{} @{}fps",
            input_w,
            input_h,
            config.output_width,
            config.output_height,
            config.fps
        );

        while running.load(Ordering::Relaxed) {
            let now = Instant::now();

            // video capture + encode
            if now >= next_frame_time {
                match video_source.grab() {
                    Ok(Some(frame)) => match video_enc.encode(&frame) {
                        Ok(packets) => {
                            for pkt in &packets {
                                let _ = primary.push_video(
                                    &pkt.data,
                                    pkt.timestamp_ms as u32,
                                    pkt.is_keyframe,
                                );
                                if let Some(s) = secondary.as_mut() {
                                    let _ = s.push_video(
                                        &pkt.data,
                                        pkt.timestamp_ms as u32,
                                        pkt.is_keyframe,
                                    );
                                }
                            }
                            frame_count += 1;
                        }
                        Err(e) => log::error!("[VideoEncoder] {}", e),
                    },
                    Ok(None) => {}
                    Err(e) => log::error!("[VideoSource] {}", e),
                }
                next_frame_time = now + frame_interval;
            }

            // encode mic audio
            if let Some(m) = mic.as_mut() {
                Self::encode_and_push_audio(
                    m,
                    &mut audio_enc,
                    &mut primary,
                    &mut secondary,
                    &mut audio_packet_count,
                );
            }

            // encode desktop audio
            #[cfg(target_os = "windows")]
            if let Some(d) = desktop_audio.as_mut() {
                Self::encode_and_push_audio(
                    d,
                    &mut audio_enc,
                    &mut primary,
                    &mut secondary,
                    &mut audio_packet_count,
                );
            }

            // log stats
            let elapsed = last_stats.elapsed().as_secs_f64();
            if elapsed >= 2.0 {
                log::info!(
                    "[StreamingEngine] Video: {:.1}fps | Audio: {:.1}/s | Elapsed {}s",
                    frame_count as f64 / elapsed,
                    audio_packet_count as f64 / elapsed,
                    start_time.elapsed().as_secs(),
                );
                frame_count = 0;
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
        video_source.stop();
        if let Some(m) = mic.as_mut() {
            m.stop();
        }
        #[cfg(target_os = "windows")]
        if let Some(d) = desktop_audio {
            d.stop();
        }
        primary.disconnect();
        if let Some(s) = secondary.as_mut() {
            s.disconnect();
        }
        log::info!("[StreamingEngine] Stopped");
    }

    fn encode_and_push_audio(
        source: &mut dyn AudioGrabber,
        enc: &mut encoder::AudioEncoder,
        primary: &mut pusher::RtmpPusher,
        secondary: &mut Option<pusher::RtmpPusher>,
        counter: &mut u64,
    ) {
        match source.grab_packets() {
            Ok(packets) => {
                for pkt in &packets {
                    match enc.encode_raw_aac(&pkt.data) {
                        Ok(aac_packets) => {
                            for apkt in &aac_packets {
                                let _ = primary.push_audio(&apkt.data, apkt.timestamp_ms as u32);
                                if let Some(s) = secondary.as_mut() {
                                    let _ = s.push_audio(&apkt.data, apkt.timestamp_ms as u32);
                                }
                            }
                            *counter += 1;
                        }
                        Err(e) => log::error!("[AudioEncoder] {}", e),
                    }
                }
            }
            Err(e) => log::error!("[AudioSource] {}", e),
        }
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
}
