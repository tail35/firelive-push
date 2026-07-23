use gpui::*;
use gpui::AssetSource;
use gpui_component_assets::Assets as BaseAssets;
use std::borrow::Cow;
use std::io::Write;
mod pcpush_ui;
mod config;
mod streaming;
use pcpush_ui::app::PcpushApp;
use pcpush_ui::config::load_session;
use config::AppConfig;

// 内联 lock / unlock 图标 SVG（gpui-component 自带图标集无 lock，
// 用 currentColor 随主题着色）。作为资产源的补充服务提供。
const LOCK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>"#;
const UNLOCK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/></svg>"#;
// 摄像头 / 屏幕采集图标（gpui-component 自带图标集无 camera / monitor）。
const CAMERA_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/></svg>"#;
const MONITOR_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="14" x="2" y="3" rx="2"/><path d="M8 21h8"/><path d="M12 17v4"/></svg>"#;
// 菜单用图标（gpui-component 自带图标集缺这些类型）。currentColor 随主题着色。
const GAMEPAD_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="6" x2="10" y1="11" y2="11"/><line x1="8" x2="8" y1="9" y2="13"/><line x1="15" x2="15.01" y1="12" y2="12"/><line x1="18" x2="18.01" y1="10" y2="10"/><path d="M17.32 5H6.68a4 4 0 0 0-3.978 3.59c-.006.052-.01.101-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.544-.604-6.584-.685-7.258-.007-.05-.011-.1-.017-.152A4 4 0 0 0 17.32 5z"/></svg>"#;
const IMAGE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>"#;
const FILM_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18"/><path d="M3 7.5h4"/><path d="M3 12h18"/><path d="M3 16.5h4"/><path d="M17 3v18"/><path d="M17 7.5h4"/><path d="M17 16.5h4"/></svg>"#;
const TYPE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/></svg>"#;
const MIC_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19v3"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><rect width="6" height="11" x="9" y="3" rx="2"/></svg>"#;
const VOLUME2_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="M16 9a5 5 0 0 1 0 6"/><path d="M19.364 18.364a9 9 0 0 0 0-12.728"/></svg>"#;
const LAYERS_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/></svg>"#;
// 窗口采集图标（gpui-component 自带图标集无 window）。currentColor 随主题着色。
const WINDOW_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="14" x="3" y="5" rx="2"/><path d="M3 9h18"/><path d="M7 6.5h.01"/><path d="M9.5 6.5h.01"/></svg>"#;
// 音频源可见性图标：声波 = 在发声，声波+斜杠 = 静音（替代画布源的 Eye/EyeOff 隐喻）。
const AUDIO_ON_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="12" r="1.6" fill="currentColor" stroke="none"/><path d="M9 8a4 4 0 0 1 0 8"/><path d="M12.5 5.5a8 8 0 0 1 0 13"/></svg>"#;
const AUDIO_OFF_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="12" r="1.6" fill="currentColor" stroke="none"/><path d="M9 8a4 4 0 0 1 0 8"/><path d="M12.5 5.5a8 8 0 0 1 0 13"/><line x1="3" y1="3" x2="20" y2="20"/></svg>"#;
// 混音器静音态图标：麦克风 + 斜杠 / 喇叭 + ✕（静音）。currentColor 随主题着色。
const MIC_OFF_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="2" x2="22" y1="2" y2="22"/><path d="M18.89 13.23A7.12 7.12 0 0 0 19 12v-2"/><path d="M5 10v2a7 7 0 0 0 12 5"/><path d="M15 9.34V5a3 3 0 0 0-5.68-1.33"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12"/><line x1="12" x2="12" y1="19" y2="22"/></svg>"#;
const VOLUME_X_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><line x1="22" x2="16" y1="9" y2="15"/><line x1="16" x2="22" y1="9" y2="15"/></svg>"#;
// 三点菜单（更多）图标：三个实心竖排圆点，笔画饱满、与静音图标一套渲染路径。
const MORE_VERTICAL_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="none"><circle cx="12" cy="5" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="12" cy="19" r="1.7"/></svg>"#;

/// 包装 gpui-component 的资产源，额外提供 lock / unlock / camera / monitor / 音频源耳朵 及菜单用图标（不修改 git 依赖）。
struct FirepushAssets;

