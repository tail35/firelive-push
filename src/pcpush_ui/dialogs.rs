use gpui::*;
use gpui_component::input::{Input, InputState};
use super::app::PcpushApp;
use super::app::{BG_PRIMARY, BG_SECONDARY, BG_INPUT, BG_ACTIVE, BG_DANGER, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_MUTED, BORDER, ACCENT};

#[derive(Clone)]
pub struct StreamItem {
    pub id: String,
    pub url: String,
}

#[derive(Clone)]
pub struct HotkeyItem {
    pub action: String,
    pub keys: String,
}

fn gen_id() -> String {
    format!("{}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis())
}

fn hk_defaults() -> Vec<HotkeyItem> {
    vec![
        HotkeyItem { action: "开始/停止推流".into(), keys: "Ctrl+Shift+S".into() },
        HotkeyItem { action: "开始/停止录制".into(), keys: "Ctrl+Shift+R".into() },
        HotkeyItem { action: "截图".into(),          keys: "Ctrl+Shift+P".into() },
        HotkeyItem { action: "切换到场景 1".into(),   keys: "Ctrl+1".into() },
        HotkeyItem { action: "切换到场景 2".into(),   keys: "Ctrl+2".into() },
        HotkeyItem { action: "切换到场景 3".into(),   keys: "Ctrl+3".into() },
        HotkeyItem { action: "切换到场景 4".into(),   keys: "Ctrl+4".into() },
        HotkeyItem { action: "切换到场景 5".into(),   keys: "Ctrl+5".into() },
    ]
}

// ════════════ DIALOG TITLEBAR (shared) ════════════

pub fn dlg_titlebar<T: 'static>(title: &str, cx: &mut Context<T>) -> AnyElement {
    div().h(px(36.0)).flex().flex_shrink_0().items_center().bg(rgb(BG_SECONDARY))
        .border_b_1().border_color(rgba(0xffffff0f))
        .child(
            div().flex_1().h_full().pl(px(14.0)).flex().items_center()
                .child(div().text_color(rgba(0xffffffd9)).text_sm().child(title.to_string()))
                .window_control_area(WindowControlArea::Drag)
        )
        .child(
            div().w(px(46.0)).h_full().flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("\u{2715}")
                .hover(|s| s.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff)))
                .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
        )
        .into_any_element()
}

// ════════════ WINDOW OPENERS ════════════

pub fn open_login_window(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                Size { width: px(420.0), height: px(380.0) },
            ))),
            titlebar: Some(TitlebarOptions { title: Some("登录".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| LoginWindow::new(window, cx, Some(main_app)));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).ok();
}

pub fn open_register_window(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                Size { width: px(440.0), height: px(560.0) },
            ))),
            titlebar: Some(TitlebarOptions { title: Some("注册".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| RegisterWindow::new(window, cx, Some(main_app)));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).ok();
}

pub fn open_forgot_window(cx: &mut App) {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                Size { width: px(420.0), height: px(400.0) },
            ))),
            titlebar: Some(TitlebarOptions { title: Some("找回密码".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| ForgotWindow::new(window, cx));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).ok();
}

pub fn open_settings_window(cx: &mut App) {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                Size { width: px(660.0), height: px(520.0) },
            ))),
            titlebar: Some(TitlebarOptions { title: Some("设置".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| SettingsWindow::new(window, cx));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).ok();
}

pub fn open_room_window(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                Size { width: px(400.0), height: px(420.0) },
            ))),
            titlebar: Some(TitlebarOptions { title: Some("选择直播间".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| RoomWindow::new(window, cx, Some(main_app)));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).ok();
}

// ════════════ LOGIN WINDOW ════════════

pub struct LoginWindow {
    pub name: Option<Entity<InputState>>,
    pub email: Option<Entity<InputState>>,
    pub pwd: Option<Entity<InputState>>,
    pub error: String,
    pub loading: bool,
    pub main_app: Option<WeakEntity<PcpushApp>>,
}

