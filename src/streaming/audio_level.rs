//! 实时音频电平监控（仅采集 + 计算 RMS/Peak dB，不编码、不推流）。
//!
//! 供「混音器通道条电平表」与「设置弹窗全量程电平表」作为数据源。
//!
//! **为什么不用 cpal**：cpal 把 WASAPI 捕获线程设为 `THREAD_PRIORITY_TIME_CRITICAL`，
//! 只要常驻一条输入流，音频引擎高频 signal 就频繁抢占主线程，在本机/声卡驱动组合下
//! 表现为「双核占满、UI 分隔线拖不动」。无论常驻还是脉冲式（反复 build 流）都治不了。
//!
//! **改用原生 WASAPI 共享模式轮询 + 普通优先级线程**：捕获线程无数据时 `sleep(10ms)`，
//! 有数据才计算 RMS/Peak；普通优先级不抢主线程 → CPU 占用趋近于 0（与 OBS 一致），
//! 电平条照常跳动，老师推流前可自检麦克风/扬声器。系统声音用
//! `AUDCLNT_STREAMFLAGS_LOOPBACK` 抓默认渲染端点（原生支持，无需 Stereo Mix）。

use crate::pcpush_ui::types::SourceType;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// 音频源种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioKind {
    /// 麦克风（音频输入）
    Mic,
    /// 系统声音（音频输出 loopback）
    SystemAudio,
}

/// 一帧瞬时电平（dBFS，通常 -60..0）
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioLevel {
    /// RMS 电平（dBFS）
    pub rms_db: f32,
    /// 峰值电平（dBFS）
    pub peak_db: f32,
    /// 峰值保持（dBFS），缓慢回落
    pub peak_hold_db: f32,
}

impl AudioLevel {
    /// 把 dBFS 归一化到 0..1（静音底 -60 → 0，满幅 0 → 1）
    pub fn norm(db: f32) -> f32 {
        ((db + 60.0) / 60.0).clamp(0.0, 1.0)
    }
    /// RMS 归一化值
    pub fn rms_norm(&self) -> f32 {
        Self::norm(self.rms_db)
    }
    /// 峰值归一化值
    pub fn peak_norm(&self) -> f32 {
        Self::norm(self.peak_db)
    }
    /// 峰值保持归一化值
    pub fn peak_hold_norm(&self) -> f32 {
        Self::norm(self.peak_hold_db)
    }
}

