// SPDX-License-Identifier: GPL-3.0-or-later
//! What identifies a dump exactly, for the libretro DATs (MainUI's RomIdent.kt):
//! the CRC32s of the game files (read from a zip's directory without unpacking
//! it) and the serial / game id a cartridge header or disc carries. Big disc
//! images are not checksummed: their serial identifies them instead.
//!
//! Only the systems of X7 Game are here. The others MainUI handles (N64, DS,
//! 3DS, GameCube, Wii, PS2, PSP, PS3, Saturn, Dreamcast) have no X7 folder.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

/// Files up to this size are checksummed when nothing else identifies them.
pub const MAX_CRC: u64 = 256 << 20;
/// Checksummed even when a serial was found (cheap for cartridge sized files).
pub const SMALL: u64 = 64 << 20;

/// Container formats: the DATs list the CRCs of the tracks inside them, never
/// the container's, so a whole-file CRC could not match.
const CONTAINERS: &[&str] = &[
    "chd", "cso", "zso", "rvz", "wbfs", "pbp", "7z", "gcz", "wia", "ciso", "rar",
];

fn ext(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// Uppercase 8-hex CRC32s. A zip gives the CRCs of its entries (biggest first),
/// a plain file its own CRC when it is small enough, a container nothing.
pub fn crcs(path: &Path, also_large: bool) -> Vec<String> {
    let e = ext(path);
    if !path.is_file() || CONTAINERS.contains(&e.as_str()) {
        return Vec::new();
    }
    if e == "zip" {
        return zip_crcs(path);
    }
    let Ok(size) = std::fs::metadata(path).map(|m| m.len()) else {
        return Vec::new();
    };
    let limit = if also_large { MAX_CRC } else { SMALL };
    if size > limit {
        return Vec::new();
    }
    let Ok(mut f) = File::open(path) else {
        return Vec::new();
    };
    let mut crc = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => crc.update(&buf[..n]),
        }
    }
    vec![format!("{:08X}", crc.finalize())]
}

fn zip_crcs(path: &Path) -> Vec<String> {
    let Ok(f) = File::open(path) else {
        return Vec::new();
    };
    let Ok(mut ar) = zip::ZipArchive::new(f) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for i in 0..ar.len() {
        if let Ok(z) = ar.by_index_raw(i) {
            if !z.is_dir() {
                entries.push((z.size(), z.crc32()));
            }
        }
    }
    entries.sort_by_key(|a| std::cmp::Reverse(a.0));
    entries.into_iter().map(|(_, c)| format!("{c:08X}")).collect()
}

/// Serials / game ids for an X7 folder, in the forms the DATs use.
/// Never panics: a missing file or an unreadable header gives an empty list.
pub fn serials(path: &Path, folder: &str) -> Vec<String> {
    find_serials(path, folder).unwrap_or_default()
}

fn find_serials(path: &Path, folder: &str) -> Option<Vec<String>> {
    match folder {
        "gba" => {
            let h = head(path, 0xB0);
            ascii(&h, 0xAC, 4).map(|s| vec![s]).or(Some(Vec::new()))
        }
        "psx" => {
            if ext(path) == "pbp" {
                return pbp_serial(path).map(|s| vec![s]).or(Some(Vec::new()));
            }
            let mut iso = Iso::of(path)?;
            if let Some(cnf) = iso.read_file("SYSTEM.CNF") {
                if let Some(s) = boot_serial(&latin1(&cnf)) {
                    return Some(vec![s]);
                }
            }
            pbp_serial(path).map(|s| vec![s]).or(Some(Vec::new()))
        }
        "segacd" => {
            let mut iso = Iso::of(path)?;
            Some(mega_cd_serial(&iso.sector(0, 1)).into_iter().collect())
        }
        _ => Some(Vec::new()),
    }
}