impl LoginWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: Option<WeakEntity<PcpushApp>>) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("请输入邮箱"));
        let pwd = cx.new(|cx| InputState::new(window, cx).placeholder("请输入密码").masked(true));
        Self {
            name: None, email: Some(email), pwd: Some(pwd),
            error: String::new(), loading: false,
            main_app,
        }
    }

    fn ensure_inputs(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}

    fn do_login(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let email_str = self.email.as_ref().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        let pwd_str = self.pwd.as_ref().map(|p| p.read(cx).value().to_string()).unwrap_or_default();
        if email_str.is_empty() || pwd_str.is_empty() {
            self.error = "请输入邮箱和密码".into();
            return;
        }
        self.loading = true;
        self.error.clear();
        if let Some(ref main_app) = self.main_app {
            main_app.update(cx, |app, _cx| {
                app.is_logged_in = true;
                app.user_name = email_str.split('@').next().unwrap_or("用户").into();
            }).ok();
        }
        self.loading = false;
    }
}

impl Render for LoginWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let le = self.email.as_ref().unwrap().clone();
        let lp = self.pwd.as_ref().unwrap().clone();
        let err = self.error.clone();
        let loading = self.loading;

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(dlg_titlebar("登录", cx))
            .child(
                div().p(px(16.0)).flex().flex_col().gap(px(12.0)).flex_1()
                    .child(
                        div().flex().flex_col().items_center().pb(px(4.0))
                            .child(div().text_xl().text_color(rgb(TEXT_PRIMARY)).child("\u{1f525} firelive \u{76f4}\u{64ad}"))
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("\u{4e13}\u{4e1a}\u{76f4}\u{64ad}\u{63a8}\u{6d41}\u{5de5}\u{5177}"))
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{90ae}\u{7bb1}"))
                            .child(Input::new(&le))
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{5bc6}\u{7801}"))
                            .child(Input::new(&lp))
                    )
                    .child(
                        if !err.is_empty() {
                            div().text_xs().text_color(rgb(BG_DANGER)).child(err).into_any_element()
                        } else { div().into_any_element() }
                    )
                    .child(
                        div().flex().items_center().pt(px(4.0))
                            .child(div().flex_1())
                            .child(
                                div().flex().gap(px(8.0))
                                    .child(
                                        div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                            .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{53d6}\u{6d88}")
                                            .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
                                    )
                                    .child(
                                        div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                                            .text_color(rgb(0xffffff)).text_xs().cursor_pointer()
                                            .child(if loading { "\u{767b}\u{5f55}\u{4e2d}..." } else { "\u{767b}\u{5f55}" })
                                            .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, w, cx| { v.do_login(w, cx); w.remove_window(); }))
                                    )
                            )
                    )
                    .child(
                        div().flex().items_center().justify_center().pt(px(8.0))
                            .child(
                                div().text_xs().text_color(rgb(0x60A5FA)).cursor_pointer().child("\u{5fd8}\u{8bb0}\u{5bc6}\u{7801}\u{ff1f}")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, _w, cx| {
                                        open_forgot_window(cx);
                                    }))
                            )
                    )
            )
    }
}

// ════════════ REGISTER WINDOW ════════════

pub struct RegisterWindow {
    pub name: Option<Entity<InputState>>,
    pub email: Option<Entity<InputState>>,
    pub verify: Option<Entity<InputState>>,
    pub pwd: Option<Entity<InputState>>,
    pub pwd2: Option<Entity<InputState>>,
    pub role: usize,
    pub error: String,
    pub loading: bool,
    pub countdown: u32,
    pub main_app: Option<WeakEntity<PcpushApp>>,
}

