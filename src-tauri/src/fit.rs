// SPDX-License-Identifier: GPL-3.0-or-later
//! Making a picture suit the cartridge it goes on.
//!
//! A sticker fills the picture area of a system's 3D cartridge (or disc,
//! card, cassette), and the pictures the sources have come in other shapes:
//!
//! - a flat scan of the label (ScreenScraper), nearly the right shape, but
//!   sometimes with parts the 3D model has of its own: the black band of a
//!   Genesis label, the yellow bar of a 32X one;
//! - a photo of the whole cartridge from the front (LaunchBox). The label
//!   sits at the same place on every cartridge of one make, so the outline's
//!   shape tells the make and `shells` says where its label is. A photo with
//!   another outline (a Famicom cartridge on the NES, a photo at an angle)
//!   is not used. Games for a computer came on more than one thing: only a
//!   photo of the one the 3D model is (a cartridge, not a cassette; a
//!   floppy disk, not a CD) is used, and a 3.5" disk is photographed either
//!   way up, so its cut corner or its shutter has to tell which end is the
//!   label's;
//! - a box front, often far from the label's shape: the part with the most
//!   to see is kept, which is nearly always the one with the title.
//!
//! A picture close to the area's shape is squeezed into it whole
//! ([SQUEEZE]); only what is over that is cut off. The part cut off is the
//! sticker's `loss`: the scrape goes on to the next picture when it is too
//! much ([SUITS]).

use image::{imageops, Rgb, RgbImage, RgbaImage};

use crate::label;
use crate::systems::System;

/// What a picture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    /// the label alone, flat
    Label,
    /// the whole cartridge, card, cassette or disc, from the front
    Media,
    /// the front of the box
    Box,
    /// a title screen
    Screen,
}

/// The most of a label that may be cut off before another picture is
/// looked for.
pub const SUITS: f64 = 0.35;

/// How much narrower or flatter than it is a picture may be shown, so that
/// less of it has to be cut off: on a sticker 128 px across nobody sees it.
const SQUEEZE: f64 = 1.12;

/// A sticker made from a picture.
pub struct Sticker {
    /// the .x7l file
    pub data: Vec<u8>,
    /// how much of the picture was cut off (0..1)
    pub loss: f64,
}

impl Sticker {
    pub fn suits(&self) -> bool {
        self.loss <= SUITS
    }
}

/// The picture as the sticker of a game of `sys`. Err: it can't be read, or
/// it is not a picture of this system's cartridge.
pub fn sticker(bytes: &[u8], sys: &System, shows: Shows) -> Result<Sticker, String> {
    let aspect = sys.aspect();
    if shows == Shows::Screen {
        let (w, h, px) = label::convert(bytes, aspect, label::Fit::Screen)?;
        return Ok(Sticker { data: label::encode(w, h, &px), loss: 0.0 });
    }
    let (img, loss) = area(bytes, sys.folder, aspect, shows)?;
    let (w, h, px) = label::pack(&img, aspect);
    Ok(Sticker { data: label::encode(w, h, &px), loss })
}

/// The part of the picture that goes on the picture area, in its shape, and
/// how much was cut off.
fn area(bytes: &[u8], folder: &str, aspect: f64, shows: Shows) -> Result<(RgbImage, f64), String> {
    let img = label::read(bytes)?;
    if shows == Shows::Box {
        return Ok(crop(&label::on_white(&img), aspect, true));
    }
    let img = if shows == Shows::Media { cut_label(&img, folder)? } else { img };
    let img = square_off(&img, hole(folder));
    if spread(&img) < BARE {
        return Err("the label is blank".into());
    }
    if let Some(s) = strip(&img, folder, aspect) {
        return Ok((s, 0.0));
    }
    Ok(crop(&own_parts(img, folder, aspect), aspect, false))
}

// ---- photos of the cartridge -------------------------------------------------------------

/// A make of cartridge: the width / height of its outline (from, to) and
/// the label's box in it (left, top, right, bottom, as parts of 1).
struct Shell {
    outline: (f64, f64),
    label: [f64; 4],
    /// where it has plastic only, if that tells it from another make of
    /// about the same outline
    bare: Option<[f64; 4]>,
    /// a 3.5" disk, which is photographed either way up: the label's box
    /// with the shutter end up (`label` is the one with the label end up)
    turned: Option<[f64; 4]>,
}

const fn shell(from: f64, to: f64, label: [f64; 4]) -> Shell {
    Shell { outline: (from, to), label, bare: None, turned: None }
}

/// A 3.5" disk: the label's box with the label end up, and with the shutter
/// end up.
const fn disk(from: f64, to: f64, label: [f64; 4], turned: [f64; 4]) -> Shell {
    Shell { outline: (from, to), label, bare: None, turned: Some(turned) }
}

