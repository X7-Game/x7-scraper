// SPDX-License-Identifier: GPL-3.0-or-later
//! roms/<system>/gamelist.xml: reading the names the console shows, and
//! merging scraped games into it.
//!
//! The X7 Game frontend matches an entry by its <path> (relative to the
//! system folder, a leading "./" dropped): the file the scan chose first,
//! then the sub-folder itself, then any path inside the sub-folder. It
//! writes new entries as <path>./<key></path>, with the key being the file
//! name or the sub-folder name. The scraper does the same, so a rename on
//! the console edits the element the scraper wrote.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::xml::{self, Element, Node};

/// What a scrape learned about one game.
#[derive(Debug, Clone, Default)]
pub struct GameMeta {
    pub key: String,
    pub rel: String,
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

#[derive(Debug, Clone, Copy)]
pub struct WriteOptions {
    /// replace names that are already in the file
    pub replace_names: bool,
    /// write the details (desc, date, ...) besides the name
    pub metadata: bool,
}

fn strip_dot(p: &str) -> &str {
    p.strip_prefix("./").unwrap_or(p)
}

/// collapse whitespace runs like the frontend's gl_squeeze()
pub fn squeeze(s: &str) -> String {
    s.split(|c: char| (c as u32) <= 0x20)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// the tier of a <path> for the game (key, rel): 0 the chosen file,
/// 1 the sub-folder, 2 a path inside the sub-folder, None no match
fn tier(path: &str, key: &str, rel: &str) -> Option<u8> {
    let p = strip_dot(path.trim());
    if p == rel {
        return Some(0);
    }
    if rel.contains('/') {
        if p == key {
            return Some(1);
        }
        if p.len() > key.len() && p.starts_with(key) && p.as_bytes()[key.len()] == b'/' {
            return Some(2);
        }
    }
    None
}

pub struct Names {
    entries: Vec<(String, String)>,
}

impl Names {
    /// the name the console shows for the game, if the gamelist has one
    pub fn lookup(&self, key: &str, rel: &str) -> Option<String> {
        let mut best: Option<(u8, &String)> = None;
        for (p, n) in &self.entries {
            if n.is_empty() {
                continue;
            }
            if let Some(t) = tier(p, key, rel) {
                if best.is_none_or(|(bt, _)| t < bt) {
                    best = Some((t, n));
                }
            }
        }
        best.map(|(_, n)| n.clone())
    }
}

fn read_doc(path: &Path) -> Result<Option<Vec<Node>>, String> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&bytes);
    xml::parse(&text).map(Some)
}

fn root_mut(doc: &mut [Node]) -> Option<&mut Element> {
    doc.iter_mut().find_map(|n| match n {
        Node::Element(e) if e.name == "gameList" => Some(e),
        _ => None,
    })
}

pub fn read_names(sys_dir: &Path) -> Option<Names> {
    let mut doc = read_doc(&sys_dir.join("gamelist.xml")).ok()??;
    let root = root_mut(&mut doc)?;
    let entries = root
        .elements()
        .filter(|e| e.name == "game" || e.name == "folder")
        .filter_map(|e| {
            let p = e.child_text("path")?;
            let n = squeeze(&e.child_text("name").unwrap_or_default());
            Some((p.trim().to_string(), n))
        })
        .collect();
    Some(Names { entries })
}

/// Write `data` to `path` through a hidden temporary file in the same
/// folder (a dot name: the console never lists it), so a pulled card
/// keeps either the old file or the new one.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.x7tmp"));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Keep a copy of the gamelist before it is changed, in
/// X7DATA/system/x7-scraper/backup/<folder>/ (never next to the games:
/// the console would list a .bak file as a game). The newest 5 are kept.
fn backup(card: &Path, folder: &str, src: &Path) {
    let dir = card.join("system").join("x7-scraper").join("backup").join(folder);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = fs::copy(src, dir.join(format!("gamelist-{ts}.xml")));
    if let Ok(rd) = fs::read_dir(&dir) {
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "xml"))
            .collect();
        files.sort();
        while files.len() > 5 {
            let _ = fs::remove_file(files.remove(0));
        }
    }
}

fn set_opt(g: &mut Element, tag: &str, v: &Option<String>) {
    if let Some(v) = v {
        let v = v.trim();
        if !v.is_empty() {
            g.set_child_text(tag, v);
        }
    }
}

