//! firepush 启动器
//!
//! 背景：FFmpeg 的 7 个 DLL 是 exe 的静态导入项，Windows 加载器在进程启动
//! 阶段只搜「exe 同级目录」和 PATH，不搜子目录。因此把 DLL 集中在 FFmpeg/
//! 子目录后，直接双击 firepush.exe 会报「找不到 avfilter-11.dll」。
//!
//! 原理：本启动器先把「exe 同级/FFmpeg」加入 DLL 搜索路径
//! (SetDllDirectory)，该设置会被随后 CreateProcess 创建的子进程继承，
//! 于是主程序能从这个子目录加载静态 DLL。启动器本身是纯 Rust std，
//! 不依赖 FFmpeg，所以能正常启动。
//!
//! 用法：双击 firepush-launcher.exe（它拉起同目录的 firepush.exe）。
//! DLL 实体只需放在 FFmpeg/ 一份。

// GUI 子系统：启动时不弹黑色控制台窗口（与主程序 firepush.exe 一致）。
#![windows_subsystem = "windows"]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;

#[link(name = "kernel32")]
extern "system" {
    fn SetDllDirectoryW(lp_path_name: *const u16) -> i32;
}

fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn main() {
    // 以启动器自身位置为基准，避免依赖当前工作目录
    let exe_dir: PathBuf = match std::env::current_exe() {
        Ok(p) => p.parent().unwrap_or(&p).to_path_buf(),
        Err(e) => {
            eprintln!("[launcher] 无法定位启动器目录: {}", e);
            std::process::exit(1);
        }
    };

    let ffmpeg_dir = exe_dir.join("FFmpeg");
    let core = exe_dir.join("firepush.exe");

    if !core.is_file() {
        eprintln!("[launcher] 找不到主程序: {}", core.display());
        std::process::exit(1);
    }
    if !ffmpeg_dir.is_dir() {
        eprintln!("[launcher] 找不到 FFmpeg 目录: {}", ffmpeg_dir.display());
        std::process::exit(1);
    }

    // 关键：加入 DLL 搜索路径，由子进程继承
    let wide = to_wide(ffmpeg_dir.as_os_str());
    let ok = unsafe { SetDllDirectoryW(wide.as_ptr()) };
    if ok == 0 {
        eprintln!("[launcher] SetDllDirectoryW(FFmpeg) 失败，将依赖系统默认路径");
    } else {
        eprintln!("[launcher] DLL 搜索路径已加入: {}", ffmpeg_dir.display());
    }

    // 拉起主程序并传递退出码
    match Command::new(&core).current_dir(&exe_dir).status() {
        Ok(st) => std::process::exit(st.code().unwrap_or(0)),
        Err(e) => {
            eprintln!("[launcher] 启动 firepush.exe 失败: {}", e);
            std::process::exit(1);
        }
    }
}
