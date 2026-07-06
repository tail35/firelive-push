use gpui::*;
use gpui::StatefulInteractiveElement as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::StyledExt as _;
use super::types::*;

// ════════════ PCPUSH THEME CONSTANTS ════════════
// 严格对应 pcpush src/styles/global.css 的 CSS 变量
const BG_PRIMARY:    u32 = 0x1a1a2e;
const BG_SECONDARY:  u32 = 0x16213e;
const BG_PANEL:      u32 = 0x0f1629;
const BG_INPUT:      u32 = 0x1e2a4a;
const BG_HOVER:      u32 = 0x2a3a5c;
const BG_ACTIVE:     u32 = 0x3a4a6c;
const BG_DANGER:     u32 = 0xe74c3c;
const BG_SUCCESS:    u32 = 0x2ecc71;
const BG_WARNING:    u32 = 0xf39c12;

const TEXT_PRIMARY:  u32 = 0xecf0f1;
const TEXT_SECONDARY:u32 = 0xbdc3c7;
const TEXT_MUTED:    u32 = 0x7f8c8d;

const BORDER:        u32 = 0x2c3e6b;
const BORDER_ACTIVE: u32 = 0x3498db;
const ACCENT:        u32 = 0x3498db;

const TITLEBAR_H:    f32 = 36.0;
const STATUSBAR_H:   f32 = 25.0;
const BOTTOMBAR_H:   f32 = 180.0;
const RIGHT_W:       f32 = 300.0;

// 源类型颜色 (对应 pcpush TYPE_COLORS)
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

pub struct PcpushApp {
    right_width: f32,
    bottom_height: f32,
    is_streaming: bool,
    is_recording: bool,
    is_logged_in: bool,
    user_name: String,
    show_user_menu: bool,
    show_dialog: String,
    active_room: Option<String>,
    chat_tab: u8,
    scenes: Vec<PcpushScene>,
    active_scene_id: String,
    active_source_id: Option<String>,
    messages: Vec<ChatMessage>,
    announcement: String,
    online: usize,
    msg_count: usize,
    stream_n: usize,
    total_n: usize,
    cpu: f64,
    mem: f64,
    fps_drop: u32,
    stream_dur: String,
    record_dur: String,
    login_email: String,
    login_pwd: String,
    reg_name: String,
    reg_email: String,
    reg_pwd: String,
    reg_pwd2: String,
    settings_server: String,
    settings_key: String,
    settings_bitrate: String,
    settings_fps: String,
    settings_w: String,
    settings_h: String,
    room_search: String,
    chat_input: String,
}

impl PcpushApp {
    pub fn new(_cx: &mut App) -> Self { Self {
        right_width: RIGHT_W, bottom_height: BOTTOMBAR_H,
        is_streaming: false, is_recording: false,
        is_logged_in: false, user_name: String::new(),
        show_user_menu: false, show_dialog: String::new(),
        active_room: None, chat_tab: 0,
        scenes: vec![
            PcpushScene{id:"s1".into(),name:"场景 1".into(),sources:vec![
                PcpushSource{id:"src1".into(),name:"摄像头".into(),source_type:SourceType::Camera,visible:true,locked:false,x:0.0,y:0.0,width:640,height:480,config:serde_json::Value::Null},
                PcpushSource{id:"src2".into(),name:"屏幕采集".into(),source_type:SourceType::Screen,visible:true,locked:true,x:0.0,y:0.0,width:1920,height:1080,config:serde_json::Value::Null},
            ]},
            PcpushScene{id:"s2".into(),name:"场景 2".into(),sources:vec![]},
        ],
        active_scene_id:"s1".into(), active_source_id:Some("src1".into()),
        messages:vec![
            ChatMessage{id:"m1".into(),msg_type:MessageType::Notice,user:"系统".into(),content:"欢迎来到直播间！".into(),time:"12:30".into()},
            ChatMessage{id:"m2".into(),msg_type:MessageType::Chat,user:"观众001".into(),content:"主播好！".into(),time:"12:31".into()},
            ChatMessage{id:"m3".into(),msg_type:MessageType::Chat,user:"观众002".into(),content:"画质清晰".into(),time:"12:32".into()},
        ],
        announcement:String::new(), online:128, msg_count:3,
        stream_n:0, total_n:2, cpu:0.0, mem:0.0, fps_drop:0,
        stream_dur:"00:00:00".into(), record_dur:"00:00:00".into(),
        login_email:String::new(), login_pwd:String::new(),
        reg_name:String::new(), reg_email:String::new(), reg_pwd:String::new(), reg_pwd2:String::new(),
        settings_server:"rtmp://live.example.com/live".into(), settings_key:String::new(),
        settings_bitrate:"4000".into(), settings_fps:"30".into(),
        settings_w:"1920".into(), settings_h:"1080".into(),
        room_search:String::new(), chat_input:String::new(),
    }}

