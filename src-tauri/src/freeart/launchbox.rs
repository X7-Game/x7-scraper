// SPDX-License-Identifier: GPL-3.0-or-later
//! LaunchBox Games Database (gamesdb.launchbox-app.com): its public
//! Metadata.zip holds every game, alternate name and image. The index
//! built from it keeps front boxes and, for the arcade boards, title
//! screens ("Screenshot - Game Title"); games are matched by title,
//! refusing ambiguous ones. Images come from
//! images.launchbox-app.com/<FileName>. Ported from MainUI's
//! LaunchBoxDb.kt and the LAUNCHBOX branch of FreeArt.kt.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use super::boxart_match;
use super::{net, Kind};

/// X7 folder -> LaunchBox platform names (as in Metadata.xml).
pub fn platforms(folder: &str) -> &'static [&'static str] {
    match folder {
        "nes" => &["Nintendo Entertainment System"],
        "fds" => &["Nintendo Famicom Disk System"],
        "snes" => &["Super Nintendo Entertainment System"],
        "gb" => &["Nintendo Game Boy"],
        "gbc" => &["Nintendo Game Boy Color"],
        "gba" => &["Nintendo Game Boy Advance"],
        "pokemini" => &["Nintendo Pokemon Mini"],
        "virtualboy" => &["Nintendo Virtual Boy"],
        "mastersystem" => &["Sega Master System"],
        "megadrive" => &["Sega Genesis"],
        "gamegear" => &["Sega Game Gear"],
        "sg1000" => &["Sega SG-1000"],
        "segacd" => &["Sega CD"],
        "sega32x" => &["Sega 32X"],
        "pico" => &["Sega Pico"],
        "pcengine" => &["NEC TurboGrafx-16"],
        "pcenginecd" => &["NEC TurboGrafx-CD"],
        "ngp" => &["SNK Neo Geo Pocket"],
        "ngpc" => &["SNK Neo Geo Pocket Color"],
        "wswan" => &["WonderSwan"],
        "wswanc" => &["WonderSwan Color"],
        "atari2600" => &["Atari 2600"],
        "atari5200" => &["Atari 5200"],
        "atari7800" => &["Atari 7800"],
        "lynx" => &["Atari Lynx"],
        "colecovision" => &["ColecoVision"],
        "intellivision" => &["Mattel Intellivision"],
        "vectrex" => &["GCE Vectrex"],
        "o2em" => &["Magnavox Odyssey 2", "Philips Videopac+"],
        "msx1" => &["Microsoft MSX"],
        "msx2" => &["Microsoft MSX2"],
        "zxspectrum" => &["Sinclair ZX Spectrum"],
        "amstradcpc" => &["Amstrad CPC"],
        "psx" => &["Sony Playstation"],
        "neogeo" => &["SNK Neo Geo AES", "SNK Neo Geo MVS"],
        "fbneo" | "mame" => &["Arcade"],
        _ => &[],
    }
}

pub fn supports(folder: &str) -> bool {
    !platforms(folder).is_empty()
}

const FOLDERS: &[&str] = &[
    "nes",
    "fds",
    "snes",
    "gb",
    "gbc",
    "gba",
    "pokemini",
    "virtualboy",
    "mastersystem",
    "megadrive",
    "gamegear",
    "sg1000",
    "segacd",
    "sega32x",
    "pico",
    "pcengine",
    "pcenginecd",
    "ngp",
    "ngpc",
    "wswan",
    "wswanc",
    "atari2600",
    "atari5200",
    "atari7800",
    "lynx",
    "colecovision",
    "intellivision",
    "vectrex",
    "o2em",
    "msx1",
    "msx2",
    "zxspectrum",
    "amstradcpc",
    "psx",
    "neogeo",
    "fbneo",
    "mame",
];

pub const METADATA_URL: &str = "https://gamesdb.launchbox-app.com/Metadata.zip";

/// The image URL for a LaunchBox file name (each path segment encoded).
pub fn image_url(file: &str) -> String {
    let mut out = String::from("https://images.launchbox-app.com/");
    for (i, seg) in file.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(&net::enc(seg));
    }
    out
}