impl AssetSource for FirepushAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/lock.svg" => Ok(Some(Cow::Borrowed(LOCK_SVG.as_bytes()))),
            "icons/unlock.svg" => Ok(Some(Cow::Borrowed(UNLOCK_SVG.as_bytes()))),
            "icons/camera.svg" => Ok(Some(Cow::Borrowed(CAMERA_SVG.as_bytes()))),
            "icons/monitor.svg" => Ok(Some(Cow::Borrowed(MONITOR_SVG.as_bytes()))),
            "icons/gamepad.svg" => Ok(Some(Cow::Borrowed(GAMEPAD_SVG.as_bytes()))),
            "icons/image.svg" => Ok(Some(Cow::Borrowed(IMAGE_SVG.as_bytes()))),
            "icons/film.svg" => Ok(Some(Cow::Borrowed(FILM_SVG.as_bytes()))),
            "icons/type.svg" => Ok(Some(Cow::Borrowed(TYPE_SVG.as_bytes()))),
            "icons/mic.svg" => Ok(Some(Cow::Borrowed(MIC_SVG.as_bytes()))),
            "icons/mic-off.svg" => Ok(Some(Cow::Borrowed(MIC_OFF_SVG.as_bytes()))),
            "icons/volume-2.svg" => Ok(Some(Cow::Borrowed(VOLUME2_SVG.as_bytes()))),
            "icons/volume-x.svg" => Ok(Some(Cow::Borrowed(VOLUME_X_SVG.as_bytes()))),
            "icons/more-vertical.svg" => Ok(Some(Cow::Borrowed(MORE_VERTICAL_SVG.as_bytes()))),
            "icons/layers.svg" => Ok(Some(Cow::Borrowed(LAYERS_SVG.as_bytes()))),
            "icons/window.svg" => Ok(Some(Cow::Borrowed(WINDOW_SVG.as_bytes()))),
            "icons/audio-on.svg" => Ok(Some(Cow::Borrowed(AUDIO_ON_SVG.as_bytes()))),
            "icons/audio-off.svg" => Ok(Some(Cow::Borrowed(AUDIO_OFF_SVG.as_bytes()))),
            _ => BaseAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        BaseAssets.list(path)
    }
}

struct FileLogger {
    file: std::sync::Mutex<std::fs::File>,
}

impl log::Log for FileLogger {
    fn enabled(&self, _metadata: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        if let Ok(mut f) = self.file.lock() {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let _ = writeln!(
                f,
                "[{}.{:03}] {:>5} {}",
                t.as_secs(),
                t.subsec_millis(),
                record.level(),
                record.args()
            );
        }
    }
    fn flush(&self) {
        let _ = self.file.lock().map(|mut f| f.flush());
    }
}

/// 初始化文件日志（GUI 程序无控制台，必须把日志落盘才能事后排查推流问题）。
/// 写到 %APPDATA%/firepush/firepush.log。仅首次调用生效（重复调用被忽略）。
fn init_file_logger() {
    if let Some(dir) = dirs::config_dir() {
        let dir = dir.join("firepush");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("firepush.log"))
        {
            let _ = log::set_boxed_logger(Box::new(FileLogger {
                file: std::sync::Mutex::new(f),
            }))
            .map(|()| log::set_max_level(log::LevelFilter::Info));
        }
    }
}

fn main() {
    init_file_logger();

    // 打开 exe 即异步探测本机真实可用的编码器（打开级：真打开一次验证显卡存在），
    // 结果写入 %APPDATA%/firepush/config/encoders_cache.json；设置对话框只读取该缓存。
    #[cfg(feature = "live")]
    {
        std::thread::spawn(|| {
            crate::streaming::probe::probe_and_cache_encoders();
        });
    }

    gpui_platform::application()
        .with_assets(FirepushAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);

            let app_config = AppConfig::load();
            let _ = app_config;

            let size = Size {
                width: px(1280.0),
                height: px(800.0),
            };

            // 主窗口启动定位：
            // - 若已保存过位置（win_w>0），则恢复到上次位置（并 clamp 到主显示器内，防显示器断开后跑到屏外）；
            // - 否则（首次启动）在主显示器居中。
            let mut bounds = match load_session() {
                Some(s) if s.win_w > 1.0 && s.win_h > 1.0 => {
                    Bounds::new(
                        Point::new(px(s.win_x as f32), px(s.win_y as f32)),
                        size,
                    )
                }
                _ => Bounds::centered(None, size, cx),
            };
            if let Some(disp) = cx.primary_display() {
                let db = disp.bounds();
                let x = (bounds.origin.x.as_f32())
                    .max(db.origin.x.as_f32())
                    .min(db.origin.x.as_f32() + db.size.width.as_f32() - 200.0);
                let y = (bounds.origin.y.as_f32())
                    .max(db.origin.y.as_f32())
                    .min(db.origin.y.as_f32() + db.size.height.as_f32() - 200.0);
                bounds.origin = Point::new(px(x), px(y));
            }

            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("firelive Ai主播".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| {
                        let view = cx.new(|cx| PcpushApp::new(window, cx));
                        gpui_component::Root::new(view, window, cx)
                    })
                },
            )
            .expect("Failed to open window");
        });
}

