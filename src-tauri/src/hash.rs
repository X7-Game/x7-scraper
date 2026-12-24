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

use crate::scan::{self, Roms};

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

/// Is this file in a zip no game file, but something beside it: a read-me, a
/// save, a picture, checksums? A .dat may be the game's own data, and with
/// `data` (see [keeps_its_data]) so may all but the read-me's.
fn beside_the_game(name: &str, data: bool) -> bool {
    if name.starts_with('.') || name.eq_ignore_ascii_case("readme.txt") || name.ends_with(".nfo") || name.ends_with(".txt") {
        return true;
    }
    let more = |x: &str| ["diz", "url", "sfv", "md5"].iter().any(|e| x.eq_ignore_ascii_case(e));
    !data && !scan::p8_png(name) && (scan::hidden(name, Roms::Md) || scan::ext(name).is_some_and(more))
}

/// Is this one of the systems whose zip holds a game's whole folder? One
/// file of it (GAME.EXE beside a GAME.CFG) must not stand for the zip.
fn keeps_its_data(path: &Path) -> bool {
    let parts: Vec<_> = path.iter().collect();
    parts.windows(2).any(|p| p[0] == "roms" && ["dos", "scummvm", "openbor"].iter().any(|s| p[1] == *s))
}

/// the one game file inside a zip, hashed; None when the zip holds
/// several files, is not readable, or uses a method this build lacks
fn zip_inner(path: &Path, limit: u64) -> Option<RomInfo> {
    let data = keeps_its_data(path);
    let mut ar = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let mut idx = None;
    for i in 0..ar.len() {
        let f = ar.by_index_raw(i).ok()?;
        if f.is_dir() {
            continue;
        }
        let n = f.name().ok()?.rsplit('/').next().unwrap_or("").to_string();
        if beside_the_game(&n, data) {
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

/// The first disc an .m3u lists, if it is there. Never a playlist: one made
/// with `dir /b` lists itself.
pub fn m3u_first(path: &Path) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(&fs::read(path).ok()?).into_owned();
    let dir = path.parent()?;
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| dir.join(l.replace('\\', "/")))
        .find(|p| ext_lower(p) != "m3u" && p.is_file())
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
    fn a_playlist_that_lists_itself() {
        let dir = std::env::temp_dir().join(format!("x7hash-m3u-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let m3u = dir.join("Grandia.m3u");
        fs::write(&m3u, "Grandia.m3u\r\nother.M3U\r\nGrandia_1.chd\r\nGrandia_2.chd\r\n").unwrap();
        fs::write(dir.join("other.M3U"), "Grandia.m3u\n").unwrap();
        // no disc there: the playlist itself is described
        assert_eq!(rom_info(&m3u, false, 1 << 30).unwrap().name, "Grandia.m3u");
        fs::write(dir.join("Grandia_1.chd"), "x").unwrap();
        assert_eq!(rom_info(&m3u, false, 1 << 30).unwrap().name, "Grandia_1.chd");
        let _ = fs::remove_dir_all(&dir);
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

    #[test]
    fn what_lies_beside_the_game() {
        let card = std::env::temp_dir().join(format!("x7hash-beside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&card);
        let named = |folder: &str, files: &[&str]| {
            let dir = card.join("roms").join(folder);
            fs::create_dir_all(&dir).unwrap();
            let zp = dir.join("The.zip");
            let mut w = zip::ZipWriter::new(File::create(&zp).unwrap());
            for f in files {
                w.start_file(*f, zip::write::SimpleFileOptions::default()).unwrap();
                w.write_all(f.as_bytes()).unwrap();
            }
            w.finish().unwrap();
            let i = rom_info(&zp, false, 1 << 30).unwrap();
            assert!(i.crc.is_some());
            i.name
        };
        for beside in ["INFO.TXT", "file_id.diz", "Super Metroid (USA).srm", "Cover.JPG", "More games.url", "x.SFV", "x.md5", "__MACOSX/._a"] {
            assert_eq!(named("snes", &["Super Metroid (USA).sfc", beside]), "Super Metroid (USA).sfc", "{beside}");
        }
        // two games, or a file that may belong to the game: the zip itself
        assert_eq!(named("snes", &["Super Metroid (USA).sfc", "F-Zero (USA).sfc"]), "The.zip");
        assert_eq!(named("snes", &["Super Metroid (USA).sfc", "music.dat"]), "The.zip");
        assert_eq!(named("snes", &["INFO.TXT"]), "The.zip");
        // a game with an extension that is a read-me's or a picture's elsewhere
        assert_eq!(named("megadrive", &["Sonic The Hedgehog (USA, Europe).md", "INFO.TXT"]), "Sonic The Hedgehog (USA, Europe).md");
        assert_eq!(named("pico8", &["celeste.p8.png"]), "celeste.p8.png");
        // a PC game is all of its files
        assert_eq!(named("dos", &["DOOM.EXE", "DEFAULT.CFG", "README.TXT"]), "The.zip");
        assert_eq!(named("scummvm", &["monkey.000", "SAVE.INI"]), "The.zip");
        assert_eq!(named("dos", &["DOOM.EXE", "README.TXT"]), "DOOM.EXE");
        let _ = fs::remove_dir_all(&card);
    }
}
