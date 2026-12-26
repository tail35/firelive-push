//! 本地视频文件解码器（后台线程）
//!
//! 同时解出：
//! - 视频帧 → BGRA 原始字节（VideoFrame），供预览合成 + 推流共享画布
//! - 音频帧 → 交错 f32 PCM（EncodedPacket.data 用 f32 字节），供 MixerBus 混音
//!
//! 支持循环播放：到文件尾时 seek 0 重新解码。音画均以解码时间戳节流，避免跑太快。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ffmpeg_next as ffmpeg;
use ffmpeg::format::{input, Pixel};
use ffmpeg::media::Type;
use ffmpeg::software::scaling::{context::Context as Scaler, flag::Flags as ScalerFlags};
use ffmpeg::util::frame::video::Video as VideoFrameFF;
use ffmpeg::codec::decoder::Audio as AudioDecoder;

use super::{EncodedPacket, PacketKind, StreamingError, VideoFrame};
use super::audio_level::AudioLevel;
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
    /// 源文件是否带音轨（无音轨时 audio_rate/audio_channels 仍为探测默认值，须以此字段为准）
    pub has_audio: bool,
    /// 解码线程实时写入的双声道电平（未推流时也随解码刷新，供混音器 dB 栏显示）
    pub audio_level: Arc<Mutex<AudioLevel>>,
    /// 源文件平均帧率（诊断 / 预览节奏核对用）。
    pub source_fps: f64,
    /// 当前解码的路径与循环状态（供 UI 判断是否需重启解码）
    pub path: String,
    pub loop_play: bool,
    /// 已发布到预览/推流共享画布的视频帧数（诊断用，单调递增）。
    pub published_frames: Arc<AtomicU64>,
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
    // 源视频节奏：avg_frame_rate（如 30000/1001）优先，r_frame_rate 兜底；time_base 用于 PTS→ms。
    let avg_fps = vstream.avg_frame_rate();
    let r_fps = vstream.rate();
    let fps = if avg_fps.0 > 0 && avg_fps.1 > 0 { avg_fps } else { r_fps };
    let tb = vstream.time_base();
    let source_frames = vstream.frames();
    let source_fps = if fps.1 != 0 { fps.0 as f64 / fps.1 as f64 } else { 30.0 };
    log::info!(
        "[VideoFile] source fps={}/{} ({:.3} fps) time_base={}/{} frames={} duration={} start_pts={}",
        fps.0, fps.1, source_fps,
        tb.0, tb.1, source_frames, vstream.duration(), vstream.start_time()
    );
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
    let audio_level: Arc<Mutex<AudioLevel>> = Arc::new(Mutex::new(AudioLevel::default()));
    let has_audio = aidx.is_some();
    let stop = Arc::new(AtomicBool::new(false));
    let published_frames = Arc::new(AtomicU64::new(0));

    let video_c = video.clone();
    let updated_c = updated.clone();
    let audio_c = audio.clone();
    let audio_level_c = audio_level.clone();
    let stop_c = stop.clone();
    let published_c = published_frames.clone();
    let path_c = path.clone();

    std::thread::Builder::new()
        .name(format!("vfile-dec-{}", path))
        .spawn(move || {
            if let Err(e) = decode_loop(&path_c, loop_play, vidx, aidx, audio_rate, audio_channels,
                                        (fps.0, fps.1), (tb.0, tb.1),
                                        &video_c, &updated_c, &audio_c, &audio_level_c,
                                        &published_c, &stop_c) {
                log::error!("[VideoFile] decode error: {}", e);
            }
            log::info!("[VideoFile] decode thread exiting: {}", path_c);
        })
        .map_err(|e| StreamingError::Ffmpeg(format!("spawn decode thread: {}", e)))?;

    Ok(VideoFileHandle {
        video, updated, audio, audio_rate, audio_channels, has_audio, audio_level,
        source_fps, path, loop_play, published_frames, stop,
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
    fps: (i32, i32),
    time_base: (i32, i32),
    video: &SharedVideo,
    updated: &AtomicBool,
    audio: &SharedAudio,
    audio_level: &Arc<Mutex<AudioLevel>>,
    published: &AtomicU64,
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

    // ── 按「源时间」而不是「固定 30fps」驱动播放 ────────────────────────────
    // 旧实现：demux 全速跑，只有距上次发布 >=33ms 才发布 → 24fps 源被压成
    // 约 30fps 播放（实测 24fps 源跑出 28fps，≈1.17x 快进）。
    // 新实现：优先按帧 PTS（time_base 换算成毫秒）等到该帧的呈现时刻再发布；
    // PTS 不可用时退回源 avg_frame_rate 推导的精确帧间隔（如 30000/1001）。
    let fps_hint = if fps.0 > 0 && fps.1 > 0 { fps.0 as f64 / fps.1 as f64 } else { 30.0 };
    let frame_interval = if fps.0 > 0 && fps.1 > 0 {
        Duration::from_nanos((1_000_000_000u128 * fps.1 as u128 / fps.0 as u128).max(1) as u64)
    } else {
        Duration::from_millis(33)
    };
    let tb_scale = if time_base.1 != 0 { time_base.0 as f64 / time_base.1 as f64 } else { 0.0 };
    log::info!(
        "[VideoFile] pacing enabled: frame_interval={:?} ({:.3}fps) time_base={}/{}",
        frame_interval, fps_hint, time_base.0, time_base.1
    );

    let mut video_base_pts: Option<i64> = None;
    let mut video_epoch = Instant::now();
    let mut fallback_next = Instant::now();
    let mut audio_epoch = Instant::now();
    let mut audio_samples_played: u64 = 0;
    // 媒体源电平统计（入队前计算，未推流时队列触顶丢弃旧帧也不影响 dB 条）
    let mut lr = [(0.0f64, 0.0f32, 0usize); 2];
    let mut meter_last_flush = Instant::now();
    let meter_ch = audio_channels.max(1) as usize;
    /// PTS 缺失时的媒体位置估算（按源帧间隔累计），仅用于日志诊断。
    let mut fallback_frames: u64 = 0;
    let mut loops = 0u32;
    // 发布速率诊断窗口（每 2s 一行）：源 fps vs 发布 fps，speed 应为 1.00x。
    let mut stat_start = Instant::now();
    let mut stat_published: u64 = 0;

    'outer: loop {
        if stop.load(Ordering::Relaxed) { break; }
        let mut got_frame = false;
        for (stream, packet) in ictx.packets() {
            if stop.load(Ordering::Relaxed) { break 'outer; }
            if stream.index() == vidx {
                if vdec.send_packet(&packet).is_ok() {
                    let mut decoded = VideoFrameFF::empty();
                    while vdec.receive_frame(&mut decoded).is_ok() {
                        // 取帧的实际呈现时间戳（stream time_base），用于按源节奏发布。
                        let frame_pts = decoded.timestamp();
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

                            // 计算该帧应发布的时刻：PTS 相对首帧的偏移，映射到墙钟。
                            let mut media_ms = 0u64;
                            let mut target = fallback_next;
                            let mut used_pts = false;
                            if tb_scale > 0.0 {
                                if let Some(pts) = frame_pts {
                                    if video_base_pts.is_none() {
                                        video_base_pts = Some(pts);
                                        video_epoch = Instant::now();
                                    }
                                    let delta_ms = (pts - video_base_pts.unwrap()) as f64
                                        * tb_scale * 1000.0;
                                    if delta_ms >= 0.0 && delta_ms < 60_000.0 {
                                        media_ms = delta_ms as u64;
                                        target = video_epoch + Duration::from_secs_f64(delta_ms / 1000.0);
                                        used_pts = true;
                                    }
                                }
                            }
                            // 异常大跳（seek/坏 PTS）直接重同步，避免睡死或瞬间放完。
                            if target > Instant::now() + Duration::from_secs(2) {
                                log::warn!("[VideoFile] pts jump {:.0}ms, resync pace clock", media_ms as f64);
                                video_base_pts = None;
                                video_epoch = Instant::now();
                                media_ms = 0;
                                target = video_epoch;
                            }
                            sleep_until(target, stop);
                            fallback_next = Instant::now() + frame_interval;
                            if !used_pts {
                                media_ms = (fallback_frames as f64 * frame_interval.as_secs_f64()
                                    * 1000.0) as u64;
                                fallback_frames += 1;
                            }

                            *video.lock().unwrap() = Some(Arc::new(VideoFrame {
                                data, width: w, height: h,
                                // timestamp_ms 现在表示「源媒体时间」，可用于日志/同步诊断。
                                timestamp_ms: media_ms,
                            }));
                            updated.store(true, Ordering::Relaxed);
                            published.fetch_add(1, Ordering::Relaxed);
                            stat_published += 1;
                            got_frame = true;

                            // 每 2s 输出一次实际发布节奏，speed≈1.00 即与源帧率一致。
                            let elapsed = stat_start.elapsed().as_secs_f64();
                            if elapsed >= 2.0 {
                                let actual = stat_published as f64 / elapsed;
                                log::info!(
                                    "[VideoFile] pace: source={:.2}fps published={:.2}fps speed={:.2}x pos={}ms total={} audio_queue={}",
                                    fps_hint, actual, actual / fps_hint.max(0.001), media_ms,
                                    published.load(Ordering::Relaxed),
                                    audio.lock().map(|q| q.len()).unwrap_or(0)
                                );
                                stat_start = Instant::now();
                                stat_published = 0;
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
                                // 交错 f32 PCM 拆 L/R 累计电平（入队前计算，未推流时也实时跳动）
                                for frame in samples.chunks(meter_ch) {
                                    let l = frame[0];
                                    let r = frame.get(1).copied().unwrap_or(l);
                                    AudioLevel::accumulate_lr(&mut lr, l, r);
                                }
                                if meter_last_flush.elapsed() >= Duration::from_millis(30) {
                                    AudioLevel::flush_lr(audio_level, lr);
                                    lr = [(0.0, 0.0, 0); 2];
                                    meter_last_flush = Instant::now();
                                }
                                // 音频同样按真实时间入队，避免全速解码导致音画错位。
                                let target = audio_epoch + Duration::from_secs_f64(
                                    audio_samples_played as f64 / audio_rate.max(1) as f64,
                                );
                                if target > Instant::now() + Duration::from_secs(2) {
                                    audio_epoch = Instant::now();
                                    audio_samples_played = 0;
                                }
                                sleep_until(target, stop);
                                audio_samples_played += (samples.len() / audio_channels.max(1) as usize) as u64;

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
        loops += 1;
        // ★ 循环播放必须重置播放时钟：否则下一轮 PTS 从 0 开始，target 落在过去，
        //   会瞬间把整段视频放完（表现为「预览速度飞快」）。
        video_base_pts = None;
        video_epoch = Instant::now();
        fallback_next = Instant::now();
        audio_epoch = Instant::now();
        audio_samples_played = 0;
        fallback_frames = 0;
        log::info!("[VideoFile] loop #{}: seek to start, pace clock reset", loops);
    }
    Ok(())
}

/// 可中断的定时等待：分段 sleep，保证用户停止解码时能立刻退出。
fn sleep_until(target: Instant, stop: &AtomicBool) {
    loop {
        let now = Instant::now();
        if now >= target || stop.load(Ordering::Relaxed) { break; }
        std::thread::sleep((target - now).min(Duration::from_millis(20)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::thread;

    /// 诊断：实测「源 fps vs 发布 fps」。路径可用 VIDEO_FPS_PROBE 环境变量覆盖。
    /// 运行：cargo test --features live video_file::tests::probe_playback_pace -- --nocapture
    #[test]
    fn probe_playback_pace() {
        crate::logging::init_logging();
        if let Err(e) = crate::streaming::init_ffmpeg() {
            eprintln!("init_ffmpeg failed: {e}");
            return;
        }
        let path = std::env::var("VIDEO_FPS_PROBE")
            .unwrap_or_else(|_| r"D:\work\weimiao\saas-live\c.mp4".to_string());
        if !Path::new(&path).exists() {
            eprintln!("probe video not found: {path}");
            return;
        }
        let h = spawn_video_file(path.clone(), false).expect("spawn_video_file");
        let started = Instant::now();
        thread::sleep(Duration::from_secs(7));
        let secs = started.elapsed().as_secs_f64();
        let total = h.published_frames.load(Ordering::Relaxed);
        let measured = total as f64 / secs;
        let speed = measured / h.source_fps.max(0.001);
        log::info!(
            "[VideoFileTest] path={} elapsed={:.2}s published={} source_fps={:.2} measured_fps={:.2} speed={:.3}x",
            path, secs, total, h.source_fps, measured, speed
        );
        h.stop();
        // 修复前 24fps 源实测 ≈28fps（1.17x）；修复后必须回到 1.00x ±10%。
        assert!(
            (0.90..=1.10).contains(&speed),
            "playback speed {:.3}x deviates from source fps {:.2}",
            speed, h.source_fps
        );
    }
}
