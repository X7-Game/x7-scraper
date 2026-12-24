// SPDX-License-Identifier: GPL-3.0-or-later
//! LaunchBox Games Database (gamesdb.launchbox-app.com): its public
//! Metadata.zip holds every game, alternate name and image. The index
//! built from it keeps front boxes, the photos of the cartridge or disc
//! from the front ("Cart - Front", "Disc", ...) and, for the arcade boards,
//! title screens ("Screenshot - Game Title"); games are matched by title,
//! by what else the dump's name says when several have the title ([which]),
//! and by a title that comes close when none has it ([Lookup::games]).
//! Images come from images.launchbox-app.com/<FileName>. Ported from
//! MainUI's LaunchBoxDb.kt and the LAUNCHBOX branch of FreeArt.kt (the
//! cartridge photos, [which] and the close titles are this app's own).

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use super::boxart_match;
use super::{net, Kind};
use crate::systems::{Face, SYSTEMS};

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
        // The systems to come, each name as in Metadata.xml (December
        // 2026). It has no platform for Thomson MO/TO, Java ME, CHIP-8,
        // TIC-80, LowRes NX and VaporSpec.
        "pico8" => &["PICO-8"],
        "supergrafx" => &["PC Engine SuperGrafx"],
        "pcfx" => &["NEC PC-FX"],
        "channelf" => &["Fairchild Channel F"],
        "supervision" => &["Watara Supervision"],
        "gw" => &["Nintendo Game & Watch"],
        "arduboy" => &["Arduboy"],
        "pocketstation" => &["Sony PocketStation"],
        "c64" => &["Commodore 64"],
        "vic20" => &["Commodore VIC-20"],
        "amiga600" => &["Commodore Amiga"],
        "atari800" => &["Atari 800"],
        "atarist" => &["Atari ST"],
        "zx81" => &["Sinclair ZX-81"],
        "pc88" => &["NEC PC-8801"],
        "x1" => &["Sharp X1"],
        "dos" => &["MS-DOS"],
        "scummvm" => &["ScummVM"],
        "openbor" => &["OpenBOR"],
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
    "pico8",
    "supergrafx",
    "pcfx",
    "channelf",
    "supervision",
    "gw",
    "arduboy",
    "pocketstation",
    "c64",
    "vic20",
    "amiga600",
    "atari800",
    "atarist",
    "zx81",
    "pc88",
    "x1",
    "dos",
    "scummvm",
    "openbor",
];

pub const METADATA_URL: &str = "https://gamesdb.launchbox-app.com/Metadata.zip";
/// how big it is, about
pub const MB: u32 = 110;

/// A file of this name in the index says how its lines are laid out. An
/// index of an older version of this app is without it: it has no photos of
/// the cartridges (before layout-2), none of the platforms and screens the
/// systems to come need (before layout-3) or no screens of the MSX, ZX
/// Spectrum and Amstrad CPC games (before layout-4), and is made again.
pub(super) const LAYOUT: &str = "layout-4";

/// The pictures of the cartridge or disc itself: a photo, then a fan's
/// remake of one.
const MEDIA: &[&str] = &["Cart - Front", "Fanart - Cart - Front", "Disc", "Fanart - Disc"];

/// The ones that show what a platform's games came on, as the system's 3D
/// model has it. The systems whose sticker is a screen have none (the
/// arcade boards, a Game & Watch: its "cartridge" photos show the whole
/// unit).
fn media_types(platform: &str) -> &'static [&'static str] {
    match platform {
        "Arcade" | "OpenBOR" | "Nintendo Game & Watch" | "Arduboy" | "Sony PocketStation" => &[],
        // a CD
        "Sega CD" | "NEC TurboGrafx-CD" | "Sony Playstation" | "NEC PC-FX" | "ScummVM" => &MEDIA[2..],
        // a floppy disk, filed as a disc by most and as a cartridge by some
        "Commodore Amiga" | "Atari ST" | "MS-DOS" | "NEC PC-8801" | "Sharp X1" => MEDIA,
        _ => &MEDIA[..2],
    }
}

/// Are the pictures of a platform's games on screen kept: their title
/// screens, and pictures of them being played? Only where a system's
/// sticker can be one ([Face]): a title-only duplicate must not make a
/// title ambiguous for the others.
fn keeps_screens(platform: &str) -> bool {
    SYSTEMS
        .iter()
        .any(|s| matches!(s.face, Face::Board | Face::Screen | Face::Computer) && platforms(s.folder).contains(&platform))
}

/// A picture from this region can show the kind of cartridge the system's
/// 3D model is.
fn same_media(folder: &str, region: &str) -> bool {
    match folder {
        // a Famicom cartridge is not a Game Pak, nor a Mark III one a
        // Master System's; a Japanese card may have its title anywhere, the
        // others have it at the top, where the strip is cut out
        "nes" | "mastersystem" => region != "Japan",
        // the disk cards came out in Japan only: the others are cartridges
        "fds" => region.is_empty() || region == "Japan",
        _ => true,
    }
}

/// The system whose cartridges are in this one's folder as well: a Game Boy
/// takes the black ones of the Game Boy Color, and that one all of its.
fn sister(folder: &str) -> Option<&'static str> {
    match folder {
        "gb" => Some("gbc"),
        "gbc" => Some("gb"),
        _ => None,
    }
}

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

/// LaunchBox's regions for a No-Intro / preference region word, the ones to
/// take first at the front. None: it is called the same there, if at all.
fn region_names(region: &str) -> Option<&'static [&'static [&'static str]]> {
    Some(match region {
        "USA" => &[&["North America", "United States"], &["Canada"]],
        // a game for all of Europe has pictures from any country of it: the
        // ones in English before the others
        "Europe" => &[
            &["Europe"],
            &["United Kingdom"],
            &["Australia", "Oceania"],
            &[
                "Germany",
                "France",
                "Spain",
                "Italy",
                "The Netherlands",
                "Netherlands",
                "Sweden",
                "Scandinavia",
                "Greece",
                "Portugal",
                "Finland",
                "Norway",
                "Denmark",
                "Russia",
                "Poland",
            ],
        ],
        "UK" => &[&["United Kingdom"]],
        "Netherlands" => &[&["The Netherlands", "Netherlands"]],
        "Australia" => &[&["Australia", "Oceania"]],
        "Brazil" => &[&["Brazil"], &["South America"]],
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
/// `platforms`: `id \t name|alternate|... \t region=file|... \t file|...
/// \t region=file|... \t file|...` (front boxes, title screens, photos of
/// the cartridge or disc, pictures of the game being played; the two kinds
/// of screen only for the platforms that [keeps_screens]). Games with none
/// of them are skipped. One element per line and escaped text make a line
/// reader safe.
/// Lines are decoded lossily, so one bad UTF-8 byte does not abort the
/// build. An error when no game at all is written.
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
    let mut plays: HashMap<String, Vec<String>> = HashMap::new(); // id -> the game being played
    let mut media: HashMap<String, Vec<(usize, String, String)>> = HashMap::new(); // id -> (in MEDIA, region, file)
    let mut section = "";
    let mut cur: HashMap<String, String> = HashMap::new();
    let mut read: u64 = 0;
    let mut bytes_line: Vec<u8> = Vec::new();
    loop {
        bytes_line.clear();
        let n = xml.read_until(b'\n', &mut bytes_line)?;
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
        // lossy, like Kotlin's reader: a bad byte becomes U+FFFD
        let line = String::from_utf8_lossy(&bytes_line);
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
                    } else if kind == "Screenshot - Gameplay" {
                        plays.entry(id).or_default().push(file);
                    } else if let Some(i) = MEDIA.iter().position(|m| *m == kind) {
                        media
                            .entry(id)
                            .or_default()
                            .push((i, region.unwrap_or_default(), file));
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
        // The screens are kept only where a sticker can be one: no other
        // system uses them, and a title-only duplicate must not make a
        // title ambiguous.
        let screens = keeps_screens(platform);
        let title = titles.get(id).filter(|_| screens);
        let play = plays.get(id).filter(|_| screens);
        let types = media_types(platform);
        let mut photos: Vec<&(usize, String, String)> = media
            .get(id)
            .into_iter()
            .flatten()
            .filter(|m| types.contains(&MEDIA[m.0]))
            .collect();
        photos.sort_by_key(|m| m.0); // the order within a type stays
        if front.is_none_or(Vec::is_empty)
            && title.is_none_or(Vec::is_empty)
            && play.is_none_or(Vec::is_empty)
            && photos.is_empty()
        {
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
        let play_str = play.map_or_else(String::new, |b| b.join("|"));
        let photo_str = photos
            .iter()
            .map(|(_, r, f)| format!("{r}={f}"))
            .collect::<Vec<_>>()
            .join("|");
        writeln!(w, "{id}\t{}\t{box_str}\t{title_str}\t{photo_str}\t{play_str}", clean.join("|"))?;
        *count.entry(platform.clone()).or_insert(0) += 1;
    }
    for w in writers.values_mut() {
        w.flush()?;
    }
    if count.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no games in the LaunchBox index",
        ));
    }
    std::fs::write(out_dir.join(LAYOUT), "")?;
    Ok(count)
}

/// A game in a platform index: its names, front boxes by region, title
/// screens, photos of its cartridge or disc by region, pictures of it
/// being played.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Game {
    pub id: String,
    pub names: Vec<String>,
    pub boxes: Vec<(String, String)>,
    pub titles: Vec<String>,
    pub media: Vec<(String, String)>,
    pub plays: Vec<String>,
}

