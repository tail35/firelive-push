use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::types::PushUrls;

/// 后端默认基址（当 exe 目录没有 firepush.toml 时回退）
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:5630/api/v1";

/// 登录会话（持久化到 appdata/firepush/config/login.json）
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Session {
    pub account: String,
    pub token: String,
    pub status: bool,
    pub room_id: i64,
    pub room_name: String,
    pub env: String,
    pub push_urls: PushUrls,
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
        };
        let j = serde_json::to_string(&s).unwrap();
        let s2: Session = serde_json::from_str(&j).unwrap();
        assert_eq!(s2.account, "user@x.com");
        assert_eq!(s2.room_id, 42);
        assert_eq!(s2.room_name, "示例直播间");
        assert_eq!(s2.env, "production");
    }
}