// 跨平台：非 Windows 提供空实现（本软件目标为 Windows）
#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;
    pub fn start_monitor(
        _kind: AudioKind,
        _device_query: &str,
    ) -> Option<(Arc<Mutex<AudioLevel>>, Arc<AtomicBool>, thread::JoinHandle<()>)> {
        None
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use windows::core::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Threading::*;

    // IAudioCaptureClient 等 COM 接口指针本质是对原生指针的包装（NonNull<c_void>），
    // 默认 !Send。它在整个生命周期内只被工作线程独占使用，启动时跨线程发送一次是安全的，
    // 故在此显式声明 Send。
    struct SendCapture(IAudioCaptureClient);
    unsafe impl Send for SendCapture {}

    pub fn start_monitor(
        kind: AudioKind,
        _device_query: &str,
    ) -> Option<(Arc<Mutex<AudioLevel>>, Arc<AtomicBool>, thread::JoinHandle<()>)> {
        let shared: Arc<Mutex<AudioLevel>> = Arc::new(Mutex::new(AudioLevel::default()));
        let stop = Arc::new(AtomicBool::new(false));

        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let (flow, loopback) = match kind {
                AudioKind::Mic => (eCapture, false),
                AudioKind::SystemAudio => (eRender, true),
            };
            let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
            let client: IAudioClient = device.Activate::<IAudioClient>(CLSCTX_ALL, None).ok()?;
            let mix: *mut WAVEFORMATEX = client.GetMixFormat().ok()?;
            let (channels, bytes_per_sample, is_float) = parse_format(mix);
            // 采用标准「共享模式轮询」捕获（不依赖 EVENTCALLBACK / 自建事件），
            // 捕获线程在无数据时 sleep 10ms，CPU 趋近 0，电平条照常跳动。
            let mut flags: u32 = 0;
            if loopback {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, mix, None)
                .ok()?;
            let capture = SendCapture(client.GetService::<IAudioCaptureClient>().ok()?);
            client.Start().ok()?;

            let shared2 = shared.clone();
            let stop2 = stop.clone();
            let handle = thread::Builder::new()
                .name("audio_meter".into())
                .spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                        run_loop(
                            capture,
                            channels,
                            bytes_per_sample,
                            is_float,
                            shared2,
                            stop2,
                        );
                    }
                })
                .ok()?;
            Some((shared, stop, handle))
        }
    }

    unsafe fn parse_format(mix: *mut WAVEFORMATEX) -> (usize, usize, bool) {
        let wfx = unsafe { &*mix };
        let channels = wfx.nChannels as usize;
        let bytes = ((wfx.wBitsPerSample as usize) + 7) / 8;
        // 共享模式 WASAPI 几乎总是 IEEE float 32-bit；以字节数为准判断最稳，
        // 避免依赖额外的 KernelStreaming feature（KSDATAFORMAT_SUBTYPE_IEEE_FLOAT）。
        let is_float = bytes == 4;
        (channels, bytes, is_float)
    }

    unsafe fn run_loop(
        capture: SendCapture,
        channels: usize,
        bytes_per_sample: usize,
        is_float: bool,
        shared: Arc<Mutex<AudioLevel>>,
        stop: Arc<AtomicBool>,
    ) {
        let mut sum_sq = 0.0f64;
        let mut peak = 0.0f32;
        let mut count = 0usize;
        let mut last_flush = std::time::Instant::now();
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let pkt = capture.0.GetNextPacketSize().unwrap_or(0);
            if pkt > 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut fl = 0u32;
                capture.0.GetBuffer(&mut data, &mut frames, &mut fl, None, None).ok();
                // 0x2 = AUDCLNT_BUFFERFLAGS_SILENT：该包为静音填充，可忽略
                if (fl & 0x2) == 0 && !data.is_null() {
                    let n = frames as usize * channels;
                    if is_float && bytes_per_sample == 4 {
                        let slice = std::slice::from_raw_parts(data as *const f32, n);
                        for &v in slice {
                            let x = v as f32;
                            sum_sq += (x as f64) * (x as f64);
                            let a = x.abs();
                            if a > peak {
                                peak = a;
                            }
                            count += 1;
                        }
                    } else if bytes_per_sample == 2 {
                        let slice = std::slice::from_raw_parts(data as *const i16, n);
                        for &v in slice {
                            let x = v as f32 / 32768.0;
                            sum_sq += (x as f64) * (x as f64);
                            let a = x.abs();
                            if a > peak {
                                peak = a;
                            }
                            count += 1;
                        }
                    }
                }
                capture.0.ReleaseBuffer(frames).ok();
            } else {
                // 无数据时空等待，避免忙轮询占满 CPU（≈100 次/秒唤醒，开销可忽略）
                thread::sleep(Duration::from_millis(10));
            }
            // 每 ~30ms 刷新一次共享电平，避免过于频繁锁 Mutex
            if last_flush.elapsed() >= Duration::from_millis(30) {
                flush(&shared, sum_sq, peak, count);
                sum_sq = 0.0;
                peak = 0.0;
                count = 0;
                last_flush = std::time::Instant::now();
            }
        }
    }

    fn flush(shared: &Arc<Mutex<AudioLevel>>, sum_sq: f64, peak: f32, count: usize) {
        let rms = if count > 0 {
            ((sum_sq / count as f64).sqrt()) as f32
        } else {
            0.0
        };
        let rms_db = if rms > 1e-7 {
            20.0 * rms.log10()
        } else {
            -60.0
        };
        let peak_db = if peak > 1e-7 {
            20.0 * peak.log10()
        } else {
            -60.0
        };
        if let Ok(mut l) = shared.lock() {
            l.rms_db = rms_db;
            if peak_db >= l.peak_hold_db {
                l.peak_hold_db = peak_db;
            } else {
                l.peak_hold_db = (l.peak_hold_db - 0.4).max(peak_db).max(-60.0);
            }
            l.peak_db = peak_db;
        }
    }
}

