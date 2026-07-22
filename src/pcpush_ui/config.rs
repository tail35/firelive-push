use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use base64::Engine;
use std::path::PathBuf;

use super::types::PushUrls;

/// 后端默认基址（当 exe 目录没有 firepush.toml 时回退）
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:5630/api/v1";

// ── 布局默认值（与 pcpush 一致）──
fn def_right_width() -> f32 { 300.0 }
fn def_bottom_height() -> f32 { 180.0 }
fn def_scene_w() -> f32 { 180.0 }
fn def_source_w() -> f32 { 200.0 }
fn def_control_w() -> f32 { 140.0 }
// ── 视频/音频输出设置默认值 ──
fn def_out_w() -> u32 { 1280 }
fn def_out_h() -> u32 { 720 }
fn def_stream_fps() -> u32 { 30 }
fn def_audio_mix_rate() -> u32 { 44100 }
fn def_audio_mix_channels() -> u16 { 2 }
// ── 推流编码参数默认值（视频编码参数 / 音频编码设置）──
fn def_video_encoder() -> String { "libx264".to_string() }
fn def_rate_control() -> String { "CBR".to_string() }
fn def_keyframe_interval() -> u32 { 2 }
fn def_cpu_preset() -> String { "medium".to_string() }
fn def_video_profile() -> String { "main".to_string() }
fn def_video_tune() -> String { "film".to_string() }
fn def_x264_options() -> String { "bframes=0".to_string() }
fn def_audio_encoder() -> String { "aac".to_string() }
fn def_video_bitrate() -> u32 { 2500 }
fn def_audio_bitrate() -> u32 { 48 }
fn def_hw_preset() -> String { "p4（默认）".to_string() }
fn def_hw_tune() -> String { "hq".to_string() }
// ── 录制设置默认值（录制参数 / 视频编码参数 / 音频编码参数）──
fn def_rec_format() -> String { "MP4".to_string() }
fn def_rec_path() -> String { default_rec_dir() }
fn def_rec_enc_mode() -> String { "自定义编码".to_string() }

/// 默认录制目录：系统视频库下的 firepush 子目录（跨平台，运行时解析）。
/// 无视频库时回退到当前目录下的 Recordings。
/// 主动创建目录（B 方案）：路径确定即建，确保录制前 Videos/firepush 已存在、可被用户直接看到。
pub fn default_rec_dir() -> String {
    let dir: std::path::PathBuf = dirs::video_dir()
        .map(|p| p.join("firepush"))
        .unwrap_or_else(|| std::path::PathBuf::from("Recordings"));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("[config] 创建默认录制目录失败 {}: {}", dir.display(), e);
    }
    dir.to_string_lossy().into_owned()
}

