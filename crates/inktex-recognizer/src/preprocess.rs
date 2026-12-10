//! A rendered region to a model's input tensor.

use image::{GrayImage as ImgGray, imageops::FilterType};
use inktex_core::render::GrayImage;
use ndarray::Array4;

use crate::manifest::Input;

/// Crops to the pixels darker than `threshold`; an image with no such
/// pixels is returned unchanged.
pub fn trim(img: &GrayImage, threshold: u8) -> GrayImage {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..img.height {
        for x in 0..img.width {
            if img.get(x, y) < threshold {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 {
        return img.clone();
    }
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in y0..=y1 {
        let row = (y * img.width) as usize;
        pixels.extend_from_slice(&img.pixels[row + x0 as usize..=row + x1 as usize]);
    }
    GrayImage {
        width: w,
        height: h,
        pixels,
    }
}

/// The model input: trimmed, resized (bicubic) so the longer side is
/// `input.size`, normalized, and zero-padded right and bottom to a square,
/// as a `[1, 1, size, size]` tensor.
pub fn to_tensor(img: &GrayImage, input: &Input) -> Array4<f32> {
    let img = trim(img, input.trim_threshold);
    let size = input.size;
    let scale = size as f64 / img.width.max(img.height) as f64;
    let w = ((img.width as f64 * scale).round() as u32).clamp(1, size);
    let h = ((img.height as f64 * scale).round() as u32).clamp(1, size);
    let src = ImgGray::from_raw(img.width, img.height, img.pixels)
        .expect("pixel buffer matches its dimensions");
    let resized = image::imageops::resize(&src, w, h, FilterType::CatmullRom);
    let mut t = Array4::<f32>::zeros((1, 1, size as usize, size as usize));
    for (x, y, p) in resized.enumerate_pixels() {
        t[[0, 0, y as usize, x as usize]] = (p.0[0] as f32 / 255.0 - input.mean) / input.std;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, ink: &[(u32, u32)]) -> GrayImage {
        let mut pixels = vec![255u8; (w * h) as usize];
        for &(x, y) in ink {
            pixels[(y * w + x) as usize] = 0;
        }
        GrayImage {
            width: w,
            height: h,
            pixels,
        }
    }

    fn input() -> Input {
        Input {
            size: 16,
            mean: 0.5,
            std: 0.25,
            trim_threshold: 240,
        }
    }

    #[test]
    fn trims_to_ink() {
        let t = trim(&img(10, 8, &[(2, 3), (5, 6)]), 240);
        assert_eq!((t.width, t.height), (4, 4));
        assert_eq!(t.get(0, 0), 0);
        assert_eq!(t.get(3, 3), 0);
        let blank = img(3, 3, &[]);
        assert_eq!(trim(&blank, 240), blank);
    }

    #[test]
    fn tensor_shape_scaling_and_padding() {
        // A wide, solid image: width fills the input, the rest is padding.
        let ink: Vec<(u32, u32)> = (0..20).flat_map(|x| (0..5).map(move |y| (x, y))).collect();
        let t = to_tensor(&img(20, 5, &ink), &input());
        assert_eq!(t.shape(), &[1, 1, 16, 16]);
        // Black normalizes to (0 - mean) / std = -2, across the full width.
        assert!((t[[0, 0, 0, 0]] - (-2.0)).abs() < 1e-3);
        assert!((t[[0, 0, 3, 15]] - (-2.0)).abs() < 1e-3);
        // Below the scaled ink height (5 * 16/20 = 4 rows): padding.
        assert_eq!(t[[0, 0, 15, 15]], 0.0);
    }
}
