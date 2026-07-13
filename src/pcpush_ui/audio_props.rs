//! 音频源设置对话框（麦克风 / 系统声音），OBS 风格：
//! 顶部全量程分段电平表（实时从监控引擎读取）+ 设备下拉 + 音量滑块 + 降噪开关。
use gpui::*;
use gpui_component::input::{Input, InputState};
use gpui_component::select::*;
use gpui_component::IndexPath;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::slider::{Slider, SliderState};
use smol::Timer;

use crate::pcpush_ui::app::PcpushApp;
use crate::pcpush_ui::app::{
    ACCENT, BG_ACTIVE, BG_DANGER, BG_PRIMARY, BG_SECONDARY, BG_SUCCESS, BG_WARNING, BORDER,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::pcpush_ui::types::{AudioProps, SourceType};
use crate::streaming::audio_level::{
    kind_of_source_type, list_audio_devices, AudioKind, AudioLevel, DEFAULT_DEVICE_LABEL,
    METER_POLL_INTERVAL,
};
use serde_json::Value;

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
                        width: px(440.0),
                        height: px(430.0),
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
    kind: AudioKind,
    source_type: SourceType,
    name_ent: Entity<InputState>,
    device_sel: Entity<SelectState<Vec<String>>>,
    vol_ent: Entity<SliderState>,
    /// 音量百分比（与滑块同步，供确定时写回与文案显示）
    volume: f32,
    /// 降噪开关
    denoise: bool,
}

impl AudioPropsWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: WeakEntity<PcpushApp>, source_id: String) -> Self {
        let (stype, name, config, _x, _y, _w, _h) = main_app
            .update(cx, |a, _cx| a.read_source(&source_id))
            .unwrap_or(None)
            .unwrap_or((SourceType::Mic, String::new(), Value::Null, 0.0, 0.0, 320, 80));
        let props: AudioProps = serde_json::from_value(config.clone()).unwrap_or_default();
        let kind = kind_of_source_type(stype).unwrap_or(AudioKind::Mic);

        let devices = list_audio_devices(kind);
        let mut options: Vec<String> = vec![DEFAULT_DEVICE_LABEL.to_string()];
        options.extend(devices.iter().cloned());
        let selected_index = if props.device.is_empty() {
            0
        } else {
            options.iter().position(|o| o == &props.device).unwrap_or(0)
        };

        let device_sel = cx.new(|cx| {
            SelectState::new(options, Some(IndexPath::new(selected_index)), window, cx)
        });
        let vol_ent = cx.new(|_cx| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(props.volume)
        });
        let name_ent = Self::new_input(window, cx, "源名称", &name);

        let volume = props.volume;
        let denoise = props.denoise;

        // 音量滑块当前值在每个 render 帧从 vol_ent 实时读取（spawn 循环每 50ms notify 触发重绘），
        // 无需 subscribe；确定时再写回主应用。

        // 电平表定时刷新（50ms 轮询），让「一闪一闪」持续动起来
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(METER_POLL_INTERVAL).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            main_app,
            source_id,
            kind,
            source_type: stype,
            name_ent,
            device_sel,
            vol_ent,
            volume,
            denoise,
        }
    }

    fn new_input(window: &mut Window, cx: &mut Context<Self>, placeholder: &str, value: &str) -> Entity<InputState> {
        let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()));
        e.update(cx, |st, c| {
            st.set_value(value.to_string(), window, c);
        });
        e
    }

    /// 把当前控件值写回主应用的源 config，并据设备变化重启监控。
    fn apply(&mut self, cx: &mut Context<Self>) {
        let name = self.name_ent.read(cx).value().to_string();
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
        let props = AudioProps {
            device,
            volume: self.volume,
            denoise: self.denoise,
        };
        if let Some(app) = self.main_app.upgrade() {
            let sid = self.source_id.clone();
            app.update(cx, |a, _cx| a.apply_audio_props(&sid, name, props));
        }
        cx.notify();
    }
}

