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
fn def_master_volume() -> f32 { 100.0 }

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
    #[serde(default = "def_master_volume")] pub master_volume: f32,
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
            master_volume: def_master_volume(),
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

/// 持久化视频/音频输出设置（画布分辨率、帧率、混音采样率/声道、主音量）。
/// 与 `save_session` 不同：只更新这 6 个字段，保留会话其它信息
/// （登录态、推流地址、窗口几何等），避免覆盖登录凭据。
pub fn save_output_audio(w: u32, h: u32, fps: u32, rate: u32, channels: u16, master: f32) {
    let mut s = load_session().unwrap_or_default();
    s.out_w = w;
    s.out_h = h;
    s.stream_fps = fps;
    s.audio_mix_rate = rate;
    s.audio_mix_channels = channels;
    s.master_volume = master;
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