/// Front box regions in LaunchBox for a No-Intro / preference region word.
fn region_names(region: &str) -> Option<&'static [&'static str]> {
    Some(match region {
        "USA" => &["North America", "United States", "Canada"],
        "Europe" => &[
            "Europe",
            "United Kingdom",
            "Germany",
            "France",
            "Spain",
            "Italy",
            "Netherlands",
            "Sweden",
            "Scandinavia",
            "Australia",
            "Greece",
            "Portugal",
            "Finland",
            "Norway",
            "Denmark",
            "Russia",
            "Poland",
        ],
        "Japan" => &["Japan"],
        "World" => &["World"],
        "Korea" => &["Korea"],
        "China" => &["China"],
        "Taiwan" => &["Taiwan"],
        "Asia" => &["Asia"],
        "Brazil" => &["Brazil"],
        "Australia" => &["Australia"],
        "UK" => &["United Kingdom"],
        "France" => &["France"],
        "Germany" => &["Germany"],
        "Spain" => &["Spain"],
        "Italy" => &["Italy"],
        _ => return None,
    })
}

/// Wider region to fall back to before the user's preference order.
fn parent(region: &str) -> Option<&'static str> {
    Some(match region {
        "France" | "Germany" | "Spain" | "Italy" | "UK" | "Netherlands" | "Sweden"
        | "Scandinavia" | "Denmark" | "Finland" | "Norway" | "Portugal" | "Greece" | "Poland"
        | "Russia" | "Australia" => "Europe",
        "Canada" => "USA",
        "Taiwan" | "Hong Kong" => "Asia",
        _ => return None,
    })
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "stopped")
}

fn file_name(platform: &str) -> String {
    let mut out = String::with_capacity(platform.len() + 4);
    let mut in_sep = false;
    for c in platform.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            in_sep = false;
        } else if !in_sep {
            out.push('_');
            in_sep = true;
        }
    }
    out.push_str(".tsv");
    out
}

/// XML entities to text; out-of-range numbers stay as they are.
pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(j) = after.find(';') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let entity = &after[..j];
        let replacement: Option<String> = match entity {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            _ => {
                let parsed = if let Some(hex) = entity.strip_prefix("#x") {
                    if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        None
                    }
                } else if let Some(dec) = entity.strip_prefix('#') {
                    if !dec.is_empty() && dec.bytes().all(|b| b.is_ascii_digit()) {
                        dec.parse::<u32>().ok()
                    } else {
                        None
                    }
                } else {
                    None
                };
                parsed.and_then(char::from_u32).map(|c| c.to_string())
            }
        };
        match replacement {
            Some(r) => out.push_str(&r),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    out
}

const KEEP: &[&str] = &[
    "DatabaseID",
    "Platform",
    "Name",
    "AlternateName",
    "FileName",
    "Type",
    "Region",
];

/// One `<Tag>text</Tag>` line -> (tag, text); the trimmed line, as MainUI's regex.
fn field(t: &str) -> Option<(&str, &str)> {
    let inner = t.strip_prefix('<')?;
    if inner.starts_with('/') {
        return None;
    }
    let gt = inner.find('>')?;
    let tag = &inner[..gt];
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let rest = &inner[gt + 1..];
    let close_len = tag.len() + 3;
    if rest.len() < close_len {
        return None;
    }
    // compare as bytes first: the cut point is a char boundary only
    // once the closing tag is known to be there
    let bytes = rest.as_bytes();
    let start = bytes.len() - close_len;
    if &bytes[start..start + 2] != b"</"
        || &bytes[start + 2..bytes.len() - 1] != tag.as_bytes()
        || bytes[bytes.len() - 1] != b'>'
    {
        return None;
    }
    Some((tag, &rest[..start]))
}