impl Render for AudioPropsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 实时同步滑块当前值到本地缓存（供文案与确定写回使用；spawn 循环每 50ms 触发重绘）
        self.volume = self.vol_ent.read(cx).value().start();
        let level = self
            .main_app
            .upgrade()
            .and_then(|app| app.read(cx).audio_level_of(&self.source_id));
        let is_mic = self.kind == AudioKind::Mic;
        let type_name = if is_mic { "麦克风" } else { "系统声音" };
        let name_disp = self.name_ent.read(cx).value().to_string();

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(audio_titlebar(&name_disp, type_name))
            .child(
                div()
                    .flex_1()
                    .overflow_y_scrollbar()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(db_meter(level))
                    .child(sec_title("设备"))
                    .child(div().flex_1().child(Select::new(&self.device_sel)))
                    .child(sec_title("音量"))
                    .child(Slider::new(&self.vol_ent).horizontal())
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("{}%", self.volume as i32)),
                    )
                    .child(check_row("降噪", self.denoise, cx, |v| v.denoise = !v.denoise)),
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

/// 顶部全量程分段电平表：28 段 LED（绿→黄→红）+ 峰值保持竖线 + 数值读出。
fn db_meter(level: Option<AudioLevel>) -> AnyElement {
    let n: usize = 28;
    let peak = level.map(|l| l.peak_norm()).unwrap_or(0.0);
    let peak_hold = level.map(|l| l.peak_hold_norm()).unwrap_or(0.0);
    let peak_db = level.map(|l| l.peak_db).unwrap_or(-60.0);
    let rms_db = level.map(|l| l.rms_db).unwrap_or(-60.0);
    let seg = 1.0f32 / n as f32;
    let segs: Vec<AnyElement> = (0..n)
        .map(|i| {
            let f = ((i as f32) + 0.5) * seg;
            let lit = peak >= f;
            let db_at = -60.0 + f * 60.0;
            let col = if db_at >= 0.0 {
                rgb(BG_DANGER)
            } else if db_at >= -12.0 {
                rgb(BG_WARNING)
            } else {
                rgb(BG_SUCCESS)
            };
            div()
                .flex_1()
                .h_full()
                .bg(if lit { col } else { rgb(BG_ACTIVE) })
                .into_any_element()
        })
        .collect();
    let peak_db_txt = if peak_db <= -59.9 {
        "-∞".to_string()
    } else {
        format!("{:>5.1}", peak_db)
    };
    div().flex().flex_col().gap(px(4.0))
        .child(
            div().relative().w_full().h(px(20.0)).rounded_sm().overflow_hidden().flex().gap(px(1.0)).bg(rgb(BG_PRIMARY))
                .children(segs)
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .left(relative(peak_hold))
                        .w(px(2.0))
                        .bg(rgb(0xffffff))
                        .opacity(if peak_hold > 0.02 { 0.85 } else { 0.0 }),
                ),
        )
        .child(
            div().flex().justify_between().text_xs().text_color(rgb(TEXT_MUTED))
                .child(div().child(format!("RMS {:.1} dB", rms_db)))
                .child(div().child(format!("峰值 {} dB", peak_db_txt))),
        )
        .into_any_element()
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

fn check_row(
    label: &str,
    checked: bool,
    cx: &mut Context<AudioPropsWindow>,
    f: impl Fn(&mut AudioPropsWindow) + 'static,
) -> AnyElement {
    div().flex().items_center().gap(px(8.0)).text_xs().text_color(rgb(TEXT_PRIMARY))
        .child(
            div().w(px(14.0)).h(px(14.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .flex().items_center().justify_center()
                .child(if checked {
                    div().w(px(8.0)).h(px(8.0)).rounded_sm().bg(rgb(ACCENT))
                } else {
                    div()
                }),
        )
        .child(div().child(label.to_string()))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
            f(v);
            cx.notify();
        }))
        .into_any_element()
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
