// SPDX-License-Identifier: GPL-3.0-or-later
//! What ScreenScraper is told about a game file: its name, its size and
//! its CRC32 / MD5 / SHA1.
//!
//! - A zip holding one game file is described by that file (the checksums
//!   ScreenScraper knows are the No-Intro ones of the unpacked game); the
//!   inner file's CRC is checked against the zip's own record.
//! - An arcade set is described by the zip itself: it is matched by its
//!   set name.
//! - A CD game started from an .m3u is described by the first disc's .cue
//!   (Redump sets list their .cue files with checksums), a .cue by itself.
//! - Files above the size limit (big CD images) are sent by name and size
//!   only, to spare minutes of reading the card; the name search catches
//!   them.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};
use sha1::Sha1;

#[derive(Debug, Clone, Default)]
pub struct RomInfo {
    /// the file name sent as romnom
    pub name: String,
    pub size: u64,
    pub crc: Option<String>,
    pub md5: Option<String>,
    pub sha1: Option<String>,
}

fn hex_upper(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789ABCDEF";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

fn hash_reader<R: Read>(mut r: R) -> io::Result<(u64, String, String, String)> {
    let mut crc = crc32fast::Hasher::new();
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        crc.update(&buf[..n]);
        md5.update(&buf[..n]);
        sha1.update(&buf[..n]);
        total += n as u64;
    }
    Ok((
        total,
        format!("{:08X}", crc.finalize()),
        hex_upper(md5.finalize().as_slice()),
        hex_upper(sha1.finalize().as_slice()),
    ))
}

fn ext_lower(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn whole_file(path: &Path, limit: u64) -> io::Result<RomInfo> {
    let size = fs::metadata(path)?.len();
    let mut info = RomInfo { name: file_name(path), size, ..Default::default() };
    if size <= limit {
        let (_, c, m, s) = hash_reader(File::open(path)?)?;
        info.crc = Some(c);
        info.md5 = Some(m);
        info.sha1 = Some(s);
    }
    Ok(info)
}

/// the one game file inside a zip, hashed; None when the zip holds
/// several files, is not readable, or uses a method this build lacks
fn zip_inner(path: &Path, limit: u64) -> Option<RomInfo> {
    let mut ar = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let mut idx = None;
    for i in 0..ar.len() {
        let f = ar.by_index_raw(i).ok()?;
        if f.is_dir() {
            continue;
        }
        let n = f.name().ok()?.rsplit('/').next().unwrap_or("").to_string();
        if n.starts_with('.') || n.eq_ignore_ascii_case("readme.txt") || n.ends_with(".nfo") || n.ends_with(".txt") {
            continue;
        }
        if idx.is_some() {
            return None; // several game files: not one game file
        }
        idx = Some(i);
    }
    let i = idx?;
    let f = ar.by_index(i).ok()?;
    let name = f.name().ok()?.rsplit('/').next().unwrap_or("").to_string();
    let size = f.size();
    let want_crc = f.crc32();
    if size > limit {
        return Some(RomInfo { name, size, ..Default::default() });
    }
    let (n, c, m, s) = hash_reader(f).ok()?;
    if n != size || u32::from_str_radix(&c, 16).ok()? != want_crc {
        return None;
    }
    Some(RomInfo { name, size, crc: Some(c), md5: Some(m), sha1: Some(s) })
}

/// the first disc an .m3u lists, if it is there
fn m3u_first(path: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(path).ok()?;
    let dir = path.parent()?;
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| dir.join(l.replace('\\', "/")))
        .find(|p| p.is_file())
}

/// Describe the game whose startable file is `path`.
pub fn rom_info(path: &Path, arcade: bool, limit: u64) -> io::Result<RomInfo> {
    let e = ext_lower(path);
    if arcade {
        return whole_file(path, limit);
    }
    if e == "zip" {
        if let Some(i) = zip_inner(path, limit) {
            return Ok(i);
        }
        return whole_file(path, limit);
    }
    if e == "m3u" {
        if let Some(first) = m3u_first(path) {
            return rom_info(&first, arcade, limit);
        }
    }
    whole_file(path, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn known_checksums() {
        let (n, c, m, s) = hash_reader(&b"The quick brown fox jumps over the lazy dog"[..]).unwrap();
        assert_eq!(n, 43);
        assert_eq!(c, "414FA339");
        assert_eq!(m, "9E107D9D372BB6826BD81D3542A419D6");
        assert_eq!(s, "2FD4E1C67A2D28FCED849EE1BB76E7391B93EB12");
    }

    #[test]
    fn zip_with_one_game() {
        let dir = std::env::temp_dir().join(format!("x7hash-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let zp = dir.join("Fox (USA).zip");
        {
            let mut w = zip::ZipWriter::new(File::create(&zp).unwrap());
            w.start_file("Fox (USA).gb", zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b"The quick brown fox jumps over the lazy dog").unwrap();
            w.finish().unwrap();
        }
        let i = rom_info(&zp, false, 1 << 30).unwrap();
        assert_eq!(i.name, "Fox (USA).gb");
        assert_eq!(i.size, 43);
        assert_eq!(i.crc.as_deref(), Some("414FA339"));
        let i = rom_info(&zp, true, 1 << 30).unwrap();
        assert_eq!(i.name, "Fox (USA).zip");
        let _ = fs::remove_dir_all(&dir);
    }
}
