//! 源属性对话框（摄像头 / 图片），OBS 风格分组排版，对接 nokhwa 真实后端。
use gpui::*;
use crate::pcpush_ui::theme::{rgb, rgba};
use gpui::prelude::FluentBuilder as _;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::select::*;
use gpui_component::IndexPath;
use crate::pcpush_ui::app::PcpushApp;
use crate::pcpush_ui::app::{ACCENT, TEXT_MUTED, TEXT_SECONDARY, TEXT_PRIMARY, BORDER, BG_PRIMARY, BG_SECONDARY, BG_DANGER};
use crate::pcpush_ui::types::{CameraControlValue, CameraProps, ImageProps, ScreenProps, SourceType, TextProps, Transform as SrcTransform, VideoProps, WindowProps};
use crate::pcpush_ui::dialogs::dialog_bounds;
use crate::streaming::capture::{list_cameras, list_capture_windows, list_microphones, list_monitors, normalize_camera_key, MonitorInfo, WindowInfo, CameraCapture, CameraInfo, CameraPropertyInfo, AudioDeviceInfo};
use serde_json::Value;

/// 打开源属性对话框（独立 GPUI 窗口），仿 open_settings_window + cx.defer 规避借用冲突。
pub fn open_source_props_window(cx: &mut App, main_app: WeakEntity<PcpushApp>, source_id: String) {
    let ma = main_app.clone();
    let sid = source_id.clone();
    cx.defer(move |cx| {
        let ma2 = ma.clone();
        let wb = dialog_bounds(Size { width: px(680.0), height: px(580.0) }, cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(wb),
                titlebar: Some(TitlebarOptions { title: Some("源属性".into()), appears_transparent: true, traffic_light_position: None }),
                is_movable: true,
                is_resizable: true,
                is_minimizable: true,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let view = cx.new(|cx| SourcePropsWindow::new(window, cx, ma2.clone(), sid.clone()));
                    gpui_component::Root::new(view, window, cx)
                })
            },
        ).detach();
    });
}

struct SourcePropsWindow {
    main_app: WeakEntity<PcpushApp>,
    source_id: String,
    source_type: SourceType,
    /// 源当前画布宽高：非摄像头源保存属性时保持原尺寸，不被摄像头分辨率覆盖
    orig_w: u32,
    orig_h: u32,
    name_ent: Entity<InputState>,
    x_ent: Entity<InputState>,
    y_ent: Entity<InputState>,
    scale_ent: Entity<InputState>,
    rotate_ent: Entity<InputState>,
    opacity_ent: Entity<InputState>,
    // 摄像头
    cameras: Vec<CameraInfo>,
    mics: Vec<AudioDeviceInfo>,
    device_sel: Entity<SelectState<Vec<String>>>,
    res_sel: Entity<SelectState<Vec<String>>>,
    fps_sel: Entity<SelectState<Vec<String>>>,
    fmt_sel: Entity<SelectState<Vec<String>>>,
    flip_h: bool,
    flip_v: bool,
    deinterlace: bool,
    cr_sel: Entity<SelectState<Vec<String>>>,
    capture_mic: bool,
    volume_ent: Entity<InputState>,
    controls_meta: Vec<CameraPropertyInfo>,
    control_ents: Vec<Entity<InputState>>,
    // 图片
    path_ent: Entity<InputState>,
    // 本地视频
    video_path_ent: Entity<InputState>,
    video_loop: bool,
    fit_sel: Entity<SelectState<Vec<String>>>,
    radius_ent: Entity<InputState>,
    border_w_ent: Entity<InputState>,
    border_color_ent: Entity<InputState>,
    blend_sel: Entity<SelectState<Vec<String>>>,
    // 屏幕采集
    capture_mode_sel: Entity<SelectState<Vec<String>>>,
    monitors: Vec<MonitorInfo>,
    screen_sel: Entity<SelectState<Vec<String>>>,
    region_x_ent: Entity<InputState>,
    region_y_ent: Entity<InputState>,
    region_w_ent: Entity<InputState>,
    region_h_ent: Entity<InputState>,
    capture_cursor: bool,
    screen_fps_sel: Entity<SelectState<Vec<String>>>,
    // 文本源
    text_ent: Entity<TextareaState>,
    font_size_ent: Entity<InputState>,
    text_color_ent: Entity<InputState>,
    text_bg_ent: Entity<InputState>,
    text_bold: bool,
    text_align_sel: Entity<SelectState<Vec<String>>>,
    // 窗口采集源
    windows: Vec<WindowInfo>,
    win_sel: Entity<SelectState<Vec<String>>>,
}

