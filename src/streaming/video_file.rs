//! 本地视频文件解码器（后台线程）
//!
//! 同时解出：
//! - 视频帧 → BGRA 原始字节（VideoFrame），供预览合成 + 推流共享画布
//! - 音频帧 → 交错 f32 PCM（EncodedPacket.data 用 f32 字节），供 MixerBus 混音
//!
//! 支持循环播放：到文件尾时 seek 0 重新解码。音画均以解码时间戳节流，避免跑太快。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ffmpeg_next as ffmpeg;
use ffmpeg::format::{input, Pixel};
use ffmpeg::media::Type;
use ffmpeg::software::scaling::{context::Context as Scaler, flag::Flags as ScalerFlags};
use ffmpeg::util::frame::video::Video as VideoFrameFF;
use ffmpeg::codec::decoder::Audio as AudioDecoder;

use super::{EncodedPacket, PacketKind, StreamingError, VideoFrame};
use super::traits::AudioGrabber;

/// 共享的视频最新帧（与 CamPreview 一致的模式）
pub type SharedVideo = Arc<Mutex<Option<Arc<VideoFrame>>>>;
/// 共享的音频 PCM 队列（供 MixerBus 的 grab_packets 拉取）
pub type SharedAudio = Arc<Mutex<Vec<super::EncodedPacket>>>;

/// 音频队列容量上限（内存泄漏修复，2026-12-19）。
///
/// 此队列唯一的消费点是 `VideoAudioGrabber::grab_packets`，仅在推流引擎运行时由
/// MixerBus 调用。未推流时解码线程持续 push，队列只增不减 —— 实测 40 分钟涨到
/// 7.5GB（AAC 44.1kHz/2ch ≈ 8KB/帧 × 43 帧/秒 ≈ 3.4MB/s），是内存暴涨的主因。
///
/// 推流时 MixerBus 每帧 drain，队列常年维持在个位数，远低于此上限，故对推流零影响；
/// 仅未推流时触顶，此时丢弃最旧的一半（音频宁可丢旧、不可延迟积压），把内存封顶在
/// ~2MB（256 帧 × 8KB）。批量丢弃而非逐帧，摊薄 Vec::drain 的元素搬移开销。
const AUDIO_QUEUE_CAP: usize = 256;

/// 暴露给 UI 与推流引擎的解码器句柄（克隆共享同一份解码状态）
#[derive(Clone)]
pub struct VideoFileHandle {
    pub video: SharedVideo,
    pub updated: Arc<AtomicBool>,
    pub audio: SharedAudio,
    pub audio_rate: u32,
    pub audio_channels: u16,
    /// 当前解码的路径与循环状态（供 UI 判断是否需重启解码）
    pub path: String,
    pub loop_play: bool,
    stop: Arc<AtomicBool>,
}

impl VideoFileHandle {
    pub fn stop(&self) { self.stop.store(true, Ordering::Relaxed); }
}

/// 本地视频音源描述符（可 Clone/Serialize，放入 StreamingConfig）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VideoAudioSource {
    pub rate: u32,
    pub channels: u16,
    pub id: String,
    #[serde(skip)]
    pub queue: Option<SharedAudio>,
}

/// 本地视频音源：实现 AudioGrabber，供推流引擎接入 MixerBus。
/// 持有解码线程写入的共享 PCM 队列，grab_packets 时 drain 出来。
pub struct VideoAudioGrabber {
    queue: SharedAudio,
    rate: u32,
    channels: u16,
    id: String,
}

impl VideoAudioGrabber {
    pub fn new(src: &VideoAudioSource) -> Option<Self> {
        src.queue.as_ref().map(|q| Self {
            queue: q.clone(), rate: src.rate, channels: src.channels, id: src.id.clone(),
        })
    }
}

impl AudioGrabber for VideoAudioGrabber {
    fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError> {
        Ok(self.queue.lock().unwrap().drain(..).collect())
    }
    fn stop(&mut self) {}
    fn sample_rate(&self) -> u32 { self.rate }
    fn channels(&self) -> u16 { self.channels }
    fn source_id(&self) -> &str { &self.id }
}