/// 后台监控器：持有一条原生 WASAPI 事件驱动流（普通优先级线程），持续写入电平。
pub struct AudioMonitor {
    shared: Arc<Mutex<AudioLevel>>,
    stop: Arc<AtomicBool>,
    _thread: Option<thread::JoinHandle<()>>,
}

impl AudioMonitor {
    /// 启动一路监控（原生 WASAPI 事件驱动，普通优先级线程）。
    /// - `kind`：麦克风 / 系统声音。
    /// - `device_query`：指定设备名；空字符串表示「系统默认设备」（当前实现用默认端点）。
    /// 失败返回 `None`（如无任何音频设备）。
    pub fn start(kind: AudioKind, device_query: &str) -> Option<Self> {
        let (shared, stop, thread) = imp::start_monitor(kind, device_query)?;
        Some(Self {
            shared,
            stop,
            _thread: Some(thread),
        })
    }

    /// 读取当前电平快照
    pub fn level(&self) -> AudioLevel {
        self.shared.lock().map(|l| *l).unwrap_or_default()
    }

    /// 取出共享电平句柄（弹窗可直接读，免去绕道 app）
    pub fn level_arc(&self) -> Arc<Mutex<AudioLevel>> {
        self.shared.clone()
    }
}

impl Drop for AudioMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self._thread.take() {
            let _ = h.join();
        }
    }
}

// ---- 设备枚举（用于设置弹窗下拉框）：仍用 cpal 仅枚举设备名，不起流、不占 CPU ----
use cpal::traits::{DeviceTrait, HostTrait};

const LOOPBACK_KEYWORDS: &[&str] = &[
    "Stereo Mix",
    "Wave Out",
    "Loopback",
    "混音",
    "立体声",
];

fn is_loopback(name: &str) -> bool {
    LOOPBACK_KEYWORDS.iter().any(|k| name.contains(k))
}

/// 枚举某类音频源可选设备名（用于设置弹窗下拉框）
pub fn list_audio_devices(kind: AudioKind) -> Vec<String> {
    let host = cpal::default_host();
    match kind {
        AudioKind::Mic => host
            .input_devices()
            .map(|devs| devs.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default(),
        AudioKind::SystemAudio => host
            .input_devices()
            .map(|devs| {
                devs.filter_map(|d| d.name().ok())
                    .filter(|n| is_loopback(n))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// 把 AudioKind 对应到 SourceType
pub fn source_type_of(kind: AudioKind) -> SourceType {
    match kind {
        AudioKind::Mic => SourceType::Mic,
        AudioKind::SystemAudio => SourceType::SystemAudio,
    }
}

/// 由 SourceType 反推 AudioKind（仅对 Mic / SystemAudio 有意义）
pub fn kind_of_source_type(t: SourceType) -> Option<AudioKind> {
    match t {
        SourceType::Mic => Some(AudioKind::Mic),
        SourceType::SystemAudio => Some(AudioKind::SystemAudio),
        _ => None,
    }
}

/// 设备「系统默认」占位文案对应空字符串；反之把空字符串渲染成默认文案时给 UI 用。
pub const DEFAULT_DEVICE_LABEL: &str = "系统默认设备";

/// 给 UI 的刷新间隔（电平表轮询节奏）
pub const METER_POLL_INTERVAL: Duration = Duration::from_millis(50);