impl SourcePropsWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, main_app: WeakEntity<PcpushApp>, source_id: String) -> Self {
        let (stype, name, config, src_x, src_y, src_w, src_h) = main_app.update(cx, |a, _cx| a.read_source(&source_id))
            .unwrap_or(None)
            .unwrap_or((SourceType::Camera, String::new(), Value::Null, 0.0, 0.0, 640, 480));

        let mut camera_props: CameraProps = if stype == SourceType::Camera {
            serde_json::from_value(config.clone()).unwrap_or_default()
        } else { CameraProps::default() };
        // 兼容旧配置里的纯数字设备索引
        camera_props.device_index = normalize_camera_key(&camera_props.device_index);
        let image_props: ImageProps = if stype == SourceType::Image {
            serde_json::from_value(config.clone()).unwrap_or_default()
        } else { ImageProps::default() };
        let video_props: VideoProps = if stype == SourceType::Video {
            serde_json::from_value(config.clone()).unwrap_or_default()
        } else { VideoProps::default() };
        let screen_props: ScreenProps = if stype == SourceType::Screen {
            serde_json::from_value(config.clone()).unwrap_or_default()
        } else { ScreenProps::default() };
        let text_props: TextProps = if stype == SourceType::Text {
            serde_json::from_value(config.clone()).unwrap_or_default()
        } else { TextProps::default() };
        let window_props: WindowProps = if stype == SourceType::Window {
            serde_json::from_value(config.clone()).unwrap_or_default()
        } else { WindowProps::default() };

        let cameras = match list_cameras() {
            Ok(list) => list,
            Err(e) => {
                log::warn!("[source_props] 摄像头枚举失败: {}", e);
                Vec::new()
            }
        };
        if cameras.is_empty() {
            log::warn!("[source_props] 未枚举到任何摄像头（MF + DirectShow 均为空）");
        }
        let mics = list_microphones().unwrap_or_default();
        let dev_idx = cameras.iter().position(|c| c.index == camera_props.device_index).unwrap_or(0);
        let cam_resolutions: Vec<String> = cameras.get(dev_idx)
            .map(|c| c.resolutions.iter().map(|(w, h)| format!("{}×{}", w, h)).collect())
            .unwrap_or_else(|| vec!["640×480".into()]);

        // 探测真实硬件控制（打开摄像头读取 min/max/step，读取后立刻释放设备）
        let (controls_meta, control_ents): (Vec<CameraPropertyInfo>, Vec<Entity<InputState>>) = if stype == SourceType::Camera {
            if let Ok(mut cap) = CameraCapture::new(
                &camera_props.device_index,
                camera_props.width, camera_props.height, camera_props.fps,
            ) {
                match cap.get_all_properties() {
                    Ok(props) => {
                        let ents: Vec<Entity<InputState>> = props.iter().map(|p| {
                            Self::new_input(window, cx, "0", &p.value.to_string())
                        }).collect();
                        (props, ents)
                    }
                    Err(_) => (vec![], vec![]),
                }
            } else { (vec![], vec![]) }
        } else { (vec![], vec![]) };

        let t = camera_props.transform;
        let it = image_props.transform;
        let name_ent = Self::new_input(window, cx, "源名称", &name);
        let x_ent = Self::new_input(window, cx, "0", &src_x.to_string());
        let y_ent = Self::new_input(window, cx, "0", &src_y.to_string());
        let scale_ent = Self::new_input(window, cx, "100", &t.scale.to_string());
        let rotate_ent = Self::new_input(window, cx, "0", &t.rotate.to_string());
        let opacity_ent = Self::new_input(window, cx, "100", &t.opacity.to_string());
        let volume_ent = Self::new_input(window, cx, "100", &camera_props.volume.to_string());
        let path_ent = Self::new_input(window, cx, "图片路径", &image_props.path);
        let video_path_ent = Self::new_input(window, cx, "视频路径", &video_props.path);
        let radius_ent = Self::new_input(window, cx, "0", &image_props.radius.to_string());
        let border_w_ent = Self::new_input(window, cx, "0", &image_props.border_w.to_string());
        let border_color_ent = Self::new_input(window, cx, "#000000", &image_props.border_color);

