//! 音频通道设置对话框（麦克风 / 系统声音），OBS 风格：
//! 精简为「只有一个设备下拉」+ 取消/确定。
//! 电平表 / 音量 / 静音 / 降噪等已全部移到混音器通道条上，这里不再重复。
use gpui::*;
use gpui_component::select::*;
use gpui_component::IndexPath;

use crate::pcpush_ui::app::PcpushApp;
use crate::pcpush_ui::app::{
    ACCENT, BG_DANGER, BG_PRIMARY, BG_SECONDARY, BORDER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::streaming::audio_level::{
    list_audio_devices, AudioKind, DEFAULT_DEVICE_LABEL,
};

/// 打开音频设置对话框（独立 GPUI 窗口），仿 open_source_props_window 的 defer + 独立窗口写法。
pub fn open_audio_props_window(cx: &mut App, main_app: WeakEntity<PcpushApp>, source_id: String) {
    let ma = main_app.clone();
    let sid = source_id.clone();
    cx.defer(move |cx| {
        let ma2 = ma.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    Size {
                        width: px(400.0),
                        height: px(180.0),
                    },
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("音频设置".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                is_movable: true,
                is_resizable: false,
                is_minimizable: true,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let view = cx.new(|cx| AudioPropsWindow::new(window, cx, ma2.clone(), sid.clone()));
                    gpui_component::Root::new(view, window, cx)
                })
            },
        )
        .ok();
    });
}

struct AudioPropsWindow {
    main_app: WeakEntity<PcpushApp>,
    source_id: String,
    name: String,
    kind: AudioKind,
    device_sel: Entity<SelectState<Vec<String>>>,
}

impl AudioPropsWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: WeakEntity<PcpushApp>, source_id: String) -> Self {
        let (name, kind, device) = main_app
            .update(cx, |a, _cx| a.audio_meta(&source_id))
            .unwrap_or(None)
            .unwrap_or((String::new(), AudioKind::Mic, String::new()));

        let devices = list_audio_devices(kind);
        let mut options: Vec<String> = vec![DEFAULT_DEVICE_LABEL.to_string()];
        options.extend(devices.iter().cloned());
        let selected_index = if device.is_empty() {
            0
        } else {
            options.iter().position(|o| o == &device).unwrap_or(0)
        };

        let device_sel = cx.new(|cx| {
            SelectState::new(options, Some(IndexPath::new(selected_index)), window, cx)
        });

        Self {
            main_app,
            source_id,
            name,
            kind,
            device_sel,
        }
    }

    /// 把选中的设备写回主应用（并据变化重启监控）。
    fn apply(&mut self, cx: &mut Context<Self>) {
        let device = self
            .device_sel
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let device = if device == DEFAULT_DEVICE_LABEL {
            String::new()
        } else {
            device
        };
        if let Some(app) = self.main_app.upgrade() {
            let sid = self.source_id.clone();
            app.update(cx, |a, _cx| a.set_audio_device(&sid, device));
        }
    }
}

impl Render for AudioPropsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_mic = self.kind == AudioKind::Mic;
        let type_name = if is_mic { "麦克风" } else { "系统声音" };

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(audio_titlebar(&self.name, type_name))
            .child(
                div()
                    .flex_1()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(sec_title("设备"))
                    .child(div().w_full().child(Select::new(&self.device_sel))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(cancel_btn(cx))
                    .child(ok_btn(cx)),
            )
    }
}

fn audio_titlebar(name_disp: &str, type_name: &str) -> AnyElement {
    div().h(px(38.0)).flex().items_center().px(px(14.0))
        .bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgb(BORDER)).flex_shrink_0()
        .child(div().text_color(rgb(TEXT_PRIMARY)).text_sm().child(format!("音频设置 · {}", name_disp)))
        .child(div().ml(px(8.0)).text_xs().text_color(rgb(TEXT_MUTED)).child(type_name.to_string()))
        .child(div().id("ap-drag").flex_1().h_full().window_control_area(WindowControlArea::Drag))
        .child(
            div().id("ap-close").w(px(40.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("✕").window_control_area(WindowControlArea::Close)
                .hover(|s| s.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff))),
        )
        .into_any_element()
}

// ── 小部件 ──
fn sec_title(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_MUTED)).pb(px(4.0)).border_b_1().border_color(rgb(BORDER)).child(text.to_string())
}

fn cancel_btn(cx: &mut Context<AudioPropsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("取消")
        .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| {
            w.remove_window();
        }))
        .into_any_element()
}

fn ok_btn(cx: &mut Context<AudioPropsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("确定")
        .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, w, cx| {
            v.apply(cx);
            w.remove_window();
        }))
        .into_any_element()
}
