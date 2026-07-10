use gpui::*;
use gpui::prelude::FluentBuilder as _;
use gpui::StatefulInteractiveElement as _;
use gpui_component::input::{Input, InputState};
use super::types::*;
use super::dialogs::*;
use super::config::load_session;

// ════════════ THEME ════════════
pub const BG_PRIMARY:    u32 = 0x1a1a2e;
pub const BG_SECONDARY:  u32 = 0x16213e;
pub const BG_INPUT:      u32 = 0x1e2a4a;
pub const BG_ACTIVE:     u32 = 0x3a4a6c;
pub const BG_DANGER:     u32 = 0xe74c3c;
pub const BG_SUCCESS:    u32 = 0x2ecc71;
pub const BG_WARNING:    u32 = 0xf39c12;

pub const TEXT_PRIMARY:  u32 = 0xecf0f1;
pub const TEXT_SECONDARY:u32 = 0xbdc3c7;
pub const TEXT_MUTED:    u32 = 0x7f8c8d;

pub const BORDER:        u32 = 0x2c3e6b;
pub const ACCENT:        u32 = 0x3498db;

pub const TITLEBAR_H:    f32 = 36.0;
pub const STATUSBAR_H:   f32 = 25.0;
pub const BOTTOMBAR_H:   f32 = 180.0;
pub const RIGHT_W:       f32 = 300.0;

fn src_dot(t: &SourceType) -> Rgba {
    match t {
        SourceType::Camera  => rgb(0x2980b9),
        SourceType::Audio   => rgb(0x27ae60),
        SourceType::Video   => rgb(0x8e44ad),
        SourceType::Image   => rgb(0xe67e22),
        SourceType::Text    => rgb(0xf1c40f),
        SourceType::Browser => rgb(0x1abc9c),
        SourceType::Window  => rgb(0xe91e63),
        SourceType::Screen  => rgb(0xe74c3c),
    }
}

// ════════════ STATE ════════════
pub struct PcpushApp {
    right_width: f32, bottom_height: f32,
    pub is_streaming: bool, pub is_recording: bool,
    pub is_logged_in: bool, pub user_name: String,
    pub account: String, pub token: String,
    pub active_room: Option<ActiveRoom>, pub push_urls: PushUrls, pub push_env: String,
    chat_tab: u8,
    scenes: Vec<PcpushScene>, active_scene_id: String, active_source_id: Option<String>,
    messages: Vec<ChatMessage>, announcement: String,
    chat_input: Option<Entity<InputState>>,
    online: usize, msg_count: usize,
    stream_n: usize, total_n: usize,
    cpu: f64, mem: f64, fps_drop: u32,
    stream_dur: String, record_dur: String,
}