impl RegisterWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: Option<WeakEntity<PcpushApp>>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("\u{6635}\u{79f0}"));
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("\u{8bf7}\u{8f93}\u{5165}\u{90ae}\u{7bb1}"));
        let verify = cx.new(|cx| InputState::new(window, cx).placeholder("\u{9a8c}\u{8bc1}\u{7801}"));
        let pwd = cx.new(|cx| InputState::new(window, cx).placeholder("\u{8bf7}\u{8f93}\u{5165}\u{5bc6}\u{7801}").masked(true));
        let pwd2 = cx.new(|cx| InputState::new(window, cx).placeholder("\u{786e}\u{8ba4}\u{5bc6}\u{7801}").masked(true));
        Self {
            name: Some(name), email: Some(email),
            verify: Some(verify), pwd: Some(pwd), pwd2: Some(pwd2),
            role: 0, error: String::new(), loading: false, countdown: 0,
            main_app,
        }
    }

    fn ensure_inputs(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}

    fn do_register(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let name_str = self.name.as_ref().map(|n| n.read(cx).value().to_string()).unwrap_or_default();
        let email_str = self.email.as_ref().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        let pwd_str = self.pwd.as_ref().map(|p| p.read(cx).value().to_string()).unwrap_or_default();
        let pwd2_str = self.pwd2.as_ref().map(|p| p.read(cx).value().to_string()).unwrap_or_default();
        if name_str.is_empty() || email_str.is_empty() || pwd_str.is_empty() {
            self.error = "\u{8bf7}\u{586b}\u{5199}\u{5fc5}\u{586b}\u{5b57}\u{6bb5}".into();
            return;
        }
        if pwd_str != pwd2_str {
            self.error = "\u{4e24}\u{6b21}\u{5bc6}\u{7801}\u{4e0d}\u{4e00}\u{81f4}".into();
            return;
        }
        self.loading = true;
        self.error.clear();
        if let Some(ref main_app) = self.main_app {
            main_app.update(cx, |app, _cx| {
                app.is_logged_in = true;
                app.user_name = name_str;
            }).ok();
        }
        self.loading = false;
    }
}

impl Render for RegisterWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let ln = self.name.as_ref().unwrap().clone();
        let le = self.email.as_ref().unwrap().clone();
        let lv = self.verify.as_ref().unwrap().clone();
        let lp = self.pwd.as_ref().unwrap().clone();
        let lp2 = self.pwd2.as_ref().unwrap().clone();
        let role = self.role;
        let err = self.error.clone();
        let loading = self.loading;
        let cd = self.countdown;

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(dlg_titlebar("\u{6ce8}\u{518c}", cx))
            .child(
                div().p(px(16.0)).flex().flex_col().gap(px(10.0)).flex_1()
                    .child(
                        div().flex().flex_col().items_center().pb(px(2.0))
                            .child(div().text_xl().text_color(rgb(TEXT_PRIMARY)).child("\u{6ce8}\u{518c} firelive"))
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("\u{5f00}\u{542f}\u{60a8}\u{7684}\u{76f4}\u{64ad}\u{4e4b}\u{65c5}"))
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{6635}\u{79f0}"))
                            .child(Input::new(&ln))
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{90ae}\u{7bb1}"))
                            .child(Input::new(&le))
                    )
                    .child(
                        div().flex().flex_row().gap(px(8.0)).items_end()
                            .child(
                                div().flex_1().flex().flex_col().gap(px(4.0))
                                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{9a8c}\u{8bc1}\u{7801}"))
                                    .child(Input::new(&lv))
                            )
                            .child(
                                div().px(px(12.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer()
                                    .child(if cd > 0 { format!("\u{91cd}\u{53d1}({cd}s)") } else { "\u{83b7}\u{53d6}\u{9a8c}\u{8bc1}\u{7801}".into() })
                            )
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{5bc6}\u{7801}"))
                            .child(Input::new(&lp))
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{786e}\u{8ba4}\u{5bc6}\u{7801}"))
                            .child(Input::new(&lp2))
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{8eab}\u{4efd}"))
                            .child(
                                div().flex().gap(px(6.0))
                                    .child(
                                        div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                            .bg(if role == 0 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                            .border_1().border_color(if role == 0 { rgb(ACCENT) } else { rgb(BORDER) })
                                            .text_color(if role == 0 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                            .text_xs().cursor_pointer().child("\u{4e3b}\u{64ad}")
                                            .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, _w, _cx| v.role = 0))
                                    )
                                    .child(
                                        div().px(px(12.0)).py(px(6.0)).rounded_sm()
                                            .bg(if role == 1 { rgb(ACCENT) } else { rgb(BG_INPUT) })
                                            .border_1().border_color(if role == 1 { rgb(ACCENT) } else { rgb(BORDER) })
                                            .text_color(if role == 1 { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
                                            .text_xs().cursor_pointer().child("\u{52a9}\u{7406}")
                                            .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, _w, _cx| v.role = 1))
                                    )
                            )
                    )
                    .child(
                        if !err.is_empty() {
                            div().text_xs().text_color(rgb(BG_DANGER)).child(err).into_any_element()
                        } else { div().into_any_element() }
                    )
                    .child(
                        div().flex().items_center().pt(px(4.0))
                            .child(div().flex_1())
                            .child(
                                div().flex().gap(px(8.0))
                                    .child(
                                        div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                            .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{53d6}\u{6d88}")
                                            .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
                                    )
                                    .child(
                                        div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                                            .text_color(rgb(0xffffff)).text_xs().cursor_pointer()
                                            .child(if loading { "\u{6ce8}\u{518c}\u{4e2d}..." } else { "\u{6ce8}\u{518c}" })
                                            .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, w, cx| { v.do_register(w, cx); w.remove_window(); }))
                                    )
                            )
                    )
            )
    }
}

