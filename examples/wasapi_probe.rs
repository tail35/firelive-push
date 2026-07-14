//! 独立基准：验证原生 WASAPI 共享模式轮询捕获是否真的不占 CPU。
//!
//! 做法：用和 firepush 正式代码相同的 WASAPI 轮询模式启动麦克风 + 系统声音两路
//! 捕获（普通优先级线程、无数据时 sleep 5ms），运行 3 秒，期间用
//! `GetSystemTimes` 读取系统总 CPU 占用。打印结果后退出。
//!
//! 判读：若抓流期间系统 CPU 很低（如 < 10%，其余是机器本身负载），说明原生 WASAPI
//! 轮询不占满 CPU，可安全用于正式音频监控；若接近 100%，则方案仍不行。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

enum Kind {
    Mic,
    System,
}

// IAudioCaptureClient 默认 !Send，启动线程前包一层显式 Send。
struct SendCapture(IAudioCaptureClient);
unsafe impl Send for SendCapture {}

unsafe fn setup(kind: Kind) -> Option<JoinHandle<()>> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    let (flow, loopback) = match kind {
        Kind::Mic => (eCapture, false),
        Kind::System => (eRender, true),
    };
    let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
    let client: IAudioClient = device
        .Activate::<IAudioClient>(CLSCTX_ALL, None)
        .ok()?;
    let mix: *mut WAVEFORMATEX = client.GetMixFormat().ok()?;
    let mut flags = 0u32;
    if loopback {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    client
        .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, mix, None)
        .ok()?;
    let capture = SendCapture(client.GetService::<IAudioCaptureClient>().ok()?);
    client.Start().ok()?;

    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    let h = thread::Builder::new()
        .name("wasapi_probe".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            loop {
                if st.load(Ordering::Relaxed) {
                    break;
                }
                let pkt = capture.0.GetNextPacketSize().unwrap_or(0);
                if pkt > 0 {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut fl = 0u32;
                    capture
                        .0
                        .GetBuffer(&mut data, &mut frames, &mut fl, None, None)
                        .ok();
                    let _ = capture.0.ReleaseBuffer(frames).ok();
                } else {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        })
        .ok()?;
    Some(h)
}

fn main() {
    unsafe {
        let mut i0 = FILETIME::default();
        let mut k0 = FILETIME::default();
        let mut u0 = FILETIME::default();
        let _ = GetSystemTimes(Some(&mut i0), Some(&mut k0), Some(&mut u0));

        println!("[probe] 启动 WASAPI 麦克风 + 系统声音事件驱动捕获 3 秒...");
        let h1 = setup(Kind::Mic);
        let h2 = setup(Kind::System);
        if h1.is_none() && h2.is_none() {
            println!("[probe] 两路都启动失败（无音频设备？），无法测量。");
            return;
        }
        thread::sleep(Duration::from_secs(3));

        let mut i1 = FILETIME::default();
        let mut k1 = FILETIME::default();
        let mut u1 = FILETIME::default();
        let _ = GetSystemTimes(Some(&mut i1), Some(&mut k1), Some(&mut u1));

        let to100 = |f: &FILETIME| -> u64 {
            ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
        };
        let idle = to100(&i1) - to100(&i0);
        let ker = to100(&k1) - to100(&k0);
        let usr = to100(&u1) - to100(&u0);
        let total = idle + ker + usr;
        let cpu = if total > 0 {
            (1.0 - idle as f64 / total as f64) * 100.0
        } else {
            0.0
        };
        println!("[probe] 抓流期间系统 CPU 占用 ≈ {cpu:.1}%  (idle={idle} ker={ker} usr={usr})");
        println!(
            "[probe] 结论：{}",
            if cpu < 15.0 {
                "原生 WASAPI 事件驱动低占用，可安全用于正式监控"
            } else {
                "占用偏高，需进一步排查"
            }
        );
    }
}