/// First `n` bytes of a file, or of the biggest file inside a zip.
fn head(path: &Path, n: usize) -> Vec<u8> {
    if ext(path) == "zip" {
        return zip_head(path, n);
    }
    let Ok(mut f) = File::open(path) else {
        return Vec::new();
    };
    let mut out = vec![0u8; n];
    let mut off = 0;
    while off < n {
        match f.read(&mut out[off..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => off += k,
        }
    }
    out.truncate(off);
    out
}

fn zip_head(path: &Path, n: usize) -> Vec<u8> {
    let Ok(f) = File::open(path) else {
        return Vec::new();
    };
    let Ok(mut ar) = zip::ZipArchive::new(f) else {
        return Vec::new();
    };
    let mut best: Option<(u64, usize)> = None;
    for i in 0..ar.len() {
        if let Ok(z) = ar.by_index_raw(i) {
            if !z.is_dir() && best.is_none_or(|(s, _)| z.size() > s) {
                best = Some((z.size(), i));
            }
        }
    }
    let Some((_, i)) = best else {
        return Vec::new();
    };
    let Ok(mut z) = ar.by_index(i) else {
        return Vec::new();
    };
    let mut out = vec![0u8; n];
    let mut off = 0;
    while off < n {
        match z.read(&mut out[off..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => off += k,
        }
    }
    out.truncate(off);
    out
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// `len` ASCII bytes at `off`, only when all are A-Z or 0-9.
fn ascii(b: &[u8], off: usize, len: usize) -> Option<String> {
    let s = b.get(off..off.checked_add(len)?)?;
    if s.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        Some(s.iter().map(|&c| c as char).collect())
    } else {
        None
    }
}

fn le16(b: &[u8], o: usize) -> u32 {
    u16::from_le_bytes([b.get(o).copied().unwrap_or(0), b.get(o + 1).copied().unwrap_or(0)]) as u32
}

fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([
        b.get(o).copied().unwrap_or(0),
        b.get(o + 1).copied().unwrap_or(0),
        b.get(o + 2).copied().unwrap_or(0),
        b.get(o + 3).copied().unwrap_or(0),
    ])
}

// ---- Sony -----------------------------------------------------------------------------

static BOOT_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)BOOT2?\s*=\s*cdrom0?:\\*([A-Z]{4})[_-](\d{3})\.?(\d{2})").unwrap()
});
static SONY_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([A-Z]{4})-?(\d{5})").unwrap());

/// "BOOT = cdrom:\\SCUS_941.63;1" -> "SCUS94163".
fn boot_serial(system_cnf: &str) -> Option<String> {
    let c = BOOT_LINE.captures(system_cnf)?;
    Some(format!("{}{}{}", &c[1], &c[2], &c[3]).to_uppercase())
}

fn sony_id(text: &str) -> Option<String> {
    let up = text.to_uppercase();
    let c = SONY_ID.captures(&up)?;
    Some(format!("{}{}", &c[1], &c[2]))
}

/// PS1 games converted for PSP (EBOOT.PBP): DISC_ID in its embedded PARAM.SFO.
fn pbp_serial(path: &Path) -> Option<String> {
    if ext(path) != "pbp" {
        return None;
    }
    let mut f = File::open(path).ok()?;
    let mut h = [0u8; 0x28];
    f.read_exact(&mut h).ok()?;
    if h[0] != 0 || h[1] != b'P' {
        return None;
    }
    let sfo_at = le32(&h, 0x08) as u64;
    let icon_at = le32(&h, 0x0C) as u64;
    if sfo_at == 0 || icon_at <= sfo_at || icon_at - sfo_at > 65536 {
        return None;
    }
    f.seek(SeekFrom::Start(sfo_at)).ok()?;
    let mut sfo = vec![0u8; (icon_at - sfo_at) as usize];
    f.read_exact(&mut sfo).ok()?;
    sfo_get(&sfo, "DISC_ID").and_then(|s| sony_id(&s))
}