/// Streams Metadata.xml and writes `<platform>.tsv` into `out_dir` for
/// `platforms`: `id \t name|alternate|... \t region=file|... \t file|...`
/// (front boxes, then title screens). Games with neither are skipped.
/// One element per line and escaped text make a line reader safe.
pub fn build_index<R: BufRead>(
    mut xml: R,
    platforms: &HashSet<&str>,
    out_dir: &Path,
    progress: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> io::Result<HashMap<String, usize>> {
    let mut games: HashMap<String, (String, Vec<String>)> = HashMap::new(); // id -> platform, names
    let mut boxes: HashMap<String, Vec<(String, String)>> = HashMap::new(); // id -> (region, file), front boxes
    let mut titles: HashMap<String, Vec<String>> = HashMap::new(); // id -> title screens
    let mut section = "";
    let mut cur: HashMap<String, String> = HashMap::new();
    let mut read: u64 = 0;
    let mut line = String::new();
    loop {
        line.clear();
        let n = xml.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(stopped());
        }
        read += n as u64;
        if (read & 0xFFFFF) < n as u64 {
            progress(read);
        }
        let t = line.trim();
        match t {
            "<Game>" | "<GameAlternateName>" | "<GameImage>" => {
                section = match t {
                    "<Game>" => "<Game>",
                    "<GameAlternateName>" => "<GameAlternateName>",
                    _ => "<GameImage>",
                };
                cur.clear();
                continue;
            }
            "</Game>" => {
                let got = (
                    cur.get("DatabaseID").cloned(),
                    cur.get("Platform").cloned(),
                    cur.get("Name").cloned(),
                );
                if let (Some(id), Some(p), Some(name)) = got {
                    if platforms.contains(p.as_str()) {
                        games.insert(id, (p, vec![name]));
                    }
                }
                section = "";
                continue;
            }
            "</GameAlternateName>" => {
                let got = (
                    cur.get("DatabaseID").cloned(),
                    cur.get("AlternateName").cloned(),
                );
                if let (Some(id), Some(name)) = got {
                    if let Some((_, names)) = games.get_mut(&id) {
                        names.push(name);
                    }
                }
                section = "";
                continue;
            }
            "</GameImage>" => {
                let got = (
                    cur.get("DatabaseID").cloned(),
                    cur.get("FileName").cloned(),
                    cur.get("Type").cloned(),
                    cur.get("Region").cloned(),
                );
                if let (Some(id), Some(file), Some(kind), region) = got {
                    if kind == "Box - Front" {
                        boxes
                            .entry(id)
                            .or_default()
                            .push((region.unwrap_or_default(), file));
                    } else if kind == "Screenshot - Game Title" {
                        titles.entry(id).or_default().push(file);
                    }
                }
                section = "";
                continue;
            }
            _ => {}
        }
        if section.is_empty() {
            continue;
        }
        let Some((key, value)) = field(t) else {
            continue;
        };
        if KEEP.contains(&key) && !cur.contains_key(key) {
            cur.insert(key.to_string(), unescape(value));
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(stopped());
    }
    std::fs::create_dir_all(out_dir)?;
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut writers: HashMap<String, BufWriter<File>> = HashMap::new();
    for (id, (platform, names)) in &games {
        let front = boxes.get(id);
        let title = titles.get(id);
        if front.is_none_or(Vec::is_empty) && title.is_none_or(Vec::is_empty) {
            continue;
        }
        let mut seen: Vec<&str> = Vec::new();
        let mut clean: Vec<String> = Vec::new();
        for name in names {
            if seen.contains(&name.as_str()) {
                continue;
            }
            seen.push(name.as_str());
            clean.push(name.replace('|', "/").replace('\t', " "));
        }
        let w = match writers.get_mut(platform) {
            Some(w) => w,
            None => {
                let f = File::create(out_dir.join(file_name(platform)))?;
                writers.insert(platform.clone(), BufWriter::new(f));
                writers.get_mut(platform).unwrap()
            }
        };
        let box_str = front.map_or_else(String::new, |b| {
            b.iter()
                .map(|(r, f)| format!("{r}={f}"))
                .collect::<Vec<_>>()
                .join("|")
        });
        let title_str = title.map_or_else(String::new, |b| b.join("|"));
        writeln!(w, "{id}\t{}\t{box_str}\t{title_str}", clean.join("|"))?;
        *count.entry(platform.clone()).or_insert(0) += 1;
    }
    for w in writers.values_mut() {
        w.flush()?;
    }
    Ok(count)
}

/// A game in a platform index: its names, front boxes by region, title screens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Game {
    pub id: String,
    pub names: Vec<String>,
    pub boxes: Vec<(String, String)>,
    pub titles: Vec<String>,
}

/// One index file's lines; 3-column lines (no titles) are tolerated.
pub fn parse_index(text: &str) -> Vec<Game> {
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 3 {
                return None;
            }
            let boxes = parts[2]
                .split('|')
                .filter_map(|rf| {
                    rf.find('=')
                        .map(|i| (rf[..i].to_string(), rf[i + 1..].to_string()))
                })
                .collect();
            let titles = if parts.len() >= 4 && !parts[3].is_empty() {
                parts[3]
                    .split('|')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            } else {
                Vec::new()
            };
            Some(Game {
                id: parts[0].to_string(),
                names: parts[1].split('|').map(str::to_string).collect(),
                boxes,
                titles,
            })
        })
        .collect()
}

