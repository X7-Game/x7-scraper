// SPDX-License-Identifier: GPL-3.0-or-later
//! roms/<system>/gamelist.xml: reading the names the console shows, and
//! merging scraped games into it.
//!
//! The X7 Game frontend matches an entry by its <path> (relative to the
//! system folder, a leading "./" dropped): the file the scan chose first,
//! then the game's folder, then the lowest path inside that folder, then
//! the folder whose one game it was before (scan::Game::legacy). It writes
//! new entries as <path>./<key></path>, the key being the path of the
//! file or of the game's folder. The scraper does the same, so a rename on
//! the console edits the element the scraper wrote.
//!
//! Like the console, the scraper changes the file in place: only the texts
//! of the scraped games are touched, and everything else stays as it was to
//! the byte, whatever it is. A list with a mistake in it is read and changed
//! like any other (xml.rs); only one that lost its end is mended first.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::xml;

/// What a scrape learned about one game.
#[derive(Debug, Clone, Default)]
pub struct GameMeta {
    pub key: String,
    pub rel: String,
    /// the game's second key, if any (scan::Game)
    pub legacy: Option<String>,
    /// the user picked the match: what the list says of another game goes
    pub picked: bool,
    pub ss_id: Option<String>,
    pub name: Option<String>,
    pub desc: Option<String>,
    pub rating: Option<String>,
    pub releasedate: Option<String>,
    pub developer: Option<String>,
    pub publisher: Option<String>,
    pub genre: Option<String>,
    pub players: Option<String>,
}

impl GameMeta {
    /// the details, by the name of their element
    fn details(&self) -> [(&'static str, &Option<String>); 7] {
        [
            ("desc", &self.desc),
            ("rating", &self.rating),
            ("releasedate", &self.releasedate),
            ("developer", &self.developer),
            ("publisher", &self.publisher),
            ("genre", &self.genre),
            ("players", &self.players),
        ]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WriteOptions {
    /// replace names that are already in the file
    pub replace_names: bool,
    /// write the details (desc, date, ...) besides the name
    pub metadata: bool,
}

/// What the user should know about the list that was there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Note {
    /// it was damaged: what could be read of it was kept
    Mended,
    /// it was no game list: a new one was written
    Replaced,
    /// no copy of it could be made
    NoCopy,
}

/// The console does not read a bigger list.
const MAX_SIZE: usize = 16 << 20;

const EMPTY: &str = "<?xml version=\"1.0\"?>\n<gameList>\n</gameList>\n";

/// collapse whitespace runs like the frontend's gl_squeeze()
pub fn squeeze(s: &str) -> String {
    s.split(|c: char| (c as u32) <= 0x20)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A <game> or <folder> of the list.
struct Entry {
    /// "game" or "folder"
    tag: &'static str,
    /// the '<' of its opening tag, and the place after the '>'
    open: usize,
    body: usize,
    /// where it ends at the latest: at the next one (they do not nest)
    lim: usize,
    /// its path, without a leading "./"
    path: Option<String>,
    /// its name, None when it has no text at all: the console passes over
    /// an entry that has no path or no name
    name: Option<String>,
}

struct List {
    raw: Vec<u8>,
    /// the same without its comments: to look for tags in
    scan: Vec<u8>,
    /// where reading ends
    end: usize,
    /// in the order of the file
    entries: Vec<Entry>,
    /// those with a path, by path; of one path the first in the file first
    by_path: Vec<usize>,
}

/// The line break and the indentation before the tag at `p`; empty when it
/// is not the first on its line.
fn indent(s: &[u8], p: usize) -> &[u8] {
    let blank = s[..p].iter().rev().take_while(|c| matches!(c, b' ' | b'\t')).count();
    match s[..p - blank] {
        [.., b'\r', b'\n'] => &s[p - blank - 2..p],
        [.., b'\n'] => &s[p - blank - 1..p],
        _ => &[],
    }
}

/// The file as UTF-8. Some editors save it in two-byte letters, which the
/// console cannot read.
fn utf8(b: &[u8]) -> Cow<'_, [u8]> {
    // (the console takes a file that begins with a zero byte for an empty one)
    let b = &b[b.iter().take_while(|&&c| c == 0).count()..];
    let wide = |of: fn([u8; 2]) -> u16| {
        let units = b[2..].chunks_exact(2).map(|c| of([c[0], c[1]]));
        char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect::<String>()
    };
    let mut s = match b {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => return Cow::Borrowed(b),
    };
    if let Some(gt) = s.starts_with("<?xml").then(|| s.find('>')).flatten() {
        if let Some((a, z)) = xml::attr(s.as_bytes(), 0, gt, "encoding") {
            s.replace_range(a..z, "UTF-8");
        }
    }
    Cow::Owned(s.into_bytes())
}

impl List {
    fn read(raw: Vec<u8>) -> List {
        let (scan, end) = xml::blank_comments(&raw);
        let next = |p| xml::find_open(&scan, p, end, &["game", "folder"]);
        let mut entries: Vec<Entry> = Vec::new();
        let mut at = next(0);
        while let Some(open) = at {
            let Some(gt) = xml::tag_end(&scan, open + 1, end) else {
                at = next(open + 1);
                continue;
            };
            let body = gt + 1;
            at = next(body);
            let lim = at.unwrap_or(end);
            let text = |tag| {
                let (a, z) = xml::child(&scan, body, lim, tag)?.text;
                // (for the console a zero byte ends it)
                let z = scan[a..z].iter().position(|&c| c == 0).map_or(z, |i| a + i);
                (a < z).then(|| xml::decode(&scan[a..z]))
            };
            entries.push(Entry {
                tag: if scan[open + 1] == b'g' { "game" } else { "folder" },
                open,
                body,
                lim,
                path: text("path").map(|p| {
                    let p = p.trim_matches([' ', '\t', '\r', '\n']);
                    p.strip_prefix("./").unwrap_or(p).to_string()
                }),
                // (the console takes the blanks after <name/> for its text)
                name: text("name").map(|n| squeeze(&n)).or_else(|| {
                    let c = xml::child(&scan, body, lim, "name")?;
                    (scan[c.text.0 - 2] == b'/' && c.end < lim && scan[c.end] != b'<').then(String::new)
                }),
            });
        }
        let mut by_path: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].path.is_some()).collect();
        by_path.sort_by(|&a, &b| entries[a].path.cmp(&entries[b].path));
        List { raw, scan, end, entries, by_path }
    }