    fn toggle_stream(&mut self){self.is_streaming=!self.is_streaming;}
    fn toggle_record(&mut self){self.is_recording=!self.is_recording;}
    fn add_scene(&mut self){
        let i=self.scenes.len()+1;
        self.scenes.push(PcpushScene{id:format!("s{}",i),name:format!("场景 {}",i),sources:vec![]});
    }
    fn del_scene(&mut self){
        if self.scenes.len()<=1{return;}
        self.scenes.retain(|s|s.id!=self.active_scene_id);
        self.active_scene_id=self.scenes[0].id.clone();
    }
    fn add_source(&mut self){
        for sc in &mut self.scenes{
            if sc.id==self.active_scene_id{
                let n=sc.sources.len()+1;
                sc.sources.push(PcpushSource{id:format!("src{}",n+10),name:format!("新源 {}",n),source_type:SourceType::Camera,visible:true,locked:false,x:0.0,y:0.0,width:640,height:480,config:serde_json::Value::Null});
                break;
            }
        }
    }
    fn del_source(&mut self){
        if let Some(ref aid)=self.active_source_id.clone(){
            for sc in &mut self.scenes{
                if sc.id==self.active_scene_id{sc.sources.retain(|s|s.id!=*aid);break;}
            }
            self.active_source_id=None;
        }
    }
    fn toggle_vis(&mut self,id:&str){
        for sc in &mut self.scenes{
            if sc.id==self.active_scene_id{
                for s in &mut sc.sources{if s.id==id{s.visible=!s.visible;break;}}
                break;
            }
        }
    }
    fn toggle_lock(&mut self,id:&str){
        for sc in &mut self.scenes{
            if sc.id==self.active_scene_id{
                for s in &mut sc.sources{if s.id==id{s.locked=!s.locked;break;}}
                break;
            }
        }
    }
    fn send_msg(&mut self){
        if !self.chat_input.is_empty(){
            let txt=self.chat_input.clone();
            self.messages.push(ChatMessage{id:format!("m{}",self.messages.len()+1),msg_type:MessageType::Chat,user:"我".into(),content:txt,time:"12:33".into()});
            self.msg_count+=1;
            self.chat_input.clear();
        }
    }
    fn send_announce(&mut self){if !self.chat_input.is_empty(){self.announcement=self.chat_input.clone();self.chat_input.clear();}}
    fn do_login(&mut self){
        if !self.login_email.is_empty() && !self.login_pwd.is_empty(){
            self.is_logged_in=true;self.user_name=self.login_email.clone();self.show_dialog.clear();
        }
    }
    fn do_register(&mut self){
        if !self.reg_name.is_empty()&&!self.reg_email.is_empty()&&self.reg_pwd==self.reg_pwd2&&!self.reg_pwd.is_empty(){
            self.is_logged_in=true;self.user_name=self.reg_name.clone();self.show_dialog.clear();
        }
    }
    fn save_settings(&mut self){self.show_dialog.clear();}
}

