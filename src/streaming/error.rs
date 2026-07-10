use thiserror::Error;

#[derive(Error, Debug)]
pub enum StreamingError {
    #[error("Capture error: {0}")]
    Capture(String),

    #[error("Encoder error: {0}")]
    Encoder(String),

    #[error("Push error: {0}")]
    Pusher(String),

    #[error("FFmpeg error: {0}")]
    Ffmpeg(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Stream already running")]
    AlreadyRunning,

    #[error("Stream not running")]
    NotRunning,

    #[error("RTMP error: {0}")]
    Rtmp(String),

    #[error("Preview error: {0}")]
    Preview(String),
}

#[cfg(feature = "live")]
impl From<ffmpeg_next::Error> for StreamingError {
    fn from(e: ffmpeg_next::Error) -> Self {
        StreamingError::Ffmpeg(e.to_string())
    }
}

#[cfg(feature = "live")]
impl From<windows::core::Error> for StreamingError {
    fn from(e: windows::core::Error) -> Self {
        StreamingError::Preview(format!("Windows API: {}", e))
    }
}