    /// The entries of that path, or of the paths that start with it, that
    /// the console reads (all: also the ones it passes over). The first.
    fn first(&self, path: &str, inside: bool, all: bool) -> Option<&Entry> {
        let from = self.by_path.partition_point(|&i| self.entries[i].path.as_deref() < Some(path));
        self.by_path[from..]
            .iter()
            .map(|&i| &self.entries[i])
            .take_while(|e| e.path.as_deref().is_some_and(|p| if inside { p.starts_with(path) } else { p == path }))
            .find(|e| all || e.name.is_some())
    }

    /// The entry whose name the console shows for the game (gl_hit_for(),
    /// gl_hit_legacy()).
    fn shown(&self, key: &str, rel: &str, legacy: Option<&str>) -> Option<&Entry> {
        let named = |path| self.first(path, false, false).filter(|e| e.name.as_ref().is_some_and(|n| !n.is_empty()));
        let mut hit = named(rel);
        if hit.is_none() && key != rel {
            hit = named(key).or_else(|| self.first(&format!("{key}/"), true, false));
        }
        hit.or_else(|| named(legacy?))
    }

    /// The entry to write the game's name and details into: the one that is
    /// shown, else the one that will be once it has a name
    /// (gl_find_shown()).
    fn target(&self, m: &GameMeta) -> Option<&Entry> {
        let (key, rel) = (&*m.key, &*m.rel);
        let own = self.first(rel, false, true);
        // (a <folder> tells of the folder, not of the game it was taken for;
        // and a game with an entry of its own needs no other)
        let shown = self
            .shown(key, rel, m.legacy.as_deref())
            .filter(|e| e.name.as_ref().is_some_and(|n| !n.is_empty()) && !(is_legacy(e, m) && (e.tag == "folder" || own.is_some())));
        if shown.is_some() || key == rel {
            return shown.or(own);
        }
        own
            .or_else(|| self.first(key, false, true))
            .or_else(|| self.first(&format!("{key}/"), true, true))
    }

    /// the '<' of </gameList>
    fn close(&self) -> Option<usize> {
        xml::find_close(&self.scan, 0, self.end, "gameList").map(|c| c.0)
    }

    /// An empty list may be written <gameList/>.
    fn is_empty_root(&self) -> bool {
        self.entries.is_empty()
            && xml::child(&self.scan, 0, self.end, "gameList").is_some_and(|c| c.closed)
    }

    /// A list without its end (the card was pulled out while it was written)
    /// or without its root, as a whole one: all that is complete in it.
    /// None: there is no game in it.
    fn mended(&self) -> Option<Vec<u8>> {
        let first = self.entries.first()?.open;
        let last = self.entries.last()?;
        let mut out = if xml::find_open(&self.scan, 0, first, &["gameList"]).is_some() {
            self.raw[..first].to_vec()
        } else {
            b"<?xml version=\"1.0\"?>\n<gameList>\n\t".to_vec()
        };
        if let Some((_, to)) = xml::find_close(&self.scan, last.body, self.end, last.tag) {
            out.extend_from_slice(&self.raw[first..to]);
        } else {
            // the last game was cut off: up to its last whole element
            let whole = (last.body..self.end)
                .rev()
                .filter(|&i| self.scan[i..self.end].starts_with(b"</"))
                .find_map(|i| xml::tag_end(&self.scan, i + 1, self.end));
            match whole {
                Some(gt) => {
                    out.extend_from_slice(&self.raw[first..=gt]);
                    out.extend_from_slice(format!("\n\t</{}>", last.tag).as_bytes());
                }
                None => out.extend_from_slice(self.raw[first..last.open].trim_ascii_end()),
            }
        }
        out.extend_from_slice(b"\n</gameList>\n");
        Some(out)
    }

    /// The list with the games in it.
    fn with(&self, metas: &[GameMeta], opts: WriteOptions, desc: bool) -> Vec<u8> {
        let mut edits = Edits::default();
        // (two games never have one entry; if they do, the later has it)
        let mut old: HashMap<usize, &GameMeta> = HashMap::new();
        let mut new: Vec<&GameMeta> = Vec::new();
        for m in metas {
            match self.target(m) {
                Some(e) => {
                    old.insert(e.open, m);
                }
                None => {
                    new.retain(|n| n.key != m.key);
                    new.push(m);
                }
            }
        }
        for e in &self.entries {
            if let Some(m) = old.get(&e.open) {
                self.change(e, m, opts, desc, &mut edits);
            }
        }
        if !new.is_empty() {
            self.add(&new, opts, desc, &mut edits);
        }
        edits.apply(&self.raw)
    }

