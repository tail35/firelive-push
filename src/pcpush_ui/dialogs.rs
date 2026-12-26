use gpui::*;
// 主题感知的 rgb/rgba，显式导入覆盖 gpui::* 的同名函数
use crate::pcpush_ui::theme::{rgb, rgba};
use gpui::prelude::FluentBuilder as _;
use gpui_component::input::{Input, InputState};
use gpui_component::select::*;
use gpui_component::IndexPath;
use gpui_component::StyledExt as _;
use gpui_component::ThemeStyled as _;
use super::app::PcpushApp;
use super::app::{BG_PRIMARY, BG_SECONDARY, BG_INPUT, BG_ACTIVE, BG_DANGER, BG_HOVER, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_MUTED, BORDER, ACCENT};

use serde::{Deserialize, Serialize};
use futures::channel::oneshot;
use std::time::Duration;
use super::types::*;
use super::config::{read_server_base_url, http_get_json, http_post_json, load_credentials, remember_credential, Credential};
use crate::streaming::ReconnectPolicy;

// ── 弹框定位：相对主窗口居中（避免每次都弹在屏幕左上角 0,0）──

/// 取主窗口（应用第一个窗口）中心点。取不到返回 None（调用方退化为屏幕居中）。
pub(crate) fn main_window_center(cx: &mut App) -> Option<Point<Pixels>> {
    cx.windows()
        .into_iter()
        .next()
        .and_then(|h| h.update(cx, |_v, w, _c| w.bounds().center()).ok())
}

/// 弹框定位：有主窗口则相对其居中；否则在主显示器居中。
pub(crate) fn dialog_bounds(size: Size<Pixels>, cx: &mut App) -> WindowBounds {
    match main_window_center(cx) {
        Some(c) => WindowBounds::Windowed(Bounds::centered_at(c, size)),
        None => WindowBounds::centered(None, size, cx),
    }
}

/// 保存会话时，从磁盘旧会话继承全部本地偏好（布局/窗口/编码/录制），
/// 仅替换传入的鉴权与推流地址，避免登录/选房/保存设置时把本地偏好重置为默认值。
pub(crate) fn save_session_keep_layout(mut s: super::config::Session) {
    if let Some(old) = super::config::load_session() {
        s.right_width = old.right_width;
        s.bottom_height = old.bottom_height;
        s.scene_w = old.scene_w;
        s.source_w = old.source_w;
        s.control_w = old.control_w;
        s.win_x = old.win_x;
        s.win_y = old.win_y;
        s.win_w = old.win_w;
        s.win_h = old.win_h;
        s.out_w = old.out_w;
        s.out_h = old.out_h;
        s.stream_fps = old.stream_fps;
        s.preview_scale_mode = old.preview_scale_mode;
        s.theme = old.theme;
        s.audio_mix_rate = old.audio_mix_rate;
        s.audio_mix_channels = old.audio_mix_channels;
        s.video_encoder = old.video_encoder;
        s.rate_control = old.rate_control;
        s.keyframe_interval = old.keyframe_interval;
        s.cpu_preset = old.cpu_preset;
        s.video_profile = old.video_profile;
        s.video_tune = old.video_tune;
        s.x264_options = old.x264_options;
        s.audio_encoder = old.audio_encoder;
        s.video_bitrate_kbps = old.video_bitrate_kbps;
        s.audio_bitrate_kbps = old.audio_bitrate_kbps;
        s.hw_preset = old.hw_preset;
        s.hw_tune = old.hw_tune;
        s.rec_format = old.rec_format;
        s.rec_path = old.rec_path;
        s.rec_video_enc_mode = old.rec_video_enc_mode;
        s.rec_audio_enc_mode = old.rec_audio_enc_mode;
        s.rec_video_encoder = old.rec_video_encoder;
        s.rec_rate_control = old.rec_rate_control;
        s.rec_keyframe_interval = old.rec_keyframe_interval;
        s.rec_cpu_preset = old.rec_cpu_preset;
        s.rec_video_profile = old.rec_video_profile;
        s.rec_video_tune = old.rec_video_tune;
        s.rec_x264_options = old.rec_x264_options;
        s.rec_audio_encoder = old.rec_audio_encoder;
        s.rec_video_bitrate_kbps = old.rec_video_bitrate_kbps;
        s.rec_audio_bitrate_kbps = old.rec_audio_bitrate_kbps;
        s.rec_hw_preset = old.rec_hw_preset;
        s.rec_hw_tune = old.rec_hw_tune;
    }
    super::config::save_session(&s);
}

// ════════════ 后端请求/响应结构 ════════════

#[derive(Serialize)]
pub(crate) struct LoginReq {
    pub(crate) username: String,
    pub(crate) password: String,
}

#[derive(Deserialize)]
pub(crate) struct LoginResp {
    pub(crate) code: i32,
    pub(crate) message: String,
    pub(crate) data: Option<LoginData>,
}

#[derive(Deserialize)]
pub(crate) struct LoginData {
    pub(crate) token: String,
    pub(crate) user: LoginUser,
}

#[derive(Deserialize)]
struct LoginUser {
    username: Option<String>,
    email: Option<String>,
    nickname: Option<String>,
}

impl LoginData {
    fn user_name(&self) -> String {
        self.user
            .nickname
            .clone()
            .or(self.user.username.clone())
            .or(self.user.email.clone())
            .unwrap_or_else(|| "用户".into())
    }
}

#[derive(Deserialize)]
struct RoomListResp {
    code: i32,
    message: String,
    data: Vec<LiveRoom>,
}

/// /live-rooms/{id}/urls 响应信封（与登录、房间列表一致：{code,message,data}）
#[derive(Deserialize)]
pub(crate) struct RoomUrlsResp {
    pub code: i32,
    pub message: String,
    pub data: Option<LiveRoomUrls>,
}

#[derive(Clone)]
pub struct StreamItem {
    pub id: String,
    pub label: String,
    pub url: String,
    pub url_input: Option<Entity<InputState>>,
    pub provider: String,   // 透传后端 provider，前端不据此做分支
    pub is_custom: bool,    // 自定义地址（不持久化）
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
    let wb = dialog_bounds(Size { width: px(420.0), height: px(380.0) }, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(wb),
            titlebar: Some(TitlebarOptions { title: Some("登录".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| LoginWindow::new(window, cx, Some(main_app)));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).detach();
}

pub fn open_register_window(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    let wb = dialog_bounds(Size { width: px(440.0), height: px(560.0) }, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(wb),
            titlebar: Some(TitlebarOptions { title: Some("注册".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| RegisterWindow::new(window, cx, Some(main_app)));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).detach();
}

pub fn open_forgot_window(cx: &mut App) {
    let wb = dialog_bounds(Size { width: px(420.0), height: px(400.0) }, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(wb),
            titlebar: Some(TitlebarOptions { title: Some("找回密码".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| ForgotWindow::new(window, cx));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).detach();
}

// ════════ TOKEN 过期提示弹框 ════════

/// token 过期时弹出的提示框：告知用户「登录时间太长，请重新登录」。
/// 「重新登录」打开登录窗并关闭本框；「稍后」仅关闭本框（保留旧状态）。
pub fn open_token_expired_dialog(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    let wb = dialog_bounds(Size { width: px(360.0), height: px(190.0) }, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(wb),
            titlebar: Some(TitlebarOptions { title: Some("提示".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        move |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| TokenExpiredWindow::new(window, cx, main_app.clone()));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).detach();
}

pub struct TokenExpiredWindow {
    main_app: WeakEntity<PcpushApp>,
}

impl TokenExpiredWindow {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>, main_app: WeakEntity<PcpushApp>) -> Self {
        Self { main_app }
    }
}

impl Render for TokenExpiredWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ma = self.main_app.clone();
        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(dlg_titlebar("提示", cx))
            .child(
                div().p(px(20.0)).flex_1().flex().flex_col().justify_center().gap(px(18.0))
                    .child(div().text_base().text_color(rgb(TEXT_PRIMARY)).child("登录时间太长，请重新登录"))
                    .child(
                        div().flex().gap(px(10.0)).justify_end()
                            .child(
                                div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                    .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("稍后")
                                    .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
                            )
                            .child(
                                div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
                                    .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("重新登录")
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |_v, _e, w, cx| {
                                        let ma2 = ma.clone();
                                        open_login_window(cx, ma2);
                                        w.remove_window();
                                    }))
                            )
                    )
            )
            .into_any_element()
    }
}

pub fn open_settings_window(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    // 必须推迟到事件处理器（标题栏点击，此时 PcpushApp 被可变借用）结束后再读 main_app，
    // 否则同步 read/update 会触发 GPUI 运行时借用 panic，导致设置窗口打不开。
    let ma = main_app.clone();
    cx.defer(move |cx| {
        let push_urls = ma
            .update(cx, |app, _cx| app.effective_push_urls())
            .unwrap_or_default();
        let ma2 = ma.clone();
        let wb = dialog_bounds(Size { width: px(660.0), height: px(520.0) }, cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(wb),
                titlebar: Some(TitlebarOptions { title: Some("设置".into()), appears_transparent: true, traffic_light_position: None }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let view = cx.new(|cx| SettingsWindow::new(window, cx, push_urls, Some(ma2.clone())));
                    gpui_component::Root::new(view, window, cx)
                })
            },
        ).detach();
    });
}

pub fn open_room_window(cx: &mut App, main_app: WeakEntity<PcpushApp>) {
    let wb = dialog_bounds(Size { width: px(400.0), height: px(420.0) }, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(wb),
            titlebar: Some(TitlebarOptions { title: Some("选择直播间".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| RoomWindow::new(window, cx, Some(main_app)));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).detach();
}

// ════════ ACCOUNT INFO WINDOW ═════════

pub struct AccountWindow {
    pub account: String,
    pub env: String,
    pub room: String,
}

impl AccountWindow {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>, account: String, env: String, room: String) -> Self {
        Self { account, env, room }
    }
}

impl Render for AccountWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let env_label = if self.env == "production" || self.env == "pro" { "正式环境" } else { "测试环境" };
        let room_label = if self.room.is_empty() { "未选择直播间" } else { self.room.as_str() };
        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(dlg_titlebar("账户信息", cx))
            .child(
                div().p(px(20.0)).flex().flex_col().gap(px(14.0))
                    .child(account_row("账户", &self.account))
                    .child(account_row("环境", env_label))
                    .child(account_row("当前直播间", room_label))
                    .child(div().text_xs().text_color(rgb(TEXT_MUTED))
                        .child("如需切换账号或退出，请点击右上角头像选择「退出登录」。"))
            )
    }
}

fn account_row(label: &str, value: &str) -> AnyElement {
    div().flex().items_center().justify_between().gap(px(12.0))
        .child(div().text_sm().text_color(rgb(TEXT_SECONDARY)).child(label.to_string()))
        .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(value.to_string()))
        .into_any_element()
}

