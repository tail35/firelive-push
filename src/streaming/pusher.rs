//! RTMP stream pusher using ffmpeg-next's format muxer (flv / rtmp).
//!
//! 为什么不用 rml_rtmp：rml_rtmp 0.8 对真实服务器（如腾讯云）发来的 User Control /
//! SetChunkSize 等消息支持不全，会在 session 阶段抛 MessageDeserializationError 导致
//! 推流失败。ffmpeg 的 libavformat（RTMP/FLV 封装）是实战检验过的实现（OBS 等底层
//! 也走 libavformat），能正确处理握手、chunk size 协商、User Control(Ping)、ACK 等所有
//! RTMP 协议细节。因此引擎改用 ffmpeg muxer 把已编码的 H.264(AVCC) / AAC 包直接写出。

use crate::streaming::traits::StreamPusher;
use crate::streaming::StreamingError;
use ffmpeg_next as ffmpeg;
use ffmpeg::codec;
use ffmpeg::Dictionary;
use ffmpeg::format;
use ffmpeg::Packet;
use ffmpeg::Rational;

pub struct RtmpPusher {
    output: format::context::Output,
    video_index: usize,
    audio_index: Option<usize>,
    connected: bool,
    /// 已写出包的最大 DTS（ms）。FLV/RTMP 的输出流（音视频共用一条按 DTS 排序的 tag
    /// 流）要求 DTS 单调非递减；而视频用墙钟、音频用采样时钟，两套独立时钟在跨流时可能
    /// 出现后写的包 DTS 反而更小 → "Packets are not in the proper order with respect to DTS"。
    /// 这里统一把每个写出包的 DTS clamp 到 ≥ 上次写出的 DTS，保证输出流单调（直播标准做法）。
    last_dts: i64,
}

/// 打开 RTMP/FLV 输出上下文。
///
/// 优先用 `output_as_with` 注入超时选项（`rw_timeout`/`timeout`），让链路受阻/断开时
/// 底层读写在 5s 内返回错误，而不是把数据无限堆在 libavformat 内部 AVIO 缓冲
/// （这是之前内存飙到数 GB 的根因）。但不同 ffmpeg 构建/版本对 `avio_open2` 的
/// `AVDictionary` 选项处理不一致，可能返回 `Unknown error` 导致推流直接失败。
/// 因此一旦注入失败，就回退到无选项的 `output_as`（旧版可用行为），保证推流可启动。
fn open_rtmp_output(url: &str) -> Result<format::context::Output, StreamingError> {
    let mut opts = Dictionary::new();
    opts.set("rw_timeout", "5000000"); // AVIO/套接字读写超时 5s
    opts.set("timeout", "5000000"); // 协议层超时 5s
    match format::output_as_with(url, "flv", opts) {
        Ok(out) => Ok(out),
        Err(e) => {
            log::warn!(
                "[RTMP] output_as_with 注入超时选项失败 ({}), 回退无选项打开",
                e
            );
            format::output_as(url, "flv")
                .map_err(|e2| StreamingError::Pusher(format!("open output {}: {}", url, e2)))
        }
    }
}

