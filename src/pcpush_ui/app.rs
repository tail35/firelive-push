use gpui::*;
use gpui::prelude::FluentBuilder as _;
use gpui::StatefulInteractiveElement as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use super::types::*;

// ════════════ THEME ════════════
const BG_PRIMARY:    u32 = 0x1a1a2e;
const BG_SECONDARY:  u32 = 0x16213e;
const BG_INPUT:      u32 = 0x1e2a4a;
const BG_ACTIVE:     u32 = 0x3a4a6c;
const BG_DANGER:     u32 = 0xe74c3c;
const BG_SUCCESS:    u32 = 0x2ecc71;
const BG_WARNING:    u32 = 0xf39c12;

const TEXT_PRIMARY:  u32 = 0xecf0f1;
const TEXT_SECONDARY:u32 = 0xbdc3c7;
const TEXT_MUTED:    u32 = 0x7f8c8d;

const BORDER:        u32 = 0x2c3e6b;
const ACCENT:        u32 = 0x3498db;

const TITLEBAR_H:    f32 = 36.0;
const STATUSBAR_H:   f32 = 25.0;
const BOTTOMBAR_H:   f32 = 180.0;
const RIGHT_W:       f32 = 300.0;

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
    is_streaming: bool, is_recording: bool,
    is_logged_in: bool, user_name: String,
    show_user_menu: bool, show_dialog: String,
    active_room: Option<String>, chat_tab: u8,
    scenes: Vec<PcpushScene>, active_scene_id: String, active_source_id: Option<String>,
    messages: Vec<ChatMessage>, announcement: String,
    chat_input: Option<Entity<InputState>>,
    online: usize, msg_count: usize,
    stream_n: usize, total_n: usize,
    cpu: f64, mem: f64, fps_drop: u32,
    stream_dur: String, record_dur: String,
    // Login
    login_email: Option<Entity<InputState>>, login_pwd: Option<Entity<InputState>>,
    login_error: String, login_loading: bool,
    // Register
    reg_name: Option<Entity<InputState>>, reg_email: Option<Entity<InputState>>,
    reg_pwd: Option<Entity<InputState>>, reg_pwd2: Option<Entity<InputState>>,
    reg_code: Option<Entity<InputState>>, reg_code_cooldown: u32,
    reg_identity_teacher: bool, reg_identity_student: bool,
    reg_error: String, reg_loading: bool,
    // Forgot
    forgot_email: Option<Entity<InputState>>, forgot_code: Option<Entity<InputState>>,
    forgot_pwd: Option<Entity<InputState>>, forgot_code_cooldown: u32,
    forgot_error: String, forgot_success: String, forgot_loading: bool,
    // Settings
    settings_tab: usize,
    settings_server: Option<Entity<InputState>>, settings_key: Option<Entity<InputState>>,
    settings_bitrate: Option<Entity<InputState>>, settings_fps: Option<Entity<InputState>>,
    settings_w: Option<Entity<InputState>>, settings_h: Option<Entity<InputState>>,
    settings_codec_h265: bool, settings_rec_format: usize, settings_rec_quality: usize,
    settings_auto_recovery: bool, settings_auto_start: bool, settings_hw_accel: bool,
    // Room
    room_search: Option<Entity<InputState>>, selected_room_id: Option<String>,
}

