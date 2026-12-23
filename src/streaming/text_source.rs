//! 文本源：用 Win32 GDI 渲染中文/价格牌为项目统一的 BGRA `VideoFrame`，
//! 与摄像头 / 屏幕 / 图片 / 视频共用同一条合成与推流管线（所见即所推）。
//!
//! 设计要点：
//! - 仅在文本 / 字体 / 颜色 / 尺寸 / 对齐变化时重绘一次，静态帧缓存，零常态 CPU。
//! - Windows 自带 GDI + Microsoft YaHei 支持中文、换行、抗锯齿，无需额外运行时依赖。
//! - 当前合成器为「不透明覆盖」语义（强制 alpha=255）；当 `bg_color` 全透明时，
//!   渲染为不透明深色卡片 `#14141f`，避免透明像素被合成器当黑块输出。

use crate::pcpush_ui::types::TextProps;
use crate::streaming::VideoFrame;

/// 解析 `#RRGGBB` 或 `#RRGGBBAA` 为 BGRA 字节序。
pub fn parse_hex_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some([b, g, r, 255])
    } else if s.len() == 8 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        let a = u8::from_str_radix(&s[6..8], 16).ok()?;
        Some([b, g, r, a])
    } else {
        None
    }
}

/// 透明背景在「不透明覆盖合成」下的替代卡片底色（BGRA：#14141f）。
pub const TRANSPARENT_FALLBACK_BG: [u8; 4] = [0x1f, 0x1a, 0x14, 0xff];

/// 把文本渲染为 BGRA 帧。
#[cfg(target_os = "windows")]
pub fn render_text_to_bgra(props: &TextProps, w: u32, h: u32) -> Result<VideoFrame, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;

    let (w, h) = (w.max(1), h.max(1));
    let bg = parse_hex_color(&props.bg_color).unwrap_or([0, 0, 0, 0]);
    let bg_bgra = if bg[3] == 0 { TRANSPARENT_FALLBACK_BG } else { bg };
    let fg = parse_hex_color(&props.color).unwrap_or([255, 255, 255, 255]);
    let mut data = vec![0u8; (w * h * 4) as usize];
    for px in data.chunks_exact_mut(4) { px.copy_from_slice(&bg_bgra); }

    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() { return Err("CreateCompatibleDC failed".into()); }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // 自顶向下，与 VideoFrame 行序一致
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: w * h * 4,
                ..Default::default()
            },
            bmiColors: [RGBQUAD::default(); 1],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {:?}", e))?;
        let old_bmp = SelectObject(hdc, hbmp);
        std::ptr::copy_nonoverlapping(data.as_ptr(), bits as *mut u8, data.len());

        let family = if props.font_family.trim().is_empty() { "Microsoft YaHei" } else { props.font_family.trim() };
        let font_name: Vec<u16> = format!("{}\0", family).encode_utf16().collect();
        let font = CreateFontW(
            -(props.font_size.max(8) as i32), 0, 0, 0,
            if props.bold { 700 } else { 400 },
            FALSE.0 as u32, FALSE.0 as u32, FALSE.0 as u32, DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32, CLIP_DEFAULT_PRECIS.0 as u32, ANTIALIASED_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, PCWSTR(font_name.as_ptr()),
        );
        let old_font = if !font.is_invalid() { Some(SelectObject(hdc, font)) } else { None };
        if font.is_invalid() {
            log::warn!("[text_source] 字体 {} 创建失败，回退系统默认字体", family);
        }
        SetBkMode(hdc, TRANSPARENT);
        // COLORREF = 0x00BBGGRR，与 DIB 32bpp 的 BGRA 前三字节一致
        SetTextColor(hdc, COLORREF((fg[0] as u32) | ((fg[1] as u32) << 8) | ((fg[2] as u32) << 16)));
        let align = match props.align.as_str() {
            "left" => DT_LEFT,
            "right" => DT_RIGHT,
            _ => DT_CENTER,
        };
        let mut text: Vec<u16> = props.text.encode_utf16().chain(std::iter::once(0)).collect();
        // 先用 DT_CALCRECT 量出多行文本实际高度，再垂直居中绘制。
        // （GDI 的 DT_VCENTER 仅对 DT_SINGLELINE 生效，多行时会被忽略，直接写死 top=8 会导致下半行被裁。）
        let mut measure = RECT {
            left: 8, top: 0,
            right: (w as i32 - 8).max(9),
            bottom: h as i32,
        };
        let need_h = DrawTextW(hdc, &mut text, &mut measure, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | align);
        let mut rc = RECT {
            left: 8,
            top: ((h as i32 - need_h) / 2).max(8),
            right: (w as i32 - 8).max(9),
            bottom: (h as i32 - 8).max(9),
        };
        DrawTextW(hdc, &mut text, &mut rc, DT_WORDBREAK | DT_NOPREFIX | align);

        std::ptr::copy_nonoverlapping(bits as *const u8, data.as_mut_ptr(), data.len());
        if let Some(old) = old_font { SelectObject(hdc, old); let _ = DeleteObject(HGDIOBJ(font.0)); }
        SelectObject(hdc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        let _ = DeleteDC(hdc);
    }
    Ok(VideoFrame { data, width: w, height: h, timestamp_ms: 0 })
}

#[cfg(not(target_os = "windows"))]
pub fn render_text_to_bgra(_props: &TextProps, _w: u32, _h: u32) -> Result<VideoFrame, String> {
    Err("文本源渲染仅支持 Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_color_bgra() {
        assert_eq!(parse_hex_color("#FF8000"), Some([0, 0x80, 0xff, 0xff]));
        assert_eq!(parse_hex_color("#11223380"), Some([0x33, 0x22, 0x11, 0x80]));
        assert_eq!(parse_hex_color("invalid"), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn text_source_renders_cjk() {
        let props = TextProps::default();
        let frame = render_text_to_bgra(&props, 400, 120).expect("render CJK text");
        assert_eq!((frame.width, frame.height), (400, 120));
        assert_eq!(frame.data.len(), 400 * 120 * 4);
        let bg = TRANSPARENT_FALLBACK_BG;
        let white_px = frame.data.chunks_exact(4)
            .filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200)
            .count();
        assert!(white_px > 50, "中文/价格文字应渲染出亮色像素，实际 {} 个", white_px);
        assert!(frame.data.chunks_exact(4).any(|p| p == &bg), "应有卡片背景像素");
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore]
    fn debug_dump_text_png() {
        let props = TextProps::default();
        let f = render_text_to_bgra(&props, 600, 160).unwrap();
        let mut rgba = f.data.clone();
        for p in rgba.chunks_exact_mut(4) { p.swap(0, 2); }
        let img = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(f.width, f.height, rgba).unwrap();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tmp/text_render_debug.png");
        img.save(&path).unwrap();
        println!("dumped {}", path.display());
    }
}