/// The makes of a system's cartridges, measured on LaunchBox's photos
/// (about 700 of them: the label is where the photos of one make differ).
fn shells(folder: &str) -> &'static [Shell] {
    // a disc, or a picture of the label alone
    const WHOLE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];
    match folder {
        // the front-loading Game Pak; a Famicom cartridge is 1.45 to 1.55
        "nes" => const { &[shell(0.87, 0.93, [0.402, 0.004, 0.871, 0.679])] },
        // the disk card, or its label alone
        "fds" => const { &[shell(0.83, 0.865, [0.152, 0.632, 0.848, 0.868]), shell(2.30, 2.70, WHOLE)] },
        // USA, Europe, Japan
        "snes" => const {
            &[
                shell(1.51, 1.60, [0.195, 0.0, 0.805, 0.435]),
                shell(1.33, 1.39, [0.070, 0.054, 0.920, 0.469]),
                shell(1.42, 1.48, [0.084, 0.052, 0.920, 0.477]),
            ]
        },
        "gb" => const { &[shell(0.85, 0.935, [0.122, 0.306, 0.863, 0.900])] },
        "gbc" => const { &[shell(0.85, 0.935, [0.125, 0.295, 0.870, 0.900])] },
        "gba" => const { &[shell(1.65, 1.77, [0.135, 0.226, 0.878, 0.888])] },
        "pokemini" => const { &[shell(1.03, 1.07, [0.080, 0.358, 0.920, 0.800])] },
        "virtualboy" => const { &[shell(1.0, 1.05, [0.152, 0.092, 0.852, 0.672])] },
        // the strip along the top edge
        "mastersystem" => const { &[shell(1.53, 1.59, [0.020, 0.010, 0.980, 0.232])] },
        // USA and Europe (without the title along the top edge, seen at a
        // slant), Japan, Electronic Arts' own
        "megadrive" => const {
            &[
                shell(1.51, 1.565, [0.138, 0.035, 0.862, 0.887]),
                shell(1.565, 1.61, [0.130, 0.039, 0.875, 0.874]),
                shell(1.05, 1.11, [0.235, 0.022, 0.905, 0.818]),
            ]
        },
        "gamegear" => const { &[shell(0.955, 0.995, [0.090, 0.190, 0.908, 0.782])] },
        "sg1000" => const { &[shell(0.74, 0.80, [0.090, 0.0, 0.933, 0.598])] },
        "sega32x" => const { &[shell(1.52, 1.58, [0.170, 0.109, 0.830, 0.721])] },
        "pico" => const {
            &[shell(0.785, 0.828, [0.035, 0.030, 0.925, 0.700]), shell(0.829, 0.86, [0.005, 0.105, 0.975, 0.895])]
        },
        "pcengine" => const { &[shell(0.62, 0.67, [0.055, 0.335, 0.945, 0.905])] },
        // the same card, the other way up on its photos: the label is the
        // upper part
        "supergrafx" => const { &[shell(0.61, 0.65, [0.040, 0.090, 0.960, 0.580])] },
        "ngp" => const { &[shell(1.16, 1.20, [0.100, 0.213, 0.900, 0.725])] },
        "ngpc" => const { &[shell(1.16, 1.20, [0.085, 0.201, 0.920, 0.728])] },
        "wswan" => const { &[shell(1.55, 1.64, [0.032, 0.148, 0.962, 0.710])] },
        "wswanc" => const { &[shell(1.57, 1.63, [0.040, 0.152, 0.955, 0.704])] },
        // the label alone on the front; with the end label below it
        "atari2600" => const {
            &[shell(0.785, 0.85, [0.065, 0.050, 0.940, 0.955]), shell(0.655, 0.69, [0.061, 0.049, 0.943, 0.785])]
        },
        "atari5200" => const { &[shell(1.06, 1.11, [0.120, 0.088, 0.892, 0.770])] },
        "atari7800" => const { &[shell(0.805, 0.835, [0.057, 0.057, 0.943, 0.940])] },
        "lynx" => const { &[shell(0.945, 1.0, [0.024, 0.240, 0.980, 0.868])] },
        "colecovision" => const { &[shell(0.815, 0.855, [0.100, 0.027, 0.910, 0.775])] },
        // the end label: Mattel's cartridges, the others'
        "intellivision" => const {
            &[shell(0.735, 0.775, [0.115, 0.864, 0.890, 0.964]), shell(0.64, 0.665, [0.170, 0.907, 0.820, 0.984])]
        },
        "vectrex" => const { &[shell(1.01, 1.05, [0.037, 0.437, 0.960, 0.954])] },
        "o2em" => const { &[shell(0.62, 0.67, [0.060, 0.279, 0.927, 0.845])] },
        // a label on the upper half (ASCII, Square, ...): with some of the
        // plastic below it, as it looks on the cartridge. On nearly all of it
        // (Konami)
        "msx1" | "msx2" => const {
            &[
                Shell {
                    outline: (1.53, 1.75),
                    label: [0.140, 0.005, 0.860, 0.745],
                    bare: Some([0.2, 0.64, 0.9, 0.86]),
                    turned: None,
                },
                shell(1.53, 1.61, [0.143, 0.0, 0.955, 0.897]),
            ]
        },
        "zxspectrum" | "amstradcpc" => const { &[shell(1.56, 1.65, [0.040, 0.040, 0.960, 0.720])] },
        // the same cassette, on photos that are cut less evenly
        "zx81" | "chip8" => const { &[shell(1.50, 1.70, [0.040, 0.040, 0.960, 0.720])] },
        // the black label of a Videocart
        "channelf" => const { &[shell(0.70, 0.75, [0.083, 0.105, 0.917, 0.810])] },
        "supervision" => const { &[shell(0.945, 1.01, [0.070, 0.240, 0.930, 0.800])] },
        // Commodore's own and those like them: the label is nearly all of
        // the front. The wider ones of other makers, each with its label at
        // another place: with the plastic around it, as it looks
        "vic20" => const {
            &[shell(1.69, 1.80, [0.030, 0.100, 0.970, 0.900]), shell(1.80, 1.99, [0.030, 0.060, 0.970, 0.940])]
        },
        // Atari's own: the label on the upper part. The others' is there
        // too, or most of it
        "atari800" => const { &[shell(0.74, 0.95, [0.050, 0.040, 0.950, 0.740])] },
        // a picture of the cart, which is the cart
        "pico8" => const { &[shell(0.76, 0.80, WHOLE)] },
        // a 3.5" disk: the label, 70 x 54 mm at the end away from the
        // shutter, up to the disk's edge, where many a title starts. A disk
        // without one is printed there
        "amiga600" | "atarist" => const { &[disk(0.93, 1.0, [0.115, 0.010, 0.885, 0.575], [0.115, 0.425, 0.885, 0.990])] },
        // a 5.25" disk: the strip along its top edge, where the label is all
        // across or on the left part, with some of the jacket below it. A
        // 3.5" disk: the upper part of its label
        "dos" | "pc88" | "x1" => const {
            &[
                shell(0.985, 1.04, [0.030, 0.020, 0.970, 0.340]),
                disk(0.93, 0.985, [0.115, 0.010, 0.885, 0.500], [0.115, 0.425, 0.885, 0.890]),
            ]
        },
        "neogeo" => const {
            &[shell(1.29, 1.325, [0.270, 0.004, 0.737, 0.444]), shell(1.36, 1.40, [0.270, 0.004, 0.740, 0.424])]
        },
        "segacd" | "pcenginecd" | "psx" | "pcfx" | "scummvm" => const { &[shell(0.97, 1.03, WHOLE)] },
        _ => &[],
    }
}

/// The label cut out of a photo of the cartridge.
fn cut_label(photo: &RgbaImage, folder: &str) -> Result<RgbaImage, String> {
    let around = Ground::of(photo);
    let cut = outline(photo, around);
    let (img, s, around) = make(&cut, folder)
        .map(|s| (&cut, s, around))
        // the "background" may be the cartridge's own plastic, in a photo
        // that is cut to it already
        .or_else(|| plastic_corners(photo).then(|| make(photo, folder)).flatten().map(|s| (photo, s, Ground::Unknown)))
        .ok_or("not this system's cartridge")?;
    // an MSX game came on a cassette too, of the same outline: the model is
    // the cartridge. So did a VIC-20 one, on a photo that is a bit wide
    let reels = match folder {
        "msx1" | "msx2" if s.bare.is_none() => Some(0.6),
        "vic20" => Some(0.75),
        _ => None,
    };
    if reels.is_some_and(|most| mirrored(img) > most) {
        return Err("a cassette, not a cartridge".into());
    }
    // and one for a computer on floppy disks or on a CD, both as wide as
    // high: the model is one of the two
    match (folder, round(img, around)) {
        ("amiga600" | "atarist" | "dos" | "pc88" | "x1", true) => return Err("a CD, not a floppy disk".into()),
        ("scummvm", false) => return Err("not a CD".into()),
        _ => {}
    }
    let at = match s.turned {
        None => s.label,
        Some(turned) => match label_up(img, around) {
            Some(true) => s.label,
            Some(false) => turned,
            None => return Err("the disk may be either way up".into()),
        },
    };
    let label = part(img, at).ok_or("the picture is too small")?;
    // the label of a HuCard starts a bit higher or lower: below the white
    // edge that parts it from the black end with the contacts
    Ok(if folder == "pcengine" { below_white(label) } else { label })
}

/// The make of the cartridge in a photo cut to it.
fn make(img: &RgbaImage, folder: &str) -> Option<&'static Shell> {
    let a = img.width() as f64 / img.height() as f64;
    shells(folder)
        .iter()
        .find(|s| (s.outline.0..=s.outline.1).contains(&a) && s.bare.is_none_or(|at| bare(img, at)))
}

/// Is there something at the corners that can be plastic: not see-through,
/// and not the white of a page?
fn plastic_corners(img: &RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    w > 4
        && h > 4
        && [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)].iter().all(|(x, y)| {
            let p = img.get_pixel(*x, *y);
            p[3] >= 250 && luma(&Rgb([p[0], p[1], p[2]])) < 200.0
        })
}

/// The part of a picture in a box of parts of 1 (left, top, right, bottom).
/// None: there is not enough of it.
fn part(img: &RgbaImage, [l, t, r, b]: [f64; 4]) -> Option<RgbaImage> {
    let (w, h) = (img.width() as f64, img.height() as f64);
    let (x, y) = ((l * w).round() as u32, (t * h).round() as u32);
    let (x1, y1) = (((r * w).round() as u32).min(img.width()), ((b * h).round() as u32).min(img.height()));
    (x1 >= x + 8 && y1 >= y + 8).then(|| imageops::crop_imm(img, x, y, x1 - x, y1 - y).to_image())
}

/// Is that part of the photo plastic only? A moulded line or a rib may cross
/// it (up to 10 on the photos; a cassette's lower half has 18 and more).
fn bare(img: &RgbaImage, at: [f64; 4]) -> bool {
    part(img, at).is_some_and(|p| spread(&label::on_white(&p)) < 14.0)
}