// ════════════ FORGOT PASSWORD WINDOW ════════════

pub struct ForgotWindow {
    pub email: Option<Entity<InputState>>,
    pub verify: Option<Entity<InputState>>,
    pub new_pwd: Option<Entity<InputState>>,
    pub error: String,
    pub success: String,
    pub loading: bool,
}

impl ForgotWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("\u{8bf7}\u{8f93}\u{5165}\u{90ae}\u{7bb1}"));
        let verify = cx.new(|cx| InputState::new(window, cx).placeholder("\u{9a8c}\u{8bc1}\u{7801}"));
        let new_pwd = cx.new(|cx| InputState::new(window, cx).placeholder("\u{65b0}\u{5bc6}\u{7801}").masked(true));
        Self {
            email: Some(email), verify: Some(verify), new_pwd: Some(new_pwd),
            error: String::new(), success: String::new(), loading: false,
        }
    }

    fn ensure_inputs(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}
}

impl Render for ForgotWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let le = self.email.as_ref().unwrap().clone();
        let lv = self.verify.as_ref().unwrap().clone();
        let lp = self.new_pwd.as_ref().unwrap().clone();
        let err = self.error.clone();
        let ok = self.success.clone();

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(dlg_titlebar("\u{627e}\u{56de}\u{5bc6}\u{7801}", cx))
            .child(
                div().p(px(16.0)).flex().flex_col().gap(px(10.0)).flex_1()
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{90ae}\u{7bb1}"))
                            .child(Input::new(&le))
                    )
                    .child(
                        div().flex().flex_row().gap(px(8.0)).items_end()
                            .child(
                                div().flex_1().flex().flex_col().gap(px(4.0))
                                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{9a8c}\u{8bc1}\u{7801}"))
                                    .child(Input::new(&lv))
                            )
                            .child(
                                div().px(px(12.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer()
                                    .child("\u{83b7}\u{53d6}\u{9a8c}\u{8bc1}\u{7801}")
                            )
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{65b0}\u{5bc6}\u{7801}"))
                            .child(Input::new(&lp))
                    )
                    .child(
                        if !err.is_empty() {
                            div().text_xs().text_color(rgb(BG_DANGER)).child(err).into_any_element()
                        } else if !ok.is_empty() {
                            div().text_xs().text_color(rgb(0x2ecc71)).child(ok).into_any_element()
                        } else { div().into_any_element() }
                    )
                    .child(
                        div().flex().items_center().justify_end().pt(px(8.0)).gap(px(8.0))
                            .child(
                                div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{53d6}\u{6d88}")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
                            )
                            .child(
                                div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("\u{91cd}\u{7f6e}\u{5bc6}\u{7801}")
                            )
                    )
            )
    }
}

// ════════════ ROOM WINDOW ════════════

pub struct RoomWindow {
    pub search: Option<Entity<InputState>>,
    pub rooms: Vec<String>,
    pub error: String,
    pub main_app: Option<WeakEntity<PcpushApp>>,
}