impl Render for PcpushApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dlg=self.show_dialog.clone();

        div().size_full().flex().flex_col()
            .bg(rgb(BG_PRIMARY)).text_color(rgb(TEXT_PRIMARY))
            // TitleBar (h=36px)
            .child(title_bar(self,cx))
            // Main area
            .child(div().flex_1().flex().flex_row().overflow_hidden()
                // Left column
                .child(div().flex_1().flex().flex_col().overflow_hidden()
                    .child(preview_panel())
                    .child(bottom_bar(self,cx))
                    .child(status_bar(self)))
                // Divider (w=4px)
                .child(div().w(px(4.0)).bg(rgb(BORDER)).flex_shrink_0())
                // Right column (ChatPanel + ChatStatusBar)
                .child(chat_panel(self,cx)))
            // Modal overlay
            .child(if dlg.is_empty(){div().into_any_element()}else{overlay(&dlg,self,cx)})
    }
}

// ════════════ TITLEBAR (h=36px) ════════════
fn title_bar(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->impl IntoElement{
    div().id("title-bar").h(px(TITLEBAR_H)).bg(rgb(BG_SECONDARY))
        .border_b_1().border_color(rgba(0xffffff0f))
        .flex().items_center().flex_shrink_0()
        // Left: App icon + name (draggable area)
        .child(div().id("title-drag-l").flex().items_center().pl(px(12.0)).gap(px(8.0)).flex_shrink_0()
            .window_control_area(WindowControlArea::Drag)
            .child(div().text_color(rgb(ACCENT)).text_xs().child("🔥"))
            .child(div().text_color(rgba(0xffffffd9)).text_sm().child("长轻AI主播")))
        // Center: spacer (draggable area)
        .child(div().id("title-drag-c").flex_1()
            .window_control_area(WindowControlArea::Drag))
        // Right: buttons (NOT draggable)
        .child(div().flex().items_center().pr(px(4.0)).gap(px(6.0)).flex_shrink_0()
            .child(if app.is_logged_in{
                let un=app.user_name.clone();
                let rl=app.active_room.clone().unwrap_or_else(||"选择直播间 ▼".into());
                div().flex().items_center().gap(px(6.0))
                    .child(div().px(px(10.0)).py(px(4.0)).rounded_sm()
                        .border_1().border_color(rgba(0xffffff33)).text_color(rgba(0xffffffd9)).text_xs()
                        .cursor_pointer().child(format!("📺 {}",rl))
                        .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.show_dialog="room".into())))
                    .child(div().w(px(1.0)).h(px(20.0)).bg(rgba(0xffffff1a)))
                    .child(div().flex().items_center().gap(px(6.0))
                        .child(div().w(px(22.0)).h(px(22.0)).rounded_full().bg(rgb(ACCENT))
                            .flex().items_center().justify_center().text_xs().text_color(rgb(0xffffff)).child(un.chars().next().unwrap_or('U').to_string()))
                        .child(div().text_color(rgba(0xffffffd9)).text_xs().child(un)))
                    .into_any_element()
            }else{
                div().flex().items_center().gap(px(6.0))
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0x60A5FA)).text_xs().cursor_pointer().child("登录")
                        .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.show_dialog="login".into())))
                    .child(div().px(px(12.0)).py(px(4.0)).rounded_sm().bg(rgb(0x3B82F6)).border_1().border_color(rgb(0x3B82F6))
                        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("注册")
                        .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.show_dialog="register".into())))
                    .into_any_element()
            })
            // Settings button
            .child(div().w(px(36.0)).h(px(TITLEBAR_H)).flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("⚙")
                .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.show_dialog="settings".into())))
            // Window controls: minimize / maximize / close
            .child(div().id("win-min").w(px(46.0)).h(px(TITLEBAR_H)).flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("─")
                .window_control_area(WindowControlArea::Min)
                .hover(|s|s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff)))
                .on_click(|_,window,_|window.minimize_window()))
            .child(div().id("win-max").w(px(46.0)).h(px(TITLEBAR_H)).flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("□")
                .window_control_area(WindowControlArea::Max)
                .hover(|s|s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff)))
                .on_click(|_,window,_|window.zoom_window()))
            .child(div().id("win-close").w(px(46.0)).h(px(TITLEBAR_H)).flex().items_center().justify_center()
                .text_color(rgba(0xffffffb3)).text_xs().cursor_pointer().child("✕")
                .window_control_area(WindowControlArea::Close)
                .hover(|s|s.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff)))
                .on_click(|_,window,_|window.remove_window())))
}