impl PcpushApp {
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_input.is_some() { return; }
        self.chat_input = Some(cx.new(|cx| InputState::new(window, cx).placeholder("输入弹幕...").submit_on_enter(true)));
        self.login_email = Some(cx.new(|cx| InputState::new(window, cx).placeholder("邮箱地址")));
        self.login_pwd = Some(cx.new(|cx| InputState::new(window, cx).placeholder("密码").masked(true)));
        self.reg_name = Some(cx.new(|cx| InputState::new(window, cx).placeholder("昵称")));
        self.reg_email = Some(cx.new(|cx| InputState::new(window, cx).placeholder("邮箱地址")));
        self.reg_pwd = Some(cx.new(|cx| InputState::new(window, cx).placeholder("密码（至少6位）").masked(true)));
        self.reg_pwd2 = Some(cx.new(|cx| InputState::new(window, cx).placeholder("确认密码").masked(true)));
        self.reg_code = Some(cx.new(|cx| InputState::new(window, cx).placeholder("6位验证码")));
        self.forgot_email = Some(cx.new(|cx| InputState::new(window, cx).placeholder("注册邮箱")));
        self.forgot_code = Some(cx.new(|cx| InputState::new(window, cx).placeholder("6位验证码")));
        self.forgot_pwd = Some(cx.new(|cx| InputState::new(window, cx).placeholder("新密码（至少6位）").masked(true)));
        self.settings_server = Some(cx.new(|cx| InputState::new(window, cx).placeholder("rtmp://live.example.com/live")));
        self.settings_key = Some(cx.new(|cx| InputState::new(window, cx).placeholder("推流密钥").masked(true)));
        self.settings_bitrate = Some(cx.new(|cx| InputState::new(window, cx).placeholder("4000")));
        self.settings_fps = Some(cx.new(|cx| InputState::new(window, cx).placeholder("30")));
        self.settings_w = Some(cx.new(|cx| InputState::new(window, cx).placeholder("1920")));
        self.settings_h = Some(cx.new(|cx| InputState::new(window, cx).placeholder("1080")));
        self.room_search = Some(cx.new(|cx| InputState::new(window, cx).placeholder("搜索直播间...")));
    }

    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {;

        Self {
            right_width: RIGHT_W, bottom_height: BOTTOMBAR_H,
            is_streaming: false, is_recording: false,
            is_logged_in: false, user_name: String::new(),
            show_user_menu: false, show_dialog: String::new(),
            active_room: None, chat_tab: 0,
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
            login_email: None, login_pwd: None,
            login_error: String::new(), login_loading: false,
            reg_name: None, reg_email: None, reg_pwd: None, reg_pwd2: None, reg_code: None,
            reg_code_cooldown: 0, reg_identity_teacher: false, reg_identity_student: true,
            reg_error: String::new(), reg_loading: false,
            forgot_email: None, forgot_code: None, forgot_pwd: None,
            forgot_code_cooldown: 0, forgot_error: String::new(), forgot_success: String::new(), forgot_loading: false,
            settings_tab: 0,
            settings_server: None, settings_key: None, settings_bitrate: None, settings_fps: None, settings_w: None, settings_h: None,
            settings_codec_h265: false, settings_rec_format: 0, settings_rec_quality: 0,
            settings_auto_recovery: true, settings_auto_start: false, settings_hw_accel: true,
            room_search: None, selected_room_id: None,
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
    fn do_login(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let e: String = self.login_email.as_ref().unwrap().read(cx).value().to_string();
        let p: String = self.login_pwd.as_ref().unwrap().read(cx).value().to_string();
        if e.is_empty() || p.is_empty() { self.login_error = "请输入邮箱和密码".into(); return; }
        self.login_loading = true; self.login_error.clear();
        self.is_logged_in = true; self.user_name = e;
        self.show_dialog.clear(); self.login_loading = false;
    }
    fn do_register(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let n: String = self.reg_name.as_ref().unwrap().read(cx).value().to_string();
        let e: String = self.reg_email.as_ref().unwrap().read(cx).value().to_string();
        let p: String = self.reg_pwd.as_ref().unwrap().read(cx).value().to_string();
        let p2: String = self.reg_pwd2.as_ref().unwrap().read(cx).value().to_string();
        let c: String = self.reg_code.as_ref().unwrap().read(cx).value().to_string();
        if n.is_empty() || e.is_empty() || p.is_empty() || p2.is_empty() { self.reg_error = "请填写所有字段".into(); return; }
        if p != p2 { self.reg_error = "两次密码不一致".into(); return; }
        if p.len() < 6 { self.reg_error = "密码至少6位".into(); return; }
        if c.len() != 6 { self.reg_error = "请输入6位验证码".into(); return; }
        if !self.reg_identity_teacher && !self.reg_identity_student { self.reg_error = "请至少选择一个身份".into(); return; }
        self.reg_loading = true; self.reg_error.clear();
        self.is_logged_in = true; self.user_name = n;
        self.show_dialog.clear(); self.reg_loading = false;
    }
    fn send_reg_code(&mut self) { if self.reg_code_cooldown > 0 { return; } self.reg_code_cooldown = 60; }
    fn send_forgot_code(&mut self) { if self.forgot_code_cooldown > 0 { return; } self.forgot_code_cooldown = 60; }
    fn do_forgot(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let e: String = self.forgot_email.as_ref().unwrap().read(cx).value().to_string();
        let c: String = self.forgot_code.as_ref().unwrap().read(cx).value().to_string();
        let p: String = self.forgot_pwd.as_ref().unwrap().read(cx).value().to_string();
        self.forgot_error.clear(); self.forgot_success.clear();
        if e.is_empty() { self.forgot_error = "请输入注册邮箱".into(); return; }
        if c.len() != 6 { self.forgot_error = "请输入6位验证码".into(); return; }
        if p.len() < 6 { self.forgot_error = "新密码至少6位".into(); return; }
        self.forgot_loading = true;
        self.forgot_success = "密码重置成功，请使用新密码登录".into();
        self.forgot_loading = false;
    }
    fn save_settings(&mut self) { self.show_dialog.clear(); }
}

impl Render for PcpushApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        let dlg = self.show_dialog.clone();
        div().size_full().relative().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(title_bar(self, cx))
            .child(div().flex_1().relative().flex().flex_row().overflow_hidden()
                .child(div().flex_1().flex().flex_col().overflow_hidden()
                    .child(preview_panel())
                    .child(bottom_bar(self, cx))
                    .child(status_bar(self)))
                .child(div().w(px(4.0)).bg(rgb(BORDER)).flex_shrink_0())
                .child(chat_panel(self, cx)))
            .child(if dlg.is_empty() { div().hidden().into_any_element() } else { dlg_fullscreen(&dlg, self, cx) })
    }
}