/// 登录会话（持久化到 appdata/firepush/config/login.json）
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Session {
    #[serde(default)] pub account: String,
    #[serde(default)] pub token: String,
    #[serde(default)] pub status: bool,
    #[serde(default)] pub room_id: i64,
    #[serde(default)] pub room_name: String,
    #[serde(default)] pub env: String,
    #[serde(default)] pub push_urls: PushUrls,
    // ── 可调布局尺寸（拖拽持久化）──
    #[serde(default = "def_right_width")] pub right_width: f32,
    #[serde(default = "def_bottom_height")] pub bottom_height: f32,
    #[serde(default = "def_scene_w")] pub scene_w: f32,
    #[serde(default = "def_source_w")] pub source_w: f32,
    #[serde(default = "def_control_w")] pub control_w: f32,
    // ── 主窗口位置/尺寸（持久化，下次启动恢复；全 0 表示未保存，首次启动居中）──
    #[serde(default)] pub win_x: f64,
    #[serde(default)] pub win_y: f64,
    #[serde(default)] pub win_w: f64,
    #[serde(default)] pub win_h: f64,
    // ── 视频/音频输出设置（画布分辨率、帧率、混音采样率/声道、主音量；下次开播生效）──
    #[serde(default = "def_out_w")] pub out_w: u32,
    #[serde(default = "def_out_h")] pub out_h: u32,
    #[serde(default = "def_stream_fps")] pub stream_fps: u32,
    #[serde(default = "def_audio_mix_rate")] pub audio_mix_rate: u32,
    #[serde(default = "def_audio_mix_channels")] pub audio_mix_channels: u16,
    // ── 推流编码参数（视频编码参数 / 音频编码设置；下次开播生效）──
    #[serde(default = "def_video_encoder")] pub video_encoder: String,
    #[serde(default = "def_rate_control")] pub rate_control: String,
    #[serde(default = "def_keyframe_interval")] pub keyframe_interval: u32,
    #[serde(default = "def_cpu_preset")] pub cpu_preset: String,
    #[serde(default = "def_video_profile")] pub video_profile: String,
    #[serde(default = "def_video_tune")] pub video_tune: String,
    #[serde(default = "def_x264_options")] pub x264_options: String,
    #[serde(default = "def_audio_encoder")] pub audio_encoder: String,
    #[serde(default = "def_video_bitrate")] pub video_bitrate_kbps: u32,
    #[serde(default = "def_audio_bitrate")] pub audio_bitrate_kbps: u32,
    // ── 硬件编码器专属参数（仅硬件编码器生效）──
    #[serde(default = "def_hw_preset")] pub hw_preset: String,
    #[serde(default = "def_hw_tune")] pub hw_tune: String,
    // ── 录制设置（录制参数 / 视频编码参数 / 音频编码参数；下次录制生效）──
    #[serde(default = "def_rec_format")] pub rec_format: String,
    #[serde(default = "def_rec_path")] pub rec_path: String,
    // 录制编码模式：自定义编码 | 使用直播编码器（使用直播编码器时不二次编码，直接封装直播输出流）
    #[serde(default = "def_rec_enc_mode")] pub rec_enc_mode: String,
    #[serde(default = "def_video_encoder")] pub rec_video_encoder: String,
    #[serde(default = "def_rate_control")] pub rec_rate_control: String,
    #[serde(default = "def_keyframe_interval")] pub rec_keyframe_interval: u32,
    #[serde(default = "def_cpu_preset")] pub rec_cpu_preset: String,
    #[serde(default = "def_video_profile")] pub rec_video_profile: String,
    #[serde(default = "def_video_tune")] pub rec_video_tune: String,
    #[serde(default = "def_x264_options")] pub rec_x264_options: String,
    #[serde(default = "def_audio_encoder")] pub rec_audio_encoder: String,
    #[serde(default = "def_video_bitrate")] pub rec_video_bitrate_kbps: u32,
    #[serde(default = "def_audio_bitrate")] pub rec_audio_bitrate_kbps: u32,
    #[serde(default = "def_hw_preset")] pub rec_hw_preset: String,
    #[serde(default = "def_hw_tune")] pub rec_hw_tune: String,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            account: String::new(),
            token: String::new(),
            status: false,
            room_id: 0,
            room_name: String::new(),
            env: "pro".to_string(),
            push_urls: PushUrls::default(),
            right_width: def_right_width(),
            bottom_height: def_bottom_height(),
            scene_w: def_scene_w(),
            source_w: def_source_w(),
            control_w: def_control_w(),
            win_x: 0.0,
            win_y: 0.0,
            win_w: 0.0,
            win_h: 0.0,
            out_w: def_out_w(),
            out_h: def_out_h(),
            stream_fps: def_stream_fps(),
            audio_mix_rate: def_audio_mix_rate(),
            audio_mix_channels: def_audio_mix_channels(),
            video_encoder: def_video_encoder(),
            rate_control: def_rate_control(),
            keyframe_interval: def_keyframe_interval(),
            cpu_preset: def_cpu_preset(),
            video_profile: def_video_profile(),
            video_tune: def_video_tune(),
            x264_options: def_x264_options(),
            audio_encoder: def_audio_encoder(),
            video_bitrate_kbps: def_video_bitrate(),
            audio_bitrate_kbps: def_audio_bitrate(),
            hw_preset: def_hw_preset(),
            hw_tune: def_hw_tune(),
            rec_format: def_rec_format(),
            rec_path: def_rec_path(),
            rec_enc_mode: def_rec_enc_mode(),
            rec_video_encoder: def_video_encoder(),
            rec_rate_control: def_rate_control(),
            rec_keyframe_interval: def_keyframe_interval(),
            rec_cpu_preset: def_cpu_preset(),
            rec_video_profile: def_video_profile(),
            rec_video_tune: def_video_tune(),
            rec_x264_options: def_x264_options(),
            rec_audio_encoder: def_audio_encoder(),
            rec_video_bitrate_kbps: def_video_bitrate(),
            rec_audio_bitrate_kbps: def_audio_bitrate(),
            rec_hw_preset: def_hw_preset(),
            rec_hw_tune: def_hw_tune(),
        }
    }
}

