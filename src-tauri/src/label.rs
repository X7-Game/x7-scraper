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

/// How a picture is fitted to the label area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// a label, box or logo: centre-cropped to the area
    Crop,
    /// a screen (the title screen): cropped when that loses little of it,
    /// otherwise shown whole with black bars, as a screen of that shape
    /// would show it (a vertical game's portrait title screen)
    Screen,
}

/// how much of the picture is lost when it is centre-cropped to `aspect`
pub fn crop_loss(w: u32, h: u32, aspect: f64) -> f64 {
    let a = w as f64 / h as f64;
    1.0 - (a / aspect).min(aspect / a)
}

/// The most memory a picture may take, unpacked (85 megapixels without
/// transparency): one that claims more is damaged, or made to fill the memory,
/// and the program would end without a word.
const MAX_PICTURE: u64 = 256 << 20;

/// The picture, upright: a JPEG may store it the way the camera was held
/// and say so in its EXIF orientation tag (mklabel.py's exif_transpose).
fn decode_upright(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder;
    let dec = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("picture: {e}"))?
        .into_decoder()
        .map_err(|e| format!("picture: {e}"))?;
    let mut dec = dec;
    if dec.total_bytes() > MAX_PICTURE {
        return Err("picture: too big".into());
    }
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| format!("picture: {e}"))?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// The picture (PNG, JPEG, ...), upright, without a transparent margin.
pub fn read(bytes: &[u8]) -> Result<RgbaImage, String> {
    let rgba = trim_transparent(&decode_upright(bytes)?.to_rgba8());
    if rgba.width() == 0 || rgba.height() == 0 {
        return Err("empty picture".into());
    }
    Ok(rgba)
}

/// The picture composited on white, alpha dropped.
pub fn on_white(rgba: &RgbaImage) -> RgbImage {
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])]));
    }
    rgb
}

/// A picture of the aspect as a label's pixels: (w, h, pixels).
pub fn pack(img: &RgbImage, aspect: f64) -> (u32, u32, Vec<u16>) {
    let (tw, th) = label_size(aspect);
    let small = imageops::resize(img, tw, th, FilterType::Lanczos3);
    let px = small
        .pixels()
        .map(|p| {
            let r5 = (p[0] as u32 * 31 + 127) / 255;
            let g6 = (p[1] as u32 * 63 + 127) / 255;
            let b5 = (p[2] as u32 * 31 + 127) / 255;
            ((r5 << 11) | (g6 << 5) | b5) as u16
        })
        .collect();
    (tw, th, px)
}

/// The picture (PNG, JPEG, ...) as a label for the aspect: (w, h, pixels).
pub fn convert(bytes: &[u8], aspect: f64, fit: Fit) -> Result<(u32, u32, Vec<u16>), String> {
    Ok(shape(&read(bytes)?, aspect, fit))
}

/// The same for a picture that has been read.
pub fn shape(img: &RgbaImage, aspect: f64, fit: Fit) -> (u32, u32, Vec<u16>) {
    let rgb = on_white(img);
    let (w, h) = rgb.dimensions();
    let r = |v: f64| (v + 0.5).floor().max(1.0) as u32;
    let wide = w as f64 / h as f64 > aspect;
    let cropped = if fit == Fit::Screen && crop_loss(w, h, aspect) > 0.10 {
        // the whole screen on black, centred in the shape of the area
        let (cw, ch) = if wide { (w, r(w as f64 / aspect).max(h)) } else { (r(h as f64 * aspect).max(w), h) };
        let mut canvas = RgbImage::from_pixel(cw, ch, image::Rgb([0, 0, 0]));
        imageops::replace(&mut canvas, &rgb, ((cw - w) / 2) as i64, ((ch - h) / 2) as i64);
        canvas
    } else {
        // centre-crop to the aspect of the label area
        let (nw, nh) = if wide { (r(h as f64 * aspect).min(w), h) } else { (w, r(w as f64 / aspect).min(h)) };
        let (x0, y0) = ((w - nw) / 2, (h - nh) / 2);
        imageops::crop_imm(&rgb, x0, y0, nw, nh).to_image()
    };
    pack(&cropped, aspect)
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
    fn a_picture_that_claims_too_much() {
        // a PNG of 200000 x 200000 pixels with nothing in it
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            png.extend((data.len() as u32).to_be_bytes());
            let mut crc = crc32fast::Hasher::new();
            crc.update(kind);
            crc.update(data);
            png.extend(kind);
            png.extend(data);
            png.extend(crc.finalize().to_be_bytes());
        };
        let mut head = [200_000u32.to_be_bytes(), 200_000u32.to_be_bytes()].concat();
        head.extend([8, 6, 0, 0, 0]);
        chunk(b"IHDR", &head);
        chunk(b"IDAT", &[]);
        chunk(b"IEND", &[]);
        assert_eq!(read(&png).unwrap_err(), "picture: too big");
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
        let (w, h, px) = convert(&png, 2.2857, Fit::Crop).unwrap();
        assert_eq!((w, h), (128, 56));
        // pure red everywhere: the margin was trimmed, not composited
        assert!(px.iter().all(|&p| p == 0xF800), "{:04X}", px[0]);
        let bytes = encode(w, h, &px);
        assert!(valid_bytes(&bytes));
        assert_eq!(bytes.len(), 8 + 128 * 56 * 2);
    }

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 255, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn fits_screens() {
        const BLUE: u16 = 0x001F;
        // a vertical game's title screen (224x320) on a 4:3 sticker: whole,
        // between black bars
        let (w, h, px) = convert(&png_of(224, 320), 4.0 / 3.0, Fit::Screen).unwrap();
        assert_eq!((w, h), (128, 96));
        let at = |x: u32, y: u32| px[(y * w + x) as usize];
        assert_eq!(at(0, 48), 0);
        assert_eq!(at(127, 48), 0);
        assert_eq!(at(64, 0), BLUE);
        assert_eq!(at(64, 95), BLUE);
        // a 320x224 screen loses little when cropped: no bars
        let (_, _, px) = convert(&png_of(320, 224), 4.0 / 3.0, Fit::Screen).unwrap();
        assert!(px.iter().all(|&p| p == BLUE));
        // the same portrait picture as a label: cropped, no bars
        let (_, _, px) = convert(&png_of(224, 320), 4.0 / 3.0, Fit::Crop).unwrap();
        assert!(px.iter().all(|&p| p == BLUE));
    }
}