pub fn open_account_window(cx: &mut App, account: String, env: String, room: String) {
    let wb = dialog_bounds(Size { width: px(360.0), height: px(260.0) }, cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(wb),
            titlebar: Some(TitlebarOptions { title: Some("账户信息".into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| AccountWindow::new(window, cx, account, env, room));
                gpui_component::Root::new(view, window, cx)
            })
        },
    ).detach();
}

// ════════════ LOGIN WINDOW ════════════

pub struct LoginWindow {
    pub name: Option<Entity<InputState>>,
    pub email: Option<Entity<InputState>>,
    pub pwd: Option<Entity<InputState>>,
    pub error: String,
    pub loading: bool,
    pub main_app: Option<WeakEntity<PcpushApp>>,
    /// 历史登录凭据（账户+解密后的密码），用于邮箱框下拉选择
    pub history: Vec<Credential>,
    /// 邮箱历史下拉浮层状态
    pub account_menu: Option<CtxMenuState>,
}

impl LoginWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: Option<WeakEntity<PcpushApp>>) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("请输入邮箱"));
        let pwd = cx.new(|cx| InputState::new(window, cx).placeholder("请输入密码").masked(true));
        Self {
            name: None, email: Some(email), pwd: Some(pwd),
            error: String::new(), loading: false,
            main_app,
            history: load_credentials(),
            account_menu: None,
        }
    }

    fn ensure_inputs(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}

    fn do_login(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let email = self.email.as_ref().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
        let pwd = self.pwd.as_ref().map(|p| p.read(cx).value().to_string()).unwrap_or_default();
        if email.is_empty() || pwd.is_empty() {
            self.error = "请输入邮箱和密码".into();
            return;
        }
        self.loading = true;
        self.error.clear();
        let base = read_server_base_url();
        let main_app = self.main_app.clone();
        // 捕获当前已选房间（重登录后续用，避免丢失）
        let existing_room: Option<ActiveRoom> = match main_app.as_ref().and_then(|m| m.upgrade()) {
            Some(e) => e.read(cx).active_room.clone(),
            None => None,
        };
        let (tx, rx) = oneshot::channel::<Result<LoginResp, String>>();
        http_post_json(format!("{}/auth/login", base), LoginReq { username: email.clone(), password: pwd.clone() }, tx);
        cx.spawn_in(w, async move |this, cx| {
            match rx.await {
                Ok(Ok(resp)) if resp.code == 0 && resp.data.is_some() => {
                    let data = resp.data.unwrap();
                    let uname = data.user_name();
                    let tok = data.token.clone();
                    let room = existing_room.clone();
                    if let Some(app) = &main_app {
                        app.update(cx, |app, _cx| {
                            app.is_logged_in = true;
                            app.user_name = uname.clone();
                            app.account = email.clone();
                            app.token = tok.clone();
                            app.active_room = room.clone();
                        }).ok();
                    }
                    remember_credential(&email, &pwd);

                    let room_id = room.as_ref().map(|r| r.id).unwrap_or(0);
                    let room_name = room.as_ref().map(|r| r.name.clone()).unwrap_or_default();
                    save_session_keep_layout(super::config::Session {
                        account: email.clone(),
                        token: tok.clone(),
                        status: true,
                        room_id,
                        room_name: room_name.clone(),
                        env: "production".into(),
                        push_urls: PushUrls::default(),
                        ..super::config::Session::default()
                    });
                    // 登录成功后：若已选房间，立即用新 token 补拉推流 URL（免重启）
                    if room_id > 0 {
                        if let Some(app) = &main_app {
                            let mut ax = cx.clone(); // AsyncWindowContext，deref 到 AsyncApp
                            super::app::fetch_and_apply(app.clone(), room_id, room_name, email.clone(), tok, &mut ax);
                        }
                    }
                    let _ = cx.update(|window, _app| window.remove_window());
                }
                Ok(Ok(resp)) => {
                    let msg = if resp.message.is_empty() { "登录失败".into() } else { resp.message };
                    this.update(cx, |win, _cx| { win.error = msg; win.loading = false; }).ok();
                }
                Ok(Err(e)) => {
                    this.update(cx, |win, _cx| { win.error = format!("网络错误: {}", e); win.loading = false; }).ok();
                }
                Err(_) => {}
            }
        }).detach();
    }
}

impl Render for LoginWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let le = self.email.as_ref().unwrap().clone();
        let lp = self.pwd.as_ref().unwrap().clone();
        let err = self.error.clone();
        let loading = self.loading;
        let hist_overlay = match &self.account_menu {
            Some(cm) => Some(account_history_overlay(self, cm, cx)),
            None => None,
        };

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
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
                            .child(
                                div().on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, _w, cx| {
                                    if !v.history.is_empty() {
                                        v.account_menu = Some(CtxMenuState { source_id: String::new(), x: e.position.x.as_f32(), y: e.position.y.as_f32(), retired: false });
                                        cx.notify();
                                    }
                                }))
                                .child(Input::new(&le))
                            )
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{5bc6}\u{7801}"))
                            .child(Input::new(&lp).mask_toggle())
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
                                            .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, w, cx| { v.do_login(w, cx); }))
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
            .when_some(hist_overlay, |w, el| w.child(el))
    }
}

/// 登录框邮箱历史下拉浮层（点选自动填充账户+密码）
fn account_history_overlay(win: &LoginWindow, cm: &CtxMenuState, cx: &mut Context<LoginWindow>) -> AnyElement {
    let pos = Point::new(px(cm.x), px(cm.y));
    deferred(
        anchored().position(pos).snap_to_window_with_margin(px(8.)).anchor(Anchor::TopLeft)
            .child(
                div().id("login-history-menu").occlude()
                    .on_mouse_down_out(cx.listener(|v, _e, _w, cx| { v.account_menu = None; cx.notify(); }))
                    .min_w(px(220.0)).popover_style(cx).p_1().rounded_sm().text_color(rgb(0x000000))
                    .children(win.history.iter().map(|c| {
                        let acc = c.account.clone();
                        let pwd = c.password.clone();
                        div().flex().items_center().justify_between().gap(px(8.0))
                            .px(px(10.0)).py(px(6.0)).rounded_sm().cursor_pointer()
                            .hover(|h| h.bg(rgb(BG_HOVER)))
                            .child(div().text_xs().child(acc.clone()))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, w, cx| {
                                if let Some(e) = &v.email {
                                    e.update(cx, |s, cx| { s.set_value(acc.clone(), w, cx); });
                                }
                                if let Some(p) = &v.pwd {
                                    p.update(cx, |s, cx| { s.set_value(pwd.clone(), w, cx); });
                                }
                                v.account_menu = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    }))
            )
    ).with_priority(1).into_any_element()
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

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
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
                            .child(Input::new(&lp).mask_toggle())
                    )
                    .child(
                        div().flex().flex_col().gap(px(4.0))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child("\u{786e}\u{8ba4}\u{5bc6}\u{7801}"))
                            .child(Input::new(&lp2).mask_toggle())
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

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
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
                            .child(Input::new(&lp).mask_toggle())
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
    pub rooms: Vec<LiveRoom>,
    pub error: String,
    pub loading: bool,
    pub main_app: Option<WeakEntity<PcpushApp>>,
}

impl RoomWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: Option<WeakEntity<PcpushApp>>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("\u{641c}\u{7d22}\u{76f4}\u{64ad}\u{95f4}..."));
        let mut me = Self {
            search: Some(search),
            rooms: Vec::new(),
            error: String::new(),
            loading: true,
            main_app: main_app.clone(),
        };
        // 打开即进入加载态（不再用 mock 占位），拉取真实房间列表。
        // 注意：token 必须在异步闭包内读取——本函数是在 PcpushApp 被可变借用的
        // 事件处理器（标题栏点击）中调用的，若在此同步 read 会触发 GPUI 运行时
        // 借用 panic（BorrowerPanic），导致窗口闪退。
        me.load_rooms(cx);
        me
    }

    /// 拉取真实房间列表：进入加载态，成功后写 rooms 并通知重绘；
    /// 空列表 / 失败都结束加载态（空列表显示“暂无直播间”，失败显示错误+重试）。
    fn load_rooms(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error.clear();
        cx.notify();

        let base = read_server_base_url();
        let ma = self.main_app.clone();
        cx.spawn(async move |this, cx| {
            let token = ma.as_ref()
                .and_then(|m| m.update(cx, |a, _cx| a.token.clone()).ok())
                .unwrap_or_default();
            let (tx, rx) = oneshot::channel::<Result<RoomListResp, String>>();
            http_get_json(format!("{}/live-rooms", base), token, tx);
            match rx.await {
                Ok(Ok(resp)) if resp.code == 0 => {
                    this.update(cx, |win, cx| {
                        win.rooms = resp.data;
                        win.loading = false;
                        win.error.clear();
                        cx.notify();
                    }).ok();
                }
                Ok(Ok(resp)) => {
                    let msg = if resp.message.is_empty() { "获取直播间列表失败".into() } else { resp.message };
                    this.update(cx, |win, cx| {
                        win.loading = false;
                        win.error = msg;
                        cx.notify();
                    }).ok();
                }
                Ok(Err(e)) => {
                    this.update(cx, |win, cx| {
                        win.loading = false;
                        win.error = format!("加载失败: {}", e);
                        cx.notify();
                    }).ok();
                }
                Err(_) => {}
            }
        }).detach();
    }

    fn ensure_inputs(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}

    fn select_room(&mut self, room: LiveRoom, w: &mut Window, cx: &mut Context<Self>) {
        let room_id = room.id;
        let room_name = room.name.clone();
        if let Some(ref main_app) = self.main_app {
            main_app.update(cx, |app, _cx| {
                app.active_room = Some(ActiveRoom { id: room_id, name: room_name.clone() });
            }).ok();
        }
        let main_app = self.main_app.clone();
        let base = read_server_base_url();
        let token = main_app.as_ref().and_then(|m| m.upgrade()).map(|e| e.read(cx).token.clone()).unwrap_or_default();
        let (tx, rx) = oneshot::channel::<Result<RoomUrlsResp, String>>();
        http_get_json(format!("{}/live-rooms/{}/urls", base, room_id), token, tx);
        cx.spawn_in(w, async move |this, cx| {
            match rx.await {
                Ok(Ok(resp)) if resp.code == 0 && resp.data.is_some() => {
                    let urls = resp.data.unwrap();
                    let env = urls.env.clone();
                    let push = urls.push_urls.clone();
                    if let Some(app) = &main_app {
                        let info = app.update(cx, |a, _cx| (a.account.clone(), a.token.clone())).ok().unwrap_or_default();
                        app.update(cx, |a, _cx| {
                            a.push_urls = push.clone();
                            a.push_env = env.clone();
                        }).ok();
                        save_session_keep_layout(super::config::Session {
                            account: info.0,
                            token: info.1,
                            status: true,
                            room_id,
                            room_name: room_name.clone(),
                            env: env.clone(),
                            push_urls: push.clone(),
                            ..super::config::Session::default()
                        });
                    }
                    let _ = cx.update(|window, _app| window.remove_window());
                }
                Ok(Ok(resp)) => {
                    let msg = if resp.message.is_empty() { "获取推流地址失败".into() } else { resp.message };
                    this.update(cx, |win, _cx| { win.error = msg; }).ok();
                }
                Ok(Err(e)) => {
                    this.update(cx, |win, _cx| { win.error = format!("获取推流地址失败: {}", e); }).ok();
                }
                Err(_) => {}
            }
        }).detach();
    }
}