// ── 自测：用环境变量 RTMP_PUSH_URL 指定的真实推流地址做端到端验证（不依赖本地 mediamtx）──
// 用法：RTMP_PUSH_URL="rtmp://host/app/key" cargo test --features live --bin firepush push_to_rtmp_url -- --nocapture
// 未设置该变量时测试自动跳过，避免污染默认 `cargo test`。
// ── 自测：端到端真实推流（采集→转码→推流）──────────────────────────────────
// 用法（任选其一）：
//   1) 显式给地址：  RTMP_PUSH_URL="rtmp://host/app/key" cargo test --features live --bin firepush push_to_rtmp_url -- --nocapture
//   2) 自动用已登录保存的地址：  cargo test --features live --bin firepush push_to_rtmp_url -- --nocapture
//      自测会从 %APPDATA%/firepush/config/login.json 读取"获取的服务器推流url"（优先未过期的 tc），
//      直接推向真实服务器，验证"video_packets>0 且 push_errors==0"。
// 未设置地址且无登录态时测试自动跳过，避免污染默认 `cargo test`。
#[cfg(all(test, feature = "live"))]
mod rtmp_self_test {
    use crate::streaming::mixer::AudioGainState;
    use crate::streaming::{LiveCanvas, RecordingParams, StreamingConfig, StreamingEngine, VideoSource};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[derive(serde::Deserialize)]
    struct LoginJson {
        #[serde(default)]
        push_urls: Vec<PushEntry>,
    }
    #[derive(serde::Deserialize)]
    struct PushEntry {
        #[serde(default)]
        provider: String,
        #[serde(default)]
        url: String,
    }

    /// 隐藏推流地址里的 txSecret/wsSecret/txTime 等敏感查询参数，日志里只留 host/app/stream。
    fn mask_secret(url: &str) -> String {
        match url.find('?') {
            Some(i) => format!("{}?<hidden>", &url[..i]),
            None => url.to_string(),
        }
    }