/// 启动一个本地视频解码线程，返回共享句柄。
pub fn spawn_video_file(path: String, loop_play: bool) -> Result<VideoFileHandle, StreamingError> {
    // 先探测音频参数（供句柄暴露），失败则视为无音轨
    let mut ictx = input(&path).map_err(|e| StreamingError::Ffmpeg(format!("open {}: {}", path, e)))?;
    let vstream = ictx.streams().best(Type::Video).ok_or_else(|| StreamingError::Ffmpeg("no video stream".into()))?;
    let vidx = vstream.index();
    let astream = ictx.streams().best(Type::Audio);
    let aidx = astream.as_ref().map(|s| s.index());
    let (audio_rate, audio_channels) = if let Some(a) = astream.as_ref() {
        let c = ffmpeg::codec::context::Context::from_parameters(a.parameters())
            .ok().and_then(|c| c.decoder().audio().ok());
        c.map(|d| (d.rate() as u32, d.channels() as u16)).unwrap_or((44100, 2))
    } else { (44100, 2) };
    drop(astream);
    drop(vstream);
    // 探测完重新打开（后台线程独立持有）
    drop(ictx);

    let video: SharedVideo = Arc::new(Mutex::new(None));
    let updated = Arc::new(AtomicBool::new(false));
    let audio: SharedAudio = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));

    let video_c = video.clone();
    let updated_c = updated.clone();
    let audio_c = audio.clone();
    let stop_c = stop.clone();
    let path_c = path.clone();

    std::thread::Builder::new()
        .name(format!("vfile-dec-{}", path))
        .spawn(move || {
            if let Err(e) = decode_loop(&path_c, loop_play, vidx, aidx, audio_rate, audio_channels,
                                        &video_c, &updated_c, &audio_c, &stop_c) {
                log::error!("[VideoFile] decode error: {}", e);
            }
            log::info!("[VideoFile] decode thread exiting: {}", path_c);
        })
        .map_err(|e| StreamingError::Ffmpeg(format!("spawn decode thread: {}", e)))?;

    Ok(VideoFileHandle {
        video, updated, audio, audio_rate, audio_channels,
        path, loop_play, stop,
    })
}