impl Render for RoomWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let ls = self.search.as_ref().unwrap().clone();
        let loading = self.loading;
        let error = self.error.clone();
        let rooms = self.rooms.clone();

        // 四种状态：加载中（动画）/ 加载失败（重试）/ 空列表 / 正常列表
        let body = if loading {
            div().flex_1().flex().flex_col().justify_center().gap(px(12.0))
                .child(
                    div().flex().justify_center().gap(px(6.0))
                        .child(loading_dot(0))
                        .child(loading_dot(1))
                        .child(loading_dot(2))
                )
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("\u{52a0}\u{8f7d}\u{4e2d}..."))
        } else if !error.is_empty() {
            div().flex_1().flex().flex_col().justify_center().gap(px(12.0))
                .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(error.clone()))
                .child(
                    div().px(px(16.0)).py(px(6.0)).rounded_sm().cursor_pointer()
                        .bg(rgb(BG_ACTIVE))
                        .hover(|s| s.opacity(0.85))
                        .child(div().text_xs().text_color(rgb(TEXT_PRIMARY)).child("\u{91cd}\u{8bd5}"))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                            v.load_rooms(cx);
                        }))
                )
        } else if rooms.is_empty() {
            div().flex_1().flex().justify_center()
                .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("\u{6682}\u{65e0}\u{76f4}\u{64ad}\u{95f4}"))
        } else {
            div().flex_1().flex().flex_col().gap(px(2.0)).overflow_hidden()
                .children(rooms.iter().map(|r| {
                    let r2 = r.clone();
                    div().px(px(10.0)).py(px(8.0)).rounded_sm().cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff08)))
                        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(r.name.clone()))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, w, cx| {
                            v.select_room(r2.clone(), w, cx);
                        }))
                }))
        };

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(dlg_titlebar("\u{9009}\u{62e9}\u{76f4}\u{64ad}\u{95f4}", cx))
            .child(
                div().p(px(12.0)).flex().flex_col().gap(px(8.0)).flex_1()
                    .child(Input::new(&ls))
                    .child(body)
            )
    }
}

/// 加载动画用的单个圆点：随时间做透明度波浪（三个点用不同相位差形成流动效果）。
/// 通过 GPUI 自带的 with_animation 驱动，无需外部 notify，动画期间会自动重绘。
fn loading_dot(i: usize) -> impl IntoElement {
    let phase = i as f32 * 0.33;
    div()
        .w_2()
        .h_2()
        .rounded_full()
        .bg(rgb(ACCENT))
        .with_animation(
            format!("room-dot-{}", i),
            Animation::new(Duration::from_millis(900)).repeat().with_easing(ease_in_out),
            move |this, delta| {
                let d = (delta + phase) % 1.0;
                let tri = 1.0 - (2.0 * d - 1.0).abs(); // 0 -> 1 -> 0 的三角波
                this.opacity(0.2 + 0.8 * tri)
            },
        )
}

// ════════════ SETTINGS WINDOW ════════════

/// 左侧导航最上方「外观」项的 tab 索引（其余 tab 索引保持不变，兼容历史配置）。
pub const APPEARANCE_TAB: usize = 7;
/// 「外观 → 样式」下拉框选项。
pub const THEME_STYLE_OPTIONS: &[&str] = &["深色", "浅色"];

pub struct SettingsWindow {
    pub tab: usize,
    /// 推流设置对话框内的 3 个顶部子标签：0=推流设置 1=视频编码参数 2=音频编码设置
    pub stream_subtab: usize,
    pub main_app: Option<WeakEntity<PcpushApp>>,
    pub streams: Vec<StreamItem>,
    // ── 视频编码参数（Tab2）──
    pub video_encoder: Entity<SelectState<Vec<&'static str>>>,
    pub rate_control: Entity<SelectState<Vec<&'static str>>>,
    pub video_bitrate_input: Option<Entity<InputState>>,
    pub keyframe_input: Option<Entity<InputState>>,
    pub cpu_preset: Entity<SelectState<Vec<&'static str>>>,
    pub video_profile: Entity<SelectState<Vec<&'static str>>>,
    pub video_tune: Entity<SelectState<Vec<&'static str>>>,
    pub x264_options_input: Option<Entity<InputState>>,
    // ── 音频编码设置（Tab3）──
    pub audio_encoder: Entity<SelectState<Vec<&'static str>>>,
    pub audio_bitrate_input: Option<Entity<InputState>>,
    // ── 硬件编码器专属参数（仅硬件编码器生效）──
    pub hw_preset: Entity<SelectState<Vec<&'static str>>>,
    pub hw_tune: Entity<SelectState<Vec<&'static str>>>,
    // ── 录制设置（Tab1）：3 子标签（录制参数 / 视频编码参数 / 音频编码参数）──
    pub rec_subtab: usize,
    pub rec_format: Entity<SelectState<Vec<&'static str>>>,
    pub rec_path_input: Option<Entity<InputState>>,
    /// 录制编码模式（视频/音频各自独立）：自动 | 自定义编码 | 使用直播编码器
    pub rec_video_enc_mode: Entity<SelectState<Vec<&'static str>>>,
    pub rec_audio_enc_mode: Entity<SelectState<Vec<&'static str>>>,
    // ── 录制 · 视频编码参数 ──
    pub rec_video_encoder: Entity<SelectState<Vec<&'static str>>>,
    pub rec_rate_control: Entity<SelectState<Vec<&'static str>>>,
    pub rec_video_bitrate_input: Option<Entity<InputState>>,
    pub rec_keyframe_input: Option<Entity<InputState>>,
    pub rec_cpu_preset: Entity<SelectState<Vec<&'static str>>>,
    pub rec_video_profile: Entity<SelectState<Vec<&'static str>>>,
    pub rec_video_tune: Entity<SelectState<Vec<&'static str>>>,
    pub rec_x264_options_input: Option<Entity<InputState>>,
    pub rec_hw_preset: Entity<SelectState<Vec<&'static str>>>,
    pub rec_hw_tune: Entity<SelectState<Vec<&'static str>>>,
    // ── 录制 · 音频编码参数 ──
    pub rec_audio_encoder: Entity<SelectState<Vec<&'static str>>>,
    pub rec_audio_bitrate_input: Option<Entity<InputState>>,
    pub hotkeys: Vec<HotkeyItem>,
    pub language: Entity<SelectState<Vec<&'static str>>>,
    /// 外观页「样式」下拉框：深色 / 浅色
    pub theme_sel: Entity<SelectState<Vec<&'static str>>>,
    /// 打开设置对话框时的主题，选中样式仅实时预览，点「取消」时定向回滚到此值
    pub initial_theme: super::theme::AppTheme,
    /// 订阅样式下拉框的选中事件，选中即实时预览（不写盘）
    theme_sub: Option<Subscription>,
    // 输出分辨率 / 帧率 / 混音采样率 / 声道：与左侧「视频」「音频」菜单共用同一实体（单一数据源）
    pub video_res_sel: Entity<SelectState<Vec<&'static str>>>,
    pub video_fps_sel: Entity<SelectState<Vec<&'static str>>>,
    pub audio_sr_sel: Entity<SelectState<Vec<&'static str>>>,
    pub audio_ch_sel: Entity<SelectState<Vec<&'static str>>>,
    pub crash_recovery: bool,
    pub auto_start: bool,
    pub auto_vcam: bool,
    pub hw_accel: bool,
    // ── 高级 · 自动重连 ──
    pub reconnect_enabled: bool,
    pub reconnect_retries_input: Option<Entity<InputState>>,
    pub reconnect_interval_sel: Entity<SelectState<Vec<&'static str>>>,
    /// 对主应用的观察订阅：主应用 push_urls 刷新（启动拉取/重新选房）时，设置页自动同步最新地址
    app_sub: Option<Subscription>,
    /// 上次从主应用同步到的「系统地址」快照；仅当服务端系统地址真正变化时才重建系统项，
    /// 避免状态栏采样等频繁 notify 把用户在对话框内的删除/新增/修改冲掉。
    last_system_urls: PushUrls,
}

