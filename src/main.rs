// firepush - pcpush UI based on GPUI-Component
// Ref: D:\work6\allproject_wm\saas-live\saas-live-pcpush (Tauri 2.0 source)

use gpui::*;
mod pcpush_ui;
use pcpush_ui::app::PcpushApp;

fn main() {
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);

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
                    title: Some("长轻AI主播推流工具".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |_, cx| {
                let app = PcpushApp::new(cx);
                cx.new(|_| app)
            },
        )
        .expect("Failed to open window");
    });
}