    /// One more scrape of the game the entry is for.
    fn change(&self, e: &Entry, m: &GameMeta, opts: WriteOptions, desc: bool, edits: &mut Edits) {
        let attr = |name| xml::attr(&self.scan, e.open, e.body - 1, name);
        let mut other_game = false;
        if let Some(id) = &m.ss_id {
            other_game = attr("id").is_none_or(|(a, z)| &self.scan[a..z] != id.as_bytes());
            for (name, value) in [("id", id.as_str()), ("source", "ScreenScraper.fr")] {
                let value = attr_text(value);
                match attr(name) {
                    Some((a, z)) => edits.replace(a, z, value),
                    None => {
                        let at = e.open + 1 + e.tag.len();
                        edits.replace(at, at, format!(" {name}=\"{value}\""));
                    }
                }
            }
        }
        // the elements it does not have yet
        let mut add = String::new();
        // where the last of the ones it has ends
        let mut upto = 0;
        let Some(path) = xml::child(&self.scan, e.body, e.lim, "path") else { return };
        if is_legacy(e, m) {
            // its own from now on: another game may be the folder's first one day
            edits.replace(path.text.0, path.text.1, xml::escape(&format!("./{}", m.key)));
        }
        let ind = String::from_utf8_lossy(indent(&self.raw, path.open));
        let mut set = |tag: &str, text: &str| {
            let (new, end) = (xml::escape(text), format!("</{tag}>"));
            match xml::child(&self.scan, e.body, e.lim, tag) {
                Some(c) => {
                    upto = upto.max(c.end);
                    if self.scan[c.text.0 - 2] == b'/' {
                        // <desc/>
                        edits.replace(c.open, c.end, format!("<{tag}>{new}{end}"));
                    } else {
                        edits.replace(c.text.0, c.end, new + &end);
                    }
                }
                None => add += &format!("{ind}<{tag}>{new}{end}"),
            }
        };
        let has = e.name.as_ref().is_some_and(|n| !n.is_empty() && !is_file_name(n, m));
        if let Some(name) = m.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            if opts.replace_names || m.picked || !has {
                set("name", name);
            }
        }
        let mut gone = Vec::new();
        if opts.metadata {
            for (tag, text) in m.details() {
                match text.as_deref().map(str::trim) {
                    Some(t) if !t.is_empty() && (desc || tag != "desc") => set(tag, t),
                    _ if m.picked && other_game => gone.push(tag),
                    _ => {}
                }
            }
        }
        for tag in gone {
            if let Some(c) = xml::child(&self.scan, e.body, e.lim, tag) {
                upto = upto.max(c.end);
                edits.replace(c.open - indent(&self.raw, c.open).len(), c.end, String::new());
            }
        }
        // before its closing tag; one without gets it now
        let close = xml::find_close(&self.scan, e.body, e.lim, e.tag).map(|c| c.0);
        if close.is_none() {
            add += &format!("{}</{}>", String::from_utf8_lossy(indent(&self.raw, e.open)), e.tag);
        }
        if !add.is_empty() {
            let end = close.or(self.close().filter(|&c| c > e.body)).unwrap_or(e.lim).min(e.lim);
            let at = (e.body + self.raw[e.body..end].trim_ascii_end().len()).max(upto);
            edits.replace(at, at, add);
        }
    }

    /// The games the list does not have yet, at its end.
    fn add(&self, games: &[&GameMeta], opts: WriteOptions, desc: bool, edits: &mut Edits) {
        let Some(close) = self.close() else { return };
        let crlf = self.raw.iter().position(|&c| c == b'\n').is_some_and(|i| i > 0 && self.raw[i - 1] == b'\r');
        let nl = if crlf { "\r\n" } else { "\n" };
        // indented like the last game, when that is on lines of its own
        let like = |p: Option<usize>, or: &str| match p.map(|p| indent(&self.raw, p)) {
            Some(i) if !i.is_empty() => String::from_utf8_lossy(i).into_owned(),
            _ => format!("{nl}{or}"),
        };
        let last = self.entries.last();
        let game = like(last.map(|e| e.open), "\t");
        let child = like(last.and_then(|e| Some(xml::child(&self.scan, e.body, e.lim, "path")?.open)), "\t\t");
        let mut text = String::new();
        for m in games {
            text += &game;
            text += "<game";
            if let Some(id) = &m.ss_id {
                text += &format!(" id=\"{}\" source=\"ScreenScraper.fr\"", attr_text(id));
            }
            text += ">";
            let mut set = |tag: &str, v: &str| text += &format!("{child}<{tag}>{}</{tag}>", xml::escape(v));
            set("path", &format!("./{}", m.key));
            if let Some(n) = &m.name {
                set("name", n.trim());
            }
            for (tag, v) in m.details().iter().filter(|(t, _)| opts.metadata && (desc || *t != "desc")) {
                if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    set(tag, v);
                }
            }
            text += &format!("{game}</game>");
        }
        let before = indent(&self.raw, close).len();
        if before == 0 {
            text += nl;
        }
        edits.replace(close - before, close - before, text);
    }
}

fn attr_text(s: &str) -> String {
    xml::escape(s).replace('"', "&quot;")
}

/// The entry is under the folder whose one game it was.
fn is_legacy(e: &Entry, m: &GameMeta) -> bool {
    m.legacy.is_some() && e.path == m.legacy
}

/// The name is just the file's (or the game folder's) own: some programs
/// write that for a game they did not find. No name anybody chose.
fn is_file_name(name: &str, m: &GameMeta) -> bool {
    let last = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let stem = |f: &str| f.rfind('.').filter(|&i| i > 0).map_or(f, |i| &f[..i]).to_string();
    let (key, file) = (last(&m.key), last(&m.rel));
    let folder = m.legacy.clone().unwrap_or_default();
    [stem(&key), stem(&file), key, file, folder].iter().any(|f| squeeze(f) == name)
}

/// The changes to a file, by the place in it.
#[derive(Default)]
struct Edits(Vec<(usize, usize, String)>);

impl Edits {
    fn replace(&mut self, from: usize, to: usize, text: String) {
        self.0.push((from, to, text));
    }