// ════════════ TITLEBAR ════════════
fn title_bar(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    div().id("title-bar").h(px(TITLEBAR_H)).bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgba(0xffffff0f))
        .flex().items_center().flex_shrink_0()
        // Logo + app name (not in drag area)
        .child(div().flex().items_center().h_full().pl(px(12.0)).gap(px(8.0)).flex_shrink_0()
            .child(div().text_color(rgb(ACCENT)).text_xs().child("🔥"))
            .child(div().text_color(rgba(0xffffffd9)).text_sm().child("长轻AI主播")))
        // Draggable spacer
        .child(div().id("title-drag").h_full().flex_1().window_control_area(WindowControlArea::Drag))
        // Right-side buttons (NOT in drag area)
        .child(div().flex().items_center().h_full().gap(px(6.0)).flex_shrink_0()
            .child(if app.is_logged_in {
                let un = app.user_name.clone();
                let rl = app.active_room.clone().unwrap_or_else(|| "选择直播间 ▼".into());
                div().flex().items_center().gap(px(6.0)).flex_shrink_0()
                    .child(div().px(px(10.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgba(0xffffff33))
                        .text_color(rgba(0xffffffd9)).text_xs().cursor_pointer().child(format!("📺 {}", rl))
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.show_dialog = "room".into())))
                    .child(div().w(px(1.0)).h(px(20.0)).bg(rgba(0xffffff1a)))
                    .child(div().flex().items_center().gap(px(6.0))
                        .child(div().w(px(22.0)).h(px(22.0)).rounded_full().bg(rgb(ACCENT))
                            .flex().items_center().justify_center().text_xs().text_color(rgb(0xffffff))
                            .child(un.chars().next().unwrap_or('U').to_string()))
                        .child(div().text_color(rgba(0xffffffd9)).text_xs().child(un)))
                    .into_any_element()
            } else {
                div().flex().items_center().gap(px(6.0)).flex_shrink_0()
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0x60A5FA)).text_xs().cursor_pointer().child("登录")
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| {
                            eprintln!("[LOGIN-BTN] clicked!");
                            a.login_error.clear(); a.show_dialog = "login".into(); _w.refresh();
                        })))
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().bg(rgb(0x3B82F6)).border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("注册")
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| {
                            eprintln!("[REG-BTN] clicked!");
                            a.reg_error.clear(); a.show_dialog = "register".into(); _w.refresh();
                        })))
                    .into_any_element()
            })
            .child(div().w(px(36.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("⚙")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.show_dialog = "settings".into(); _w.refresh(); }))))
        // Window controls (Min/Max/Close)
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
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, e, w, cx| a.send_announce(w, cx))))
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