/// 按环境选取推流地址；所选环境为空时回退到另一个，确保设置页一定显示出一个地址
impl SettingsWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, push_urls: PushUrls, main_app: Option<WeakEntity<PcpushApp>>) -> Self {
        // 推流编码参数当前值：从主应用读取（已自 Session 加载），未就绪时用缺省。
        let (ve, rc, kf, cp, vp, vt, xo, ae, vb, ab,
             rfmt, rpath, rvem, raem, rve, rrc, rkf, rcp, rvp, rvt, rxo, rae, rvb, rab, rhp, rht) =
            match main_app.as_ref().and_then(|m| m.upgrade()) {
            Some(ent) => {
                let a = ent.read(cx);
                (a.video_encoder.clone(), a.rate_control.clone(), a.keyframe_interval,
                 a.cpu_preset.clone(), a.video_profile.clone(), a.video_tune.clone(),
                 a.x264_options.clone(), a.audio_encoder.clone(), a.video_bitrate_kbps, a.audio_bitrate_kbps,
                 a.rec_format.clone(), a.rec_path.clone(), a.rec_video_enc_mode.clone(), a.rec_audio_enc_mode.clone(),
                 a.rec_video_encoder.clone(), a.rec_rate_control.clone(), a.rec_keyframe_interval,
                 a.rec_cpu_preset.clone(), a.rec_video_profile.clone(), a.rec_video_tune.clone(),
                 a.rec_x264_options.clone(), a.rec_audio_encoder.clone(), a.rec_video_bitrate_kbps,
                 a.rec_audio_bitrate_kbps, a.rec_hw_preset.clone(), a.rec_hw_tune.clone())
            }
            None => ("libx264".to_string(), "CBR".to_string(), 2u32, "medium".to_string(),
                     "main".to_string(), "film".to_string(), String::new(),
                     "aac".to_string(), 2500u32, 48u32,
                     "MP4".to_string(), crate::pcpush_ui::config::default_rec_dir(), "自定义编码".to_string(), "自定义编码".to_string(),
                     "libx264".to_string(), "CBR".to_string(), 2u32, "medium".to_string(),
                     "main".to_string(), "film".to_string(), String::new(),
                     "aac".to_string(), 2500u32, 48u32, "p4（默认）".to_string(), "hq".to_string()),
        };
        // 兜底：旧版曾把录制编码模式存为「自动」（该选项已移除），统一回落到「自定义编码」。
        let rvem = if REC_ENC_MODES.contains(&rvem.as_str()) { rvem } else { "自定义编码".to_string() };
        let raem = if REC_ENC_MODES.contains(&raem.as_str()) { raem } else { "自定义编码".to_string() };
        let vencs = probe_video_encoders();
        let aencs = probe_audio_encoders();
        let video_encoder = cx.new(|cx| SelectState::new(vencs.clone(), Some(IndexPath::new(idx_of(&vencs, &ve))), window, cx));
        let rate_control = cx.new(|cx| SelectState::new(RATE_CONTROLS.to_vec(), Some(IndexPath::new(idx_of(RATE_CONTROLS, &rc))), window, cx));
        let video_bitrate_input = cx.new(|cx| InputState::new(window, cx).placeholder("2500"));
        video_bitrate_input.update(cx, |st, inner_cx| st.set_value(vb.to_string(), window, inner_cx));
        let keyframe_input = cx.new(|cx| InputState::new(window, cx).placeholder("2"));
        keyframe_input.update(cx, |st, inner_cx| st.set_value(kf.to_string(), window, inner_cx));
        let cpu_preset = cx.new(|cx| SelectState::new(CPU_PRESETS.to_vec(), Some(IndexPath::new(idx_of(CPU_PRESETS, &cp))), window, cx));
        let video_profile = cx.new(|cx| SelectState::new(VIDEO_PROFILES.to_vec(), Some(IndexPath::new(idx_of(VIDEO_PROFILES, &vp))), window, cx));
        let video_tune = cx.new(|cx| SelectState::new(VIDEO_TUNES.to_vec(), Some(IndexPath::new(idx_of(VIDEO_TUNES, &vt))), window, cx));
        let x264_options_input = cx.new(|cx| InputState::new(window, cx).placeholder("可选：bframes=0 等 x264 参数"));
        x264_options_input.update(cx, |st, inner_cx| st.set_value(xo.clone(), window, inner_cx));
        let audio_encoder = cx.new(|cx| SelectState::new(aencs.clone(), Some(IndexPath::new(idx_of(&aencs, &ae))), window, cx));
        let audio_bitrate_input = cx.new(|cx| InputState::new(window, cx).placeholder("48"));
        audio_bitrate_input.update(cx, |st, inner_cx| st.set_value(ab.to_string(), window, inner_cx));
        let rec_path_input = cx.new(|cx| InputState::new(window, cx).placeholder(&crate::pcpush_ui::config::default_rec_dir()));
        rec_path_input.update(cx, |st, inner_cx| st.set_value(rpath.clone(), window, inner_cx));
        // 注：已移除 enc_format / resolution / fps_sel。
        // 分辨率与码率移至「视频编码参数」(Tab2)，帧率仍留左侧「视频」菜单。
        let rec_format = cx.new(|cx| SelectState::new(vec!["MP4", "MKV", "FLV", "TS"], Some(IndexPath::new(idx_of(&["MP4", "MKV", "FLV", "TS"], &rfmt))), window, cx));
        let rec_video_enc_mode = cx.new(|cx| SelectState::new(REC_ENC_MODES.to_vec(), Some(IndexPath::new(idx_of(REC_ENC_MODES, &rvem))), window, cx));
        let rec_audio_enc_mode = cx.new(|cx| SelectState::new(REC_ENC_MODES.to_vec(), Some(IndexPath::new(idx_of(REC_ENC_MODES, &raem))), window, cx));
        // ── 录制 · 视频编码参数（与直播编码参数相互独立，默认「自定义编码」）──
        let rec_video_encoder = cx.new(|cx| SelectState::new(vencs.clone(), Some(IndexPath::new(idx_of(&vencs, &rve))), window, cx));
        let rec_rate_control = cx.new(|cx| SelectState::new(RATE_CONTROLS.to_vec(), Some(IndexPath::new(idx_of(RATE_CONTROLS, &rrc))), window, cx));
        let rec_video_bitrate_input = cx.new(|cx| InputState::new(window, cx).placeholder("2500"));
        rec_video_bitrate_input.update(cx, |st, inner_cx| st.set_value(rvb.to_string(), window, inner_cx));
        let rec_keyframe_input = cx.new(|cx| InputState::new(window, cx).placeholder("2"));
        rec_keyframe_input.update(cx, |st, inner_cx| st.set_value(rkf.to_string(), window, inner_cx));
        let rec_cpu_preset = cx.new(|cx| SelectState::new(CPU_PRESETS.to_vec(), Some(IndexPath::new(idx_of(CPU_PRESETS, &rcp))), window, cx));
        let rec_video_profile = cx.new(|cx| SelectState::new(VIDEO_PROFILES.to_vec(), Some(IndexPath::new(idx_of(VIDEO_PROFILES, &rvp))), window, cx));
        let rec_video_tune = cx.new(|cx| SelectState::new(VIDEO_TUNES.to_vec(), Some(IndexPath::new(idx_of(VIDEO_TUNES, &rvt))), window, cx));
        let rec_x264_options_input = cx.new(|cx| InputState::new(window, cx).placeholder("可选：bframes=0 等 x264 参数"));
        rec_x264_options_input.update(cx, |st, inner_cx| st.set_value(rxo.clone(), window, inner_cx));
        let rec_audio_encoder = cx.new(|cx| SelectState::new(aencs.clone(), Some(IndexPath::new(idx_of(&aencs, &rae))), window, cx));
        let rec_audio_bitrate_input = cx.new(|cx| InputState::new(window, cx).placeholder("48"));
        rec_audio_bitrate_input.update(cx, |st, inner_cx| st.set_value(rab.to_string(), window, inner_cx));
        let rec_hw_preset = cx.new(|cx| SelectState::new(HW_PRESETS.to_vec(), Some(IndexPath::new(idx_of(HW_PRESETS, &rhp))), window, cx));
        let rec_hw_tune = cx.new(|cx| SelectState::new(HW_TUNES.to_vec(), Some(IndexPath::new(idx_of(HW_TUNES, &rht))), window, cx));
        let language = cx.new(|cx| SelectState::new(vec!["中文", "English"], Some(IndexPath::default()), window, cx));
        let cur_theme = super::theme::current_theme();
        let theme_idx = if cur_theme == super::theme::AppTheme::Light { 1 } else { 0 };
        let theme_sel = cx.new(|cx| SelectState::new(THEME_STYLE_OPTIONS.to_vec(), Some(IndexPath::new(theme_idx)), window, cx));