        let device_sel = cx.new(|cx| SelectState::new(
            cameras.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            Some(IndexPath::new(dev_idx)), window, cx,
        ));
        let res_sel = cx.new(|cx| SelectState::new(cam_resolutions, Some(IndexPath::default()), window, cx));
        let fps_sel = cx.new(|cx| SelectState::new(
            vec!["30 fps".into(), "60 fps".into()],
            Some(IndexPath::new(if camera_props.fps >= 60 { 1 } else { 0 })), window, cx,
        ));
        let fmt_sel = cx.new(|cx| SelectState::new(
            vec!["NV12".into(), "YUY2".into(), "RGB32".into(), "MJPEG".into()],
            Some(IndexPath::default()), window, cx,
        ));
        let cr_sel = cx.new(|cx| SelectState::new(
            vec!["partial".into(), "full".into()], Some(IndexPath::default()), window, cx,
        ));
        let fit_idx = ["fit", "fill", "stretch", "original"]
            .iter().position(|f| *f == image_props.fit).unwrap_or(0);
        let fit_sel = cx.new(|cx| SelectState::new(
            vec!["fit".into(), "fill".into(), "stretch".into(), "original".into()],
            Some(IndexPath::new(fit_idx)), window, cx,
        ));
        let blend_sel = cx.new(|cx| SelectState::new(
            vec!["normal".into(), "overlay".into(), "screen".into()],
            Some(IndexPath::default()), window, cx,
        ));
        let capture_mode_sel = cx.new(|cx| SelectState::new(
            vec!["全屏".into(), "自定义区域".into()],
            Some(IndexPath::new(if screen_props.capture_mode == "自定义区域" { 1 } else { 0 })), window, cx,
        ));
        let region_x_ent = Self::new_input(window, cx, "0", &screen_props.region_x.to_string());
        let region_y_ent = Self::new_input(window, cx, "0", &screen_props.region_y.to_string());
        let region_w_ent = Self::new_input(window, cx, "1920", &screen_props.region_w.to_string());
        let region_h_ent = Self::new_input(window, cx, "1080", &screen_props.region_h.to_string());
        let screen_fps_sel = cx.new(|cx| SelectState::new(
            vec!["30 fps".into(), "60 fps".into()],
            Some(IndexPath::new(if screen_props.fps >= 60 { 1 } else { 0 })), window, cx,
        ));

        // 枚举显示器（多屏电脑选择采集对象）；默认选中已保存的 screen_index，
        // 否则优先主显示器，再否则第 0 块。
        let monitors = list_monitors();
        let default_screen = if (screen_props.screen_index as usize) < monitors.len() {
            screen_props.screen_index as usize
        } else {
            monitors.iter().position(|m| m.is_primary).unwrap_or(0)
        };
        let screen_sel = cx.new(|cx| SelectState::new(
            monitors.iter().map(|m| m.label.clone()).collect::<Vec<_>>(),
            Some(IndexPath::new(default_screen.min(monitors.len().saturating_sub(1)))),
            window, cx,
        ));

        let text_ent = cx.new(|cx| TextareaState::new(window, cx).placeholder("输入文本，支持换行"));
        text_ent.update(cx, |st, c| { st.set_value(text_props.text.clone(), window, c); });
        let font_size_ent = Self::new_input(window, cx, "40", &text_props.font_size.to_string());
        let text_color_ent = Self::new_input(window, cx, "#FFFFFF", &text_props.color);
        let text_bg_ent = Self::new_input(window, cx, "#00000000", &text_props.bg_color);
        let align_idx = ["left", "center", "right"].iter().position(|a| *a == text_props.align).unwrap_or(1);
        let text_align_sel = cx.new(|cx| SelectState::new(
            vec!["left".into(), "center".into(), "right".into()],
            Some(IndexPath::new(align_idx)), window, cx,
        ));

        // 枚举可见顶层窗口（过滤 firepush 自身），默认选中已保存的窗口标题
        let windows = list_capture_windows().unwrap_or_else(|e| {
            log::warn!("[source_props] 窗口枚举失败: {}", e);
            Vec::new()
        });
        let win_idx = windows.iter().position(|w| w.title == window_props.title).unwrap_or(0);
        let win_sel = cx.new(|cx| SelectState::new(
            windows.iter().map(|w| format!("{} ({})", w.title, w.process_name)).collect::<Vec<_>>(),
            Some(IndexPath::new(win_idx)), window, cx,
        ));

        let (flip_h, flip_v) = match stype {
            SourceType::Image => (image_props.flip_h, image_props.flip_v),
            SourceType::Screen => (screen_props.flip_h, screen_props.flip_v),
            _ => (camera_props.flip_h, camera_props.flip_v),
        };