/// One index file's lines; the ones of an older index (3 or 4 columns) too.
pub fn parse_index(text: &str) -> Vec<Game> {
    let by_region = |part: &str| -> Vec<(String, String)> {
        part.split('|')
            .filter_map(|rf| {
                rf.find('=')
                    .map(|i| (rf[..i].to_string(), rf[i + 1..].to_string()))
            })
            .collect()
    };
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 3 {
                return None;
            }
            let files = |i: usize| -> Vec<String> {
                parts.get(i).map_or_else(Vec::new, |p| p.split('|').filter(|s| !s.is_empty()).map(str::to_string).collect())
            };
            Some(Game {
                id: parts[0].to_string(),
                names: parts[1].split('|').map(str::to_string).collect(),
                boxes: by_region(parts[2]),
                titles: files(3),
                media: parts.get(4).map(|p| by_region(p)).unwrap_or_default(),
                plays: files(5),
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
    by_title: Vec<Titles>,
    /// for a title that no game has ([Lookup::near])
    by_loose_title: Vec<Titles>,
    by_loosest_title: Vec<Titles>,
    by_head: Vec<Titles>,
    /// the games of the folder's [sister]
    sister: Option<Box<Lookup>>,
}

/// a form of the title -> the platform's games (their places) that have it
type Titles = HashMap<String, Vec<usize>>;

impl Lookup {
    pub fn new(platforms: Vec<Vec<Game>>) -> Lookup {
        let by = |forms: &dyn Fn(&str) -> Vec<String>| -> Vec<Titles> {
            platforms
                .iter()
                .map(|games| {
                    let mut m = Titles::new();
                    for (i, g) in games.iter().enumerate() {
                        for k in g.names.iter().flat_map(|name| forms(name)) {
                            if !k.is_empty() {
                                let hits = m.entry(k).or_default();
                                if !hits.contains(&i) {
                                    hits.push(i);
                                }
                            }
                        }
                    }
                    m
                })
                .collect()
        };
        // (a demo disc begins like the game itself)
        let demo = |name: &str| boxart_match::title(name).split(' ').any(|w| w == "demo");
        Lookup {
            by_title: by(&keys),
            by_loose_title: by(&|name| vec![boxart_match::loose_title(name)]),
            by_loosest_title: by(&|name| vec![boxart_match::loosest_title(name)]),
            by_head: by(&|name| boxart_match::head(name).filter(|_| !demo(name)).into_iter().collect()),
            sister: None,
            platforms,
        }
    }

    /// The games of each platform in turn that have the title `k`.
    fn under<'a>(&'a self, titles: &'a [Titles], k: String) -> impl Iterator<Item = Vec<&'a Game>> + 'a {
        titles
            .iter()
            .zip(&self.platforms)
            .filter_map(move |(map, games)| map.get(&k).map(|hits| hits.iter().map(|i| &games[*i]).collect()))
    }

    /// The games of each platform in turn that are called `source`.
    fn called<'a>(&'a self, source: &str) -> impl Iterator<Item = Vec<&'a Game>> + 'a {
        keys(source).into_iter().flat_map(move |k| self.under(&self.by_title, k))
    }

    /// What to look `source` up by. A Pokémon game goes by its whole name:
    /// "Pokemon Blue" is another name of the Japanese one here, "Pokemon
    /// Yellow" nobody's. When nothing is called so, what else it may mean.
    fn readings(&self, source: &str) -> Vec<String> {
        let has = |name: &String| self.called(name).next().is_some();
        match boxart_match::pokemon_version(source).into_iter().chain([source.to_string()]).find(has) {
            Some(name) => vec![name],
            None => boxart_match::parts(source).into_iter().filter(has).collect(),
        }
    }

    /// The game called `source` that has the picture looked for (`has`), on
    /// the first platform that has one; none when [which] can't tell the
    /// platform's games of that title apart. `counts`: see there.
    fn ask(&self, source: &str, prefs: &[String], counts: fn(&Game) -> bool, has: fn(&Game) -> bool) -> Option<&Game> {
        for name in self.readings(source) {
            for hits in self.called(&name).filter(|hits| hits.iter().any(|g| counts(g))) {
                let game = which(hits, &name, prefs, counts)?;
                if has(game) {
                    return Some(game);
                } // else the next platform's
            }
        }
        None
    }

    /// The game called `source`, for its box front or, when none of that
    /// title has one, a picture of its screen. None when more than one on the
    /// same platform has it and [which] can't tell them apart.
    pub fn find(&self, source: &str, prefs: &[String]) -> Option<&Game> {
        let screen = |g: &Game| !g.titles.is_empty() || !g.plays.is_empty();
        self.ask(source, prefs, has_box, has_box).or_else(|| self.ask(source, prefs, screen, screen))
    }

    /// The game called `source` that has a photo of its cartridge or disc.
    /// A game of that title that has a box front only counts too: the photo
    /// may be of the other publisher's "Tetris".
    pub fn find_media(&self, source: &str, prefs: &[String]) -> Option<&Game> {
        self.ask(source, prefs, pictured, has_photo)
    }

    /// Does `name` say which game is meant? Not when a platform has two of
    /// that title and no tag of `name` is one's own.
    fn tells(&self, name: &str) -> bool {
        let readings = self.readings(name);
        if let (true, Some(sister)) = (readings.is_empty(), &self.sister) {
            return sister.tells(name);
        }
        let one = |n: &str, games: Vec<&Game>| {
            let fits: Vec<i32> = games.iter().map(|g| tag_fits(&same_names(g, n), n)).collect();
            let best = fits.iter().max().copied().unwrap_or(0);
            games.len() == 1 || best > 0 && fits.iter().filter(|f| **f == best).count() == 1
        };
        readings.iter().all(|n| self.called(n).all(|games| one(n, games)))
    }

    /// Is a game with such a picture called one of `names`?
    fn knows(&self, names: &[String], has: fn(&Game) -> bool) -> bool {
        let mut readings = names.iter().flat_map(|name| self.readings(name));
        readings.any(|name| self.called(&name).flatten().any(has))
    }

    /// For names that no game has: each platform's games whose title comes
    /// close to one of them, and that name: the title written another way
    /// ([boxart_match::loose_title]), or, only a guess (true), the title
    /// without its subtitle ([boxart_match::head]) or without an "and"
    /// ([boxart_match::loosest_title]).
    fn near<'a>(&'a self, names: &'a [String]) -> Option<(Vec<Vec<&'a Game>>, &'a String, bool)> {
        use boxart_match::{loose_title, loosest_title};
        names.iter().find_map(|name| {
            let forms: Vec<String> = std::iter::once(name.clone()).chain(boxart_match::parts(name)).collect();
            let under = |titles: &'a [Titles], form: fn(&str) -> String| {
                let hits = forms.iter().map(|n| (n, self.under(titles, form(n)).collect::<Vec<_>>()));
                hits.filter(|(_, hits)| !hits.is_empty()).collect::<Vec<_>>()
            };
            let hit = under(&self.by_loose_title, loose_title).into_iter().next().map(|(_, hits)| (hits, false));
            let hit = hit.or_else(|| under(&self.by_head, loose_title).into_iter().find(|(n, hits)| !self.goes_on(n, hits)).map(|(_, hits)| (hits, true)));
            let hit = hit.or_else(|| under(&self.by_loosest_title, loosest_title).into_iter().next().map(|(_, hits)| (hits, true)));
            hit.map(|(hits, guess)| (hits, name, guess))
        })
    }

    /// Does another game, with as many pictures as any of `hits`, go on after
    /// the title `name`, and not with a number? ("Ecco" may be "Ecco the
    /// Dolphin", and not "Ecco: The Tides of Time", the only one to have it
    /// before a subtitle.)
    fn goes_on(&self, name: &str, hits: &[Vec<&Game>]) -> bool {
        let title = format!("{} ", boxart_match::title(name));
        let known = hits.iter().flatten().map(|g| all_pictures(g)).max().unwrap_or(0);
        let other = |g: &&Game| all_pictures(g) >= known && !hits.iter().flatten().any(|h| h.id == g.id);
        let goes_on = |n: &String| {
            let end = [": ", " - "].iter().filter_map(|s| n.find(s)).min().unwrap_or(n.len());
            let main = boxart_match::title(&n[..end]);
            let next = main.strip_prefix(&title).and_then(|rest| rest.split(' ').next());
            next.is_some_and(|w| boxart_match::numeral(w).is_none() && !w.bytes().all(|b| b.is_ascii_digit()))
        };
        self.platforms.iter().flatten().filter(other).any(|g| g.names.iter().any(goes_on))
    }

    /// Is a game called one of `names`, whatever pictures it has, or nearly
    /// so? Not one that is only a guess ([Lookup::near]).
    fn sure(&self, names: &[String]) -> bool {
        self.knows(names, |_| true) || self.near(names).is_some_and(|(_, _, guess)| !guess)
    }

    /// The games that one of `names` may mean, the surest first, and the name
    /// each was found by. `find` gives the one that is called so, with the
    /// picture looked for (`has`). Only when nothing at all is called so, a
    /// title that comes close will do, if it is one alone. The folder's
    /// [sister] is asked for what the folder's own platforms don't know, or
    /// know only a demo of.
    fn games<'a>(
        &'a self,
        names: &'a [String],
        find: impl Fn(&'a Lookup, &str) -> Option<&'a Game>,
        has: fn(&Game) -> bool,
    ) -> Vec<(&'a Game, &'a String)> {
        let called = |l: &'a Lookup| -> Option<Vec<(&'a Game, &'a String)>> {
            let found: Vec<_> = names.iter().filter_map(|n| find(l, n).filter(|g| has(g)).map(|g| (g, n))).collect();
            (!found.is_empty() || l.knows(names, pictured)).then_some(found)
        };
        let sister = self.sister.as_deref();
        if let Some(found) = called(self) {
            // ("Pokémon Gold Version (Spaceworld 1997 Demo)" is for the Game
            // Boy, "Pokémon Gold Version" for the Color)
            let meant = |(g, name): &(&Game, &String)| !g.names.first().is_some_and(|n| not_sold(n)) || not_sold(name);
            let theirs = || sister.and_then(called).filter(|theirs| theirs.iter().any(meant));
            let only_demos = !found.is_empty() && !found.iter().any(meant);
            return only_demos.then(theirs).flatten().unwrap_or(found);
        }
        let near = if self.knows(names, |_| true) { None } else { self.near(names) };
        if let Some(found) = sister.and_then(called) {
            // (that game, or the one here that is called nearly so?)
            return if near.is_none() { found } else { Vec::new() };
        }
        if std::iter::once(self).chain(sister).any(|l| l.knows(names, |_| true)) {
            return Vec::new();
        }
        match near.or_else(|| sister?.near(names)) {
            Some((hits, name, _)) if hits.iter().all(|games| games.len() == 1) => {
                hits.into_iter().flatten().find(|g| has(g)).map(|g| (g, name)).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }
}

fn has_box(g: &Game) -> bool {
    !g.boxes.is_empty()
}

fn has_photo(g: &Game) -> bool {
    !g.media.is_empty()
}

/// has a box front or a photo of its cartridge or disc
fn pictured(g: &Game) -> bool {
    has_box(g) || has_photo(g)
}

/// how many pictures it has, of every kind: a well-known game has many
fn all_pictures(g: &Game) -> usize {
    g.boxes.len() + g.titles.len() + g.media.len() + g.plays.len()
}