// ════════════ PREVIEW PANEL ════════════
fn preview_panel()->impl IntoElement{
    div().flex_1().bg(rgb(0x0a0a14)).overflow_hidden().flex().flex_col()
        .child(div().flex_1().flex().p(px(4.0)).min_h_0()
            .child(div().flex_1().bg(rgb(0x08080f)).rounded_sm().overflow_hidden().min_h_0()
                .flex().items_center().justify_center()
                .child(div().text_color(rgb(TEXT_MUTED)).text_xs().child("等待摄像头/D3D11 帧数据注入..."))))
}

// ════════════ BOTTOM BAR (h=180px, 4 panels) ════════════
fn bottom_bar(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->impl IntoElement{
    div().h(px(app.bottom_height)).flex().flex_row().bg(rgb(BG_PRIMARY))
        .border_t_1().border_color(rgb(BORDER)).overflow_hidden().flex_shrink_0()
        // Panel 1: Scenes (w=180px)
        .child(scene_panel(app,cx))
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
        // Panel 2: Sources (w=200px)
        .child(source_panel(app,cx))
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
        // Panel 3: Mixer (w=160px)
        .child(mixer_panel())
        .child(div().w(px(1.0)).h_full().bg(rgb(BORDER)).flex_shrink_0())
        // Panel 4: Control (w=140px)
        .child(control_panel(app,cx))
}

fn panel_header(title:&str)->impl IntoElement{
    div().flex().items_center().justify_between().px(px(12.0)).py(px(8.0))
        .bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgb(BORDER))
        .text_xs().font_bold().text_color(rgb(TEXT_PRIMARY)).child(title.to_string())
}