impl PcpushApp {
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_input.is_some() { return; }
        self.chat_input = Some(cx.new(|cx| InputState::new(window, cx).placeholder("输入弹幕...").submit_on_enter(true)));
    }

    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        let session = load_session();
        let (is_logged_in, user_name, account, token, active_room, push_urls, push_env) = match session {
            Some(s) => (
                s.status,
                if s.status { s.account.clone() } else { String::new() },
                s.account.clone(),
                s.token.clone(),
                if s.status && s.room_id > 0 { Some(ActiveRoom { id: s.room_id, name: s.room_name.clone() }) } else { None },
                s.push_urls.clone(),
                s.env.clone(),
            ),
            None => (false, String::new(), String::new(), String::new(), None, PushUrls::default(), "production".into()),
        };
        Self {
            right_width: RIGHT_W, bottom_height: BOTTOMBAR_H,
            is_streaming: false, is_recording: false,
            is_logged_in, user_name,
            account, token,
            active_room, push_urls, push_env,
            chat_tab: 0,
            scenes: vec![
                PcpushScene { id: "s1".into(), name: "场景 1".into(), sources: vec![
                    PcpushSource { id: "src1".into(), name: "摄像头".into(), source_type: SourceType::Camera, visible: true, locked: false, x: 0.0, y: 0.0, width: 640, height: 480, config: serde_json::Value::Null },
                    PcpushSource { id: "src2".into(), name: "屏幕采集".into(), source_type: SourceType::Screen, visible: true, locked: true, x: 0.0, y: 0.0, width: 1920, height: 1080, config: serde_json::Value::Null },
                ]},
                PcpushScene { id: "s2".into(), name: "场景 2".into(), sources: vec![] },
            ],
            active_scene_id: "s1".into(), active_source_id: Some("src1".into()),
            messages: vec![
                ChatMessage { id: "m1".into(), msg_type: MessageType::Notice, user: "系统".into(), content: "欢迎来到直播间！".into(), time: "12:30".into() },
                ChatMessage { id: "m2".into(), msg_type: MessageType::Chat, user: "观众001".into(), content: "主播好！".into(), time: "12:31".into() },
                ChatMessage { id: "m3".into(), msg_type: MessageType::Chat, user: "观众002".into(), content: "画质清晰".into(), time: "12:32".into() },
            ],
            announcement: String::new(), chat_input: None,
            online: 128, msg_count: 3, stream_n: 0, total_n: 2,
            cpu: 0.0, mem: 0.0, fps_drop: 0,
            stream_dur: "00:00:00".into(), record_dur: "00:00:00".into(),
        }
    }

    fn toggle_stream(&mut self) { self.is_streaming = !self.is_streaming; }
    fn toggle_record(&mut self) { self.is_recording = !self.is_recording; }
    fn add_scene(&mut self) { let i = self.scenes.len() + 1; self.scenes.push(PcpushScene { id: format!("s{}", i), name: format!("场景 {}", i), sources: vec![] }); }
    fn del_scene(&mut self) { if self.scenes.len() <= 1 { return; } self.scenes.retain(|s| s.id != self.active_scene_id); self.active_scene_id = self.scenes[0].id.clone(); }
    fn add_source(&mut self) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { let n = sc.sources.len() + 1; sc.sources.push(PcpushSource { id: format!("ns{}", n + 10), name: format!("新源 {}", n), source_type: SourceType::Camera, visible: true, locked: false, x: 0.0, y: 0.0, width: 640, height: 480, config: serde_json::Value::Null }); break; } } }
    fn del_source(&mut self) { if let Some(ref aid) = self.active_source_id.clone() { for sc in &mut self.scenes { if sc.id == self.active_scene_id { sc.sources.retain(|s| s.id != *aid); break; } } self.active_source_id = None; } }
    fn toggle_vis(&mut self, id: &str) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { for s in &mut sc.sources { if s.id == id { s.visible = !s.visible; break; } } break; } } }
    fn toggle_lock(&mut self, id: &str) { for sc in &mut self.scenes { if sc.id == self.active_scene_id { for s in &mut sc.sources { if s.id == id { s.locked = !s.locked; break; } } break; } } }

    fn send_msg(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let txt: String = self.chat_input.as_ref().unwrap().read(cx).value().to_string();
        if !txt.is_empty() {
            self.messages.push(ChatMessage { id: format!("m{}", self.messages.len()+1), msg_type: MessageType::Chat, user: "我".into(), content: txt, time: "12:33".into() });
            self.msg_count += 1;
        }
    }
    fn send_announce(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let txt: String = self.chat_input.as_ref().unwrap().read(cx).value().to_string();
        if !txt.is_empty() {
            self.announcement = txt.clone();
            self.messages.push(ChatMessage { id: format!("m{}", self.messages.len()+1), msg_type: MessageType::Notice, user: "主播".into(), content: txt, time: "12:33".into() });
        }
    }
}

impl Render for PcpushApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(title_bar(self, cx))
            .child(div().flex_1().relative().flex().flex_row().overflow_hidden()
                .child(div().flex_1().flex().flex_col().overflow_hidden()
                    .child(preview_panel())
                    .child(bottom_bar(self, cx))
                    .child(status_bar(self)))
                .child(div().w(px(4.0)).bg(rgb(BORDER)).flex_shrink_0())
                .child(chat_panel(self, cx)))
    }
}