/// PARAM.SFO reader (string values only).
fn sfo_get(b: &[u8], key: &str) -> Option<String> {
    if b.len() < 0x14 || b.get(0..4)? != b"\0PSF" {
        return None;
    }
    let key_table = le32(b, 0x08) as usize;
    let data_table = le32(b, 0x0C) as usize;
    let count = le32(b, 0x10) as usize;
    if count > 4096 {
        return None;
    }
    for i in 0..count {
        let e = 0x14 + i * 16;
        if e + 16 > b.len() {
            break;
        }
        let k = cstr(b, key_table.saturating_add(le16(b, e) as usize))?;
        if k != key {
            continue;
        }
        let len = le32(b, e + 4) as usize;
        let d_off = data_table.saturating_add(le32(b, e + 12) as usize);
        let end = d_off.checked_add(len)?;
        if end > b.len() {
            return None;
        }
        return Some(String::from_utf8_lossy(&b[d_off..end]).trim_end_matches('\0').to_string());
    }
    None
}

fn cstr(b: &[u8], off: usize) -> Option<String> {
    let rest = b.get(off..)?;
    let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
    Some(latin1(&rest[..end]))
}

// ---- Sega -----------------------------------------------------------------------------

static MEGA_CD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:GM|AI|OS)\s+([A-Z]{1,4}-?\s?\d{3,6}(?:-\d{2})?)").unwrap()
});
static VERSION_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-0\d$").unwrap());

/// Mega-CD: "GM T-93175 -00" in the Sega header -> "T-93175".
fn mega_cd_serial(sector0: &[u8]) -> Option<String> {
    let s = latin1(sector0);
    if !s.contains("SEGADISCSYSTEM") && !s.contains("SEGABOOTDISC") {
        return None;
    }
    let c = MEGA_CD.captures(&s)?;
    let v = c[1].replace(' ', "");
    Some(VERSION_SUFFIX.replace(&v, "").into_owned())
}

// ---- ISO 9660 -------------------------------------------------------------------------

/// Minimal ISO 9660 reader for images with 2048 byte sectors (.iso) or raw
/// 2352 byte sectors (.bin, mode 1 or mode 2). It reads the root directory and
/// one level below: enough for SYSTEM.CNF and a disc's system area.
struct Iso {
    file: File,
    len: u64,
    sector_size: u64,
    data_offset: u64,
}