#[allow(clippy::too_many_arguments)]
fn decode_loop(
    path: &str,
    loop_play: bool,
    vidx: usize,
    aidx: Option<usize>,
    audio_rate: u32,
    audio_channels: u16,
    video: &SharedVideo,
    updated: &AtomicBool,
    audio: &SharedAudio,
    stop: &AtomicBool,
) -> Result<(), StreamingError> {
    let mut ictx = input(path).map_err(|e| StreamingError::Ffmpeg(format!("open {}: {}", path, e)))?;
    let vparam = ictx.streams().nth(vidx).ok_or_else(|| StreamingError::Ffmpeg("video stream gone".into()))?.parameters();
    let mut vdec = ffmpeg::codec::context::Context::from_parameters(vparam)
        .and_then(|c| c.decoder().video()).map_err(|e| StreamingError::Ffmpeg(format!("video decoder: {}", e)))?;
    let (vw, vh) = (vdec.width(), vdec.height());
    let mut scaler = Scaler::get(vdec.format(), vw, vh, Pixel::BGRA, vw, vh, ScalerFlags::BILINEAR)
        .map_err(|e| StreamingError::Ffmpeg(format!("scaler: {}", e)))?;

    let mut adec: Option<AudioDecoder> = if let Some(ai) = aidx {
        ictx.streams().nth(ai).and_then(|s| ffmpeg::codec::context::Context::from_parameters(s.parameters()).ok())
            .and_then(|c| c.decoder().audio().ok())
    } else { None };
    // 音频重采样器（源文件采样率/格式 → FLT 交错 f32），失败则直通（依赖源已是 FLT 或兼容）
    let mut ares = if let Some(d) = adec.as_ref() {
        let dst_layout = ffmpeg::channel_layout::ChannelLayout::default(audio_channels as i32);
        ffmpeg::software::resampling::Context::get(
            d.format(), d.channel_layout(), d.rate() as u32,
            ffmpeg::format::Sample::F32(ffmpeg::format::sample::Type::Packed), dst_layout, audio_rate,
        ).ok()
    } else { None };

    let play_start = Instant::now();
    let mut last_frame = Instant::now();
    // 目标帧间隔：30fps
    let frame_interval = Duration::from_millis(33);

    'outer: loop {
        if stop.load(Ordering::Relaxed) { break; }
        let mut got_frame = false;
        for (stream, packet) in ictx.packets() {
            if stop.load(Ordering::Relaxed) { break 'outer; }
            if stream.index() == vidx {
                if vdec.send_packet(&packet).is_ok() {
                    let mut decoded = VideoFrameFF::empty();
                    while vdec.receive_frame(&mut decoded).is_ok() {
                        let mut bgra = VideoFrameFF::empty();
                        if scaler.run(&decoded, &mut bgra).is_ok() {
                            let w = bgra.width() as u32;
                            let h = bgra.height() as u32;
                            //  copied 出 BGRA 字节（stride 可能 > w*4，需逐行拷贝）
                            let stride = bgra.stride(0) as usize;
                            let row_bytes = (w as usize) * 4;
                            let mut data = vec![0u8; row_bytes * h as usize];
                            let src = bgra.data(0);
                            for y in 0..h as usize {
                                let s = y * stride;
                                let d = y * row_bytes;
                                data[d..d + row_bytes].copy_from_slice(&src[s..s + row_bytes]);
                            }
                            // 帧率节流：到点才发布，避免快速解码冲漫画布
                            let now = Instant::now();
                            if now.duration_since(last_frame) >= frame_interval {
                                *video.lock().unwrap() = Some(Arc::new(VideoFrame {
                                    data, width: w, height: h,
                                    timestamp_ms: play_start.elapsed().as_millis() as u64,
                                }));
                                updated.store(true, Ordering::Relaxed);
                                last_frame = now;
                                got_frame = true;
                            }
                        }
                    }
                }
            } else if Some(stream.index()) == aidx {
                if let Some(dec) = adec.as_mut() {
                    if dec.send_packet(&packet).is_ok() {
                        let mut frame = ffmpeg::util::frame::audio::Audio::empty();
                        while dec.receive_frame(&mut frame).is_ok() {
                            let samples: Vec<f32> = if let Some(r) = ares.as_mut() {
                                let mut out = ffmpeg::util::frame::audio::Audio::empty();
                                if r.run(&frame, &mut out).is_ok() {
                                    bytemuck::cast_slice(out.data(0)).to_vec()
                                } else { continue }
                            } else {
                                bytemuck::cast_slice(frame.data(0)).to_vec()
                            };
                            if !samples.is_empty() {
                                let data = bytemuck::cast_slice(&samples).to_vec();
                                let mut q = audio.lock().unwrap();
                                // 未推流时无人 drain，队列会无限增长（实测 40 分钟 7.5GB）。
                                // 触顶后丢弃最旧的一半：推流时队列被 MixerBus 持续 drain、
                                // 远低于上限，此分支不会触发，对推流音频零影响。
                                if q.len() >= AUDIO_QUEUE_CAP {
                                    q.drain(..AUDIO_QUEUE_CAP / 2);
                                }
                                q.push(EncodedPacket {
                                    data, is_keyframe: false,
                                    timestamp_ms: 0,
                                    kind: PacketKind::Audio,
                                });
                            }
                        }
                    }
                }
            }
        }
        // 每轮结束 flush
        let mut decoded = VideoFrameFF::empty();
        while vdec.receive_frame(&mut decoded).is_ok() {}
        let _ = got_frame;

        if !loop_play { break; }
        // 循环：seek 回开头（avformat_seek_file 用时间戳 0，range 0..MAX）
        if ictx.seek(0, 0..i64::MAX).is_err() { break; }
        vdec.flush();
        if let Some(d) = adec.as_mut() { d.flush(); }
    }
    Ok(())
}
