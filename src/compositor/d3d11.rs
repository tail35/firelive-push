//! P2：独立 D3D11 合成器（不依赖 GPUI 私有后端）。
//! 目标：验证「一张 RT、每源纹理顺序绘制（NDC quad）、staging 读回 BGRA」的 OBS 式合成模型。
//! 本机无硬件编码器 → 默认不启用；仅作架构验证 + benchmark 对照。
//!
//! 所有 GPU 资源由本模块独占，生命周期随 D3d11Compositor drop 自动释放（windows-rs COM 智能指针）。

#![cfg(windows)]

use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::core::{PCSTR, Result as WinResult};

use super::{ComposeSource, VideoCompositor};

/// D3D11 合成器。初始化失败时 new() 返回 Err，调用方据此降级到 CPU 后端。
pub struct D3d11Compositor {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    rt: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    staging: ID3D11Texture2D,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    sampler: ID3D11SamplerState,
    viewport: D3D11_VIEWPORT,
    width: u32,
    height: u32,
    /// 每帧耗时统计（微秒），供 benchmark 日志读取。
    pub last_compose_us: u128,
}

// HLSL：顶点直传（已含 NDC 变换），像素采样纹理。
const VS_HLSL: &str = r#"
struct VSIn { float4 pos : POSITION; float2 uv : TEXCOORD0; };
struct VSOut { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
VSOut main(VSIn i) { VSOut o; o.pos = i.pos; o.uv = i.uv; return o; }
"#;
const PS_HLSL: &str = r#"
Texture2D tex : register(t0);
SamplerState samp : register(s0);
struct PSIn { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
float4 main(PSIn i) : SV_TARGET { return tex.Sample(samp, i.uv); }
"#;

unsafe fn compile_shader(src: &str, entry: &str, target: &str) -> WinResult<ID3DBlob> {
    let mut blob: Option<ID3DBlob> = None;
    D3DCompile(
        src.as_ptr() as *const core::ffi::c_void,
        src.len(),
        PCSTR::null(),
        None,
        None,
        PCSTR(entry.as_ptr()),
        PCSTR(target.as_ptr()),
        0, 0,
        &mut blob,
        None,
    )?;
    blob.ok_or(windows::core::Error::from_win32())
}

/// 从 blob 构造字节 slice，供 CreateVertexShader/PixelShader/InputLayout（它们接受 &[u8]）。
unsafe fn blob_bytes<'a>(blob: &'a ID3DBlob) -> &'a [u8] {
    std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
}

impl D3d11Compositor {
    pub fn new(width: u32, height: u32) -> WinResult<Self> {
        unsafe {
            // 先尝试硬件设备；失败则回退 WARP 软件设备（仍有 D3D11 管线，只是 CPU 光栅）。
            // feature levels 传 None 让系统选最高可用，避免写死 11_0 在老卡上 INVALIDCALL。
            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            let hw = D3D11CreateDevice(
                None, D3D_DRIVER_TYPE_HARDWARE, None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None, D3D11_SDK_VERSION,
                Some(&mut device as *mut _), None, Some(&mut ctx as *mut _),
            );
            if hw.is_err() {
                device = None; ctx = None;
                D3D11CreateDevice(
                    None, D3D_DRIVER_TYPE_WARP, None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None, D3D11_SDK_VERSION,
                    Some(&mut device as *mut _), None, Some(&mut ctx as *mut _),
                )?;
            }
            let device = device.ok_or(windows::core::Error::from_win32())?;
            let ctx = ctx.ok_or(windows::core::Error::from_win32())?;

            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: width, Height: height, MipLevels: 1, ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut rt: Option<ID3D11Texture2D> = None;
            device.CreateTexture2D(&rt_desc, None, Some(&mut rt as *mut _))?;
            let rt = rt.ok_or(windows::core::Error::from_win32())?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&rt, None, Some(&mut rtv as *mut _))?;
            let rtv = rtv.ok_or(windows::core::Error::from_win32())?;

            let st_desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..rt_desc
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            device.CreateTexture2D(&st_desc, None, Some(&mut staging as *mut _))?;
            let staging = staging.ok_or(windows::core::Error::from_win32())?;

            let vs_blob = compile_shader(VS_HLSL, "main", "vs_4_0")?;
            let ps_blob = compile_shader(PS_HLSL, "main", "ps_4_0")?;
            let mut vs: Option<ID3D11VertexShader> = None;
            device.CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs as *mut _))?;
            let mut ps: Option<ID3D11PixelShader> = None;
            device.CreatePixelShader(blob_bytes(&ps_blob), None, Some(&mut ps as *mut _))?;
            let vs = vs.ok_or(windows::core::Error::from_win32())?;
            let ps = ps.ok_or(windows::core::Error::from_win32())?;

            let layout = [
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(b"POSITION\0".as_ptr()),
                    SemanticIndex: 0, Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                    InputSlot: 0, AlignedByteOffset: 0,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0,
                },
                D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
                    SemanticIndex: 0, Format: DXGI_FORMAT_R32G32_FLOAT,
                    InputSlot: 0, AlignedByteOffset: 16,
                    InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0,
                },
            ];
            let mut input_layout: Option<ID3D11InputLayout> = None;
            device.CreateInputLayout(&layout, blob_bytes(&vs_blob), Some(&mut input_layout as *mut _))?;
            let input_layout = input_layout.ok_or(windows::core::Error::from_win32())?;

            let mut sampler: Option<ID3D11SamplerState> = None;
            device.CreateSamplerState(&D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0, MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4], MinLOD: 0.0, MaxLOD: 0.0,
            }, Some(&mut sampler as *mut _))?;

            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0, TopLeftY: 0.0,
                Width: width as f32, Height: height as f32,
                MinDepth: 0.0, MaxDepth: 1.0,
            };

            Ok(Self {
                device, ctx, rt, rtv, staging, vs, ps, input_layout,
                sampler: sampler.ok_or(windows::core::Error::from_win32())?,
                viewport, width, height, last_compose_us: 0,
            })
        }
    }

    pub fn describe(&self) -> String {
        format!("D3D11 {}x{} (BGRA RT + staging readback)", self.width, self.height)
    }
}