// ════════════ TITLEBAR ════════════
fn title_bar(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let main_app = cx.entity().downgrade();
    div().id("title-bar").h(px(TITLEBAR_H)).bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgba(0xffffff0f))
        .flex().items_center().flex_shrink_0()
        .child(div().flex().items_center().h_full().pl(px(12.0)).gap(px(8.0)).flex_shrink_0()
            .child(div().text_color(rgb(ACCENT)).text_xs().child("🔥"))
            .child(div().text_color(rgba(0xffffffd9)).text_sm().child("长轻AI主播")))
        .child(div().id("title-drag").h_full().flex_1().window_control_area(WindowControlArea::Drag))
        .child(div().flex().items_center().h_full().gap(px(6.0)).flex_shrink_0()
            .child(            if app.is_logged_in {
                let un = app.user_name.clone();
                let rl = match &app.active_room {
                    Some(r) => r.name.clone(),
                    None => "请选直播id".into(),
                };
                let main_app2 = main_app.clone();
                div().flex().items_center().gap(px(6.0)).flex_shrink_0()
                    .child(div().px(px(10.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgba(0xffffff33))
                        .text_color(rgba(0xffffffd9)).text_xs().cursor_pointer().child(format!("📺 {}", rl))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                            open_room_window(cx, main_app2.clone());
                        })))
                    .child(div().w(px(1.0)).h(px(20.0)).bg(rgba(0xffffff1a)))
                    .child(div().flex().items_center().gap(px(6.0))
                        .child(div().w(px(22.0)).h(px(22.0)).rounded_full().bg(rgb(ACCENT))
                            .flex().items_center().justify_center().text_xs().text_color(rgb(0xffffff))
                            .child(un.chars().next().unwrap_or('U').to_string()))
                        .child(div().text_color(rgba(0xffffffd9)).text_xs().child(un)))
                    .into_any_element()
            } else {
                let main_app2 = main_app.clone();
                let main_app3 = main_app.clone();
                div().flex().items_center().gap(px(6.0)).flex_shrink_0()
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0x60A5FA)).text_xs().cursor_pointer().child("登录")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                            open_login_window(cx, main_app2.clone());
                        })))
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().bg(rgb(0x3B82F6)).border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("注册")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                            open_register_window(cx, main_app3.clone());
                        })))
                    .into_any_element()
            })
            .child(div().w(px(36.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("⚙")
                .on_mouse_down(MouseButton::Left, cx.listener(move |_a, _e, _w, cx| {
                    open_settings_window(cx, main_app.clone());
                }))))
        .child(div().flex().items_center().h_full().flex_shrink_0()
            .child(div().id("win-min").w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("─").window_control_area(WindowControlArea::Min)
                .hover(|s| s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff))))
            .child(div().id("win-max").w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("□").window_control_area(WindowControlArea::Max)
                .hover(|s| s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff))))
            .child(div().id("win-close").w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().child("✕").window_control_area(WindowControlArea::Close)
                .hover(|s| s.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff)))))
}

fn preview_panel() -> impl IntoElement {
    div().flex_1().bg(rgb(0x0a0a14)).overflow_hidden().flex().flex_col()
        .child(div().flex_1().flex().p(px(4.0)).min_h_0()
            .child(div().flex_1().bg(rgb(0x08080f)).rounded_sm().overflow_hidden().min_h_0()
                .flex().items_center().justify_center()
                .child(div().text_color(rgb(TEXT_MUTED)).text_xs().child("等待摄像头/D3D11 帧数据注入..."))))
}

// ════════════ BOTTOM BAR ════════════
fn bottom_bar(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    div().h(px(app.bottom_height)).flex().flex_row().bg(rgb(BG_PRIMARY))
        .border_t_1().border_color(rgb(BORDER)).overflow_hidden().flex_shrink_0()
        .child(scene_panel(app, cx))
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
        .child(source_panel(app, cx))
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
        .child(mixer_panel())
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
        .child(control_panel(app, cx))
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
}

fn panel_header(title: &str) -> impl IntoElement {
    div().flex().items_center().justify_between().px(px(12.0)).py(px(8.0))
        .bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgb(BORDER))
        .text_xs().text_color(rgb(TEXT_PRIMARY)).child(title.to_string())
}

fn scene_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    div().w(px(180.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("场景"))
        .child(div().flex_1().overflow_hidden().p(px(4.0))
            .children(app.scenes.iter().map(|s| {
                let sel = s.id == sid;
                let id = s.id.clone();
                div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(6.0)).rounded_sm()
                    .bg(if sel { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
                    .text_color(if sel { rgb(TEXT_PRIMARY) } else { rgb(TEXT_SECONDARY) })
                    .text_sm().cursor_pointer().child(s.name.clone())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, _cx| a.active_scene_id = id.clone()))
            })))
        .child(div().flex().items_center().justify_center().gap(px(4.0)).px(px(8.0)).py(px(6.0))
            .border_t_1().border_color(rgb(BORDER)).bg(rgb(BG_SECONDARY)).rounded_b_sm()
            .child(div().px(px(8.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("+ 添加")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.add_scene())))
            .child(div().px(px(8.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("× 删除")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.del_scene()))))
}

