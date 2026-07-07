use gpui::*;
mod pcpush_ui;
mod config;
use pcpush_ui::app::PcpushApp;
use config::AppConfig;

fn main() {
    gpui_platform::application().run(move |cx: &mut App| {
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