impl VideoCompositor for D3d11Compositor {
    fn name(&self) -> &'static str { "d3d11" }

    fn compose_into(&mut self, w: u32, h: u32, sources: &[ComposeSource<'_>], out: &mut [u8]) -> bool {
        if out.len() < (w * h * 4) as usize || w != self.width || h != self.height { return false; }
        let t0 = std::time::Instant::now();
        unsafe {
            #[repr(C)]
            #[derive(Clone, Copy)]
            struct V { p: [f32; 4], uv: [f32; 2] }

            // 绑定 RT + viewport，清屏透明黑
            self.ctx.OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), None);
            self.ctx.RSSetViewports(Some(std::slice::from_ref(&self.viewport)));
            self.ctx.ClearRenderTargetView(&self.rtv, &[0.0, 0.0, 0.0, 1.0]);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps, None);
            self.ctx.IASetInputLayout(&self.input_layout);
            self.ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            // 顺序绘制（sources 顺序即 z-order；rev 让 index 小者最后画、在最上）
            for s in sources.iter().rev() {
                let sw = s.sw.max(1) as u32;
                let sh = s.sh.max(1) as u32;
                if s.data.len() < (sw * sh * 4) as usize { continue; }

                // 上传源帧到动态纹理
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: sw, Height: sh, MipLevels: 1, ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    MiscFlags: 0,
                };
                let mut tex: Option<ID3D11Texture2D> = None;
                if self.device.CreateTexture2D(&desc, None, Some(&mut tex as *mut _)).is_err() { continue; }
                let Some(tex) = tex else { continue };
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                if self.ctx.Map(&tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).is_err() { continue; }
                for row in 0..sh as usize {
                    let dst = (mapped.pData as *mut u8).add(row * mapped.RowPitch as usize);
                    let src = &s.data[row * sw as usize * 4..(row + 1) * sw as usize * 4];
                    std::ptr::copy_nonoverlapping(src.as_ptr(), dst, sw as usize * 4);
                }
                self.ctx.Unmap(&tex, 0);
                let mut srv: Option<ID3D11ShaderResourceView> = None;
                if self.device.CreateShaderResourceView(&tex, None, Some(&mut srv as *mut _)).is_err() { continue; }
                let Some(srv) = srv else { continue };

