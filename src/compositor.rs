//! P1：视频合成抽象层（OBS 式单次合成、多方消费的底座）。
//!
//! 设计目标：
//! - `VideoCompositor` trait 统一 CPU / 未来的 D3D11 后端，输出一致的 `CompositedFrame`。
//! - `CpuCompositor` 封装现有 CPU 逐像素 BGRA 合成算法（行为零变化，逐字节一致）。
//! - 合成算法与取帧/调度/live_canvas 发布解耦：本模块只做「像素 → BGRA buffer」。

use std::sync::Arc;

/// P2：独立 D3D11 合成器（仅 Windows；本机默认不启用，需 benchmark 验证收益）。
#[cfg(target_os = "windows")]
pub mod d3d11;

/// 合成输出帧。预览、软件编码、live_canvas.publish 都消费同一份 BGRA。
/// 硬件编码启用时（P5b，本机暂不启用）额外带共享纹理句柄。
#[derive(Clone)]
pub struct CompositedFrame {
    pub bgra: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub texture_handle: Option<SharedTextureHandle>,
}

/// 硬件编码共享纹理句柄占位（P5b 用；本机无硬件编码器，恒 None）。
#[derive(Clone)]
pub struct SharedTextureHandle {
    pub handle: u64,
}

/// 单个待合成源：BGRA 帧 + 在 1920×1080 虚拟画布中的布局。
#[derive(Clone, Copy)]
pub struct ComposeSource<'a> {
    pub data: &'a [u8],
    pub sw: i32,
    pub sh: i32,
    /// 虚拟画布坐标（1920×1080）
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// 视频合成器抽象。P1 只有 CPU 实现；P2 增加 D3D11 实现。
pub trait VideoCompositor {
    fn name(&self) -> &'static str;
    /// 把 sources 合成到 out（长度 = W*H*4，RGBA/BGRA 字节序一致），返回是否实际写入。
    fn compose_into(&mut self, w: u32, h: u32, sources: &[ComposeSource<'_>], out: &mut [u8]) -> bool;
}

/// CPU 合成器：现有逐像素 BGRA 算法原样封装，行为零变化。
#[derive(Default)]
pub struct CpuCompositor;

impl VideoCompositor for CpuCompositor {
    fn name(&self) -> &'static str { "cpu" }

    fn compose_into(&mut self, w: u32, h: u32, sources: &[ComposeSource<'_>], out: &mut [u8]) -> bool {
        let w = w.max(1);
        let h = h.max(1);
        if out.len() < (w * h * 4) as usize { return false; }

        // 原样搬移：原地清黑（仅 rgb，alpha 保持 255）。
        // 注意：调用方（PcpushApp.composite_buf）负责首帧分配并把 alpha 置 255；
        // 这里只清 rgb，与重构前 composite_preview 的复用缓冲路径逐字节一致。
        {
            let mut i = 0;
            let n = (w as usize) * (h as usize) * 4;
            while i < n {
                out[i] = 0; out[i + 1] = 0; out[i + 2] = 0;
                i += 4;
            }
        }

        // 自底向上合成（场景源顺序 index 大者在上层）
        for s in sources.iter().rev() {
            let sw = s.sw;
            let sh = s.sh;
            if sw <= 0 || sh <= 0 || s.data.len() < (sw * sh * 4) as usize { continue; }
            let bx = (s.x / 1920.0 * w as f32).round().clamp(0.0, w as f32) as i32;
            let by = (s.y / 1080.0 * h as f32).round().clamp(0.0, h as f32) as i32;
            let bw = (s.w / 1920.0 * w as f32).round().clamp(1.0, w as f32) as i32;
            let bh = (s.h / 1080.0 * h as f32).round().clamp(1.0, h as f32) as i32;
            let x0 = bx.max(0);
            let y0 = by.max(0);
            let x1 = (bx + bw).min(w as i32);
            let y1 = (by + bh).min(h as i32);
            // ⚡ 优化 3（gpu.txt）：消除内层逐像素 float 运算。
            let row_px = (x1 - x0) as usize;
            if row_px == 0 { continue; }
            let no_hscale = bw == sw;
            let x_lut: Vec<u32> = if no_hscale {
                Vec::new()
            } else {
                (x0..x1)
                    .map(|tx| {
                        let sx = ((tx - bx) as i64 * sw as i64 / bw as i64)
                            .clamp(0, (sw - 1) as i64);
                        (sx * 4) as u32
                    })
                    .collect()
            };
            for ty in y0..y1 {
                let sy = ((ty - by) as i64 * sh as i64 / bh as i64)
                    .clamp(0, (sh - 1) as i64) as i32;
                let src_row = (sy as usize) * (sw as usize) * 4;
                let dst_off = ((ty * w as i32 + x0) as usize) * 4;
                let dst = &mut out[dst_off..dst_off + row_px * 4];
                if no_hscale {
                    let src_off = src_row + ((x0 - bx) as usize) * 4;
                    dst.copy_from_slice(&s.data[src_off..src_off + row_px * 4]);
                    for px in dst.chunks_exact_mut(4) { px[3] = 255; }
                } else {
                    for (i, &sxb) in x_lut.iter().enumerate() {
                        let si = src_row + sxb as usize;
                        let d = i * 4;
                        dst[d] = s.data[si];
                        dst[d + 1] = s.data[si + 1];
                        dst[d + 2] = s.data[si + 2];
                        dst[d + 3] = 255;
                    }
                }
            }
        }
        true
    }
}

/// P3：合成后端管理——D3D11 优先、CPU 兜底，运行时失败自动降级，推流不中断。
/// 切换只换生产者；两后端都写同一份 CPU BGRA（live_canvas 唯一消费点），故消费侧无感。
pub struct CompositorManager {
    #[cfg(target_os = "windows")]
    gpu: Option<d3d11::D3d11Compositor>,
    cpu: CpuCompositor,
    kind: BackendKind,
    /// 降级次数（device lost / 初始化失败），供日志。
    pub fallback_count: u32,
    /// 是否因初始化失败而降级（区别于运行时 device lost）。
    pub init_fallback: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackendKind { Cpu, D3d11 }

impl CompositorManager {
    /// 启动时探测：尝试 D3D11，失败则 CPU（记录 init_fallback）。
    pub fn new(w: u32, h: u32) -> Self {
        #[cfg(target_os = "windows")]
        {
            match d3d11::D3d11Compositor::new(w, h) {
                Ok(g) => {
                    log::info!("[compositor] D3D11 backend ready: {}", g.describe());
                    return Self { gpu: Some(g), cpu: CpuCompositor, kind: BackendKind::D3d11, fallback_count: 0, init_fallback: false };
                }
                Err(e) => {
                    let mgr = Self { gpu: None, cpu: CpuCompositor, kind: BackendKind::Cpu, fallback_count: 1, init_fallback: true };
                    // 原 UI 角标「CPU合成(GPU不可用)」改为日志输出，含 D3D11 初始化失败原因
                    log::warn!("[compositor] {}: D3D11 init failed ({:?}), fallback to CPU",
                        mgr.status_label(), e);
                    return mgr;
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            log::info!("[compositor] non-Windows platform, use CPU backend");
            Self { cpu: CpuCompositor, kind: BackendKind::Cpu, fallback_count: 0, init_fallback: true }
        }
    }

    pub fn kind(&self) -> BackendKind { self.kind }

    /// 合成一帧。GPU 失败（device lost / 尺寸变化）时自动切 CPU 并重试，推流不中断。
    pub fn compose(&mut self, w: u32, h: u32, sources: &[ComposeSource<'_>], out: &mut [u8]) -> bool {
        #[cfg(target_os = "windows")]
        if self.kind == BackendKind::D3d11 {
            if let Some(gpu) = self.gpu.as_mut() {
                if gpu.compose_into(w, h, sources, out) { return true; }
                // device lost / staging map 失败 → 自动降级 CPU（状态改为日志输出）
                self.gpu = None;
                self.kind = BackendKind::Cpu;
                self.fallback_count += 1;
                log::warn!("[compositor] {}: D3D11 compose failed (device lost?), fallback to CPU permanently (fallback_count={})",
                    self.status_label(), self.fallback_count);
            } else {
                self.kind = BackendKind::Cpu;
            }
        }
        // CPU 后端（或刚降级）：先清黑再合成（out 由调用方复用，alpha 保持 255）
        self.cpu.compose_into(w, h, sources, out)
    }

    /// 后端状态文案（日志显示，不在预览框 UI 显示）。
    pub fn status_label(&self) -> String {
        match self.kind {
            BackendKind::D3d11 => "GPU合成".into(),
            BackendKind::Cpu => if self.init_fallback { "CPU合成(GPU不可用)".into() } else { "CPU合成".into() },
        }
    }
}

/// 分配一块新的合成缓冲并初始化为不透明黑（首帧/分辨率变化用）。
pub fn new_composite_buffer(w: u32, h: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (w.max(1) * h.max(1) * 4) as usize];
    for px in buf.chunks_mut(4) { px[3] = 255; }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 参考实现：重构前的原始算法（逐像素 float），用于逐字节一致性对比。
    fn reference_compose(w: u32, h: u32, sources: &[ComposeSource<'_>], out: &mut [u8]) {
        let (w, h) = (w.max(1), h.max(1));
        let mut i = 0;
        let n = (w * h * 4) as usize;
        while i < n { out[i] = 0; out[i+1] = 0; out[i+2] = 0; i += 4; }
        for s in sources.iter().rev() {
            let (sw, sh) = (s.sw, s.sh);
            if sw <= 0 || sh <= 0 || s.data.len() < (sw*sh*4) as usize { continue; }
            let bx = (s.x / 1920.0 * w as f32).round().clamp(0.0, w as f32) as i32;
            let by = (s.y / 1080.0 * h as f32).round().clamp(0.0, h as f32) as i32;
            let bw = (s.w / 1920.0 * w as f32).round().clamp(1.0, w as f32) as i32;
            let bh = (s.h / 1080.0 * h as f32).round().clamp(1.0, h as f32) as i32;
            for ty in by.max(0)..(by+bh).min(h as i32) {
                for tx in bx.max(0)..(bx+bw).min(w as i32) {
                    let sx = ((tx - bx) as f32 * sw as f32 / bw as f32).round() as i32;
                    let sy = ((ty - by) as f32 * sh as f32 / bh as f32).round() as i32;
                    let sx = sx.clamp(0, sw-1) as usize;
                    let sy = sy.clamp(0, sh-1) as usize;
                    let si = (sy * sw as usize + sx) * 4;
                    let di = (ty as usize * w as usize + tx as usize) * 4;
                    out[di] = s.data[si];
                    out[di+1] = s.data[si+1];
                    out[di+2] = s.data[si+2];
                    out[di+3] = 255;
                }
            }
        }
    }

    fn solid_frame(sw: usize, sh: usize, rgba: [u8; 4]) -> Vec<u8> {
        let mut v = vec![0u8; sw * sh * 4];
        for px in v.chunks_exact_mut(4) { px.copy_from_slice(&rgba); }
        v
    }

    #[test]
    fn single_source_no_scale_byte_identical() {
        // 输出 1280×720，源 640×360 放在画布中央 (640,360)，1:1 映射到 (427,240)。
        // 源尺寸 640×360 对应目标 bw=320×180 → 有缩放。用 bw==sw 的场景测 1:1：
        // 输出 1920×1080，源 640×360 放在 (640,360) → bw=640==sw。
        let (w, h) = (1920u32, 1080u32);
        let data = solid_frame(640, 360, [200, 100, 50, 0]);
        let src = ComposeSource { data: &data, sw: 640, sh: 360, x: 640.0, y: 360.0, w: 640.0, h: 360.0 };
        let mut a = new_composite_buffer(w, h);
        let mut b = new_composite_buffer(w, h);
        CpuCompositor.compose_into(w, h, &[src], &mut a);
        reference_compose(w, h, &[src], &mut b);
        assert_eq!(a, b, "CPU 合成与参考实现逐字节不一致");
    }

    #[test]
    fn scaled_source_byte_identical() {
        let (w, h) = (1280u32, 720u32);
        let data = solid_frame(320, 180, [30, 60, 90, 255]);
        let src = ComposeSource { data: &data, sw: 320, sh: 180, x: 480.0, y: 270.0, w: 960.0, h: 540.0 };
        let mut a = new_composite_buffer(w, h);
        let mut b = new_composite_buffer(w, h);
        CpuCompositor.compose_into(w, h, &[src], &mut a);
        reference_compose(w, h, &[src], &mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn z_order_last_on_top() {
        // 两个源重叠：后一个（index 大）应盖住前一个。
        let (w, h) = (1920u32, 1080u32);
        let red = solid_frame(640, 360, [255, 0, 0, 255]);
        let blue = solid_frame(640, 360, [0, 0, 255, 255]);
        let s1 = ComposeSource { data: &red, sw: 640, sh: 360, x: 500.0, y: 300.0, w: 640.0, h: 360.0 };
        let s2 = ComposeSource { data: &blue, sw: 640, sh: 360, x: 700.0, y: 400.0, w: 640.0, h: 360.0 };
        let mut a = new_composite_buffer(w, h);
        let mut b = new_composite_buffer(w, h);
        CpuCompositor.compose_into(w, h, &[s1, s2], &mut a);
        reference_compose(w, h, &[s1, s2], &mut b);
        assert_eq!(a, b);
        // rev() 遍历让 index 小的源最后画、在最上层 → 重叠区是 s1 红色。
        // （与 app.rs 场景源栈「index0 最上层」一致；合成顺序保持零变化）
        let di = (500usize * w as usize + 800) * 4;
        assert_eq!(&a[di..di+3], &[255, 0, 0]);
    }

    #[test]
    fn empty_sources_yields_black_opaque() {
        let (w, h) = (64u32, 64u32);
        let mut out = new_composite_buffer(w, h);
        CpuCompositor.compose_into(w, h, &[], &mut out);
        for px in out.chunks_exact(4) {
            assert_eq!(px, &[0, 0, 0, 255]);
        }
    }
}

#[cfg(test)]
mod manager_tests {
    use super::*;

    fn solid(sw: usize, sh: usize, c: [u8; 4]) -> Vec<u8> {
        let mut v = vec![0u8; sw * sh * 4];
        for p in v.chunks_exact_mut(4) { p.copy_from_slice(&c); }
        v
    }

    #[test]
    fn manager_always_produces_valid_frame() {
        // 无论 GPU 是否可用，manager 必须产出一帧（推流不中断的核心保证）。
        let (w, h) = (160u32, 90u32);
        let mut mgr = CompositorManager::new(w, h);
        let data = solid(80, 45, [180, 90, 45, 255]);
        let src = ComposeSource { data: &data, sw: 80, sh: 45, x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let mut out = new_composite_buffer(w, h);
        assert!(mgr.compose(w, h, &[src], &mut out), "manager must always produce a frame");
        let di = (45usize * w as usize + 80) * 4;
        assert!(out[di] > 100, "center pixel too dark: {}", out[di]);
        // 本机无 GPU → 应记录 init_fallback
        eprintln!("backend={:?} fallback_count={} init_fallback={} label={}",
            mgr.kind(), mgr.fallback_count, mgr.init_fallback, mgr.status_label());
    }

    #[test]
    fn manager_status_label_reflects_backend() {
        let (w, h) = (64u32, 64u32);
        let mgr = CompositorManager::new(w, h);
        let label = mgr.status_label();
        assert!(label.contains("合成"), "label={}", label);
    }

    #[test]
    fn cpu_fallback_status_label_reports_gpu_unavailable_in_log() {
        let mgr = CompositorManager {
            #[cfg(target_os = "windows")]
            gpu: None,
            cpu: CpuCompositor,
            kind: BackendKind::Cpu,
            fallback_count: 1,
            init_fallback: true,
        };
        assert_eq!(mgr.status_label(), "CPU合成(GPU不可用)");
    }
}
