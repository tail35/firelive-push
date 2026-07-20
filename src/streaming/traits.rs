//! Streaming traits for video sources, audio grabbers, encoders, and stream pushers

use crate::streaming::{EncodedPacket, PacketKind, StreamingError, VideoFrame};

/// Video frame capture trait (camera / screen)
pub trait VideoSourceTrait {
    fn grab(&mut self) -> Result<Option<VideoFrame>, StreamingError>;
    fn resolution(&self) -> (u32, u32);
    fn stop(&mut self);
}

/// Raw audio packet grabber (PCM from mic / desktop loopback)
pub trait AudioGrabber {
    fn grab_packets(&mut self) -> Result<Vec<EncodedPacket>, StreamingError>;
    fn stop(&mut self);
    /// 采集原生采样率（Hz），混音总线据此决定是否重采样。
    fn sample_rate(&self) -> u32;
    /// 采集声道数，混音总线据此做声道适配。
    fn channels(&self) -> u16;
    /// 混音总线用来查增益的源标识（麦克风="gmic" / 系统声音="gsys" / 自测音="synth"）。
    fn source_id(&self) -> &str;
}

/// H.264 video encoder trait
pub trait VideoEncoderTrait {
    fn encode(&mut self, input: &VideoFrame) -> Result<Vec<EncodedPacket>, StreamingError>;
    fn flush(&mut self) -> Result<Vec<EncodedPacket>, StreamingError>;
    fn output_resolution(&self) -> (u32, u32);
}

/// AAC audio encoder trait
pub trait AudioEncoderTrait {
    fn encode_raw_aac(&mut self, data: &[u8]) -> Result<Vec<EncodedPacket>, StreamingError>;
    fn flush(&mut self) -> Result<Vec<EncodedPacket>, StreamingError>;
}

/// RTMP / SRT stream pusher
pub trait StreamPusher {
    fn connect(url: &str, app_name: &str, stream_key: &str) -> Result<Self, StreamingError>
    where
        Self: Sized;
    fn push_video(
        &mut self,
        data: &[u8],
        timestamp_ms: u32,
        is_keyframe: bool,
    ) -> Result<(), StreamingError>;
    fn push_audio(&mut self, data: &[u8], timestamp_ms: u32) -> Result<(), StreamingError>;
    fn disconnect(&mut self);
    fn is_connected(&self) -> bool;
}
