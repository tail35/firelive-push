//! 编码器运行时探测（打开级）。
//!
//! 设计：打开 exe 后在后台线程调用 [`probe_and_cache_encoders`]，对本机 ffmpeg 构建里
//! 的每个候选编码器**真正打开一次**——软件编码器（libx264/x265）直接开；硬件编码器
//! （nvenc/qsv/amf/mf/videotoolbox）只有在对应显卡/驱动真实存在时才能 `open()` 成功。
//! 打开成功的才写入 `%APPDATA%/firepush/config/encoders_cache.json`。设置对话框
//! （`dialogs.rs`）只读取这份缓存，不再做任何探测，因此下拉里只会出现本机真能用的编码器。
//!
//! 行为准则（与产品决策一致）：
//! - 每次开机都重探并覆盖缓存（用户换显卡/重装驱动后下次启动自动生效）。
//! - 探不到就删，宁缺毋滥（打开失败 = 本机不可用，不出现在下拉里）。
//! - ffmpeg 不可用 / 探测异常时安全跳过，对话框回退静态候选。
//! - 整个探测跑在单一后台线程内，只把 `String` 结果写盘，不跨线程搬运 ffmpeg 对象。

use crate::streaming::init_ffmpeg;
use ffmpeg_next as ffmpeg;
use ffmpeg_next::{codec, encoder, format, Dictionary, Rational};
use std::time::{SystemTime, UNIX_EPOCH};

/// 探测器缓存文件结构（与 dialogs.rs 共用同名结构反序列化）。
#[derive(serde::Serialize, serde::Deserialize, Default, Debug)]
pub struct EncodersCache {
    pub schema: u32,
    pub video: Vec<String>,
    pub audio: Vec<String>,
    pub probed_at: u64,
    pub ffmpeg_version: String,
}

/// 候选视频编码器（与 dialogs.rs 的 VIDEO_ENCODERS 保持一致）。
const CANDIDATE_VIDEO: &[&str] = &[
    "libx264", "libx265",
    "h264_nvenc", "hevc_nvenc",
    "h264_qsv", "hevc_qsv",
    "h264_amf",
    "h264_mf", "h264_videotoolbox",
];
/// 候选音频编码器（与 dialogs.rs 的 AUDIO_ENCODERS 保持一致）。
const CANDIDATE_AUDIO: &[&str] = &["aac"];

/// 启动探测并落盘。应在后台线程调用（内部不跨线程持有 ffmpeg 对象）。
/// 任何一步失败都安全返回，绝不 panic。
pub fn probe_and_cache_encoders() {
    if init_ffmpeg().is_err() {
        log::warn!("[EncoderProbe] ffmpeg 不可用，跳过编码器探测");
        return;
    }

    let mut video = Vec::new();
    for name in CANDIDATE_VIDEO {
        if can_open_video(name) {
            video.push((*name).to_string());
        }
    }
    let mut audio = Vec::new();
    for name in CANDIDATE_AUDIO {
        if can_open_audio(name) {
            audio.push((*name).to_string());
        }
    }

    log::info!(
        "[EncoderProbe] 探测完成：video={:?} audio={:?}",
        video, audio
    );

    let probed_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cache = EncodersCache {
        schema: 1,
        video,
        audio,
        probed_at,
        ffmpeg_version: String::new(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&cache) {
        write_cache(&json);
    }
}

/// 打开级验证：以最小参数真正 `open()` 一次视频编码器。
/// 硬件编码器（nvenc/qsv/amf/mf/videotoolbox）无对应显卡/驱动时 `open()` 失败 → 返回 false。
fn can_open_video(name: &str) -> bool {
    let codec = match encoder::find_by_name(name) {
        Some(c) => c,
        None => return false,
    };
    let ctx = codec::context::Context::new_with_codec(codec);
    let mut enc = match ctx.encoder().video() {
        Ok(e) => e,
        Err(e) => {
            log::debug!("[EncoderProbe] {} 建立视频上下文失败: {}", name, e);
            return false;
        }
    };
    enc.set_width(640);
    enc.set_height(360);
    enc.set_format(format::Pixel::YUV420P);
    enc.set_frame_rate(Some(Rational(30, 1)));
    enc.set_time_base(Rational(1, 1000));
    enc.set_bit_rate(200_000);
    let mut opts = Dictionary::new();
    // 关键帧间隔 g = fps*2；软件编码专属 preset（避免硬件编码器上设 preset 报错）。
    opts.set("g", "60");
    if name.contains("x264") || name.contains("x265") {
        opts.set("preset", "veryfast");
    }
    match enc.open_with(opts) {
        Ok(_) => true,
        Err(e) => {
            log::debug!("[EncoderProbe] {} 打开失败（可能无对应硬件）: {}", name, e);
            false
        }
    }
}

/// 打开级验证音频编码器（aac）。
fn can_open_audio(name: &str) -> bool {
    let codec = match encoder::find_by_name(name).or_else(|| encoder::find(codec::Id::AAC)) {
        Some(c) => c,
        None => return false,
    };
    let ctx = codec::context::Context::new_with_codec(codec);
    let mut enc = match ctx.encoder().audio() {
        Ok(e) => e,
        Err(e) => {
            log::debug!("[EncoderProbe] 音频 {} 建立上下文失败: {}", name, e);
            return false;
        }
    };
    enc.set_rate(44100);
    enc.set_channel_layout(ffmpeg::ChannelLayout::default(2));
    enc.set_format(format::Sample::F32(format::sample::Type::Planar));
    enc.set_bit_rate(48_000);
    enc.set_time_base(Rational(1, 44100));
    match enc.open() {
        Ok(_) => true,
        Err(e) => {
            log::debug!("[EncoderProbe] 音频 {} 打开失败: {}", name, e);
            false
        }
    }
}

/// 写入缓存文件（%APPDATA%/firepush/config/encoders_cache.json）。
fn write_cache(json: &str) {
    if let Some(path) = crate::pcpush_ui::config::encoders_cache_path() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, json) {
            log::warn!("[EncoderProbe] 写缓存失败 {}: {}", path.display(), e);
        }
    }
}