        // 视频/音频输出当前值：从主应用读取，未就绪时用缺省。
        let (cur_w, cur_h, cur_fps, cur_sr, cur_ch, cur_hwp, cur_hwt) = match main_app.as_ref().and_then(|m| m.upgrade()) {
            Some(ent) => {
                let a = ent.read(cx);
                (a.stream_out_w, a.stream_out_h, a.stream_fps, a.audio_mix_rate, a.audio_mix_channels,
                 a.hw_preset.clone(), a.hw_tune.clone())
            }
            None => (1280u32, 720u32, 30u32, 44100u32, 2u16, "p4（默认）".to_string(), "hq".to_string()),
        };
        let vres_idx = match (cur_w, cur_h) {
            (1920, 1080) => 0,
            (1280, 720) => 1,
            (960, 540) => 2,
            (720, 404) => 3,
            (640, 360) => 4,
            _ => 1,
        };
        let vfps_idx = if cur_fps >= 60 { 1 } else { 0 };
        let asr_idx = if cur_sr >= 48000 { 1 } else { 0 };
        let ach_idx = match cur_ch {
            1 => 0,
            6 => 2,
            _ => 1,
        };
        let video_res_sel = cx.new(|cx| SelectState::new(vec!["1920×1080", "1280×720", "960×540", "720×404", "640×360"], Some(IndexPath::new(vres_idx)), window, cx));
        let video_fps_sel = cx.new(|cx| SelectState::new(vec!["30 fps", "60 fps"], Some(IndexPath::new(vfps_idx)), window, cx));
        let audio_sr_sel = cx.new(|cx| SelectState::new(vec!["44100 Hz", "48000 Hz"], Some(IndexPath::new(asr_idx)), window, cx));
        let audio_ch_sel = cx.new(|cx| SelectState::new(vec!["单声道", "双声道", "5.1声道"], Some(IndexPath::new(ach_idx)), window, cx));
        let hw_preset = cx.new(|cx| SelectState::new(HW_PRESETS.to_vec(), Some(IndexPath::new(idx_of(HW_PRESETS, &cur_hwp))), window, cx));
        let hw_tune = cx.new(|cx| SelectState::new(HW_TUNES.to_vec(), Some(IndexPath::new(idx_of(HW_TUNES, &cur_hwt))), window, cx));
        // ── 高级 · 自动重连当前值（从主应用读取，未就绪用缺省）──
        let reconnect_policy = match main_app.as_ref().and_then(|m| m.upgrade()) {
            Some(ent) => ent.read(cx).reconnect,
            None => ReconnectPolicy::default(),
        };
        let reconnect_enabled = reconnect_policy.enabled;
        let reconnect_retries_input = cx.new(|cx| InputState::new(window, cx).placeholder("3"));
        reconnect_retries_input.update(cx, |st, inner_cx| st.set_value(reconnect_policy.max_retries.to_string(), window, inner_cx));
        let ri_idx = RECONNECT_INTERVALS.iter().position(|&v| v.parse::<u32>().ok() == Some(reconnect_policy.interval_secs)).unwrap_or(2);
        let reconnect_interval_sel = cx.new(|cx| SelectState::new(RECONNECT_INTERVALS.to_vec(), Some(IndexPath::new(ri_idx)), window, cx));
        // 推流地址：按后端返回数组顺序生成，标签中性化（推流1/推流2...），不暴露厂商名
        let streams: Vec<StreamItem> = push_urls.0.iter().enumerate().map(|(i, e)| {
            StreamItem {
                id: gen_id(),
                label: format!("推流{}", i + 1),
                url: e.url.clone(),
                url_input: None,
                provider: e.provider.clone(),
                is_custom: e.is_custom,
            }
        }).collect();
        // 外观样式：选中即实时预览（不写盘），保存才持久化，取消回滚到 initial_theme
        let theme_sub = cx.subscribe_in(&theme_sel, window, |_this, _sel, ev, _window, cx| {
            if let SelectEvent::Confirm(Some(label)) = ev {
                let theme = super::theme::AppTheme::from_label(label);
                super::theme::preview_theme(theme, cx);
            }
        });
        let mut this = Self {
            tab: 0,
            stream_subtab: 0,
            rec_subtab: 0,
            main_app,
            streams,
            video_encoder, rate_control,
            video_bitrate_input: Some(video_bitrate_input),
            keyframe_input: Some(keyframe_input),
            cpu_preset, video_profile, video_tune,
            x264_options_input: Some(x264_options_input),
            audio_encoder, audio_bitrate_input: Some(audio_bitrate_input),
            rec_format, rec_path_input: Some(rec_path_input),
            rec_video_enc_mode, rec_audio_enc_mode,
            rec_video_encoder, rec_rate_control,
            rec_video_bitrate_input: Some(rec_video_bitrate_input),
            rec_keyframe_input: Some(rec_keyframe_input),
            rec_cpu_preset, rec_video_profile, rec_video_tune,
            rec_x264_options_input: Some(rec_x264_options_input),
            rec_audio_encoder, rec_audio_bitrate_input: Some(rec_audio_bitrate_input),
            rec_hw_preset, rec_hw_tune,
            hotkeys: hk_defaults(),
            language,
            theme_sel,
            initial_theme: cur_theme,
            theme_sub: Some(theme_sub),
            video_res_sel, video_fps_sel, audio_sr_sel, audio_ch_sel,
            hw_preset, hw_tune,
            crash_recovery: true, auto_start: false, auto_vcam: false, hw_accel: true,
            reconnect_enabled,
            reconnect_retries_input: Some(reconnect_retries_input),
            reconnect_interval_sel,
            app_sub: None,
            last_system_urls: PushUrls::default(),
        };
        // 实时绑定主应用 push_urls：启动拉取/重新选房后，设置页自动显示最新推流地址
        // （不再依赖开门那一刻的快照，解决「重启后设置里还是旧 URL」）
        if let Some(ma) = this.main_app.clone() {
            if let Some(ent) = ma.upgrade() {
                let sub = cx.observe(&ent, move |this, _app, cx| {
                    this.sync_streams(cx);
                    cx.notify();
                });
                this.app_sub = Some(sub);
            }
        }
        this
    }

    /// 主应用 push_urls 变化时调用。修复「删除/新增地址后过一会又出现」：
    /// - 自定义地址完全由对话框本地 working copy 拥有，订阅刷新绝不重新从主应用拉取，
    ///   因此用户在对话框内删除/新增的自定义项不会被频繁 notify 冲掉。
    /// - 系统地址仅在「服务端真正下发了不同内容」（启动拉取/重新选房）时才重建，
    ///   平时保留用户本地的删除/编辑，不被状态栏采样等 notify 覆盖。
    fn sync_streams(&mut self, cx: &mut Context<Self>) {
        let system = match &self.main_app {
            Some(ma) => match ma.upgrade() {
                Some(e) => e.read(cx).push_urls.clone(),
                None => return,
            },
            None => return,
        };
        // 自定义地址走本地副本，不在 sync 中重建
        let custom: Vec<StreamItem> = self.streams.iter().filter(|s| s.is_custom).cloned().collect();

        if system == self.last_system_urls {
            // 服务端系统地址未变：保持 self.streams 不变，用户的删除/新增/编辑全部保留
            return;
        }
        self.last_system_urls = system.clone();

        let mut streams: Vec<StreamItem> = Vec::new();
        for (i, e) in system.0.iter().enumerate() {
            // 命中同名 provider 且已有输入框的项 → 保留输入框实体，避免光标/滚动位置被重置
            let existing = self.streams.iter()
                .find(|s| !s.is_custom && s.provider == e.provider && s.url_input.is_some());
            let (url, url_input) = if let Some(ex) = existing {
                (e.url.clone(), ex.url_input.clone())
            } else {
                (e.url.clone(), None)
            };
            streams.push(StreamItem {
                id: gen_id(),
                label: format!("推流{}", i + 1),
                url,
                url_input,
                provider: e.provider.clone(),
                is_custom: false,
            });
        }
        streams.extend(custom);
        self.streams = streams;
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for item in &mut self.streams {
            if item.url_input.is_none() {
                let ent = cx.new(|cx| InputState::new(window, cx).placeholder("rtmp://..."));
                let _ = ent.update(cx, |st, inner_cx| st.set_value(item.url.clone(), window, inner_cx));
                item.url_input = Some(ent);
            }
        }
    }

    fn save(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        // 推流编码参数（视频编码参数 + 音频编码设置），从子标签控件读取
        let video_encoder = self.video_encoder.read(cx).selected_value().copied().unwrap_or("libx264").to_string();
        let rate_control = self.rate_control.read(cx).selected_value().copied().unwrap_or("CBR").to_string();
        let keyframe_interval = self.keyframe_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(2))
            .unwrap_or(2);
        let cpu_preset = self.cpu_preset.read(cx).selected_value().copied().unwrap_or("medium").to_string();
        let video_profile = self.video_profile.read(cx).selected_value().copied().unwrap_or("main").to_string();
        let video_tune = self.video_tune.read(cx).selected_value().copied().unwrap_or("film").to_string();
        let x264_options = self.x264_options_input.as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let audio_encoder = self.audio_encoder.read(cx).selected_value().copied().unwrap_or("aac").to_string();
        let video_bitrate_kbps = self.video_bitrate_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(2500))
            .unwrap_or(2500);
        let audio_bitrate_kbps = self.audio_bitrate_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(48))
            .unwrap_or(48);
        let hw_preset = self.hw_preset.read(cx).selected_value().copied().unwrap_or("p4（默认）").to_string();
        let hw_tune = self.hw_tune.read(cx).selected_value().copied().unwrap_or("hq").to_string();
        // 录制设置（录制参数 + 视频编码参数 + 音频编码参数），从子标签控件读取
        let rec_format = self.rec_format.read(cx).selected_value().copied().unwrap_or("MP4").to_string();
        let rec_path = self.rec_path_input.as_ref().map(|i| i.read(cx).value().to_string()).unwrap_or_default();
        let rec_video_enc_mode = self.rec_video_enc_mode.read(cx).selected_value().copied().unwrap_or("自定义编码").to_string();
        let rec_audio_enc_mode = self.rec_audio_enc_mode.read(cx).selected_value().copied().unwrap_or("自定义编码").to_string();
        let rec_video_encoder = self.rec_video_encoder.read(cx).selected_value().copied().unwrap_or("libx264").to_string();
        let rec_rate_control = self.rec_rate_control.read(cx).selected_value().copied().unwrap_or("CBR").to_string();
        let rec_keyframe_interval = self.rec_keyframe_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(2))
            .unwrap_or(2);
        let rec_cpu_preset = self.rec_cpu_preset.read(cx).selected_value().copied().unwrap_or("medium").to_string();
        let rec_video_profile = self.rec_video_profile.read(cx).selected_value().copied().unwrap_or("main").to_string();
        let rec_video_tune = self.rec_video_tune.read(cx).selected_value().copied().unwrap_or("film").to_string();
        let rec_x264_options = self.rec_x264_options_input.as_ref()
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let rec_audio_encoder = self.rec_audio_encoder.read(cx).selected_value().copied().unwrap_or("aac").to_string();
        let rec_video_bitrate_kbps = self.rec_video_bitrate_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(2500))
            .unwrap_or(2500);
        let rec_audio_bitrate_kbps = self.rec_audio_bitrate_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(48))
            .unwrap_or(48);
        let rec_hw_preset = self.rec_hw_preset.read(cx).selected_value().copied().unwrap_or("p4（默认）").to_string();
        let rec_hw_tune = self.rec_hw_tune.read(cx).selected_value().copied().unwrap_or("hq").to_string();
        // 高级 · 自动重连
        let reconnect_enabled = self.reconnect_enabled;
        let reconnect_retries = self.reconnect_retries_input.as_ref()
            .map(|e| e.read(cx).value().trim().parse::<u32>().unwrap_or(3))
            .unwrap_or(3);
        let reconnect_interval = self.reconnect_interval_sel.read(cx)
            .selected_value().copied().unwrap_or("5").parse::<u32>().unwrap_or(5);
        let _lang = self.language.read(cx).selected_value().copied();
        // 外观样式：选中时已实时预览，保存时持久化到 prefs.json
        let chosen_theme = self.theme_sel.read(cx).selected_value().copied().unwrap_or("深色");
        let theme = super::theme::AppTheme::from_label(chosen_theme);
        super::theme::apply_theme(theme, cx);

        // 读取推流地址：系统地址（服务端下发/可编辑）写回 login.json，
        // 自定义地址（用户添加）独立持久化到 custom_push_urls.json，与登录态完全解耦。
        let mut system_entries: Vec<PushUrlEntry> = Vec::new();
        let mut custom_entries: Vec<PushUrlEntry> = Vec::new();
        for s in &self.streams {
            let v = if let Some(ent) = &s.url_input {
                ent.read(cx).value().to_string()
            } else {
                s.url.clone()
            };
            if s.is_custom {
                custom_entries.push(PushUrlEntry { provider: s.provider.clone(), url: v, is_custom: true });
            } else {
                system_entries.push(PushUrlEntry { provider: s.provider.clone(), url: v, is_custom: false });
            }
        }
        if let Some(app) = &self.main_app {
            let info = app.update(cx, |a, _cx| (
                a.account.clone(),
                a.token.clone(),
                a.active_room.as_ref().map(|r| r.id).unwrap_or(0),
                a.active_room.as_ref().map(|r| r.name.clone()).unwrap_or_default(),
                a.push_env.clone(),
            )).ok();
            if let Some((account, token, room_id, room_name, env)) = info {
                let push = PushUrls(system_entries);
                app.update(cx, |a, _cx| {
                    a.push_urls = push.clone();
                    a.custom_push_urls = custom_entries.clone();
                }).ok();
                super::config::save_custom_push_urls(&custom_entries);
                save_session_keep_layout(super::config::Session {
                    account, token, status: true,
                    room_id, room_name, env,
                    push_urls: push,
                    ..super::config::Session::default()
                });
            }
        }
    // 视频/音频输出设置（下次开播生效）；apply_* 内部已持久化到 Session。
    let (vw, vh, vfps) = {
        let r = self.video_res_sel.read(cx).selected_value().copied().unwrap_or("1280×720");
        let f = self.video_fps_sel.read(cx).selected_value().copied().unwrap_or("30 fps");
        let (w, h) = {
            let mut it = r.split('×');
            let w = it.next().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(1280);
            let h = it.next().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(720);
            (w, h)
        };
        let fps = if f.starts_with("60") { 60u32 } else { 30u32 };
        (w, h, fps)
    };
    let (asr, ach) = {
        let r = self.audio_sr_sel.read(cx).selected_value().copied().unwrap_or("44100 Hz");
        let c = self.audio_ch_sel.read(cx).selected_value().copied().unwrap_or("双声道");
        let sr = if r.starts_with("48000") { 48000u32 } else { 44100u32 };
        let ch = if c.starts_with("单") { 1u16 } else if c.starts_with("5.1") { 6u16 } else { 2u16 };
        (sr, ch)
    };
    if let Some(app) = &self.main_app {
        app.update(cx, move |a, _cx| {
            a.apply_video_settings(vw, vh, vfps);
            a.apply_audio_settings(asr, ach);
            a.apply_encoding_settings(
                video_encoder, rate_control, keyframe_interval,
                cpu_preset, video_profile, video_tune, x264_options,
                audio_encoder, video_bitrate_kbps, audio_bitrate_kbps,
                hw_preset, hw_tune,
            );
            a.apply_recording_settings(
                rec_format, rec_path, rec_video_enc_mode, rec_audio_enc_mode,
                rec_video_encoder, rec_rate_control, rec_keyframe_interval,
                rec_cpu_preset, rec_video_profile, rec_video_tune, rec_x264_options,
                rec_audio_encoder, rec_video_bitrate_kbps, rec_audio_bitrate_kbps,
                rec_hw_preset, rec_hw_tune,
            );
            a.apply_reconnect_settings(reconnect_enabled, reconnect_retries, reconnect_interval);
        }).ok();
    }
}

}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(_window, cx);
        let tab = self.tab;
        let crash = self.crash_recovery;
        let auto_s = self.auto_start;
        let auto_v = self.auto_vcam;
        let hw = self.hw_accel;

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(dlg_titlebar("\u{8bbe}\u{7f6e}", cx))
            .child(
                div().flex().flex_row().flex_1().overflow_hidden()
                    .child(
                        div().w(px(120.0)).flex_shrink_0().flex().flex_col().gap(px(1.0)).p(px(6.0))
                            .bg(rgb(BG_SECONDARY)).border_r_1().border_color(rgb(BORDER))
                            .child(nav_btn("外观", APPEARANCE_TAB, tab, cx))
                            .child(nav_btn("\u{76f4}\u{64ad}\u{8bbe}\u{7f6e}", 0, tab, cx))
                            .child(nav_btn("\u{5f55}\u{5236}\u{8bbe}\u{7f6e}", 1, tab, cx))
                            .child(nav_btn("音频", 4, tab, cx))
                            .child(nav_btn("画布", 5, tab, cx))
                            .child(nav_btn("\u{70ed}\u{952e}\u{8bbe}\u{7f6e}", 2, tab, cx))
                            .child(nav_btn("\u{901a}\u{7528}\u{8bbe}\u{7f6e}", 3, tab, cx))
                            .child(nav_btn("\u{9ad8}\u{7ea7}", 6, tab, cx))
                    )
                    .child(
                        div().flex_1().flex().flex_col().p(px(16.0)).overflow_hidden()
                            .child(if tab == 0 {
                                div().flex().flex_col().gap(px(10.0))
                                    .child(
                                        div().flex().flex_row().gap(px(2.0)).border_b_1().border_color(rgb(BORDER)).pb(px(10.0)).mb(px(4.0))
                                            .child(subtab_btn("推流设置", 0, self.stream_subtab, cx))
                                            .child(subtab_btn("视频编码参数", 1, self.stream_subtab, cx))
                                            .child(subtab_btn("音频编码参数", 2, self.stream_subtab, cx))
                                    )
                                    .child(match self.stream_subtab {
                                        0 => stream_push_tab(self.streams.clone(), cx),
                                        1 => {
                                            let is_sw = {
                                                let v = self.video_encoder.read(cx).selected_value().copied().unwrap_or("libx264");
                                                v == "libx264" || v == "libx265"
                                            };
                                            stream_video_tab(
                                                &self.video_encoder, &self.video_res_sel, &self.rate_control,
                                                self.video_bitrate_input.as_ref().unwrap().clone(),
                                                self.keyframe_input.as_ref().unwrap().clone(),
                                                &self.cpu_preset, &self.video_profile, &self.video_tune,
                                                self.x264_options_input.as_ref().unwrap().clone(),
                                                &self.hw_preset, &self.hw_tune,
                                                is_sw, cx,
                                            )
                                        }
                                        2 => stream_audio_tab(&self.audio_encoder, self.audio_bitrate_input.as_ref().unwrap().clone(), cx),
                                        _ => div().into_any_element(),
                                    })
                                    .into_any_element()
                            } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == 1 {
                                div().flex().flex_col().gap(px(10.0))
                                    .child(
                                        div().flex().flex_row().gap(px(2.0)).border_b_1().border_color(rgb(BORDER)).pb(px(10.0)).mb(px(4.0))
                                            .child(rec_subtab_btn("录制参数", 0, self.rec_subtab, cx))
                                            .child(rec_subtab_btn("视频编码参数", 1, self.rec_subtab, cx))
                                            .child(rec_subtab_btn("音频编码参数", 2, self.rec_subtab, cx))
                                    )
                                    .child(match self.rec_subtab {
                                        0 => rec_params_tab(&self.rec_format, self.rec_path_input.as_ref().unwrap().clone(), cx),
                                        1 => {
                                            let is_sw = {
                                                let v = self.rec_video_encoder.read(cx).selected_value().copied().unwrap_or("libx264");
                                                v == "libx264" || v == "libx265"
                                            };
                                            let use_live = self.rec_video_enc_mode.read(cx).selected_value().copied().unwrap_or("自定义编码") == "使用直播编码器";
                                            rec_video_tab(use_live, &self.rec_video_enc_mode, &self.rec_video_encoder, &self.video_res_sel,
                                                &self.rec_rate_control, self.rec_video_bitrate_input.as_ref().unwrap().clone(),
                                                self.rec_keyframe_input.as_ref().unwrap().clone(), &self.rec_cpu_preset, &self.rec_video_profile,
                                                &self.rec_video_tune, self.rec_x264_options_input.as_ref().unwrap().clone(), &self.rec_hw_preset, &self.rec_hw_tune, is_sw, cx)
                                        }
                                        2 => {
                                            let use_live = self.rec_audio_enc_mode.read(cx).selected_value().copied().unwrap_or("自定义编码") == "使用直播编码器";
                                            rec_audio_tab(use_live, &self.rec_audio_enc_mode, &self.rec_audio_encoder, self.rec_audio_bitrate_input.as_ref().unwrap().clone(), cx)
                                        }
                                        _ => div().into_any_element(),
                                    })
                                    .into_any_element()
                            } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == 2 { hotkey_tab(self.hotkeys.clone()) } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == 3 { general_tab(&self.language, crash, auto_s, auto_v, hw, cx) } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == 4 { audio_tab(&self.audio_sr_sel, &self.audio_ch_sel, cx) } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == 5 { video_tab(&self.video_res_sel, &self.video_fps_sel, cx) } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == 6 { advanced_tab(self.reconnect_enabled, self.reconnect_retries_input.as_ref().unwrap(), &self.reconnect_interval_sel, cx) } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(if tab == APPEARANCE_TAB { appearance_tab(&self.theme_sel, cx) } else { div().h(px(0.0)).overflow_hidden().into_any_element() })
                            .child(div().flex_1())
                            .child(
                                div().flex().items_center().justify_end().gap(px(8.0)).pt(px(12.0)).border_t_1().border_color(rgb(BORDER))
                                    .child(cancel_btn(self.initial_theme, cx))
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
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { v.tab = tab; cx.notify(); }))
        .into_any_element()
}

fn sec_title(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_MUTED)).pb(px(4.0)).border_b_1().border_color(rgb(BORDER)).child(text.to_string())
}

