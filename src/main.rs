use gpui::*;
use gpui::AssetSource;
use gpui_component_assets::Assets as BaseAssets;
use std::borrow::Cow;
mod pcpush_ui;
mod config;
use pcpush_ui::app::PcpushApp;
use config::AppConfig;

// 内联 lock / unlock 图标 SVG（gpui-component 自带图标集无 lock，
// 用 currentColor 随主题着色）。作为资产源的补充服务提供。
const LOCK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>"#;
const UNLOCK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/></svg>"#;

/// 包装 gpui-component 的资产源，额外提供 lock / unlock 图标（不修改 git 依赖）。
struct FirepushAssets;

impl AssetSource for FirepushAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match path {
            "icons/lock.svg" => Ok(Some(Cow::Borrowed(LOCK_SVG.as_bytes()))),
            "icons/unlock.svg" => Ok(Some(Cow::Borrowed(UNLOCK_SVG.as_bytes()))),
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
                        title: Some("长轻AI主播".into()),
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