    fn apply(mut self, raw: &[u8]) -> Vec<u8> {
        self.0.sort_by_key(|e| (e.0, e.1));
        let mut out = Vec::with_capacity(raw.len() + self.0.iter().map(|e| e.2.len()).sum::<usize>());
        let mut at = 0;
        for (from, to, text) in self.0 {
            // (an element inside another one that is replaced whole)
            if from < at {
                continue;
            }
            out.extend_from_slice(&raw[at..from]);
            out.extend_from_slice(text.as_bytes());
            at = to;
        }
        out.extend_from_slice(&raw[at..]);
        out
    }
}

/// The names the console shows for the games of a system.
pub struct Names(List);

impl Names {
    /// the name the console shows for the game, if the gamelist has one
    pub fn lookup(&self, key: &str, rel: &str, legacy: Option<&str>) -> Option<&str> {
        self.0.shown(key, rel, legacy)?.name.as_deref().filter(|n| !n.is_empty())
    }
}

pub fn read_names(sys_dir: &Path) -> Option<Names> {
    let bytes = fs::read(sys_dir.join("gamelist.xml")).ok()?;
    Some(Names(List::read(utf8(&bytes).into_owned())))
}

/// Write `data` to `path` through a hidden temporary file in the same
/// folder (a dot name: the console never lists it), so a pulled card
/// keeps either the old file or the new one.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.x7tmp"));
    let written = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()
    })();
    written.and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Keep a copy of the list as it is now, in
/// X7DATA/system/x7-scraper/backup/<folder>/ (never next to the games:
/// the console would list it as one). The first one ever and every damaged
/// one stay; of the others the newest five.
fn keep_copy(card: &Path, folder: &str, data: &[u8], damaged: bool) -> io::Result<()> {
    let dir = card.join("system").join("x7-scraper").join("backup").join(folder);
    fs::create_dir_all(&dir)?;
    let of_days = || {
        let mut v: Vec<PathBuf> = fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.retain(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let n = n.strip_prefix("gamelist-").and_then(|n| n.strip_suffix(".xml"));
            n.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        });
        v.sort();
        v
    };
    let original = dir.join("gamelist-original.xml");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if damaged {
        return write_atomic(&dir.join(format!("gamelist-damaged-{now}.xml")), data);
    }
    // (versions before 0.6 kept five in turn: the oldest is the closest to
    // the first)
    if let Some(oldest) = of_days().first().filter(|_| !original.exists()) {
        let _ = fs::rename(oldest, &original);
    }
    if !original.exists() {
        return write_atomic(&original, data);
    }
    write_atomic(&dir.join(format!("gamelist-{now}.xml")), data)?;
    for old in of_days().iter().rev().skip(5) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