fn opt_label(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(text.to_string())
}

// 半宽双列：左标签+控件 | 右标签+控件（用于视频编码参数两列网格）
fn pair_row<L: IntoElement, R: IntoElement>(
    l_label: &str,
    l_node: L,
    r_label: &str,
    r_node: R,
) -> impl IntoElement {
    div().flex().flex_row().gap(px(12.0))
        .child(
            div().flex_1().flex().flex_col().gap(px(4.0))
                .child(opt_label(l_label))
                .child(l_node)
        )
        .child(
            div().flex_1().flex().flex_col().gap(px(4.0))
                .child(opt_label(r_label))
                .child(r_node)
        )
}

fn toggle_btn(label: &str, active: bool, cx: &mut Context<SettingsWindow>, f: impl Fn(&mut SettingsWindow) + 'static) -> AnyElement {
    div().px(px(12.0)).py(px(6.0)).rounded_sm()
        .bg(if active { rgb(ACCENT) } else { rgb(BG_INPUT) })
        .border_1().border_color(if active { rgb(ACCENT) } else { rgb(BORDER) })
        .text_color(if active { rgb(0xffffff) } else { rgb(TEXT_SECONDARY) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { f(v); cx.notify(); }))
        .into_any_element()
}

fn cancel_btn(initial_theme: super::theme::AppTheme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{53d6}\u{6d88}")
        .on_mouse_down(MouseButton::Left, cx.listener(move |_v, _e, w, cx| {
            // 取消仅定向回滚已实时预览的主题，其余 tab 维持「取消即丢弃」
            super::theme::preview_theme(initial_theme, cx);
            w.remove_window();
        }))
        .into_any_element()
}

fn save_btn(cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("\u{4fdd}\u{5b58}")
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, w, cx| { v.save(w, cx); cx.notify(); w.remove_window(); }))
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
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { f(v); cx.notify(); }))
        .into_any_element()
}

// ── Tab 0: Stream ──

