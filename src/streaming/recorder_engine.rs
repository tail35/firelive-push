//! 独立录制引擎（解耦直播）。
//!
//! 与 `StreamingEngine` 的关系：直播引擎也能录制（旁路直播包），但录制被绑在直播会话内。
//! 本引擎让「仅录制、不开播」也能工作——它跑在独立线程，自行从共享画布取帧、自行开
//! 音源采集+混音+编码，把包写进 .ts 中间文件，停止时 remux 到目标格式。
//!
//! 设计约束：
//! - 画布 `LiveCanvas` 全进程唯一、只读取，绝不二次采集摄像头/屏幕（与直播引擎一致）。
//! - 仅在「未开播」时被 `PcpushApp::toggle_record` 启动；开播时由直播引擎托管录制，二者
//!   不会同时跑，故不存在音源被两边重复打开的冲突。
//! - 独立录制始终「自定义编码」（自带视频/音频编码器），不依赖任何直播编码器上下文。

use crate::streaming::capture::{MicCapture, SyntheticTone};
use crate::streaming::encoder::{AudioEncoder, VideoEncoder};
use crate::streaming::mixer::{AudioGainState, MixerBus};
use crate::streaming::recorder;
use crate::streaming::traits::AudioGrabber;
use crate::streaming::{init_ffmpeg, LiveCanvas, RecordingParams, StreamingConfig, StreamingError, VideoFrame};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// 独立录制引擎（后台线程）。`running` 为 false 时线程在收尾后退出。
pub struct RecorderEngine {
    running: Arc<AtomicBool>,
    _handle: Option<JoinHandle<()>>,
}

impl RecorderEngine {
    /// 启动独立录制线程。画布与混音增益表由 UI 侧共享传入（只读引用，不拥有设备）。
    pub fn start(
        canvas: Arc<LiveCanvas>,
        audio_gain: Arc<Mutex<AudioGainState>>,
        rec: RecordingParams,
        config: StreamingConfig,
    ) -> Result<Self, StreamingError> {
        init_ffmpeg()?;
        let running = Arc::new(AtomicBool::new(true));
        let r = running.clone();
        let handle = thread::spawn(move || {
            recorder_main_loop(canvas, audio_gain, rec, config, r);
        });
        Ok(Self { running, _handle: Some(handle) })
    }

    /// 请求停止并在超时内 join 工作线程，返回是否成功回收（false=超时）。
    /// 回收成功才会释放录制线程持有的 .ts muxer / 编码器 / 音源等内存。
    pub fn stop_and_join(&mut self, timeout: Duration) -> bool {
        self.running.store(false, Ordering::Relaxed);
        if let Some(h) = self._handle.take() {
            crate::streaming::join_with_timeout(h, timeout)
        } else {
            true
        }
    }
}

