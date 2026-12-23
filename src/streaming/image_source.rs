//! 静态图片源：把本地图片解码并转换成项目统一的 BGRA `VideoFrame`，
//! 与摄像头 / 屏幕 / 视频共用同一条合成与推流管线（所见即所推）。
//!
//! 设计要点：
//! - 仅在文件 / 尺寸 / fit / 翻转变化时解码一次，结果缓存在 `StaticFramePreview` 中，
//!   常态每帧只做一次 `Arc` 克隆，零重复解码、零常态 CPU。
//! - `fit / fill / stretch / original` 在解码后按目标 `(w, h)` 做一次像素变换；
//!   `flip_h / flip_v` 同样在生成缓存帧时一次性应用。
//! - 文件缺失 / 格式错误由调用方记录 `log::warn!` 并回退到中性灰占位帧，绝不阻塞主线程。

use crate::streaming::VideoFrame;
use image::{imageops::FilterType, DynamicImage, GenericImageView, ImageBuffer, Rgba};

/// 解码本地图片并按 `fit` / `flip` 变换为 BGRA 紧密缓冲。
pub fn decode_image_to_bgra(
    path: &str,
    target_w: u32,
    target_h: u32,
    fit: &str,
    flip_h: bool,
    flip_v: bool,
) -> Result<VideoFrame, String> {
    if path.is_empty() {
        return Err("图片路径为空".into());
    }
    let img = image::open(path).map_err(|e| format!("打开图片失败 ({}): {}", path, e))?;
    Ok(render_image_to_bgra(&img, target_w, target_h, fit, flip_h, flip_v))
}

/// 把已解码图像渲染到目标尺寸的 BGRA 帧（供单测与资源复用）。
pub fn render_image_to_bgra(
    img: &DynamicImage,
    target_w: u32,
    target_h: u32,
    fit: &str,
    flip_h: bool,
    flip_v: bool,
) -> VideoFrame {
    let tw = target_w.max(1);
    let th = target_h.max(1);
    let (iw, ih) = img.dimensions();
    let iw = iw.max(1);
    let ih = ih.max(1);

    let (dw, dh) = match fit {
        "original" => (iw, ih),
        "stretch" => (tw, th),
        "fill" => {
            let s = (tw as f32 / iw as f32).max(th as f32 / ih as f32);
            (((iw as f32 * s).round() as u32).max(1), ((ih as f32 * s).round() as u32).max(1))
        }
        _ => {
            // fit（默认）：等比 contain，不裁切不变形
            let s = (tw as f32 / iw as f32).min(th as f32 / ih as f32);
            (((iw as f32 * s).round() as u32).max(1), ((ih as f32 * s).round() as u32).max(1))
        }
    };
    // original 保持图片原像素尺寸，其余适配到目标画布尺寸
    let (out_w, out_h) = if fit == "original" { (iw, ih) } else { (tw, th) };

    let resized = img.resize_exact(dw, dh, FilterType::Triangle);
    let rgba = resized.to_rgba8();
    let mut canvas = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(out_w, out_h);

    if fit == "fill" {
        // cover：居中裁剪
        let ox = (dw.saturating_sub(out_w)) / 2;
        let oy = (dh.saturating_sub(out_h)) / 2;
        for y in 0..out_h.min(dh) {
            for x in 0..out_w.min(dw) {
                canvas.put_pixel(x, y, *rgba.get_pixel(ox + x, oy + y));
            }
        }
    } else {
        // fit / stretch / original：居中贴入（fit 时四周保留透明）
        let ox = out_w.saturating_sub(dw) / 2;
        let oy = out_h.saturating_sub(dh) / 2;
        for y in 0..dh.min(out_h) {
            for x in 0..dw.min(out_w) {
                canvas.put_pixel(ox + x, oy + y, *rgba.get_pixel(x, y));
            }
        }
    }

    // RGBA8 → BGRA（项目 VideoFrame 约定字节序）
    let mut bgra = Vec::with_capacity((out_w * out_h * 4) as usize);
    for p in canvas.pixels() {
        bgra.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
    }
    if flip_h || flip_v {
        flip_bgra_in_place(&mut bgra, out_w, out_h, flip_h, flip_v);
    }
    VideoFrame { data: bgra, width: out_w, height: out_h, timestamp_ms: 0 }
}