/// Titles compared with spaces removed too ("Pokemon FireRed" = "Pokemon - Fire Red").
fn keys(name: &str) -> Vec<String> {
    let t = boxart_match::title(name);
    let nospace = t.replace(' ', "");
    if nospace == t {
        vec![t]
    } else {
        vec![t, nospace]
    }
}

/// Title lookup over a system's LaunchBox platforms, given in order of
/// preference. LaunchBox lists a game once per platform (Neo Geo AES and
/// MVS both have "Metal Slug"), so a title is looked up platform by
/// platform: the first platform that has it decides.
pub struct Lookup {
    platforms: Vec<Vec<Game>>,
    by_title: Vec<HashMap<String, Vec<usize>>>,
}

impl Lookup {
    pub fn new(platforms: Vec<Vec<Game>>) -> Lookup {
        let by_title = platforms
            .iter()
            .map(|games| {
                let mut m: HashMap<String, Vec<usize>> = HashMap::new();
                for (i, g) in games.iter().enumerate() {
                    for name in &g.names {
                        for k in keys(name) {
                            if !k.is_empty() {
                                let hits = m.entry(k).or_default();
                                if !hits.contains(&i) {
                                    hits.push(i);
                                }
                            }
                        }
                    }
                }
                m
            })
            .collect();
        Lookup {
            platforms,
            by_title,
        }
    }

    /// The game called `source`, or null when no game -- or more than one
    /// on the same platform -- has that title: it can't be told apart.
    pub fn find(&self, source: &str) -> Option<&Game> {
        for k in keys(source) {
            for (pi, map) in self.by_title.iter().enumerate() {
                if let Some(hits) = map.get(&k) {
                    return if hits.len() == 1 {
                        Some(&self.platforms[pi][hits[0]])
                    } else {
                        None
                    };
                }
            }
        }
        None
    }
}

/// The front box to use: the dump's own region (from its name's tags),
/// then `prefs`, then World, then any.
pub fn pick_box(game: &Game, source: &str, prefs: &[String]) -> Option<String> {
    if game.boxes.is_empty() {
        return None;
    }
    let own = boxart_match::regions(source);
    let mut wanted: Vec<String> = Vec::new();
    let push = |r: &str, wanted: &mut Vec<String>| {
        if !wanted.iter().any(|x| x == r) {
            wanted.push(r.to_string());
        }
    };
    for r in &own {
        push(r, &mut wanted);
    }
    for r in &own {
        if let Some(p) = parent(r) {
            push(p, &mut wanted);
        }
    }
    for r in prefs {
        push(r, &mut wanted);
    }
    push("World", &mut wanted);
    for r in &wanted {
        let names: Vec<&str> = region_names(r)
            .map(<[&str]>::to_vec)
            .unwrap_or_else(|| vec![r.as_str()]);
        if let Some((_, file)) = game
            .boxes
            .iter()
            .find(|(br, _)| names.contains(&br.as_str()))
        {
            return Some(file.clone());
        }
    }
    (game
        .boxes
        .iter()
        .find(|(r, _)| r.is_empty())
        .or_else(|| game.boxes.first()))
    .map(|(_, f)| f.clone())
}

fn dir_nonempty(path: &Path) -> bool {
    path.is_dir()
        && std::fs::read_dir(path)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
}

#[allow(dead_code)] // for a later single-game note
pub fn has_index(cache: &Path) -> bool {
    dir_nonempty(&cache.join("launchbox").join("index"))
}

fn stamp_fresh(stamp: &Path) -> bool {
    match std::fs::metadata(stamp).and_then(|m| m.modified()) {
        Ok(t) => match SystemTime::now().duration_since(t) {
            Ok(age) => age < Duration::from_secs(30 * 24 * 3600),
            Err(_) => true,
        },
        Err(_) => false,
    }
}

fn touch_stamp(stamp: &Path) {
    let content = std::fs::read_to_string(stamp).unwrap_or_default();
    let _ = std::fs::write(stamp, content);
}

