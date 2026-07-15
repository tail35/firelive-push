use gpui::*;
use gpui::AssetSource;
use gpui_component_assets::Assets as BaseAssets;
use std::borrow::Cow;
mod pcpush_ui;
mod config;
mod streaming;
use pcpush_ui::app::PcpushApp;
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

fn main() {
    gpui_platform::application()
        .with_assets(FirepushAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);

            let app_config = AppConfig::load();
            let _ = app_config;

            let bounds = Bounds::new(
                Default::default(),
                gpui::Size {
                    width: px(1280.0),
                    height: px(800.0),
                },
            );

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