// ════════════ FULLSCREEN DIALOG (replaces main UI when shown) ════════════
fn dlg_fullscreen(kind: &str, app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let (title, w) = match kind {
        "login" => ("登录".to_string(), 420.0),
        "register" => ("注册".to_string(), 440.0),
        "forgot" => ("找回密码".to_string(), 420.0),
        "settings" => ("推流设置".to_string(), 660.0),
        "room" => ("我的直播间".to_string(), 400.0),
        _ => ("".to_string(), 300.0),
    };
    let body: AnyElement = match kind {
        "login" => dlg_login_body(app, cx),
        "register" => dlg_register_body(app, cx),
        "forgot" => dlg_forgot_body(app, cx),
        "settings" => dlg_settings_body(app, cx),
        "room" => dlg_room_body(app, cx),
        _ => div().into_any_element(),
    };
    div()
        .absolute().top_0().left_0().size_full()
        .flex().flex_col().items_center().justify_center()
        .bg(rgba(0x000000d0))
        .text_color(rgb(TEXT_PRIMARY))
        .child(
            div()
                .w(px(w))
                .rounded_lg().bg(rgb(BG_SECONDARY)).border_1().border_color(rgb(BORDER))
                .flex().flex_col().overflow_hidden()
                .child(
                    div()
                        .flex().items_center().justify_between()
                        .px(px(16.0)).py(px(12.0))
                        .border_b_1().border_color(rgba(0xffffff0f))
                        .child(div().text_color(rgba(0xffffffd9)).text_sm().child(title))
                        .child(
                            div()
                                .w(px(28.0)).h(px(28.0))
                                .flex().items_center().justify_center()
                                .rounded_sm()
                                .text_color(rgba(0xffffff80)).text_xs()
                                .cursor_pointer()
                                .child("✕")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| {
                                    a.login_error.clear(); a.reg_error.clear(); a.forgot_error.clear(); a.forgot_success.clear();
                                    a.show_dialog.clear();
                                    _w.refresh();
                                }))
                        )
                )
                .child(div().p(px(16.0)).flex().flex_col().gap(px(12.0)).child(body))
        )
        .into_any_element()
}

