//! 录制器：把推流已编码的 H.264/AAC 包旁路写入 .ts 中间文件（崩溃安全、无需回写头部），
//! 停止录制时把 .ts 无损 remux 到目标格式（MP4/MKV/FLV/TS），再删除中间 .ts。
//!
//! 设计要点（与用户确认）：
//! - 录制过程中无论最终选什么格式，统一先写 mpegts 中间文件；停止时再转换，避免直接写
//!   MP4 中途崩溃导致文件损坏（OBS 式安全录制）。
//! - 「使用直播编码器」模式：直接封装直播已转码输出流（旁路直播包）。
//! - 「自定义编码」模式：录制专属编码器二次编码（由引擎在启动录制时创建第二套编码器）。
//! - 转换用同目录 ffmpeg.exe 做 `-c copy` 无损重封装（ffmpeg bin 目录 init_ffmpeg 已定位
//!   并加入进程 PATH）；目标为 TS 时直接重命名，无需转换。

use crate::streaming::StreamingError;
use chrono::Local;
use ffmpeg_next as ffmpeg;
use ffmpeg::codec;
use ffmpeg::format;
use ffmpeg::Packet;
use ffmpeg::Rational;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 录制中间文件格式固定为 mpegts。
const TS_FORMAT: &str = "mpegts";

/// 录制参数页“录制格式”显示名 → (ffmpeg 封装格式名, 文件扩展名)。
fn target_format_info(fmt: &str) -> (&'static str, &'static str) {
    match fmt.to_uppercase().as_str() {
        "MP4" => ("mp4", "mp4"),
        "MKV" => ("matroska", "mkv"),
        "FLV" => ("flv", "flv"),
        _ => ("mpegts", "ts"), // TS：直接重命名，无需 remux
    }
}

/// 依据输出目录与目标格式生成中间 .ts 路径与最终文件路径。
/// 文件名用本地时间 `YYYY-MM-DD-HH.MM.SS.mmm`（点号分隔，因 Windows 文件名禁含冒号），可读且唯一。
pub fn make_recording_paths(out_dir: &Path, target_format: &str) -> (PathBuf, PathBuf) {
    let (_ff, ext) = target_format_info(target_format);
    let now = Local::now();
    let stamp = format!("{}.{:03}", now.format("%Y-%m-%d-%H.%M.%S"), now.timestamp_subsec_millis());
    (
        out_dir.join(format!("{}.ts", stamp)),
        out_dir.join(format!("{}.{}", stamp, ext)),
    )
}

/// 录制格式显示名（MP4/MKV/FLV/TS）→ ffmpeg 封装格式名（mp4/matroska/flv/mpegts）。
pub fn ffmpeg_format_of(fmt: &str) -> &'static str {
    target_format_info(fmt).0
}

pub struct Recorder {
    muxer: format::context::Output,
    video_index: usize,
    audio_index: Option<usize>,
    ts_path: PathBuf,
    target_path: PathBuf,
    /// ffmpeg 封装格式名（mp4/matroska/flv/mpegts）
    target_ffmt: String,
    /// 视频/音频各自维护独立的最新 DTS，避免两路互相顶高导致单流内部非单调。
    last_video_dts: i64,
    last_audio_dts: i64,
    /// 第一个写入包的 ts_ms，作为全局时间基线。视频/音频都减去同一基线，
    /// 使录制文件 PTS 从 ~0 起（修复开播已久再录制时 PTS 绝对值过大、TS→MP4
    /// 拷贝后 fps/码率被算崩的问题），同时因两路共用同一基线，相对偏移不变 → 音画同步不破。
    epoch: Option<i64>,
}