// ── 编码器候选 / 速率控制 / 预设 等静态枚举（非 live 构建给静态候选，推流启动再校验）──
const VIDEO_ENCODERS: &[&'static str] = &[
    "libx264", "libx265",
    "h264_nvenc", "hevc_nvenc",
    "h264_qsv", "hevc_qsv",
    "h264_amf",
    "h264_mf", "h264_videotoolbox",
];
const RATE_CONTROLS: &[&'static str] = &["CBR", "ABR", "VBR", "CRF"];
const CPU_PRESETS: &[&'static str] = &[
    "ultrafast", "superfast", "veryfast", "faster", "fast",
    "medium", "slow", "slower", "veryslow",
];
const VIDEO_PROFILES: &[&'static str] = &["baseline", "main", "high"];
const VIDEO_TUNES: &[&'static str] = &[
    "film", "animation", "grain", "stillimage", "fastdecode", "zerolatency",
];
const AUDIO_ENCODERS: &[&'static str] = &["aac"];
const HW_PRESETS: &[&'static str] = &[
    "p1（最快）", "p2", "p3", "p4（默认）", "p5", "p6", "p7（最佳画质）",
];
const HW_TUNES: &[&'static str] = &["hq", "ll（低延迟）", "ull（超低延迟）", "lossless"];
// 录制编码模式：自定义编码（录制独立编码）/ 使用直播编码器（不二次编码，直接封装直播输出流）
const REC_ENC_MODES: &[&'static str] = &["自定义编码", "使用直播编码器"];
// 自动重连间隔（秒）候选
const RECONNECT_INTERVALS: &[&'static str] = &["1", "3", "5", "10", "15", "30", "60"];

/// 读取启动后台探测写入的编码器缓存（打开级：已验证硬件真实存在）。
/// 在 `#[cfg(feature = "live")]` 下从 %APPDATA%/firepush/config/encoders_cache.json 读取；
/// 缓存缺失/损坏则回退静态候选，保证下拉始终可用。
#[cfg(feature = "live")]
use crate::streaming::probe::EncodersCache;

#[cfg(feature = "live")]
fn read_encoders_cache() -> Option<EncodersCache> {
    let path = crate::pcpush_ui::config::encoders_cache_path()?;
    let s = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<EncodersCache>(&s).ok()
}

/// 视频编码器下拉项：读启动探测缓存，只保留本机真能打开的编码器。
/// 缓存缺失/为空（如冷启动尚未探测完，或 ffmpeg 不可用）则回退静态候选。
#[cfg(feature = "live")]
fn probe_video_encoders() -> Vec<&'static str> {
    match read_encoders_cache() {
        Some(c) if !c.video.is_empty() => {
            let set: std::collections::HashSet<&str> =
                c.video.iter().map(|s| s.as_str()).collect();
            VIDEO_ENCODERS.iter().copied().filter(|e| set.contains(e)).collect()
        }
        _ => VIDEO_ENCODERS.to_vec(),
    }
}

#[cfg(not(feature = "live"))]
fn probe_video_encoders() -> Vec<&'static str> {
    VIDEO_ENCODERS.to_vec()
}

/// 同 `probe_video_encoders`，针对音频编码器。
#[cfg(feature = "live")]
fn probe_audio_encoders() -> Vec<&'static str> {
    match read_encoders_cache() {
        Some(c) if !c.audio.is_empty() => {
            let set: std::collections::HashSet<&str> =
                c.audio.iter().map(|s| s.as_str()).collect();
            AUDIO_ENCODERS.iter().copied().filter(|e| set.contains(e)).collect()
        }
        _ => AUDIO_ENCODERS.to_vec(),
    }
}

#[cfg(not(feature = "live"))]
fn probe_audio_encoders() -> Vec<&'static str> {
    AUDIO_ENCODERS.to_vec()
}

/// 在候选列表中按当前值求索引（找不到回退 0），用于初始化下拉选中项。
fn idx_of(list: &[&'static str], val: &str) -> usize {
    list.iter().position(|x| *x == val).unwrap_or(0)
}

/// 推流设置内的 3 个顶部子标签切换按钮。
fn subtab_btn(label: &str, idx: usize, current: usize, cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(12.0)).py(px(6.0)).rounded_sm()
        .bg(if idx == current { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
        .text_color(if idx == current { rgb(ACCENT) } else { rgb(TEXT_MUTED) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { v.stream_subtab = idx; cx.notify(); }))
        .into_any_element()
}

/// 录制设置内的 3 个顶部子标签切换按钮（写入 rec_subtab）。
fn rec_subtab_btn(label: &str, idx: usize, current: usize, cx: &mut Context<SettingsWindow>) -> AnyElement {
    div().px(px(12.0)).py(px(6.0)).rounded_sm()
        .bg(if idx == current { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
        .text_color(if idx == current { rgb(ACCENT) } else { rgb(TEXT_MUTED) })
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { v.rec_subtab = idx; cx.notify(); }))
        .into_any_element()
}

// ── Tab 0 · 子标签1：推流地址（仅地址管理，编码项已移出）──
fn stream_push_tab(
    streams: Vec<StreamItem>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(
            div().flex().flex_col().gap(px(6.0))
                .children(streams.iter().enumerate().map(|(_idx, s)| {
                    let sid = s.id.clone();
                    let copy_ent = s.url_input.clone();
                    let copy_url = s.url.clone();
                    div().flex().flex_row().items_center().gap(px(5.0))
                        .child(
                            div().flex_shrink_0().text_xs().text_color(rgb(TEXT_MUTED))
                                .child(s.label.clone())
                        )
                        .child(
                            if let Some(ref ent) = s.url_input {
                                Input::new(ent).into_any_element()
                            } else {
                                div().into_any_element()
                            }
                        )
                        .child(div().text_xs().text_color(rgb(0x21a366)).child("● 正常"))
                        .child(
                            div().px(px(8.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("复制")
                                .on_mouse_down(MouseButton::Left, cx.listener(move |_v, _e, _w, cx| {
                                    let text = copy_ent.as_ref()
                                        .map(|ent| ent.read(cx).value().to_string())
                                        .unwrap_or_else(|| copy_url.clone());
                                    if !text.is_empty() {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                    }
                                }))
                        )
                        .child(
                            div().px(px(6.0)).py(px(2.0)).rounded_sm()
                                .text_color(rgb(BG_DANGER)).text_xs().cursor_pointer().child("×")
                                .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                                    v.streams.retain(|x| x.id != sid);
                                    cx.notify();
                                }))
                        )
                }))
                .child(
                    div().px(px(10.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer()
                        .child("+ 添加自定义推流")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                            let next = v.streams.iter()
                                .filter_map(|s| s.label.strip_prefix("推流").and_then(|n| n.parse::<usize>().ok()))
                                .max()
                                .map(|m| m + 1)
                                .unwrap_or(1);
                            v.streams.push(StreamItem { id: gen_id(), label: format!("推流{}", next), url: String::new(), url_input: None, provider: String::new(), is_custom: true });
                            cx.notify();
                        }))
                )
        )
        .into_any_element()
}

// ── Tab 0 · 子标签2：视频编码参数（OBS 风格）──
fn stream_video_tab(
    enc: &Entity<SelectState<Vec<&'static str>>>,
    res: &Entity<SelectState<Vec<&'static str>>>,
    rc: &Entity<SelectState<Vec<&'static str>>>,
    bitrate_ent: Entity<InputState>,
    kf_ent: Entity<InputState>,
    cp: &Entity<SelectState<Vec<&'static str>>>,
    prof: &Entity<SelectState<Vec<&'static str>>>,
    tune: &Entity<SelectState<Vec<&'static str>>>,
    x264_ent: Entity<InputState>,
    hw_preset: &Entity<SelectState<Vec<&'static str>>>,
    hw_tune: &Entity<SelectState<Vec<&'static str>>>,
    is_sw: bool,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let mut body = div().flex().flex_col().gap(px(10.0))
        // 行1：编码器 | 输出分辨率
        .child(pair_row(
            "编码器", Select::new(enc).menu_width(px(220.0)),
            "输出分辨率", Select::new(res),
        ))
        // 行2：码率 | 速率控制
        .child(pair_row(
            "码率 (kbps)", Input::new(&bitrate_ent),
            "速率控制", Select::new(rc).menu_width(px(100.0)),
        ));
    if is_sw {
        body = body
            // 行3：关键帧间隔 | CPU 使用预设
            .child(pair_row(
                "关键帧间隔 (0=自动)", Input::new(&kf_ent),
                "CPU 使用预设", Select::new(cp).menu_width(px(120.0)),
            ))
            // 行4：profile | tune
            .child(pair_row(
                "profile", Select::new(prof).menu_width(px(100.0)),
                "tune", Select::new(tune).menu_width(px(120.0)),
            ))
            // 行5：x264 选项（整行）
            .child(
                div().flex().flex_col().gap(px(4.0))
                    .child(opt_label("x264 选项（空格分隔键值，置于末尾）"))
                    .child(Input::new(&x264_ent))
            );
    } else {
        body = body
            // 行3：关键帧间隔 | 预设（硬件）
            .child(pair_row(
                "关键帧间隔 (0=自动)", Input::new(&kf_ent),
                "预设（硬件）", Select::new(hw_preset).menu_width(px(140.0)),
            ))
            // 行4：调优（tune） | （空）
            .child(pair_row(
                "调优（tune）", Select::new(hw_tune).menu_width(px(140.0)),
                "", div(),
            ))
            .child(
                div().flex().flex_col().gap(px(4.0))
                    .child(div().text_xs().text_color(rgb(0xb9782f)).child("硬件编码器无 CPU 预设 / profile / tune(x264) / x264 选项，显示各家专属项。"))
            );
    }
    body.into_any_element()
}

// ── Tab 0 · 子标签3：音频编码设置 ──
fn stream_audio_tab(
    enc: &Entity<SelectState<Vec<&'static str>>>,
    bitrate_ent: Entity<InputState>,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        // 编码器 | 码率，各占一半
        .child(pair_row(
            "编码器", Select::new(enc).menu_width(px(120.0)),
            "码率 (kbps)", Input::new(&bitrate_ent),
        ))
        .into_any_element()
}

// ── Tab 6 · 高级：自动重连（紧凑单行）──
fn advanced_tab(
    reconnect_enabled: bool,
    retries_ent: &Entity<InputState>,
    interval_sel: &Entity<SelectState<Vec<&'static str>>>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let sw = div().w(px(36.0)).h(px(18.0)).rounded_full().flex().items_center()
        .bg(if reconnect_enabled { rgb(ACCENT) } else { rgb(BORDER) })
        .cursor_pointer()
        .child(div().size(px(14.0)).rounded_full().bg(rgb(0xffffff)).ml(px(if reconnect_enabled { 18.0 } else { 2.0 })))
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { v.reconnect_enabled = !v.reconnect_enabled; cx.notify(); }));
    let dim = if reconnect_enabled { 1.0 } else { 0.4 };
    div().flex().flex_row().items_center().gap(px(12.0))
        .child(opt_label("自动重连"))
        .child(sw)
        .child(
            div().flex().flex_row().items_center().gap(px(6.0)).opacity(dim)
                .child(opt_label("重连次数"))
                .child(div().w(px(64.0)).child(Input::new(retries_ent)))
                .child(opt_label("重连间隔(秒)"))
                .child(div().w(px(90.0)).child(Select::new(interval_sel).menu_width(px(90.0))))
        )
        .into_any_element()
}