// ════════════ LOGIN DIALOG ════════════
fn dlg_login_body(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let le = app.login_email.as_ref().unwrap().clone();
    let lp = app.login_pwd.as_ref().unwrap().clone();
    let err = app.login_error.clone();
    let loading = app.login_loading;

    div().flex().flex_col().gap(px(12.0))
        .child(div().flex().flex_col().items_center().pb(px(4.0))
            .child(div().text_xl().text_color(rgb(TEXT_PRIMARY)).child("🔥 firelive 直播"))
            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("专业直播推流工具")))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("邮箱"))
            .child(Input::new(&le)))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("密码"))
            .child(Input::new(&lp)))
        .child(if !err.is_empty() { div().text_xs().text_color(rgb(BG_DANGER)).child(err).into_any_element() } else { div().into_any_element() })
        .child(div().flex().items_center().pt(px(4.0))
            .child(div().flex().gap(px(8.0))
                .child(div().text_xs().text_color(rgb(0x60A5FA)).cursor_pointer().child("忘记密码？")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.login_error.clear(); a.show_dialog = "forgot".into(); })))
                .child(div().text_xs().text_color(rgb(0x60A5FA)).cursor_pointer().child("立即注册 →")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.login_error.clear(); a.show_dialog = "register".into(); }))))
            .child(div().flex_1())
            .child(div().flex().gap(px(8.0))
                .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("取消")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.login_error.clear(); a.show_dialog.clear(); })))
                .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer()
                    .child(if loading { "登录中..." } else { "登录" })
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.do_login(w, cx))))))
        .into_any_element()
}

// ════════════ REGISTER DIALOG ════════════
fn dlg_register_body(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let rn = app.reg_name.as_ref().unwrap().clone(); let re = app.reg_email.as_ref().unwrap().clone();
    let rp = app.reg_pwd.as_ref().unwrap().clone(); let rp2 = app.reg_pwd2.as_ref().unwrap().clone();
    let rc = app.reg_code.as_ref().unwrap().clone(); let cd = app.reg_code_cooldown;
    let err = app.reg_error.clone(); let loading = app.reg_loading;
    let is_t = app.reg_identity_teacher; let is_s = app.reg_identity_student;

    div().flex().flex_col().gap(px(12.0))
        .child(div().flex().flex_col().items_center().pb(px(2.0))
            .child(div().text_xl().text_color(rgb(TEXT_PRIMARY)).child("🔥 firelive 直播"))
            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("创建新账号")))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("昵称"))
            .child(Input::new(&rn)))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("邮箱"))
            .child(Input::new(&re)))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("验证码"))
            .child(div().flex().flex_row()
                .child(div().flex_1().child(Input::new(&rc)))
                .child(div().ml(px(8.0)).px(px(10.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(ACCENT))
                    .text_color(rgb(0x60A5FA)).text_xs().cursor_pointer().flex_shrink_0()
                    .child(if cd > 0 { format!("{}s", cd) } else { "发送验证码".into() })
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.send_reg_code())))))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("密码"))
            .child(Input::new(&rp)))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("确认密码"))
            .child(Input::new(&rp2)))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("身份"))
            .child(div().flex().gap(px(16.0))
                .child(Checkbox::new("chk-t").checked(is_t).label("🎙️ 老师")
                    .on_click(cx.listener(|a, _e, _w, _cx| a.reg_identity_teacher = !a.reg_identity_teacher)))
                .child(Checkbox::new("chk-s").checked(is_s).label("📚 学员")
                    .on_click(cx.listener(|a, _e, _w, _cx| a.reg_identity_student = !a.reg_identity_student)))))
        .child(if !err.is_empty() { div().text_xs().text_color(rgb(BG_DANGER)).child(err).into_any_element() } else { div().into_any_element() })
        .child(div().flex().items_center().pt(px(2.0))
            .child(div().text_xs().text_color(rgb(0x60A5FA)).cursor_pointer().child("已有账号？立即登录 →")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.reg_error.clear(); a.show_dialog = "login".into(); })))
            .child(div().flex_1())
            .child(div().flex().gap(px(8.0))
                .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("取消")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.reg_error.clear(); a.show_dialog.clear(); })))
                .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer()
                    .child(if loading { "注册中..." } else { "注册" })
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.do_register(w, cx))))))
        .into_any_element()
}