/// The label without the bare rows at its top: black ones, if any, then
/// white ones, at most a quarter of it.
fn below_white(label: RgbaImage) -> RgbaImage {
    let (w, h) = label.dimensions();
    let s = imageops::thumbnail(&label::on_white(&label), 40, h);
    // the darkest and the brightest pixel, without the ends of the row
    let row = |y: u32| (4..36).map(|x| luma(s.get_pixel(x, y))).fold((255.0f64, 0.0f64), |(a, b), l| (a.min(l), b.max(l)));
    let most = h / 4;
    let mut y = 0;
    while y < most && row(y).1 < 90.0 {
        y += 1;
    }
    // from black to white over a few rows
    let Some(mut y) = (y..(y + h / 30 + 1).min(most)).find(|y| row(*y).0 > 175.0) else {
        return label; // no white edge: a label that is dark at its top
    };
    while y < most && row(y).0 > 175.0 {
        y += 1;
    }
    // and from white to the label
    let y = (y + h / 80 + 1).min(h - 1);
    imageops::crop_imm(&label, 0, y, w, h - y).to_image()
}

/// What a photo has around the cartridge.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ground {
    /// nothing: the photo is see-through there
    Clear,
    /// a plain colour
    Plain([u8; 3]),
    /// the photo is cut to the cartridge, or what is around it is not plain
    Unknown,
}

impl Ground {
    fn of(img: &RgbaImage) -> Ground {
        let (w, h) = img.dimensions();
        if img.pixels().any(|p| p[3] < 250) {
            return Ground::Clear;
        }
        if w > 4 && h > 4 {
            let c = [img.get_pixel(1, 1), img.get_pixel(w - 2, 1), img.get_pixel(1, h - 2), img.get_pixel(w - 2, h - 2)];
            if c.iter().all(|p| (0..3).all(|k| p[k].abs_diff(c[0][k]) < 14)) {
                return Ground::Plain([c[0][0], c[0][1], c[0][2]]);
            }
        }
        Ground::Unknown
    }

    /// Is this pixel a part of it? A soft shadow on a see-through one is.
    fn has(self, p: &image::Rgba<u8>) -> bool {
        match self {
            Ground::Clear => p[3] <= 40,
            Ground::Plain(bg) => {
                let d = |k: usize| p[k].abs_diff(bg[k]) as u32;
                (299 * d(0) + 587 * d(1) + 114 * d(2)) / 1000 <= 26
            }
            Ground::Unknown => false,
        }
    }
}