/// A demo, a prototype or a hack, by the name's (...) tags.
fn not_sold(name: &str) -> bool {
    let is = |w: &str| ["demo", "beta", "proto", "prototype", "hack"].contains(&w);
    boxart_match::tags(name).iter().any(|t| t.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(is))
}

/// The regions a name's (...) tags say, the ways LaunchBox's users write
/// them: "(Japan)", "(US Version)", "(NA/Europe)", "(Famicom Version)"; not
/// the publisher in "(Telegames USA)".
fn said_regions(name: &str) -> Vec<&'static str> {
    let region = |word: &str| match word {
        "usa" | "us" | "na" | "america" | "american" => Some("USA"),
        "japan" | "jp" | "japanese" | "famicom" => Some("Japan"),
        "europe" | "eu" | "european" | "pal" => Some("Europe"),
        "australia" | "australian" => Some("Australia"),
        "brazil" | "brazilian" => Some("Brazil"),
        "korea" | "korean" => Some("Korea"),
        _ => None,
    };
    let mut out = Vec::new();
    for tag in boxart_match::tags(name) {
        let tag = tag.to_lowercase();
        let words = || tag.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !["north", "version"].contains(w));
        if words().all(|w| region(w).is_some()) {
            out.extend(words().filter_map(region));
        }
    }
    out
}

/// The game's names that are the title `source`.
fn same_names<'a>(g: &'a Game, source: &str) -> Vec<&'a String> {
    let wanted = keys(source);
    g.names.iter().filter(|n| keys(n).iter().any(|k| wanted.contains(k))).collect()
}

/// Is a (...) tag of `source` one of these names' too? 2: yes, 1: another
/// that names the same maker, 0: no.
fn tag_fits(names: &[&String], source: &str) -> i32 {
    let small = |n: &str| boxart_match::tags(n).iter().map(|t| t.to_lowercase()).collect::<Vec<_>>();
    let (theirs, own): (Vec<String>, _) = (names.iter().flat_map(|n| small(n)).collect(), small(source));
    if theirs.iter().any(|t| own.contains(t)) {
        2
    } else if theirs.iter().any(|a| own.iter().any(|b| same_maker(a, b))) {
        1
    } else {
        0
    }
}

/// Of the games of one title on a platform, the one the dump's name means.
/// LaunchBox has hacks, prototypes and other publishers' games under the
/// title of a famous one ("Tetris (Tengen)", "Chrono Trigger+", "Pokémon
/// Crystal Version (Emu Edition)" as another name of a hack). What counts,
/// in this order: a tag of the dump's name in the game's, the region, and
/// how the title is spelled, as the game's main name first. Between equals
/// it is the only one with pictures from the dump's region, one with many
/// times the pictures of the others (the known one), the only one written
/// just so ("The Sentinel", not "Sentinel"), or the only one that has the
/// picture looked for at all (`counts`); else None: they can't be told
/// apart.
fn which<'a>(hits: Vec<&'a Game>, source: &str, prefs: &[String], counts: fn(&Game) -> bool) -> Option<&'a Game> {
    if hits.len() < 2 {
        return hits.first().copied();
    }
    let close = boxart_match::close_title(source);
    let own = boxart_match::regions(source);
    let mut regions = own.clone();
    regions.extend(own.iter().filter_map(|r| parent(r)).map(str::to_string));
    if regions.is_empty() {
        regions.extend(prefs.first().cloned());
    }
    let plain = |n: &str| boxart_match::tags(n).is_empty();
    let same = |n: &str| plain(n) && boxart_match::close_title(n) == close;
    let known = hits.iter().any(|g| pictured(g) && same_names(g, source).iter().any(|n| same(n)));
    let score = |g: &Game| {
        let called = same_names(g, source);
        let tag = tag_fits(&called, source);
        let said: Vec<&str> = called.iter().flat_map(|n| said_regions(n)).collect();
        let region = if said.iter().any(|r| regions.iter().any(|x| x == r)) {
            1
        } else if said.is_empty() || called.iter().any(|n| plain(n)) {
            0
        } else {
            -1 // another region's
        };
        // "Pokémon Red++" is a hack of "Pokémon Red", not the same title
        let plus = |n: &str| boxart_match::close_title(n).contains('+') != close.contains('+');
        let main = g.names.first().filter(|n| called.contains(n));
        let spelled = match main {
            Some(n) if same(n) => 3,
            Some(n) if plus(n) => 0,
            // ("King's Valley II (Game Edit Contest)", of which there is only a
            // screen, is not meant when a known game is called so too)
            Some(n) if !pictured(g) && !plain(n) && known => 0,
            Some(_) => 2,
            None if called.iter().any(|n| same(n)) => 1,
            None => 0,
        };
        (tag, region, spelled)
    };
    let best = hits.iter().map(|g| score(g)).max()?;
    let mut top: Vec<&Game> = hits.into_iter().filter(|g| score(g) == best).collect();
    let pictures = |g: &Game| g.boxes.len() + g.media.len();
    top.sort_by_key(|g| std::cmp::Reverse(pictures(g)));
    if let [one] = top[..] {
        return Some(one);
    }
    let only = |is: &dyn Fn(&Game) -> bool| {
        let mut games = top.iter().filter(|g| is(g));
        games.next().filter(|_| games.next().is_none()).copied()
    };
    let from = |r: &str| {
        let r = match r {
            "North America" | "United States" => "USA",
            "United Kingdom" => "UK",
            r => r,
        };
        regions.iter().any(|x| x == r) || parent(r).is_some_and(|p| own.iter().any(|x| x == p))
    };
    let spelling = boxart_match::spelling(source);
    // a file that says who made it is none of games that are not said to be
    // theirs
    let any = best.0 > 0 || !says_maker(source);
    // is it their main title? Of an other name the regions tell too little:
    // "Mickey Mouse (Europe)" is Crazy Castle 2, not the first one
    let main = best.2 > 1;
    only(&|g| any && main && g.boxes.iter().chain(&g.media).any(|(r, _)| from(r)))
        .or_else(|| Some(top[0]).filter(|one| pictures(one) >= 4 * pictures(top[1]).max(1)))
        .or_else(|| only(&|g| boxart_match::spelling(&g.names[0]) == spelling))
        .or_else(|| only(&|g| any && counts(g)))
}

/// Do two (...) tags name the same maker? File names have them shorter or
/// longer than LaunchBox: "(Imagine)" is its "(Imagine Software)", "(CP Verlag
/// - Magic Disk 64)" its "(CP Verlag)".
fn same_maker(a: &str, b: &str) -> bool {
    let begins = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric));
    match (maker(a), maker(b)) {
        (Some(x), Some(y)) => begins(a, b) || begins(b, a) || x.iter().any(|w| y.contains(w)),
        _ => false,
    }
}

/// Does a file's name say who made the game? TOSEC has it behind the year,
/// "(1987)(Imagine)", others before the region, "(Imagine) (Europe)". What
/// stands elsewhere may be anything: "(Japan) (Translated En)".
fn says_maker(source: &str) -> bool {
    let tags = boxart_match::tags(source);
    let year = |t: &str| t.starts_with("19") || t.starts_with("20");
    let region = |t: &str| t.split(", ").any(|w| boxart_match::REGIONS.contains(&w));
    let one = |t: &str| maker(&t.to_lowercase()).is_some();
    tags.windows(2).any(|t| year(&t[0]) && one(&t[1])) || tags.get(1).is_some_and(|t| region(t)) && one(&tags[0])
}

/// The words of a (...) tag that may tell who made the game, but the common
/// ones; None for a tag that says something else: a region, a year, a disk.
fn maker(tag: &str) -> Option<Vec<&str>> {
    const COMMON: &[&str] = &[
        "and", "arcade", "collection", "company", "compilation", "computer", "computers", "computing", "console", "edition",
        "editoriale", "entertainment", "games", "group", "inc", "ltd", "publications", "publishing", "soft", "software",
        "the", "translated", "verlag", "version",
    ];
    const OTHER: &[&str] = &["beta", "demo", "disc", "disk", "part", "proto", "prototype", "rev", "sample", "side", "tape", "unl"];
    let words: Vec<&str> = tag.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).collect();
    let region = |w: &str| boxart_match::REGIONS.iter().any(|r| r.to_lowercase() == w);
    if words.iter().all(|w| w.starts_with(|c: char| c.is_ascii_digit())) || OTHER.contains(&words[0]) || tag.split(", ").any(region) {
        return None;
    }
    Some(words.into_iter().filter(|w| !COMMON.contains(w)).collect())
}

/// Pictures by region, the best first: the dump's own region (from its
/// name's tags; of several the one that is first in `prefs`), then `prefs`,
/// then World, then any.
fn best_first<'a>(pics: &'a [(String, String)], source: &str, prefs: &[String]) -> Vec<&'a (String, String)> {
    let mut own = boxart_match::regions(source);
    // a worldwide release is "(Japan, USA)", whoever it is for
    own.sort_by_key(|r| prefs.iter().position(|p| p == r || parent(p) == Some(r)).unwrap_or(prefs.len()));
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
    // the user's country, for a game of all of Europe
    let home = prefs.first().filter(|p| parent(p) == Some("Europe"));
    let mut out: Vec<&(String, String)> = Vec::new();
    let mut add = |region: &str| match region_names(region) {
        Some(steps) => steps.iter().for_each(|names| take(pics, &mut out, &|r| names.contains(&r))),
        None => take(pics, &mut out, &|r| r == region),
    };
    for r in &wanted {
        if let Some(home) = home.filter(|_| r == "Europe") {
            add(home);
        }
        add(r);
    }
    take(pics, &mut out, &str::is_empty);
    take(pics, &mut out, &|_| true);
    out
}

/// The pictures of `of` these regions, behind the ones taken already.
fn take<'a>(pics: &'a [(String, String)], out: &mut Vec<&'a (String, String)>, of: &dyn Fn(&str) -> bool) {
    for p in pics {
        if of(&p.0) && !out.contains(&p) {
            out.push(p);
        }
    }
}

/// The front box to use.
pub fn pick_box(game: &Game, source: &str, prefs: &[String]) -> Option<String> {
    best_first(&game.boxes, source, prefs).first().map(|(_, f)| f.clone())
}

fn dir_nonempty(path: &Path) -> bool {
    path.is_dir()
        && std::fs::read_dir(path)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
}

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

fn remove_tree(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else if path.exists() {
        std::fs::remove_file(path)
    } else {
        Ok(())
    }
}