// ════════════ FORGOT PASSWORD DIALOG ════════════
fn dlg_forgot_body(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let fe = app.forgot_email.as_ref().unwrap().clone(); let fc = app.forgot_code.as_ref().unwrap().clone();
    let fp = app.forgot_pwd.as_ref().unwrap().clone(); let cd = app.forgot_code_cooldown;
    let err = app.forgot_error.clone(); let suc = app.forgot_success.clone();
    let loading = app.forgot_loading;

    div().flex().flex_col().gap(px(12.0))
        .child(div().flex().flex_col().items_center().pb(px(4.0))
            .child(div().text_lg().text_color(rgb(TEXT_PRIMARY)).child("🔑 找回密码"))
            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("输入注册邮箱，我们将发送重置验证码")))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("注册邮箱"))
            .child(Input::new(&fe)))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("验证码"))
            .child(div().flex().flex_row()
                .child(div().flex_1().child(Input::new(&fc)))
                .child(div().ml(px(8.0)).px(px(10.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(ACCENT))
                    .text_color(rgb(0x60A5FA)).text_xs().cursor_pointer().flex_shrink_0()
                    .child(if cd > 0 { format!("{}s", cd) } else { "发送验证码".into() })
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.send_forgot_code())))))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("新密码"))
            .child(Input::new(&fp)))
        .child(if !err.is_empty() {
            div().text_xs().text_color(rgb(BG_DANGER)).child(err).into_any_element()
        } else if !suc.is_empty() {
            div().text_xs().text_color(rgb(BG_SUCCESS)).child(suc).into_any_element()
        } else { div().into_any_element() })
        .child(div().flex().items_center().pt(px(2.0))
            .child(div().text_xs().text_color(rgb(0x60A5FA)).cursor_pointer().child("← 返回登录")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.forgot_error.clear(); a.forgot_success.clear(); a.show_dialog = "login".into(); })))
            .child(div().flex_1())
            .child(div().flex().gap(px(8.0))
                .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("取消")
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| { a.forgot_error.clear(); a.forgot_success.clear(); a.show_dialog.clear(); })))
                .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer()
                    .child(if loading { "重置中..." } else { "确认重置" })
                    .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, w, cx| a.do_forgot(w, cx))))))
        .into_any_element()
}