#[allow(dead_code)]
fn stream_tab(
    streams: Vec<StreamItem>,
    enc: &Entity<SelectState<Vec<&'static str>>>,
    res: &Entity<SelectState<Vec<&'static str>>>,
    fps: &Entity<SelectState<Vec<&'static str>>>,
    bitrate_ent: Entity<InputState>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(sec_title("\u{63a8}\u{6d41}\u{5730}\u{5740}"))
        .child(
            div().flex().flex_col().gap(px(6.0))
                .children(streams.iter().enumerate().map(|(_idx, s)| {
                    let sid = s.id.clone();
                    let copy_ent = s.url_input.clone();
                    let copy_url = s.url.clone();
                    div().flex().flex_row().items_center().gap(px(5.0))
                        .child(
                            div().flex_shrink_0().text_xs().text_color(rgb(TEXT_MUTED))
                                .child(s.label.clone())
                        )
                        .child(
                            if let Some(ref ent) = s.url_input {
                                Input::new(ent).into_any_element()
                            } else {
                                div().into_any_element()
                            }
                        )
                        .child(
                            div().px(px(8.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                                .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("\u{590d}\u{5236}")
                                .on_mouse_down(MouseButton::Left, cx.listener(move |_v, _e, _w, cx| {
                                    let text = copy_ent.as_ref()
                                        .map(|ent| ent.read(cx).value().to_string())
                                        .unwrap_or_else(|| copy_url.clone());
                                    if !text.is_empty() {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                    }
                                }))
                        )
                        .child(
                            div().px(px(6.0)).py(px(2.0)).rounded_sm()
                                .text_color(rgb(BG_DANGER)).text_xs().cursor_pointer().child("\u{d7}")
                                .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                                    v.streams.retain(|x| x.id != sid);
                                    cx.notify();
                                }))
                        )
                }))
                .child(
                    div().px(px(10.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
                        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer()
                        .child("+ \u{6dfb}\u{52a0}\u{63a8}\u{6d41}\u{5730}\u{5740}")
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                            let next = v.streams.iter()
                                .filter_map(|s| s.label.strip_prefix("推流").and_then(|n| n.parse::<usize>().ok()))
                                .max()
                                .map(|m| m + 1)
                                .unwrap_or(1);
                            v.streams.push(StreamItem { id: gen_id(), label: format!("推流{}", next), url: String::new(), url_input: None, provider: String::new(), is_custom: true });
                            cx.notify();
                        }))
                )
        )
        .child(div().pt(px(8.0)).child(sec_title("\u{7f16}\u{7801}\u{53c2}\u{6570}")))
        .child(
            div().flex().flex_row().gap(px(12.0))
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{7f16}\u{7801}\u{683c}\u{5f0f}"))
                        .child(Select::new(enc))
                )
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{8f93}\u{51fa}\u{5206}\u{8fa8}\u{7387}"))
                        .child(Select::new(res))
                )
        )
        .child(
            div().flex().flex_row().gap(px(12.0))
                .child(
                    div().flex_1().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{5e27}\u{7387}"))
                        .child(Select::new(fps))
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

fn rec_params_tab(
    rec_fmt: &Entity<SelectState<Vec<&'static str>>>,
    rec_path_ent: Entity<InputState>,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(
            div().flex().flex_col().gap(px(8.0))
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("\u{5f55}\u{5236}\u{683c}\u{5f0f}"))
                        .child(Select::new(rec_fmt))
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
        )
        .into_any_element()
}

/// 录制设置 · 子标签1：视频编码参数。顶部固定「编码设置」项；
/// 选「使用直播编码器」时隐藏全部编码参数，仅提示封装来源。
fn rec_video_tab(
    use_live: bool,
    enc_mode: &Entity<SelectState<Vec<&'static str>>>,
    enc: &Entity<SelectState<Vec<&'static str>>>,
    res: &Entity<SelectState<Vec<&'static str>>>,
    rc: &Entity<SelectState<Vec<&'static str>>>,
    bitrate_ent: Entity<InputState>,
    kf_ent: Entity<InputState>,
    cp: &Entity<SelectState<Vec<&'static str>>>,
    prof: &Entity<SelectState<Vec<&'static str>>>,
    tune: &Entity<SelectState<Vec<&'static str>>>,
    x264_ent: Entity<InputState>,
    hw_preset: &Entity<SelectState<Vec<&'static str>>>,
    hw_tune: &Entity<SelectState<Vec<&'static str>>>,
    is_sw: bool,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let mut body = div().flex().flex_col().gap(px(10.0))
        // 编码设置（始终显示）
        .child(div().flex().flex_col().gap(px(4.0))
            .child(opt_label("\u{7f16}\u{7801}\u{8bbe}\u{7f6e}"))
            .child(Select::new(enc_mode).menu_width(px(160.0))));
    if use_live {
        body = body.child(
            div().flex().flex_col().gap(px(4.0))
                .child(div().text_xs().text_color(rgb(TEXT_MUTED))
                    .child("\u{5f55}\u{5236}\u{5c01}\u{88c5}\u{6570}\u{636e}\u{5c06}\u{6765}\u{6e90}\u{4e8e}\u{76f4}\u{64ad}\u{8f6c}\u{7801}\u{8f93}\u{51fa}\u{7684}\u{6570}\u{636e}\u{3002}"))
        );
        return body.into_any_element();
    }
    body = body
        // 行1：编码器 | 输出分辨率
        .child(pair_row(
            "\u{7f16}\u{7801}\u{5668}", Select::new(enc).menu_width(px(220.0)),
            "\u{8f93}\u{51fa}\u{5206}\u{8fa3}\u{7387}", Select::new(res),
        ))
        // 行2：码率 | 速率控制
        .child(pair_row(
            "\u{7801}\u{7387} (kbps)", Input::new(&bitrate_ent),
            "\u{901f}\u{7387}\u{63a7}\u{5236}", Select::new(rc).menu_width(px(100.0)),
        ));
    if is_sw {
        body = body
            // 行3：关键帧间隔 | CPU 使用预设
            .child(pair_row(
                "\u{5173}\u{952e}\u{5e27}\u{95f4}\u{9694} (0=\u{81ea}\u{52a8})", Input::new(&kf_ent),
                "CPU \u{4f7f}\u{7528}\u{9884}\u{8bbe}", Select::new(cp).menu_width(px(120.0)),
            ))
            // 行4：profile | tune
            .child(pair_row(
                "profile", Select::new(prof).menu_width(px(100.0)),
                "tune", Select::new(tune).menu_width(px(120.0)),
            ))
            // 行5：x264 选项（整行）
            .child(
                div().flex().flex_col().gap(px(4.0))
                    .child(opt_label("x264 \u{9009}\u{9879}\u{ff08}\u{7a7a}\u{683c}\u{5206}\u{9694}\u{952e}\u{503c}\u{ff0c}\u{7f6e}\u{4e8e}\u{672b}\u{5c3e}\u{ff09}"))
                    .child(Input::new(&x264_ent))
            );
    } else {
        body = body
            // 行3：关键帧间隔 | 预设（硬件）
            .child(pair_row(
                "\u{5173}\u{952e}\u{5e27}\u{95f4}\u{9694} (0=\u{81ea}\u{52a8})", Input::new(&kf_ent),
                "\u{9884}\u{8bbe}\u{ff08}\u{786c}\u{4ef6}\u{ff09}", Select::new(hw_preset).menu_width(px(140.0)),
            ))
            // 行4：调优（tune） | （空）
            .child(pair_row(
                "\u{8c03}\u{4f18}\u{ff08}tune\u{ff09}", Select::new(hw_tune).menu_width(px(140.0)),
                "", div(),
            ))
            .child(
                div().flex().flex_col().gap(px(4.0))
                    .child(div().text_xs().text_color(rgb(0xb9782f)).child("\u{786c}\u{4ef6}\u{7f16}\u{7801}\u{5668}\u{65e0} CPU \u{9884}\u{8bbe} / profile / tune(x264) / x264 \u{9009}\u{9879}\u{ff0c}\u{663e}\u{793a}\u{5404}\u{5bb6}\u{4e13}\u{5c5e}\u{9879}\u{3002}"))
            );
    }
    body.into_any_element()
}

/// 录制设置 · 子标签2：音频编码参数。顶部固定「编码设置」项；
/// 选「使用直播编码器」时隐藏全部编码参数，仅提示封装来源。
fn rec_audio_tab(
    use_live: bool,
    enc_mode: &Entity<SelectState<Vec<&'static str>>>,
    enc: &Entity<SelectState<Vec<&'static str>>>,
    bitrate_ent: Entity<InputState>,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let mut body = div().flex().flex_col().gap(px(10.0))
        .child(div().flex().flex_col().gap(px(4.0))
            .child(opt_label("\u{7f16}\u{7801}\u{8bbe}\u{7f6e}"))
            .child(Select::new(enc_mode).menu_width(px(160.0))));
    if use_live {
        body = body.child(
            div().flex().flex_col().gap(px(4.0))
                .child(div().text_xs().text_color(rgb(TEXT_MUTED))
                    .child("\u{5f55}\u{5236}\u{5c01}\u{88c5}\u{6570}\u{636e}\u{5c06}\u{6765}\u{6e90}\u{4e8e}\u{76f4}\u{64ad}\u{8f6c}\u{7801}\u{8f93}\u{51fa}\u{7684}\u{6570}\u{636e}\u{3002}"))
        );
        return body.into_any_element();
    }
    body = body.child(pair_row(
        "\u{7f16}\u{7801}\u{5668}", Select::new(enc).menu_width(px(120.0)),
        "\u{7801}\u{7387} (kbps)", Input::new(&bitrate_ent),
    ));
    body.into_any_element()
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

// ── Tab 7: Appearance（外观）──

fn appearance_tab(
    theme: &Entity<SelectState<Vec<&'static str>>>,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(sec_title("外观"))
        .child(
            div().flex().flex_col().gap(px(4.0))
                .child(opt_label("样式"))
                .child(Select::new(theme).menu_width(px(100.0)))
        )
        .into_any_element()
}

// ── Tab 3: General ──

fn general_tab(
    lang: &Entity<SelectState<Vec<&'static str>>>,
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
                .child(Select::new(lang).menu_width(px(100.0)))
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

// ── Tab 4: Audio (混音输出) ──

fn audio_tab(
    sr: &Entity<SelectState<Vec<&'static str>>>,
    ch: &Entity<SelectState<Vec<&'static str>>>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(sec_title("混音输出"))
        .child(
            div().flex().flex_col().gap(px(8.0))
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("混音采样率"))
                        .child(Select::new(sr))
                )
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("声道数"))
                        .child(Select::new(ch))
                )
        )
        .into_any_element()
}

// ── Tab 5: Video (视频输出) ──

fn video_tab(
    res: &Entity<SelectState<Vec<&'static str>>>,
    fps: &Entity<SelectState<Vec<&'static str>>>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    div().flex().flex_col().gap(px(10.0))
        .child(sec_title("画布输出"))
        .child(
            div().flex().flex_col().gap(px(8.0))
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("画布分辨率 (开播生效)"))
                        .child(Select::new(res))
                )
                .child(
                    div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("帧率"))
                        .child(Select::new(fps))
                )
        )
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("提示：修改后下次开播生效，不影响当前直播。"))
        .into_any_element()
}


#[cfg(test)]
mod tests {
    use crate::pcpush_ui::config::token_is_expired;

    // token_is_expired：过期 token 应返回 true；非法 token 一律视为过期（安全侧）。
    #[test]
    fn expired_token_detected() {
        // exp 在 2020 年，早已过期
        let old = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ4IiwiaWF0IjoxNTc3ODM2MjY4LCJleHAiOjE1Nzc5MjI2Njh9.x";
        assert!(token_is_expired(old), "expired token must be detected");
        // 非法 token 视为过期
        assert!(token_is_expired("not-a-jwt"), "malformed token treated as expired");
    }
}