fn source_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sid = app.active_scene_id.clone();
    let srcs: Vec<PcpushSource> = app.scenes.iter().filter(|s| s.id == sid).flat_map(|s| s.sources.iter()).cloned().collect();
    div().w(px(200.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("源"))
        .child(div().flex_1().overflow_hidden().p(px(4.0))
            .children(if srcs.is_empty() {
                vec![div().flex().items_center().justify_center().text_color(rgb(TEXT_MUTED)).text_xs().child("无源").into_any_element()]
            } else {
                srcs.iter().map(|s| {
                    let dot = src_dot(&s.source_type); let id_v = s.id.clone(); let id_l = s.id.clone();
                    let nm = s.name.clone(); let vis = s.visible; let lk = s.locked;
                    div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(5.0)).rounded_sm()
                        .text_color(if vis { rgb(TEXT_SECONDARY) } else { rgb(TEXT_MUTED) }).text_xs()
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_sm().bg(dot).flex_shrink_0())
                        .child(div().flex_1().child(nm))
                        .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                            .text_color(if vis { rgb(TEXT_SECONDARY) } else { rgb(TEXT_MUTED) }).text_xs().cursor_pointer()
                            .child(if vis { "👁" } else { "🚫" })
                            .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, _cx| a.toggle_vis(&id_v))))
                        .child(div().w(px(24.0)).h(px(24.0)).flex().items_center().justify_center()
                            .text_color(if lk { rgb(ACCENT) } else { rgb(TEXT_MUTED) }).text_xs().cursor_pointer()
                            .child(if lk { "🔒" } else { "🔓" })
                            .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, _cx| a.toggle_lock(&id_l))))
                        .into_any_element()
                }).collect()
            }))
        .child(div().flex().items_center().justify_center().gap(px(4.0)).px(px(8.0)).py(px(6.0))
            .border_t_1().border_color(rgb(BORDER)).bg(rgb(BG_SECONDARY)).rounded_b_sm()
            .child(div().px(px(8.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("+ 添加")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.add_source())))
            .child(div().px(px(8.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("× 删除")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.del_source()))))
}

fn mixer_panel() -> impl IntoElement {
    div().w(px(160.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("混音器"))
        .child(div().flex_1().flex().flex_row().gap(px(12.0)).p(px(12.0)).items_end()
            .child(mixer_chan("🎤", 65.0)).child(mixer_chan("🔊", 45.0)))
}
fn mixer_chan(label: &str, lv: f32) -> impl IntoElement {
    let cc = if lv > 80.0 { rgb(BG_DANGER) } else if lv > 60.0 { rgb(BG_WARNING) } else { rgb(BG_SUCCESS) };
    div().flex().flex_col().items_center().gap(px(4.0)).flex_1()
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(label.to_string()))
        .child(div().w(px(20.0)).h(px(60.0)).bg(rgb(BG_ACTIVE)).rounded_sm().overflow_hidden().flex().flex_col().justify_end()
            .child(div().w_full().h(px(lv * 0.6)).bg(cc).rounded_sm()))
        .child(div().w(px(26.0)).h(px(26.0)).flex().items_center().justify_center().rounded_sm()
            .bg(rgb(BG_INPUT)).border_1().border_color(rgb(BORDER)).text_color(rgb(TEXT_SECONDARY)).text_xs().child("~"))
}

fn control_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let sl = if app.is_streaming { "⏹ 停止直播" } else { "▶ 开始直播" };
    let rl = if app.is_recording { "⏹ 停止录制" } else { "⏺ 开始录制" };
    let sb = if app.is_streaming { rgb(BG_DANGER) } else { rgb(BG_SUCCESS) };
    let rb = if app.is_recording { rgb(BG_DANGER) } else { rgb(BG_INPUT) };
    div().w(px(140.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("控制"))
        .child(div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(sb).text_color(rgb(0xffffff)).text_xs().cursor_pointer().child(sl.to_string())
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.toggle_stream())))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(rb).border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_PRIMARY)).text_xs().cursor_pointer().child(rl.to_string())
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.toggle_record())))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(rgb(BG_INPUT)).border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_PRIMARY)).text_xs().cursor_pointer().child("📷 截图")))
}

