// SPDX-License-Identifier: GPL-3.0-or-later
//! The games of a system folder, found exactly the way the X7 Game frontend
//! finds them (x7-frontend games.c: hidden(), read_dir(), scan_top(),
//! analyze_folder(), display_name(), by_game()), so the keys the scraper
//! writes are the keys the console looks for:
//!
//! - a file in roms/<system>/ is a game unless it is hidden (a dot name or
//!   a save / text / picture extension), or a CD track (.bin, .img, ...)
//!   while the folder holds a CD sheet (.cue, .m3u, .gdi, .ccd);
//! - in roms/pico8 a name.p8.png is a game although it is a picture: a
//!   PICO-8 cart is a picture of a cartridge with the game in it. The
//!   console shows that picture on the cartridge, unless the game has a
//!   label file, which goes first;
//! - a sub-folder that holds one game (a file, or a CD sheet with the files
//!   it names) is that game;
//! - a sub-folder that holds more is a folder of games: each is a game of
//!   its own, and the folders in it are judged the same way. `media/` is
//!   never a game;
//! - the key (the label is media/x7/<key>.x7l) is the path of the file with
//!   its extension, or that of the game's own folder. The game such a
//!   folder was taken for before the console looked into them has the
//!   folder's name as a second key (legacy).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::gamelist;
use crate::label;
use crate::systems;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    /// the path of the file or of the game's folder in the system folder:
    /// the label key
    pub key: String,
    /// the startable file relative to the system folder ("a/b.cue")
    pub rel: String,
    /// the name the console shows: from gamelist.xml, else the file name
    pub name: String,
    /// the name taken from the file name alone
    pub file_name_title: String,
    pub size: u64,
    pub has_label: bool,
    /// the game is a folder: the key is not the file's path
    pub sub_folder: bool,
    /// the key it had when its folder was taken for one game: its name and
    /// its label may still be under it
    pub legacy: Option<String>,
    /// a PICO-8 cart stored as a picture: the console shows the file
    /// itself on the cartridge, so it needs no sticker
    pub own_picture: bool,
    /// the user picked its match by hand (notes::Picked)
    pub picked: bool,
    /// gamelist.xml has a name for it
    #[serde(skip)]
    pub named: bool,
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
    // (bytes: a folder "1.动作游戏" has an "extension" of longer letters)
    let x = x.as_bytes();
    x.len() >= 5 && x[..5].eq_ignore_ascii_case(b"state") && x[5..].iter().all(|b| b.is_ascii_digit())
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
    if name.starts_with('.') || name.get(..9).is_some_and(|n| n.eq_ignore_ascii_case("gamelist.")) {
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

/// sidecar(): never a game of its own in a sub-folder: what a CD image keeps
/// beside its tracks, the audio tracks, and the patches for the game of the
/// same name
fn sidecar(name: &str) -> bool {
    ["sbi", "sub", "wav", "mp3", "ogg", "raw", "ips", "bps", "ups", "xdelta"].iter().any(|e| ext_is(name, e))
}

struct Ent {
    name: String,
    dir: bool,
    /// a link: followed to know what it is, never into
    link: bool,
    size: u64,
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
        // (the listing gives the type and the size with the name: no file is
        // opened for them, but a link is followed)
        let Ok(kind) = de.file_type() else { continue };
        let link = kind.is_symlink();
        let Ok(md) = (if link { fs::metadata(de.path()) } else { de.metadata() }) else { continue };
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
        out.push(Ent { name, dir, link, size: md.len() });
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

/// The endings a game's folder may have like a file ("Doom.pc"). Any other
/// dot belongs to the name: "Dr. Mario (USA)".
const FOLDER_EXT: &[&str] = &[
    "m3u", "cue", "gdi", "ccd", "chd", "iso", "pbp", "bin", "img", "zip", "7z", "pc", "dos", "scummvm", "svm", "game",
];

/// where the ending of a game's folder begins, if it has one
pub fn folder_ext(name: &str) -> Option<usize> {
    name.rfind('.').filter(|&i| i > 0 && FOLDER_EXT.iter().any(|e| name[i + 1..].eq_ignore_ascii_case(e)))
}

/// The game's title in the name of its folder.
fn folder_title(name: &str) -> String {
    // (display_name() takes the last dot for an ending)
    display_name(&format!("{}.", &name[..folder_ext(name).unwrap_or(name.len())]))
}

// ------------------------------------------------------------ CD sheets

/// A sheet is read up to so many bytes and may name so many files, all the
/// sheets of a folder so many: more is no CD sheet, or damaged
const SHEET_MAX: usize = 65536;
const SHEET_REFS: usize = 512;
const FOLDER_REFS: usize = 4096;

/// ref_norm(): a name a sheet gives, as the path of the file below the
/// sheet's folder, in lower case. None: it names nothing there.
fn ref_norm(name: &[u8]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    for (i, part) in name.split(|c| matches!(c, b'/' | b'\\')).enumerate() {
        match part {
            b"" if i == 0 => return None, // starts at the root
            b".." => return None,
            b"" | b"." => {}
            _ => {
                if out.len() + part.len() + 2 > 256 {
                    return None;
                }
                if !out.is_empty() {
                    out.push(b'/');
                }
                out.extend(part.iter().map(u8::to_ascii_lowercase));
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// sheet_field(): the next field of a line, in quotes or bare
fn sheet_field<'a>(line: &mut &'a [u8]) -> Option<&'a [u8]> {
    let blank = |c: &u8| matches!(c, b' ' | b'\t');
    let mut s = &line[line.iter().take_while(|c| blank(c)).count()..];
    let quoted = *s.first()? == b'"';
    if quoted {
        s = &s[1..];
    }
    let n = s.iter().position(|c| if quoted { *c == b'"' } else { blank(c) }).unwrap_or(s.len());
    *line = &s[(n + 1).min(s.len())..];
    Some(&s[..n])
}

/// m3u_line(): the name on a line of a playlist
fn m3u_line(line: &[u8]) -> Option<&[u8]> {
    let blank = |c: &&u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
    let mut s = &line[..line.len() - line.iter().rev().take_while(blank).count()];
    s = s.strip_prefix(b"\xef\xbb\xbf").unwrap_or(s);
    s = &s[s.iter().take_while(|c| matches!(c, b' ' | b'\t')).count()..];
    if s.is_empty() || s[0] == b'#' {
        return None;
    }
    while let [b'.', b'/' | b'\\', rest @ ..] = s {
        s = rest;
    }
    (!s.is_empty()).then_some(s)
}

/// sheet_tracks(): the files the sheet `name` of the folder names, added to
/// `refs`: the FILE lines of a .cue, the fifth field of a .gdi's lines, the
/// lines of a .m3u, the .img and .sub of a .ccd's name. False: too big or
/// too many, none is added.
fn sheet_refs(dir: &Path, name: &str, refs: &mut Vec<Vec<u8>>) -> bool {
    if ext_is(name, "ccd") {
        let stem = &name[..name.len() - 4];
        refs.extend([".img", ".sub"].iter().filter_map(|e| ref_norm(format!("{stem}{e}").as_bytes())));
        return true;
    }
    let mut data = Vec::new();
    let Ok(f) = fs::File::open(dir.join(name)) else { return true };
    if f.take(1 << 20).read_to_end(&mut data).is_err() && data.is_empty() {
        return true;
    }
    let (from, mut seen, mut first) = (refs.len(), 0, true);
    let mut rest = &data[..];
    while !rest.is_empty() {
        // (the console reads a line in pieces of at most 1199 bytes, each
        // up to its first zero byte)
        let n = rest.iter().take(1199).position(|&c| c == b'\n').map_or(rest.len().min(1199), |i| i + 1);
        let line = rest[..n].split(|&c| c == 0).next().unwrap_or_default();
        rest = &rest[n..];
        seen += line.len();
        if seen > SHEET_MAX || refs.len() - from > SHEET_REFS {
            break;
        }
        let file = if ext_is(name, "m3u") {
            m3u_line(line)
        } else {
            let line = line.split(|c| matches!(c, b'\r' | b'\n')).next().unwrap_or_default();
            let mut line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
            let Some(word) = sheet_field(&mut line) else { continue };
            if ext_is(name, "cue") {
                if !word.eq_ignore_ascii_case(b"FILE") {
                    continue;
                }
                sheet_field(&mut line)
            } else if first {
                first = false; // the number of tracks
                continue;
            } else {
                (1..5).try_fold(word, |_, _| sheet_field(&mut line))
            }
        };
        refs.extend(file.and_then(ref_norm));
    }
    if seen > SHEET_MAX || refs.len() - from > SHEET_REFS {
        refs.truncate(from);
        return false;
    }
    true
}

/// the name without its extension, in lower case
fn stem(name: &str) -> String {
    name[..name.rfind('.').unwrap_or(name.len())].to_ascii_lowercase()
}

/// stems_cover(): a folder of nothing but CD sheets, tracks with their names
/// and what a CD keeps beside them needs no look into the sheets. Whether it
/// is one, and the tracks found on the way (they are no games either way).
fn stems_cover(ents: &[Ent]) -> (bool, Vec<bool>) {
    let mut hide = vec![false; ents.len()];
    if ents.iter().any(|e| e.dir) {
        return (false, hide);
    }
    let sheets: HashSet<String> = ents.iter().filter(|e| ext_is_image(&e.name)).map(|e| stem(&e.name)).collect();
    for (i, e) in ents.iter().enumerate() {
        if ext_is_image(&e.name) || sidecar(&e.name) {
            continue;
        }
        if !(ext_is(&e.name, "bin") || ext_is(&e.name, "img")) || !sheets.contains(&stem(&e.name)) {
            return (false, hide);
        }
        hide[i] = true;
    }
    (true, hide)
}

// -------------------------------------------------------------- the walk

/// A game that was found.
struct Found {
    key: String,
    rel: String,
    size: u64,
    legacy: Option<String>,
}

/// What a sub-folder is.
#[derive(PartialEq)]
enum Folder {
    /// there is no game in it
    Empty,
    /// it is one game
    Game,
    /// it holds games
    Category,
}

/// Games are looked for so many folders deep, so many of them two folders
/// deep and more; a key has so many bytes at most (games.h)
const MAX_DEPTH: usize = 4;
const NEST_MAX: usize = 8192;
const KEY_MAX: usize = 255;

struct Walk<'a> {
    base: &'a Path,
    md: Roms,
    games: Vec<Found>,
    /// those two folders deep and more
    nested: usize,
}

impl Walk<'_> {
    /// emit(): the file is a game. None: left out; Some(true): only when its
    /// folder is one game, its own key is too long.
    fn game(&mut self, rel: &str, e: &Ent, depth: usize) -> Option<bool> {
        let path = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
        let long = path.len() > KEY_MAX;
        if long && rel.is_empty() || depth >= 2 && self.nested >= NEST_MAX {
            return None;
        }
        self.nested += usize::from(depth >= 2);
        self.games.push(Found { key: path.clone(), rel: path, size: e.size, legacy: None });
        Some(long)
    }

    /// analyze_folder(): the sub-folder `rel`; its games are added. `named`:
    /// its files that a sheet above it names.
    fn folder(&mut self, rel: &str, depth: usize, link: bool, named: Vec<Vec<u8>>) -> Folder {
        let dir = self.base.join(rel);
        let (ents, cd) = read_dir(&dir, self.md);
        let (mark, nested) = (self.games.len(), self.nested);
        let mut refs = named;
        let mut hide = vec![false; ents.len()];
        // nobody can say what the folder is
        let mut unsure = false;
        let sheets = || ents.iter().filter(|e| !e.dir && ext_is_image(&e.name));
        let m3u = sheets().any(|e| ext_is(&e.name, "m3u"));
        if cd && (ents.len() > sheets().count() || m3u) {
            let mut covered = false;
            if !m3u {
                (covered, hide) = stems_cover(&ents);
            }
            if !covered {
                for e in sheets() {
                    unsure |= !sheet_refs(&dir, &e.name, &mut refs);
                    if refs.len() > FOLDER_REFS {
                        unsure = true;
                        break;
                    }
                }
            }
        }
        refs.sort();
        let mut files = 0;
        let mut long = 0;
        for (e, hide) in ents.iter().zip(hide) {
            if e.dir
                || hide
                || sidecar(&e.name)
                || refs.binary_search(&e.name.to_ascii_lowercase().into_bytes()).is_ok()
                || unsure && ext_is_track(&e.name)
            {
                continue;
            }
            if let Some(l) = self.game(rel, e, depth) {
                files += 1;
                long += usize::from(l);
            }
        }
        let mut dirs = 0;
        for e in ents.iter().filter(|e| e.dir && !link && depth < MAX_DEPTH) {
            let sub = format!("{rel}/{}", e.name);
            if sub.len() > KEY_MAX {
                continue;
            }
            let pre = format!("{}/", e.name.to_ascii_lowercase()).into_bytes();
            let named = refs.iter().filter_map(|r| r.strip_prefix(&pre[..])).map(<[u8]>::to_vec).collect();
            dirs += usize::from(self.folder(&sub, depth + 1, e.link, named) != Folder::Empty);
        }
        if files == 1 && dirs == 0 && !unsure {
            self.games[mark].key = rel.to_string();
            return Folder::Game;
        }
        if files + dirs == 0 {
            return Folder::Empty;
        }
        if link {
            // what is beyond a link may be anywhere: one game or nothing
            self.games.truncate(mark);
            self.nested = nested;
            return Folder::Empty;
        }
        if long > 0 {
            let mut i = 0;
            self.games.retain(|g| {
                i += 1;
                i <= mark || g.key.len() <= KEY_MAX
            });
            self.nested -= if depth >= 2 { long } else { 0 };
        }
        if depth == 1 {
            // mark_legacy(): the file that was started when the folder was
            // one game
            let start = START_PRI
                .iter()
                .find_map(|p| ents.iter().find(|e| !e.dir && ext_is(&e.name, p)))
                .or_else(|| ents.iter().find(|e| !e.dir && !(cd && ext_is_track(&e.name))));
            if let Some(e) = start {
                let start = format!("{rel}/{}", e.name);
                if let Some(g) = self.games[mark..].iter_mut().find(|g| g.rel == start) {
                    g.legacy = Some(rel.to_string());
                }
            }
        }
        Folder::Category
    }
}

/// The last part of a path: the file, or the game's folder.
pub fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The games of the system folder, in no order.
fn walk(sys_dir: &Path) -> Vec<Found> {
    let mut w = Walk { base: sys_dir, md: md_roms(sys_dir), games: Vec::new(), nested: 0 };
    let (ents, cd) = read_dir(sys_dir, w.md);
    for e in &ents {
        if e.dir {
            w.folder(&e.name, 1, e.link, Vec::new());
        } else if !(cd && ext_is_track(&e.name)) {
            w.game("", e, 0);
        }
    }
    // the Neo Geo's own programs, which its games need beside them: the
    // console lists that file too, but it is no game
    if matches!(sys_dir.file_name().and_then(|n| n.to_str()), Some("neogeo" | "mame" | "fbneo")) {
        w.games.retain(|g| !last_part(&g.rel).eq_ignore_ascii_case("neogeo.zip"));
    }
    w.games
}

/// The label files of a system, read as one listing: opening every one takes
/// long on a card with thousands of them.
struct Labels {
    dir: PathBuf,
    /// the size of a label made for this system
    size: u64,
    /// the sizes by the key, in lower case (the card does not tell them
    /// apart)
    found: HashMap<String, (String, u64)>,
}

impl Labels {
    fn read(sys_dir: &Path) -> Labels {
        fn list(dir: &Path, pre: &str, depth: usize, out: &mut HashMap<String, (String, u64)>) {
            for de in fs::read_dir(dir).into_iter().flatten().flatten() {
                let (Ok(name), Ok(kind)) = (de.file_name().into_string(), de.file_type()) else { continue };
                if kind.is_dir() {
                    if depth < MAX_DEPTH {
                        list(&de.path(), &format!("{pre}{name}/"), depth + 1, out);
                    }
                } else if let Some(key) = name.strip_suffix(".x7l") {
                    // (a link: its size is not the file's, so it is opened)
                    let size = if kind.is_file() { de.metadata().map_or(0, |m| m.len()) } else { 0 };
                    let key = format!("{pre}{key}");
                    out.insert(key.to_lowercase(), (key, size));
                }
            }
        }
        let mut found = HashMap::new();
        list(&sys_dir.join("media").join("x7"), "", 0, &mut found);
        let sys = sys_dir.file_name().and_then(|n| n.to_str()).and_then(systems::by_folder);
        let size = sys.map_or(0, |s| {
            let (w, h) = label::label_size(s.aspect());
            8 + 2 * u64::from(w) * u64::from(h)
        });
        Labels { dir: sys_dir.to_path_buf(), size, found }
    }

    fn has(&self, key: &str) -> bool {
        match self.found.get(&key.to_lowercase()) {
            None => false,
            Some((k, size)) => k == key && *size == self.size || label::valid_file(&label_path(&self.dir, key)),
        }
    }

    fn has_any(&self, key: &str, legacy: Option<&str>) -> bool {
        self.has(key) || legacy.is_some_and(|l| self.has(l))
    }
}

/// The games of roms/<folder> (sys_dir), with the gamelist names applied
/// and sorted like the console sorts them.
pub fn scan(sys_dir: &Path) -> Vec<Game> {
    let p8 = md_roms(sys_dir) == Roms::P8;
    let names = gamelist::read_names(sys_dir);
    let labels = Labels::read(sys_dir);
    let mut games: Vec<Game> = walk(sys_dir)
        .into_iter()
        .map(|g| {
            let sub_folder = g.key != g.rel;
            let title = if sub_folder { folder_title(last_part(&g.key)) } else { display_name(last_part(&g.key)) };
            let name = names.as_ref().and_then(|n| n.lookup(&g.key, &g.rel, g.legacy.as_deref()));
            Game {
                name: name.map_or_else(|| title.clone(), str::to_string),
                file_name_title: title,
                size: g.size,
                has_label: labels.has_any(&g.key, g.legacy.as_deref()),
                sub_folder,
                own_picture: p8 && p8_png(last_part(&g.rel)),
                picked: false,
                named: name.is_some(),
                legacy: g.legacy,
                key: g.key,
                rel: g.rel,
            }
        })
        .collect();
    games.sort_by(by_game);
    games
}

/// Only the number of games and of those with a picture on the cartridge
/// (a label file, or a PICO-8 cart that is its own); no gamelist: for the
/// Home page.
pub fn count(sys_dir: &Path) -> (usize, usize) {
    let p8 = md_roms(sys_dir) == Roms::P8;
    let games = walk(sys_dir);
    let labels = Labels::read(sys_dir);
    let with = games
        .iter()
        .filter(|g| p8 && p8_png(last_part(&g.rel)) || labels.has_any(&g.key, g.legacy.as_deref()))
        .count();
    (games.len(), with)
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
        assert!(hidden("gamelist.xml", Plain) && hidden("gamelist.xml.bak", Plain) && hidden("Gamelist.old", Plain));
        assert!(!hidden("gamelist", Plain) && !hidden("gamelis\u{e9}.zip", Plain));
        assert!(hidden(".DS_Store", Plain));
        assert!(!hidden("game.zip", Plain));
        assert!(!hidden("game.statex", Plain));
        // names whose "extension" is of longer letters, at every length
        for name in ["1.动作游戏", "Mr. ドリラー", "a.ééé", "a.stateé", "a.🎮🎮", "Ф.И.О"] {
            assert!(!hidden(name, Plain), "{name}");
        }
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
        fs::write(dir.join("Final Fantasy VII (USA)/FF7 (Disc 1).cue"), "FILE \"FF7 (Disc 1).bin\" BINARY\r\n").unwrap();
        fs::write(dir.join("Final Fantasy VII (USA)/FF7 (Disc 1).bin"), "x").unwrap();
        fs::write(dir.join("Final Fantasy VII (USA)/FF7.m3u"), "FF7 (Disc 1).cue\r\n").unwrap();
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

    /// A system folder with these files ("a/b.cue=FILE x.bin BINARY": with
    /// that in it); its games: key, file, second key.
    fn games_of(sys: &str, files: &[&str]) -> Vec<(String, String, Option<String>)> {
        let n = std::thread::current().name().unwrap_or("").replace(':', "-");
        let roms = std::env::temp_dir().join(format!("x7walk-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&roms);
        for f in files {
            let (path, text) = f.split_once('=').unwrap_or((f, "x"));
            let path = roms.join(sys).join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let games = scan(&roms.join(sys));
        assert_eq!(count(&roms.join(sys)).0, games.len());
        let _ = fs::remove_dir_all(&roms);
        let mut v: Vec<_> = games.into_iter().map(|g| (g.key, g.rel, g.legacy)).collect();
        v.sort();
        v
    }

    fn keys_of(sys: &str, files: &[&str]) -> Vec<String> {
        games_of(sys, files).into_iter().map(|g| g.0).collect()
    }

    #[test]
    fn folders_of_games() {
        // a folder with two games holds games; the one the folder stood for
        // before keeps the folder's name as well
        let g = |k: &str, r: &str, l: Option<&str>| (k.to_string(), r.to_string(), l.map(str::to_string));
        assert_eq!(
            games_of("snes", &["Sport/A.sfc", "Sport/B.sfc", "Sport/notes.txt", "C.sfc"]),
            [g("C.sfc", "C.sfc", None), g("Sport/A.sfc", "Sport/A.sfc", Some("Sport")), g("Sport/B.sfc", "Sport/B.sfc", None)]
        );
        // folders in it are judged the same way, four deep
        assert_eq!(
            keys_of("snes", &["A/1.sfc", "A/B/2.sfc", "A/B/C/3.sfc", "A/B/C/D/4.sfc", "A/B/C/D/5.sfc", "A/B/C/D/E/6.sfc"]),
            ["A/1.sfc", "A/B/2.sfc", "A/B/C/3.sfc", "A/B/C/D/4.sfc", "A/B/C/D/5.sfc"]
        );
        // a folder with one game in a folder is that game
        assert_eq!(
            games_of("psx", &["RPG/FF7 (USA)/ff7.cue=FILE \"ff7.bin\" BINARY", "RPG/FF7 (USA)/ff7.bin", "RPG/x.chd"]),
            [g("RPG/FF7 (USA)", "RPG/FF7 (USA)/ff7.cue", None), g("RPG/x.chd", "RPG/x.chd", Some("RPG"))]
        );
        // a patch or a save beside a game is no game
        assert_eq!(keys_of("snes", &["Hack/Game.sfc", "Hack/Game.ips", "Hack/Game.srm"]), ["Hack"]);
        // pictures alone are nothing, media/ never
        assert!(keys_of("snes", &["Pics/a.png", "media/x7/a.sfc", "X/media/b.sfc"]).is_empty());
    }

    #[test]
    fn what_a_sheet_names_is_no_game() {
        // a playlist and its discs, also in a folder of their own
        assert_eq!(keys_of("psx", &["G/g.m3u=d1.chd\r\n# no\r\n./d2.chd\r\n", "G/d1.chd", "G/d2.chd"]), ["G"]);
        assert_eq!(keys_of("psx", &["G/g.m3u=Discs\\D1.CHD\nDiscs/d2.chd", "G/Discs/d1.chd", "G/Discs/d2.chd"]), ["G"]);
        // one it does not name is a game of its own
        assert_eq!(keys_of("psx", &["G/g.m3u=d1.chd", "G/d1.chd", "G/d3.chd"]), ["G/d3.chd", "G/g.m3u"]);
        // tracks with other names than their sheet
        assert_eq!(keys_of("psx", &["G/g.cue=\u{feff}FILE \"Track 01.bin\" BINARY\nfile t2.bin BINARY", "G/Track 01.bin", "G/t2.bin", "G/t2.sbi"]), ["G"]);
        assert_eq!(keys_of("psx", &["G/g.cue=FILE \"a.bin\" BINARY", "G/a.bin", "G/b.bin"]), ["G/b.bin", "G/g.cue"]);
        assert_eq!(keys_of("dreamcast", &["G/g.gdi=2\n1 0 4 2352 track01.bin 0\n2 9 0 2352 \"track 02.raw\" 0", "G/track01.bin", "G/track 02.raw"]), ["G"]);
        assert_eq!(keys_of("psx", &["G/g.ccd", "G/g.img", "G/g.sub", "G/h.cue", "G/h.bin"]), ["G/g.ccd", "G/h.cue"]);
        // nothing outside its folder
        assert_eq!(keys_of("psx", &["G/g.m3u=../x.chd\n/x.chd", "x.chd"]), ["G", "x.chd"]);
        // too much for a sheet: its folder is no single game
        let big = format!("G/g.cue={}", "REM x\n".repeat(20000));
        assert_eq!(keys_of("psx", &[&big, "G/other.bin"]), ["G/g.cue"]);
        let many = format!("G/g.m3u={}", "a.chd\n".repeat(600));
        assert_eq!(keys_of("psx", &[&many, "G/a.chd"]), ["G/a.chd", "G/g.m3u"]);
    }

    #[test]
    fn neo_geo_bios_is_no_game() {
        assert_eq!(keys_of("neogeo", &["NEOGEO.zip", "mslug.zip"]), ["mslug.zip"]);
        assert_eq!(keys_of("fbneo", &["neogeo.zip", "sf2.zip"]), ["sf2.zip"]);
        assert_eq!(keys_of("nes", &["neogeo.zip"]), ["neogeo.zip"]);
    }

    #[test]
    fn folder_names() {
        for (name, title) in [
            ("Dr. Mario (USA)", "Dr. Mario"),
            ("Super Mario Bros. 3 (Japan) [T-En]", "Super Mario Bros. 3"),
            ("Vol. 2", "Vol. 2"),
            ("Final Fantasy VII (USA).m3u", "Final Fantasy VII"),
            ("DOOM.PC", "DOOM"),
            ("Plain", "Plain"),
        ] {
            assert_eq!(folder_title(name), title);
        }
    }

    #[test]
    fn labels_in_folders() {
        let roms = std::env::temp_dir().join(format!("x7labels-{}", std::process::id()));
        let _ = fs::remove_dir_all(&roms);
        let dir = roms.join("snes");
        fs::create_dir_all(dir.join("Sport/Tennis (USA)")).unwrap();
        for f in ["Sport/A.sfc", "Sport/B.sfc", "Sport/C.sfc", "Sport/Tennis (USA)/t.sfc", "top.sfc", "bad.sfc"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        let (w, h) = label::label_size(systems::by_folder("snes").unwrap().aspect());
        let good = label::encode(w, h, &vec![0; (w * h) as usize]);
        let small = label::encode(8, 8, &[0; 64]);
        let put = |key: &str, data: &[u8]| {
            let p = label_path(&dir, key);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, data).unwrap();
        };
        put("Sport", &good); // the old label of the folder: A's
        put("Sport/b.SFC", &good); // the card takes it for B's
        put("Sport/Tennis (USA)", &small); // another size: a label too
        put("bad.sfc", b"no label at all");
        let with: Vec<_> = scan(&dir).into_iter().filter(|g| g.has_label).map(|g| g.key).collect();
        let want: &[&str] = if dir.join("SPORT").exists() {
            &["Sport/A.sfc", "Sport/B.sfc", "Sport/Tennis (USA)"]
        } else {
            &["Sport/A.sfc", "Sport/Tennis (USA)"]
        };
        assert_eq!(with, want);
        assert_eq!(count(&dir), (6, want.len()));
        let _ = fs::remove_dir_all(&roms);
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