fn scene_panel(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->impl IntoElement{
    let sid=app.active_scene_id.clone();
    div().w(px(180.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("场景"))
        .child(div().flex_1().overflow_hidden().p(px(4.0))
            .children(app.scenes.iter().map(|s|{
                let sel=s.id==sid;
                let id=s.id.clone();
                div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(6.0)).rounded_sm()
                    .bg(if sel{rgb(BG_ACTIVE)}else{rgba(0x00000000)})
                    .text_color(if sel{rgb(TEXT_PRIMARY)}else{rgb(TEXT_SECONDARY)})
                    .text_sm().cursor_pointer().child(s.name.clone())
                    .on_mouse_down(MouseButton::Left,cx.listener(move|a,_,_,_|a.active_scene_id=id.clone()))
            }))
        )
        .child(div().flex().items_center().justify_center().gap(px(4.0)).px(px(8.0)).py(px(6.0))
            .border_t_1().border_color(rgb(BORDER))
            .child(Button::new("sc+").compact().ghost().on_click(cx.listener(|a,_,_,_|a.add_scene())).child("+"))
            .child(Button::new("sc-").compact().ghost().on_click(cx.listener(|a,_,_,_|a.del_scene())).child("×")))
}

fn source_panel(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->impl IntoElement{
    let sid=app.active_scene_id.clone();
    let srcs:Vec<PcpushSource>=app.scenes.iter().filter(|s|s.id==sid).flat_map(|s|s.sources.iter()).cloned().collect();
    div().w(px(200.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("源"))
        .child(div().flex_1().overflow_hidden().p(px(4.0))
            .children(if srcs.is_empty(){
                vec![div().flex().items_center().justify_center().text_color(rgb(TEXT_MUTED)).text_xs().child("无源").into_any_element()]
            }else{
                srcs.iter().map(|s|{
                    let dot=src_dot(&s.source_type);
                    let id_v=s.id.clone();let id_l=s.id.clone();
                    let nm=s.name.clone();let vis=s.visible;let lk=s.locked;
                    div().flex().items_center().gap(px(6.0)).px(px(8.0)).py(px(5.0)).rounded_sm()
                        .text_color(if vis{rgb(TEXT_SECONDARY)}else{rgb(TEXT_MUTED)}).text_xs()
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_sm().bg(dot).flex_shrink_0())
                        .child(div().flex_1().child(nm))
                        .child(div().w(px(22.0)).h(px(22.0)).flex().items_center().justify_center()
                            .text_color(if vis{rgb(TEXT_SECONDARY)}else{rgb(TEXT_MUTED)}).text_xs().cursor_pointer()
                            .child(if vis{"👁"}else{"🚫"})
                            .on_mouse_down(MouseButton::Left,cx.listener(move|a,_,_,_|a.toggle_vis(&id_v))))
                        .child(div().w(px(24.0)).h(px(24.0)).flex().items_center().justify_center()
                            .text_color(if lk{rgb(ACCENT)}else{rgb(TEXT_MUTED)}).text_xs().cursor_pointer()
                            .child(if lk{"🔒"}else{"🔓"})
                            .on_mouse_down(MouseButton::Left,cx.listener(move|a,_,_,_|a.toggle_lock(&id_l))))
                        .into_any_element()
                }).collect()
            }))
        .child(div().flex().items_center().justify_center().gap(px(4.0)).px(px(8.0)).py(px(6.0))
            .border_t_1().border_color(rgb(BORDER))
            .child(Button::new("sr+").compact().ghost().on_click(cx.listener(|a,_,_,_|a.add_source())).child("+"))
            .child(Button::new("sr-").compact().ghost().on_click(cx.listener(|a,_,_,_|a.del_source())).child("×")))
}

fn mixer_panel()->impl IntoElement{
    div().w(px(160.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("混音器"))
        .child(div().flex_1().flex().flex_row().gap(px(12.0)).p(px(12.0)).items_end()
            .child(mixer_chan("🎤",65.0))
            .child(mixer_chan("🔊",45.0)))
}

fn mixer_chan(label:&str,lv:f32)->impl IntoElement{
    let cc=if lv>80.0{rgb(BG_DANGER)}else if lv>60.0{rgb(BG_WARNING)}else{rgb(BG_SUCCESS)};
    div().flex().flex_col().items_center().gap(px(4.0)).flex_1()
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(label.to_string()))
        .child(div().w(px(20.0)).h(px(60.0)).bg(rgb(BG_ACTIVE)).rounded_sm().overflow_hidden()
            .flex().flex_col().justify_end()
            .child(div().w_full().h(px(lv*0.6)).bg(cc).rounded_sm()))
        .child(div().w(px(26.0)).h(px(26.0)).flex().items_center().justify_center().rounded_sm()
            .bg(rgb(BG_INPUT)).border_1().border_color(rgb(BORDER)).text_color(rgb(TEXT_SECONDARY)).text_xs().child("~"))
}

fn control_panel(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->impl IntoElement{
    let sl=if app.is_streaming{"⏹ 停止直播"}else{"▶ 开始直播"};
    let rl=if app.is_recording{"⏹ 停止录制"}else{"⏺ 开始录制"};
    let sb=if app.is_streaming{rgb(BG_DANGER)}else{rgb(BG_SUCCESS)};
    let rb=if app.is_recording{rgb(BG_DANGER)}else{rgb(BG_INPUT)};
    div().w(px(140.0)).h_full().flex_shrink_0().flex().flex_col().overflow_hidden()
        .child(panel_header("控制"))
        .child(div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(sb).text_color(rgb(0xffffff)).text_xs().cursor_pointer().child(sl.to_string())
                .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.toggle_stream())))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(rb).border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_PRIMARY)).text_xs().cursor_pointer().child(rl.to_string())
                .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.toggle_record())))
            .child(div().flex().items_center().justify_center().gap(px(6.0)).px(px(10.0)).py(px(8.0))
                .rounded_sm().bg(rgb(BG_INPUT)).border_1().border_color(rgb(BORDER))
                .text_color(rgb(TEXT_PRIMARY)).text_xs().cursor_pointer().child("📷 截图")))
}