// ════════════ STATUS BAR ════════════
fn status_bar(app: &PcpushApp) -> impl IntoElement {
    let sd = if app.is_streaming { rgb(0xef4444) } else { rgb(0x6b7280) };
    let rd = if app.is_recording { rgb(0xef4444) } else { rgb(0x6b7280) };
    let nd = if app.is_streaming { if app.fps_drop > 5 { rgb(0xf59e0b) } else { rgb(0x22c55e) } } else { rgb(0x6b7280) };
    div().h(px(STATUSBAR_H)).flex().items_center().px(px(6.0)).gap(px(3.0)).flex_shrink_0()
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(sd))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("推流:{}", app.stream_dur)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rd))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("录制:{}", app.record_dur)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("推流{}/{}", app.stream_n, app.total_n)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("CPU:{:.0}%", app.cpu)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("丢帧:{}%", app.fps_drop)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("内存:{:.0}%", app.mem)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("H.264"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("1920×1080"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("60fps"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(nd))
}

// ════════════ CHAT PANEL ════════════
fn chat_panel(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    let ct = app.chat_tab;
    let msgs: Vec<ChatMessage> = app.messages.iter().filter(|m| m.msg_type == MessageType::Chat || m.msg_type == MessageType::Notice).cloned().collect();
    let ann = app.announcement.clone();
    let has_ann = !ann.is_empty();
    let online = app.online; let mc = app.msg_count;
    let cit = app.chat_input.as_ref().unwrap().clone();

    div().w(px(app.right_width)).flex_shrink_0().flex().flex_col().overflow_hidden().bg(rgb(BG_SECONDARY)).border_l_1().border_color(rgb(BORDER))
        .child(div().flex().flex_row().border_b_1().border_color(rgb(BORDER)).flex_shrink_0()
            .child(chat_tab_btn("💬 聊天", ct == 0, cx, 0))
            .child(chat_tab_btn("📢 公告", ct == 1, cx, 1))
            .child(chat_tab_btn("⭐ 互动", ct == 2, cx, 2)))
        .child(div().flex_1().flex().flex_col().overflow_hidden()
            .child(if ct == 0 {
                div().flex_1().overflow_hidden().p(px(8.0)).flex().flex_col().gap(px(2.0))
                    .children(msgs.iter().enumerate().map(|(i, m)| {
                        div().flex().flex_wrap().items_baseline().px(px(4.0)).py(px(3.0)).rounded_sm()
                            .bg(if i % 2 == 1 { rgba(0xffffff05) } else { rgba(0x00000000) }).text_xs()
                            .child(if m.msg_type == MessageType::Notice {
                                div().text_color(rgb(TEXT_MUTED)).child(m.content.clone()).into_any_element()
                            } else {
                                div().flex().items_baseline()
                                    .child(div().text_color(rgb(ACCENT)).child(m.user.clone()))
                                    .child(div().text_color(rgb(TEXT_MUTED)).child(":"))
                                    .child(div().text_color(rgb(TEXT_PRIMARY)).flex_1().child(m.content.clone()))
                                    .child(div().text_color(rgb(TEXT_MUTED)).text_xs().child(m.time.clone()))
                                    .into_any_element()
                            }).into_any_element()
                    })).into_any_element()
            } else if ct == 1 {
                div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0)).overflow_hidden()
                    .child(if has_ann {
                        div().p(px(8.0)).rounded_sm().bg(rgba(0xffffff0a)).border_1().border_color(rgb(BORDER))
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("上次公告:"))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(ann)).into_any_element()
                    } else { div().text_xs().text_color(rgb(TEXT_MUTED)).child("暂无公告").into_any_element() })
                    .child(Input::new(&cit))
                    .child(div().flex().items_center().justify_center().py(px(6.0)).rounded_sm()
                        .bg(rgb(ACCENT)).text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("发送公告")
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.send_announce(w, cx))))
                    .into_any_element()
            } else {
                div().flex_1().flex().items_center().justify_center()
                    .text_color(rgb(TEXT_MUTED)).text_xs().child("暂无互动消息").into_any_element()
            }))
        .child(if ct == 0 {
            div().flex().gap(px(6.0)).px(px(8.0)).py(px(4.0)).flex_shrink_0()
                .child(div().flex_1().child(Input::new(&cit)))
                .child(div().px(px(12.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("发送")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.send_msg(w, cx))))
                .into_any_element()
        } else { div().into_any_element() })
        .child(div().flex().items_center().justify_center().gap(px(16.0)).w_full().bg(rgba(0x00000026)).flex_shrink_0().py(px(2.0))
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("在线:{}", online)))
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("消息:{}", mc))))
}
fn chat_tab_btn(label: &str, active: bool, cx: &mut Context<PcpushApp>, tab: u8) -> impl IntoElement {
    div().flex_1().flex().items_center().justify_center().gap(px(4.0)).py(px(7.0)).border_b_2()
        .border_color(if active { rgb(ACCENT) } else { rgba(0x00000000) })
        .text_color(if active { rgb(ACCENT) } else { rgb(TEXT_MUTED) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, _cx| a.chat_tab = tab))
}