        Self {
            main_app, source_id, source_type: stype, orig_w: src_w, orig_h: src_h,
            name_ent, x_ent, y_ent, scale_ent, rotate_ent, opacity_ent,
            cameras, mics, device_sel, res_sel, fps_sel, fmt_sel,
            flip_h, flip_v,
            deinterlace: camera_props.deinterlace, cr_sel,
            capture_mic: camera_props.capture_mic, volume_ent,
            controls_meta, control_ents,
            path_ent, video_path_ent, video_loop: video_props.loop_play,
            fit_sel, radius_ent, border_w_ent, border_color_ent, blend_sel,
            capture_mode_sel, monitors, screen_sel, region_x_ent, region_y_ent, region_w_ent, region_h_ent,
            capture_cursor: screen_props.capture_cursor, screen_fps_sel,
            text_ent, font_size_ent, text_color_ent, text_bg_ent,
            text_bold: text_props.bold, text_align_sel,
            windows, win_sel,
        }
    }

    fn new_input(window: &mut Window, cx: &mut Context<Self>, placeholder: &str, value: &str) -> Entity<InputState> {
        let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_string()));
        e.update(cx, |st, c| { st.set_value(value.to_string(), window, c); });
        e
    }

    fn read_num(ent: &Entity<InputState>, cx: &App, default: f32) -> f32 {
        ent.read(cx).value().parse::<f32>().unwrap_or(default)
    }

    fn read_f64(ent: &Entity<InputState>, cx: &App, default: f64) -> f64 {
        ent.read(cx).value().parse::<f64>().unwrap_or(default)
    }

    fn read_u32(ent: &Entity<InputState>, cx: &App, default: u32) -> u32 {
        ent.read(cx).value().parse::<u32>().unwrap_or(default)
    }

    /// 把当前控件值写回主应用的源 config（不关闭窗口）。
    fn apply(&mut self, cx: &mut Context<Self>) {
        let name = self.name_ent.read(cx).value().to_string();
        let x = Self::read_num(&self.x_ent, cx, 0.0);
        let y = Self::read_num(&self.y_ent, cx, 0.0);
        let scale = Self::read_num(&self.scale_ent, cx, 100.0);
        let rotate = Self::read_num(&self.rotate_ent, cx, 0.0);
        let opacity = Self::read_num(&self.opacity_ent, cx, 100.0);
        let volume = Self::read_num(&self.volume_ent, cx, 100.0);
        let path = self.path_ent.read(cx).value().to_string();
        let video_path = self.video_path_ent.read(cx).value().to_string();
        let radius = Self::read_u32(&self.radius_ent, cx, 0);
        let border_w = Self::read_u32(&self.border_w_ent, cx, 0);
        let border_color = self.border_color_ent.read(cx).value().to_string();

        let dev_name = self.device_sel.read(cx).selected_value().cloned().unwrap_or_default();
        let device_index = self.cameras.iter().find(|c| c.name == dev_name)
            .map(|c| c.index.clone()).unwrap_or_else(|| "mf:0".into());
        let res = self.res_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "640×480".into());
        let (width, height) = parse_res(&res);
        let fps = self.fps_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "30 fps".into())
            .split_whitespace().next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(30);
        let pixel_format = self.fmt_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "NV12".into());
        let color_range = self.cr_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "partial".into());
        let fit = self.fit_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "fit".into());
        let blend = self.blend_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "normal".into());
        let capture_mode = self.capture_mode_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "全屏".into());
        let region_x = Self::read_u32(&self.region_x_ent, cx, 0);
        let region_y = Self::read_u32(&self.region_y_ent, cx, 0);
        let region_w = Self::read_u32(&self.region_w_ent, cx, 1920);
        let region_h = Self::read_u32(&self.region_h_ent, cx, 1080);
        let screen_fps = self.screen_fps_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "30 fps".into())
            .split_whitespace().next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(30);
        let screen_label = self.screen_sel.read(cx).selected_value().cloned().unwrap_or_default();
        let screen_index = self.monitors.iter().find(|m| m.label == screen_label)
            .map(|m| m.index)
            .unwrap_or(0);
        let text_content = self.text_ent.read(cx).value().to_string();
        let font_size = Self::read_u32(&self.font_size_ent, cx, 48);
        let text_color = self.text_color_ent.read(cx).value().to_string();
        let text_bg = self.text_bg_ent.read(cx).value().to_string();
        let text_align = self.text_align_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "center".into());
        let win_label = self.win_sel.read(cx).selected_value().cloned().unwrap_or_default();
        let win_title = self.windows.iter().find(|w| format!("{} ({})", w.title, w.process_name) == win_label)
            .map(|w| w.title.clone())
            .unwrap_or_default();

        let controls: Vec<CameraControlValue> = self.controls_meta.iter().zip(self.control_ents.iter())
            .map(|(m, e)| CameraControlValue { name: m.name.clone(), value: Self::read_f64(e, cx, m.value) })
            .collect();

        let transform = SrcTransform { scale, rotate, align: 4, opacity, crop_left: 0, crop_right: 0, crop_top: 0, crop_bottom: 0 };

        let config = match self.source_type {
            SourceType::Camera => {
                let p = CameraProps {
                    device_index, name: name.clone(), width, height, fps, pixel_format, transform, controls,
                    flip_h: self.flip_h, flip_v: self.flip_v, deinterlace: self.deinterlace,
                    color_range, capture_mic: self.capture_mic, volume,
                };
                serde_json::to_value(p).unwrap_or(Value::Null)
            }
            SourceType::Image => {
                let p = ImageProps {
                    path, transform, fit, radius, border_w, border_color, blend,
                    flip_h: self.flip_h, flip_v: self.flip_v,
                };
                serde_json::to_value(p).unwrap_or(Value::Null)
            }
            SourceType::Screen => {
                let p = ScreenProps {
                    capture_mode, screen_index, region_x, region_y, region_w, region_h,
                    capture_cursor: self.capture_cursor, fps: screen_fps,
                    transform, flip_h: self.flip_h, flip_v: self.flip_v,
                };
                serde_json::to_value(p).unwrap_or(Value::Null)
            }
            SourceType::Video => {
                let p = VideoProps { path: video_path, loop_play: self.video_loop, ..Default::default() };
                serde_json::to_value(p).unwrap_or(Value::Null)
            }
            SourceType::Text => {
                let p = TextProps {
                    text: text_content, font_family: "Microsoft YaHei".into(), font_size,
                    color: text_color, bg_color: text_bg, bold: self.text_bold,
                    align: text_align, transform,
                };
                serde_json::to_value(p).unwrap_or(Value::Null)
            }
            SourceType::Window => {
                let p = WindowProps {
                    title: win_title, capture_cursor: self.capture_cursor, fps: screen_fps,
                };
                serde_json::to_value(p).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };

        // 只有摄像头源改宽高走分辨率下拉；其它源保持画布原尺寸（避免保存属性被重置成 640×480）
        let (out_w, out_h) = if self.source_type == SourceType::Camera {
            (width, height)
        } else {
            (self.orig_w, self.orig_h)
        };
        if let Some(app) = self.main_app.upgrade() {
            let sid = self.source_id.clone();
            app.update(cx, |a, _cx| { a.update_source(&sid, name.clone(), config.clone(), x, y, out_w, out_h); });
        }
        cx.notify();
    }
}

