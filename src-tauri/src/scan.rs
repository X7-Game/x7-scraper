// SPDX-License-Identifier: GPL-3.0-or-later
//! The games of a system folder, found exactly the way the X7 Game frontend
//! finds them (x7-frontend games.c: hidden(), read_dir(), scan_games(),
//! display_name(), by_game()), so the keys the scraper writes are the keys
//! the console looks for:
//!
//! - a file in roms/<system>/ is a game unless it is hidden (a dot name or
//!   a save / text / picture extension), or a CD track (.bin, .img, ...)
//!   while the folder holds a CD sheet (.cue, .m3u, .gdi, .ccd);
//! - in roms/pico8 a name.p8.png is a game although it is a picture: a
//!   PICO-8 cart is a picture of a cartridge with the game in it. The
//!   console shows that picture on the cartridge, unless the game has a
//!   label file, which goes first;
//! - a sub-folder is one game; it starts its .m3u, .cue, .chd, .pbp or .iso,
//!   else its first file that is not a track; `media/` is never a game;
//! - the key (the label is media/x7/<key>.x7l) is the file name with its
//!   extension, or the sub-folder's name.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::gamelist;
use crate::label;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    /// the entry name in the system folder: the label key
    pub key: String,
    /// the startable file relative to the system folder ("a/b.cue")
    pub rel: String,
    /// the name the console shows: from gamelist.xml, else the file name
    pub name: String,
    /// the name taken from the file name alone
    pub file_name_title: String,
    pub size: u64,
    pub has_label: bool,
    pub sub_folder: bool,
    /// a PICO-8 cart stored as a picture: the console shows the file
    /// itself on the cartridge, so it needs no sticker
    pub own_picture: bool,
}

const HIDDEN_EXT: &[&str] = &[
    "txt", "nfo", "xml", "json", "jpg", "jpeg", "png", "gif", "bmp", "pdf", "htm", "html",
    "srm", "sav", "state", "cfg", "ini", "db", "lpl", "mcr", "mcd", "mc", "eep", "fla", "rtc",
    "auto", "sta", "state0", "state1", "state2", "state3", "state4", "state5", "state6", "state7",
    "state8", "state9",
];
const SAVE_EXT: &[&str] = &[
    "srm", "sav", "mcr", "mcd", "mc", "eep", "fla", "rtc", "auto", "sta",
];
const TRACK_EXT: &[&str] = &["bin", "img", "sub", "sbi", "wav", "mp3", "ogg", "raw"];
const START_PRI: &[&str] = &["m3u", "cue", "chd", "pbp", "iso"];

/// the extension after the last dot (the frontend uses strrchr: a name
/// with no dot has none; ".x" counts as hidden anyway)
pub fn ext(name: &str) -> Option<&str> {
    name.rfind('.').map(|i| &name[i + 1..])
}

fn ext_is(name: &str, e: &str) -> bool {
    ext(name).is_some_and(|x| x.eq_ignore_ascii_case(e))
}

fn save_like(name: &str) -> bool {
    let Some(x) = ext(name) else { return false };
    if SAVE_EXT.iter().any(|s| x.eq_ignore_ascii_case(s)) {
        return true;
    }
    // .state, .state1, .state12 ...
    x.len() >= 5
        && x[..5].eq_ignore_ascii_case("state")
        && x[5..].bytes().all(|b| b.is_ascii_digit())
}

/// What a system folder lists that others hide (md_roms()).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Roms {
    /// nothing
    Plain,
    /// its .md files are roms (picodrive runs them; Sega Pico games are .md
    /// too); everywhere else .md is Markdown, a read-me and never a game
    Md,
    /// its .p8.png files are PICO-8 carts; everywhere else a .png is a
    /// picture
    P8,
}

/// md_roms()
fn md_roms(sys_dir: &Path) -> Roms {
    match sys_dir.file_name().and_then(|n| n.to_str()) {
        Some("megadrive" | "pico") => Roms::Md,
        Some("pico8") => Roms::P8,
        _ => Roms::Plain,
    }
}

/// p8_png(): a PICO-8 cart stored as a picture, name.p8.png
pub fn p8_png(name: &str) -> bool {
    const END: &str = ".p8.png";
    name.len() > END.len()
        && name.is_char_boundary(name.len() - END.len())
        && name[name.len() - END.len()..].eq_ignore_ascii_case(END)
}