impl Recorder {
    /// 打开 mpegts 中间文件 muxer。video_ctx/audio_ctx 是已打开的编码器上下文（其 codecpar
    /// 会被拷进 muxer，使最终文件含 SPS/PPS、AudioSpecificConfig）。
    pub fn start(
        ts_path: &Path,
        target_path: &Path,
        target_ffmt: &str,
        video_ctx: &codec::Context,
        audio_ctx: Option<&codec::Context>,
    ) -> Result<Self, StreamingError> {
        if let Some(parent) = ts_path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                log::warn!("[Recorder] 创建目录 {:?} 失败: {}", parent, e);
            }
        }
        ffmpeg::init().map_err(|e| StreamingError::Pusher(format!("[Recorder] ffmpeg::init: {}", e)))?;
        let mut output = format::output_as(ts_path, TS_FORMAT)
            .map_err(|e| StreamingError::Pusher(format!("[Recorder] 打开 TS muxer {} 失败: {}", ts_path.display(), e)))?;
        let mut vstream = output
            .add_stream_with(video_ctx)
            .map_err(|e| StreamingError::Pusher(format!("[Recorder] add video stream: {}", e)))?;
        vstream.set_time_base(Rational(1, 1000));
        let video_index = vstream.index();
        let audio_index = if let Some(ac) = audio_ctx {
            let mut astream = output
                .add_stream_with(ac)
                .map_err(|e| StreamingError::Pusher(format!("[Recorder] add audio stream: {}", e)))?;
            astream.set_time_base(Rational(1, 1000));
            Some(astream.index())
        } else {
            None
        };
        output
            .write_header()
            .map_err(|e| StreamingError::Pusher(format!("[Recorder] write_header: {}", e)))?;
        log::info!(
            "[Recorder] TS 录制开始 {:?}（video #{}, audio {:?}）→ 目标格式 {}",
            ts_path,
            video_index,
            audio_index,
            target_ffmt
        );
        Ok(Self {
            muxer: output,
            video_index,
            audio_index,
            ts_path: ts_path.to_path_buf(),
            target_path: target_path.to_path_buf(),
            target_ffmt: target_ffmt.to_string(),
            last_video_dts: 0,
            last_audio_dts: 0,
            epoch: None,
        })
    }

    pub fn write_video(&mut self, data: &[u8], ts_ms: u32, is_key: bool) -> Result<(), StreamingError> {
        if data.is_empty() {
            return Ok(());
        }
        if self.epoch.is_none() {
            self.epoch = Some(ts_ms as i64);
            log::info!("[Recorder] 视频时间戳归零基线 epoch={}ms", ts_ms);
        }
        let mut pkt = Packet::copy(data);
        pkt.set_stream(self.video_index);
        let rel = (ts_ms as i64) - self.epoch.unwrap();
        let ts = rel.max(self.last_video_dts);
        self.last_video_dts = ts;
        pkt.set_pts(Some(ts));
        pkt.set_dts(Some(ts));
        let tb = self
            .muxer
            .stream(self.video_index)
            .expect("video stream")
            .time_base();
        pkt.rescale_ts(Rational(1, 1000), tb);
        if is_key {
            pkt.set_flags(ffmpeg::codec::packet::Flags::KEY);
        }
        pkt.write(&mut self.muxer)
            .map_err(|e| StreamingError::Pusher(format!("[Recorder] 写视频包失败: {}", e)))?;
        Ok(())
    }

    pub fn write_audio(&mut self, data: &[u8], ts_ms: u32) -> Result<(), StreamingError> {
        let idx = match self.audio_index {
            Some(i) => i,
            None => return Ok(()),
        };
        if data.is_empty() {
            return Ok(());
        }
        if self.epoch.is_none() {
            self.epoch = Some(ts_ms as i64);
            log::info!("[Recorder] 音频时间戳归零基线 epoch={}ms", ts_ms);
        }
        let mut pkt = Packet::copy(data);
        pkt.set_stream(idx);
        let rel = (ts_ms as i64) - self.epoch.unwrap();
        let ts = rel.max(self.last_audio_dts);
        self.last_audio_dts = ts;
        pkt.set_pts(Some(ts));
        pkt.set_dts(Some(ts));
        let tb = self.muxer.stream(idx).expect("audio stream").time_base();
        pkt.rescale_ts(Rational(1, 1000), tb);
        pkt.write(&mut self.muxer)
            .map_err(|e| StreamingError::Pusher(format!("[Recorder] 写音频包失败: {}", e)))?;
        Ok(())
    }

    /// 停止录制：写 trailer，把 .ts 无损 remux 到目标格式（TS 目标直接重命名），最后删除中间 .ts。
    pub fn finalize(mut self) -> Result<(), StreamingError> {
        let ts = self.ts_path.clone();
        let target = self.target_path.clone();
        let ffmt = self.target_ffmt.clone();
        let _ = self.muxer.write_trailer();
        drop(self.muxer);
        if ffmt == "mpegts" {
            std::fs::rename(&ts, &target).map_err(|e| {
                StreamingError::Pusher(format!("[Recorder] 重命名 TS→{} 失败: {}", target.display(), e))
            })?;
            log::info!("[Recorder] 录制完成（TS）：{:?}", target);
            return Ok(());
        }
        log::info!("[Recorder] 开始转换为目标格式 {}", ffmt);
        remux_file(&ts, &target, &ffmt)?;
        let _ = std::fs::remove_file(&ts);
        log::info!("[Recorder] 录制完成：{:?}", target);
        Ok(())
    }
}

/// 定位 ffmpeg.exe（与 init_ffmpeg 搜索路径一致）；找不到则回退为 "ffmpeg"（依赖进程 PATH）。
fn ffmpeg_exe() -> PathBuf {
    const DIRS: &[&str] = &[
        "D:\\installgreen\\ffmpeg-8.0-full_build-shared\\bin",
        "C:\\ffmpeg\\bin",
        "C:\\Program Files\\ffmpeg\\bin",
        ".\\ffmpeg\\bin",
        "..\\ffmpeg\\bin",
    ];
    for d in DIRS {
        let p = Path::new(d).join("ffmpeg.exe");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("ffmpeg")
}

/// 用 ffmpeg 把 ts 无损重封装到目标格式（不改码）。Windows 下隐藏 ffmpeg 控制台黑窗口。
fn remux_file(ts: &Path, target: &Path, ffmpeg_fmt: &str) -> Result<(), StreamingError> {
    let bin = ffmpeg_exe();
    #[allow(unused_mut)]
    let mut cmd = Command::new(&bin);
    cmd.arg("-y")
        .arg("-i")
        .arg(ts)
        .arg("-c")
        .arg("copy")
        .arg("-f")
        .arg(ffmpeg_fmt)
        .arg(target);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW(0x08000000)：停止录制 remux 时不再弹出黑色控制台窗口一闪。
        cmd.creation_flags(0x0800_0000);
    }
    let status = cmd
        .status()
        .map_err(|e| StreamingError::Pusher(format!("[Recorder] 启动 ffmpeg 失败: {}", e)))?;
    if !status.success() {
        return Err(StreamingError::Pusher(format!(
            "[Recorder] ffmpeg 转换失败 exit={:?}",
            status.code()
        )));
    }
    Ok(())
}
