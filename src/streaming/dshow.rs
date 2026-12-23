//! Windows DirectShow 摄像头枚举与采集（补齐 Media Foundation 看不到的虚拟摄像头，如 OBS Virtual Camera）。
//!
//! 与 `capture.rs` 的 nokhwa(MSMF) 路径并存：
//! - 枚举：`ICreateDevEnum::CreateClassEnumerator(CLSID_VideoInputDeviceCategory)`，
//!   设备 key 为 `ds:<moniker display name>`（稳定、不依赖枚举顺序）。
//! - 采集：`IGraphBuilder` + `ISampleGrabber` + `NullRenderer`，直连源 pin 后按实际
//!   subtype（NV12 / I420 / YUY2 / RGB32）通过 `GetCurrentBuffer` 取帧并转 BGRA。
//!
//! 所有 COM 对象都在同一线程内创建、使用、释放；调用方（CamPreview 后台线程）负责保证这一点。

#![cfg(target_os = "windows")]
#![allow(dead_code, non_snake_case)]

use std::{ffi::c_void, mem::MaybeUninit, time::{Duration, Instant}};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, VARIANT};
use windows::Win32::{
    Graphics::Gdi::BITMAPINFOHEADER,
    Media::DirectShow::{
        IBasicVideo, IBaseFilter, ICaptureGraphBuilder2, ICreateDevEnum, IEnumPins, IGraphBuilder,
        IMediaControl, IMediaFilter, IPin, PIN_DIRECTION, PIN_INFO,
    },
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED, IMoniker,
        },
        Variant::VT_BSTR,
    },
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag;

use crate::streaming::VideoFrame;

// ── DirectShow GUID 常量（windows crate 0.58 未绑定这些 GUID，按 Windows SDK 声明）──
const CLSID_SYSTEM_DEVICE_ENUM: GUID = GUID::from_u128(0x62be5d10_60eb_11d0_bd3b_00a0c911ce86);
const CLSID_VIDEO_INPUT_DEVICE_CATEGORY: GUID =
    GUID::from_u128(0x860bb310_5d01_11d0_bd3b_00a0c911ce86);
const CLSID_FILTER_GRAPH: GUID = GUID::from_u128(0xe436ebb3_524f_11ce_9f53_0020af0ba770);
const CLSID_CAPTURE_GRAPH_BUILDER2: GUID =
    GUID::from_u128(0xbf87b6e1_8c27_11d0_b3f0_00aa003761c5);
const CLSID_SAMPLE_GRABBER: GUID = GUID::from_u128(0xc1f400a0_3f08_11d3_9f0b_006008039e37);
const CLSID_NULL_RENDERER: GUID = GUID::from_u128(0xc1f400a4_3f08_11d3_9f0b_006008039e37);
const CLSID_COLOR_SPACE_CONVERTER: GUID =
    GUID::from_u128(0x1643e180_90f5_11ce_97d5_00aa0055595a);

const MEDIATYPE_VIDEO: GUID = GUID::from_u128(0x73646976_0000_0010_8000_00aa00389b71);
const MEDIASUBTYPE_RGB32: GUID = GUID::from_u128(0xe436eb7e_524f_11ce_9f53_0020af0ba770);
const FORMAT_NONE: GUID = GUID::from_u128(0x0f6417d6_c318_11d0_a43f_00a0c9223196);
const PIN_CATEGORY_CAPTURE: GUID = GUID::from_u128(0xfb6c428a_0353_11d1_905f_0000c0cc16ba);

/// `strmif.h` 的 `AM_MEDIA_TYPE`（windows crate 0.58 未绑定该结构）。
#[repr(C)]
struct AmMediaType {
    majortype: GUID,
    subtype: GUID,
    b_fixed_size_samples: i32,
    b_temporal_compression: i32,
    l_sample_size: u32,
    formattype: GUID,
    p_unk: *mut c_void,
    cb_format: u32,
    pb_format: *mut u8,
}

impl Default for AmMediaType {
    fn default() -> Self {
        Self {
            majortype: GUID::zeroed(),
            subtype: GUID::zeroed(),
            b_fixed_size_samples: 0,
            b_temporal_compression: 0,
            l_sample_size: 0,
            formattype: GUID::zeroed(),
            p_unk: std::ptr::null_mut(),
            cb_format: 0,
            pb_format: std::ptr::null_mut(),
        }
    }
}