/// hidden(); md: what the folder lists that others hide (md_roms())
pub fn hidden(name: &str, md: Roms) -> bool {
    if name.starts_with('.') {
        return true;
    }
    let Some(x) = ext(name) else { return false };
    if md == Roms::P8 && p8_png(name) {
        return false;
    }
    if HIDDEN_EXT.iter().any(|s| x.eq_ignore_ascii_case(s)) {
        return true;
    }
    if md != Roms::Md && x.eq_ignore_ascii_case("md") {
        return true;
    }
    save_like(name)
}

fn ext_is_image(name: &str) -> bool {
    ["cue", "m3u", "gdi", "ccd"].iter().any(|e| ext_is(name, e))
}

fn ext_is_track(name: &str) -> bool {
    TRACK_EXT.iter().any(|e| ext_is(name, e))
}

struct Ent {
    name: String,
    dir: bool,
}

/// strcasecmp on ASCII: the bytes compared with A-Z folded to a-z
fn casecmp(a: &str, b: &str) -> Ordering {
    let fa = a.bytes().map(|c| c.to_ascii_lowercase());
    let fb = b.bytes().map(|c| c.to_ascii_lowercase());
    fa.cmp(fb)
}

/// read_dir(): the entries the frontend would list, sorted by name; md:
/// what the system folder lists that others hide (hidden()); the bool: a CD
/// sheet is present
fn read_dir(path: &Path, md: Roms) -> (Vec<Ent>, bool) {
    let mut out = Vec::new();
    let mut cd = false;
    let Ok(rd) = fs::read_dir(path) else {
        return (out, cd);
    };
    for de in rd.flatten() {
        let Ok(name) = de.file_name().into_string() else {
            continue; // not UTF-8: the console could not show it either
        };
        if hidden(&name, md) {
            continue;
        }
        // follows links like stat()
        let Ok(md) = fs::metadata(de.path()) else { continue };
        let dir = if md.is_dir() {
            true
        } else if md.is_file() {
            false
        } else {
            continue;
        };
        if dir && name == "media" {
            continue;
        }
        if name.len() >= 256 {
            continue;
        }
        if !dir && ext_is_image(&name) {
            cd = true;
        }
        out.push(Ent { name, dir });
    }
    out.sort_by(|a, b| casecmp(&a.name, &b.name));
    (out, cd)
}

