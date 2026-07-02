use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 推流配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// 最后一次选择的直播间 ID
    pub last_room_id: Option<i64>,
    /// RTMP 服务器地址
    pub rtmp_url: String,
    /// 备用 RTMP 地址
    pub rtmp_backup_url: Option<String>,
    /// 视频编码: h264 或 hevc
    pub video_codec: String,
    /// 视频码率 (kbps)
    pub video_bitrate: u32,
    /// 输出宽度
    pub output_width: u32,
    /// 输出高度
    pub output_height: u32,
    /// FPS
    pub fps: u32,
    /// 麦克风设备名称
    pub mic_device: Option<String>,
    /// 桌面音频开关
    pub desktop_audio: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            last_room_id: None,
            rtmp_url: "rtmp://example.com/live".to_string(),
            rtmp_backup_url: None,
            video_codec: "h264".to_string(),
            video_bitrate: 2500,
            output_width: 1920,
            output_height: 1080,
            fps: 30,
            mic_device: None,
            desktop_audio: false,
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        if let Some(path) = Self::config_path() {
            if let Ok(contents) = std::fs::read_to_string(&path) {
                if let Ok(config) = serde_json::from_str(&contents) {
                    return config;
                }
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path().ok_or("无法获取配置路径")?;
        let dir = path.parent().ok_or("无效的父目录")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|p| p.join("firepush").join("config.json"))
    }
}
