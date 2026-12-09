// SPDX-License-Identifier: GPL-3.0-or-later
//! The cartridge label files the X7 Game frontend draws (.x7l), made the
//! way X7 Game's tools/frontend/mklabel.py makes them: the picture
//! composited on white, centre-cropped to the aspect of the system's
//! picture area, scaled (Lanczos) so the long side is 128 px, and packed
//! as RGB565 with rounding.
//!
//! .x7l (little-endian): "X7L1", u16 width (1..256), u16 height (1..256),
//! then width*height u16 RGB565 pixels, row by row from the top.

use std::fs;
use std::io::Read;
use std::path::Path;

use image::{imageops, imageops::FilterType, RgbImage, RgbaImage};

pub const MAGIC: &[u8; 4] = b"X7L1";
pub const LONG_SIDE: u32 = 128;

/// (w, h) of a label for the aspect: the long side is 128 px
pub fn label_size(aspect: f64) -> (u32, u32) {
    let r = |v: f64| (v + 0.5).floor().max(1.0) as u32;
    if aspect >= 1.0 {
        (LONG_SIDE, r(LONG_SIDE as f64 / aspect))
    } else {
        (r(LONG_SIDE as f64 * aspect), LONG_SIDE)
    }
}

/// Cut away fully transparent rows and columns around the picture (scans
/// of labels often come with an empty margin), so the crop to the label
/// aspect works on the picture itself.
fn trim_transparent(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] != 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x1 < x0 || y1 < y0 {
        return img.clone(); // all transparent: leave it
    }
    imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image()
}

/// The picture (PNG, JPEG, ...) as a label for the aspect: (w, h, pixels).
pub fn convert(bytes: &[u8], aspect: f64) -> Result<(u32, u32, Vec<u16>), String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("picture: {e}"))?;
    let rgba = trim_transparent(&img.to_rgba8());
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err("empty picture".into());
    }
    // composited on white, alpha dropped
    let mut rgb = RgbImage::new(w, h);
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])]));
    }
    // centre-crop to the aspect of the label area
    let r = |v: f64| (v + 0.5).floor().max(1.0) as u32;
    let (nw, nh) = if w as f64 / h as f64 > aspect {
        (r(h as f64 * aspect).min(w), h)
    } else {
        (w, r(w as f64 / aspect).min(h))
    };
    let (x0, y0) = ((w - nw) / 2, (h - nh) / 2);
    let cropped = imageops::crop_imm(&rgb, x0, y0, nw, nh).to_image();
    let (tw, th) = label_size(aspect);
    let small = imageops::resize(&cropped, tw, th, FilterType::Lanczos3);
    let px = small
        .pixels()
        .map(|p| {
            let r5 = (p[0] as u32 * 31 + 127) / 255;
            let g6 = (p[1] as u32 * 63 + 127) / 255;
            let b5 = (p[2] as u32 * 31 + 127) / 255;
            ((r5 << 11) | (g6 << 5) | b5) as u16
        })
        .collect();
    Ok((tw, th, px))
}

pub fn encode(w: u32, h: u32, px: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + px.len() * 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(w as u16).to_le_bytes());
    out.extend_from_slice(&(h as u16).to_le_bytes());
    for p in px {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

/// A label file the frontend would accept: the magic, a size in range and
/// exactly header + pixels bytes.
pub fn valid_bytes(data: &[u8]) -> bool {
    if data.len() < 8 || &data[..4] != MAGIC {
        return false;
    }
    let w = u16::from_le_bytes([data[4], data[5]]) as usize;
    let h = u16::from_le_bytes([data[6], data[7]]) as usize;
    (1..=256).contains(&w) && (1..=256).contains(&h) && data.len() == 8 + w * h * 2
}

/// The same check from the file: the header and the file size only.
pub fn valid_file(path: &Path) -> bool {
    let Ok(md) = fs::metadata(path) else { return false };
    if !md.is_file() || md.len() < 8 {
        return false;
    }
    let mut head = [0u8; 8];
    let Ok(mut f) = fs::File::open(path) else { return false };
    if f.read_exact(&mut head).is_err() || &head[..4] != MAGIC {
        return false;
    }
    let w = u16::from_le_bytes([head[4], head[5]]) as u64;
    let h = u16::from_le_bytes([head[6], head[7]]) as u64;
    (1..=256).contains(&w) && (1..=256).contains(&h) && md.len() == 8 + w * h * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(label_size(2.2857), (128, 56));
        assert_eq!(label_size(1.0), (128, 128));
        assert_eq!(label_size(0.8155), (104, 128));
    }

    #[test]
    fn converts_png() {
        // a 40x20 red picture with a transparent 5 px margin and a white
        // half-transparent pixel
        let mut img = RgbaImage::new(50, 30);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = if (5..45).contains(&x) && (5..25).contains(&y) {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            };
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (w, h, px) = convert(&png, 2.2857).unwrap();
        assert_eq!((w, h), (128, 56));
        // pure red everywhere: the margin was trimmed, not composited
        assert!(px.iter().all(|&p| p == 0xF800), "{:04X}", px[0]);
        let bytes = encode(w, h, &px);
        assert!(valid_bytes(&bytes));
        assert_eq!(bytes.len(), 8 + 128 * 56 * 2);
    }
}