impl RoomWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: Option<WeakEntity<PcpushApp>>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("\u{641c}\u{7d22}\u{76f4}\u{64ad}\u{95f4}..."));
        Self {
            search: Some(search),
            rooms: vec![
                "\u{76f4}\u{64ad}\u{95f4} A - \u{5728}\u{7ebf} 128".into(),
                "\u{76f4}\u{64ad}\u{95f4} B - \u{5728}\u{7ebf} 64".into(),
                "\u{76f4}\u{64ad}\u{95f4} C - \u{79bb}\u{7ebf}".into(),
            ],
            error: String::new(),
            main_app,
        }
    }

    fn ensure_inputs(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}

    fn select_room(&mut self, name: &str, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(ref main_app) = self.main_app {
            main_app.update(cx, |app, _cx| {
                app.active_room = Some(name.into());
            }).ok();
        }
    }
}

impl Render for RoomWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let ls = self.search.as_ref().unwrap().clone();
        let rooms = self.rooms.clone();

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            .child(dlg_titlebar("\u{9009}\u{62e9}\u{76f4}\u{64ad}\u{95f4}", cx))
            .child(
                div().p(px(12.0)).flex().flex_col().gap(px(8.0)).flex_1()
                    .child(Input::new(&ls))
                    .child(
                        div().flex_1().flex().flex_col().gap(px(2.0)).overflow_hidden()
                            .children(rooms.iter().map(|r| {
                                let r2 = r.clone();
                                div().px(px(10.0)).py(px(8.0)).rounded_sm().cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff08)))
                                    .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(r.clone()))
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, w, cx| {
                                        v.select_room(&r2, w, cx);
                                        w.remove_window();
                                    }))
                            }))
                    )
            )
    }
}

// ════════════ SETTINGS WINDOW ════════════

pub struct SettingsWindow {
    pub tab: usize,
    pub streams: Vec<StreamItem>,
    pub enc_format: usize,
    pub resolution: usize,
    pub fps_sel: usize,
    pub bitrate_input: Option<Entity<InputState>>,
    pub rec_format: usize,
    pub rec_path_input: Option<Entity<InputState>>,
    pub rec_quality: usize,
    pub hotkeys: Vec<HotkeyItem>,
    pub language: usize,
    pub crash_recovery: bool,
    pub auto_start: bool,
    pub auto_vcam: bool,
    pub hw_accel: bool,
}