/// Merge the scraped games into roms/<folder>/gamelist.xml. `copied`: a copy
/// of the list was kept already (one for a scrape is enough); set when it
/// is made. What there is to say about the list, if anything; Err: nothing
/// was written, and why.
pub fn merge(
    card: &Path,
    folder: &str,
    metas: &[GameMeta],
    opts: WriteOptions,
    copied: &mut bool,
) -> Result<Option<Note>, String> {
    if metas.is_empty() {
        return Ok(None);
    }
    let path = card.join("roms").join(folder).join("gamelist.xml");
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        // there, but it can't be read now: never written over
        Err(e) => return Err(format!("the list could not be read: {e}")),
    };
    let mut note = None;
    let mut list = List::read(utf8(&bytes).into_owned());
    if list.close().is_none() {
        if !bytes.iter().all(u8::is_ascii_whitespace) && !list.is_empty_root() {
            note = Some(Note::Replaced);
        }
        let mended = list.mended().map(List::read).filter(|l| l.close().is_some());
        list = mended.inspect(|_| note = Some(Note::Mended)).unwrap_or_else(|| List::read(EMPTY.into()));
    }
    let mut out = list.with(metas, opts, true);
    if out.len() > MAX_SIZE {
        out = list.with(metas, opts, false);
        if out.len() > MAX_SIZE {
            return Err("the list would be too big for the console (more than 16 MB)".into());
        }
    }
    if out == bytes {
        return Ok(None);
    }
    if note.is_some() {
        keep_copy(card, folder, &bytes, true)
            .map_err(|e| format!("the list is damaged and no copy of it could be kept: {e}"))?;
        *copied = true;
    } else if !*copied && !bytes.is_empty() {
        match keep_copy(card, folder, &bytes, false) {
            Ok(()) => *copied = true,
            Err(_) => note = Some(Note::NoCopy),
        }
    }
    write_atomic(&path, &out).map_err(|e| e.to_string())?;
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: WriteOptions = WriteOptions { replace_names: false, metadata: true };

    /// A card with that list for psx; what the list is after the merge.
    struct Card(PathBuf);

    impl Card {
        fn new(name: &str, list: impl AsRef<[u8]>) -> Card {
            let d = std::env::temp_dir().join(format!("x7gl-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("roms/psx")).unwrap();
            fs::write(d.join("roms/psx/gamelist.xml"), list).unwrap();
            Card(d)
        }
        fn merge(&self, metas: &[GameMeta], opts: WriteOptions) -> Option<Note> {
            merge(&self.0, "psx", metas, opts, &mut false).unwrap()
        }
        fn text(&self) -> String {
            String::from_utf8_lossy(&fs::read(self.0.join("roms/psx/gamelist.xml")).unwrap()).into_owned()
        }
        fn name(&self, key: &str, rel: &str) -> Option<String> {
            read_names(&self.0.join("roms/psx")).unwrap().lookup(key, rel, None).map(str::to_string)
        }
        /// the copies kept: their names (a time as "time") and contents
        fn copies(&self) -> Vec<(String, String)> {
            let mut v: Vec<_> = fs::read_dir(self.0.join("system/x7-scraper/backup/psx"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| {
                    let n: String = e.file_name().into_string().unwrap();
                    let n = n.split(|c: char| c.is_ascii_digit()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("time");
                    (n, String::from_utf8_lossy(&fs::read(e.path()).unwrap()).into_owned())
                })
                .collect();
            v.sort();
            v
        }
    }

    impl Drop for Card {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn meta(key: &str, name: &str) -> GameMeta {
        GameMeta { key: key.into(), rel: key.into(), name: Some(name.into()), ..Default::default() }
    }

    #[test]
    fn merge_keeps_renames_and_unknown_elements() {
        let card = Card::new(
            "merge",
            "<?xml version=\"1.0\"?>\n<gameList>\n\t<game>\n\t\t<path>./Crash.cue</path>\n\t\t<name>My Crash</name>\n\t\t<favorite>true</favorite>\n\t</game>\n</gameList>\n",
        );
        let metas = [
            GameMeta { ss_id: Some("42".into()), desc: Some("A & B <c>".into()), ..meta("Crash.cue", "Crash Bandicoot") },
            GameMeta { rel: "FF7 (USA)/FF7.m3u".into(), ..meta("FF7 (USA)", "Final Fantasy VII") },
        ];
        assert_eq!(card.merge(&metas, KEEP), None);
        assert_eq!(
            card.text(),
            "<?xml version=\"1.0\"?>\n<gameList>\n\t<game id=\"42\" source=\"ScreenScraper.fr\">\n\t\t<path>./Crash.cue</path>\n\t\t<name>My Crash</name>\n\t\t<favorite>true</favorite>\n\t\t<desc>A &amp; B &lt;c&gt;</desc>\n\t</game>\n\t<game>\n\t\t<path>./FF7 (USA)</path>\n\t\t<name>Final Fantasy VII</name>\n\t</game>\n</gameList>\n"
        );
        assert_eq!(card.name("FF7 (USA)", "FF7 (USA)/FF7.m3u").unwrap(), "Final Fantasy VII");
        assert_eq!(card.name("Crash.cue", "Crash.cue").unwrap(), "My Crash");
        // the same again changes nothing: no write, no copy
        let copies = card.copies();
        assert_eq!(card.merge(&metas, KEEP), None);
        assert_eq!(card.copies(), copies);
        assert_eq!(copies.len(), 1);

        card.merge(&metas[..1], WriteOptions { replace_names: true, metadata: false });
        assert_eq!(card.name("Crash.cue", "Crash.cue").unwrap(), "Crash Bandicoot");
    }

    #[test]
    fn a_new_list() {
        for (name, list) in [("none", ""), ("blank", " \n"), ("root", "<?xml version=\"1.0\"?>\n<gameList />\n")] {
            let card = Card::new(name, list);
            if list.is_empty() {
                fs::remove_file(card.0.join("roms/psx/gamelist.xml")).unwrap();
            }
            assert_eq!(card.merge(&[meta("a.cue", "A")], KEEP), None);
            assert_eq!(
                card.text(),
                "<?xml version=\"1.0\"?>\n<gameList>\n\t<game>\n\t\t<path>./a.cue</path>\n\t\t<name>A</name>\n\t</game>\n</gameList>\n"
            );
        }
    }

    #[test]
    fn everything_else_stays() {
        // two-space indentation, CRLF, a comment with a game in it, a CDATA
        // name, another program's data, Latin-1 letters, a mistake
        let list = b"\xef\xbb\xbf<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<!-- by hand -->\r\n<gameList>\r\n  <provider><System>PSX</System></provider>\r\n  <folder><path>./Sub</path><name>My folder</name><image>./s.png</image></folder>\r\n  <game id=\"12\" source=\"TheGamesDB\">\r\n    <path>./A.cue</path>\r\n    <name>\xc9t\xe9</name>\r\n    <desc>I <3 this one</desc>\r\n    <scrap name=\"x\" date=\"2024\"/>\r\n  </game>\r\n  <!-- <game><path>./B.cue</path><name>No</name></game> -->\r\n  <game><path>./C.cue</path><name><![CDATA[C <&> co]]></name></game>\r\n</gameList>\r\n<!-- end -->";
        let card = Card::new("stays", list);
        let a = GameMeta { ss_id: Some("7".into()), desc: Some("New".into()), genre: Some("Action".into()), ..meta("A.cue", "Ete") };
        let sub = GameMeta { rel: "Sub/x.cue".into(), players: Some("1-2".into()), ..meta("Sub", "Other") };
        let c = GameMeta { rating: Some("0.5".into()), ..meta("C.cue", "Other") };
        assert_eq!(card.merge(&[a, sub, c, meta("B.cue", "B")], KEEP), None);
        let want = [
            (&b"<game id=\"12\" source=\"TheGamesDB\">"[..], &b"<game id=\"7\" source=\"ScreenScraper.fr\">"[..]),
            (b"<desc>I <3 this one</desc>", b"<desc>New</desc>"),
            (b"date=\"2024\"/>", b"date=\"2024\"/>\r\n    <genre>Action</genre>"),
            (b"./s.png</image>", b"./s.png</image><players>1-2</players>"),
            (b"co]]></name>", b"co]]></name><rating>0.5</rating>"),
            (b"</game>\r\n</gameList>", b"</game>\r\n  <game>\r\n\t\t<path>./B.cue</path>\r\n\t\t<name>B</name>\r\n  </game>\r\n</gameList>"),
        ];
        let mut text = list.to_vec();
        for (from, to) in want {
            let i = xml::find(&text, 0, text.len(), from).unwrap();
            text.splice(i..i + from.len(), to.iter().copied());
        }
        let got = fs::read(card.0.join("roms/psx/gamelist.xml")).unwrap();
        assert_eq!(String::from_utf8_lossy(&got), String::from_utf8_lossy(&text));
        assert_eq!(got, text);
        assert_eq!(card.name("Sub", "Sub/x.cue").unwrap(), "My folder");
        assert_eq!(card.name("C.cue", "C.cue").unwrap(), "C <&> co");
        assert_eq!(card.name("B.cue", "B.cue").unwrap(), "B");
    }

    #[test]
    fn a_damaged_list_keeps_its_games() {
        let games = "<?xml version=\"1.0\"?>\n<gameList>\n\t<game>\n\t\t<path>./A.cue</path>\n\t\t<name>My A</name>\n\t</game>\n\t<game>\n\t\t<path>./D.cue</path>\n\t\t<name>My D</name>\n";
        for (i, (end, d)) in [
            ("\t\t<desc>Once upon a", Some("My D")),
            ("", Some("My D")),
            ("\t</game>\n", Some("My D")),
            ("\t</game>\n<game", Some("My D")),
            ("\t</game>\n<!-- cut", Some("My D")),
            ("\t</game>\n\t<game>\n\t\t<path>./E.c", Some("My D")),
        ]
        .into_iter()
        .enumerate()
        {
            let list = format!("{games}{end}");
            let card = Card::new(&format!("cut{i}"), &list);
            assert_eq!(card.merge(&[meta("N.cue", "N")], KEEP), Some(Note::Mended), "{end:?}");
            assert_eq!(card.name("A.cue", "A.cue").as_deref(), Some("My A"));
            assert_eq!(card.name("D.cue", "D.cue").as_deref(), d, "{}", card.text());
            assert_eq!(card.name("N.cue", "N.cue").as_deref(), Some("N"));
            assert!(card.text().ends_with("</game>\n</gameList>\n"));
            assert_eq!(card.copies(), [("gamelist-damaged-time.xml".to_string(), list)]);
            // whole now
            assert_eq!(card.merge(&[meta("O.cue", "O")], KEEP), None);
        }
        // every cut there can be: what was complete is still there
        let whole = format!("{games}\t</game>\n</gameList>\n");
        for n in 0..whole.len() - 1 {
            let card = Card::new("every", &whole[..n]);
            card.merge(&[meta("N.cue", "N")], KEEP);
            assert_eq!(card.name("N.cue", "N.cue").as_deref(), Some("N"), "{n}");
            if n > whole.find("My A</name>").unwrap() + 10 {
                assert_eq!(card.name("A.cue", "A.cue").as_deref(), Some("My A"), "{n}");
            }
            assert!(List::read(card.text().into_bytes()).close().is_some());
        }
    }

    #[test]
    fn no_list_at_all() {
        let card = Card::new("nolist", "<html><body>Sign in</body></html>");
        assert_eq!(card.merge(&[meta("a.cue", "A")], KEEP), Some(Note::Replaced));
        assert_eq!(card.name("a.cue", "a.cue").unwrap(), "A");
        assert_eq!(card.copies(), [("gamelist-damaged-time.xml".to_string(), "<html><body>Sign in</body></html>".to_string())]);
        // no copy of it: it is left alone
        let card = Card::new("nocopy", "junk");
        fs::write(card.0.join("system"), "a file in the way").unwrap();
        assert!(merge(&card.0, "psx", &[meta("a.cue", "A")], KEEP, &mut false).is_err());
        assert_eq!(card.text(), "junk");
        // a good list is written all the same
        let card = Card::new("nocopy2", EMPTY);
        fs::write(card.0.join("system"), "a file in the way").unwrap();
        assert_eq!(card.merge(&[meta("a.cue", "A")], KEEP), Some(Note::NoCopy));
        assert_eq!(card.name("a.cue", "a.cue").unwrap(), "A");
        // a folder in its place can't be read
        let card = Card::new("folder", "");
        fs::remove_file(card.0.join("roms/psx/gamelist.xml")).unwrap();
        fs::create_dir(card.0.join("roms/psx/gamelist.xml")).unwrap();
        assert!(merge(&card.0, "psx", &[meta("a.cue", "A")], KEEP, &mut false).is_err());
    }

    #[test]
    fn another_root_and_two_byte_letters() {
        let game = "<game><path>./A.cue</path><name>My Été</name></game>";
        let card = Card::new("root2", format!("<games>{game}</games>"));
        assert_eq!(card.merge(&[meta("N.cue", "N")], KEEP), Some(Note::Mended));
        assert_eq!(card.name("A.cue", "A.cue").unwrap(), "My Été");
        let text = format!("<?xml version=\"1.0\" encoding=\"utf-16\"?><gameList>{game}</gameList>");
        for be in [false, true] {
            let mut b = if be { vec![0xfe, 0xff] } else { vec![0xff, 0xfe] };
            b.extend(text.encode_utf16().flat_map(|u| if be { u.to_be_bytes() } else { u.to_le_bytes() }));
            let card = Card::new("wide", b);
            assert_eq!(card.name("A.cue", "A.cue").unwrap(), "My Été");
            assert_eq!(card.merge(&[meta("N.cue", "N")], KEEP), None);
            assert!(card.text().starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?><gameList><game><path>./A.cue"));
            assert_eq!(card.name("A.cue", "A.cue").unwrap(), "My Été");
        }
    }

    #[test]
    fn a_match_picked_by_hand() {
        let list = "<gameList>\n<game id=\"1\" source=\"ScreenScraper.fr\">\n<path>./a.cue</path>\n<name>Wrong</name>\n<desc>Of the wrong game</desc>\n<genre>Action</genre>\n<favorite>true</favorite>\n</game>\n</gameList>\n";
        let card = Card::new("picked", list);
        let m = GameMeta { picked: true, ss_id: Some("2".into()), desc: Some("Right".into()), ..meta("a.cue", "Right") };
        card.merge(&[m.clone()], KEEP);
        // the name is corrected, and nothing of the other game is left
        let right = "<gameList>\n<game id=\"2\" source=\"ScreenScraper.fr\">\n<path>./a.cue</path>\n<name>Right</name>\n<desc>Right</desc>\n<favorite>true</favorite>\n</game>\n</gameList>\n";
        assert_eq!(card.text(), right);
        // the same game again: what the user added stays
        fs::write(card.0.join("roms/psx/gamelist.xml"), right.replace("<favorite>", "<genre>Mine</genre>\n<favorite>")).unwrap();
        card.merge(&[m], KEEP);
        assert!(card.text().contains("<genre>Mine</genre>"));
    }

    #[test]
    fn a_file_name_is_no_name() {
        let entry = |p: &str, n: &str| format!("<game><path>{p}</path><name>{n}</name></game>\n");
        let list = format!(
            "<gameList>\n{}{}{}{}</gameList>\n",
            entry("./A (USA).cue", "A (USA)"),
            entry("./B.cue", "B.cue"),
            entry("./Sub", "disc one"),
            entry("./C (USA).cue", "C"),
        );
        let card = Card::new("filename", list);
        let sub = GameMeta { rel: "Sub/disc one.cue".into(), ..meta("Sub", "The Sub") };
        card.merge(&[meta("A (USA).cue", "Alpha"), meta("B.cue", "Beta"), sub, meta("C (USA).cue", "Gamma")], KEEP);
        assert_eq!(card.name("A (USA).cue", "A (USA).cue").unwrap(), "Alpha");
        assert_eq!(card.name("B.cue", "B.cue").unwrap(), "Beta");
        assert_eq!(card.name("Sub", "Sub/disc one.cue").unwrap(), "The Sub");
        // somebody chose that one
        assert_eq!(card.name("C (USA).cue", "C (USA).cue").unwrap(), "C");
    }

    #[test]
    fn the_entry_the_console_reads() {
        let e = |p: &str, n: &str| format!("<game><path>{p}</path>{n}</game>");
        let name = |n: &str| format!("<name>{n}</name>");
        let read = |list: String| Names(List::read(format!("<gameList>{list}</gameList>").into_bytes()));
        // the file, the folder, the lowest path inside it
        let all = [e("./G/z.bin", &name("Z")), e("./G/b.bin", &name("B")), e("./G", &name("Folder")), e("./G/d.cue", &name("File"))];
        assert_eq!(read(all.concat()).lookup("G", "G/d.cue", None), Some("File"));
        assert_eq!(read(all[..3].concat()).lookup("G", "G/d.cue", None), Some("Folder"));
        assert_eq!(read(all[..2].concat()).lookup("G", "G/d.cue", None), Some("B"));
        assert_eq!(read(all.concat()).lookup("G2", "G2/d.cue", None), None);
        // an entry without a name is passed over
        assert_eq!(read(e("./G/d.cue", "<name> \n </name>") + &all[2]).lookup("G", "G/d.cue", None), Some("Folder"));
        // a game in a folder that only sorts games: by its own path alone
        assert_eq!(read(e("./Cat", &name("No")) + &e("./Cat/a.cue", &name("A"))).lookup("Cat/a.cue", "Cat/a.cue", None), Some("A"));
        assert_eq!(read(e("./Cat", &name("No"))).lookup("Cat/a.cue", "Cat/a.cue", None), None);
        // the folder it was the one game of: its own entry, none inside it
        let old = [e("./Cat", &name("Old")), e("./Cat/b.cue", &name("B"))];
        assert_eq!(read(old.concat()).lookup("Cat/a.cue", "Cat/a.cue", Some("Cat")), Some("Old"));
        assert_eq!(read(old[1..].concat()).lookup("Cat/a.cue", "Cat/a.cue", Some("Cat")), None);
        // <name/> is no name, but the blanks after it are an empty one
        let z = e("./G/z.bin", &name("Z"));
        assert_eq!(read(e("./G/b.bin", "<name/>") + &z).lookup("G", "G/d.cue", None), Some("Z"));
        assert_eq!(read(e("./G/b.bin", "<name/>\n") + &z).lookup("G", "G/d.cue", None), None);
        // of two for one path the first
        assert_eq!(read(e("./a", &name("1")) + &e("a", &name("2"))).lookup("a", "a", None), Some("1"));
    }

    #[test]
    fn a_folder_that_was_taken_for_one_game() {
        let sport = "\t<folder>\n\t\t<path>./Sport</path>\n\t\t<name>Sports games</name>\n\t\t<desc>All my sports</desc>\n\t</folder>\n";
        let old = "\t<game>\n\t\t<path>./Action</path>\n\t\t<name>My Contra</name>\n\t</game>\n";
        let card = Card::new("legacy", format!("<gameList>\n{sport}{old}</gameList>\n"));
        let game = |key: &str, folder: &str, name: &str| GameMeta { legacy: Some(folder.into()), genre: Some("Any".into()), ..meta(key, name) };
        let fifa = game("Sport/Fifa.cue", "Sport", "FIFA 99");
        card.merge(&[fifa, game("Action/Contra & co.cue", "Action", "Contra")], KEEP);
        // the <folder> tells of the folder; the old entry is the game's own now
        let new = "\t<game>\n\t\t<path>./Action/Contra &amp; co.cue</path>\n\t\t<name>My Contra</name>\n\t\t<genre>Any</genre>\n\t</game>\n\t<game>\n\t\t<path>./Sport/Fifa.cue</path>\n\t\t<name>FIFA 99</name>\n\t\t<genre>Any</genre>\n\t</game>\n";
        assert_eq!(card.text(), format!("<gameList>\n{sport}{new}</gameList>\n"));
        // so another one that is the folder's first one day has nothing of it
        let names = read_names(&card.0.join("roms/psx")).unwrap();
        assert_eq!(names.lookup("Action/Axelay.cue", "Action/Axelay.cue", Some("Action")), None);
        assert_eq!(names.lookup("Action/Contra & co.cue", "Action/Contra & co.cue", None), Some("My Contra"));
        // it has one of its own already, without a name
        let list = "<gameList>\n\t<game>\n\t\t<path>./Action/Contra.cue</path>\n\t\t<name></name>\n\t</game>\n\t<game>\n\t\t<path>./Action</path>\n\t\t<name>Contra</name>\n\t</game>\n</gameList>\n";
        let card = Card::new("legacy2", list);
        card.merge(&[GameMeta { legacy: Some("Action".into()), ..meta("Action/Contra.cue", "Contra III") }], KEEP);
        assert_eq!(card.text(), list.replace("<name></name>", "<name>Contra III</name>"));
    }

    #[test]
    fn an_entry_without_its_end() {
        let list = "<gameList>\n<game>\n<path>./a.cue</path>\n<name>A</name>\n<desc>Old\n<game>\n<path>./b.cue</path>\n<name>B</name>\n</game>\n</gameList>\n";
        let card = Card::new("noend", list);
        card.merge(&[GameMeta { desc: Some("New".into()), genre: Some("Any".into()), ..meta("a.cue", "A") }], KEEP);
        let new = "<desc>New</desc>\n<genre>Any</genre>\n</game><game>";
        assert_eq!(card.text(), list.replace("<desc>Old\n<game>", new));
        // the last element goes, and has no end either
        let list = "<gameList>\n<game id=\"1\">\n<path>./a.cue</path>\n<name>A</name>\n<players>1-2\n</game>\n</gameList>\n";
        let card = Card::new("noend2", list);
        let picked = GameMeta { ss_id: Some("2".into()), picked: true, desc: Some("New".into()), ..meta("a.cue", "B") };
        card.merge(&[picked], KEEP);
        let new = "<gameList>\n<game source=\"ScreenScraper.fr\" id=\"2\">\n<path>./a.cue</path>\n<name>B</name>\n<desc>New</desc></game>\n</gameList>\n";
        assert_eq!(card.text(), new);
    }

    #[test]
    fn a_list_that_begins_with_zeros() {
        // (the console takes it for an empty one)
        let list = "<gameList>\n\t<game>\n\t\t<path>./a.cue</path>\n\t\t<name>My A</name>\n\t</game>\n</gameList>\n";
        let card = Card::new("zeros", format!("\0\0\0{list}"));
        assert_eq!(card.name("a.cue", "a.cue").as_deref(), Some("My A"));
        card.merge(&[meta("a.cue", "A")], KEEP);
        assert_eq!(card.name("a.cue", "a.cue").as_deref(), Some("My A"));
        assert!(card.text().starts_with("<gameList>"));
        let list = "<gameList>\n<game>\n<path>./a.cue\0\0\0/path>\n<name>A n\0\0me</name>\n</game>\n</gameList>\n";
        let card = Card::new("inzeros", list);
        assert_eq!(card.name("a.cue", "a.cue").as_deref(), Some("A n"));
        card.merge(&[GameMeta { genre: Some("Any".into()), ..meta("a.cue", "A") }], KEEP);
        assert_eq!(card.text(), list.replace("</name>\n", "</name>\n<genre>Any</genre>\n"));
        let card = Card::new("allzeros", vec![0; 4096]);
        card.merge(&[meta("a.cue", "A")], KEEP);
        assert_eq!(card.name("a.cue", "a.cue").as_deref(), Some("A"));
        assert!(card.text().starts_with("<?xml"));
    }

    #[test]
    fn copies() {
        let card = Card::new("copies", EMPTY);
        let name = |i: usize| format!("Name {i}");
        for i in 0..9 {
            // (a second apart, as the file names tell them apart)
            let dir = card.0.join("system/x7-scraper/backup/psx");
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let n = e.file_name().into_string().unwrap();
                if n != "gamelist-original.xml" && !n.starts_with("gamelist-10000") {
                    fs::rename(e.path(), dir.join(format!("gamelist-{}.xml", 1_000_000_000 + i))).unwrap();
                }
            }
            card.merge(&[meta("a.cue", &name(i))], WriteOptions { replace_names: true, metadata: true });
        }
        let copies = card.copies();
        assert_eq!(copies.len(), 6, "{copies:?}");
        assert_eq!(copies.iter().filter(|c| c.0 == "gamelist-original.xml").map(|c| c.1.as_str()).collect::<Vec<_>>(), [EMPTY]);
        assert!((3..8).all(|i| copies.iter().any(|c| c.1.contains(&name(i)))), "{copies:?}");
        // one for a scrape, however often it writes
        let mut copied = false;
        for i in 20..23 {
            merge(&card.0, "psx", &[meta("a.cue", &name(i))], WriteOptions { replace_names: true, metadata: true }, &mut copied).unwrap();
        }
        assert!(copied && !card.copies().iter().any(|c| c.1.contains(&name(20))));
    }

    #[test]
    fn thousands_of_games() {
        let metas: Vec<_> = (0..8000).map(|i| GameMeta { desc: Some("x".repeat(600)), ..meta(&format!("Game {i}.zip"), &format!("The {i}")) }).collect();
        let card = Card::new("many", EMPTY);
        let t = std::time::Instant::now();
        for m in metas.chunks(2000) {
            card.merge(m, KEEP);
        }
        card.merge(&metas, WriteOptions { replace_names: true, metadata: true });
        let names = read_names(&card.0.join("roms/psx")).unwrap();
        assert!((0..8000).all(|i| {
            let key = format!("Game {i}.zip");
            names.lookup(&key, &key, None) == Some(format!("The {i}").as_str())
        }));
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    }
}