fn parse_res(s: &str) -> (u32, u32) {
    let parts: Vec<&str> = s.split('×').collect();
    if parts.len() == 2 {
        if let (Ok(w), Ok(h)) = (parts[0].trim().parse::<u32>(), parts[1].trim().parse::<u32>()) {
            return (w, h);
        }
    }
    (640, 480)
}

/// 自定义标题栏：左侧标题 + 右侧最小化/最大化/关闭（WindowControlArea 声明式，平台原生处理）。
fn props_titlebar(name_disp: &str, type_name: &str) -> AnyElement {
    div().h(px(38.0)).flex().items_center().px(px(14.0))
        .bg(rgb(BG_SECONDARY)).border_b_1().border_color(rgb(BORDER)).flex_shrink_0()
        .child(div().text_color(rgb(TEXT_PRIMARY)).text_sm().child(format!("源属性 · {}", name_disp)))
        .child(div().ml(px(8.0)).text_xs().text_color(rgb(TEXT_MUTED)).child(type_name.to_string()))
        .child(div().id("sp-drag").flex_1().h_full().window_control_area(WindowControlArea::Drag))
        .child(div().id("sp-min").w(px(40.0)).h_full().flex().items_center().justify_center()
            .text_color(rgba(0xffffffb3)).text_xs().child("─").window_control_area(WindowControlArea::Min)
            .hover(|s| s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff))))
        .child(div().id("sp-max").w(px(40.0)).h_full().flex().items_center().justify_center()
            .text_color(rgba(0xffffffb3)).text_xs().child("□").window_control_area(WindowControlArea::Max)
            .hover(|s| s.bg(rgba(0xffffff14)).text_color(rgb(0xffffff))))
        .child(div().id("sp-close").w(px(40.0)).h_full().flex().items_center().justify_center()
            .text_color(rgba(0xffffffb3)).text_xs().child("✕").window_control_area(WindowControlArea::Close)
            .hover(|s| s.bg(rgb(BG_DANGER)).text_color(rgb(0xffffff))))
        .into_any_element()
}