/// 独立录制主循环：读共享画布→录制专属编码器→写 .ts；采集混音→录制专属音频编码器→写 .ts。
/// 全程不推 RTMP。录制开关由 `rec.flag`（与 UI 共享的 AtomicBool）的边沿驱动。
fn recorder_main_loop(
    canvas: Arc<LiveCanvas>,
    audio_gain: Arc<Mutex<AudioGainState>>,
    rec: RecordingParams,
    config: StreamingConfig,
    running: Arc<AtomicBool>,
) {
    log::info!(
        "[RecorderEngine] 启动（独立录制，{}x{} @{}fps）",
        config.output_width,
        config.output_height,
        config.fps
    );
    let start_time = Instant::now();
    let (input_w, input_h) = (config.output_width, config.output_height);

    // 录制专属编码器（始终自定义编码：使用录制参数页的视频/音频编码设置）。
    let mut video_enc = match VideoEncoder::new(
        input_w,
        input_h,
        config.output_width,
        config.output_height,
        config.fps,
        rec.video.clone(),
        rec.video_bitrate_kbps,
    ) {
        Ok(e) => e,
        Err(e) => {
            log::error!("[RecorderEngine] 视频编码器错误: {}", e);
            return;
        }
    };
    let mut audio_enc = match AudioEncoder::new(rec.audio_encoder.as_str(), config.audio_sample_rate, config.audio_channels, rec.audio_bitrate_kbps) {
        Ok(e) => e,
        Err(e) => {
            log::error!("[RecorderEngine] 音频编码器错误: {}", e);
            return;
        }
    };

    // 音源：独立录制自行打开（未开播时直播引擎不在跑，无重复占用冲突）。
    let mut mic = match MicCapture::new(config.microphone_device.as_deref(), config.audio_channels) {
        Ok(m) => Some(m),
        Err(e) => {
            log::warn!("[RecorderEngine] Mic error: {}", e);
            None
        }
    };
    #[cfg(target_os = "windows")]
    let mut desktop_audio = if config.desktop_audio {
        match crate::streaming::desktop_audio::DesktopAudioCapture::new(config.audio_sample_rate, config.audio_channels) {
            Ok(d) => {
                log::info!("[RecorderEngine] Desktop audio {}Hz", d.sample_rate());
                Some(d)
            }
            Err(e) => {
                log::warn!("[RecorderEngine] Desktop audio error: {}", e);
                None
            }
        }
    } else {
        None
    };
    #[cfg(not(target_os = "windows"))]
    let mut desktop_audio: Option<()> = None;

    let mut mixer = MixerBus::new(config.audio_sample_rate, config.audio_channels);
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
        Some(SyntheticTone::new(config.audio_sample_rate, config.audio_channels))
    } else {
        None
    };

    let mut recorder: Option<recorder::Recorder> = None;
    let mut was_recording = false;
    let frame_interval = Duration::from_nanos(1_000_000_000 / config.fps as u64);
    let mut next_frame_time = Instant::now();

    while running.load(Ordering::Relaxed) {
        let now = Instant::now();

        // ── 录制开关边沿检测：上升沿开录，下降沿停止+remux ──
        let rec_on = rec.flag.load(Ordering::Relaxed);
        if rec_on && !was_recording {
            let (ts_path, target_path) = recorder::make_recording_paths(&rec.out_dir, &rec.target_format);
            let ffmt = recorder::ffmpeg_format_of(&rec.target_format);
            match recorder::Recorder::start(&ts_path, &target_path, ffmt, video_enc.context(), Some(audio_enc.context())) {
                Ok(rec2) => {
                    recorder = Some(rec2);
                    log::info!(
                        "[RecorderEngine] 录制已启动（视频={} 音频={}）",
                        rec.video_enc_mode, rec.audio_enc_mode
                    );
                }
                Err(e) => log::error!("[RecorderEngine] 启动失败：{}", e),
            }
        } else if !rec_on && was_recording {
            finalize_recorder(&mut recorder, &mut video_enc, &mut audio_enc);
        }
        was_recording = rec_on;

        // 视频：读共享画布（绝不二次采集设备）→ 录制专属编码器 → 写 .ts
        // 按固定节奏（config.fps）每 tick 编码「画布当前最新帧」：不再用版本号门控，
        // 避免画布发布时钟与录制时钟相位漂移导致掉帧（实测仅 ~21fps、音视频逐渐不同步）。
        // 画布发布节奏 = output_fps = config.fps，二者同频，正常态每 tick 拿到新帧；
        // 偶尔相位错位时编码到上一帧（重复帧）也比丢帧好，可保证 fps 与音视频同步。
        // 首帧 PTS 由 start_time 起算，消除此前开头 ~2.4s 视频晚于音频的同步瑕疵。
        if now >= next_frame_time {
            if let Some((bgra, w, h)) = canvas.latest() {
                let frame = VideoFrame {
                    data: (*bgra).clone(),
                    width: w,
                    height: h,
                    timestamp_ms: start_time.elapsed().as_millis() as u64,
                };
                match video_enc.encode(&frame) {
                    Ok(packets) => {
                        if let Some(rec2) = recorder.as_mut() {
                            for pkt in &packets {
                                let _ = rec2.write_video(&pkt.data, pkt.timestamp_ms as u32, pkt.is_keyframe);
                            }
                        }
                    }
                    Err(e) => log::error!("[RecorderEngine] 视频编码：{}", e),
                }
            }
            next_frame_time = now + frame_interval;
        }

        // 音频：采集+混音 → 录制专属音频编码器 → 写 .ts
        if mic.is_some() || desktop_audio.is_some() || synth.is_some() {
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
            let gs = audio_gain.lock().unwrap();
            if let Some(mixed) = mixer.mix_once(&mut srcs, &gs, audio_enc.frame_samples()) {
                match audio_enc.encode_raw_aac(&mixed) {
                    Ok(aac) => {
                        if let Some(rec2) = recorder.as_mut() {
                            for apkt in &aac {
                                let _ = rec2.write_audio(&apkt.data, apkt.timestamp_ms as u32);
                            }
                        }
                    }
                    Err(e) => log::error!("[RecorderEngine] 音频编码：{}", e),
                }
            }
        }

        let sleep = next_frame_time.saturating_duration_since(Instant::now());
        thread::sleep(sleep);
    }

    // cleanup：若线程因 running=false 退出时仍在录制，收尾（flush 尾部包 + remux）。
    if recorder.is_some() {
        finalize_recorder(&mut recorder, &mut video_enc, &mut audio_enc);
    }
    log::info!("[RecorderEngine] 停止");
}

/// flush 录制专属编码器尾部包后写进 muxer，再 finalize（写 trailer + remux 到目标格式 + 删 .ts）。
fn finalize_recorder(
    recorder: &mut Option<recorder::Recorder>,
    video_enc: &mut VideoEncoder,
    audio_enc: &mut AudioEncoder,
) {
    if let Some(mut rec) = recorder.take() {
        if let Ok(rp) = video_enc.flush() {
            for p in &rp {
                let _ = rec.write_video(&p.data, p.timestamp_ms as u32, p.is_keyframe);
            }
        }
        if let Ok(rap) = audio_enc.flush() {
            for p in &rap {
                let _ = rec.write_audio(&p.data, p.timestamp_ms as u32);
            }
        }
        if let Err(e) = rec.finalize() {
            log::error!("[RecorderEngine] 停止/转换失败：{}", e);
        }
    }
}