/// 本地解码 JWT 的 `exp` 字段，判断 token 是否已过期。
/// 解码 / 解析失败一律视为已过期（安全侧），由调用方弹框提示用户重新登录。
pub fn token_is_expired(token: &str) -> bool {
    let payload = match token.split('.').nth(1) {
        Some(p) => p,
        None => return true,
    };
    let bytes = match base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload) {
        Ok(b) => b,
        Err(_) => match base64::engine::general_purpose::STANDARD.decode(payload) {
            Ok(b) => b,
            Err(_) => return true,
        },
    };
    let v: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return true,
    };
    let exp = match v.get("exp").and_then(|e| e.as_i64()) {
        Some(e) => e,
        None => return true,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    exp < now
}

// ── firepush.toml 解析 ──

#[derive(Deserialize)]
struct ServerConfig {
    server: ServerSection,
}

#[derive(Deserialize)]
struct ServerSection {
    base_url: String,
    env: Option<String>,
}

/// 从 exe 同级目录的 firepush.toml 读取 [server] base_url
pub fn read_server_base_url() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("firepush.toml");
            if let Ok(s) = std::fs::read_to_string(&p) {
                if let Ok(cfg) = toml::from_str::<ServerConfig>(&s) {
                    if !cfg.server.base_url.is_empty() {
                        return cfg.server.base_url;
                    }
                }
            }
        }
    }
    DEFAULT_BASE_URL.to_string()
}

/// 从 exe 同级目录的 firepush.toml 读取 [server] env（pro/test），默认 pro
pub fn read_env() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("firepush.toml");
            if let Ok(s) = std::fs::read_to_string(&p) {
                if let Ok(cfg) = toml::from_str::<ServerConfig>(&s) {
                    if let Some(e) = cfg.server.env {
                        let e = e.trim().to_lowercase();
                        if e == "test" || e == "testing" {
                            return "test".to_string();
                        } else if e == "pro" || e == "production" {
                            return "pro".to_string();
                        } else if !e.is_empty() {
                            return e;
                        }
                    }
                }
            }
        }
    }
    "pro".to_string()
}

/// 在每个请求 URL 上附带 ?env=pro/test（前端单一事实源在 firepush.toml）
fn with_env(mut url: String) -> String {
    let e = read_env();
    if url.contains('?') {
        url.push_str(&format!("&env={}", e));
    } else {
        url.push_str(&format!("?env={}", e));
    }
    url
}

#[cfg(test)]
pub fn parse_server_base_url(s: &str) -> Option<String> {
    toml::from_str::<ServerConfig>(s).ok().map(|c| c.server.base_url)
}

// ── login.json 持久化 ──

fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("firepush").join("config"))
}

/// 编码器探测缓存文件路径（%APPDATA%/firepush/config/encoders_cache.json）。
/// 由启动时后台线程（`crate::streaming::probe`）写入，设置对话框只读。
pub fn encoders_cache_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("encoders_cache.json"))
}

/// 启动时读取上次保存的会话（自动恢复登录态）
pub fn load_session() -> Option<Session> {
    let dir = config_dir()?;
    let p = dir.join("login.json");
    let s = std::fs::read_to_string(&p).ok()?;
    serde_json::from_str::<Session>(&s).ok()
}

/// 写出会话到 appdata/firepush/config/login.json
pub fn save_session(s: &Session) {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(s) = serde_json::to_string_pretty(s) {
            let _ = std::fs::write(dir.join("login.json"), s);
        }
    }
}

/// 持久化主窗口位置/尺寸（下次启动恢复）。坐标为屏幕像素（f64）。
pub fn save_window_geom(x: f64, y: f64, w: f64, h: f64) {
    let mut s = load_session().unwrap_or_default();
    s.win_x = x; s.win_y = y; s.win_w = w; s.win_h = h;
    save_session(&s);
}

/// 持久化视频/音频输出设置（画布分辨率、帧率、混音采样率/声道）。
/// 与 `save_session` 不同：只更新这 6 个字段，保留会话其它信息
/// （登录态、推流地址、窗口几何等），避免覆盖登录凭据。
pub fn save_output_audio(w: u32, h: u32, fps: u32, rate: u32, channels: u16) {
    let mut s = load_session().unwrap_or_default();
    s.out_w = w;
    s.out_h = h;
    s.stream_fps = fps;
    s.audio_mix_rate = rate;
    s.audio_mix_channels = channels;
    save_session(&s);
}