// ════════════ SETTINGS DIALOG ════════════
fn dlg_settings_body(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let tab = app.settings_tab;
    let srv = app.settings_server.as_ref().unwrap().clone(); let key = app.settings_key.as_ref().unwrap().clone();
    let br = app.settings_bitrate.as_ref().unwrap().clone(); let sfps = app.settings_fps.as_ref().unwrap().clone();
    let sw = app.settings_w.as_ref().unwrap().clone(); let sh = app.settings_h.as_ref().unwrap().clone();
    let codec_h265 = app.settings_codec_h265;
    let rec_fmt = app.settings_rec_format; let rec_q = app.settings_rec_quality;
    let auto_rec = app.settings_auto_recovery; let auto_start = app.settings_auto_start;
    let hw_accel = app.settings_hw_accel;

    div().flex().flex_row().gap(px(12.0))
        .child(div().w(px(100.0)).flex_shrink_0().flex().flex_col().gap(px(2.0))
            .child(settings_tab_btn("推流", 0, tab, cx))
            .child(settings_tab_btn("录制", 1, tab, cx))
            .child(settings_tab_btn("热键", 2, tab, cx))
            .child(settings_tab_btn("通用", 3, tab, cx)))
        .child(div().flex_1().flex().flex_col().gap(px(10.0)).overflow_hidden()
            .child(match tab {
                0 => div().flex().flex_col().gap(px(10.0))
                    .child(sf("服务器地址", Input::new(&srv)))
                    .child(sf("推流密钥", Input::new(&key)))
                    .child(div().flex().flex_col().gap(px(4.0))
                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("编码格式"))
                        .child(div().flex().gap(px(8.0))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if !codec_h265 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if !codec_h265 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if !codec_h265 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("H.264")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_codec_h265 = false)))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if codec_h265 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if codec_h265 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if codec_h265 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("H.265")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_codec_h265 = true)))))
                    .child(div().flex().flex_row().gap(px(8.0))
                        .child(div().flex_1().child(sf("宽度", Input::new(&sw))))
                        .child(div().flex_1().child(sf("高度", Input::new(&sh))))
                        .child(div().flex_1().child(sf("帧率", Input::new(&sfps)))))
                    .child(div().flex().flex_row()
                        .child(div().w(px(200.0)).child(sf("码率(kbps)", Input::new(&br)))))
                    .into_any_element(),
                1 => div().flex().flex_col().gap(px(10.0))
                    .child(div().flex().flex_col().gap(px(4.0))
                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("录制格式"))
                        .child(div().flex().gap(px(8.0))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if rec_fmt == 0 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if rec_fmt == 0 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if rec_fmt == 0 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("MP4")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_rec_format = 0)))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if rec_fmt == 1 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if rec_fmt == 1 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if rec_fmt == 1 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("MKV")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_rec_format = 1)))))
                    .child(div().flex().flex_col().gap(px(4.0))
                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("保存路径"))
                        .child(div().flex().flex_row()
                            .child(div().flex_1().px(px(10.0)).py(px(6.0)).rounded_sm().bg(rgb(BG_INPUT))
                                .border_1().border_color(rgb(BORDER)).text_xs().text_color(rgb(TEXT_MUTED))
                                .child("C:\\Users\\Videos\\"))
                            .child(div().ml(px(8.0)).px(px(12.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("浏览"))))
                    .child(div().flex().flex_col().gap(px(4.0))
                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("质量"))
                        .child(div().flex().gap(px(8.0))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if rec_q == 0 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if rec_q == 0 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if rec_q == 0 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("高")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_rec_quality = 0)))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if rec_q == 1 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if rec_q == 1 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if rec_q == 1 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("中")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_rec_quality = 1)))
                            .child(div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                .bg(if rec_q == 2 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                .border_1().border_color(if rec_q == 2 { rgb(ACCENT) } else { rgb(BORDER) })
                                .text_color(if rec_q == 2 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                .text_xs().cursor_pointer().child("低")
                                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.settings_rec_quality = 2)))))
                    .into_any_element(),
                2 => div().flex().flex_col().gap(px(8.0))
                    .child(hotkey_row("开始/停止推流", "Ctrl+F1"))
                    .child(hotkey_row("开始/停止录制", "Ctrl+F2"))
                    .child(hotkey_row("截图", "Ctrl+F3"))
                    .child(hotkey_row("场景 1", "Ctrl+1"))
                    .child(hotkey_row("场景 2", "Ctrl+2"))
                    .child(hotkey_row("场景 3", "Ctrl+3"))
                    .child(hotkey_row("场景 4", "Ctrl+4"))
                    .child(hotkey_row("场景 5", "Ctrl+5"))
                    .into_any_element(),
                3 => div().flex().flex_col().gap(px(8.0))
                    .child(Checkbox::new("ck-recovery").checked(auto_rec).label("崩溃后自动恢复推流")
                        .on_click(cx.listener(|a, _e, _w, _cx| a.settings_auto_recovery = !a.settings_auto_recovery)))
                    .child(Checkbox::new("ck-autostart").checked(auto_start).label("开机自启")
                        .on_click(cx.listener(|a, _e, _w, _cx| a.settings_auto_start = !a.settings_auto_start)))
                    .child(Checkbox::new("ck-hwaccel").checked(hw_accel).label("硬件加速编码")
                        .on_click(cx.listener(|a, _e, _w, _cx| a.settings_hw_accel = !a.settings_hw_accel)))
                    .into_any_element(),
                _ => div().into_any_element(),
            })
            .child(div().flex().items_center().pt(px(4.0))
                .child(div().flex_1())
                .child(div().flex().gap(px(8.0))
                    .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("取消")
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.show_dialog.clear())))
                    .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("保存")
                        .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.save_settings()))))))
        .into_any_element()
}
fn sf(label: &str, input: impl IntoElement) -> impl IntoElement {
    div().flex().flex_col().gap(px(4.0))
        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(label.to_string()))
        .child(input.into_any_element())
}
fn settings_tab_btn(label: &str, tab: usize, current: usize, cx: &mut Context<PcpushApp>) -> impl IntoElement {
    div().px(px(10.0)).py(px(8.0)).rounded_sm()
        .bg(if tab == current { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
        .text_color(if tab == current { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, _cx| a.settings_tab = tab))
}
fn hotkey_row(desc: &str, key: &str) -> impl IntoElement {
    div().flex().items_center().justify_between().px(px(10.0)).py(px(4.0))
        .rounded_sm().bg(rgb(BG_INPUT))
        .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(desc.to_string()))
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(key.to_string()))
}