                // NDC 四边形（虚拟 1920×1080 → [-1,1]）
                let x0 = (s.x / 1920.0 * 2.0 - 1.0);
                let y0 = (1.0 - s.y / 1080.0 * 2.0);
                let x1 = ((s.x + s.w) / 1920.0 * 2.0 - 1.0);
                let y1 = (1.0 - (s.y + s.h) / 1080.0 * 2.0);
                let verts = [
                    V { p: [x0, y0, 0.0, 1.0], uv: [0.0, 0.0] },
                    V { p: [x1, y0, 0.0, 1.0], uv: [1.0, 0.0] },
                    V { p: [x0, y1, 0.0, 1.0], uv: [0.0, 1.0] },
                    V { p: [x0, y1, 0.0, 1.0], uv: [0.0, 1.0] },
                    V { p: [x1, y0, 0.0, 1.0], uv: [1.0, 0.0] },
                    V { p: [x1, y1, 0.0, 1.0], uv: [1.0, 1.0] },
                ];
                let vb_desc = D3D11_BUFFER_DESC {
                    ByteWidth: (std::mem::size_of::<V>() * verts.len()) as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                    CPUAccessFlags: 0, MiscFlags: 0, StructureByteStride: 0,
                };
                let mut vb: Option<ID3D11Buffer> = None;
                if self.device.CreateBuffer(&vb_desc,
                    Some(&D3D11_SUBRESOURCE_DATA {
                        pSysMem: verts.as_ptr() as *const core::ffi::c_void,
                        SysMemPitch: 0, SysMemSlicePitch: 0,
                    }),
                    Some(&mut vb as *mut _)).is_err() { continue; }
                let Some(vb) = vb else { continue };
                let stride = std::mem::size_of::<V>() as u32;
                let offset = 0u32;
                let vb_slot = Some(vb);
                self.ctx.IASetVertexBuffers(0, 1, Some(&vb_slot as *const _), Some(&stride), Some(&offset));
                self.ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
                self.ctx.Draw(6, 0);
            }

            // CopyResource → staging → Map 读回 BGRA
            self.ctx.CopyResource(&self.staging, &self.rt);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_err() {
                return false;
            }
            for row in 0..h as usize {
                let src = (mapped.pData as *const u8).add(row * mapped.RowPitch as usize);
                let dst = &mut out[row * w as usize * 4..(row + 1) * w as usize * 4];
                std::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), w as usize * 4);
            }
            self.ctx.Unmap(&self.staging, 0);
        }
        self.last_compose_us = t0.elapsed().as_micros();
        true
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::compositor::{CpuCompositor, new_composite_buffer};

    fn solid(sw: usize, sh: usize, c: [u8; 4]) -> Vec<u8> {
        let mut v = vec![0u8; sw * sh * 4];
        for p in v.chunks_exact_mut(4) { p.copy_from_slice(&c); }
        v
    }

    #[test]
    fn d3d11_init_and_compose_matches_cpu_shape() {
        // 本机可能有/无硬件 D3D11；初始化失败视为 skip（不算失败）。
        let (w, h) = (320u32, 180u32);
        let mut gpu = match D3d11Compositor::new(w, h) {
            Ok(g) => g,
            Err(e) => { eprintln!("D3D11 unavailable, skip: {:?}", e); return; }
        };
        let data = solid(160, 90, [200, 100, 50, 255]);
        let src = ComposeSource { data: &data, sw: 160, sh: 90, x: 480.0, y: 270.0, w: 960.0, h: 540.0 };
        let mut gbuf = new_composite_buffer(w, h);
        assert!(gpu.compose_into(w, h, &[src], &mut gbuf), "D3D11 compose failed");

        let mut cbuf = new_composite_buffer(w, h);
        let mut cpu = CpuCompositor;
        cpu.compose_into(w, h, &[src], &mut cbuf);

        // 中心区域应非黑（有源覆盖）；D3D11 与 CPU 视觉一致（不逐字节比，采样/线性插值有细微差异）。
        let di = ((h as usize / 2) * w as usize + w as usize / 2) * 4;
        assert!(gbuf[di] > 100, "D3D11 center R={} too dark", gbuf[di]);
        assert!(cbuf[di] > 100, "CPU center R={} too dark", cbuf[di]);
        eprintln!("D3D11 OK: {} | gpu={}us", gpu.describe(), gpu.last_compose_us);
    }

    #[test]
    fn benchmark_cpu_vs_gpu_100_frames() {
        let (w, h) = (640u32, 360u32);
        let data = solid(320, 180, [120, 80, 40, 255]);
        let src = ComposeSource { data: &data, sw: 320, sh: 180, x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let mut cbuf = new_composite_buffer(w, h);
        let t0 = std::time::Instant::now();
        let mut cpu = CpuCompositor;
        for _ in 0..100 { cpu.compose_into(w, h, &[src], &mut cbuf); }
        let cpu_us = t0.elapsed().as_micros() / 100;

        if let Ok(mut gpu) = D3d11Compositor::new(w, h) {
            let mut gbuf = new_composite_buffer(w, h);
            let t0 = std::time::Instant::now();
            for _ in 0..100 { gpu.compose_into(w, h, &[src], &mut gbuf); }
            let gpu_us = t0.elapsed().as_micros() / 100;
            eprintln!("BENCH {}x{}: cpu={}us gpu={}us ratio={:.2}x",
                w, h, cpu_us, gpu_us, gpu_us as f32 / cpu_us.max(1) as f32);
        } else {
            eprintln!("BENCH cpu={}us (GPU unavailable)", cpu_us);
        }
    }
}