/// 持久化推流编码参数（视频编码参数 / 音频编码设置；下次开播生效）。
/// 只更新这 10 个字段，保留会话其它信息
/// （登录态、推流地址、窗口几何、布局、视频/音频输出设置等），避免覆盖。
pub fn save_encoding_settings(
    video_encoder: &str,
    rate_control: &str,
    keyframe_interval: u32,
    cpu_preset: &str,
    video_profile: &str,
    video_tune: &str,
    x264_options: &str,
    audio_encoder: &str,
    video_bitrate_kbps: u32,
    audio_bitrate_kbps: u32,
    hw_preset: &str,
    hw_tune: &str,
) {
    let mut s = load_session().unwrap_or_default();
    s.video_encoder = video_encoder.to_string();
    s.rate_control = rate_control.to_string();
    s.keyframe_interval = keyframe_interval;
    s.cpu_preset = cpu_preset.to_string();
    s.video_profile = video_profile.to_string();
    s.video_tune = video_tune.to_string();
    s.x264_options = x264_options.to_string();
    s.audio_encoder = audio_encoder.to_string();
    s.video_bitrate_kbps = video_bitrate_kbps;
    s.audio_bitrate_kbps = audio_bitrate_kbps;
    s.hw_preset = hw_preset.to_string();
    s.hw_tune = hw_tune.to_string();
    save_session(&s);
}

/// 持久化录制设置（录制参数 / 视频编码参数 / 音频编码参数；下次录制生效）。
/// 只更新录制相关字段，保留会话其它信息（登录态、推流地址、窗口几何、布局、
/// 视频/音频输出设置、推流编码参数等），避免覆盖。
pub fn save_recording_settings(
    rec_format: &str,
    rec_path: &str,
    rec_enc_mode: &str,
    rec_video_encoder: &str,
    rec_rate_control: &str,
    rec_keyframe_interval: u32,
    rec_cpu_preset: &str,
    rec_video_profile: &str,
    rec_video_tune: &str,
    rec_x264_options: &str,
    rec_audio_encoder: &str,
    rec_video_bitrate_kbps: u32,
    rec_audio_bitrate_kbps: u32,
    rec_hw_preset: &str,
    rec_hw_tune: &str,
) {
    let mut s = load_session().unwrap_or_default();
    s.rec_format = rec_format.to_string();
    s.rec_path = rec_path.to_string();
    s.rec_enc_mode = rec_enc_mode.to_string();
    s.rec_video_encoder = rec_video_encoder.to_string();
    s.rec_rate_control = rec_rate_control.to_string();
    s.rec_keyframe_interval = rec_keyframe_interval;
    s.rec_cpu_preset = rec_cpu_preset.to_string();
    s.rec_video_profile = rec_video_profile.to_string();
    s.rec_video_tune = rec_video_tune.to_string();
    s.rec_x264_options = rec_x264_options.to_string();
    s.rec_audio_encoder = rec_audio_encoder.to_string();
    s.rec_video_bitrate_kbps = rec_video_bitrate_kbps;
    s.rec_audio_bitrate_kbps = rec_audio_bitrate_kbps;
    s.rec_hw_preset = rec_hw_preset.to_string();
    s.rec_hw_tune = rec_hw_tune.to_string();
    save_session(&s);
}

// ── 登录凭据历史（本地加密存储，仅本机，避免明文落盘）──

/// 简单混淆密钥：密码先 XOR 再 base64，避免以明文写入磁盘。
/// 注意：这不是高强度加密，仅满足“本地非明文”需求（单用户本机场景）。
const CRED_KEY: &[u8] = b"firelive_cred_obf_2026";

fn obfuscate(s: &str) -> String {
    let out: Vec<u8> = s.as_bytes().iter().enumerate()
        .map(|(i, b)| b ^ CRED_KEY[i % CRED_KEY.len()])
        .collect();
    base64::engine::general_purpose::STANDARD.encode(out)
}

fn deobfuscate(s: &str) -> String {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(s) else { return String::new(); };
    let out: Vec<u8> = bytes.iter().enumerate()
        .map(|(i, b)| b ^ CRED_KEY[i % CRED_KEY.len()])
        .collect();
    String::from_utf8_lossy(&out).to_string()
}

