use gpui::*;
use gpui_component::StyledExt;

/// 主窗口 — pcpush 复刻
pub struct PcpushApp {
    right_width: f32,
}

impl PcpushApp {
    pub fn new(_cx: &mut App) -> Self {
        Self { right_width: 300.0 }
    }
}

impl Render for PcpushApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            // TitleBar (no custom window controls — use native titlebar)
            .child(
                div()
                    .h(px(32.0))
                    .bg(rgb(0x1e1e2e))
                    .border_b_1()
                    .border_color(rgb(0x313244))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pl_2()
                            .gap_2()
                            .child(div().text_color(rgb(0xf38ba8)).text_xs().font_semibold().child("🔥 PC Push"))
                            .child(div().text_color(rgb(0xa6adc8)).text_xs().child("长轻AI主播推流工具"))
                    )
            )
            // Main content
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_1()
                                    .bg(rgb(0x11111b))
                                    .border_1()
                                    .border_color(rgb(0x313244))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(div().text_color(rgb(0x45475a)).text_sm().child("D3D11 Preview"))
                            )
                            .child(
                                div()
                                    .h(px(40.0))
                                    .bg(rgb(0x1e1e2e))
                                    .border_t_1()
                                    .border_color(rgb(0x313244))
                                    .flex()
                                    .items_center()
                                    .px_2()
                                    .gap_2()
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x585b70)).text_color(rgb(0xcdd6f4)).text_xs().font_semibold().child("▶ 推流"))
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x585b70)).text_color(rgb(0xcdd6f4)).text_xs().font_semibold().child("⏺ 录制"))
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x585b70)).text_color(rgb(0xcdd6f4)).text_xs().child("📷 截图"))
                                    .child(div().h_full().border_l_1().border_color(rgb(0x313244)))
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x45475a)).text_color(rgb(0xcdd6f4)).text_xs().child("场景 1"))
                            )
                            .child(
                                div()
                                    .h(px(20.0))
                                    .bg(rgb(0x181825))
                                    .border_t_1()
                                    .border_color(rgb(0x313244))
                                    .flex()
                                    .items_center()
                                    .px_2()
                                    .gap_3()
                                    .text_color(rgb(0x6c7086))
                                    .text_xs()
                                    .child("H.264")
                                    .child("1920×1080")
                                    .child("30fps")
                                    .child("CPU 0%")
                                    .child("MEM 0%")
                                    .child("00:00:00")
                            )
                    )
                    .child(div().w(px(4.0)).bg(rgb(0x313244)))
                    .child(
                        div()
                            .w(px(self.right_width))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .bg(rgb(0x1e1e2e))
                            .border_l_1()
                            .border_color(rgb(0x313244))
                            .child(div().flex_1().p_2().text_color(rgb(0x6c7086)).text_xs()
                                .child("Chat messages:")
                                .child(div().mt_1().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_xs().child("[12:30] 系统：欢迎来到直播间！"))
                                .child(div().mt_1().px_2().py_1().rounded_sm().bg(rgb(0x45475a)).text_xs()
                                    .child(div().text_xs().text_color(rgb(0xf38ba8)).font_semibold().child("观众001"))
                                    .child(div().text_xs().text_color(rgb(0xcdd6f4)).child("主播好！"))))
                            .child(div().h(px(32.0)).bg(rgb(0x181825)).border_t_1().border_color(rgb(0x313244)).flex().items_center().px_2().gap_2()
                                .child(div().flex_1().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_color(rgb(0x6c7086)).text_xs().child("Send a message..."))
                                .child(div().px_3().py_1().rounded_sm().bg(rgb(0x89b4fa)).text_color(rgb(0x1e1e2e)).text_xs().font_semibold().child("Send")))
                    )
            )
    }
}