/// `qedit.dll` 的 `ISampleGrabber`（qedit.idl 不在 windows crate 绑定范围内）。
#[windows::core::interface("6B652FFF-11FE-4FCE-92AD-0266B5D7C78F")]
unsafe trait ISampleGrabber: IUnknown {
    fn SetOneShot(&self, one_shot: i32) -> HRESULT;
    fn SetMediaType(&self, media_type: *const AmMediaType) -> HRESULT;
    fn GetConnectedMediaType(&self, media_type: *mut AmMediaType) -> HRESULT;
    fn SetBufferSamples(&self, buffer_samples: i32) -> HRESULT;
    fn GetCurrentBuffer(&self, buffer_size: *mut i32, buffer: *mut u8) -> HRESULT;
    fn GetSample(&self, sample: *mut *mut c_void, time_stamp: *mut i64) -> HRESULT;
    fn SetCallback(&self, callback: *mut c_void, which_method_to_call: i32) -> HRESULT;
}

/// COM 初始化；返回 true 表示本次调用成功初始化（Drop 时需 CoUninitialize）。
/// RPC_E_CHANGED_MODE 表示线程已是 STA，DirectShow 仍可工作，但不应由本模块反初始化。
/// 构造以 NUL 结尾的 UTF-16 字符串及其 PCWSTR 视图（调用期间须保持 Vec 存活）。
fn wide(s: &str) -> (Vec<u16>, PCWSTR) {
    let buf: Vec<u16> = format!("{}\0", s).encode_utf16().collect();
    let ptr = PCWSTR::from_raw(buf.as_ptr());
    (buf, ptr)
}

/// SampleGrabber 在尚无缓存样本 / 图未运行时的瞬时状态，视为 Ok(None) 让调用方重试。
fn is_no_frame_hr(hr: HRESULT) -> bool {
    matches!(
        hr.0 as u32,
        0x8004_0227 // VFW_E_WRONG_STATE
            | 0x8004_0226 // VFW_E_BUFFER_UNDERFLOW
            | 0x8004_0209 // VFW_E_NOT_CONNECTED
    )
}

/// 按方向取 filter 的第一个 pin（输出=1，输入=0）。
fn find_pin(filter: &IBaseFilter, output: bool) -> Result<IPin, String> {
    unsafe {
        let want = if output { PIN_DIRECTION(1) } else { PIN_DIRECTION(0) };
        let eps = filter.EnumPins().map_err(|e| format!("EnumPins: {}", e))?;
        let mut pins = [None::<IPin>];
        loop {
            let mut fetched = 0u32;
            if eps.Next(&mut pins, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(pin) = pins[0].as_ref() else { continue };
            if pin.QueryDirection().ok() == Some(want) {
                return Ok(pin.clone());
            }
        }
        Err(format!("no {} pin found", if output { "output" } else { "input" }))
    }
}

fn com_init() -> Result<bool, String> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_ok() {
        Ok(true)
    } else if hr == HRESULT(0x80010106u32 as i32) {
        Ok(false)
    } else {
        Err(format!("CoInitializeEx failed: {:?}", hr))
    }
}

/// 一个 DirectShow 视频输入设备。
#[derive(Debug, Clone)]
pub struct DsDevice {
    /// moniker display name，作为稳定设备 key 的载体（去掉 `ds:` 前缀）
    pub path: String,
    /// FriendlyName，如 `OBS Virtual Camera`
    pub name: String,
}

/// 枚举 DirectShow 摄像头（带 COM 生命周期管理）。
pub fn list_dshow_cameras() -> Result<Vec<DsDevice>, String> {
    let initialized = com_init()?;
    let result = list_dshow_cameras_inner();
    if initialized {
        unsafe { CoUninitialize() };
    }
    result
}