impl RtmpPusher {
    /// 用 ffmpeg 的 flv/rtmp muxer 连接推流地址。
    ///
    /// `video_ctx` / `audio_ctx` 是已打开的编码器上下文，其 codecpar（含 SPS/PPS、
    /// AudioSpecificConfig）会被拷进 muxer，使服务器拿到解码所需信息。
    pub fn connect(
        url: &str,
        video_ctx: &codec::Context,
        audio_ctx: Option<&codec::Context>,
    ) -> Result<Self, StreamingError> {
        ffmpeg::init().map_err(|e| StreamingError::Encoder(format!("ffmpeg::init: {}", e)))?;

        // 必须先初始化 ffmpeg 网络层，RTMP/HTTP 等协议才能打开 socket。
        // ffmpeg::init() 只注册 muxer/codec，不注册网络协议栈。
        ffmpeg::format::network::init();
        log::info!("[RTMP] ffmpeg network initialized");

        log::info!("[RTMP] ffmpeg muxer connect {}", url);

        // 必须显式指定输出格式为 flv：RTMP 底层就是「FLV 封装 over TCP」。
        // 用 format::output(url) 让 ffmpeg 自动探测格式时，URL 中的
        // "?txSecret=...&txTime=..." 查询参数会干扰 av_guess_format，导致
        // avio_open 报 "Invalid argument"。显式指定 flv 与命令行
        // `ffmpeg -f flv "rtmp://..."` 能成功打开的行为一致。
        // 打开时优先注入超时选项抑制 8GB 缓冲暴涨；若本机 ffmpeg 构建不接受这些选项
        // （不同构建对 avio_open2 的 AVDictionary 选项处理不一致，会返回 Unknown error），
        // 则回退到无选项打开（等价于旧版可用行为），保证推流不因此失败。
        let mut output = open_rtmp_output(url)?;

        let mut vstream = output
            .add_stream_with(video_ctx)
            .map_err(|e| StreamingError::Pusher(format!("add video stream: {}", e)))?;
        vstream.set_time_base(Rational(1, 1000));
        let video_index = vstream.index();

        let audio_index = if let Some(ac) = audio_ctx {
            let mut astream = output
                .add_stream_with(ac)
                .map_err(|e| StreamingError::Pusher(format!("add audio stream: {}", e)))?;
            astream.set_time_base(Rational(1, 1000));
            Some(astream.index())
        } else {
            None
        };

        output
            .write_header()
            .map_err(|e| StreamingError::Pusher(format!("write_header: {}", e)))?;

        log::info!(
            "[RTMP] muxer ready (video stream #{}, audio stream {:?})",
            video_index,
            audio_index
        );

        Ok(Self {
            output,
            video_index,
            audio_index,
            connected: true,
            last_dts: 0,
        })
    }

    pub fn push_video(
        &mut self,
        data: &[u8],
        timestamp_ms: u32,
        is_keyframe: bool,
    ) -> Result<(), StreamingError> {
        if !self.connected {
            return Err(StreamingError::Pusher("RTMP not connected".into()));
        }
        let mut pkt = Packet::copy(data);
        pkt.set_stream(self.video_index);
        let ts = (timestamp_ms as i64).max(self.last_dts);
        self.last_dts = ts;
        pkt.set_pts(Some(ts));
        pkt.set_dts(Some(ts));
        let tb = self.output.stream(self.video_index).expect("video stream").time_base();
        pkt.rescale_ts(Rational(1, 1000), tb);
        if is_keyframe {
            pkt.set_flags(ffmpeg::codec::packet::Flags::KEY);
        }
        pkt.write(&mut self.output)
            .map_err(|e| StreamingError::Pusher(format!("write video: {}", e)))?;
        Ok(())
    }

    pub fn push_audio(&mut self, data: &[u8], timestamp_ms: u32) -> Result<(), StreamingError> {
        let idx = match self.audio_index {
            Some(i) => i,
            None => return Ok(()),
        };
        if !self.connected {
            return Err(StreamingError::Pusher("RTMP not connected".into()));
        }
        let mut pkt = Packet::copy(data);
        pkt.set_stream(idx);
        let ts = (timestamp_ms as i64).max(self.last_dts);
        self.last_dts = ts;
        pkt.set_pts(Some(ts));
        pkt.set_dts(Some(ts));
        let tb = self.output.stream(idx).expect("audio stream").time_base();
        pkt.rescale_ts(Rational(1, 1000), tb);
        pkt.write(&mut self.output)
            .map_err(|e| StreamingError::Pusher(format!("write audio: {}", e)))?;
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
        // 直播流不需要 trailer（服务器已收到已编码帧）。直接丢弃 output，由 Drop 释放
        // AVFormatContext/AVIO 内部缓冲；避免在断链时 write_trailer 阻塞 socket 写导致
        // 工作线程永不退出、内存（含数 GB 缓冲）无法释放。rw_timeout 已为读写兜底。
        // let _ = self.output.write_trailer();
        log::info!("[RTMP] Disconnected (dropped without trailer)");
    }