// ════════════ STATUS BAR (h=25px) ════════════
fn status_bar(app:&PcpushApp)->impl IntoElement{
    let sd=if app.is_streaming{rgb(0xef4444)}else{rgb(0x6b7280)};
    let rd=if app.is_recording{rgb(0xef4444)}else{rgb(0x6b7280)};
    let nd=if app.is_streaming{if app.fps_drop>5{rgb(0xf59e0b)}else{rgb(0x22c55e)}}else{rgb(0x6b7280)};
    div().h(px(STATUSBAR_H)).flex().items_center().px(px(6.0)).gap(px(3.0)).flex_shrink_0()
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(sd))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("推流:{}",app.stream_dur)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rd))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("录制:{}",app.record_dur)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("推流{}/{}",app.stream_n,app.total_n)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("CPU:{:.0}%",app.cpu)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("丢帧:{}%",app.fps_drop)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("内存:{:.0}%",app.mem)))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("H.264"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("1920×1080"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().text_color(rgba(0xffffff8c)).text_sm().child("60fps"))
        .child(div().text_color(rgba(0xffffff33)).text_xs().child("|"))
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(nd))
}

// ════════════ CHAT PANEL + CHAT STATUS BAR ════════════
fn chat_panel(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->impl IntoElement{
    let ct=app.chat_tab;
    let msgs:Vec<ChatMessage>=app.messages.iter().filter(|m|m.msg_type==MessageType::Chat).cloned().collect();
    let ann=app.announcement.clone();
    let has_ann=!ann.is_empty();
    let online=app.online;
    let mc=app.msg_count;

    div().w(px(app.right_width)).flex_shrink_0().flex().flex_col().overflow_hidden()
        .bg(rgb(BG_SECONDARY)).border_l_1().border_color(rgb(BORDER))
        // Tab bar
        .child(div().flex().flex_row().border_b_1().border_color(rgb(BORDER)).flex_shrink_0()
            .child(chat_tab_btn("💬 聊天",ct==0,cx,0))
            .child(chat_tab_btn("📢 公告",ct==1,cx,1))
            .child(chat_tab_btn("⭐ 互动",ct==2,cx,2)))
        // Tab content
        .child(div().flex_1().flex().flex_col().overflow_hidden()
            .child(if ct==0{
                // Chat tab
                div().flex_1().overflow_hidden().p(px(8.0)).flex().flex_col().gap(px(2.0))
                    .children(msgs.iter().enumerate().map(|(i,m)|{
                        div().flex().flex_wrap().items_baseline().px(px(4.0)).py(px(3.0)).rounded_sm()
                            .bg(if i%2==1{rgba(0xffffff05)}else{rgba(0x00000000)})
                            .text_xs()
                            .child(if m.msg_type==MessageType::Notice{
                                div().text_color(rgb(TEXT_MUTED)).child(m.content.clone()).into_any_element()
                            }else{
                                div().flex().items_baseline()
                                    .child(div().text_color(rgb(ACCENT)).font_bold().child(m.user.clone()))
                                    .child(div().text_color(rgb(TEXT_MUTED)).child(":"))
                                    .child(div().text_color(rgb(TEXT_PRIMARY)).flex_1().child(m.content.clone()))
                                    .child(div().text_color(rgb(TEXT_MUTED)).text_xs().child(m.time.clone()))
                                    .into_any_element()
                            }).into_any_element()
                    }))
                    .into_any_element()
            }else if ct==1{
                // Announcement tab
                div().flex_1().flex().flex_col().gap(px(8.0)).p(px(10.0)).overflow_hidden()
                    .child(if has_ann{
                        div().p(px(8.0)).rounded_sm().bg(rgba(0xffffff0a)).border_1().border_color(rgb(BORDER))
                            .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("上次公告:"))
                            .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(ann))
                            .into_any_element()
                    }else{
                        div().text_xs().text_color(rgb(TEXT_MUTED)).child("暂无公告").into_any_element()
                    })
                    .child(div().flex_1())
                    .child(div().px(px(8.0)).py(px(6.0)).rounded_sm().bg(rgb(BG_INPUT)).border_1().border_color(rgb(BORDER))
                        .text_xs().text_color(rgb(TEXT_MUTED)).child("输入公告内容...")
                        .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.chat_input.clear())))
                    .child(Button::new("sa").label("发送公告").primary().on_click(cx.listener(|a,_,_,_|a.send_announce())))
                    .into_any_element()
            }else{
                // Interaction tab
                div().flex_1().flex().items_center().justify_center()
                    .text_color(rgb(TEXT_MUTED)).text_xs().child("暂无互动消息")
                    .into_any_element()
            }))
        // Input row
        .child(if ct==0{
            div().flex().gap(px(6.0)).px(px(8.0)).py(px(4.0)).flex_shrink_0()
                .child(div().flex_1().px(px(10.0)).py(px(6.0)).rounded_sm().bg(rgb(BG_INPUT))
                    .border_1().border_color(rgb(BORDER)).text_xs().text_color(rgb(TEXT_MUTED))
                    .child("输入弹幕..."))
                .child(Button::new("send").label("发送").primary().compact()
                    .on_click(cx.listener(|a,_,_,_|a.send_msg())))
                .into_any_element()
        }else{div().into_any_element()})
        // ChatStatusBar
        .child(div().flex().items_center().justify_center().gap(px(16.0)).w_full()
            .bg(rgba(0x00000026)).flex_shrink_0().py(px(2.0))
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("在线:{}",online)))
            .child(div().text_color(rgba(0xffffff8c)).text_sm().child(format!("消息:{}",mc))))
}