fn stamp_text(stamp: &Path) -> Option<String> {
    std::fs::read_to_string(stamp)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// `index.new` in place of `index` (the old index gone first).
fn swap_index(tmp: &Path, index: &Path) -> io::Result<()> {
    if index.exists() {
        std::fs::remove_dir_all(index)?;
    }
    match std::fs::rename(tmp, index) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::create_dir_all(index)?;
            for entry in std::fs::read_dir(tmp)? {
                let entry = entry?;
                if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    std::fs::copy(entry.path(), index.join(entry.file_name()))?;
                }
            }
            let _ = std::fs::remove_dir_all(tmp);
            Ok(())
        }
    }
}

/// Runs a spawn_blocking build, forwarding its progress messages and
/// mirroring `cancel` into the build's own flag while it runs.
async fn finish_build<T>(
    mut handle: tokio::task::JoinHandle<io::Result<T>>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<String>,
    mirror: Arc<AtomicBool>,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
) -> io::Result<T> {
    loop {
        if cancel.load(Ordering::SeqCst) {
            mirror.store(true, Ordering::SeqCst);
        }
        while let Ok(m) = rx.try_recv() {
            progress(m);
        }
        match tokio::time::timeout(Duration::from_millis(20), &mut handle).await {
            Ok(Ok(result)) => {
                while let Ok(m) = rx.try_recv() {
                    progress(m);
                }
                return result;
            }
            Ok(Err(e)) => return Err(io::Error::other(e.to_string())),
            Err(_) => {}
        }
    }
}

fn all_platform_names() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for folder in FOLDERS {
        for p in platforms(folder) {
            if !out.iter().any(|x| x == p) {
                out.push((*p).to_string());
            }
        }
    }
    out
}

/// Makes sure the LaunchBox index exists and is at most a month old:
/// downloads Metadata.zip (skipped when unchanged) and reads it into
/// per-platform indexes, then deletes it. False when it failed (or was
/// stopped) and there is no older index to use.
pub async fn ensure(
    net: &net::Net,
    cache: &Path,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
) -> bool {
    use super::net::Fetched;
    let dir = cache.join("launchbox");
    let index = dir.join("index");
    let stamp = dir.join("metadata.lastmodified");
    let have = dir_nonempty(&index);
    if have && stamp_fresh(&stamp) {
        return true;
    }
    let zip = dir.join("Metadata.zip");
    let result: bool = async {
        let _ = std::fs::create_dir_all(&dir);
        progress("Downloading the LaunchBox database...".to_string());
        let ims = if have { stamp_text(&stamp) } else { None };
        let fetched = match net
            .download_to(
                METADATA_URL,
                &zip,
                ims.as_deref(),
                &|done: u64, total: Option<u64>| {
                    let total_mb = total
                        .map(|t| (t >> 20).to_string())
                        .unwrap_or_else(|| "?".to_string());
                    progress(format!(
                        "Downloading the LaunchBox database: {} / {total_mb} MB",
                        done >> 20
                    ));
                },
                cancel,
            )
            .await
        {
            Ok(f) => f,
            Err(_) => return have,
        };
        let last_modified = match fetched {
            Fetched::NotModified => {
                touch_stamp(&stamp);
                return true;
            }
            Fetched::Done { last_modified } => last_modified,
        };
        if cancel.load(Ordering::SeqCst) {
            return have;
        }
        let tmp = dir.join("index.new");
        let _ = std::fs::remove_dir_all(&tmp);
        let mirror = Arc::new(AtomicBool::new(false));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let tx2 = tx.clone();
        let mirror2 = mirror.clone();
        let zip2 = zip.clone();
        let tmp2 = tmp.clone();
        let owned_platforms = all_platform_names();
        let handle = tokio::task::spawn_blocking(move || -> io::Result<HashMap<String, usize>> {
            let file = File::open(&zip2)?;
            let mut ar = zip::ZipArchive::new(file)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            let entry = ar
                .by_name("Metadata.xml")
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            let size = entry.size().max(1);
            let platform_set: HashSet<&str> = owned_platforms.iter().map(String::as_str).collect();
            let reader = BufReader::with_capacity(1 << 16, entry);
            let mut prog = |read: u64| {
                let pct = ((read * 100) / size).min(99);
                let _ = tx2.send(format!("Reading the LaunchBox database: {pct}%"));
            };
            build_index(reader, &platform_set, &tmp2, &mut prog, &mirror2)
        });
        drop(tx);
        match finish_build(handle, rx, mirror, progress, cancel).await {
            Ok(_) => {
                if cancel.load(Ordering::SeqCst) {
                    let _ = std::fs::remove_dir_all(&tmp);
                    return have;
                }
                match swap_index(&tmp, &index) {
                    Ok(()) => {
                        let _ = std::fs::write(&stamp, last_modified.as_deref().unwrap_or(""));
                        true
                    }
                    Err(_) => {
                        let _ = std::fs::remove_dir_all(&tmp);
                        have
                    }
                }
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&tmp);
                have
            }
        }
    }
    .await;
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_file(dir.join("Metadata.zip.part"));
    result
}