/// Merge the scraped games into roms/<folder>/gamelist.xml. A file that is
/// not well-formed is backed up and started again (the console ignores a
/// damaged gamelist anyway). Returns a warning to show, if any.
pub fn merge(
    card: &Path,
    folder: &str,
    metas: &[GameMeta],
    opts: WriteOptions,
) -> Result<Option<String>, String> {
    if metas.is_empty() {
        return Ok(None);
    }
    let sys_dir = card.join("roms").join(folder);
    let path = sys_dir.join("gamelist.xml");
    let mut warning = None;
    let mut doc = match read_doc(&path) {
        Ok(Some(d)) if d.iter().any(|n| matches!(n, Node::Element(e) if e.name == "gameList")) => {
            backup(card, folder, &path);
            d
        }
        Ok(Some(_)) | Err(_) if path.exists() => {
            backup(card, folder, &path);
            warning = Some(format!(
                "roms/{folder}/gamelist.xml could not be read; a copy is in system/x7-scraper/backup and a new one was written"
            ));
            Vec::new()
        }
        _ => Vec::new(),
    };
    if root_mut(&mut doc).is_none() {
        doc.retain(|n| matches!(n, Node::Comment(_)));
        doc.push(Node::Element(Element::new("gameList")));
    }
    let root = root_mut(&mut doc).unwrap();

    for m in metas {
        // the element the console reads for this game: best tier, first
        // in the file
        let mut best: Option<(u8, usize)> = None;
        for (i, n) in root.children.iter().enumerate() {
            let Node::Element(e) = n else { continue };
            if e.name != "game" && e.name != "folder" {
                continue;
            }
            let Some(p) = e.child_text("path") else { continue };
            if let Some(t) = tier(&p, &m.key, &m.rel) {
                if best.is_none_or(|(bt, _)| t < bt) {
                    best = Some((t, i));
                }
            }
        }
        let idx = match best {
            Some((_, i)) => i,
            None => {
                let mut g = Element::new("game");
                g.set_child_text("path", &format!("./{}", m.key));
                root.children.push(Node::Element(g));
                root.children.len() - 1
            }
        };
        let Node::Element(g) = &mut root.children[idx] else { unreachable!() };
        if let Some(id) = &m.ss_id {
            g.set_attr("id", id);
            g.set_attr("source", "ScreenScraper.fr");
        }
        if let Some(name) = &m.name {
            let has = g
                .child_text("name")
                .map(|n| !squeeze(&n).is_empty())
                .unwrap_or(false);
            if opts.replace_names || !has {
                g.set_child_text("name", name.trim());
            }
        }
        if opts.metadata {
            set_opt(g, "desc", &m.desc);
            set_opt(g, "rating", &m.rating);
            set_opt(g, "releasedate", &m.releasedate);
            set_opt(g, "developer", &m.developer);
            set_opt(g, "publisher", &m.publisher);
            set_opt(g, "genre", &m.genre);
            set_opt(g, "players", &m.players);
        }
    }
    let out = xml::write(&doc);
    write_atomic(&path, out.as_bytes()).map_err(|e| format!("roms/{folder}/gamelist.xml: {e}"))?;
    Ok(warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("x7gl-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("roms/psx")).unwrap();
        d
    }

    #[test]
    fn merge_keeps_renames_and_unknown_elements() {
        let card = tmp("merge");
        fs::write(
            card.join("roms/psx/gamelist.xml"),
            "<?xml version=\"1.0\"?>\n<gameList>\n\t<game>\n\t\t<path>./Crash.cue</path>\n\t\t<name>My Crash</name>\n\t\t<favorite>true</favorite>\n\t</game>\n</gameList>\n",
        )
        .unwrap();
        let metas = vec![
            GameMeta {
                key: "Crash.cue".into(),
                rel: "Crash.cue".into(),
                ss_id: Some("42".into()),
                name: Some("Crash Bandicoot".into()),
                desc: Some("A & B <c>".into()),
                ..Default::default()
            },
            GameMeta {
                key: "FF7 (USA)".into(),
                rel: "FF7 (USA)/FF7.m3u".into(),
                name: Some("Final Fantasy VII".into()),
                ..Default::default()
            },
        ];
        let opts = WriteOptions { replace_names: false, metadata: true };
        merge(&card, "psx", &metas, opts).unwrap();
        let text = fs::read_to_string(card.join("roms/psx/gamelist.xml")).unwrap();
        assert!(text.contains("<name>My Crash</name>"));
        assert!(text.contains("<favorite>true</favorite>"));
        assert!(text.contains("<desc>A &amp; B &lt;c&gt;</desc>"));
        assert!(text.contains("<game id=\"42\" source=\"ScreenScraper.fr\">"));
        assert!(text.contains("<path>./FF7 (USA)</path>"));
        let names = read_names(&card.join("roms/psx")).unwrap();
        assert_eq!(names.lookup("FF7 (USA)", "FF7 (USA)/FF7.m3u").unwrap(), "Final Fantasy VII");
        assert_eq!(names.lookup("Crash.cue", "Crash.cue").unwrap(), "My Crash");

        let opts = WriteOptions { replace_names: true, metadata: false };
        merge(&card, "psx", &metas[..1], opts).unwrap();
        let names = read_names(&card.join("roms/psx")).unwrap();
        assert_eq!(names.lookup("Crash.cue", "Crash.cue").unwrap(), "Crash Bandicoot");
        assert!(card.join("system/x7-scraper/backup/psx").exists());
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn damaged_gamelist_is_replaced() {
        let card = tmp("damaged");
        fs::write(card.join("roms/psx/gamelist.xml"), "<gameList><game>").unwrap();
        let metas = vec![GameMeta {
            key: "a.cue".into(),
            rel: "a.cue".into(),
            name: Some("A".into()),
            ..Default::default()
        }];
        let w = merge(&card, "psx", &metas, WriteOptions { replace_names: false, metadata: true }).unwrap();
        assert!(w.is_some());
        let text = fs::read_to_string(card.join("roms/psx/gamelist.xml")).unwrap();
        assert!(text.starts_with("<?xml version=\"1.0\"?>\n<gameList>\n\t<game>\n\t\t<path>./a.cue</path>\n\t\t<name>A</name>\n\t</game>\n</gameList>\n"));
        let _ = fs::remove_dir_all(&card);
    }
}