impl SettingsWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bitrate_input = cx.new(|cx| InputState::new(window, cx).placeholder("4500"));
        let rec_path_input = cx.new(|cx| InputState::new(window, cx).placeholder("D:\\Videos\\Recordings"));
        Self {
            tab: 0,
            streams: vec![StreamItem { id: gen_id(), url: "rtmp://live-push.example.com/live/streamkey".into() }],
            enc_format: 0, resolution: 0, fps_sel: 1,
            bitrate_input: Some(bitrate_input),
            rec_format: 0, rec_path_input: Some(rec_path_input), rec_quality: 0,
            hotkeys: hk_defaults(),
            language: 0,
            crash_recovery: true, auto_start: false, auto_vcam: false, hw_accel: true,
        }
    }

    fn ensure_inputs(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn save(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let _bitrate = self.bitrate_input.as_ref().map(|i| i.read(cx).value().to_string()).unwrap_or_default();
        let _rec_path = self.rec_path_input.as_ref().map(|i| i.read(cx).value().to_string()).unwrap_or_default();
        // TODO: persist settings
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let tab = self.tab;
        let enc = self.enc_format;
        let res = self.resolution;
        let fps = self.fps_sel;
        let rec_fmt = self.rec_format;
        let rec_q = self.rec_quality;
        let lang = self.language;
        let crash = self.crash_recovery;
        let auto_s = self.auto_start;
        let auto_v = self.auto_vcam;
        let hw = self.hw_accel;

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(dlg_titlebar("\u{8bbe}\u{7f6e}", cx))
            .child(
                div().flex().flex_row().flex_1().overflow_hidden()
                    // Sidebar
                    .child(
                        div().w(px(120.0)).flex_shrink_0().flex().flex_col().gap(px(1.0)).p(px(6.0))
                            .bg(rgb(BG_SECONDARY)).border_r_1().border_color(rgb(BORDER))
                            .child(nav_btn("\u{63a8}\u{6d41}\u{8bbe}\u{7f6e}", 0, tab, cx))
                            .child(nav_btn("\u{5f55}\u{5236}\u{8bbe}\u{7f6e}", 1, tab, cx))
                            .child(nav_btn("\u{70ed}\u{952e}\u{8bbe}\u{7f6e}", 2, tab, cx))
                            .child(nav_btn("\u{901a}\u{7528}\u{8bbe}\u{7f6e}", 3, tab, cx))
                    )
                    // Content
                    .child(
                        div().flex_1().flex().flex_col().p(px(16.0)).overflow_hidden()
                            .child({
                                let mut w = div().overflow_hidden();
                                if tab != 0 { w = w.h(px(0.0)); }
                                w.child(stream_tab(self.streams.clone(), enc, res, fps, self.bitrate_input.as_ref().unwrap().clone(), cx))
                            })
                            .child({
                                let mut w = div().overflow_hidden();
                                if tab != 1 { w = w.h(px(0.0)); }
                                w.child(record_tab(rec_fmt, rec_q, self.rec_path_input.as_ref().unwrap().clone(), cx))
                            })
                            .child({
                                let mut w = div().overflow_hidden();
                                if tab != 2 { w = w.h(px(0.0)); }
                                w.child(hotkey_tab(self.hotkeys.clone()))
                            })
                            .child({
                                let mut w = div().overflow_hidden();
                                if tab != 3 { w = w.h(px(0.0)); }
                                w.child(general_tab(lang, crash, auto_s, auto_v, hw, cx))
                            })
                            .child(div().flex_1())
                            .child(
                                div().flex().items_center().justify_end().gap(px(8.0)).pt(px(12.0)).border_t_1().border_color(rgb(BORDER))
                                    .child(cancel_btn(cx))
                                    .child(save_btn(cx))
                            )
                    )
            )
    }
}

// ════════════ SETTINGS HELPERS ════════════

fn nav_btn(label: &str, tab: usize, current: usize, cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(8.0)).py(px(7.0)).rounded_sm()
        .bg(if tab == current { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
        .text_color(if tab == current { rgb(ACCENT) } else { rgb(TEXT_MUTED) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, _cx| v.tab = tab))
        .into_any_element()
}

fn sec_title(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_MUTED)).pb(px(4.0)).border_b_1().border_color(rgb(BORDER)).child(text.to_string())
}

fn opt_label(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(text.to_string())
}

fn toggle_btn(label: &str, active: bool, cx: &mut Context<SettingsWindow>, f: impl Fn(&mut SettingsWindow) + 'static) -> AnyElement {
    div().px(px(12.0)).py(px(6.0)).rounded_sm()
        .bg(if active { rgb(ACCENT) } else { rgb(BG_INPUT) })
        .border_1().border_color(if active { rgb(ACCENT) } else { rgb(BORDER) })
        .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, _cx| f(v)))
        .into_any_element()
}

fn cancel_btn(cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{53d6}\u{6d88}")
        .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
        .into_any_element()
}

fn save_btn(cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("\u{4fdd}\u{5b58}")
        .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, w, cx| { v.save(w, cx); w.remove_window(); }))
        .into_any_element()
}

fn check_row(label: &str, checked: bool, hint: Option<&str>, cx: &mut Context<SettingsWindow>, f: impl Fn(&mut SettingsWindow) + 'static) -> AnyElement {
    let inner = div().flex().items_center().gap(px(8.0)).text_xs().text_color(rgb(TEXT_PRIMARY))
        .child(
            div().w(px(14.0)).h(px(14.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                .flex().items_center().justify_center()
                .child(if checked { div().w(px(8.0)).h(px(8.0)).rounded_sm().bg(rgb(ACCENT)) } else { div() })
        )
        .child(div().child(label.to_string()));
    if let Some(h) = hint {
        inner.child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(format!("({})", h)))
    } else { inner }
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, _cx| f(v)))
        .into_any_element()
}

// ── Tab 0: Stream ──

