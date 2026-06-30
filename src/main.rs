// firepush - System tray notification push app.
// gpui-component (longbridge) + gpui from zed-industries/zed

use gpui::*;
use gpui_component::StyledExt;

struct FirepushApp;

impl Render for FirepushApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .size_full()
            .bg(rgb(0x181825))
            .text_color(rgb(0xcdd6f4))
            .child(
                // Title bar
                div()
                    .h(px(32.0))
                    .flex()
                    .flex_row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .bg(rgb(0x181825))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .pl_2()
                            .child(
                                div()
                                    .text_color(rgb(0xf38ba8))
                                    .child("🔥 firepush"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .pr_2()
                            .child(
                                div()
                                    .id("minimize-btn")
                                    .pl_2()
                                    .pr_2()
                                    .cursor_pointer()
                                    .child("─")
                                    .on_click(|_, w, _| w.minimize_window())
                            )
                            .child(
                                div()
                                    .id("zoom-btn")
                                    .pl_2()
                                    .pr_2()
                                    .cursor_pointer()
                                    .child("□")
                                    .on_click(|_, w, _| w.zoom_window())
                            )
                            .child(
                                div()
                                    .id("close-btn")
                                    .pl_2()
                                    .pr_2()
                                    .cursor_pointer()
                                    .child("✕")
                                    .on_click(|_, w, _| w.remove_window())
                            ),
                    ),
            )
            .child(
                // Body
                div()
                    .v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(div().text_2xl().child("🔥 firepush"))
                    .child(
                        div()
                            .text_color(rgb(0xa6adc8))
                            .child("Notification push service — running in system tray"),
                    ),
            )
    }
}

fn main() {
    gpui_platform::application().run(move |cx: &mut App| {
        // Must be called before using any GPUI Component features.
        gpui_component::init(cx);

        cx.background_executor().spawn(async move {
            // TODO: tray setup
            loop {
                smol::Timer::after(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();

        let bounds = Bounds::new(
            Default::default(),
            gpui::Size {
                width: px(400.0),
                height: px(300.0),
            },
        );
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| FirepushApp),
        )
        .expect("Failed to open window");
    });
}