/// 历史凭据（密码为已解密的明文，仅在内存中使用）
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Credential {
    pub account: String,
    #[serde(skip)]
    pub password: String,
}

#[derive(Serialize, Deserialize)]
struct CredEntry {
    account: String,
    enc_password: String,
}

/// 读取历史凭据列表（密码已解密）
pub fn load_credentials() -> Vec<Credential> {
    let dir = match config_dir() {
        Some(d) => d,
        None => return Vec::new(),
    };
    let p = dir.join("credentials.json");
    let s = match std::fs::read_to_string(&p) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let entries: Vec<CredEntry> = match serde_json::from_str(&s) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    entries.into_iter()
        .map(|e| Credential { account: e.account, password: deobfuscate(&e.enc_password) })
        .collect()
}

fn save_cred_entries(list: &[CredEntry]) {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(s) = serde_json::to_string_pretty(list) {
            let _ = std::fs::write(dir.join("credentials.json"), s);
        }
    }
}

/// 记住一个账户（去重置顶，最多保留最近 8 个）
pub fn remember_credential(account: &str, password: &str) {
    let acc = account.trim();
    if acc.is_empty() {
        return;
    }
    let mut entries: Vec<CredEntry> = {
        let dir = match config_dir() {
            Some(d) => d,
            None => return,
        };
        let p = dir.join("credentials.json");
        match std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str::<Vec<CredEntry>>(&s).ok()) {
            Some(e) => e,
            None => Vec::new(),
        }
    };
    entries.retain(|e| e.account != acc);
    entries.insert(0, CredEntry { account: acc.to_string(), enc_password: obfuscate(password) });
    entries.truncate(8);
    save_cred_entries(&entries);
}

// ── HTTP 助手（在独立 tokio 运行时线程中执行，避免与 GPUI(smol) 执行器冲突）──

use futures::channel::oneshot;

pub fn http_get_json<R>(url: String, token: String, tx: oneshot::Sender<Result<R, String>>)
where
    R: DeserializeOwned + Send + 'static,
{
    let url = with_env(url);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build();
        let res = match rt {
            Ok(rt) => rt.block_on(async move {
                let client = reqwest::Client::new();
                let mut req = client.get(&url);
                if !token.is_empty() {
                    req = req.bearer_auth(&token);
                }
                let resp = req.send().await.map_err(|e| e.to_string())?;
                let b = resp.json::<R>().await.map_err(|e| e.to_string())?;
                Ok::<R, String>(b)
            }),
            Err(e) => Err(format!("tokio runtime: {}", e)),
        };
        let _ = tx.send(res);
    });
}

pub fn http_post_json<B, R>(url: String, body: B, tx: oneshot::Sender<Result<R, String>>)
where
    B: Serialize + Send + 'static,
    R: DeserializeOwned + Send + 'static,
{
    let url = with_env(url);
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build();
        let res = match rt {
            Ok(rt) => rt.block_on(async move {
                let client = reqwest::Client::new();
                let resp = client
                    .post(&url)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                let b = resp.json::<R>().await.map_err(|e| e.to_string())?;
                Ok::<R, String>(b)
            }),
            Err(e) => Err(format!("tokio runtime: {}", e)),
        };
        let _ = tx.send(res);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_base_url() {
        let toml = "[server]\nbase_url = \"http://127.0.0.1:5630/api/v1\"\n";
        assert_eq!(
            parse_server_base_url(toml).unwrap(),
            "http://127.0.0.1:5630/api/v1"
        );
        assert!(parse_server_base_url("bad toml =====").is_none());
    }

    #[test]
    fn test_session_roundtrip() {
        let s = Session {
            account: "user@x.com".into(),
            token: "abc.token.xyz".into(),
            status: true,
            room_id: 42,
            room_name: "示例直播间".into(),
            env: "pro".into(),
            push_urls: PushUrls::default(),
            ..Session::default()
        };
        let j = serde_json::to_string(&s).unwrap();
        let s2: Session = serde_json::from_str(&j).unwrap();
        assert_eq!(s2.account, "user@x.com");
        assert_eq!(s2.room_id, 42);
        assert_eq!(s2.room_name, "示例直播间");
        assert_eq!(s2.env, "pro");
    }
}