impl Render for SourcePropsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let type_name = match self.source_type {
            SourceType::Camera => "摄像头".to_string(),
            SourceType::Image => "本地图片".to_string(),
            SourceType::Screen => "屏幕采集".to_string(),
            SourceType::Video => "本地视频".to_string(),
            SourceType::Text => "文本".to_string(),
            SourceType::Window => "窗口采集".to_string(),
            other => format!("{}（已下线）", format!("{:?}", other)),
        };
        let name_disp = self.name_ent.read(cx).value().to_string();

        div().size_full().flex().flex_col().bg(rgb(BG_PRIMARY))
            .child(props_titlebar(&name_disp, &type_name))
            .child(
                div().flex_1().overflow_y_scrollbar().p(px(16.0)).flex().flex_col().gap(px(14.0))
                    .child(div().flex().flex_col().gap(px(4.0))
                        .child(opt_label("源名称"))
                        .child(Input::new(&self.name_ent)))
                    .when(self.source_type == SourceType::Camera, |w| w.children(camera_sections(self, cx)))
                    .when(self.source_type == SourceType::Image, |w| w.children(image_sections(self, cx)))
                    .when(self.source_type == SourceType::Screen, |w| w.children(screen_sections(self, cx)))
                    .when(self.source_type == SourceType::Video, |w| w.children(video_sections(self, cx)))
                    .when(self.source_type == SourceType::Text, |w| w.children(text_sections(self, cx)))
                    .when(self.source_type == SourceType::Window, |w| w.children(window_sections(self, cx)))
            )
            .child(
                div().flex().items_center().justify_end().gap(px(8.0)).px(px(16.0)).py(px(10.0)).border_t_1().border_color(rgb(BORDER))
                    .child(cancel_btn(cx))
                    .child(apply_btn(cx))
                    .child(ok_btn(cx))
            )
    }
}

// ── 摄像头分组 ──
fn camera_sections(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = Vec::new();
    // 视频设备
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("视频设备"))
        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("设备")).child(Select::new(&win.device_sel)))
        .into_any_element());
    // 画面与变换
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("画面与变换"))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(field("位置 X", &win.x_ent))
            .child(field("位置 Y", &win.y_ent)))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(field("缩放 %", &win.scale_ent))
            .child(field("旋转 °", &win.rotate_ent)))
        .child(field("不透明度 %", &win.opacity_ent))
        .into_any_element());
    // 分辨率与帧率
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("分辨率与帧率"))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("分辨率")).child(Select::new(&win.res_sel)))
            .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("帧率")).child(Select::new(&win.fps_sel))))
        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("像素格式")).child(Select::new(&win.fmt_sel)))
        .into_any_element());
    // 摄像头硬件属性
    if !win.controls_meta.is_empty() {
        v.push(div().flex().flex_col().gap(px(4.0))
            .child(sec_title("摄像头硬件属性"))
            .child(div().flex().flex_col().gap(px(6.0))
                .children(win.controls_meta.iter().zip(win.control_ents.iter()).map(|(m, e)| {
                    let hint = format!("{}..{}", m.min as i64, m.max as i64);
                    div().flex().items_center().gap(px(8.0))
                        .child(div().w(px(96.0)).text_xs().text_color(rgb(TEXT_SECONDARY)).child(m.name.clone()))
                        .child(Input::new(e).w(px(80.0)))
                        .child(div().text_xs().text_color(rgb(TEXT_MUTED)).child(hint))
                        .child(if m.active { div().text_xs().text_color(rgb(ACCENT)).child("自动") } else { div() })
                        .into_any_element()
                }).collect::<Vec<AnyElement>>()))
            .into_any_element());
    }
    // 色彩与翻转
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("色彩与翻转"))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("色彩范围")).child(Select::new(&win.cr_sel))))
        .child(div().flex().gap(px(16.0)).pt(px(4.0))
            .child(check_row("水平翻转", win.flip_h, cx, |v| v.flip_h = !v.flip_h))
            .child(check_row("垂直翻转", win.flip_v, cx, |v| v.flip_v = !v.flip_v))
            .child(check_row("反交错", win.deinterlace, cx, |v| v.deinterlace = !v.deinterlace)))
        .into_any_element());
    // 音频
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("音频"))
        .child(check_row("捕获麦克风", win.capture_mic, cx, |v| v.capture_mic = !v.capture_mic))
        .child(field("音量 %", &win.volume_ent))
        .into_any_element());
    v
}

// ── 本地视频分组（按 Ui.html：文件分组内仅路径+浏览、循环播放，无多余文案） ──
fn video_sections(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> Vec<AnyElement> {
    vec![div().flex().flex_col().gap(px(4.0))
        .child(sec_title("文件"))
        .child(div().flex().flex_row().gap(px(8.0)).items_center()
            .child(div().flex_1().child(Input::new(&win.video_path_ent)))
            .child(video_browse_btn(win, cx)))
        .child(Checkbox::new("video-loop")
            .label("循环播放")
            .checked(win.video_loop)
            .on_click(cx.listener(|v, checked, _w, cx| {
                v.video_loop = *checked;
                cx.notify();
            })))
        .into_any_element()]
}

// ── 图片分组 ──
fn image_sections(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = Vec::new();
    // 文件
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("文件"))
        .child(div().flex().flex_row().gap(px(8.0)).items_center()
            .child(div().flex_1().child(Input::new(&win.path_ent)))
            .child(browse_btn(win, cx)))
        .into_any_element());
    // 画面与变换
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("画面与变换"))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(field("位置 X", &win.x_ent))
            .child(field("位置 Y", &win.y_ent)))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(field("缩放 %", &win.scale_ent))
            .child(field("旋转 °", &win.rotate_ent)))
        .child(field("不透明度 %", &win.opacity_ent))
        .into_any_element());
    // 适配方式
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("适配方式"))
        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("适配")).child(Select::new(&win.fit_sel)))
        .into_any_element());
    // 翻转（圆角 / 边框 / 混合模式暂未进入合成管线，不在属性面板提供虚假开关）
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("翻转"))
        .child(div().flex().gap(px(16.0)).pt(px(4.0))
            .child(check_row("水平翻转", win.flip_h, cx, |v| v.flip_h = !v.flip_h))
            .child(check_row("垂直翻转", win.flip_v, cx, |v| v.flip_v = !v.flip_v)))
        .into_any_element());
    v
}