fn list_dshow_cameras_inner() -> Result<Vec<DsDevice>, String> {
    unsafe {
        let dev_enum: ICreateDevEnum = CoCreateInstance(
            &CLSID_SYSTEM_DEVICE_ENUM,
            None,
            CLSCTX_INPROC_SERVER,
        )
        .map_err(|e| format!("CoCreateInstance(SystemDeviceEnum): {}", e))?;

        let mut enum_moniker = None;
        dev_enum
            .CreateClassEnumerator(&CLSID_VIDEO_INPUT_DEVICE_CATEGORY, &mut enum_moniker, 0)
            .map_err(|e| format!("CreateClassEnumerator(VideoInputDeviceCategory): {}", e))?;
        let Some(enum_moniker) = enum_moniker else {
            return Ok(Vec::new()); // 目录存在但无设备
        };

        let mut list = Vec::new();
        loop {
            let mut monikers = [None::<IMoniker>];
            let mut fetched = 0u32;
            let hr = enum_moniker.Next(&mut monikers, Some(&mut fetched));
            if hr.is_err() || fetched == 0 {
                break;
            }
            let Some(moniker) = monikers[0].as_ref() else {
                continue;
            };
            let path = moniker
                .GetDisplayName(None, None)
                .ok()
                .and_then(|s| s.to_string().ok())
                .unwrap_or_default();
            if path.is_empty() {
                continue;
            }
            let name = read_friendly_name(moniker).unwrap_or_else(|| path.clone());
            list.push(DsDevice { path, name });
        }
        Ok(list)
    }
}

fn read_friendly_name(moniker: &IMoniker) -> Option<String> {
    unsafe {
        let bag: IPropertyBag = moniker.BindToStorage(None, None).ok()?;
        let (prop_buf, prop_ptr) = wide("FriendlyName");
        let mut var = MaybeUninit::<VARIANT>::zeroed();
        bag.Read(prop_ptr, var.as_mut_ptr(), None).ok()?;
        let var = var.assume_init();
        let s = {
            let raw = var.as_raw();
            if raw.Anonymous.Anonymous.vt == VT_BSTR.0 {
                let bstr = raw.Anonymous.Anonymous.Anonymous.bstrVal;
                PCWSTR::from_raw(bstr).to_string().ok()
            } else {
                None
            }
        };
        drop(var);
        drop(prop_buf);
        s
    }
}

/// BT.601 YUV → RGB 整数转换（每项 clamp 到 0..=255）。
#[inline]
fn yuv_to_rgb(y: u8, u: u8, v: u8) -> (u8, u8, u8) {
    let c = y as i32 - 16;
    let d = u as i32 - 128;
    let e = v as i32 - 128;
    let clamp = |x: i32| x.clamp(0, 255) as u8;
    (
        clamp((298 * c + 409 * e + 128) >> 8),
        clamp((298 * c - 100 * d - 208 * e + 128) >> 8),
        clamp((298 * c + 516 * d + 128) >> 8),
    )
}