/// Per scrape run: a folder's platforms' indexes are loaded once, on
/// first use.
pub struct Session {
    cache: PathBuf,
    lookups: Mutex<HashMap<String, Option<Arc<Lookup>>>>,
}

impl Session {
    pub fn new(cache: PathBuf) -> Session {
        Session {
            cache,
            lookups: Mutex::new(HashMap::new()),
        }
    }

    fn lookup(&self, folder: &str) -> Option<Arc<Lookup>> {
        if let Some(v) = self.lookups.lock().unwrap().get(folder) {
            return v.clone();
        }
        let dir = self.cache.join("launchbox").join("index");
        let lists: Vec<Vec<Game>> = platforms(folder)
            .iter()
            .map(|p| {
                let f = dir.join(file_name(p));
                if f.is_file() {
                    std::fs::read_to_string(&f)
                        .map(|t| parse_index(&t))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            })
            .filter(|g| !g.is_empty())
            .collect();
        let loaded = if lists.is_empty() {
            None
        } else {
            Some(Arc::new(Lookup::new(lists)))
        };
        self.lookups
            .lock()
            .unwrap()
            .insert(folder.to_string(), loaded.clone());
        loaded
    }

    /// The image URL for a game: `names_to_try` in order (the identified
    /// canonical names, then the file's stem); the name that matched is
    /// the `source` for [pick_box]. A title screen for [Kind::Title]
    /// (the arcade boards), a front box otherwise.
    pub fn image_url_for(
        &self,
        folder: &str,
        names_to_try: &[String],
        kind: Kind,
        prefs: &[String],
    ) -> Option<String> {
        let lookup = self.lookup(folder)?;
        let mut matched: Option<(&Game, &String)> = None;
        for name in names_to_try {
            if let Some(game) = lookup.find(name) {
                matched = Some((game, name));
                break;
            }
        }
        let (game, source) = matched?;
        let file = match kind {
            Kind::Box => pick_box(game, source, prefs)?,
            Kind::Title => game.titles.first()?.clone(),
        };
        Some(image_url(&file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn xml() -> Vec<u8> {
        [
            "<?xml version=\"1.0\"?>",
            "<LaunchBox>",
            "<Game>",
            "<DatabaseID>1</DatabaseID>",
            "<Platform>Nintendo Entertainment System</Platform>",
            "<Name>Super Mario Bros.</Name>",
            "</Game>",
            "<Game>",
            "<DatabaseID>2</DatabaseID>",
            "<Platform>Nintendo Entertainment System</Platform>",
            "<Name>Tom &amp; Jerry</Name>",
            "</Game>",
            "<Game>",
            "<DatabaseID>3</DatabaseID>",
            "<Platform>Arcade</Platform>",
            "<Name>Caf&#233; Fighter</Name>",
            "</Game>",
            "<Game>",
            "<DatabaseID>4</DatabaseID>",
            "<Platform>Playdate</Platform>",
            "<Name>Unwanted Game</Name>",
            "</Game>",
            "<GameAlternateName>",
            "<DatabaseID>1</DatabaseID>",
            "<AlternateName>Super Mario Bros. (World)</AlternateName>",
            "</GameAlternateName>",
            "<GameAlternateName>",
            "<DatabaseID>1</DatabaseID>",
            "<AlternateName>Super Mario Brothers</AlternateName>",
            "</GameAlternateName>",
            "<GameAlternateName>",
            "<DatabaseID>3</DatabaseID>",
            "<AlternateName>Cafe Fighter Turbo</AlternateName>",
            "</GameAlternateName>",
            "<GameImage>",
            "<DatabaseID>1</DatabaseID>",
            "<Type>Box - Front</Type>",
            "<Region>North America</Region>",
            "<FileName>Images/box/us.jpg</FileName>",
            "</GameImage>",
            "<GameImage>",
            "<DatabaseID>1</DatabaseID>",
            "<Type>Box - Front</Type>",
            "<Region>Europe</Region>",
            "<FileName>Images/box/eu.jpg</FileName>",
            "</GameImage>",
            "<GameImage>",
            "<DatabaseID>1</DatabaseID>",
            "<Type>Box - Front</Type>",
            "<Region>Germany</Region>",
            "<FileName>Images/box/de.jpg</FileName>",
            "</GameImage>",
            "<GameImage>",
            "<DatabaseID>2</DatabaseID>",
            "<Type>Box - Front</Type>",
            "<Region></Region>",
            "<FileName>Images/box/tom.jpg</FileName>",
            "</GameImage>",
            "<GameImage>",
            "<DatabaseID>3</DatabaseID>",
            "<Type>Screenshot - Game Title</Type>",
            "<FileName>Images/title/cafe.png</FileName>",
            "</GameImage>",
            "<GameImage>",
            "<DatabaseID>4</DatabaseID>",
            "<Type>Box - Front</Type>",
            "<FileName>Images/box/unwanted.jpg</FileName>",
            "</GameImage>",
            "</LaunchBox>",
            "",
        ]
        .join("\n")
        .into_bytes()
    }

    fn fixture() -> (std::path::PathBuf, HashMap<String, usize>) {
        let dir = std::env::temp_dir().join(format!("x7launchbox-{}-{}", std::process::id(), {
            use std::time::SystemTime;
            // nanosecond-ish uniqueness without another crate
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        }));
        let _ = std::fs::remove_dir_all(&dir);
        let platforms: HashSet<&str> = ["Nintendo Entertainment System", "Arcade"]
            .into_iter()
            .collect();
        let counts = build_index(
            Cursor::new(xml()),
            &platforms,
            &dir,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        (dir, counts)
    }

    #[test]
    fn builds_and_matches() {
        let (dir, counts) = fixture();
        assert_eq!(counts.get("Nintendo Entertainment System"), Some(&2));
        assert_eq!(counts.get("Arcade"), Some(&1)); // title screen only, still kept
        let nes = std::fs::read_to_string(dir.join("Nintendo_Entertainment_System.tsv")).unwrap();
        let nes_games = parse_index(&nes);
        assert_eq!(nes_games.len(), 2);
        let mario = nes_games.iter().find(|g| g.id == "1").unwrap();
        assert!(mario.names.iter().any(|n| n == "Super Mario Brothers"));
        // the dump's own (Europe) region beats the USA preference
        assert_eq!(
            pick_box(mario, "Super Mario Bros. (Europe)", &["USA".to_string()]).as_deref(),
            Some("Images/box/eu.jpg")
        );
        // with no own region the preference decides
        assert_eq!(
            pick_box(mario, "Super Mario Bros.", &["USA".to_string()]).as_deref(),
            Some("Images/box/us.jpg")
        );
        let arcade_text = std::fs::read_to_string(dir.join("Arcade.tsv")).unwrap();
        let arcade = parse_index(&arcade_text);
        assert_eq!(arcade.len(), 1);
        assert_eq!(arcade[0].names[0], "Café Fighter"); // &#233;
        assert!(arcade[0].boxes.is_empty());
        assert_eq!(arcade[0].titles, ["Images/title/cafe.png"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lookup_rules() {
        let (dir, _) = fixture();
        // Session reads cache/launchbox/index; move the fixture there.
        let cache = dir.join("cache");
        let idx = cache.join("launchbox").join("index");
        std::fs::create_dir_all(&idx).unwrap();
        for f in ["Nintendo_Entertainment_System.tsv", "Arcade.tsv"] {
            std::fs::copy(dir.join(f), idx.join(f)).unwrap();
        }
        let games = parse_index(
            &std::fs::read_to_string(idx.join("Nintendo_Entertainment_System.tsv")).unwrap(),
        );
        let lookup = Lookup::new(vec![games]);
        // article/punctuation/space-insensitive, via an alternate name
        assert_eq!(
            lookup.find("Super Mario Brothers").map(|g| g.id.as_str()),
            Some("1")
        );
        assert_eq!(
            lookup.find("Tom and Jerry").map(|g| g.id.as_str()),
            Some("2")
        ); // &amp; -> "and"
        assert!(lookup.find("Unwanted Game").is_none());

        let session = Session::new(cache.clone());
        assert_eq!(
            session
                .image_url_for(
                    "nes",
                    &["Super Mario Bros. (World)".to_string()],
                    Kind::Box,
                    &["USA".to_string()]
                )
                .as_deref(),
            Some("https://images.launchbox-app.com/Images/box/us.jpg")
        );
        // arcade title screen ("Café Fighter" = "Cafe Fighter")
        assert_eq!(
            session
                .image_url_for("mame", &["Cafe Fighter".to_string()], Kind::Title, &[])
                .as_deref(),
            Some("https://images.launchbox-app.com/Images/title/cafe.png")
        );
        // no title screen for a box-only game
        assert!(session
            .image_url_for("nes", &["Super Mario Bros.".to_string()], Kind::Title, &[])
            .is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ambiguous_and_three_columns() {
        let text = "1\tTetris\tNorth America=a.jpg\n2\tTetris\tEurope=b.jpg\n3\tSolo\t=c.jpg\t\ttitle.png\n";
        let games = parse_index(text);
        assert_eq!(games.len(), 3);
        assert!(games[0].titles.is_empty()); // 3 columns tolerated
        let lookup = Lookup::new(vec![games]);
        assert!(lookup.find("Tetris").is_none()); // ambiguous on one platform
        assert_eq!(lookup.find("Solo").map(|g| g.id.as_str()), Some("3"));
        // an out-of-range numeric entity is kept as-is
        assert_eq!(
            unescape("a &#999999999; b &#xD800; &amp;"),
            "a &#999999999; b &#xD800; &"
        );
    }

    #[test]
    fn platforms_table() {
        assert_eq!(platforms("nes"), ["Nintendo Entertainment System"]);
        assert_eq!(platforms("megadrive"), ["Sega Genesis"]);
        assert_eq!(
            platforms("o2em"),
            ["Magnavox Odyssey 2", "Philips Videopac+"]
        );
        assert_eq!(platforms("neogeo"), ["SNK Neo Geo AES", "SNK Neo Geo MVS"]);
        assert_eq!(platforms("fbneo"), ["Arcade"]);
        assert!(supports("mame") && !supports("3ds"));
        assert_eq!(
            image_url("a b/c#d.jpg"),
            "https://images.launchbox-app.com/a%20b/c%23d.jpg"
        );
    }

    #[test]
    fn field_lines() {
        assert_eq!(field("<Name>Café</Name>"), Some(("Name", "Café")));
        // a multi-line Overview's first line: no closing tag on it
        assert!(field("<Overview>un texte très long avec des accents éèê").is_none());
        assert!(field("plain continuation").is_none());
        assert!(field("<Name>wrong</Other>").is_none());
    }

    /// Live check (ignored): real download into a temp cache.
    /// `cargo test -- --ignored live_ --nocapture`
    #[tokio::test]
    #[ignore = "live network check"]
    async fn live_ensure() {
        let cache = std::env::temp_dir().join(format!("x7launchbox-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let net = net::Net::new().unwrap();
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let ok = ensure(&net, &cache, &|m: String| println!("{m}"), &cancel).await;
        println!("ensure -> {ok} in {:?}", started.elapsed());
        assert!(ok && has_index(&cache));
        for name in ["Nintendo_Entertainment_System.tsv", "Arcade.tsv"] {
            let text =
                std::fs::read_to_string(cache.join("launchbox").join("index").join(name)).unwrap();
            println!("{name}: {} games", text.lines().count());
        }
        let session = Session::new(cache.clone());
        let url = session
            .image_url_for(
                "nes",
                &["Super Mario Bros. (World)".to_string()],
                Kind::Box,
                &["USA".to_string()],
            )
            .expect("Super Mario Bros. box URL");
        println!("url: {url}");
        let bytes = net.get(&url).await.unwrap().expect("image bytes");
        println!(
            "image: {} bytes, magic {:02x?}",
            bytes.len(),
            &bytes[..bytes.len().min(4)]
        );
        assert!(!bytes.is_empty());
        let _ = std::fs::remove_dir_all(&cache);
    }
}