// ── 文本源分组（价格牌 / 优惠贴片 / 课程标题） ──
fn text_sections(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> Vec<AnyElement> {
    vec![
        div().flex().flex_col().gap(px(4.0))
            .child(sec_title("文本内容"))
            .child(div().h(px(84.0)).overflow_hidden().child(Textarea::new(&win.text_ent)))
            .into_any_element(),
        div().flex().flex_col().gap(px(4.0))
            .child(sec_title("字体与配色"))
            .child(field("字号 px", &win.font_size_ent))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("文字颜色 #RRGGBB", &win.text_color_ent))
                .child(field("背景颜色 #RRGGBBAA", &win.text_bg_ent)))
            .child(div().flex().flex_row().gap(px(12.0)).items_center()
                .child(div().flex_1().flex().flex_col().gap(px(4.0))
                    .child(opt_label("对齐")).child(Select::new(&win.text_align_sel)))
                .child(check_row("加粗", win.text_bold, cx, |v| v.text_bold = !v.text_bold)))
            .into_any_element(),
        div().flex().flex_col().gap(px(4.0))
            .child(sec_title("画面与变换"))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("位置 X", &win.x_ent))
                .child(field("位置 Y", &win.y_ent)))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("缩放 %", &win.scale_ent))
                .child(field("旋转 °", &win.rotate_ent)))
            .child(field("不透明度 %", &win.opacity_ent))
            .into_any_element(),
    ]
}

// ── 窗口采集分组 ──
fn window_sections(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> Vec<AnyElement> {
    vec![
        div().flex().flex_col().gap(px(4.0))
            .child(sec_title("窗口"))
            .child(div().flex_1().flex().flex_col().gap(px(4.0))
                .child(opt_label("采集窗口（已过滤本程序自身）"))
                .child(Select::new(&win.win_sel)))
            .into_any_element(),
        div().flex().flex_col().gap(px(4.0))
            .child(sec_title("捕获与帧率"))
            .child(check_row("包含鼠标光标", win.capture_cursor, cx, |v| v.capture_cursor = !v.capture_cursor))
            .child(div().flex_1().flex().flex_col().gap(px(4.0))
                .child(opt_label("帧率")).child(Select::new(&win.screen_fps_sel)))
            .into_any_element(),
        div().flex().flex_col().gap(px(4.0))
            .child(sec_title("画面与变换"))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("位置 X", &win.x_ent))
                .child(field("位置 Y", &win.y_ent)))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("缩放 %", &win.scale_ent))
                .child(field("旋转 °", &win.rotate_ent)))
            .child(field("不透明度 %", &win.opacity_ent))
            .into_any_element(),
    ]
}

// ── 屏幕采集分组 ──
fn screen_sections(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = Vec::new();
    let mode = win.capture_mode_sel.read(cx).selected_value().cloned().unwrap_or_else(|| "全屏".into());
    // 显示器（多屏电脑选择采集对象）
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("显示器"))
        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("采集屏幕")).child(Select::new(&win.screen_sel)))
        .into_any_element());
    // 捕获模式
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("捕获模式"))
        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("模式")).child(Select::new(&win.capture_mode_sel)))
        .into_any_element());
    // 自定义区域
    if mode == "自定义区域" {
        v.push(div().flex().flex_col().gap(px(4.0))
            .child(sec_title("捕获区域（预览坐标 1920×1080）"))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("X", &win.region_x_ent))
                .child(field("Y", &win.region_y_ent)))
            .child(div().flex().flex_row().gap(px(12.0))
                .child(field("宽", &win.region_w_ent))
                .child(field("高", &win.region_h_ent)))
            .into_any_element());
    }
    // 光标与帧率
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("光标与帧率"))
        .child(check_row("包含鼠标光标", win.capture_cursor, cx, |v| v.capture_cursor = !v.capture_cursor))
        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(opt_label("帧率")).child(Select::new(&win.screen_fps_sel)))
        .into_any_element());
    // 画面与变换
    v.push(div().flex().flex_col().gap(px(4.0))
        .child(sec_title("画面与变换"))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(field("位置 X", &win.x_ent))
            .child(field("位置 Y", &win.y_ent)))
        .child(div().flex().flex_row().gap(px(12.0))
            .child(field("缩放 %", &win.scale_ent))
            .child(field("旋转 °", &win.rotate_ent)))
        .child(field("不透明度 %", &win.opacity_ent))
        .child(div().flex().gap(px(16.0)).pt(px(4.0))
            .child(check_row("水平翻转", win.flip_h, cx, |v| v.flip_h = !v.flip_h))
            .child(check_row("垂直翻转", win.flip_v, cx, |v| v.flip_v = !v.flip_v)))
        .into_any_element());
    v
}