/// 以 4 字节像素为单位原地翻转 BGRA 缓冲。
pub fn flip_bgra_in_place(data: &mut [u8], w: u32, h: u32, flip_h: bool, flip_v: bool) {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || data.len() < w * h * 4 { return; }
    if flip_h {
        for y in 0..h {
            let row = &mut data[y * w * 4..(y + 1) * w * 4];
            for x in 0..w / 2 {
                let a = x * 4;
                let b = (w - 1 - x) * 4;
                for k in 0..4 { row.swap(a + k, b + k); }
            }
        }
    }
    if flip_v {
        for y in 0..h / 2 {
            let a = y * w * 4;
            let b = (h - 1 - y) * w * 4;
            for k in 0..w * 4 { data.swap(a + k, b + k); }
        }
    }
}

/// 文件缺失 / 解码失败时的中性灰占位帧（不透明，避免出现纯黑突兀块）。
pub fn placeholder_frame(w: u32, h: u32) -> VideoFrame {
    let (w, h) = (w.max(1), h.max(1));
    let mut data = vec![0u8; (w * h * 4) as usize];
    for px in data.chunks_exact_mut(4) {
        px.copy_from_slice(&[0x33, 0x33, 0x33, 0xff]);
    }
    VideoFrame { data, width: w, height: h, timestamp_ms: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_tone_png() -> std::path::PathBuf {
        let img = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_fn(40, 20, |x, _| {
            if x < 20 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 255]) }
        });
        let path = std::env::temp_dir().join(format!(
            "firepush-image-source-test-{}-{}.png", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        img.save(&path).unwrap();
        path
    }

    #[test]
    fn image_source_decode_and_fit() {
        let path = two_tone_png();
        // fit：2:1 图片放入 40×40 → 40×20 居中，上下透明。
        // BGRA 字节序：红=[0,0,255,255]，蓝=[255,0,0,255]。
        let px = |f: &VideoFrame, x: usize, y: usize| -> Vec<u8> {
            let i = (y * f.width as usize + x) * 4;
            f.data[i..i + 4].to_vec()
        };
        let f = decode_image_to_bgra(path.to_str().unwrap(), 40, 40, "fit", false, false).unwrap();
        assert_eq!((f.width, f.height), (40, 40));
        assert_eq!(px(&f, 5, 5), vec![0, 0, 0, 0], "fit 留白应透明");
        assert_eq!(px(&f, 5, 10), vec![0, 0, 255, 255], "左半红");
        assert_eq!(px(&f, 30, 10), vec![255, 0, 0, 255], "右半蓝");

        // fill：覆盖 40×40 → 80×40 居中裁剪，全部不透明
        let f2 = decode_image_to_bgra(path.to_str().unwrap(), 40, 40, "fill", false, false).unwrap();
        assert_eq!((f2.width, f2.height), (40, 40));
        assert!(f2.data.chunks_exact(4).all(|p| p[3] == 255), "fill 不应有透明像素");

        // stretch：拉到 20×10
        let f3 = decode_image_to_bgra(path.to_str().unwrap(), 20, 10, "stretch", false, false).unwrap();
        assert_eq!((f3.width, f3.height), (20, 10));

        // original：保持 40×20
        let f4 = decode_image_to_bgra(path.to_str().unwrap(), 200, 100, "original", false, false).unwrap();
        assert_eq!((f4.width, f4.height), (40, 20));

        // flip_h：左右互换（原右半蓝 → 翻后左半蓝）
        let f5 = decode_image_to_bgra(path.to_str().unwrap(), 40, 20, "original", true, false).unwrap();
        assert_eq!(px(&f5, 5, 10), vec![255, 0, 0, 255], "水平翻转后左侧应为原右侧蓝");
        assert_eq!(px(&f5, 30, 10), vec![0, 0, 255, 255], "水平翻转后右侧应为原左侧红");

        // flip_v：上下互换（两色横向分布不变）
        let f6 = decode_image_to_bgra(path.to_str().unwrap(), 40, 20, "original", false, true).unwrap();
        assert_eq!(px(&f6, 5, 10), vec![0, 0, 255, 255]);
        std::fs::remove_file(&path).ok();
    }
}