fn index_old(index: &Path) -> PathBuf {
    index.with_file_name("index.old")
}

/// A crash between the two renames of [swap_index] can leave the index
/// only in `index.old`: put it back.
fn restore_old_index(index: &Path) {
    let old = index_old(index);
    if !index.exists() && old.exists() {
        let _ = std::fs::rename(&old, index);
    }
}

/// `index.new` in place of `index`, crash-safe: index -> index.old,
/// index.new -> index, then index.old is removed; if the second rename
/// fails, index.old is renamed back.
fn swap_index(tmp: &Path, index: &Path) -> io::Result<()> {
    let old = index_old(index);
    if index.exists() {
        // a leftover from a crash after an earlier successful swap
        if old.exists() {
            remove_tree(&old)?;
        }
        std::fs::rename(index, &old)?;
    }
    match std::fs::rename(tmp, index) {
        Ok(()) => {
            if old.exists() {
                let _ = remove_tree(&old);
            }
            Ok(())
        }
        Err(e) => {
            if old.exists() {
                let _ = std::fs::rename(&old, index);
            }
            Err(e)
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

/// Is there an index of this version's [LAYOUT], with the photos of the
/// cartridges?
pub fn has_photos(cache: &Path) -> bool {
    cache.join("launchbox").join("index").join(LAYOUT).is_file()
}

/// Makes sure the LaunchBox index exists, is of this version's [LAYOUT]
/// and at most a month old: downloads Metadata.zip (skipped when
/// unchanged) and reads it into per-platform indexes, then deletes it.
/// Err, with the reason: it failed (or was stopped), and there is no older
/// index of this layout to go on with. With `download` false
/// (the start of a single-game scrape) an existing index is used as it is
/// -- stale or not -- and with none there is no download at all. A `cancel`
/// already set on entry returns at once, without any request.
pub async fn ensure(
    net: &net::Net,
    cache: &Path,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
    download: bool,
) -> Result<(), String> {
    use super::net::Fetched;
    let dir = cache.join("launchbox");
    let index = dir.join("index");
    let stamp = dir.join("metadata.lastmodified");
    restore_old_index(&index);
    let current = has_photos(cache);
    if cancel.load(Ordering::SeqCst) || !download {
        return if dir_nonempty(&index) { Ok(()) } else { Err("it is not on this computer".into()) };
    }
    if current && stamp_fresh(&stamp) {
        return Ok(());
    }
    let zip = dir.join("Metadata.zip");
    let result: Result<(), String> = async {
        let _ = std::fs::create_dir_all(&dir);
        progress("Downloading the LaunchBox database...".to_string());
        let ims = if current { stamp_text(&stamp) } else { None };
        let fetched = match net
            .download_to(
                METADATA_URL,
                &zip,
                ims.as_deref(),
                if current { &net::BIG_BRIEF } else { &net::BIG },
                &|done: u64, total: Option<u64>| {
                    progress(format!("Downloading the LaunchBox database: {}", net::megabytes(done, total)));
                },
                cancel,
            )
            .await
        {
            Ok(f) => f,
            Err(e) => return Err(e.to_string()),
        };
        let last_modified = match fetched {
            Fetched::NotModified => {
                touch_stamp(&stamp);
                return Ok(());
            }
            Fetched::Done { last_modified } => last_modified,
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(stopped().to_string());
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
                    return Err(stopped().to_string());
                }
                match swap_index(&tmp, &index) {
                    Ok(()) => {
                        let _ = std::fs::write(&stamp, last_modified.as_deref().unwrap_or(""));
                        Ok(())
                    }
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&tmp);
                        Err(net::unusable("LaunchBox", &e))
                    }
                }
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                Err(net::unusable("LaunchBox", &e))
            }
        }
    }
    .await;
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_file(dir.join("Metadata.zip.part"));
    if current { Ok(()) } else { result }
}

/// Per scrape run: a folder's platforms' indexes are loaded once, on
/// first use (one [OnceLock] per folder, so concurrent callers share a
/// single load; the caller runs [Session::image_url_for] off the async
/// workers, in `spawn_blocking`). Owns its cache path only.
type FolderLookup = Arc<OnceLock<Option<Arc<Lookup>>>>;

pub struct Session {
    cache: PathBuf,
    lookups: Mutex<HashMap<String, FolderLookup>>,
}

impl Session {
    pub fn new(cache: PathBuf) -> Session {
        Session {
            cache,
            lookups: Mutex::new(HashMap::new()),
        }
    }

    /// The index is a new one: it is read when it is needed next.
    pub fn forget(&self) {
        self.lookups.lock().unwrap().clear();
    }

    fn lookup(&self, folder: &str) -> Option<Arc<Lookup>> {
        let cell = {
            let mut map = self.lookups.lock().unwrap();
            map.entry(folder.to_string())
                .or_insert_with(|| Arc::new(OnceLock::new()))
                .clone()
        };
        cell.get_or_init(|| self.load(folder)).clone()
    }

    fn load(&self, folder: &str) -> Option<Arc<Lookup>> {
        let dir = self.cache.join("launchbox").join("index");
        let read = |folder: &str| -> Option<Lookup> {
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
            (!lists.is_empty()).then(|| Lookup::new(lists))
        };
        let mut lookup = read(folder)?;
        lookup.sister = sister(folder).and_then(read).map(Box::new);
        Some(Arc::new(lookup))
    }

    /// Has LaunchBox a game that is called one of `names`, or nearly so?
    pub fn knows(&self, folder: &str, names: &[String]) -> bool {
        self.lookup(folder).is_some_and(|l| l.knows(names, |_| true) || l.near(names).is_some())
    }

    /// What it has for these names may be another game's: no game is called
    /// one of them.
    pub fn guess(&self, folder: &str, names: &[String]) -> bool {
        self.lookup(folder).is_some_and(|l| !l.sure(names) && !l.sister.as_ref().is_some_and(|l| l.sure(names)))
    }

    /// Of the names of a game that the user picked by hand, those that say
    /// which one it is: of two that are called "Tetris" here, any may be it.
    pub fn telling(&self, folder: &str, mut names: Vec<String>) -> Vec<String> {
        if let Some(lookup) = self.lookup(folder) {
            names.retain(|n| lookup.tells(n));
        }
        names
    }

    /// The image URL for a game: `names_to_try` in order (the identified
    /// canonical names, then the file's stem); the name that matched is
    /// the `source` for [pick_box]. A title screen for [Kind::Title]
    /// (the arcade boards), a front box otherwise. A name that matches
    /// a game with no usable picture does not end the search: the next
    /// name is tried.
    pub fn image_url_for(
        &self,
        folder: &str,
        names_to_try: &[String],
        kind: Kind,
        prefs: &[String],
    ) -> Option<String> {
        let lookup = self.lookup(folder)?;
        let has: fn(&Game) -> bool = match kind {
            Kind::Box => has_box,
            Kind::Title => |g| !g.titles.is_empty(),
            Kind::Play => |g| !g.plays.is_empty(),
        };
        let games = lookup.games(names_to_try, |l, name| match kind {
            Kind::Box => l.find(name, prefs),
            _ => l.ask(name, prefs, has, has),
        }, has);
        for (game, name) in games {
            let file = match kind {
                Kind::Box => pick_box(game, name, prefs),
                Kind::Title => game.titles.first().cloned(),
                Kind::Play => game.plays.first().cloned(),
            };
            if let Some(file) = file {
                return Some(image_url(&file));
            }
        }
        None
    }

