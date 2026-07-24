// Windows 下以 GUI 子系统链接最终可执行文件，启动时不弹控制台黑窗。
// 通过 build script 注入链接参数，仅作用于 firepush 这个 bin 包，
// 不会影响 proc-macro / dylib 依赖（它们需要 DllMainCRTStartup 入口，不能用 mainCRTStartup）。
fn main() {
    if cfg!(target_os = "windows") {
        println!("cargo:rustc-link-arg=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg=/ENTRY:mainCRTStartup");
    }
}