fn chat_tab_btn(label:&str,active:bool,cx:&mut Context<PcpushApp>,tab:u8)->impl IntoElement{
    div().flex_1().flex().items_center().justify_center().gap(px(4.0))
        .py(px(7.0)).border_b_2()
        .border_color(if active{rgb(ACCENT)}else{rgba(0x00000000)})
        .text_color(if active{rgb(ACCENT)}else{rgb(TEXT_MUTED)})
        .text_xs().cursor_pointer().child(label.to_string())
        .on_mouse_down(MouseButton::Left,cx.listener(move|a,_,_,_|a.chat_tab=tab))
}
// ════════════ MODAL OVERLAY ════════════
fn overlay(kind:&str,app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->AnyElement{
    let (title,w,body)=(match kind{
        "login"=>("登录",360.0,dlg_login(app,cx)),
        "register"=>("注册",400.0,dlg_register(app,cx)),
        "settings"=>("推流设置",500.0,dlg_settings(app,cx)),
        "room"=>("我的直播间",360.0,dlg_room(app,cx)),
        _=>("",300.0,div().into_any_element()),
    });
    div().absolute().inset_0().bg(rgba(0x00000080)).flex().items_center().justify_center()
        .child(div().w(px(w)).rounded_lg().bg(rgb(BG_SECONDARY)).border_1().border_color(rgb(BORDER))
            .flex().flex_col().overflow_hidden()
            .child(div().flex().items_center().justify_between().px(px(16.0)).py(px(12.0))
                .border_b_1().border_color(rgba(0xffffff0f))
                .child(div().text_color(rgba(0xffffffd9)).text_sm().font_bold().child(title.to_string()))
                .child(div().w(px(28.0)).h(px(28.0)).flex().items_center().justify_center()
                    .rounded_sm().text_color(rgba(0xffffff80)).text_xs().cursor_pointer().child("✕")
                    .on_mouse_down(MouseButton::Left,cx.listener(|a,_,_,_|a.show_dialog.clear()))))
            .child(div().p(px(16.0)).flex().flex_col().gap(px(12.0)).child(body)))
        .into_any_element()
}

// ════════════ DIALOG BODIES ════════════
fn dlg_login(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->AnyElement{
    div().flex().flex_col().gap(px(12.0))
        .child(dlg_field("邮箱",app.login_email.is_empty()))
        .child(dlg_field("密码",app.login_pwd.is_empty()))
        .child(div().flex().pt(px(8.0)).gap(px(8.0))
            .child(Button::new("lg-c").label("取消").ghost().on_click(cx.listener(|a,_,_,_|a.show_dialog.clear())))
            .child(div().flex_1())
            .child(Button::new("lg-o").label("登录").primary().on_click(cx.listener(|a,_,_,_|a.do_login()))))
        .into_any_element()
}

fn dlg_register(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->AnyElement{
    div().flex().flex_col().gap(px(12.0))
        .child(dlg_field("昵称",app.reg_name.is_empty()))
        .child(dlg_field("邮箱",app.reg_email.is_empty()))
        .child(dlg_field("密码",app.reg_pwd.is_empty()))
        .child(dlg_field("确认密码",app.reg_pwd2.is_empty()))
        .child(div().flex().pt(px(8.0)).gap(px(8.0))
            .child(Button::new("rg-c").label("取消").ghost().on_click(cx.listener(|a,_,_,_|a.show_dialog.clear())))
            .child(div().flex_1())
            .child(Button::new("rg-o").label("注册").primary().on_click(cx.listener(|a,_,_,_|a.do_register()))))
        .into_any_element()
}

fn dlg_settings(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->AnyElement{
    div().flex().flex_col().gap(px(12.0))
        .child(dlg_field("服务器",app.settings_server.is_empty()))
        .child(dlg_field("推流密钥",app.settings_key.is_empty()))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(div().flex_1().child(dlg_field("码率(kbps)",app.settings_bitrate.is_empty())))
            .child(div().flex_1().child(dlg_field("帧率",app.settings_fps.is_empty()))))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(div().flex_1().child(dlg_field("宽度",app.settings_w.is_empty())))
            .child(div().flex_1().child(dlg_field("高度",app.settings_h.is_empty()))))
        .child(div().flex().pt(px(8.0)).gap(px(8.0))
            .child(Button::new("st-c").label("取消").ghost().on_click(cx.listener(|a,_,_,_|a.show_dialog.clear())))
            .child(div().flex_1())
            .child(Button::new("st-o").label("保存").primary().on_click(cx.listener(|a,_,_,_|a.save_settings()))))
        .into_any_element()
}

fn dlg_room(app:&mut PcpushApp,cx:&mut Context<PcpushApp>)->AnyElement{
    div().flex().flex_col().gap(px(8.0))
        .child(dlg_field("搜索直播间",app.room_search.is_empty()))
        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child("直播间列表:"))
        .child(div().flex().flex_col().gap(px(2.0))
            .child(room_item("100001","健康养生直播间","living"))
            .child(room_item("100002","运动健身直播间","waiting"))
            .child(room_item("100003","美食教学直播间","scheduled")))
        .child(div().flex().pt(px(8.0)).gap(px(8.0))
            .child(Button::new("rm-c").label("关闭").ghost().on_click(cx.listener(|a,_,_,_|a.show_dialog.clear())))
            .child(div().flex_1())
            .child(Button::new("rm-r").label("刷新").outline().on_click(cx.listener(|_,_,_,_|{}))))
        .into_any_element()
}

fn dlg_field(label:&str,empty:bool)->impl IntoElement{
    div().flex().flex_col().gap(px(4.0))
        .child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(label.to_string()))
        .child(div().px(px(10.0)).py(px(6.0)).rounded_sm().bg(rgb(BG_INPUT))
            .border_1().border_color(rgb(BORDER)).text_xs()
            .text_color(if empty{rgb(TEXT_MUTED)}else{rgb(TEXT_PRIMARY)})
            .child(if empty{"输入..."}else{"••••"}))
}

fn room_item(rid:&str,name:&str,status:&str)->AnyElement{
    let (lbl,clr)=match status{
        "living"=>("直播中",rgb(0x10B981)),
        "waiting"=>("等待推流",rgb(0xF59E0B)),
        "scheduled"=>("未开始",rgb(0x6B7280)),
        "finished"=>("已结束",rgb(0xEF4444)),
        _=>("未知",rgb(TEXT_MUTED)),
    };
    let nm=name.to_string();let ri=rid.to_string();
    div().flex().items_center().justify_between().h(px(48.0)).px(px(16.0))
        .border_b_1().border_color(rgba(0xffffff0a)).cursor_pointer()
        .child(div().flex().items_center().gap(px(10.0)).flex_1()
            .child(div().text_xs().text_color(rgba(0xffffff80)).child(ri))
            .child(div().text_sm().text_color(rgba(0xffffffd9)).child(nm)))
        .child(div().text_xs().px(px(8.0)).py(px(2.0)).rounded_sm()
            .bg(clr).text_color(rgb(0xffffff)).child(lbl.to_string()))
        .into_any_element()
}