    /// The URLs of the pictures of the game's cartridge or disc, the best
    /// first, for the first of `names_to_try` that has any.
    pub fn media_urls(&self, folder: &str, names_to_try: &[String], prefs: &[String]) -> Vec<String> {
        let Some(lookup) = self.lookup(folder) else {
            return Vec::new();
        };
        for (game, name) in lookup.games(names_to_try, |l, name| l.find_media(name, prefs), has_photo) {
            let urls: Vec<String> = best_first(&game.media, name, prefs)
                .into_iter()
                .filter(|(r, _)| same_media(folder, r))
                .map(|(_, f)| image_url(f))
                .collect();
            if !urls.is_empty() {
                return urls;
            }
        }
        Vec::new()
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
            "<Game>",
            "<DatabaseID>5</DatabaseID>",
            "<Platform>Nintendo Entertainment System</Platform>",
            "<Name>Super Mario Bros.</Name>",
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
            // title screen only, off Arcade: not kept (id 5 would
            // otherwise make "Super Mario Bros." ambiguous)
            "<GameImage>",
            "<DatabaseID>5</DatabaseID>",
            "<Type>Screenshot - Game Title</Type>",
            "<FileName>Images/title/mario5.png</FileName>",
            "</GameImage>",
            // title screen for a boxed NES game: not kept off Arcade
            "<GameImage>",
            "<DatabaseID>2</DatabaseID>",
            "<Type>Screenshot - Game Title</Type>",
            "<FileName>Images/title/tom.png</FileName>",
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
        // still 2: the title-only NES duplicate (id 5) is not kept off Arcade
        assert_eq!(counts.get("Nintendo Entertainment System"), Some(&2));
        assert_eq!(counts.get("Arcade"), Some(&1)); // title screen only, still kept
        let nes = std::fs::read_to_string(dir.join("Nintendo_Entertainment_System.tsv")).unwrap();
        let nes_games = parse_index(&nes);
        assert_eq!(nes_games.len(), 2);
        let mario = nes_games.iter().find(|g| g.id == "1").unwrap();
        assert!(mario.names.iter().any(|n| n == "Super Mario Brothers"));
        // title screens are an Arcade column: NES games carry none here
        assert!(nes_games.iter().all(|g| g.titles.is_empty()));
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
            lookup.find("Super Mario Brothers", &[]).map(|g| g.id.as_str()),
            Some("1")
        );
        assert_eq!(
            lookup.find("Tom and Jerry", &[]).map(|g| g.id.as_str()),
            Some("2")
        ); // &amp; -> "and"
        assert!(lookup.find("Unwanted Game", &[]).is_none());
        // the title-only NES duplicate was dropped at build time
        assert_eq!(
            lookup.find("Super Mario Bros.", &[]).map(|g| g.id.as_str()),
            Some("1")
        );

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
        assert!(lookup.find("Tetris", &[]).is_none()); // ambiguous on one platform
        assert_eq!(lookup.find("Solo", &[]).map(|g| g.id.as_str()), Some("3"));
        // an out-of-range numeric entity is kept as-is
        assert_eq!(
            unescape("a &#999999999; b &#xD800; &amp;"),
            "a &#999999999; b &#xD800; &"
        );
    }

    /// Games of LaunchBox that share a title, and the one a dump's name means.
    #[test]
    fn games_of_one_title() {
        let l = Lookup::new(vec![parse_index(
            "1\tChrono Trigger\t=a|=b\t\t=c\n2\tChrono Trigger+\t=d\n\
             3\tTetris\t=a|=b\t\t=c\n4\tTetris: The Soviet Mind Game|Tetris (Tengen)\t=d\t\t=e\n5\tTetris (Bullet-Proof Software)\t=f\t\t=g\n\
             6\tStar Wars|Star Wars (Europe)\t=a\t\t=b\n7\tStar Wars (Japan)|Star Wars (Namco)\t=c\t\t=d\n\
             8\tPokémon Crystal Version\t=a\t\t=b\n9\tPokémon: Emu Edition|Pokémon Crystal Version (Emu Edition)\t=c\n\
             10\tSuper Mario Bros. 2\t=a\t\t=b\n11\tThe Lost Levels|Super Mario Bros. 2\t=c\t\t=d\n12\tSuper Mario Bros. -2\t=e\t\t=f\n\
             13\tFootball|Football (Atari)\t=a\t\t=b\n14\tChallenge Football|Football (Telegames USA)\t=c\t\t=d\n\
             15\tKing's Field (US)\t=a\t\t=b\n16\tKing's Field (JP)|King's Field\t=c\t\t=d\n\
             17\tPunch-Out!! (1987)\t=a\t\t=b\n18\tPunch-Out!! (1990)\t=c\t\t=d\n\
             19\tPokémon Ruby Version\t=a|=b|=c\t\t=d\n20\tPokémon: Ruby Version\t=e\n",
        )]);
        let is = |source: &str, prefs: &str| {
            let prefs = [prefs.to_string()];
            let game = l.find_media(source, &prefs).map(|g| g.id.as_str());
            assert_eq!(l.find(source, &prefs).map(|g| g.id.as_str()), game, "{source}");
            game
        };
        assert_eq!(is("Chrono Trigger (USA)", "USA"), Some("1"));
        assert_eq!(is("Tetris (USA)", "USA"), Some("3"));
        assert_eq!(is("Tetris (USA) (Tengen) (Unl)", "USA"), Some("4"));
        assert_eq!(is("Star Wars (USA)", "USA"), Some("6"));
        assert_eq!(is("Star Wars (Japan)", "USA"), Some("7"));
        assert_eq!(is("Pokemon - Crystal Version (USA, Europe) (Rev A)", "USA"), Some("8"));
        assert_eq!(is("Super Mario Bros. 2 (USA)", "USA"), Some("10"));
        assert_eq!(is("Football", "USA"), Some("13"));
        // without a region in the file's name, the preferred one
        assert_eq!(is("King's Field (Japan)", "USA"), Some("16"));
        assert_eq!(is("King's Field", "USA"), Some("15"));
        assert_eq!(is("King's Field", "Japan"), Some("16"));
        // many times the pictures: the known one; else no guess
        assert_eq!(is("Pokemon - Ruby Version (USA, Europe)", "USA"), Some("19"));
        assert_eq!(is("Punch-Out!! (USA)", "USA"), None);
    }

    /// Games as LaunchBox has them: its number, the names, the regions of
    /// the box fronts and of the photos ("-": a picture without one).
    fn games(of: &[(u32, &str, &str, &str)]) -> Vec<Game> {
        let pics = |regions: &str| {
            let one = |r: &str| (if r == "-" { String::new() } else { r.to_string() }, format!("{r}.png"));
            regions.split(", ").filter(|r| !r.is_empty()).map(one).collect::<Vec<_>>()
        };
        let game = |(id, names, boxes, photos): &(u32, &str, &str, &str)| Game {
            id: id.to_string(),
            names: names.split('|').map(str::to_string).collect(),
            boxes: pics(boxes),
            titles: Vec::new(),
            media: pics(photos),
            plays: Vec::new(),
        };
        of.iter().map(game).collect()
    }

    /// The numbers of the games that a scrape tries for these names.
    fn tried(l: &Lookup, names: &[&str], prefs: &str) -> Vec<u32> {
        let (names, prefs): (Vec<String>, _) = (names.iter().map(|n| n.to_string()).collect(), [prefs.to_string()]);
        let photos = l.games(&names, |l, n| l.find_media(n, &prefs), has_photo);
        let boxes = l.games(&names, |l, n| l.find(n, &prefs), has_box);
        let mut out: Vec<u32> = photos.iter().chain(&boxes).map(|(g, _)| g.id.parse().unwrap()).collect();
        out.dedup();
        out
    }

    #[test]
    fn two_titles_in_one() {
        let aes = games(&[
            (744, "Samurai Shodown|Samurai Shodown I|Samurai Spirits", "Japan, North America", "North America, -"),
            (18829, "Art of Fighting|Ryuuko no Ken", "Japan, North America", "Japan, North America"),
        ]);
        let mvs = games(&[(38083, "Metal Slug: Super Vehicle-001|Hero", "", "Japan, North America")]);
        let l = Lookup::new(vec![aes, mvs]);
        assert_eq!(tried(&l, &["Samurai Shodown / Samurai Spirits (NGM-045)"], "USA"), [744]);
        assert_eq!(tried(&l, &["Art of Fighting / Ryuuko no Ken (NGM-044 ~ NGH-044)"], "USA"), [18829]);
        // the second one, if there is no first; not when it is one word
        assert_eq!(tried(&l, &["Samurai Tamashii / Samurai Spirits"], "USA"), [744]);
        assert!(tried(&l, &["The King of Fighters 2004 Plus / Hero (The King of Fighters 2003 bootleg)"], "USA").is_empty());
        let atari = Lookup::new(vec![games(&[(5299, "Breakout|Breakaway IV", "North America, Europe", "North America")])]);
        assert_eq!(tried(&atari, &["Breakout ~ Breakaway IV (USA)"], "USA"), [5299]);
        // the double title itself, where LaunchBox has it so
        let l = Lookup::new(vec![games(&[(1, "Golf / Tennis", "", "-"), (2, "Golf", "", "-")])]);
        assert_eq!(tried(&l, &["Golf / Tennis (USA)"], "USA"), [1]);
    }

    #[test]
    fn a_title_that_comes_close() {
        let psx = Lookup::new(vec![games(&[
            (515, "Crash Bandicoot: Warped|Crash Bandicoot 3: Warped", "Japan, North America", "North America, Japan"),
            (9337, "Spyro 2: Ripto's Rage!|Spyro 2: Gateway to Glimmer", "Europe, North America", "North America, Europe"),
            (419536, "Spyro 2: Ripto's Rage and CTR: Crash Team Racing Demo Disc", "North America", "North America"),
            (8350, "Tenchu: Stealth Assassins", "Europe, Japan, North America", "Japan, Europe"),
            (162174, "Tenchu: Shinobi Hyakusen", "Japan", "Japan"),
            (10250, "Tenchu 2: Birth of the Stealth Assassins", "Japan, North America", "Europe"),
        ])]);
        // without the subtitle, where one game alone begins so
        assert_eq!(tried(&psx, &["Crash Bandicoot 3"], "USA"), [515]);
        assert_eq!(tried(&psx, &["Crash Bandicoot III CD1"], "USA"), [515]);
        assert_eq!(tried(&psx, &["Tenchu II (Europe)"], "USA"), [10250]);
        assert!(tried(&psx, &["Tenchu"], "USA").is_empty());
        // (a demo is not the game)
        assert_eq!(tried(&psx, &["Spyro 2"], "USA"), [9337]);
        // never another subtitle, never a longer title
        assert!(tried(&psx, &["Tenchu 2 - Bird of Prey"], "USA").is_empty());
        assert!(tried(&psx, &["Spyro"], "USA").is_empty());

        let md = Lookup::new(vec![games(&[
            (694, "Streets of Rage 2|Bare Knuckle II: Shitou e no Requiem", "North America, Europe", "Europe, Japan"),
            (173808, "Sonic 2: Aluminium Edition", "", "North America"),
            (142, "Sonic the Hedgehog 2", "Europe", "Japan"),
            (3, "The Jungle Book", "", ""),
        ])]);
        assert_eq!(tried(&md, &["Streets of Rage II (World)"], "USA"), [694]);
        assert_eq!(tried(&md, &["Sonic 2"], "USA"), [173808]);
        // only when none of the names is known: ScreenScraper's says it is
        // another game
        assert_eq!(tried(&md, &["Sonic 2", "Sonic the Hedgehog 2"], "USA"), [142]);
        // so does a game that is known, but without a picture
        assert!(tried(&md, &["Sonic 2", "The Jungle Book"], "USA").is_empty());
        // another one goes on after the title, and is as well known
        let ecco = |dolphin: &str| Lookup::new(vec![games(&[(4354, "Ecco: The Tides of Time|Ecco the Dolphin II", "Japan, Europe", "Japan"), (2900, "Ecco the Dolphin", dolphin, "Europe")])]);
        assert!(tried(&ecco("Japan, Europe"), &["Ecco"], "USA").is_empty());
        assert_eq!(tried(&ecco("Japan"), &["Ecco (USA)"], "USA"), [4354]);
        // a title in two scripts
        assert_eq!(tried(&md, &["怒之铁拳 Streets of Rage 2"], "USA"), [694]);
        // without the subtitle it is a guess, the window says so; a number
        // that is written another way is none
        let sure = |l: &Lookup, name: &str| l.sure(&[name.to_string()]);
        assert!(!sure(&psx, "Crash Bandicoot 3") && !sure(&md, "Sonic 2") && !sure(&md, "Contra"));
        assert!(sure(&psx, "Crash Bandicoot 3 - Warped (USA)") && sure(&md, "Streets of Rage II (World)"));
        // and so it is without the "and", after everything else
        let and = Lookup::new(vec![games(&[
            (139875, "Lion and the King", "Europe, Germany", "Europe"),
            (19534, "Disney's The Lion King: Simba's Mighty Adventure", "Spain, North America", "Europe"),
            (6288, "The Ren & Stimpy Show: Veediots!", "Oceania", "Europe"),
        ])]);
        assert_eq!(tried(&and, &["The Lion King"], "USA"), [19534]);
        assert_eq!(tried(&and, &["Lion & the King (Europe)"], "USA"), [139875]);
        assert_eq!(tried(&and, &["Ren Stimpy Show - Veediots"], "USA"), [6288]);
        assert!(!sure(&and, "The Lion King") && !sure(&and, "Ren Stimpy Show - Veediots") && sure(&and, "Lion n the King"));
    }

    #[test]
    fn games_of_one_title_by_region_and_maker() {
        let nes = Lookup::new(vec![games(&[
            (219076, "Punch-Out!! (1990)|Punch-Out!! Featuring Mr. Dream", "North America", "Europe, North America"),
            (98433, "Punch-Out!! (1987)|Punch Out!! Gold Edition", "Japan", "Japan, Asia"),
            (1424, "Tetris|Tetris Nintendo", "Australia, North America", "North America"),
            (25703, "Tetris: The Soviet Mind Game|Tetris (Tengen)", "North America", "North America"),
            (248844, "Ms. Pac-Man (Tengen)", "North America", "North America"),
            (2820, "Ms. Pac-Man (Namco)", "North America", "North America"),
        ])]);
        // the one with pictures from there
        assert_eq!(tried(&nes, &["Punch-Out!! (USA)"], "Japan"), [219076]);
        assert_eq!(tried(&nes, &["Punch-Out!! (Europe)"], "Japan"), [219076]);
        assert_eq!(tried(&nes, &["Punch-Out!! (Japan) (Gold Edition)"], "USA"), [98433]);
        assert_eq!(tried(&nes, &["Punch-Out!!"], "USA"), [219076]);
        assert!(tried(&nes, &["Ms. Pac-Man (USA)"], "USA").is_empty());
        // (of games that have it as another name it says too little)
        let gb = Lookup::new(vec![games(&[
            (18336, "The Bugs Bunny Crazy Castle|Mickey Mouse", "Japan, North America, Germany, Europe", "North America, North America"),
            (18328, "The Bugs Bunny Crazy Castle 2|Hugo|Mickey Mouse", "North America, Japan, Japan", "Brazil, North America"),
        ])]);
        assert!(tried(&gb, &["Mickey Mouse (Europe)"], "Europe").is_empty());
        let cpc = Lookup::new(vec![games(&[
            (211123, "Renegade (Kuma Computers)", "Europe", "Europe"),
            (28300, "Renegade (Imagine Software)", "Europe, United Kingdom, Spain", "Europe, Spain"),
            (1, "Frogger (Parker Brothers)", "North America", ""),
            (2, "Frogger (Sega)", "", "Spain"),
        ])]);
        // LaunchBox writes the maker's name out
        assert_eq!(tried(&cpc, &["Renegade (1987)(Imagine)"], "Europe"), [28300]);
        assert_eq!(tried(&cpc, &["Renegade (1985)(Kuma)"], "Europe"), [211123]);
        assert!(tried(&cpc, &["Renegade (1986)(Taito Computers)"], "Europe").is_empty());
        // made by none of them: the region doesn't make it one of theirs
        assert_eq!(tried(&cpc, &["Frogger (Spain)"], "Europe"), [2]);
        assert!(tried(&cpc, &["Frogger (Sierra) (Spain)"], "Europe").is_empty());
        let c64 = Lookup::new(vec![games(&[
            (152627, "Gotcha¡|Gotcha!", "Europe", ""),
            (152630, "Gotcha!(Doug Smoak)|Gotcha|Money Grabber", "North America", "Norway"),
        ])]);
        assert_eq!(tried(&c64, &["Gotcha! (Europe)"], "USA"), [152627]);
        let zx = Lookup::new(vec![games(&[
            (103427, "The Sentinel", "Europe", "Europe"),
            (463976, "Sentinel", "Europe", "Europe"),
        ])]);
        assert_eq!(tried(&zx, &["Sentinel, The (Europe)"], "USA"), [103427]);
        assert_eq!(tried(&zx, &["Sentinel (Europe)"], "USA"), [463976]);
        // a game with a mere screen of it, and a tag that the file does not have
        let mut msx = games(&[
            (118562, "Ouke no Tani: El Giza no Fuuin|King's Valley II", "Japan", "Japan"),
            (209095, "King's Valley II (Game Edit Contest)", "", ""),
        ]);
        msx[1].titles.push("title.png".into());
        let msx = Lookup::new(vec![msx]);
        assert_eq!(tried(&msx, &["King's Valley II (Japan)"], "USA"), [118562]);
        assert!(tried(&msx, &["King's Valley II (Game Edit Contest) (Japan)"], "USA").is_empty());
        assert!(same_maker("imagine", "imagine software") && same_maker("cp verlag - magic disk 64", "cp verlag"));
        assert!(same_maker("telegames usa", "telegames") && !same_maker("hi-tec software", "software projects"));
        assert!(!same_maker("arcade time & fun", "tini arcade") && !same_maker("gold edition", "limited edition") && !same_maker("disc 1", "disc 2") && !same_maker("rev a", "rev b"));
        for tag in ["europe", "usa, europe", "1987", "1987-05-12", "side a", "disc 1 of 2", "unl", "en,fr,de", "rev 1"] {
            assert_eq!(maker(tag), None, "{tag}");
        }
        for name in ["Renegade (1987)(Imagine)[a]", "Space Invaders (19xx)(Psion Software)", "Ys (1987-06-21)(Falcom)(JP)", "Frogger (Sierra) (USA)"] {
            assert!(says_maker(name), "{name}");
        }
        for name in ["Tetris (USA) (Tengen)", "Punch-Out!! (Japan) (Translated En)", "Rayman (Europe) (Disc 1)", "Blackjack (1982)(-)(US)", "Joust (Proto) (USA)"] {
            assert!(!says_maker(name), "{name}");
        }
    }

    #[test]
    fn pokemon_by_their_versions() {
        let gb = Lookup::new(vec![games(&[
            (2356, "Pokémon Red Version|Pocket Monsters: Aka|Pokémon Red", "North America, Italy, Japan", "Europe, Japan"),
            (128628, "Pokémon Red++|Pokemon Red Plus Plus|Pokemon Red Version++", "North America", ""),
            (2357, "Pokémon Blue Version|Pokémon: Blaue Edition", "Spain, North America", "North America"),
            (453502, "Pocket Monsters Ao|Pokemon Blue", "Japan", ""),
            (2359, "Pokémon Yellow Version", "North America", "North America"),
        ])]);
        for (name, game) in [("Pokemon Red", 2356), ("Pokemon Blue (UE) [S][!]", 2357), ("Pokemon Yellow", 2359), ("Pokemon - Red Version (USA, Europe)", 2356)] {
            assert_eq!(tried(&gb, &[name], "USA"), [game], "{name}");
        }
        assert_eq!(tried(&gb, &["Pokemon Red++"], "USA"), [128628]);
        assert_eq!(tried(&gb, &["Pocket Monsters - Ao (Japan)"], "USA"), [453502]);
    }

    #[test]
    fn a_game_of_the_other_game_boy() {
        let mut gb = Lookup::new(vec![games(&[
            (10616, "Tetris|Gameboy Tetris", "North America", "Europe"),
            (3176, "Donkey Kong Land 2", "Europe", ""),
            (1, "Disney's Tarzan", "", "-"),
            (165402, "Pokémon Gold Version (Spaceworld 1997 Demo)|Pocket Monsters Kin", "Japan", ""),
            (3, "Kirby (Proto)", "Japan", ""),
        ])]);
        gb.sister = Some(Box::new(Lookup::new(vec![games(&[
            (2360, "Pokémon Gold Version|Pocket Monsters: Kin", "Japan, North America", "Japan"),
            (8657, "Tetris DX", "North America, Japan", "North America"),
            (8625, "The Legend of Zelda: Link's Awakening DX", "North America, Japan", "Japan"),
            (2, "Donkey Kong Land 2", "", "-"),
            (25448, "Tarzan", "-", "-"),
        ])])));
        assert_eq!(tried(&gb, &["Tetris DX (World) (SGB Enhanced)"], "USA"), [8657]);
        assert_eq!(tried(&gb, &["Zelda no Densetsu", "Legend of Zelda, The - Link's Awakening DX (USA)"], "USA"), [8625]);
        assert_eq!(tried(&gb, &["Tetris (World)"], "USA"), [10616]);
        // known here, if only by its box: not the other one's photo
        assert_eq!(tried(&gb, &["Donkey Kong Land 2 (USA)"], "USA"), [3176]);
        // that one, or the one here called nearly so?
        assert!(tried(&gb, &["Tarzan (USA)"], "USA").is_empty());
        // only a demo is known here
        assert_eq!(tried(&gb, &["Pokemon Gold"], "USA"), [2360]);
        assert_eq!(tried(&gb, &["Pokemon - Gold Version (Demo) (Japan)"], "USA"), [165402]);
        assert_eq!(tried(&gb, &["Kirby (USA)"], "USA"), [3]);
        assert_eq!((sister("gb"), sister("gbc"), sister("nes")), (Some("gbc"), Some("gb"), None));

        // the lists of both are read
        let cache = temp_dir("lb-sister");
        let index = cache.join("launchbox").join("index");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::write(index.join("Nintendo_Game_Boy.tsv"), "10616\tTetris\t=t.png\n").unwrap();
        std::fs::write(index.join("Nintendo_Game_Boy_Color.tsv"), "8657\tTetris DX\t=dx.png\n").unwrap();
        let s = Session::new(cache.clone());
        let front = |folder: &str, name: &str| s.image_url_for(folder, &[name.to_string()], Kind::Box, &[]).is_some();
        assert!(front("gb", "Tetris DX (World)") && front("gbc", "Tetris DX (World)") && front("gbc", "Tetris (World)"));
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// Entries that have a title or a play screen only.
    #[test]
    fn screens_do_not_hide_a_box() {
        let mut l = games(&[(1, "Zanac", "", ""), (2, "Zanac", "Japan", ""), (3, "Zanac", "", "Japan"), (4, "Zanac EX", "", "")]);
        l[0].titles.push("title.png".into());
        l[3].plays.push("play.png".into());
        let l = Lookup::new(vec![l]);
        let id = |g: Option<&Game>| g.map(|g| g.id.clone());
        assert_eq!(id(l.find("Zanac", &[])).as_deref(), Some("2"));
        assert_eq!(id(l.ask("Zanac", &[], has_photo, has_photo)).as_deref(), Some("3"));
        // which of the two is it whose photo that is?
        assert_eq!(id(l.find_media("Zanac", &[])), None);
        // a screen is still found, for the systems that show one
        assert_eq!(id(l.find("Zanac EX", &[])).as_deref(), Some("4"));
        assert!(l.find_media("Zanac EX", &[]).is_none());
    }

    /// The user said which game it is: a title that two games have doesn't.
    #[test]
    fn a_picked_game_by_the_names_that_tell_it() {
        let cache = temp_dir("lb-picked");
        let index = cache.join("launchbox").join("index");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::write(
            index.join("Nintendo_Entertainment_System.tsv"),
            "1424\tTetris|Tetris Nintendo\t=a\t\t=b\n25703\tTetris: The Soviet Mind Game|Tetris (Tengen)\t=c\t\t=d\n\
             98523\tTetris (Bullet-Proof Software)\t=e\t\t=f\n122\tContra\t=g\t\t=h\n",
        )
        .unwrap();
        let s = Session::new(cache.clone());
        let telling = |folder: &str, names: &[&str]| s.telling(folder, names.iter().map(|n| n.to_string()).collect());
        assert!(telling("nes", &["Tetris"]).is_empty());
        assert_eq!(telling("nes", &["Tetris", "Contra", "Probotector"]), ["Contra", "Probotector"]);
        // unless a tag says whose it is
        assert_eq!(telling("nes", &["Tetris (1989)(Tengen)", "Tetris (Nintendo)"]), ["Tetris (1989)(Tengen)"]);
        assert_eq!(telling("nes", &["Tetris: The Soviet Mind Game"]), ["Tetris: The Soviet Mind Game"]);
        // no list of this system: nothing known against it
        assert_eq!(telling("snes", &["Tetris"]), ["Tetris"]);
        assert!(s.knows("nes", &["Contra 3".into(), "Contra (USA)".into()]) && !s.knows("nes", &["Contra Hard Corps".into()]));
        assert!(!s.knows("snes", &["Contra".into()]));
        let _ = std::fs::remove_dir_all(&cache);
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

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "x7{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn invalid_utf8_and_zero_games() {
        let mut data: Vec<u8> = Vec::new();
        data.extend_from_slice(
            b"<Game>\n<DatabaseID>9</DatabaseID>\n<Platform>Arcade</Platform>\n<Name>Bad ",
        );
        data.push(0xFF);
        data.extend_from_slice(
            b" Name</Name>\n</Game>\n<GameImage>\n<DatabaseID>9</DatabaseID>\n<Type>Screenshot - Game Title</Type>\n<FileName>Images/title/bad.png</FileName>\n</GameImage>\n",
        );
        let dir = temp_dir("lb-badutf8");
        let platforms: HashSet<&str> = ["Arcade"].into_iter().collect();
        let counts = build_index(
            Cursor::new(data),
            &platforms,
            &dir,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(counts.get("Arcade"), Some(&1));
        let games = parse_index(&std::fs::read_to_string(dir.join("Arcade.tsv")).unwrap());
        assert!(games[0].names[0].contains('\u{FFFD}'));
        let _ = std::fs::remove_dir_all(&dir);
        // a build writing zero games is an error
        let dir = temp_dir("lb-zero");
        let none: HashSet<&str> = HashSet::new();
        assert!(build_index(
            Cursor::new(xml()),
            &none,
            &dir,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_tries_next_name_and_loads_once() {
        fn assert_send_sync_static<T: Send + Sync + 'static>() {}
        assert_send_sync_static::<Session>();
        let dir = temp_dir("lb-session");
        let idx = dir.join("launchbox").join("index");
        std::fs::create_dir_all(&idx).unwrap();
        std::fs::write(
            idx.join("Nintendo_Entertainment_System.tsv"),
            "10\tBoxless\t\t\n11\tGood Game\tNorth America=Images/box/good.jpg\t\n12\tTitle Game\t\tImages/title/t.png\n",
        )
        .unwrap();
        let session = Arc::new(Session::new(dir.clone()));
        // "Boxless" matches but has no box: the next name is tried
        let names = vec!["Boxless".to_string(), "Good Game".to_string()];
        let want = Some("https://images.launchbox-app.com/Images/box/good.jpg".to_string());
        assert_eq!(session.image_url_for("nes", &names, Kind::Box, &[]), want);
        // same for a title screen "Good Game" does not have
        let names = vec!["Good Game".to_string(), "Title Game".to_string()];
        assert_eq!(
            session.image_url_for("nes", &names, Kind::Title, &[]),
            Some("https://images.launchbox-app.com/Images/title/t.png".to_string())
        );
        // eight concurrent callers share the one load
        let names = vec!["Boxless".to_string(), "Good Game".to_string()];
        let results: Vec<Option<String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let session = Arc::clone(&session);
                    let names = names.clone();
                    s.spawn(move || session.image_url_for("nes", &names, Kind::Box, &[]))
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(results.iter().all(|r| *r == want));
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The games' cartridge photos: (id, platform, name, [(type, region, file)])
    fn photos(games: &[(&str, &str, &str, &[(&str, &str, &str)])]) -> Vec<u8> {
        let mut out = String::from("<LaunchBox>\n");
        for (id, platform, name, pics) in games {
            out += &format!("<Game>\n<DatabaseID>{id}</DatabaseID>\n<Platform>{platform}</Platform>\n<Name>{name}</Name>\n</Game>\n");
            for (kind, region, file) in *pics {
                out += &format!("<GameImage>\n<DatabaseID>{id}</DatabaseID>\n<Type>{kind}</Type>\n<Region>{region}</Region>\n<FileName>{file}</FileName>\n</GameImage>\n");
            }
        }
        (out + "</LaunchBox>\n").into_bytes()
    }

    #[test]
    fn photos_of_the_cartridge() {
        const NES: &str = "Nintendo Entertainment System";
        const FDS: &str = "Nintendo Famicom Disk System";
        let data = photos(&[
            // the remake after the photos; a disc is not a NES game's
            ("1", NES, "Contra", &[
                ("Fanart - Cart - Front", "", "remake.png"),
                ("Cart - Front", "Japan", "famicom.png"),
                ("Cart - Front", "Europe", "eu.png"),
                ("Cart - Front", "North America", "us.png"),
                ("Cart - Back", "", "back.png"),
                ("Disc", "", "disc.png"),
            ]),
            // two games of one title: which one's photo?
            ("2", NES, "Tetris", &[("Cart - Front", "", "tengen.png")]),
            ("3", NES, "Tetris", &[("Box - Front", "", "tetris-box.png")]),
            ("4", NES, "Gradius", &[("Cart - Front", "Japan", "gradius.png")]),
            ("5", FDS, "Metroid", &[("Cart - Front", "Japan", "card.png"), ("Cart - Front", "Europe", "pak.png")]),
            ("6", "Sony Playstation", "Rayman", &[("Disc", "Europe", "rayman.png"), ("Cart - Front", "", "x.png")]),
            ("7", "SNK Neo Geo AES", "Metal Slug", &[("Box - Front", "", "slug-box.png")]),
            ("8", "SNK Neo Geo MVS", "Metal Slug", &[("Cart - Front", "", "slug.png")]),
            ("9", "Arcade", "Contra", &[("Cart - Front", "", "board.png"), ("Screenshot - Game Title", "", "title.png")]),
            ("10", "Sega Master System", "Super Tennis", &[("Cart - Front", "North America", "us-card.png"), ("Cart - Front", "Japan", "my-card.png")]),
        ]);
        let cache = temp_dir("lb-photos");
        let index = cache.join("launchbox").join("index");
        let names = all_platform_names();
        let platforms: HashSet<&str> = names.iter().map(String::as_str).collect();
        build_index(Cursor::new(data), &platforms, &index, &mut |_| {}, &AtomicBool::new(false)).unwrap();

        let session = Session::new(cache.clone());
        let urls = |folder: &str, name: &str, prefs: &[&str]| -> Vec<String> {
            let prefs: Vec<String> = prefs.iter().map(|p| p.to_string()).collect();
            session
                .media_urls(folder, &[name.to_string()], &prefs)
                .iter()
                .map(|u| u.trim_start_matches("https://images.launchbox-app.com/").to_string())
                .collect()
        };
        // the dump's region, then the preferred one, then any; no Famicom
        // cartridge for the NES
        assert_eq!(urls("nes", "Contra (USA)", &["Europe"]), ["us.png", "eu.png", "remake.png"]);
        assert_eq!(urls("nes", "Contra", &["Europe"]), ["eu.png", "remake.png", "us.png"]);
        assert!(urls("nes", "Tetris", &[]).is_empty());
        assert!(urls("nes", "Gradius", &[]).is_empty());
        assert_eq!(urls("mastersystem", "Super Tennis (Japan)", &["Japan"]), ["us-card.png"]);
        // a disk card, not the cartridge the game was elsewhere
        assert_eq!(urls("fds", "Metroid (Japan)", &[]), ["card.png"]);
        assert_eq!(urls("psx", "Rayman (Europe)", &[]), ["rayman.png"]);
        // listed for both Neo Geos, with a photo for the second only; its box
        // is still found on the first
        assert_eq!(urls("neogeo", "Metal Slug", &[]), ["slug.png"]);
        let slug = ["Metal Slug".to_string()];
        assert!(session.image_url_for("neogeo", &slug, Kind::Box, &[]).is_some_and(|u| u.ends_with("slug-box.png")));
        // the arcade boards show the title screen
        assert!(urls("mame", "Contra", &[]).is_empty());
        // a game with a photo only has no box
        assert!(session.image_url_for("nes", &["Contra".to_string()], Kind::Box, &[]).is_none());

        // this version's index; one made before it had photos is not
        assert!(has_photos(&cache));
        std::fs::remove_file(index.join(LAYOUT)).unwrap();
        assert!(!has_photos(&cache));
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// LaunchBox's pictures of real games, in its order, as a scrape asks
    /// for them.
    #[test]
    fn the_users_region_first() {
        let first = |regions: &str, name: &str, setting: &str| -> String {
            let pics: Vec<(String, String)> = regions.split(", ").enumerate().map(|(i, r)| (r.to_string(), format!("{i}.png"))).collect();
            let order = crate::regions::order(&crate::regions::from_file_name(name), setting);
            let prefs = boxart_match::region_prefs(&order);
            let out = best_first(&pics, name, &prefs);
            assert_eq!(out.len(), pics.len(), "{name}");
            out.iter().take(3).map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")
        };
        // a worldwide release
        let wario = "Japan, North America, North America, North America";
        assert_eq!(first(wario, "Virtual Boy Wario Land (Japan, USA)", "us"), "North America, North America, North America");
        assert_eq!(first(wario, "Virtual Boy Wario Land (Japan, USA)", "eu"), "North America, North America, North America");
        assert_eq!(first(wario, "Virtual Boy Wario Land (Japan, USA)", "jp"), "Japan, North America, North America");
        assert_eq!(first(wario, "Virtual Boy Wario Land (Japan)", "us"), "Japan, North America, North America");
        let sonic = "North America, Europe, World, Japan";
        assert_eq!(first(sonic, "Sonic The Hedgehog (USA, Europe)", "us"), "North America, Europe, World");
        assert_eq!(first(sonic, "Sonic The Hedgehog (USA, Europe)", "fr"), "Europe, North America, World");
        // the file's name says nothing, but its checksum (No-Intro's name)
        let prefs = ["USA", "World", "Europe", "Japan"].map(String::from);
        let pics = [("Japan".to_string(), "jp.png".to_string()), ("North America".to_string(), "us.png".to_string())];
        assert_eq!(best_first(&pics, "Super Metroid (Japan, USA) (En,Ja)", &prefs)[0].1, "us.png");
        // a European game: the user's country, then what is in English
        let world = "United Kingdom, Europe, Germany, Australia, Spain, France, North America, Japan, Japan, Brazil";
        assert_eq!(first(world, "Super Mario World (Europe) (Rev 1)", "us"), "Europe, United Kingdom, Australia");
        assert_eq!(first(world, "Super Mario World (Europe) (Rev 1)", "fr"), "France, Europe, United Kingdom");
        assert_eq!(first(world, "Super Mario World (Germany)", "fr"), "Germany, Europe, United Kingdom");
        assert_eq!(first("Spain, United Kingdom, North America, Japan, The Netherlands", "Secret of Mana (Europe)", "us"), "United Kingdom, Spain, The Netherlands");
        assert_eq!(first("Germany, France, Germany, Europe, North America, Japan, Japan", "Terranigma (Europe)", "eu"), "Europe, Germany, France");
        // the names LaunchBox has for some
        assert_eq!(first("Spain, The Netherlands, Europe", "Terranigma (Europe)", "nl"), "The Netherlands, Europe, Spain");
        assert_eq!(first("Canada, North America, Spain", "Super Mario World (USA)", "us"), "North America, Canada, Spain");
        assert_eq!(first("Japan, South America, Brazil", "Sonic The Hedgehog (Brazil)", "us"), "Brazil, South America, Japan");
    }

    #[test]
    fn computers_and_screens() {
        let data = photos(&[
            // a floppy disk is filed as a disc by most and as a cartridge by some
            ("1", "MS-DOS", "Lemmings", &[
                ("Disc", "", "dos-disk.png"),
                ("Cart - Front", "", "dos-cart.png"),
                ("Box - Front", "", "dos-box.png"),
            ]),
            ("2", "Commodore Amiga", "Lemmings", &[("Disc", "", "amiga-disk.png")]),
            // a computer's games: the title screen and the game being played
            // are kept, for the ones without a box
            ("3", "Commodore 64", "Boulder Dash", &[
                ("Screenshot - Game Title", "", "bd-title.png"),
                ("Screenshot - Gameplay", "", "bd-play.png"),
                ("Cart - Front", "", "bd-tape.png"),
            ]),
            ("4", "Commodore 64", "Paradroid", &[("Screenshot - Gameplay", "", "paradroid-play.png")]),
            ("10", "Sinclair ZX Spectrum", "Manic Miner 4", &[
                ("Screenshot - Game Title", "", "mm4-title.png"),
                ("Screenshot - Gameplay", "", "mm4-play.png"),
            ]),
            ("11", "Microsoft MSX", "Zanac EX", &[("Screenshot - Game Title", "", "zanac-title.png")]),
            // a Game & Watch: the screen, and no photo (it shows the unit)
            ("5", "Nintendo Game & Watch", "Fire", &[
                ("Cart - Front", "", "fire-unit.png"),
                ("Screenshot - Gameplay", "", "fire-play.png"),
            ]),
            ("6", "PICO-8", "Celeste", &[("Cart - Front", "", "celeste.png")]),
            ("7", "NEC PC-FX", "Chip Chan Kick!", &[("Disc", "", "chip.png"), ("Cart - Front", "", "x.png")]),
            // a console's games on screen are not kept
            ("8", "Nintendo Entertainment System", "Contra", &[
                ("Box - Front", "", "contra-box.png"),
                ("Screenshot - Gameplay", "", "contra-play.png"),
                ("Screenshot - Game Title", "", "contra-title.png"),
            ]),
            ("9", "Nintendo Entertainment System", "Gradius", &[("Screenshot - Gameplay", "", "gradius-play.png")]),
        ]);
        let cache = temp_dir("lb-screens");
        let index = cache.join("launchbox").join("index");
        let names = all_platform_names();
        for p in ["MS-DOS", "Commodore Amiga", "Commodore 64", "Nintendo Game & Watch", "PICO-8", "NEC PC-FX"] {
            assert!(names.iter().any(|n| n == p), "{p}");
        }
        let platforms: HashSet<&str> = names.iter().map(String::as_str).collect();
        let counts = build_index(Cursor::new(data), &platforms, &index, &mut |_| {}, &AtomicBool::new(false)).unwrap();
        // the one with pictures of the game being played only: kept for the
        // computer, not for the console
        assert_eq!(counts.get("Commodore 64"), Some(&2));
        assert_eq!(counts.get("Nintendo Entertainment System"), Some(&1));

        let session = Session::new(cache.clone());
        let file = |u: String| u.trim_start_matches("https://images.launchbox-app.com/").to_string();
        let urls = |folder: &str, name: &str| -> Vec<String> {
            let mut u: Vec<String> = session.media_urls(folder, &[name.to_string()], &[]).into_iter().map(file).collect();
            u.sort();
            u
        };
        let pic = |folder: &str, name: &str, kind: Kind| session.image_url_for(folder, &[name.to_string()], kind, &[]).map(file);
        assert_eq!(urls("dos", "Lemmings"), ["dos-cart.png", "dos-disk.png"]);
        assert_eq!(urls("amiga600", "Lemmings"), ["amiga-disk.png"]);
        assert_eq!(urls("pico8", "Celeste"), ["celeste.png"]);
        assert_eq!(urls("pcfx", "Chip Chan Kick!"), ["chip.png"]);
        assert_eq!(pic("dos", "Lemmings", Kind::Box).as_deref(), Some("dos-box.png"));
        // what the fitting makes of a photo is its business: a cassette's is
        // offered for the Commodore 64 like a cartridge's
        assert_eq!(urls("c64", "Boulder Dash"), ["bd-tape.png"]);
        assert_eq!(pic("c64", "Boulder Dash", Kind::Title).as_deref(), Some("bd-title.png"));
        assert_eq!(pic("c64", "Boulder Dash", Kind::Play).as_deref(), Some("bd-play.png"));
        assert_eq!(pic("c64", "Paradroid", Kind::Play).as_deref(), Some("paradroid-play.png"));
        assert_eq!(pic("c64", "Paradroid", Kind::Title), None);
        assert_eq!(pic("zxspectrum", "Manic Miner 4", Kind::Title).as_deref(), Some("mm4-title.png"));
        assert_eq!(pic("zxspectrum", "Manic Miner 4", Kind::Play).as_deref(), Some("mm4-play.png"));
        assert_eq!(pic("msx1", "Zanac EX", Kind::Title).as_deref(), Some("zanac-title.png"));
        assert!(urls("gw", "Fire").is_empty());
        assert_eq!(pic("gw", "Fire", Kind::Play).as_deref(), Some("fire-play.png"));
        assert_eq!(pic("nes", "Contra", Kind::Box).as_deref(), Some("contra-box.png"));
        assert_eq!(pic("nes", "Contra", Kind::Play), None);
        assert_eq!(pic("nes", "Contra", Kind::Title), None);
        assert_eq!(pic("nes", "Gradius", Kind::Play), None);

        // an index of a version before this one (without these platforms, or
        // without these screens) is not this one's: it is made again
        assert!(has_photos(&cache));
        for old in ["layout-2", "layout-3"] {
            std::fs::rename(index.join(LAYOUT), index.join(old)).unwrap();
            assert!(!has_photos(&cache), "{old}");
            std::fs::rename(index.join(old), index.join(LAYOUT)).unwrap();
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn swap_restores_on_failed_rename() {
        let dir = temp_dir("lb-swap");
        let index = dir.join("index");
        let tmp = dir.join("index.new");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(index.join("f"), "new").unwrap();
        std::fs::write(tmp.join("f"), "newer").unwrap();
        swap_index(&tmp, &index).unwrap();
        assert_eq!(std::fs::read_to_string(index.join("f")).unwrap(), "newer");
        assert!(!index_old(&index).exists());
        // second rename fails (no index.new): the old index is back in place
        let missing = dir.join("index.missing");
        assert!(swap_index(&missing, &index).is_err());
        assert_eq!(std::fs::read_to_string(index.join("f")).unwrap(), "newer");
        assert!(!index_old(&index).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ensure_download_flag_cancel_and_restore() {
        let cache = temp_dir("lb-ensure");
        let net = net::Net::new().unwrap();
        let cancel = AtomicBool::new(false);
        let progress = |_m: String| {};
        // no index, no download: an Err at once
        assert!(ensure(&net, &cache, &progress, &cancel, false).await.is_err());
        // an existing (stale: no stamp) index is used as it is
        let index = cache.join("launchbox").join("index");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::write(index.join("x.tsv"), "x").unwrap();
        assert!(ensure(&net, &cache, &progress, &cancel, false).await.is_ok());
        // cancelled on entry: the existing index, no request
        let cancelled = AtomicBool::new(true);
        assert!(ensure(&net, &cache, &progress, &cancelled, true).await.is_ok());
        std::fs::remove_dir_all(&index).unwrap();
        assert!(ensure(&net, &cache, &progress, &cancelled, true).await.is_err());
        // index.old alone is restored on startup
        let old = cache.join("launchbox").join("index.old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("y.tsv"), "y").unwrap();
        assert!(ensure(&net, &cache, &progress, &cancel, false).await.is_ok());
        assert!(index.join("y.tsv").is_file());
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&cache);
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
        let ok = ensure(&net, &cache, &|m: String| println!("{m}"), &cancel, true).await;
        println!("ensure -> {ok:?} in {:?}", started.elapsed());
        assert!(ok.is_ok() && has_index(&cache));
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
