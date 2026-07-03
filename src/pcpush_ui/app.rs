use gpui::*;
use gpui_component::StyledExt;
use super::types::*;

/// 主窗口 — pcpush 复刻
pub struct PcpushApp {
    right_width: f32,
    is_streaming: bool,
    is_recording: bool,
    frames_rendered: u64,
    fps_display: SharedString,
    scenes: Vec<PcpushScene>,
    active_scene_id: String,
}

impl PcpushApp {
    pub fn new(_cx: &mut App) -> Self {
        Self {
            right_width: 300.0,
            is_streaming: false,
            is_recording: false,
            frames_rendered: 0,
            fps_display: "0 FPS".into(),
            scenes: vec![
                PcpushScene { id: "scene_1".to_string(), name: "场景 1".to_string(), sources: vec![] },
                PcpushScene { id: "scene_2".to_string(), name: "场景 2".to_string(), sources: vec![] },
            ],
            active_scene_id: "scene_1".to_string(),
        }
    }
}

impl Render for PcpushApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let stream_bg = if self.is_streaming { rgb(0xa6e3a1) } else { rgb(0x585b70) };
        let record_bg = if self.is_recording { rgb(0xf38ba8) } else { rgb(0x585b70) };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            // TitleBar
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
                            .child(div().text_color(rgb(0xf38ba8)).text_xs().font_bold().child("🔥 PC Push"))
                            .child(div().text_color(rgb(0xa6adc8)).text_xs().child("长轻AI主播推流工具"))
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .pr_2()
                            .gap_1()
                            .child(
                                div().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_color(rgb(0xcdd6f4)).text_xs().child("直播间")
                            )
                            .child(
                                div().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_color(rgb(0xcdd6f4)).text_xs().child("设置")
                            )
                            .child(
                                div().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_color(rgb(0xcdd6f4)).text_xs().child("登录")
                            )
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
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_lg()
                                            .text_color(rgb(0x45475a))
                                            .child("📹")
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(0x585b70))
                                            .text_sm()
                                            .font_bold()
                                            .child("D3D11 Preview — Frame Buffer")
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(0x45475a))
                                            .text_xs()
                                            .child("等待摄像头/D3D11 帧数据注入...")
                                    )
                                    .child(
                                        div()
                                            .gap_4()
                                            .flex()
                                            .items_center()
                                            .child(
                                                div()
                                                    .px_3()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(0x181825))
                                                    .border_1()
                                                    .border_color(rgb(0x313244))
                                                    .text_color(rgb(0x6c7086))
                                                    .text_xs()
                                                    .child(format!("Frames: {}", self.frames_rendered))
                                            )
                                            .child(
                                                div()
                                                    .px_3()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(rgb(0x181825))
                                                    .border_1()
                                                    .border_color(rgb(0x313244))
                                                    .text_color(rgb(0x6c7086))
                                                    .text_xs()
                                                    .child(self.fps_display.clone())
                                            )
                                    )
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
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(stream_bg)
                                            .text_color(if self.is_streaming { rgb(0x1e1e2e) } else { rgb(0xcdd6f4) })
                                            .text_xs()
                                            .font_bold()
                                            .child("▶ 推流")
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(record_bg)
                                            .text_color(if self.is_recording { rgb(0x1e1e2e) } else { rgb(0xcdd6f4) })
                                            .text_xs()
                                            .font_bold()
                                            .child("⏺ 录制")
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(rgb(0x585b70))
                                            .text_color(rgb(0xcdd6f4))
                                            .text_xs()
                                            .child("📷 截图")
                                    )
                                    .child(div().h_full().border_l_1().border_color(rgb(0x313244)))
                                    .children(self.scenes.iter().map(|s| {
                                        div()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(if s.id == self.active_scene_id { rgb(0x45475a) } else { rgb(0x313244) })
                                            .text_color(if s.id == self.active_scene_id { rgb(0xcdd6f4) } else { rgb(0x6c7086) })
                                            .text_xs()
                                            .child(s.name.clone())
                                    }))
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
                                    .text_xs()
                                    .child("源列表:")
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_color(rgb(0xcdd6f4)).text_xs().child("📷 摄像头"))
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_color(rgb(0xcdd6f4)).text_xs().child("🖥 屏幕"))
                                    .child(div().px_2().py_1().rounded_sm().bg(rgb(0x585b70)).text_color(rgb(0xcdd6f4)).text_xs().child("+ 新增"))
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
                            .child(
                                div()
                                    .flex_1()
                                    .p_2()
                                    .text_color(rgb(0x6c7086))
                                    .text_xs()
                                    .child("Chat messages:")
                                    .child(div().mt_1().px_2().py_1().rounded_sm().bg(rgb(0x313244)).text_xs().child("[12:30] 🤖 系统：欢迎来到直播间！"))
                                    .child(div().mt_1().px_2().py_1().rounded_sm().bg(rgb(0x45475a)).text_xs()
                                        .child(div().text_xs().text_color(rgb(0xf38ba8)).font_bold().child("👤 观众001"))
                                        .child(div().text_xs().text_color(rgb(0xcdd6f4)).child("主播好！")))
                            )
                            .child(
                                div()
                                    .h(px(48.0))
                                    .bg(rgb(0x181825))
                                    .border_t_1()
                                    .border_color(rgb(0x313244))
                                    .flex()
                                    .items_center()
                                    .px_2()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .px_3()
                                            .py_1_5()
                                            .rounded_sm()
                                            .bg(rgb(0x313244))
                                            .text_color(rgb(0x6c7086))
                                            .text_xs()
                                            .child("输入弹幕...")
                                    )
                                    .child(
                                        div()
                                            .px_4()
                                            .py_1_5()
                                            .rounded_sm()
                                            .bg(rgb(0x89b4fa))
                                            .text_color(rgb(0x1e1e2e))
                                            .text_xs()
                                            .font_bold()
                                            .child("发送")
                                    )
                            )
                    )
            )
    }
}