/// The photo cut to the cartridge: without what is around it.
fn outline(img: &RgbaImage, around: Ground) -> RgbaImage {
    let (w, h) = img.dimensions();
    if around == Ground::Unknown {
        return img.clone();
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if !around.has(p) {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    let found = (x0 < x1)
        .then(|| (x0, y0, x1 - x0, y1 - y0))
        // something small on a plain picture is no cartridge
        .filter(|b| around == Ground::Clear || b.2 as f64 * b.3 as f64 > 0.2 * w as f64 * h as f64);
    match found {
        Some((x, y, cw, ch)) => imageops::crop_imm(img, x, y, cw, ch).to_image(),
        None => img.clone(),
    }
}

/// How much of a square at each corner of a photo cut to the cartridge is
/// not the cartridge: top left, top right, bottom left, bottom right.
/// `size`: the square's, as a part of the photo's shorter side.
fn corners(img: &RgbaImage, around: Ground, size: f64) -> [f64; 4] {
    let (w, h) = img.dimensions();
    let n = ((size * w.min(h) as f64) as u32).clamp(1, w.min(h));
    let share = |x0: u32, y0: u32| {
        let all = (0..n).flat_map(|y| (0..n).map(move |x| (x, y)));
        all.filter(|(x, y)| around.has(img.get_pixel(x0 + x, y0 + y))).count() as f64 / (n * n) as f64
    };
    [share(0, 0), share(w - n, 0), share(0, h - n), share(w - n, h - n)]
}

/// Is it a disc? Then there is nothing of it at the corners.
fn round(img: &RgbaImage, around: Ground) -> bool {
    corners(img, around, 0.10).iter().filter(|c| **c >= 0.8).count() >= 3
}

/// Is the label end of a 3.5" disk up in a photo, or the end with the
/// shutter? None: it can't be told. One corner of the shutter end is cut off
/// (the bottom left one with the label end up). Failing that, the shutter is
/// bare metal with a window in it, and a label is not (a black or a gold
/// shutter and a grey label say nothing).
fn label_up(img: &RgbaImage, around: Ground) -> Option<bool> {
    let [tl, tr, bl, br] = corners(img, around, 0.045);
    if bl >= 0.2 && bl >= 2.0 * tl.max(tr).max(br) {
        return Some(true);
    }
    if tr >= 0.2 && tr >= 2.0 * tl.max(bl).max(br) {
        return Some(false);
    }
    let metal = |top: f64| {
        let zone = part(img, [0.26, top, 0.74, top + 0.30])?;
        let s = imageops::thumbnail(&label::on_white(&zone), 48, 30);
        let n = (s.width() * s.height()) as f64;
        let grey = |p: &&Rgb<u8>| {
            let l = luma(p);
            l >= 70.0 && l <= 215.0 && p.0.iter().max().unwrap() - p.0.iter().min().unwrap() < 28
        };
        let white = s.pixels().filter(|p| luma(p) > 215.0).count() as f64;
        Some(s.pixels().filter(grey).count() as f64 >= 0.55 * n && white <= 0.05 * n)
    };
    match (metal(0.02)?, metal(0.68)?) {
        (false, true) => Some(true),
        (true, false) => Some(false),
        _ => None,
    }
}

/// How alike the left and right half of the middle are, where a cassette
/// has its two reels (1: mirror images).
fn mirrored(img: &RgbaImage) -> f64 {
    let (w, h) = (img.width() as f64, img.height() as f64);
    let mid = imageops::crop_imm(
        img,
        (0.22 * w) as u32,
        (0.27 * h) as u32,
        (0.56 * w) as u32,
        (0.31 * h).max(1.0) as u32,
    )
    .to_image();
    let s = imageops::thumbnail(&label::on_white(&mid), 48, 16);
    let v: Vec<f64> = s.pixels().map(luma).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let (mut same, mut all) = (0.0, 1e-9);
    for y in 0..16 {
        for x in 0..48 {
            let (a, b) = (v[y * 48 + x] - mean, v[y * 48 + 47 - x] - mean);
            same += a * b;
            all += a * a;
        }
    }
    same / all
}

// ---- labels ------------------------------------------------------------------------------

fn luma(p: &Rgb<u8>) -> f64 {
    0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
}

/// What shows through a hole in the label: the tape window of a cassette,
/// else the white of the paper.
fn hole(folder: &str) -> [u8; 3] {
    match folder {
        "zxspectrum" | "amstradcpc" | "zx81" | "chip8" => [48, 48, 50],
        _ => [255, 255, 255],
    }
}

/// The label without its transparent parts: at the ends of a row (rounded
/// corners, round a disc) the colour beside them goes on, and a hole shows
/// `hole`.
fn square_off(img: &RgbaImage, hole: [u8; 3]) -> RgbImage {
    let (w, h) = img.dimensions();
    let mut out = RgbImage::from_pixel(w, h, Rgb(hole));
    for y in 0..h {
        let solid = |x: &u32| img.get_pixel(*x, y)[3] >= 200;
        let ends = (0..w).find(solid).zip((0..w).rev().find(solid));
        for x in 0..w {
            let p = img.get_pixel(x, y);
            let c = match ends {
                // one pixel in: the outermost one is often a dark edge
                Some((a, _)) if x < a => *img.get_pixel((a + 1).min(w - 1), y),
                Some((_, b)) if x > b => *img.get_pixel(b.saturating_sub(1), y),
                _ => *p,
            };
            let a = if ends.is_some_and(|(a, b)| x < a || x > b) { 255 } else { c[3] as u32 };
            let mix = |k: usize| ((c[k] as u32 * a + hole[k] as u32 * (255 - a) + 127) / 255) as u8;
            out.put_pixel(x, y, Rgb([mix(0), mix(1), mix(2)]));
        }
    }
    out
}

/// Bare plastic, by its [spread].
const BARE: f64 = 4.0;

/// How much the brightness varies over the picture (its standard deviation).
fn spread(img: &RgbImage) -> f64 {
    let s = imageops::thumbnail(img, 24, 24);
    let v: Vec<f64> = s.pixels().map(luma).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / v.len() as f64).sqrt()
}

/// The label without what the 3D cartridge has of its own.
fn own_parts(img: RgbImage, folder: &str, aspect: f64) -> RgbImage {
    let (w, h) = img.dimensions();
    let a = w as f64 / h as f64;
    match folder {
        // the black GENESIS / MEGA DRIVE band below the picture
        "megadrive" if (0.80..1.02).contains(&a) => electronic_arts(&img, aspect),
        "megadrive" => {
            let foot = match band_top(&img) {
                // unless what is above it is a strip only
                Some(y) if w as f64 / y as f64 <= aspect * 1.25 => y,
                // a scan of an American or European label has small print
                // there instead
                None if a < 1.28 => h * 43 / 50,
                _ => h,
            };
            imageops::crop_imm(&img, 0, 0, w, foot).to_image()
        }
        // the yellow 32X bar left of the picture
        "sega32x" => match bar_end(&img) {
            Some(x) => imageops::crop_imm(&img, x, 0, w - x, h).to_image(),
            None => img,
        },
        // the model's label is the lower half only: the picture, without
        // the ATARI 7800 line above it and the small print below
        "atari7800" if (0.74..0.92).contains(&a) => {
            let (y0, y1) = ((h as f64 * 0.163) as u32, (h as f64 * 0.803) as u32);
            imageops::crop_imm(&img, 0, y0, w, y1 - y0).to_image()
        }
        _ => img,
    }
}

/// Where the black band at the foot of a Genesis / Mega Drive label starts:
/// from the bottom up, the rows that are dark at both ends (its logo is in
/// the middle). None: the label has none (Japan, and the USA from 1993 on).
fn band_top(img: &RgbImage) -> Option<u32> {
    let (w, h) = img.dimensions();
    let sw = w.min(240);
    let sh = ((h as f64 * sw as f64 / w as f64).round() as u32).max(1);
    let s = imageops::thumbnail(img, sw, sh);
    let at = |f: f64| (f * sw as f64) as u32;
    // most of it is, by the brightest channel (a red stripe is not dark):
    // there may be some print
    let dark = |y: u32, x0: u32, x1: u32| {
        let n = (x0..x1).filter(|x| s.get_pixel(*x, y).0.iter().max().unwrap() < &92).count() as u32;
        n * 10 >= (x1 - x0) * 6
    };
    let row = |y: u32| dark(y, at(0.025), at(0.14)) && dark(y, at(0.86), at(0.975));
    // the last rows may show the label's edge or the plastic
    let foot = sh - (sh as f64 * 0.04) as u32;
    // a light line may be a line of the band's grid or the one above it,
    // where a dark picture goes on: the highest it can be is what counts
    let (mut top, mut gap, mut edges) = (foot, 0, Vec::new());
    for y in (0..foot).rev() {
        if row(y) {
            if gap > 0 {
                edges.push(top);
            }
            (top, gap) = (y, 0);
        } else {
            gap += 1;
            if gap > 3 {
                break;
            }
        }
    }
    edges.push(top);
    let part = |top: u32| 1.0 - top as f64 / sh as f64;
    let top = edges.into_iter().rev().find(|t| (0.12..=0.42).contains(&part(*t)))?;
    // the logo
    let (mut bright, mut n) = (0, 0);
    for y in top..foot {
        for x in at(0.25)..at(0.75) {
            n += 1;
            bright += (luma(s.get_pixel(x, y)) > 130.0) as u32;
        }
    }
    let logo = bright as f64 / n.max(1) as f64;
    if !(0.06..=0.75).contains(&logo) {
        return None;
    }
    // the light line above the band goes with it, and on most labels the
    // arch that line makes over the logo, in the middle of the picture (its
    // height goes by the label's width, as the whole band does)
    let band = (sh - top) as f64 / sw as f64;
    let arch = if (0.125..0.225).contains(&band) { 0.055 } else { 0.012 };
    let y = (top as f64 - arch * sw as f64).max(sh as f64 / 2.0);
    Some((y * h as f64 / sh as f64) as u32)
}

/// The label of an Electronic Arts cartridge, taller than Sega's: the art on
/// it, without the maker's name above and the small print below, and more of
/// the plain ground at its sides instead of a cut through the title.
fn electronic_arts(img: &RgbImage, aspect: f64) -> RgbImage {
    let (w, h) = img.dimensions();
    let s = imageops::thumbnail(img, 120, 100);
    // the ground, at both sides
    let sides = |k: usize| {
        let mut v: Vec<u8> = (0..100).flat_map(|y| [2, 3, 116, 117].map(|x| s.get_pixel(x, y)[k])).collect();
        v.sort_unstable();
        v[v.len() / 2]
    };
    let ground = [sides(0), sides(1), sides(2)];
    let off = |x: u32, y: u32| (0..3).any(|k| s.get_pixel(x, y)[k].abs_diff(ground[k]) > 60);
    // the rows of the art are off the ground for most of their width, those
    // of the print are not
    let art = |y: u32| (12..108).filter(|x| off(*x, y)).count() > 43;
    let (mut from, mut to, mut start, mut gap) = (0, 0, None, 0);
    for y in 0..100 {
        if art(y) {
            let a = *start.get_or_insert(y);
            gap = 0;
            if y + 1 - a > to - from {
                (from, to) = (a, y + 1);
            }
        } else {
            gap += 1;
            if gap > 3 {
                start = None;
            }
        }
    }
    // art all over the label, or none to be told from the ground: its place
    // on most of these labels
    if !(40..=88).contains(&(to - from)) {
        (from, to) = (6, 78);
    }
    let (y0, y1) = (h * from / 100, h * to / 100);
    let art = imageops::crop_imm(img, 0, y0, w, y1 - y0).to_image();
    // is the ground at both sides?
    let plain = [3, 116].iter().all(|x| (from..to).filter(|y| off(*x, *y)).count() * 10 < (to - from) as usize * 7);
    let side = ((art.height() as f64 * aspect / SQUEEZE - w as f64) / 2.0).round();
    if !plain || side < 1.0 {
        return art;
    }
    // it may have a pattern: the outer columns go on, back and forth
    let (side, n) = (side as u32, (w / 25).max(1));
    let back = |k: u32| if k % (2 * n) < n { k % (2 * n) } else { 2 * n - 1 - k % (2 * n) };
    RgbImage::from_fn(w + 2 * side, art.height(), |x, y| {
        let from = if x < side {
            back(side - 1 - x)
        } else if x < side + w {
            x - side
        } else {
            w - 1 - back(x - side - w)
        };
        *art.get_pixel(from, y)
    })
}

/// Where the yellow bar at the left of a 32X label ends. None: it has none
/// (Europe).
fn bar_end(img: &RgbImage) -> Option<u32> {
    let s = imageops::thumbnail(img, 200, 100);
    let yellow = |x: u32| {
        let n = (0..100)
            .filter(|y| {
                let p = s.get_pixel(x, *y);
                p[0] > 150 && p[1] > 80 && p[2] < 120 && p[0] - p[2] > 80
            })
            .count();
        n >= 35
    };
    let last = (0..44).filter(|x| yellow(*x)).max()?;
    let count = (0..=last).filter(|x| yellow(*x)).count() as u32;
    if last < 14 || count * 10 < (last + 1) * 6 {
        return None;
    }
    // the picture itself may be yellow: the bar is 14 to 16 % wide, and a
    // Japanese one has a black line beside it
    let end = if last > 34 { 30 } else { last + 3 };
    Some((end as f64 / 200.0 * img.width() as f64) as u32)
}

/// A label that is a long strip with the title on a plain ground (a Master
/// System cartridge's top edge, the end of an Intellivision one): the
/// title's part, with more of the ground above and below it, so the title
/// is not cut. None: not such a label.
fn strip(img: &RgbImage, folder: &str, aspect: f64) -> Option<RgbImage> {
    let (w, h) = img.dimensions();
    if w as f64 / h as f64 <= aspect * 1.05 || h < 8 {
        return None;
    }
    // the ground's colour
    let median = |k: usize| {
        let mut n = [0u32; 256];
        img.pixels().for_each(|p| n[p[k] as usize] += 1);
        let mut left = w * h / 2;
        n.iter().position(|c| left.checked_sub(*c).map(|l| left = l).is_none()).unwrap_or(0) as u8
    };
    let ground = Rgb([median(0), median(1), median(2)]);
    let near = img.pixels().filter(|p| (0..3).all(|k| p[k].abs_diff(ground[k]) < 40)).count();
    let plain = near as f64 >= 0.35 * (w * h) as f64;
    let (part, top, bottom) = match folder {
        "mastersystem" => {
            // nearly always red, with a black grid: the rows clear of the
            // title carry it on
            let (r, g, b) = (ground[0] as u32, ground[1] as u32, ground[2] as u32);
            let red = r >= 60 && r * 10 >= g * 18 && r * 10 >= b * 18;
            if !red && !plain {
                return None;
            }
            // the title starts near the left end
            let (t0, t1) = title(img).unwrap_or((0, w));
            let from = if t0 < w / 4 { 0.0 } else { t0 as f64 - 0.045 * w as f64 };
            let from = from.min(w as f64 - h as f64 * aspect);
            let to = (t1 as f64 + 0.045 * w as f64).max(from + h as f64 * aspect).min(w as f64);
            let part = imageops::crop_imm(img, from as u32, 0, (to - from) as u32, h).to_image();
            (part, red.then_some((0.10, 0.22)), red.then_some((0.80, 0.95)))
        }
        "intellivision" if plain => (img.clone(), None, None),
        _ => return None,
    };
    let (pw, ph) = part.dimensions();
    let oh = ((pw as f64 / aspect).round() as u32).max(ph);
    let above = (oh - ph) / 2;
    let mut out = RgbImage::from_pixel(pw, oh, ground);
    imageops::replace(&mut out, &part, 0, above as i64);
    // rows of the zone, back and forth, on from the strip's edge
    let mut fill = |zone: Option<(f64, f64)>, rows: &mut dyn Iterator<Item = u32>, up: bool| {
        let Some((a, b)) = zone else { return };
        let (a, n) = ((a * ph as f64) as u32, (((b - a) * ph as f64) as u32).max(1));
        for (i, y) in rows.enumerate() {
            let k = i as u32 % (2 * n);
            let k = if k < n { k } else { 2 * n - 1 - k };
            let from = if up { a + k } else { a + n - 1 - k };
            for x in 0..pw {
                out.put_pixel(x, y, *part.get_pixel(x, from.min(ph - 1)));
            }
        }
    };
    fill(top, &mut (0..above).rev(), true);
    fill(bottom, &mut (above + ph..oh), false);
    Some(out)
}

/// The columns (from, to) of the white title on a Master System strip,
/// without the logos at its right end. None: there is nothing white.
fn title(img: &RgbImage) -> Option<(u32, u32)> {
    let (w, h) = img.dimensions();
    let (y0, y1) = ((h as f64 * 0.15) as u32, (h as f64 * 0.85) as u32);
    let white = |x: u32| {
        let n = (y0..y1).filter(|y| img.get_pixel(x, *y).0.iter().min().unwrap() > &135).count() as u32;
        n * 100 >= (y1 - y0) * 9
    };
    let gap = (w as f64 * 0.05) as u32;
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for x in (0..w).filter(|x| white(*x)) {
        match runs.last_mut() {
            Some(r) if x - r.1 <= gap => r.1 = x,
            _ => runs.push((x, x)),
        }
    }
    // specks
    runs.retain(|r| r.1 - r.0 > w / 60);
    if runs.len() > 1 && runs.last().is_some_and(|r| r.0 as f64 > 0.64 * w as f64) {
        runs.pop();
    }
    Some((runs.first()?.0, runs.last()?.1))
}

// ---- the crop ----------------------------------------------------------------------------

/// The part of the picture to show, where there is the most to see, and how
/// much was cut off.
fn crop(img: &RgbImage, aspect: f64, on_box: bool) -> (RgbImage, f64) {
    let (x, y, w, h) = place(img, aspect, on_box);
    let kept = (w as f64 * h as f64) / (img.width() as f64 * img.height() as f64);
    (imageops::crop_imm(img, x, y, w, h).to_image(), 1.0 - kept)
}

/// Where that part is: x, y, width, height. Its shape is the area's, or as
/// far from it as it may be squeezed.
fn place(img: &RgbImage, aspect: f64, on_box: bool) -> (u32, u32, u32, u32) {
    let (w, h) = img.dimensions();
    let r = |v: f64| (v + 0.5).floor().max(1.0) as u32;
    let nw = r(h as f64 * aspect * SQUEEZE);
    let nh = r(w as f64 / aspect * SQUEEZE);
    if nw < w {
        // the middle, unless there is clearly more at one side
        let x = (w - nw) as f64 * best(&detail(img, false), nw as f64 / w as f64, 0.5);
        (x as u32, 0, nw, h)
    } else if nh < h {
        // the title is near the top more often than not
        let y = (h - nh) as f64 * best(&detail(img, true), nh as f64 / h as f64, if on_box { 0.1 } else { 0.25 });
        (0, y as u32, w, nh)
    } else {
        (0, 0, w, h)
    }
}

/// How much there is to see in each row (or column): the steps in colour of
/// a copy 48 px across, where the big letters of a title still stand out
/// and small print is gone.
fn detail(img: &RgbImage, rows: bool) -> Vec<f64> {
    const SHORT: f64 = 48.0;
    let (w, h) = (img.width() as f64, img.height() as f64);
    let k = SHORT / w.min(h);
    let (sw, sh) = ((w * k).round().max(2.0) as u32, (h * k).round().max(2.0) as u32);
    let s = imageops::thumbnail(img, sw, sh);
    let mut out = vec![0.0; if rows { sh } else { sw } as usize];
    for y in 0..sh - 1 {
        for x in 0..sw - 1 {
            let (p, right, below) = (s.get_pixel(x, y), s.get_pixel(x + 1, y), s.get_pixel(x, y + 1));
            let d: u32 = (0..3).map(|k| (p[k].abs_diff(right[k]) as u32) + p[k].abs_diff(below[k]) as u32).sum();
            out[if rows { y } else { x } as usize] += d.min(255) as f64;
        }
    }
    out
}

/// Where to put a window of `part` of the length (0: at the start, 1: at the
/// end): with the most detail in it, its edges not in the middle of
/// something, and leaning a little to `toward`.
fn best(detail: &[f64], part: f64, toward: f64) -> f64 {
    const EDGE: f64 = 0.05;
    const LEAN: f64 = 0.07;
    let n = detail.len();
    let win = ((n as f64 * part).round() as usize).clamp(1, n);
    let total: f64 = detail.iter().sum();
    if win == n || total <= 0.0 {
        return toward;
    }
    let mean = total / n as f64;
    // the detail at a cut between two rows, 0 at the picture's own edge
    let at = |i: usize| if i <= 1 || i + 1 >= n { 0.0 } else { ((detail[i - 1] + detail[i]) / 2.0 / mean).min(2.0) };
    let place = |s: usize| s as f64 / (n - win) as f64;
    let score = |s: usize| {
        detail[s..s + win].iter().sum::<f64>() / total
            - EDGE * (at(s) + at(s + win))
            - LEAN * (place(s) - toward).abs()
    };
    let s = (0..=n - win).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(0);
    place(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systems::by_folder;
    use image::Rgba;

    const DARK: [u8; 3] = [30, 30, 34];

    /// A picture painted by a function of the place (0..1 across and down).
    fn paint(w: u32, h: u32, f: impl Fn(f64, f64) -> [u8; 3]) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| Rgb(f((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64)))
    }

    /// Something to see: a chequer of two colours, `n` fields across.
    fn art(x: f64, y: f64, n: f64) -> [u8; 3] {
        if ((x * n) as u32 + (y * n) as u32) % 2 == 0 {
            [220, 60, 40]
        } else {
            [240, 220, 90]
        }
    }

    fn png(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn rgba(img: &RgbImage) -> RgbaImage {
        RgbaImage::from_fn(img.width(), img.height(), |x, y| {
            let p = img.get_pixel(x, y);
            Rgba([p[0], p[1], p[2], 255])
        })
    }

    /// The colour at a place (0..1) of a finished sticker.
    fn at(s: &Sticker, x: f64, y: f64) -> [i32; 3] {
        let n = |i: usize| u16::from_le_bytes([s.data[i], s.data[i + 1]]) as i32;
        let (w, h) = (n(4), n(6));
        let p = n(8 + 2 * ((y * h as f64) as i32 * w + (x * w as f64) as i32) as usize);
        [(p >> 11) * 255 / 31, (p >> 5 & 63) * 255 / 63, (p & 31) * 255 / 31]
    }

    fn near(a: [i32; 3], b: [u8; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k] as i32).abs() < 24)
    }

    /// A photo of a cartridge: `label` in its box, dark plastic around it.
    fn cartridge(aspect: f64, b: [f64; 4], label: impl Fn(f64, f64) -> [u8; 3]) -> RgbImage {
        paint((500.0 * aspect) as u32, 500, |x, y| {
            if x > b[0] && x < b[2] && y > b[1] && y < b[3] {
                label((x - b[0]) / (b[2] - b[0]), (y - b[1]) / (b[3] - b[1]))
            } else {
                DARK
            }
        })
    }

    #[test]
    fn label_from_a_photo() {
        // a Game Pak: only its label is on the sticker, all of it
        let nes = by_folder("nes").unwrap();
        let label = |x: f64, y: f64| if y < 0.5 { [200, 30, 30] } else if x < 0.5 { [30, 200, 30] } else { [30, 30, 200] };
        let photo = cartridge(0.90, shells("nes")[0].label, label);
        let s = sticker(&png(&photo), nes, Shows::Media).unwrap();
        assert!(s.suits() && s.loss < 0.02, "{}", s.loss);
        assert!(near(at(&s, 0.05, 0.05), [200, 30, 30]), "{:?}", at(&s, 0.05, 0.05));
        assert!(near(at(&s, 0.05, 0.95), [30, 200, 30]));
        assert!(near(at(&s, 0.95, 0.95), [30, 30, 200]));
        // the same with a white background and with a transparent one
        let mut on_white = RgbImage::from_pixel(photo.width() + 80, photo.height() + 60, Rgb([255, 255, 255]));
        imageops::replace(&mut on_white, &photo, 40, 30);
        let mut clear = RgbaImage::new(photo.width() + 80, photo.height() + 60);
        imageops::replace(&mut clear, &rgba(&photo), 50, 10);
        let mut clear_png = Vec::new();
        clear.write_to(&mut std::io::Cursor::new(&mut clear_png), image::ImageFormat::Png).unwrap();
        for bytes in [png(&on_white), clear_png] {
            let s = sticker(&bytes, nes, Shows::Media).unwrap();
            assert!(near(at(&s, 0.05, 0.05), [200, 30, 30]) && near(at(&s, 0.95, 0.95), [30, 30, 200]));
        }
        // a Famicom cartridge has another outline, a bare one no label
        assert!(sticker(&png(&cartridge(1.5, [0.1, 0.1, 0.9, 0.7], label)), nes, Shows::Media).is_err());
        assert!(sticker(&png(&cartridge(0.90, [0.0; 4], label)), nes, Shows::Media).is_err());
        // a system without a cartridge
        assert!(sticker(&png(&photo), by_folder("mame").unwrap(), Shows::Media).is_err());
        assert!(sticker(b"not a picture", nes, Shows::Media).is_err());
    }

    #[test]
    fn every_label_box_is_on_the_cartridge() {
        for sys in crate::systems::SYSTEMS {
            for s in shells(sys.folder) {
                assert!(s.outline.0 < s.outline.1, "{}", sys.folder);
                for [l, t, r, b] in [Some(s.label), s.turned].into_iter().flatten() {
                    assert!(0.0 <= l && l < r && r <= 1.0 && 0.0 <= t && t < b && b <= 1.0, "{}", sys.folder);
                    // the label has about the area's shape, or the sticker
                    // shows a part of it only
                    let a = (s.outline.0 + s.outline.1) / 2.0 * (r - l) / (b - t);
                    let off = (a / sys.aspect()).max(sys.aspect() / a);
                    let odd = ["mastersystem", "wswan", "atari7800", "intellivision", "megadrive", "dos", "pc88", "x1"];
                    assert!(odd.contains(&sys.folder) || off < 1.45, "{} {a:.2} for {:.2}", sys.folder, sys.aspect());
                }
            }
        }
    }

    #[test]
    fn genesis_band_goes() {
        // the picture above, a black band with a light logo below
        let label = |from: f64| {
            move |x: f64, y: f64| {
                if y < from {
                    art(x, y, 6.0)
                } else if (0.3..0.7).contains(&x) && y > from + 0.08 && y < 0.92 {
                    [230, 230, 230]
                } else {
                    [16, 16, 18]
                }
            }
        };
        let img = paint(480, 400, label(0.75));
        let y = band_top(&img).unwrap() as f64 / 400.0;
        // 0.75, less the arch over the logo: 0.055 of the width
        assert!((0.66..0.70).contains(&y), "{y}");
        // no band: a picture that is dark at its foot, or nothing dark there
        assert_eq!(band_top(&paint(480, 400, |x, y| if y < 0.75 { art(x, y, 6.0) } else { [16, 16, 18] })), None);
        assert_eq!(band_top(&paint(480, 400, |x, y| art(x, y, 6.0))), None);
        // on the sticker nothing of it is left
        let s = sticker(&png(&img), by_folder("megadrive").unwrap(), Shows::Label).unwrap();
        assert!(!near(at(&s, 0.04, 0.97), [16, 16, 18]) && !near(at(&s, 0.96, 0.97), [16, 16, 18]));
    }

    #[test]
    fn genesis_band_on_a_scan() {
        let mega = by_folder("megadrive").unwrap();
        // a scan as it comes: a light line over the band, print in it, and a
        // picture that is as dark at its sides above it
        let label = |x: f64, y: f64| {
            if y < 0.72 {
                if (0.2..0.8).contains(&x) { art(x, y, 6.0) } else { [20, 18, 24] }
            } else if y < 0.735 {
                [200, 200, 200]
            } else if (0.3..0.7).contains(&x) && (0.80..0.92).contains(&y) {
                [230, 230, 230]
            } else if (0.03..0.06).contains(&x) {
                [150, 150, 150]
            } else {
                [16, 16, 18]
            }
        };
        let y = band_top(&paint(480, 400, label)).unwrap() as f64 / 400.0;
        assert!((0.62..0.70).contains(&y), "{y}");
        // a label with small print there instead loses that
        let print = paint(480, 400, |x, y| if y < 0.86 { art(x, y, 6.0) } else { [200, 200, 210] });
        assert_eq!(own_parts(print, "megadrive", mega.aspect()).height(), 344);
        // a Japanese one has neither
        let jp = paint(532, 400, |x, y| art(x, y, 6.0));
        assert_eq!(own_parts(jp, "megadrive", mega.aspect()).height(), 400);
        // a wide label keeps its band: a strip would be left without it
        let wide = paint(748, 400, |x, y| label(x, y));
        assert_eq!(own_parts(wide, "megadrive", mega.aspect()).height(), 400);
    }

    #[test]
    fn electronic_arts_art_is_whole() {
        // black, the art in the middle, print below it: all of the art's
        // height shows, between more of the black
        let img = paint(500, 550, |x, y| {
            if (0.12..0.88).contains(&x) && (0.08..0.78).contains(&y) {
                if y < 0.13 { [250, 40, 40] } else if y > 0.73 { [40, 40, 250] } else { [190, 190, 190] }
            } else if (0.1..0.3).contains(&x) && (0.83..0.85).contains(&y) {
                [255, 255, 255]
            } else {
                [2, 2, 2]
            }
        });
        let s = sticker(&png(&img), by_folder("megadrive").unwrap(), Shows::Label).unwrap();
        assert!(s.loss < 0.02, "{}", s.loss);
        assert!(near(at(&s, 0.5, 0.03), [250, 40, 40]) && near(at(&s, 0.5, 0.97), [40, 40, 250]));
        assert!(near(at(&s, 0.03, 0.5), [2, 2, 2]) && near(at(&s, 0.97, 0.5), [2, 2, 2]));
    }

    #[test]
    fn yellow_bar_goes() {
        let bar = |x: f64, y: f64| if x < 0.14 { [240, 190, 20] } else { [30, 30, 60 + (100.0 * y) as u8] };
        let img = paint(500, 280, bar);
        let x = bar_end(&img).unwrap() as f64 / 500.0;
        assert!((0.14..0.17).contains(&x), "{x}");
        assert_eq!(bar_end(&paint(500, 280, |_, y| [30, 30, 60 + (100.0 * y) as u8])), None);
        // a picture that is yellow all over keeps most of itself
        let x = bar_end(&paint(500, 280, |_, _| [240, 190, 20])).unwrap() as f64 / 500.0;
        assert!(x <= 0.15, "{x}");
        let s = sticker(&png(&img), by_folder("sega32x").unwrap(), Shows::Label).unwrap();
        assert!(!near(at(&s, 0.01, 0.5), [240, 190, 20]));
    }

    #[test]
    fn master_system_title_is_whole() {
        // the red strip with its title at the left and the logo at the right
        let img = paint(1400, 200, |x, y| {
            let title = (0.06..0.40).contains(&x) && (0.35..0.65).contains(&y) && (x * 100.0) as u32 % 3 != 0;
            let logo = (0.88..0.96).contains(&x) && (0.35..0.65).contains(&y);
            if title || logo { [250, 250, 250] } else { [190, 40, 30] }
        });
        let (a, b) = title(&img).unwrap();
        assert!((a as f64 / 1400.0 - 0.06).abs() < 0.02 && (b as f64 / 1400.0 - 0.40).abs() < 0.02, "{a} {b}");
        let s = sticker(&png(&img), by_folder("mastersystem").unwrap(), Shows::Label).unwrap();
        assert!(s.loss < 0.01);
        // red all round, with the title in the middle
        assert!(near(at(&s, 0.02, 0.05), [190, 40, 30]) && near(at(&s, 0.98, 0.95), [190, 40, 30]));
        // no title to find on a plain strip
        assert!(title(&paint(1400, 200, |_, _| [190, 40, 30])).is_none());
        // other grounds do as well (dark red, white, blue), a picture does not
        let ms = by_folder("mastersystem").unwrap();
        for ground in [[90, 7, 5], [245, 245, 245], [6, 9, 87]] {
            let ink = if ground[0] > 200 { [40, 40, 120] } else { [250, 250, 250] };
            let img = paint(1400, 200, |x, y| {
                let t = (0.06..0.40).contains(&x) && (0.35..0.65).contains(&y) && (x * 100.0) as u32 % 3 != 0;
                if t { ink } else { ground }
            });
            let s = sticker(&png(&img), ms, Shows::Label).unwrap();
            assert!(s.loss < 0.01 && near(at(&s, 0.02, 0.05), ground), "{ground:?} {}", s.loss);
        }
        let picture = paint(1400, 200, |x, y| [(255.0 * x) as u8, (255.0 * y) as u8, 255 - (255.0 * x) as u8]);
        assert!(sticker(&png(&picture), ms, Shows::Label).unwrap().loss > 0.3);
    }

    #[test]
    fn card_without_its_white_edge() {
        // a HuCard's label with the end of the black part and the white edge
        let card = |x: f64, y: f64| {
            if y < 0.06 {
                [20, 20, 20]
            } else if y < 0.12 {
                [240, 240, 240]
            } else {
                art(x, y, 5.0)
            }
        };
        let img = below_white(rgba(&paint(300, 240, card)));
        assert!((205..=211).contains(&img.height()), "{}", img.height());
        // without one it stays as it is
        let whole = below_white(rgba(&paint(300, 240, |x, y| art(x, y, 5.0))));
        assert_eq!(whole.height(), 240);
    }

    #[test]
    fn msx_cartridges_and_cassettes() {
        let msx = by_folder("msx1").unwrap();
        // the label on the upper half: some of the plastic below it shows
        let half = cartridge(1.58, [0.14, 0.0, 0.86, 0.54], |_, _| [200, 200, 60]);
        let s = sticker(&png(&half), msx, Shows::Media).unwrap();
        assert!(near(at(&s, 0.5, 0.3), [200, 200, 60]) && near(at(&s, 0.5, 0.95), DARK));
        // a cassette: a label all over with two reels, alike
        let tape = paint(790, 500, |x, y| {
            let reel = |cx: f64| ((x - cx) * 1.58).powi(2) + (y - 0.43).powi(2) < 0.005;
            if reel(0.3) || reel(0.7) { [20, 20, 20] } else if y < 0.75 { [230, 230, 220] } else { DARK }
        });
        assert!(sticker(&png(&tape), msx, Shows::Media).is_err());
        // as a Spectrum game that is what the photo has to be
        assert!(sticker(&png(&tape), by_folder("zxspectrum").unwrap(), Shows::Media).is_ok());
    }

    #[test]
    fn see_through_parts() {
        // a disc: its corners take the colour beside them, not white
        let disc = RgbaImage::from_fn(200, 200, |x, y| {
            let r = ((x as f64 - 99.5).powi(2) + (y as f64 - 99.5).powi(2)).sqrt();
            if (15.0..100.0).contains(&r) { Rgba([20, 60, 160, 255]) } else { Rgba([0, 0, 0, 0]) }
        });
        let out = square_off(&disc, [255, 255, 255]);
        assert_eq!(*out.get_pixel(2, 60), Rgb([20, 60, 160]));
        assert_eq!(*out.get_pixel(100, 100), Rgb([255, 255, 255])); // the hole
    }

    #[test]
    fn crops_where_the_title_is() {
        // a tall box with its title near the top and nothing much below
        let top = paint(300, 420, |x, y| if (0.05..0.25).contains(&y) { art(x, y, 20.0) } else { [40, 60, 120] });
        let (x, y, w, h) = place(&top, 1.67, true);
        assert!(x == 0 && w == 300 && y as f64 <= 0.05 * 420.0 && (y + h) as f64 >= 0.25 * 420.0, "{y} {h}");
        // near the foot
        let foot = paint(300, 420, |x, y| if (0.70..0.92).contains(&y) { art(x, y, 20.0) } else { [40, 60, 120] });
        let (_, y, _, h) = place(&foot, 1.67, true);
        assert!(y as f64 <= 0.71 * 420.0 && (y + h) as f64 >= 0.91 * 420.0, "{y} {h}");
        // nothing to go by: a box near its top, a wide picture in the middle
        let plain = |w, h| paint(w, h, |_, _| [40, 60, 120]);
        let (_, y, _, h) = place(&plain(300, 420), 1.0, true);
        assert!((y as f64 / (420 - h) as f64 - 0.1).abs() < 0.03);
        let (x, _, w, _) = place(&plain(600, 200), 1.0, false);
        assert!((x as f64 / (600 - w) as f64 - 0.5).abs() < 0.01);
    }

    #[test]
    fn squeezed_before_it_is_cut() {
        // up to SQUEEZE narrower or flatter it is all there
        for a in [1.0 / 1.11, 1.0, 1.11] {
            let img = paint((400.0 * a) as u32, 400, |x, y| art(x, y, 8.0));
            assert_eq!(crop(&img, 1.0, false).1, 0.0, "{a}");
        }
        // beyond that only the rest is cut
        let img = paint(800, 400, |x, y| art(x, y, 8.0));
        let (out, loss) = crop(&img, 1.0, false);
        assert!((loss - (1.0 - SQUEEZE / 2.0)).abs() < 0.01 && !Sticker { data: Vec::new(), loss }.suits());
        assert_eq!(out.width(), 448);
    }

    fn png_a(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    /// Three fields: where each corner of a label went shows.
    fn fields(x: f64, y: f64) -> [u8; 3] {
        if y < 0.5 {
            [200, 30, 30]
        } else if x < 0.5 {
            [30, 200, 30]
        } else {
            [30, 30, 200]
        }
    }

    /// A photo of a 3.5" disk: the label in its box, the shutter with its
    /// window at the other end, and (`corner`) nothing where the corner
    /// beside the shutter is cut off. `up`: with the label end up.
    fn disk_photo(up: bool, corner: bool, shutter: [u8; 3]) -> RgbaImage {
        let s = &shells("amiga600")[0];
        let b = if up { s.label } else { s.turned.unwrap() };
        RgbaImage::from_fn(480, 500, |px, py| {
            let (x, y) = ((px as f64 + 0.5) / 480.0, (py as f64 + 0.5) / 500.0);
            // the place on the disk, as it is with the label end up
            let (dx, dy) = if up { (x, y) } else { (1.0 - x, 1.0 - y) };
            if corner && dx + (1.0 - dy) < 0.05 {
                return Rgba([0, 0, 0, 0]);
            }
            let c = if x > b[0] && x < b[2] && y > b[1] && y < b[3] {
                fields((x - b[0]) / (b[2] - b[0]), (y - b[1]) / (b[3] - b[1]))
            } else if (0.24..0.76).contains(&dx) && dy > 0.66 {
                if (0.56..0.68).contains(&dx) && dy > 0.72 { [25, 30, 70] } else { shutter }
            } else {
                [30, 60, 150]
            };
            Rgba([c[0], c[1], c[2], 255])
        })
    }

    #[test]
    fn disks_either_way_up() {
        let (silver, black) = ([150, 152, 155], [22, 22, 24]);
        for folder in ["amiga600", "atarist"] {
            let sys = by_folder(folder).unwrap();
            // the cut corner tells, whatever the shutter is like; without it
            // (a photo cut to the disk) a shutter of bare metal does
            for (up, corner, shutter) in [(true, true, black), (false, true, black), (true, false, silver), (false, false, silver)] {
                let s = sticker(&png_a(&disk_photo(up, corner, shutter)), sys, Shows::Media).unwrap();
                assert!(s.suits() && s.loss < 0.02, "{folder} {up} {corner} {}", s.loss);
                assert!(near(at(&s, 0.05, 0.05), [200, 30, 30]), "{folder} {up} {corner} {:?}", at(&s, 0.05, 0.05));
                assert!(near(at(&s, 0.05, 0.95), [30, 200, 30]) && near(at(&s, 0.95, 0.95), [30, 30, 200]));
            }
            // neither: it may be either way up
            assert!(sticker(&png_a(&disk_photo(true, false, black)), sys, Shows::Media).is_err());
            assert!(sticker(&png_a(&disk_photo(false, false, black)), sys, Shows::Media).is_err());
        }
        // a DOS game's label is a strip: the upper part of such a disk's
        let s = sticker(&png_a(&disk_photo(true, true, black)), by_folder("dos").unwrap(), Shows::Media).unwrap();
        assert!(s.suits() && near(at(&s, 0.5, 0.1), [200, 30, 30]), "{} {:?}", s.loss, at(&s, 0.5, 0.1));
    }

    #[test]
    fn floppy_disks_and_discs() {
        // a 5.25" disk: black, its label along the top edge, above the hub
        assert!(shells("dos")[0].label[3] < 0.36);
        let floppy = paint(500, 500, |x, y| if x > 0.05 && x < 0.95 && y > 0.04 && y < 0.29 { art(x, y, 14.0) } else { DARK });
        // a CD: nothing of it at the corners
        let disc = RgbaImage::from_fn(400, 400, |x, y| {
            let (fx, fy) = ((x as f64 + 0.5) / 400.0, (y as f64 + 0.5) / 400.0);
            let c = art(fx, fy, 10.0);
            let r = ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt();
            if (0.06..0.5).contains(&r) { Rgba([c[0], c[1], c[2], 255]) } else { Rgba([0, 0, 0, 0]) }
        });
        for folder in ["dos", "pc88", "x1"] {
            let sys = by_folder(folder).unwrap();
            let s = sticker(&png(&floppy), sys, Shows::Media).unwrap();
            assert!(s.suits(), "{folder} {}", s.loss);
            assert!(sticker(&png_a(&disc), sys, Shows::Media).is_err(), "{folder}");
        }
        assert!(sticker(&png_a(&disc), by_folder("amiga600").unwrap(), Shows::Media).is_err());
        // the games ScummVM runs came on both, and its model is the CD
        let scummvm = by_folder("scummvm").unwrap();
        assert!(sticker(&png_a(&disc), scummvm, Shows::Media).unwrap().suits());
        assert!(sticker(&png(&floppy), scummvm, Shows::Media).is_err());
        // a console's did not: a photo cut to its disc's square is the disc
        assert!(sticker(&png(&floppy), by_folder("psx").unwrap(), Shows::Media).is_ok());
        assert!(sticker(&png_a(&disc), by_folder("pcfx").unwrap(), Shows::Media).is_ok());
    }

    #[test]
    fn a_computers_cartridges_and_cassettes() {
        // a cassette: a label all over with two reels, alike
        let tape = |w: u32| {
            paint(w, 500, |x, y| {
                let reel = |cx: f64| ((x - cx) * w as f64 / 500.0).powi(2) + (y - 0.43).powi(2) < 0.005;
                if reel(0.3) || reel(0.7) { [20, 20, 20] } else if y < 0.75 { [230, 230, 220] } else { DARK }
            })
        };
        // the VIC-20's model is the cartridge: not a cassette, and not one
        // on a photo as wide as a cartridge's either
        let vic20 = by_folder("vic20").unwrap();
        let s = sticker(&png(&cartridge(1.74, shells("vic20")[0].label, fields)), vic20, Shows::Media).unwrap();
        assert!(s.suits() && near(at(&s, 0.05, 0.05), [200, 30, 30]) && near(at(&s, 0.95, 0.95), [30, 30, 200]));
        assert!(sticker(&png(&tape(790)), vic20, Shows::Media).is_err());
        assert!(sticker(&png(&tape(860)), vic20, Shows::Media).is_err());
        // the Atari 8-bit's too
        let atari = by_folder("atari800").unwrap();
        assert!(sticker(&png(&cartridge(0.83, shells("atari800")[0].label, fields)), atari, Shows::Media).unwrap().suits());
        assert!(sticker(&png(&tape(790)), atari, Shows::Media).is_err());
        // the ZX81's is the cassette
        assert!(sticker(&png(&tape(790)), by_folder("zx81").unwrap(), Shows::Media).unwrap().suits());
        // a Commodore 64 game came on all sorts of things, each maker's
        // cartridge with its label at another place: no photo is used
        assert!(shells("c64").is_empty());
        // a PICO-8 cart's photo is the cart's picture
        let cart = paint(160, 205, |x, y| art(x, y, 8.0));
        assert!(sticker(&png(&cart), by_folder("pico8").unwrap(), Shows::Media).unwrap().loss < 0.02);
    }

    #[test]
    fn what_is_around_a_cartridge() {
        let photo = cartridge(0.9, [0.2, 0.2, 0.8, 0.8], fields);
        assert_eq!(Ground::of(&rgba(&photo)), Ground::Plain(DARK));
        // see-through, with a soft shadow
        let mut clear = RgbaImage::from_pixel(600, 600, Rgba([0, 0, 0, 0]));
        imageops::replace(&mut clear, &rgba(&photo), 20, 30);
        clear.put_pixel(5, 5, Rgba([0, 0, 0, 30]));
        assert_eq!(Ground::of(&clear), Ground::Clear);
        assert_eq!(outline(&clear, Ground::Clear).dimensions(), photo.dimensions());
        // a picture all over: nothing to cut it to
        let all = rgba(&paint(200, 200, |x, y| art(x, y, 8.0)));
        assert_eq!(Ground::of(&all), Ground::Unknown);
        assert_eq!(outline(&all, Ground::Unknown).dimensions(), (200, 200));
        assert!(!round(&all, Ground::Unknown) && label_up(&all, Ground::Unknown).is_none());
    }
}