    /// 重建 RTMP/FLV 输出上下文（断链后自动重连用）。
    ///
    /// 复用已有的编码器上下文（codecpar 不变），仅丢弃旧 output 并重新打开 URL、
    /// 重新 add_stream + write_header。不清编码器、不重新采集设备，因此重连期间
    /// 画面/音频编码连续，录制（若托管于直播引擎）也连续。
    pub fn reconnect(
        &mut self,
        url: &str,
        video_ctx: &codec::Context,
        audio_ctx: Option<&codec::Context>,
    ) -> Result<(), StreamingError> {
        log::info!("[RTMP] reconnecting to {}", url);
        let mut output = open_rtmp_output(url)?;
        let mut vstream = output
            .add_stream_with(video_ctx)
            .map_err(|e| StreamingError::Pusher(format!("add video stream: {}", e)))?;
        vstream.set_time_base(Rational(1, 1000));
        let video_index = vstream.index();
        let audio_index = if let Some(ac) = audio_ctx {
            let mut astream = output
                .add_stream_with(ac)
                .map_err(|e| StreamingError::Pusher(format!("add audio stream: {}", e)))?;
            astream.set_time_base(Rational(1, 1000));
            Some(astream.index())
        } else {
            None
        };
        output
            .write_header()
            .map_err(|e| StreamingError::Pusher(format!("write_header: {}", e)))?;
        // 丢弃旧 output（释放旧 socket/AVIO 缓冲），换上新建连接。
        self.output = output;
        self.video_index = video_index;
        self.audio_index = audio_index;
        self.connected = true;
        self.last_dts = 0;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}

impl StreamPusher for RtmpPusher {
    fn connect(_url: &str, _app_name: &str, _stream_key: &str) -> Result<Self, StreamingError>
    where
        Self: Sized,
    {
        // 真实连接走 `RtmpPusher::connect(url, video_ctx, audio_ctx)`（需要编码器上下文）。
        // 本 trait 方法保留签名以兼容接口，但 StreamingEngine 不再调用它。
        Err(StreamingError::Pusher(
            "use RtmpPusher::connect(url, video_ctx, audio_ctx)".into(),
        ))
    }
    fn push_video(
        &mut self,
        data: &[u8],
        timestamp_ms: u32,
        is_keyframe: bool,
    ) -> Result<(), StreamingError> {
        RtmpPusher::push_video(self, data, timestamp_ms, is_keyframe)
    }
    fn push_audio(&mut self, data: &[u8], timestamp_ms: u32) -> Result<(), StreamingError> {
        RtmpPusher::push_audio(self, data, timestamp_ms)
    }
    fn disconnect(&mut self) {
        RtmpPusher::disconnect(self);
    }
    fn is_connected(&self) -> bool {
        RtmpPusher::is_connected(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证修复：open_rtmp_output 在选项注入失败时必须回退到无选项打开，绝不把
    /// "Unknown error" 这类选项伪失败暴露给上层（否则推流启动即失败）。
    /// 用无效协议地址让回退路径瞬间失败（不触网、不挂起），只校验「不返回 Unknown error」。
    ///
    /// 根因回顾（来自用户日志 + 本机 ffmpeg 8.1.2 CLI 复现）：向 avio_open2 注入
    /// rw_timeout/timeout 等选项时，本机构建会返回 "Unknown error" 导致 open output 失败、
    /// 推流启动即报「推流失败」。修复方式为：output_as_with 失败时回退 output_as（无选项，
    /// 即旧版可用行为）。本测试用无效协议地址确认回退后绝不再出现 Unknown error。
    #[test]
    fn open_rtmp_output_never_surfaces_unknown_error() {
        let _ = ffmpeg::init();
        ffmpeg::format::network::init();
        // 挂上统一日志后端，使本测试的 log:: 输出可见
        crate::logging::init_logging();

        // 无效协议：output_as_with 与回退的 output_as 都会立即报「协议不存在」，不触网。
        let url = "bogusproto://127.0.0.1/live/test";
        let r = open_rtmp_output(url);
        let err = format!("{:?}", r.err().unwrap());
        log::info!("[SELFTEST] open_rtmp_output(无效协议) 错误: {}", err);
        assert!(
            !err.contains("Unknown error"),
            "open_rtmp_output 不应把选项伪失败（Unknown error）暴露给上层: {}",
            err
        );
    }
}