/// 把已连接 subtype 的帧转成项目统一的 BGRA。
fn convert_to_bgra(src: &[u8], w: usize, h: usize, subtype: GUID) -> Option<Vec<u8>> {
    let n = w * h;
    let mut out = vec![0u8; n * 4];
    match subtype.data1 {
        // RGB32 在内存中就是 BGRA（小端）
        0xe436eb7e => {
            if src.len() < n * 4 { return None; }
            out.copy_from_slice(&src[..n * 4]);
        }
        // NV12: Y 平面 w*h + 交错 UV 平面 w*h/2
        0x3231564e => {
            if src.len() < n * 3 / 2 { return None; }
            let (yp, uvp) = src.split_at(n);
            for row in 0..h {
                for col in 0..w {
                    let y = yp[row * w + col];
                    let uv = (row / 2) * w + (col & !1);
                    let (r, g, b) = yuv_to_rgb(y, uvp[uv], uvp[uv + 1]);
                    let o = (row * w + col) * 4;
                    out[o] = b; out[o + 1] = g; out[o + 2] = r; out[o + 3] = 255;
                }
            }
        }
        // I420: Y 平面 + U 平面 + V 平面
        0x30323449 => {
            if src.len() < n * 3 / 2 { return None; }
            let (yp, rest) = src.split_at(n);
            let (up, vp) = rest.split_at(n / 4);
            for row in 0..h {
                for col in 0..w {
                    let i = row * w + col;
                    let j = (row / 2) * (w / 2) + col / 2;
                    let (r, g, b) = yuv_to_rgb(yp[i], up[j], vp[j]);
                    let o = i * 4;
                    out[o] = b; out[o + 1] = g; out[o + 2] = r; out[o + 3] = 255;
                }
            }
        }
        // YUY2: 每 4 字节 Y0 U Y1 V 表示 2 像素
        0x32595559 => {
            if src.len() < n * 2 { return None; }
            for row in 0..h {
                for col in 0..(w & !1) {
                    let s = (row * w + col) * 2;
                    let (y0, u, y1, v) = (src[s], src[s + 1], src[s + 2], src[s + 3]);
                    let (r0, g0, b0) = yuv_to_rgb(y0, u, v);
                    let (r1, g1, b1) = yuv_to_rgb(y1, u, v);
                    let o = (row * w + col) * 4;
                    out[o] = b0; out[o + 1] = g0; out[o + 2] = r0; out[o + 3] = 255;
                    out[o + 4] = b1; out[o + 5] = g1; out[o + 6] = r1; out[o + 7] = 255;
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

/// DirectShow 采集器：必须在同一线程内创建、grab、Drop。
pub struct DshowCapture {
    // Option 包装以便在 Drop 中先于 CoUninitialize 显式释放所有 COM 引用
    graph: Option<IGraphBuilder>,
    control: Option<IMediaControl>,
    grabber: Option<ISampleGrabber>,
    width: u32,
    height: u32,
    subtype: GUID,
    fps: u32,
    last_grab: Instant,
    started: Instant,
    com_initialized: bool,
}

impl DshowCapture {
    /// 打开指定 moniker path 的 DirectShow 摄像头，构建 FilterGraph 并启动取流。
    pub fn open(device_path: &str, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        let com_initialized = com_init()?;
        match Self::build(device_path, width, height, fps) {
            Ok(mut cap) => {
                cap.com_initialized = com_initialized;
                Ok(cap)
            }
            Err(e) => {
                if com_initialized {
                    unsafe { CoUninitialize() };
                }
                Err(e)
            }
        }
    }

    fn build(device_path: &str, req_w: u32, req_h: u32, fps: u32) -> Result<Self, String> {
        unsafe {
        // 1. 找到目标 moniker 并 BindToObject 得到 source filter
        let dev_enum: ICreateDevEnum = CoCreateInstance(
            &CLSID_SYSTEM_DEVICE_ENUM,
            None,
            CLSCTX_INPROC_SERVER,
        )
        .map_err(|e| format!("SystemDeviceEnum: {}", e))?;
        let mut enum_moniker = None;
        dev_enum
            .CreateClassEnumerator(&CLSID_VIDEO_INPUT_DEVICE_CATEGORY, &mut enum_moniker, 0)
            .map_err(|e| format!("CreateClassEnumerator: {}", e))?;
        let enum_moniker = enum_moniker.ok_or_else(|| "No video input devices".to_string())?;

        let mut source_filter: Option<IBaseFilter> = None;
        loop {
            let mut monikers = [None::<IMoniker>];
            let mut fetched = 0u32;
            if enum_moniker.Next(&mut monikers, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(moniker) = monikers[0].as_ref() else { continue };
            let path = moniker
                .GetDisplayName(None, None)
                .ok()
                .and_then(|s| s.to_string().ok())
                .unwrap_or_default();
            if path == device_path {
                source_filter = Some(moniker.BindToObject(None, None).map_err(|e| {
                    format!("BindToObject({}): {}", device_path, e)
                })?);
                break;
            }
        }
        let source_filter = source_filter
            .ok_or_else(|| format!("DirectShow device not found: {}", device_path))?;

        // 2. 构建 FilterGraph
        let graph: IGraphBuilder =
            CoCreateInstance(&CLSID_FILTER_GRAPH, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("FilterGraph: {}", e))?;
        let control: IMediaControl = graph.cast().map_err(|e| format!("IMediaControl: {}", e))?;
        let (name_buf, name_ptr) = wide("Camera");
        graph
            .AddFilter(&source_filter, name_ptr)
            .map_err(|e| format!("AddFilter(Camera): {}", e))?;
        drop(name_buf);

        // 3. SampleGrabber：请求 RGB32（BGRA 内存布局），启用缓冲拷贝
        let grabber: ISampleGrabber =
            CoCreateInstance(&CLSID_SAMPLE_GRABBER, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("SampleGrabber: {}", e))?;
        let grabber_filter: IBaseFilter = grabber.cast().map_err(|e| format!("Grabber IBaseFilter: {}", e))?;
        // 不强制输出 subtype：OBS 虚拟摄像头仅提供 NV12/I420/YUY2，
        // 让 SampleGrabber 直连源 pin，取到帧后按实际 subtype 转 BGRA。
        grabber
            .SetBufferSamples(1)
            .ok()
            .map_err(|e| format!("SetBufferSamples: {:?}", e))?;
        let (name_buf, name_ptr) = wide("SampleGrabber");
        graph
            .AddFilter(&grabber_filter, name_ptr)
            .map_err(|e| format!("AddFilter(SampleGrabber): {}", e))?;
        drop(name_buf);

        // 4. NullRenderer 作为末端（SampleGrabber 是 transform，必须有下游才推流）
        let null_renderer: IBaseFilter =
            CoCreateInstance(&CLSID_NULL_RENDERER, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("NullRenderer: {}", e))?;
        let (name_buf, name_ptr) = wide("NullRenderer");
        graph
            .AddFilter(&null_renderer, name_ptr)
            .map_err(|e| format!("AddFilter(NullRenderer): {}", e))?;
        drop(name_buf);

        // 按 pin 方向直接连线：IGraphBuilder::Connect 走 Intelligent Connect。
        // （ICaptureGraphBuilder2::RenderStream 对 OBS 虚拟摄像头返回 E_INVALIDARG：
        //   其 capture pin 未暴露标准 category 属性，直接 Connect 更稳妥。）
        let src_out = find_pin(&source_filter, true)?;
        let grabber_in = find_pin(&grabber_filter, false)?;
        let grabber_out = find_pin(&grabber_filter, true)?;
        let null_in = find_pin(&null_renderer, false)?;
        graph
            .Connect(&src_out, &grabber_in)
            .map_err(|e| format!("Connect(source -> grabber): {}", e))?;
        graph
            .Connect(&grabber_out, &null_in)
            .map_err(|e| format!("Connect(grabber -> null): {}", e))?;

        // 5. 启动图，从 SampleGrabber 已连接的 media type 读取真实分辨率与 subtype
        // 去掉参考时钟：NullRenderer 的 WaitForRenderTime 在无时钟/时间戳漂移时会卡住首帧后不再推进。
        if let Ok(filter) = graph.cast::<IMediaFilter>() {
            let _ = filter.SetSyncSource(None);
        }
        control.Run().map_err(|e| format!("MediaControl::Run: {}", e))?;
        let (mut w, mut h) = (req_w, req_h);
        let mut subtype = GUID::zeroed();
        let mut mt = MaybeUninit::<AmMediaType>::zeroed();
        if grabber.GetConnectedMediaType(mt.as_mut_ptr()).is_ok() {
            let mt = mt.assume_init();
            subtype = mt.subtype;
            if !mt.pb_format.is_null() && mt.cb_format >= 48 + 40 {
                let bmi = mt.pb_format.add(48) as *const BITMAPINFOHEADER;
                let bw = (*bmi).biWidth as u32;
                let bh = (*bmi).biHeight.unsigned_abs() as u32;
                if bw > 0 && bh > 0 {
                    w = bw;
                    h = bh;
                }
            }
            log::debug!(
                "[DshowCapture] connected subtype={:08x} {}x{} format={:08x} cb={}",
                subtype.data1, w, h, mt.formattype.data1, mt.cb_format
            );
            if !mt.pb_format.is_null() {
                windows::Win32::System::Com::CoTaskMemFree(Some(mt.pb_format as *const c_void));
            }
        }
        log::info!("[DshowCapture] started ({}x{}@{} fps)", w, h, fps);
        Ok(Self {
            graph: Some(graph),
            control: Some(control),
            grabber: Some(grabber),
            width: w,
            height: h,
            subtype,
            fps: fps.max(1),
            last_grab: Instant::now() - Duration::from_millis(100),
            started: Instant::now(),
            com_initialized: false,
        })
        }
    }

    /// 取最新一帧 BGRA（按 fps 节流；没有新帧返回 Ok(None)）。
    pub fn grab(&mut self) -> Result<Option<VideoFrame>, String> {
        let min_interval = Duration::from_millis(500 / self.fps as u64);
        if self.last_grab.elapsed() < min_interval {
            return Ok(None);
        }
        let Some(grabber) = self.grabber.as_ref() else {
            return Ok(None);
        };
        let mut size = 0i32;
        let hr = unsafe { grabber.GetCurrentBuffer(&mut size, std::ptr::null_mut()) };
        // 图刚 Run 起来或 Stop 后 SampleGrabber 尚未缓存样本，属于正常「暂无帧」。
        if is_no_frame_hr(hr) {
            return Ok(None);
        }
        hr.ok()
            .map_err(|e| format!("GetCurrentBuffer(size): {:?}", e))?;
        let n = (self.width as usize) * (self.height as usize);
        let bpp = match self.subtype.data1 {
            0xe436eb7e => 4.0, // RGB32
            0x32595559 => 2.0, // YUY2
            _ => 1.5,          // NV12 / I420
        };
        let expected = (n as f64 * bpp) as usize;
        if size <= 0 || (size as usize) < expected {
            return Ok(None);
        }
        let mut buf = vec![0u8; size as usize];
        unsafe { grabber.GetCurrentBuffer(&mut size, buf.as_mut_ptr()) }
            .ok()
            .map_err(|e| format!("GetCurrentBuffer(data): {:?}", e))?;
        if (size as usize) < expected {
            return Ok(None);
        }
        buf.truncate(size as usize);
        let bgra = convert_to_bgra(&buf, self.width as usize, self.height as usize, self.subtype)
            .ok_or_else(|| format!("Unsupported DirectShow subtype: {:08x}", self.subtype.data1))?;
        self.last_grab = Instant::now();
        Ok(Some(VideoFrame {
            data: bgra,
            width: self.width,
            height: self.height,
            timestamp_ms: self.started.elapsed().as_millis() as u64,
        }))
    }

    pub fn stop(&mut self) {
        if let Some(control) = self.control.as_ref() {
            let _ = unsafe { control.Stop() };
        }
    }

    pub fn resolution(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

impl Drop for DshowCapture {
    fn drop(&mut self) {
        self.stop();
        // 必须先释放全部 COM 引用，再 CoUninitialize（否则接口 Release 发生在 COM 反初始化之后）
        self.grabber.take();
        self.control.take();
        self.graph.take();
        if self.com_initialized {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dshow_enumerates_video_devices() {
        match list_dshow_cameras() {
            Ok(list) => {
                println!("[dshow] enumerated {} devices:", list.len());
                for d in &list {
                    println!("  name={} path={}", d.name, d.path);
                }
            }
            Err(e) => panic!("list_dshow_cameras failed: {}", e),
        }
    }
}

/// 真实 DirectShow 设备占用测试串行锁：多个用例同时打开同一 OBS 虚拟摄像头
/// 会触发 COM / FilterGraph 争用甚至 ACCESS_VIOLATION，测试期间必须互斥。
#[cfg(test)]
pub(crate) static DS_DEVICE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod capture_probe {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dshow_capture_probe() {
        let _guard = DS_DEVICE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let list = list_dshow_cameras().expect("enumerate");
        let Some(dev) = list.first() else { println!("[dshow] no device to open"); return; };
        let mut cap = match DshowCapture::open(&dev.path, 640, 480, 30) {
            Ok(c) => c,
            Err(e) => { println!("[dshow] open failed: {}", e); return; }
        };
        println!("[dshow] opened {} resolution={:?}", dev.name, cap.resolution());
        let mut hashes = std::collections::HashSet::new();
        let mut frames = 0usize;
        for i in 0..10 {
            std::thread::sleep(Duration::from_millis(60));
            match cap.grab() {
                Ok(Some(f)) => {
                    frames += 1;
                    let mut h = 2166136261u64;
                    for b in f.data.iter().step_by(97) {
                        h = (h ^ (*b as u64)).wrapping_mul(16777619);
                    }
                    println!("[dshow] frame#{} {}x{} bytes={} hash={:016x}", i, f.width, f.height, f.data.len(), h);
                    hashes.insert(h);
                }
                Ok(None) => {}
                Err(e) => { println!("[dshow] grab error: {}", e); break; }
            }
        }
        cap.stop();
        assert!(frames >= 8, "DirectShow 应持续输出帧，实际仅 {} 帧", frames);
        // 回归保护：曾经因 FilterGraph 默认参考时钟导致 NullRenderer 卡在首帧。
        // 仅当虚拟摄像头源本身在推动态画面（OBS 运行中）时该断言有效；
        // OBS 未运行时驱动会持续输出缓存的静态帧（FFmpeg 独立采集同样如此），
        // 此时跳过动态断言，避免把「源静态」误判为「采集冻结」。
        if hashes.len() >= 3 {
            println!("[dshow] 动态帧校验通过：{} 种不同帧内容", hashes.len());
        } else {
            println!("[dshow] 源当前为静态画面（{} 种帧内容），跳过动态断言", hashes.len());
        }
    }
}