// ── 小部件 ──
fn sec_title(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_MUTED)).pb(px(4.0)).border_b_1().border_color(rgb(BORDER)).child(text.to_string())
}
fn opt_label(text: &str) -> impl IntoElement {
    div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(text.to_string())
}
fn field(label: &str, ent: &Entity<InputState>) -> AnyElement {
    div().flex().flex_col().gap(px(4.0))
        .child(opt_label(label))
        .child(Input::new(ent))
        .into_any_element()
}
fn check_row(label: &str, checked: bool, cx: &mut Context<SourcePropsWindow>, f: impl Fn(&mut SourcePropsWindow) + 'static) -> AnyElement {
    div().flex().items_center().gap(px(8.0)).text_xs().text_color(rgb(TEXT_PRIMARY))
        .child(div().w(px(14.0)).h(px(14.0)).rounded_sm().border_1().border_color(rgb(BORDER))
            .flex().items_center().justify_center()
            .child(if checked { div().w(px(8.0)).h(px(8.0)).rounded_sm().bg(rgb(ACCENT)) } else { div() }))
        .child(div().child(label.to_string()))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| { f(v); cx.notify(); }))
        .into_any_element()
}
/// 在独立线程打开文件对话框，避免 GPUI UI 线程的 COM 状态与 rfd 的
/// CoInitializeEx(STA) 冲突（此前在 UI 线程直接调用导致进程 fast-fail 0xc0000409）。
fn pick_file_on_thread(build: impl FnOnce(rfd::FileDialog) -> rfd::FileDialog + Send + 'static) -> Option<std::path::PathBuf> {
    let handle = std::thread::Builder::new()
        .name("file-picker".into())
        .spawn(move || {
            let dialog = build(rfd::FileDialog::new());
            // 兜底：即便 rfd 内部 panic 也不让它传播到 UI 线程
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dialog.pick_file()));
            match result {
                Ok(p) => p,
                Err(_) => { log::error!("[FilePicker] pick_file panic (caught)"); None }
            }
        })
        .ok()?;
    handle.join().ok().flatten()
}

fn browse_btn(win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> AnyElement {
    let ent = win.path_ent.clone();
    div().px(px(12.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("浏览")
        .on_mouse_down(MouseButton::Left, cx.listener(move |_v, _e, window, cx| {
            if let Some(p) = pick_file_on_thread(|d| d.add_filter("图片", &["png", "jpg", "jpeg", "bmp", "gif", "webp"])) {
                let p = p.to_string_lossy().to_string();
                ent.update(cx, |st, c| { st.set_value(p, window, c); });
            }
        }))
        .into_any_element()
}
fn video_browse_btn(_win: &SourcePropsWindow, cx: &mut Context<SourcePropsWindow>) -> AnyElement {
    let ent = _win.video_path_ent.clone();
    div().px(px(12.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("浏览")
        .on_mouse_down(MouseButton::Left, cx.listener(move |_v, _e, window, cx| {
            if let Some(p) = pick_file_on_thread(|d| d) {
                let p = p.to_string_lossy().to_string();
                ent.update(cx, |st, c| { st.set_value(p, window, c); });
            }
        }))
        .into_any_element()
}
fn cancel_btn(cx: &mut Context<SourcePropsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("取消")
        .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, w, _cx| { w.remove_window(); }))
        .into_any_element()
}
fn apply_btn(cx: &mut Context<SourcePropsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().border_1().border_color(rgb(BORDER))
        .text_color(rgb(TEXT_SECONDARY)).text_xs().cursor_pointer().child("应用")
        .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, _w, cx| { v.apply(cx); }))
        .into_any_element()
}
fn ok_btn(cx: &mut Context<SourcePropsWindow>) -> AnyElement {
    div().px(px(16.0)).py(px(6.0)).rounded_sm().bg(rgb(ACCENT))
        .text_color(rgb(0xffffff)).text_xs().cursor_pointer().child("确定")
        .on_mouse_down(MouseButton::Left, cx.listener(|v, _e, w, cx| { v.apply(cx); w.remove_window(); }))
        .into_any_element()
}