fn stream_tab(
    streams: Vec<StreamItem>,
    enc: usize, res: usize, fps: usize,
    bitrate_ent: Entity<InputState>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(sec_title("\u{63a8}\u{6d41}\u{5730}\u{5740}"))
        .child(
            div().flex().flex_col().gap(px(6.0))
                .children(streams.iter().enumerate().map(|(idx, s)| {
                    let sid = s.id.clone();
                    let sno = idx + 1;
                    div().flex().flex_row().items_center().gap(px(8.0))
                        .child(
                            div().w(px(55.0)).flex_shrink_0().text_xs().text_color(rgb(TEXT_MUTED))
                                .child(format!("\u{63a8}\u{6d41} {}", sno))
                        )
                        .child(
                            div().flex_1().px(px(10.0)).py(px(6.0)).rounded_sm().bg(rgb(BG_INPUT))
                                .border_1().border_color(rgb(BORDER)).text_xs()
                                .child(if s.url.is_empty() { "rtmp://...".to_string() } else { s.url.clone() })
                        )
                        .child(
                            div().px(px(6.0)).py(px(2.0)).rounded_sm()
                                .text_color(rgb(BG_DANGER)).text_xs().cursor_pointer().child("\u{d7}")
                                .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, _cx| {
                                    v.streams.retain(|x| x.id != sid);
                                }))
                        )
                }))
                .child(
                    div().px(px(10.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer()
                        .child("+ \u{6dfb}\u{52a0}\u{63a8}\u{6d41}\u{5730}\u{5740}")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, _cx| {
                            v.streams.push(StreamItem { id: gen_id(), url: "rtmp://localhost/live/newstream".into() });
                        }))
                )
        )
        .child(div().pt(px(8.0)).child(sec_title("\u{7f16}\u{7801}\u{53c2}\u{6570}")))
        .child(
            div().flex().flex_row().gap(px(12.0))
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{7f16}\u{7801}\u{683c}\u{5f0f}"))
                        .child(
                            div().flex().gap(px(6.0))
                                .child(toggle_btn("H.264", enc == 0, cx, |v| v.enc_format = 0))
                                .child(toggle_btn("H.265", enc == 1, cx, |v| v.enc_format = 1))
                        )
                )
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{8f93}\u{51fa}\u{5206}\u{8fa8}\u{7387}"))
                        .child(
                            div().flex().flex_wrap().gap(px(6.0))
                                .child(toggle_btn("1920\u{d7}1080", res == 0, cx, |v| v.resolution = 0))
                                .child(toggle_btn("1280\u{d7}720",  res == 1, cx, |v| v.resolution = 1))
                                .child(toggle_btn("3840\u{d7}2160", res == 2, cx, |v| v.resolution = 2))
                        )
                )
        )
        .child(
            div().flex().flex_row().gap(px(12.0))
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{5e27}\u{7387}"))
                        .child(
                            div().flex().gap(px(6.0))
                                .child(toggle_btn("30 fps", fps == 0, cx, |v| v.fps_sel = 0))
                                .child(toggle_btn("60 fps", fps == 1, cx, |v| v.fps_sel = 1))
                        )
                )
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{7801}\u{7387} (kbps)"))
                        .child(Input::new(&bitrate_ent))
                )
        )
        .into_any_element()
}

// ── Tab 1: Record ──

fn record_tab(
    rec_fmt: usize, rec_q: usize,
    rec_path_ent: Entity<InputState>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(sec_title("\u{5f55}\u{5236}\u{53c2}\u{6570}"))
        .child(
            div().flex().flex_col().gap(px(8.0))
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{5f55}\u{5236}\u{683c}\u{5f0f}"))
                        .child(
                            div().flex().gap(px(6.0))
                                .child(toggle_btn("MP4", rec_fmt == 0, cx, |v| v.rec_format = 0))
                                .child(toggle_btn("MKV", rec_fmt == 1, cx, |v| v.rec_format = 1))
                                .child(toggle_btn("FLV", rec_fmt == 2, cx, |v| v.rec_format = 2))
                                .child(toggle_btn("TS",  rec_fmt == 3, cx, |v| v.rec_format = 3))
                        )
                )
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{5f55}\u{5236}\u{8def}\u{5f84}"))
                        .child(
                            div().flex().flex_row().gap(px(6.0))
                                .child(div().flex_1().child(Input::new(&rec_path_ent)))
                                .child(
                                    div().px(px(12.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{6d4f}\u{89c8}")
                                )
                        )
                )
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{5f55}\u{5236}\u{8d28}\u{91cf}"))
                        .child(
                            div().flex().gap(px(6.0))
                                .child(toggle_btn("\u{9ad8}", rec_q == 0, cx, |v| v.rec_quality = 0))
                                .child(toggle_btn("\u{4e2d}", rec_q == 1, cx, |v| v.rec_quality = 1))
                                .child(toggle_btn("\u{4f4e}", rec_q == 2, cx, |v| v.rec_quality = 2))
                        )
                )
        )
        .into_any_element()
}