impl Iso {
    /// Opens a disc image (or the first track a .cue / .m3u names).
    fn of(path: &Path) -> Option<Iso> {
        let file = match ext(path).as_str() {
            "cue" => cue_track(path)?,
            "m3u" => {
                let text = std::fs::read_to_string(path).ok()?;
                let dir = path.parent()?;
                let first = text
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty() && !l.starts_with('#'))?;
                let p = dir.join(first.replace('\\', "/"));
                if ext(&p) == "cue" {
                    cue_track(&p)?
                } else {
                    p
                }
            }
            "iso" | "bin" | "img" => path.to_path_buf(),
            _ => return None,
        };
        if !file.is_file() {
            return None;
        }
        let f = File::open(&file).ok()?;
        let len = f.metadata().ok()?.len();
        let mut iso = Iso { file: f, len, sector_size: 2048, data_offset: 0 };
        let mut at = |pos: u64, s: &str| iso.at(pos, s);
        if at(16 * 2048 + 1, "CD001") {
            iso.sector_size = 2048;
            iso.data_offset = 0;
        } else if at(16 * 2352 + 16 + 1, "CD001") {
            iso.sector_size = 2352;
            iso.data_offset = 16; // mode 1
        } else if at(16 * 2352 + 24 + 1, "CD001") {
            iso.sector_size = 2352;
            iso.data_offset = 24; // mode 2
        } else if at(0, "SEGA") {
            iso.sector_size = 2048;
            iso.data_offset = 0; // Sega discs: system area only
        } else if at(16, "SEGA") {
            iso.sector_size = 2352;
            iso.data_offset = 16;
        } else {
            return None;
        }
        Some(iso)
    }

    fn at(&mut self, pos: u64, s: &str) -> bool {
        if pos + s.len() as u64 > self.len {
            return false;
        }
        if self.file.seek(SeekFrom::Start(pos)).is_err() {
            return false;
        }
        let mut b = vec![0u8; s.len()];
        if self.file.read_exact(&mut b).is_err() {
            return false;
        }
        latin1(&b) == s
    }

    fn sector(&mut self, lba: u64, count: usize) -> Vec<u8> {
        let mut out = vec![0u8; 2048 * count];
        for i in 0..count {
            let pos = (lba + i as u64) * self.sector_size + self.data_offset;
            if pos + 2048 > self.len || self.file.seek(SeekFrom::Start(pos)).is_err() {
                out.truncate(i * 2048);
                break;
            }
            if self.file.read_exact(&mut out[i * 2048..(i + 1) * 2048]).is_err() {
                out.truncate(i * 2048);
                break;
            }
        }
        out
    }

    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        let pvd = self.sector(16, 1);
        if pvd.len() < 2048 || pvd.get(1..6)? != b"CD001" {
            return None;
        }
        let mut dir_lba = le32(&pvd, 158) as u64;
        let mut dir_len = le32(&pvd, 166) as usize;
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let (lba, len) = self.find(dir_lba, dir_len, part)?;
            if i + 1 == parts.len() {
                let len = len.min(1 << 20);
                let data = self.sector(lba, len.div_ceil(2048));
                return data.get(..len).map(|s| s.to_vec());
            }
            dir_lba = lba;
            dir_len = len;
        }
        None
    }

    fn find(&mut self, lba: u64, len: usize, name: &str) -> Option<(u64, usize)> {
        let want = len.min(64 * 2048);
        let data = self.sector(lba, want.div_ceil(2048));
        let mut p = 0usize;
        while p < data.len() {
            let rec_len = data[p] as usize;
            if rec_len == 0 {
                p = (p / 2048 + 1) * 2048;
                continue;
            }
            if p + 33 > data.len() || rec_len < 34 {
                break;
            }
            let name_len = data[p + 32] as usize;
            if p + 33 + name_len > data.len() {
                break;
            }
            let n = latin1(&data[p + 33..p + 33 + name_len]);
            if n.split(';').next().is_some_and(|x| x.eq_ignore_ascii_case(name)) {
                return Some((le32(&data, p + 2) as u64, le32(&data, p + 10) as usize));
            }
            p += rec_len;
        }
        None
    }
}

static CUE_FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)FILE\s+"?(.+?)"?\s+\w+\s*$"#).unwrap());