/// display_name(): the file name without its extension (both of a PICO-8
/// cart picture: celeste.p8.png), then without trailing (...) / [...]
/// groups and spaces
pub fn display_name(file: &str) -> String {
    let mut buf: &str = file;
    if p8_png(buf) {
        buf = &buf[..buf.len() - 7];
    } else if let Some(dot) = buf.rfind('.') {
        if dot != 0 {
            buf = &buf[..dot];
        }
    }
    let mut s = buf.to_string();
    loop {
        let mut changed = false;
        while s.ends_with(' ') {
            s.pop();
            changed = true;
        }
        if s.ends_with(')') {
            let bytes = s.as_bytes();
            let mut depth = 0i32;
            let mut open = None;
            for i in (0..bytes.len()).rev() {
                if bytes[i] == b')' {
                    depth += 1;
                } else if bytes[i] == b'(' {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(i);
                        break;
                    }
                }
            }
            if let Some(i) = open {
                s.truncate(i);
                changed = true;
            }
        } else if s.ends_with(']') {
            if let Some(i) = s.rfind('[') {
                s.truncate(i);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    s
}

/// by_game(): names not starting with an ASCII letter first, then
/// case-insensitive, then the file
fn by_game(a: &Game, b: &Game) -> Ordering {
    let la = a.name.bytes().next().is_some_and(|c| c.is_ascii_alphabetic());
    let lb = b.name.bytes().next().is_some_and(|c| c.is_ascii_alphabetic());
    if la != lb {
        return if la { Ordering::Greater } else { Ordering::Less };
    }
    casecmp(&a.name, &b.name).then_with(|| a.rel.cmp(&b.rel))
}

pub fn label_path(sys_dir: &Path, key: &str) -> PathBuf {
    sys_dir.join("media").join("x7").join(format!("{key}.x7l"))
}

/// The games of roms/<folder> (sys_dir), with the gamelist names applied
/// and sorted like the console sorts them.
pub fn scan(sys_dir: &Path) -> Vec<Game> {
    let md = md_roms(sys_dir);
    let (ents, cd) = read_dir(sys_dir, md);
    let mut games = Vec::new();
    for e in &ents {
        if e.dir {
            let sub = sys_dir.join(&e.name);
            let (inner, icd) = read_dir(&sub, md);
            let mut start: Option<&Ent> = None;
            for p in START_PRI {
                start = inner.iter().find(|i| !i.dir && ext_is(&i.name, p));
                if start.is_some() {
                    break;
                }
            }
            if start.is_none() {
                start = inner
                    .iter()
                    .find(|i| !i.dir && !(icd && ext_is_track(&i.name)));
            }
            if let Some(st) = start {
                let size = fs::metadata(sub.join(&st.name)).map(|m| m.len()).unwrap_or(0);
                let title = display_name(&e.name);
                games.push(Game {
                    key: e.name.clone(),
                    rel: format!("{}/{}", e.name, st.name),
                    name: title.clone(),
                    file_name_title: title,
                    size,
                    has_label: false,
                    sub_folder: true,
                    own_picture: false,
                });
            }
            continue;
        }
        if cd && ext_is_track(&e.name) {
            continue;
        }
        let size = fs::metadata(sys_dir.join(&e.name)).map(|m| m.len()).unwrap_or(0);
        let title = display_name(&e.name);
        games.push(Game {
            key: e.name.clone(),
            rel: e.name.clone(),
            name: title.clone(),
            file_name_title: title,
            size,
            has_label: false,
            sub_folder: false,
            own_picture: md == Roms::P8 && p8_png(&e.name),
        });
    }
    if let Some(names) = gamelist::read_names(sys_dir) {
        for g in &mut games {
            if let Some(n) = names.lookup(&g.key, &g.rel) {
                g.name = n;
            }
        }
    }
    for g in &mut games {
        g.has_label = label::valid_file(&label_path(sys_dir, &g.key));
    }
    games.sort_by(by_game);
    games
}

/// Only the number of games and of those with a picture on the cartridge
/// (a label file, or a PICO-8 cart that is its own); no gamelist: for the
/// Home page.
pub fn count(sys_dir: &Path) -> (usize, usize) {
    let p8 = md_roms(sys_dir) == Roms::P8;
    let games = scan_keys(sys_dir);
    let labels = games
        .iter()
        .filter(|k| (p8 && p8_png(k) && sys_dir.join(k).is_file()) || label::valid_file(&label_path(sys_dir, k)))
        .count();
    (games.len(), labels)
}

fn scan_keys(sys_dir: &Path) -> Vec<String> {
    let md = md_roms(sys_dir);
    let (ents, cd) = read_dir(sys_dir, md);
    let mut keys = Vec::new();
    for e in &ents {
        if e.dir {
            let (inner, icd) = read_dir(&sys_dir.join(&e.name), md);
            if inner
                .iter()
                .any(|i| !i.dir && (START_PRI.iter().any(|p| ext_is(&i.name, p)) || !(icd && ext_is_track(&i.name))))
            {
                keys.push(e.name.clone());
            }
            continue;
        }
        if cd && ext_is_track(&e.name) {
            continue;
        }
        keys.push(e.name.clone());
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_like_the_console() {
        assert_eq!(display_name("Tetris (USA) [!].gb"), "Tetris");
        assert_eq!(display_name("Sonic (USA, Europe) (Rev 1).md"), "Sonic");
        assert_eq!(display_name("Game (a (b)).sfc"), "Game");
        assert_eq!(display_name(".hidden"), ".hidden");
        assert_eq!(display_name("Final Fantasy VII (Disc 1)"), "Final Fantasy VII");
        // a PICO-8 cart picture: both extensions go
        assert_eq!(display_name("celeste.p8.png"), "celeste");
        assert_eq!(display_name("Celeste (v1.1).P8.PNG"), "Celeste");
        assert_eq!(display_name("celeste.p8"), "celeste");
        assert_eq!(display_name(".p8.png"), ".p8");
    }

    #[test]
    fn hidden_files() {
        use Roms::*;
        assert!(hidden("save.srm", Plain));
        assert!(hidden("x.state12", Plain));
        assert!(hidden("gamelist.xml", Plain));
        assert!(hidden(".DS_Store", Plain));
        assert!(!hidden("game.zip", Plain));
        assert!(!hidden("game.statex", Plain));
        // .md: Mega Drive roms in roms/megadrive, a read-me elsewhere
        assert!(hidden("README.md", Plain));
        assert!(!hidden("Sonic (USA, Europe).md", Md));
        assert!(hidden("Sonic.srm", Md));
        // .p8.png: a PICO-8 cart in roms/pico8, a picture elsewhere
        assert!(hidden("celeste.p8.png", Plain) && hidden("celeste.p8.png", Md));
        assert!(!hidden("celeste.p8.png", P8) && !hidden("Celeste.P8.PNG", P8));
        assert!(hidden("boxart.png", P8) && hidden(".p8.png", P8) && hidden("README.md", P8));
        assert!(!hidden("celeste.p8", P8) && !hidden("celeste.p8", Plain));
        assert!(p8_png("a.p8.png") && !p8_png(".p8.png") && !p8_png("a.png") && !p8_png("é.p8.pn"));
    }

    #[test]
    fn scan_folder() {
        let dir = std::env::temp_dir().join(format!("x7scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Final Fantasy VII (USA)")).unwrap();
        fs::create_dir_all(dir.join("media/x7")).unwrap();
        fs::write(dir.join("Final Fantasy VII (USA)/FF7 (Disc 1).cue"), "x").unwrap();
        fs::write(dir.join("Final Fantasy VII (USA)/FF7 (Disc 1).bin"), "x").unwrap();
        fs::write(dir.join("Final Fantasy VII (USA)/FF7.m3u"), "x").unwrap();
        fs::write(dir.join("Crash (USA).cue"), "x").unwrap();
        fs::write(dir.join("Crash (USA).bin"), "x").unwrap();
        fs::write(dir.join("1942.zip"), "x").unwrap();
        fs::write(dir.join("crash.srm"), "x").unwrap();
        let g = scan(&dir);
        let keys: Vec<_> = g.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, ["1942.zip", "Crash (USA).cue", "Final Fantasy VII (USA)"]);
        assert_eq!(g[2].rel, "Final Fantasy VII (USA)/FF7.m3u");
        assert_eq!(count(&dir).0, 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn p8_carts_only_in_pico8() {
        let roms = std::env::temp_dir().join(format!("x7p8-{}", std::process::id()));
        let _ = fs::remove_dir_all(&roms);
        for sys in ["pico8", "nes"] {
            fs::create_dir_all(roms.join(sys).join("media/x7")).unwrap();
            fs::write(roms.join(sys).join("celeste.p8.png"), "x").unwrap();
            fs::write(roms.join(sys).join("Jelpi (demo).p8"), "x").unwrap();
            fs::write(roms.join(sys).join("cover.png"), "x").unwrap();
        }
        let g = scan(&roms.join("pico8"));
        let keys: Vec<_> = g.iter().map(|g| (g.key.as_str(), g.name.as_str(), g.own_picture)).collect();
        assert_eq!(keys, [("celeste.p8.png", "celeste", true), ("Jelpi (demo).p8", "Jelpi", false)]);
        // the cart that is its own picture counts as one with a picture
        assert_eq!(count(&roms.join("pico8")), (2, 1));
        let g = scan(&roms.join("nes"));
        assert_eq!(g.iter().map(|g| (g.key.as_str(), g.own_picture)).collect::<Vec<_>>(), [("Jelpi (demo).p8", false)]);
        assert_eq!(count(&roms.join("nes")), (1, 0));
        let _ = fs::remove_dir_all(&roms);
    }

    #[test]
    fn md_roms_only_in_megadrive() {
        let roms = std::env::temp_dir().join(format!("x7md-{}", std::process::id()));
        let _ = fs::remove_dir_all(&roms);
        for sys in ["megadrive", "pico", "snes"] {
            fs::create_dir_all(roms.join(sys).join("Pack (USA)")).unwrap();
            fs::write(roms.join(sys).join("Sonic (USA, Europe).md"), "x").unwrap();
            fs::write(roms.join(sys).join("Pack (USA)/Pack (USA).md"), "x").unwrap();
        }
        let keys = |sys: &str| scan(&roms.join(sys)).into_iter().map(|g| g.key).collect::<Vec<_>>();
        assert_eq!(keys("megadrive"), ["Pack (USA)", "Sonic (USA, Europe).md"]);
        assert_eq!(keys("pico"), ["Pack (USA)", "Sonic (USA, Europe).md"]);
        assert!(keys("snes").is_empty());
        assert_eq!(count(&roms.join("megadrive")).0, 2);
        assert_eq!(count(&roms.join("snes")).0, 0);
        let _ = fs::remove_dir_all(&roms);
    }
}