// ── Tab 2: Hotkeys ──

fn hotkey_tab(hotkeys: Vec<HotkeyItem>) -> AnyElement {
    div().flex().flex_col().gap(px(4.0))
        .child(sec_title("\u{5feb}\u{6377}\u{952e}\u{914d}\u{7f6e}"))
        .child(
            div().text_xs().text_color(rgb(TEXT_MUTED)).pb(px(4.0))
                .child("\u{70b9}\u{51fb}\u{5feb}\u{6377}\u{952e}\u{680f}\u{4f4d}\u{540e}\u{6309}\u{4e0b}\u{65b0}\u{7684}\u{7ec4}\u{5408}\u{952e}\u{8fdb}\u{884c}\u{7ed1}\u{5b9a}")
        )
        .child(
            div().flex().flex_col().gap(px(2.0))
                .children(hotkeys.iter().map(|hk| {
                    div().flex().flex_row().items_center().justify_between().px(px(8.0)).py(px(6.0)).rounded_sm()
                        .hover(|s| s.bg(rgba(0xffffff08)))
                        .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child(hk.action.clone()))
                        .child(
                            div().px(px(6.0)).py(px(2.0)).rounded_sm()
                                .bg(rgb(0x222222)).border_1().border_color(rgb(0x444444))
                                .text_xs().text_color(rgb(0xcccccc)).child(hk.keys.clone())
                        )
                }))
        )
        .into_any_element()
}

// ── Tab 3: General ──

fn general_tab(
    lang: usize,
    crash_recovery: bool,
    auto_start: bool,
    auto_vcam: bool,
    hw_accel: bool,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(8.0))
        .child(sec_title("\u{901a}\u{7528}\u{9009}\u{9879}"))
        .child(
            div().flex().flex_col().gap(px(4.0))
                .child(opt_label("\u{8bed}\u{8a00}"))
                .child(
                    div().flex().gap(px(6.0))
                        .child(toggle_btn("\u{7b80}\u{4f53}\u{4e2d}\u{6587}", lang == 0, cx, |v| v.language = 0))
                        .child(toggle_btn("English", lang == 1, cx, |v| v.language = 1))
                )
        )
        .child(
            div().flex().flex_col().gap(px(4.0))
                .child(check_row("\u{4e0a}\u{6b21}\u{5f02}\u{5e38}\u{9000}\u{51fa}\u{65f6}\u{63d0}\u{793a}\u{6062}\u{590d}\u{573a}\u{666f}", crash_recovery, None, cx, |v| v.crash_recovery = !v.crash_recovery))
                .child(check_row("\u{5f00}\u{673a}\u{81ea}\u{542f}\u{52a8}", auto_start, None, cx, |v| v.auto_start = !v.auto_start))
                .child(check_row("\u{542f}\u{52a8}\u{65f6}\u{81ea}\u{52a8}\u{5f00}\u{542f}\u{865a}\u{62df}\u{6444}\u{50cf}\u{5934}", auto_vcam, None, cx, |v| v.auto_vcam = !v.auto_vcam))
                .child(check_row("\u{4f7f}\u{7528}\u{786c}\u{4ef6}\u{7f16}\u{7801}\u{52a0}\u{901f}", hw_accel, Some("\u{63a8}\u{8350}"), cx, |v| v.hw_accel = !v.hw_accel))
        )
        .into_any_element()
}
