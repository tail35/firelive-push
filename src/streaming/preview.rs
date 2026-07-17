//! D3D11 frame preview (BGRA texture -> Direct3D11 render inside gpui window)

use crate::streaming::{StreamingError, VideoFrame};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::{
    Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    Dxgi::Common::DXGI_SAMPLE_DESC,
    Direct3D::{
        D3D_DRIVER_TYPE,
        D3D_DRIVER_TYPE_HARDWARE,
        D3D_FEATURE_LEVEL,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_SRV_DIMENSION_TEXTURE2D,
    },
    Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        ID3D11ShaderResourceView, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DYNAMIC,
        D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_WRITE, D3D11_SDK_VERSION,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_WRITE_DISCARD, D3D11_SHADER_RESOURCE_VIEW_DESC,
        D3D11_TEX2D_SRV,
        D3D11_SHADER_RESOURCE_VIEW_DESC_0,
    },
};
#[cfg(target_os = "windows")]
use windows_core::Interface;
use std::sync::Arc;

/// Latest frame for preview
#[derive(Clone)]
pub struct PreviewFrame {
    pub data: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

impl Default for PreviewFrame {
    fn default() -> Self {
        Self {
            data: Arc::new(vec![0u8; 1920 * 1080 * 4]),
            width: 1920,
            height: 1080,
        }
    }
}

/// D3D11 preview context
#[cfg(target_os = "windows")]
pub struct D3D11Preview {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub texture: ID3D11Texture2D,
    pub texture_view: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

#[cfg(not(target_os = "windows"))]
pub struct D3D11Preview {
    _placeholder: (),
}

impl D3D11Preview {
    #[cfg(target_os = "windows")]
    pub fn new(width: u32, height: u32) -> Result<Self, StreamingError> {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let mut feature_level = D3D_FEATURE_LEVEL::default();

            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                ]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut feature_level),
                Some(&mut context),
            )
            .map_err(|e| StreamingError::Preview(format!("D3D11CreateDevice: {e}")))?;

            let device = device
                .ok_or_else(|| StreamingError::Preview("No D3D11 device".into()))?;
            let context =
                context.ok_or_else(|| StreamingError::Preview("No D3D11 context".into()))?;

            // Create dynamic texture
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
            };

            let texture = {
                let mut tex: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&desc, None, Some(&mut tex))
                    .map_err(|e| StreamingError::Preview(format!("CreateTexture2D: {e}")))?;
                tex.ok_or_else(|| StreamingError::Preview("No texture".into()))?
            };

            let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            };

            let texture_view = {
                let mut srv: Option<ID3D11ShaderResourceView> = None;
                device
                    .CreateShaderResourceView(&texture, Some(&srv_desc), Some(&mut srv))
                    .map_err(|e| StreamingError::Preview(format!("CreateSRV: {e}")))?;
                srv.ok_or_else(|| StreamingError::Preview("No SRV".into()))?
            };

            log::info!(
                "[D3D11Preview] Created {}x{} texture, FeatureLevel={:?}",
                width,
                height,
                feature_level
            );

            Ok(Self {
                device,
                context,
                texture,
                texture_view,
                width,
                height,
            })
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn new(_width: u32, _height: u32) -> Result<Self, StreamingError> {
        Err(StreamingError::Preview(
            "D3D11 not available on non-Windows".to_string(),
        ))
    }

    #[cfg(target_os = "windows")]
    pub fn update_texture(&mut self, frame: &VideoFrame) -> Result<(), StreamingError> {
        if frame.width != self.width || frame.height != self.height {
            return Err(StreamingError::Preview(format!(
                "Size mismatch: {}x{} vs {}x{}",
                frame.width, frame.height, self.width, self.height
            )));
        }

        unsafe {
            let mut mapped: D3D11_MAPPED_SUBRESOURCE = std::mem::zeroed();
            self.context
                .Map(
                    &self.texture,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )
                .map_err(|e| StreamingError::Preview(format!("Map: {e}")))?;

            let pitch = mapped.RowPitch as usize;
            let src_stride = frame.width as usize * 4;
            let dst = std::slice::from_raw_parts_mut(
                mapped.pData as *mut u8,
                pitch * frame.height as usize,
            );

            for row in 0..frame.height as usize {
                let src_start = row * src_stride;
                let src_end = src_start + src_stride.min(frame.data.len().saturating_sub(src_start));
                if src_end <= frame.data.len() {
                    let dst_start = row * pitch;
                    dst[dst_start..dst_start + src_stride]
                        .copy_from_slice(&frame.data[src_start..src_end]);
                }
            }

            self.context.Unmap(&self.texture, 0);
        }

        Ok(())
    }
}