    /// 解析 query 里的 txTime(hex)/wsTime(decimal)，过期返回 true。
    fn url_expired(url: &str) -> bool {
        if let Some(q) = url.find('?').map(|i| &url[i + 1..]) {
            for kv in q.split('&') {
                let mut it = kv.splitn(2, '=');
                let k = it.next().unwrap_or("");
                let v = it.next().unwrap_or("");
                let ts = if k == "txTime" {
                    u64::from_str_radix(v, 16).ok()
                } else if k == "wsTime" {
                    v.parse::<u64>().ok()
                } else {
                    None
                };
                if let Some(ts) = ts {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    if ts < now {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// 获取一个可用（未过期）的推流地址：环境变量 > 已登录保存的地址。
    fn obtain_push_url() -> Option<(String, String)> {
        // 1) 环境变量优先（用户显式提供的全新地址）
        if let Ok(u) = std::env::var("RTMP_PUSH_URL") {
            if !u.is_empty() {
                return Some((u, "env:RTMP_PUSH_URL".into()));
            }
        }
        // 2) 已登录保存的推流地址（token 仍有效时由后台下发，即"获取的服务器推流url"）
        if let Some(dir) = dirs::config_dir() {
            let p = dir
                .join("firepush")
                .join("config")
                .join("login.json");
            if let Ok(s) = std::fs::read_to_string(&p) {
                if let Ok(lj) = serde_json::from_str::<LoginJson>(&s) {
                    // 优先未过期的 tc，其次任意未过期的
                    for e in lj.push_urls.iter() {
                        if e.provider == "tc" && !url_expired(&e.url) {
                            return Some((e.url.clone(), format!("login.json[{}]", e.provider)));
                        }
                    }
                    for e in lj.push_urls.iter() {
                        if !url_expired(&e.url) {
                            return Some((e.url.clone(), format!("login.json[{}]", e.provider)));
                        }
                    }
                    if let Some(e) = lj.push_urls.first() {
                        return Some((
                            e.url.clone(),
                            format!("login.json[{}](未做过期校验)", e.provider),
                        ));
                    }
                } else {
                    println!("[SELFTEST] 解析 login.json 失败");
                }
            } else {
                println!("[SELFTEST] 未找到 login.json（请先在 GUI 登录）");
            }
        }
        None
    }

    #[test]
    fn push_to_rtmp_url() {
        // 初始化日志：让引擎的 log::info!/error! 在 --nocapture 下可见（GUI 里走 FileLogger）
        let _ = env_logger::builder()
            .filter_level(log::LevelFilter::Info)
            .is_test(true)
            .try_init();

        let (url, source) = match obtain_push_url() {
            Some(x) => x,
            None => {
                println!("[SELFTEST] 未找到可用推流地址：请设置 RTMP_PUSH_URL 或在 GUI 登录后重试");
                return;
            }
        };
        println!(
            "[SELFTEST] 使用推流地址来源: {} | 地址: {}",
            source,
            mask_secret(&url)
        );

        // 采集：造一个"活的"测试画面（每帧平移的彩色条），证明推流的是真实视频帧。
        let w = 640u32;
        let h = 360u32;
        let canvas: Arc<LiveCanvas> = LiveCanvas::new(w, h);
        let pub_canvas = canvas.clone();
        let pub_thread = std::thread::spawn(move || {
            let mut phase: u32 = 0;
            for _ in 0..400 {
                phase = phase.wrapping_add(3);
                let mut frame = vec![0u8; (w * h * 4) as usize];
                let shift = phase as usize;
                for y in 0..h as usize {
                    let g = ((y + shift) % 256) as u8;
                    for x in 0..w as usize {
                        let i = (y * w as usize + x) * 4;
                        frame[i] = ((x + shift) % 256) as u8; // R
                        frame[i + 1] = g; // G
                        frame[i + 2] = 128; // B
                        frame[i + 3] = 255; // A
                    }
                }
                pub_canvas.publish(frame, w, h);
                std::thread::sleep(Duration::from_millis(33));
            }
        });

        // 转码 + 推流配置
        let mut cfg = StreamingConfig::default();
        cfg.rtmp_primary_url = url.clone();
        cfg.video_source = VideoSource::Camera;
        cfg.output_width = w;
        cfg.output_height = h;
        cfg.fps = 30;
        cfg.desktop_audio = false;
        cfg.microphone_device = None;
        cfg.test_tone = true; // 无真实音源时注入合成正弦波，验证音频整链

        let start = Instant::now();
        let audio_gain = std::sync::Arc::new(std::sync::Mutex::new(AudioGainState::default()));
        let mut engine = match StreamingEngine::start(cfg, canvas.clone(), audio_gain, None) {
            Ok(e) => e,
            Err(e) => {
                let _ = pub_thread.join();
                panic!("[SELFTEST] start 失败: {:?}", e);
            }
        };
        println!(
            "[SELFTEST] 引擎已启动，等待与服务器建立 RTMP 连接 (最多 15s) -> {}",
            mask_secret(&url)
        );
        match engine.wait_connected(Duration::from_secs(15)) {
            Ok(()) => println!("[SELFTEST] ✅ 已与服务器建立 RTMP 连接 (write_header 成功)"),
            Err(e) => {
                let _ = engine.stop();
                let _ = pub_thread.join();
                panic!("[SELFTEST] ❌ 连接失败: {}", e);
            }
        }

        // 推 8 秒，期间引擎持续写视频包
        let push_secs = 8u64;
        std::thread::sleep(Duration::from_secs(push_secs));
        let v = engine.video_packets();
        let a = engine.audio_packets();
        let errs = engine.push_error_count();
        println!(
            "[SELFTEST] 推流 {}s: video_packets={} audio_packets={} push_errors={}",
            push_secs, v, a, errs
        );
        let _ = engine.stop();
        let _ = pub_thread.join();
        println!("[SELFTEST] 总耗时 {:.1}s", start.elapsed().as_secs_f64());
        if v == 0 || a == 0 || errs > 0 {
            panic!(
                "[SELFTEST] ❌ 推流未真正写出数据 (video_packets={}, audio_packets={}, push_errors={})",
                v, a, errs
            );
        }
        println!(
            "[SELFTEST] ✅ 推流成功：服务器已接收视频包 {} 个，写包错误 {} 个",
            v, errs
        );
    }
}