// ════════════ ROOM SELECTOR ════════════
fn dlg_room_body(app: &mut PcpushApp, cx: &mut Context<PcpushApp>) -> AnyElement {
    let rs = app.room_search.as_ref().unwrap().clone();
    let sel_id = app.selected_room_id.clone();

    div().flex().flex_col().gap(px(8.0))
        .child(Input::new(&rs))
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("直播间列表:"))
        .child(div().flex().flex_col().gap(px(2.0))
            .child(room_item("100001", "健康养生直播间", "living", &sel_id, cx))
            .child(room_item("100002", "运动健身直播间", "waiting", &sel_id, cx))
            .child(room_item("100003", "美食教学直播间", "scheduled", &sel_id, cx)))
        .child(div().flex().pt(px(8.0)).gap(px(8.0))
            .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("关闭")
                .on_mouse_down(MouseButton::Left, cx.listener(|a, _e, _w, _cx| a.show_dialog.clear())))
            .child(div().flex_1())
            .child(div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("刷新")
                .on_mouse_down(MouseButton::Left, cx.listener(|_a, _e, _w, _cx| {}))))
        .into_any_element()
}

fn room_item(rid: &str, name: &str, status: &str, selected: &Option<String>, cx: &mut Context<PcpushApp>) -> AnyElement {
    let (lbl, clr) = match status {
        "living" => ("直播中", rgb(0x10B981)),
        "waiting" => ("等待推流", rgb(0xF59E0B)),
        "scheduled" => ("未开始", rgb(0x6B7280)),
        "finished" => ("已结束", rgb(0xEF4444)),
        _ => ("未知", rgb(TEXT_MUTED)),
    };
    let is_sel = selected.as_deref() == Some(rid);
    let nm = name.to_string();
    let rid_s = rid.to_string();
    let nm_c = name.to_string();
    div().flex().items_center().justify_between().h(px(48.0)).px(px(16.0))
        .border_b_1().border_color(rgba(0xffffff0a)).cursor_pointer()
        .bg(if is_sel { rgba(0x3498db20) } else { rgba(0x00000000) })
        .border_l_3().border_color(if is_sel { rgb(ACCENT) } else { rgba(0x00000000) })
        .child(div().flex().items_center().gap(px(10.0)).flex_1()
            .child(div().text_xs().text_color(rgba(0xffffff80)).child(rid_s.clone()))
            .child(div().text_sm().text_color(rgba(0xffffffd9)).child(nm.clone())))
        .child(div().text_xs().px(px(8.0)).py(px(2.0)).rounded_sm().bg(clr).text_color(rgb(0xffffff)).child(lbl.to_string()))
        .on_mouse_down(MouseButton::Left, cx.listener(move |a, _e, _w, _cx| {
            a.selected_room_id = Some(rid_s.clone());
            a.active_room = Some(nm_c.clone());
            a.show_dialog.clear();
        }))
        .into_any_element()
}