fn cue_track(cue: &Path) -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(cue).ok()?;
    let name = text
        .lines()
        .find_map(|l| CUE_FILE.captures(l.trim()).map(|c| c[1].to_string()))?;
    cue.parent().map(|d| d.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn dir(test: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("x7romident-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn crcs_of_zip_and_file() {
        let d = dir("crcs");
        let zp = d.join("game.zip");
        {
            let mut w = zip::ZipWriter::new(File::create(&zp).unwrap());
            w.start_file("small.nes", zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b"small").unwrap();
            w.start_file("big.nes", zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b"The quick brown fox jumps over the lazy dog").unwrap();
            w.finish().unwrap();
        }
        let c = crcs(&zp, false);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], "414FA339"); // CRC of the bigger entry first
        assert_eq!(crcs(&zp, true), c);

        let fp = d.join("fox.bin");
        std::fs::write(&fp, b"The quick brown fox jumps over the lazy dog").unwrap();
        assert_eq!(crcs(&fp, false), ["414FA339"]);
        // a "container" is never checksummed
        let cp = d.join("disc.chd");
        std::fs::write(&cp, b"x").unwrap();
        assert!(crcs(&cp, true).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gba_serial() {
        let d = dir("gba");
        let p = d.join("rom.gba");
        let mut b = vec![0u8; 0xB0 + 4];
        b[0xAC..0xB0].copy_from_slice(b"ABCD");
        std::fs::write(&p, &b).unwrap();
        assert_eq!(serials(&p, "gba"), ["ABCD"]);
        // non A-Z0-9 is refused
        b[0xAC] = b'!';
        std::fs::write(&p, &b).unwrap();
        assert!(serials(&p, "gba").is_empty());
        assert!(serials(&p, "snes").is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn boot_and_sony_ids() {
        assert_eq!(boot_serial("BOOT = cdrom:\\SCUS_941.63;1").as_deref(), Some("SCUS94163"));
        assert_eq!(boot_serial("BOOT2 = cdrom0:\\SLUS_005.94;1").as_deref(), Some("SLUS00594"));
        assert_eq!(boot_serial("nothing here"), None);
        assert_eq!(sony_id("SLPM-65002").as_deref(), Some("SLPM65002"));
    }

    #[test]
    fn iso_9660_round_trip() {
        let d = dir("iso");
        let p = d.join("game.iso");
        let mut img = vec![0u8; 2048 * 19];
        // primary volume descriptor at LBA 16
        let pvd = 16 * 2048;
        img[pvd] = 1;
        img[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
        img[pvd + 158..pvd + 162].copy_from_slice(&17u32.to_le_bytes());
        img[pvd + 166..pvd + 170].copy_from_slice(&2048u32.to_le_bytes());
        // root directory at LBA 17: SYSTEM.CNF -> LBA 18
        let rec = 17 * 2048;
        let name = b"SYSTEM.CNF;1";
        img[rec] = 33 + name.len() as u8;
        img[rec + 2..rec + 6].copy_from_slice(&18u32.to_le_bytes());
        img[rec + 10..rec + 14].copy_from_slice(&30u32.to_le_bytes());
        img[rec + 32] = name.len() as u8;
        img[rec + 33..rec + 33 + name.len()].copy_from_slice(name);
        // the file at LBA 18
        let body = b"BOOT = cdrom:\\SCUS_941.63;1\n";
        img[18 * 2048..18 * 2048 + body.len()].copy_from_slice(body);
        std::fs::write(&p, img).unwrap();

        let mut iso = Iso::of(&p).unwrap();
        let cnf = iso.read_file("SYSTEM.CNF").unwrap();
        assert_eq!(boot_serial(&latin1(&cnf)).as_deref(), Some("SCUS94163"));
        assert_eq!(serials(&p, "psx"), ["SCUS94163"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sfo_and_mega_cd() {
        // A PARAM.SFO with one string entry "DISC_ID" = "SLUS-00594".
        let mut sfo = vec![0u8; 0x14 + 16];
        sfo[0..4].copy_from_slice(b"\0PSF");
        let key_table = 0x14 + 16;
        let data_table = key_table + 8;
        sfo[8..12].copy_from_slice(&(key_table as u32).to_le_bytes());
        sfo[12..16].copy_from_slice(&(data_table as u32).to_le_bytes());
        sfo[16..20].copy_from_slice(&1u32.to_le_bytes());
        sfo[0x14 + 2..0x14 + 4].copy_from_slice(&0u16.to_le_bytes()); // key offset
        sfo[0x14 + 4..0x14 + 8].copy_from_slice(&10u32.to_le_bytes()); // value len
        sfo[0x14 + 12..0x14 + 16].copy_from_slice(&0u32.to_le_bytes()); // value offset
        sfo.extend_from_slice(b"DISC_ID\0");
        sfo.extend_from_slice(b"SLUS-00594");
        assert_eq!(sfo_get(&sfo, "DISC_ID").as_deref(), Some("SLUS-00594"));

        let mut sector = [0u8; 2048];
        sector[..14].copy_from_slice(b"SEGADISCSYSTEM");
        sector[64..78].copy_from_slice(b"GM T-93175 -00");
        assert_eq!(mega_cd_serial(&sector).as_deref(), Some("T-93175"));
    }
}
