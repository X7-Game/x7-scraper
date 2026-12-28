// SPDX-License-Identifier: GPL-3.0-or-later
//! The free libretro-thumbnails source (MainUI's LibretroDb.kt and the
//! LIBRETRO branch of FreeArt.kt): a dump is identified exactly through a
//! libretro-database DAT (CRC, serial or dump name -> canonical name), and
//! only when that fails is it matched by title with [boxart_match]'s strict
//! rules. DATs and thumbnail lists are cached in the app's cache folder.
//!
//! All systems are X7 Game's folder names ("nes", "fbneo", "mame", ...),
//! never MainUI's ids.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use tokio::sync::OnceCell;

use super::net::{dec, enc, Net, NetError};
use super::{boxart_match, Kind, Wanted};

use crate::freeart::romident;

/// A DAT in libretro-database/metadat/<dir>/<dat>.dat (dir "dat": the ones
/// libretro keeps itself, libretro-database/dat/<dat>.dat) and the
/// thumbnail set its canonical names are filed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Source {
    pub dir: &'static str,
    pub dat: &'static str,
    pub thumbs: &'static str,
}

/// FinalBurn Neo's sets and libretro's "FBNeo - Arcade Games" thumbnails.
pub const FBNEO: Source = Source { dir: "fbneo-split", dat: "FBNeo - Arcade Games", thumbs: "FBNeo - Arcade Games" };
/// MAME's sets of every version and libretro's "MAME" thumbnails.
pub const MAME: Source = Source { dir: "mame", dat: "MAME", thumbs: "MAME" };

fn src(dir: &'static str, dat: &'static str) -> Source {
    Source { dir, dat, thumbs: dat }
}

/// The `dir` of a DAT libretro keeps itself: libretro-database/dat.
const OWN: &str = "dat";

/// Where a source's DAT is.
pub fn dat_url(src: &Source) -> String {
    let dir = if src.dir == OWN { OWN.to_string() } else { format!("metadat/{}", src.dir) };
    format!("https://raw.githubusercontent.com/libretro/libretro-database/master/{dir}/{}.dat", enc(src.dat))
}

/// The one DAT + thumbnail set of an X7 folder, mirroring MainUI's SYSTEMS.
fn system_source(folder: &str) -> Option<Source> {
    Some(match folder {
        "nes" => src("no-intro", "Nintendo - Nintendo Entertainment System"),
        "fds" => src("no-intro", "Nintendo - Family Computer Disk System"),
        "snes" => src("no-intro", "Nintendo - Super Nintendo Entertainment System"),
        "gb" => src("no-intro", "Nintendo - Game Boy"),
        "gbc" => src("no-intro", "Nintendo - Game Boy Color"),
        "gba" => src("no-intro", "Nintendo - Game Boy Advance"),
        "pokemini" => src("no-intro", "Nintendo - Pokemon Mini"),
        "virtualboy" => src("no-intro", "Nintendo - Virtual Boy"),
        "mastersystem" => src("no-intro", "Sega - Master System - Mark III"),
        "megadrive" => src("no-intro", "Sega - Mega Drive - Genesis"),
        "gamegear" => src("no-intro", "Sega - Game Gear"),
        "sg1000" => src("no-intro", "Sega - SG-1000"),
        "sega32x" => src("no-intro", "Sega - 32X"),
        "pico" => src("no-intro", "Sega - PICO"),
        "segacd" => src("redump", "Sega - Mega-CD - Sega CD"),
        "pcengine" => src("no-intro", "NEC - PC Engine - TurboGrafx 16"),
        "pcenginecd" => src("redump", "NEC - PC Engine CD - TurboGrafx-CD"),
        "ngp" => src("no-intro", "SNK - Neo Geo Pocket"),
        "ngpc" => src("no-intro", "SNK - Neo Geo Pocket Color"),
        "wswan" => src("no-intro", "Bandai - WonderSwan"),
        "wswanc" => src("no-intro", "Bandai - WonderSwan Color"),
        "atari2600" => src("no-intro", "Atari - 2600"),
        "atari5200" => src("no-intro", "Atari - 5200"),
        "atari7800" => src("no-intro", "Atari - 7800"),
        "lynx" => src("no-intro", "Atari - Lynx"),
        "colecovision" => src("no-intro", "Coleco - ColecoVision"),
        "intellivision" => src("no-intro", "Mattel - Intellivision"),
        "vectrex" => src("no-intro", "GCE - Vectrex"),
        "o2em" => src("no-intro", "Magnavox - Odyssey2"),
        "msx1" => src("no-intro", "Microsoft - MSX"),
        "msx2" => src("no-intro", "Microsoft - MSX2"),
        "zxspectrum" => Source { dir: "no-intro", dat: "Sinclair - ZX Spectrum +3", thumbs: "Sinclair - ZX Spectrum" },
        // Verified upstream: metadat/tosec/Amstrad - CPC.dat and the
        // libretro-thumbnails/Amstrad_-_CPC repo both exist (the thumbnail
        // server itself has no copy, so index() uses the GitHub tree API).
        "amstradcpc" => src("tosec", "Amstrad - CPC"),
        "psx" => src("redump", "Sony - PlayStation"),
        // The systems to come. Each DAT and each libretro-thumbnails
        // repository was looked up (December 2026); PICO-8, CHIP-8 and
        // Java ME have a DAT but no thumbnails, OpenBOR, PocketStation and
        // VaporSpec neither.
        "supergrafx" => src("no-intro", "NEC - PC Engine SuperGrafx"),
        "pcfx" => src("redump", "NEC - PC-FX"),
        "channelf" => src("no-intro", "Fairchild - Channel F"),
        "supervision" => src("no-intro", "Watara - Supervision"),
        "gw" => src(OWN, "Handheld Electronic Game"),
        "arduboy" => src("no-intro", "Arduboy Inc - Arduboy"),
        "c64" => src("no-intro", "Commodore - 64"),
        "vic20" => src("no-intro", "Commodore - VIC-20"),
        "amiga600" => src("no-intro", "Commodore - Amiga"),
        "atari800" => src("no-intro", "Atari - 8-bit Family"),
        "atarist" => src("no-intro", "Atari - ST"),
        "zx81" => src(OWN, "Sinclair - ZX 81"),
        "thomson" => src("tosec", "Thomson - MOTO"),
        "pc88" => src("tosec", "NEC - PC-88"),
        "x1" => src("no-intro", "Sharp - X1"),
        "dos" => src(OWN, "DOS"),
        "scummvm" => src(OWN, "ScummVM"),
        "tic80" => src(OWN, "TIC-80"),
        "lowresnx" => src(OWN, "LowRes NX"),
        "neogeo" => FBNEO,
        "fbneo" => FBNEO,
        "mame" => MAME,
        _ => return None,
    })
}

/// More sources tried after SYSTEMS' one (MainUI's MORE): arcade zips may
/// be FBNeo or MAME sets whatever their folder.
fn more(folder: &str) -> Vec<Source> {
    match folder {
        "neogeo" | "fbneo" => vec![MAME],
        "mame" => vec![FBNEO],
        _ => Vec::new(),
    }
}

/// Every DAT + thumbnail set for a folder, in the order they are tried.
pub fn sources(folder: &str) -> Vec<Source> {
    let mut out = Vec::new();
    if let Some(s) = system_source(folder) {
        out.push(s);
    }
    out.extend(more(folder));
    let mut seen = HashSet::new();
    out.retain(|s| seen.insert(*s));
    out
}

/// DATs whose entries are named by the arcade zip ("sf2.zip"), so a
/// zip's stem is looked up as a game name too.
pub const ARCADE_DIRS: &[&str] = &["fbneo-split", "mame"];

// ---- DAT -------------------------------------------------------------------------------

/// What a game file is called in the DATs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Identified {
    /// for certain: by its checksum or its name, a disc by its serial
    pub names: Vec<String>,
    /// a Game Boy Advance file by the game code in its header: a hack
    /// ("Pokemon Unbound") still has the code of the game it was made from
    pub by_code: Vec<String>,
}

/// Canonical names by CRC, by serial and by dump file name.
pub struct Dat {
    by_crc: HashMap<String, Vec<String>>,
    by_serial: HashMap<String, Vec<String>>,
    by_file: HashMap<String, Vec<String>>,
    #[allow(dead_code)]
    names: HashSet<String>,
}

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*name\s+"(.*)"\s*$"#).unwrap());
static NAME_FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"name\s+"([^"]*)""#).unwrap());
static ROM_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\bname\s+(?:"([^"]*)"|(\S+))"#).unwrap());
static CRC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bcrc\s+([0-9A-Fa-f]{8})\b").unwrap());
static SERIAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\bserial\s+"([^"]*)""#).unwrap());
static SONY_ID_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z]{4})-?(\d{5})").unwrap());
static NINTENDO_DISC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:DOL|RVL)-([A-Z0-9]{4})").unwrap());

fn push_unique(out: &mut Vec<String>, items: Vec<String>) {
    for n in items {
        if !out.contains(&n) {
            out.push(n);
        }
    }
}

/// Keys a serial is indexed and looked up by: uppercase letters and digits
/// only ("SLUS-00594" -> "SLUS00594"), plus a Sony id without its suffix
/// ("SLPM-65002-0" -> "SLPM65002") and a GameCube / Wii disc id.
pub fn serial_keys(serial: &str) -> Vec<String> {
    let s = serial.trim().to_uppercase();
    let plain: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let mut out = Vec::new();
    if plain.len() >= 4 {
        out.push(plain);
    }
    if let Some(c) = SONY_ID_KEY.captures(&s) {
        out.push(format!("{}{}", &c[1], &c[2]));
    }
    if let Some(c) = NINTENDO_DISC.captures(&s) {
        out.push(c[1].to_string());
    }
    let mut seen = HashSet::new();
    out.retain(|k| seen.insert(k.clone()));
    out
}

impl Dat {
    /// Parses a clrmamepro DAT ("game ( name "..." rom ( name ... crc ... ) )").
    pub fn parse(text: &str) -> Dat {
        let mut by_crc: HashMap<String, Vec<String>> = HashMap::new();
        let mut by_serial: HashMap<String, Vec<String>> = HashMap::new();
        let mut by_file: HashMap<String, Vec<String>> = HashMap::new();
        let mut names = HashSet::new();
        let mut game: Option<String> = None;
        let mut in_game = false;

        fn add(map: &mut HashMap<String, Vec<String>>, k: String, v: &str) {
            let l = map.entry(k).or_default();
            if !l.iter().any(|x| x == v) {
                l.push(v.to_string());
            }
        }

        for raw in text.lines() {
            let line = raw.trim();
            if line.starts_with("game (") || line.starts_with("machine (") {
                game = None;
                in_game = true;
                // some DATs put the name on the "game (" line
                if let Some(c) = NAME_FIELD.captures(line) {
                    game = Some(c[1].to_string());
                    names.insert(c[1].to_string());
                }
                continue;
            }
            if line.starts_with("clrmamepro (") {
                in_game = false;
                continue;
            }
            if in_game && game.is_none() && line.starts_with("name ") {
                if let Some(c) = QUOTED.captures(line) {
                    game = Some(c[1].to_string());
                    names.insert(c[1].to_string());
                }
                continue;
            }
            let Some(g) = game.clone() else { continue };
            if line.starts_with("rom (") {
                if let Some(c) = CRC_RE.captures(line) {
                    add(&mut by_crc, c[1].to_uppercase(), &g);
                }
                if let Some(c) = SERIAL_RE.captures(line) {
                    for k in serial_keys(&c[1]) {
                        add(&mut by_serial, k, &g);
                    }
                }
                let rest = line.strip_prefix("rom (").unwrap_or(line);
                if let Some(c) = ROM_NAME.captures(rest) {
                    let f = c.get(1).map(|m| m.as_str()).filter(|s| !s.is_empty())
                        .or_else(|| c.get(2).map(|m| m.as_str())).unwrap_or("");
                    let lower = f.to_lowercase();
                    add(&mut by_file, lower.clone(), &g);
                    let stem = lower.rsplit_once('.').map(|p| p.0).unwrap_or(&lower).to_string();
                    add(&mut by_file, stem, &g);
                }
                continue;
            }
            if line.starts_with("serial ") {
                if let Some(c) = SERIAL_RE.captures(line) {
                    for k in serial_keys(&c[1]) {
                        add(&mut by_serial, k, &g);
                    }
                }
            }
        }
        Dat { by_crc, by_serial, by_file, names }
    }

    pub fn crc(&self, crc: &str) -> Vec<String> {
        self.by_crc.get(&crc.to_uppercase()).cloned().unwrap_or_default()
    }

    pub fn serial(&self, s: &str) -> Vec<String> {
        let mut out = Vec::new();
        for k in serial_keys(s) {
            if let Some(v) = self.by_serial.get(&k) {
                push_unique(&mut out, v.clone());
            }
        }
        out
    }

    pub fn file(&self, name: &str) -> Vec<String> {
        self.by_file.get(&name.to_lowercase()).cloned().unwrap_or_default()
    }
}

// ---- lists and URLs --------------------------------------------------------------------

static PNG_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)href="([^"?#]+)\.png""#).unwrap());

/// Names (no .png) from an HTML directory listing of thumbnails.
pub fn parse_listing(html: &str) -> HashSet<String> {
    PNG_LINK.captures_iter(html)
        .filter_map(|c| c.get(1))
        // '+' is a literal character in a name, not a space: protect it
        // before decoding the %XX escapes
        .map(|m| dec(&m.as_str().replace('+', "%2B")))
        .filter_map(|s| s.rsplit('/').next().map(str::to_string))
        .filter(|s| !s.is_empty())
        .collect()
}

/// The same from GitHub's list of a set's repository, and whether that is
/// complete: GitHub cuts a long one short and says so.
fn parse_tree(json: &str, kind: Kind) -> Option<(HashSet<String>, bool)> {
    let json: serde_json::Value = serde_json::from_str(json).ok()?;
    let prefix = format!("{}/", thumb_dir(kind));
    let names = json.get("tree")?.as_array()?.iter()
        .filter_map(|e| e.get("path")?.as_str())
        .filter_map(|p| p.strip_prefix(&prefix))
        .filter_map(|p| p.strip_suffix(".png"))
        .map(str::to_string)
        .collect();
    Some((names, json["truncated"] != true))
}

pub fn thumb_dir(kind: Kind) -> &'static str {
    match kind {
        Kind::Box => "Named_Boxarts",
        Kind::Title => "Named_Titles",
        Kind::Play => "Named_Snaps",
    }
}

/// The two places libretro keeps a thumbnail: the thumbnail server, then
/// the set's GitHub repository (used when the first has no copy).
pub fn thumb_urls(set: &str, kind: Kind, name: &str) -> Vec<String> {
    let dir = thumb_dir(kind);
    vec![
        format!("https://thumbnails.libretro.com/{}/{}/{}.png", enc(set), dir, enc(name)),
        format!(
            "https://raw.githubusercontent.com/libretro-thumbnails/{}/HEAD/{}/{}.png",
            set.replace(' ', "_"),
            dir,
            enc(name)
        ),
    ]
}

/// An image the finder downloaded, and the name it matched.
pub struct Found {
    pub bytes: Vec<u8>,
    /// found by the file's game code only, which a hack has too
    pub guess: bool,
    /// the thumbnail's name (for the tests and the log)
    #[allow(dead_code)]
    pub name: String,
}

// ---- session ---------------------------------------------------------------------------

/// DATs / lists that could not be had are asked for again after a minute (a
/// server that is down answers at once then, see [super::net::Health]).
const RETRY: Duration = Duration::from_secs(60);
const DAT_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const INDEX_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

type DatCell = Arc<OnceCell<Option<Arc<Dat>>>>;
type IndexCell = Arc<OnceCell<Option<Arc<HashSet<String>>>>>;
type TitleIndex = HashMap<String, Vec<String>>;

/// One scrape run's caches, shared by several tasks through an [Arc].
pub struct Session {
    net: Arc<Net>,
    cache: PathBuf,
    dats: Mutex<HashMap<String, DatCell>>,
    indexes: Mutex<HashMap<(String, Kind), IndexCell>>,
    titles: Mutex<HashMap<(String, Kind), Arc<TitleIndex>>>,
    identified: Mutex<HashMap<(String, PathBuf), Identified>>,
    failed_at: Mutex<HashMap<String, Instant>>,
}

pub(super) async fn file_state(path: &Path, max_age: Duration) -> (bool, bool) {
    let Ok(md) = tokio::fs::metadata(path).await else {
        return (false, false);
    };
    if !md.is_file() {
        return (false, false);
    }
    let stale = md.modified().ok().and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age > max_age);
    (true, stale)
}

/// A list or a DAT's text goes to a ".new" file first: a cut file (a full
/// card, a closed app) is never mistaken for a complete list.
async fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        tokio::fs::create_dir_all(p).await.map_err(|e| e.to_string())?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cache".to_string());
    let tmp = path.with_file_name(format!("{name}.new"));
    tokio::fs::write(&tmp, bytes).await.map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, path).await.map_err(|e| e.to_string())
}

/// Every DAT has games. A web page in its place (a login or a filter) has
/// none: it must not replace the copy in the cache.
fn is_dat(text: &str) -> bool {
    text.contains("game (") || text.contains("machine (")
}

impl Session {
    pub fn new(net: Arc<Net>, cache: PathBuf) -> Session {
        Session {
            net,
            cache,
            dats: Mutex::new(HashMap::new()),
            indexes: Mutex::new(HashMap::new()),
            titles: Mutex::new(HashMap::new()),
            identified: Mutex::new(HashMap::new()),
            failed_at: Mutex::new(HashMap::new()),
        }
    }

    /// A DAT, loaded once per run. A failed download is retried after a
    /// minute; a stale cached file is used when a refresh fails.
    pub async fn dat(&self, src: &Source) -> Option<Arc<Dat>> {
        let key = format!("dat:{}", src.dat);
        loop {
            let cell = {
                let mut m = self.dats.lock().unwrap();
                m.entry(key.clone()).or_insert_with(|| Arc::new(OnceCell::new())).clone()
            };
            if let Some(v) = cell.get() {
                if v.is_none() {
                    let expired = self.failed_at.lock().unwrap()
                        .get(&key).is_some_and(|t| t.elapsed() >= RETRY);
                    if expired {
                        let mut m = self.dats.lock().unwrap();
                        if m.get(&key).is_some_and(|c| Arc::ptr_eq(c, &cell)) {
                            m.remove(&key);
                        }
                        continue;
                    }
                }
                return v.clone();
            }
            let v = cell.get_or_init(|| self.load_dat(src)).await;
            return v.clone();
        }
    }

    async fn load_dat(&self, src: &Source) -> Option<Arc<Dat>> {
        let key = format!("dat:{}", src.dat);
        let path = self.cache.join("libretro").join("dat").join(format!("{}.dat", src.dat));
        let url = dat_url(src);
        let (exists, stale) = file_state(&path, DAT_MAX_AGE).await;
        let mut kept = None;
        if exists {
            kept = tokio::fs::read_to_string(&path).await.ok().filter(|t| is_dat(t));
        }
        let mut fresh = None;
        if kept.is_none() || stale {
            match self.net.get_text(&url).await {
                Ok(Some(t)) if is_dat(&t) => fresh = Some(t),
                // (one that is not there won't come: no game waits for it)
                Ok(None) => eprintln!("{url}: not there"),
                _ => {
                    self.failed_at.lock().unwrap().insert(key.clone(), Instant::now());
                }
            }
        }
        if let Some(text) = fresh {
            let _ = write_atomic(&path, text.as_bytes()).await;
            let dat = tokio::task::spawn_blocking(move || Dat::parse(&text)).await.ok().map(Arc::new);
            if dat.is_some() {
                self.failed_at.lock().unwrap().remove(&key);
            }
            return dat;
        }
        let text = kept?;
        tokio::task::spawn_blocking(move || Dat::parse(&text)).await.ok().map(Arc::new)
    }

    /// The names a thumbnail set has, from its server listing or from the
    /// GitHub tree API. Loaded once per run, cached for seven days.
    pub async fn index(&self, set: &str, kind: Kind) -> Option<Arc<HashSet<String>>> {
        let key = (set.to_string(), kind);
        let fail_key = format!("index:{set}:{}", thumb_dir(kind));
        loop {
            let cell = {
                let mut m = self.indexes.lock().unwrap();
                m.entry(key.clone()).or_insert_with(|| Arc::new(OnceCell::new())).clone()
            };
            if let Some(v) = cell.get() {
                if v.is_none() {
                    let expired = self.failed_at.lock().unwrap()
                        .get(&fail_key).is_some_and(|t| t.elapsed() >= RETRY);
                    if expired {
                        let mut m = self.indexes.lock().unwrap();
                        if m.get(&key).is_some_and(|c| Arc::ptr_eq(c, &cell)) {
                            m.remove(&key);
                        }
                        continue;
                    }
                }
                return v.clone();
            }
            let v = cell.get_or_init(|| self.load_index(set, kind)).await;
            return v.clone();
        }
    }

    async fn load_index(&self, set: &str, kind: Kind) -> Option<Arc<HashSet<String>>> {
        let fail_key = format!("index:{set}:{}", thumb_dir(kind));
        let path = self.cache.join("libretro").join("index").join(set)
            .join(format!("{}.txt", thumb_dir(kind)));
        let (exists, stale) = file_state(&path, INDEX_MAX_AGE).await;
        let mut fresh = None;
        if !exists || stale {
            let listing = format!(
                "https://thumbnails.libretro.com/{}/{}/",
                enc(set),
                thumb_dir(kind)
            );
            let page = self.net.get_text(&listing).await;
            let there = !matches!(page, Ok(None));
            let names = page.ok().flatten().map(|html| (parse_listing(&html), true));
            match names.filter(|(n, _)| !n.is_empty()) {
                Some(n) => fresh = Some(n),
                None => match self.github_tree(set, kind).await {
                    Ok(Some(n)) if !n.0.is_empty() => fresh = Some(n),
                    // (there is no such set in either place)
                    Ok(_) if !there => eprintln!("{listing}: not there"),
                    _ => {
                        self.failed_at.lock().unwrap().insert(fail_key.clone(), Instant::now());
                    }
                },
            }
        }
        if let Some((names, whole)) = fresh {
            // (a part of the list does for this scrape, not for a week)
            if whole {
                let mut lines: Vec<&str> = names.iter().map(String::as_str).collect();
                lines.sort_unstable();
                let _ = write_atomic(&path, lines.join("\n").as_bytes()).await;
            }
            self.failed_at.lock().unwrap().remove(&fail_key);
            return Some(Arc::new(names));
        }
        if exists {
            if let Ok(text) = tokio::fs::read_to_string(&path).await {
                let names: HashSet<String> = text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
                if !names.is_empty() {
                    return Some(Arc::new(names));
                }
            }
        }
        None
    }

    /// The same list from the set's GitHub repository, and whether it is all
    /// of it. None: there is no such repository.
    async fn github_tree(&self, set: &str, kind: Kind) -> Result<Option<(HashSet<String>, bool)>, NetError> {
        let url = format!(
            "https://api.github.com/repos/libretro-thumbnails/{}/git/trees/HEAD?recursive=1",
            set.replace(' ', "_")
        );
        let Some(text) = self.net.get_text(&url).await? else { return Ok(None) };
        parse_tree(&text, kind).map(Some).ok_or_else(|| NetError::Refused("GitHub sent something else".into()))
    }

    /// Whether a list or DAT for this source could not be had at all, for
    /// error reporting when no art was found.
    pub fn list_failed(&self, set: &str, kind: Kind, src: &Source) -> bool {
        let fail_key = format!("index:{set}:{}", thumb_dir(kind));
        let dat_key = format!("dat:{}", src.dat);
        let failed = self.failed_at.lock().unwrap();
        if failed.contains_key(&fail_key) {
            let key = (set.to_string(), kind);
            let ready = self.indexes.lock().unwrap()
                .get(&key).and_then(|c| c.get()).is_some_and(|v| v.is_some());
            if !ready {
                return true;
            }
        }
        if failed.contains_key(&dat_key) {
            let ready = self.dats.lock().unwrap()
                .get(&dat_key).and_then(|c| c.get()).is_some_and(|v| v.is_some());
            if !ready {
                return true;
            }
        }
        false
    }

    fn titles_for(&self, set: &str, kind: Kind, available: &HashSet<String>) -> Arc<TitleIndex> {
        let key = (set.to_string(), kind);
        if let Some(v) = self.titles.lock().unwrap().get(&key) {
            return v.clone();
        }
        let ix = Arc::new(boxart_match::title_index(available.iter()));
        self.titles.lock().unwrap().entry(key).or_insert_with(|| ix.clone()).clone()
    }

    /// Canonical names for one source's DAT, memoized per (dat, path).
    async fn identified_for(&self, src: &Source, folder: &str, path: &Path, crc_hint: Option<&str>) -> Identified {
        let key = (src.dat.to_string(), path.to_path_buf());
        if let Some(v) = self.identified.lock().unwrap().get(&key) {
            return v.clone();
        }
        let names = self.identify_one(src, folder, path, crc_hint).await;
        self.identified.lock().unwrap().entry(key).or_insert_with(|| names.clone()).clone()
    }

    async fn identify_one(&self, src: &Source, folder: &str, path: &Path, crc_hint: Option<&str>) -> Identified {
        let Some(dat) = self.dat(src).await else {
            return Identified::default();
        };
        let p = path.to_path_buf();
        let f = folder.to_string();
        let serials = tokio::task::spawn_blocking(move || romident::serials(&p, &f))
            .await.unwrap_or_default();
        let is_zip = path.extension().and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"));

        // A file's CRC already computed for ScreenScraper is not read again;
        // a zip's entries still are.
        let mut crcs = Vec::new();
        if let Some(h) = crc_hint {
            crcs.push(h.to_uppercase());
        }
        if !(crc_hint.is_some() && !is_zip) {
            let p = path.to_path_buf();
            let also_large = serials.is_empty();
            let computed = tokio::task::spawn_blocking(move || romident::crcs(&p, also_large))
                .await.unwrap_or_default();
            crcs.extend(computed);
        }

        let mut names = Vec::new();
        for c in crcs {
            push_unique(&mut names, dat.crc(&c));
        }
        let mut by_code = Vec::new();
        for s in serials {
            push_unique(if folder == "gba" { &mut by_code } else { &mut names }, dat.serial(&s));
        }
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        push_unique(&mut names, dat.file(&file_name));
        let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if is_zip || ARCADE_DIRS.contains(&src.dir) {
            push_unique(&mut names, dat.file(&stem));
        }
        // the code is right when the file goes by that title too
        let title = boxart_match::loose_title(&stem);
        let (right, by_code) = by_code.into_iter().partition(|n| boxart_match::loose_title(n) == title);
        push_unique(&mut names, right);
        Identified { names, by_code }
    }

    /// Canonical names over all of a folder's sources, in MainUI order.
    pub async fn identify(&self, folder: &str, path: &Path, crc_hint: Option<&str>) -> Identified {
        let mut out = Identified::default();
        for src in sources(folder) {
            let one = self.identified_for(&src, folder, path, crc_hint).await;
            push_unique(&mut out.names, one.names);
            push_unique(&mut out.by_code, one.by_code);
        }
        out
    }

    /// The LIBRETRO branch of MainUI's find(): each source's own names first,
    /// then all of them, then the thumbnail download. A GitHub symlink (a
    /// short text file ending in .png) is followed, up to two levels.
    /// What ScreenScraper calls the game is tried by title then, and last
    /// what a Game Boy Advance file's game code says.
    pub async fn find(&self, g: &Wanted<'_>, kind: Kind) -> Result<Option<Found>, NetError> {
        let mut err: Option<NetError> = None;
        // the first that says a picture was not to be had goes before the
        // one that says a list is missing
        let trouble = |err: &mut Option<NetError>, e: NetError| {
            if matches!(err, None | Some(NetError::Refused(_) | NetError::NoList(_))) {
                *err = Some(e);
            }
        };
        let all = if g.picked { Identified::default() } else { self.identify(g.folder, g.path, g.crc).await };
        for src in sources(g.folder) {
            let available = self.index(src.thumbs, kind).await;
            if self.list_failed(src.thumbs, kind, &src) {
                let why = "libretro's lists couldn't be downloaded".to_string();
                // Without the DAT most games are still found by their names:
                // libretro did not miss it. (Some providers block GitHub,
                // which has the DATs, for good.)
                let e = if available.is_some() { NetError::NoList(why) } else { NetError::Down(why) };
                trouble(&mut err, e);
            }
            let avail = available.as_ref().map(|a| a.as_ref());
            let titles = available.as_ref().map(|a| self.titles_for(src.thumbs, kind, a));
            let titles_ref = titles.as_ref().map(|t| t.as_ref());
            let mut name = None;
            if !g.picked {
                let one = self.identified_for(&src, g.folder, g.path, g.crc).await;
                name = boxart_match::pick(&one.names, g.stem, avail, g.prefs, titles_ref)
                    .or_else(|| boxart_match::pick(&all.names, g.stem, avail, g.prefs, titles_ref));
            }
            // (without the set's list any name would do)
            let of = |names: &[String]| {
                let mut names = names.iter().filter(|_| avail.is_some());
                names.find_map(|n| boxart_match::pick(&[], n, avail, g.prefs, titles_ref))
            };
            name = name.or_else(|| of(g.known));
            let guess = name.is_none();
            name = name.or_else(|| of(g.by_code(&all)));
            let Some(name) = name else { continue };
            for url in thumb_urls(src.thumbs, kind, &name) {
                match self.download_image(&url, 0).await {
                    Ok(Some(bytes)) => return Ok(Some(Found { bytes, guess, name })),
                    Ok(None) => {} // not there (404): try the next URL
                    Err(e) => trouble(&mut err, e),
                }
            }
        }
        match err {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }

    async fn download_image(&self, url: &str, depth: u32) -> Result<Option<Vec<u8>>, NetError> {
        let bytes = match self.net.get(url).await? {
            Some(b) => b,
            None => return Ok(None),
        };
        if image::guess_format(&bytes).is_ok() {
            return Ok(Some(bytes));
        }
        // libretro-thumbnails stores duplicates as symlinks; GitHub serves
        // the target's path as a short plain-text body.
        if depth < 2 && !bytes.is_empty() && bytes.len() <= 512 {
            let link = String::from_utf8_lossy(&bytes).trim().to_string();
            if !link.contains('\n') && link.to_ascii_lowercase().ends_with(".png") {
                let next = resolve_link(url, &link);
                return Box::pin(self.download_image(&next, depth + 1)).await;
            }
        }
        Ok(None)
    }
}

/// Resolve a symlink target relative to a URL's directory, encoding each
/// path segment so names with spaces / '&' work too.
fn resolve_link(url: &str, link: &str) -> String {
    let dir = url.rfind('/').map(|i| &url[..i]).unwrap_or("");
    let scheme_end = dir.find("://").map(|p| p + 3).unwrap_or(0);
    let mut base = dir.to_string();
    for raw in link.split('/') {
        let seg = enc(raw);
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(i) = base.rfind('/') {
                if i + 1 > scheme_end {
                    base.truncate(i);
                }
            }
            continue;
        }
        base.push('/');
        base.push_str(&seg);
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dat_parse_and_lookup() {
        let dat = Dat::parse(
            "clrmamepro (\n\tname \"No-Intro\"\n)\n\
             game (\n\tname \"X (USA)\"\n\trom ( name \"x.nes\" size 1 crc ABCDEF01 serial \"SLUS-00594\" )\n)\n\
             machine (\n\tname \"sf2\"\n\trom ( name \"sf2.zip\" size 2 crc 12345678 )\n)\n",
        );
        assert_eq!(dat.crc("abcdef01"), ["X (USA)"]);
        assert!(dat.serial("SLUS-00594").iter().any(|n| n == "X (USA)"));
        assert_eq!(dat.file("X.NES"), ["X (USA)"]);
        assert_eq!(dat.file("x"), ["X (USA)"]);
        assert_eq!(dat.crc("12345678"), ["sf2"]);
        assert_eq!(dat.file("sf2.zip"), ["sf2"]);
        // the header's name is not a game
        assert!(dat.crc("00000000").is_empty());
    }

    #[test]
    fn serial_key_forms() {
        let a = serial_keys("SLUS-00594");
        assert!(a.iter().any(|k| k == "SLUS00594"));
        let b = serial_keys("SLPM-65002-0");
        assert!(b.iter().any(|k| k == "SLPM65002"));
        assert!(serial_keys("DL-DOL-GW7P-EUR").iter().any(|k| k == "GW7P"));
    }

    #[test]
    fn listing_names() {
        let n = parse_listing(
            "<a href=\"Super%20Mario%20Bros.%20%26%20Toad%2B.png\">x</a>\n\
             <A HREF=\"sub/Foo%20(USA).PNG\">y</A>\n\
             <a href=\"index.html?x=1\">z</a>",
        );
        assert!(n.contains("Super Mario Bros. & Toad+"));
        assert!(n.contains("Foo (USA)"));
        assert_eq!(n.len(), 2);
    }

    #[test]
    fn names_from_github() {
        let tree = |more: &str| format!(r#"{{"sha": "1", "tree": [{{"path": "Named_Boxarts/Contra (USA).png"}},
            {{"path": "Named_Titles/Contra (USA).png"}}, {{"path": "README.md"}}]{more}}}"#);
        let (names, whole) = parse_tree(&tree(r#", "truncated": false"#), Kind::Box).unwrap();
        assert!(whole && names.len() == 1 && names.contains("Contra (USA)"));
        // cut short: good for this scrape, not for the cache
        let (names, whole) = parse_tree(&tree(r#", "truncated": true"#), Kind::Title).unwrap();
        assert!(!whole && names.len() == 1);
        assert!(parse_tree(&tree(""), Kind::Play).unwrap().1);
        assert!(parse_tree(r#"{"message": "API rate limit exceeded"}"#, Kind::Box).is_none());
    }

    #[tokio::test]
    async fn a_page_is_no_dat() {
        assert!(is_dat("clrmamepro (\n)\n\ngame (\n\tname \"Contra (USA)\"\n)\n"));
        assert!(is_dat("machine (\n\tname \"Street Fighter II\"\n)\n"));
        assert!(!is_dat("<html><body>Please sign in to the Wi-Fi</body></html>"));
        // one that got into the cache is not used, and asked for again (this
        // scrape is stopped, so nothing is sent)
        let cache = std::env::temp_dir().join(format!("x7dat-{}", std::process::id()));
        let dir = cache.join("libretro").join("dat");
        std::fs::create_dir_all(&dir).unwrap();
        let nes = system_source("nes").unwrap();
        let file = dir.join(format!("{}.dat", nes.dat));
        let stopped = || Arc::new(Net::with_cancel(Arc::new(true.into())).unwrap());
        std::fs::write(&file, "<html><body>Please sign in to the Wi-Fi</body></html>").unwrap();
        let s = Session::new(stopped(), cache.clone());
        assert!(s.dat(&nes).await.is_none());
        assert!(s.failed_at.lock().unwrap().contains_key(&format!("dat:{}", nes.dat)));
        std::fs::write(&file, "game (\n\tname \"Contra (USA)\"\n\trom ( name \"Contra (USA).nes\" crc C50A8304 )\n)\n").unwrap();
        let s = Session::new(stopped(), cache.clone());
        assert_eq!(s.dat(&nes).await.unwrap().crc("C50A8304"), ["Contra (USA)"]);
        assert!(s.failed_at.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn thumbnail_urls() {
        let u = thumb_urls("Nintendo - Nintendo Entertainment System", Kind::Box, "Super Mario Bros. (World)");
        assert_eq!(u[0], "https://thumbnails.libretro.com/Nintendo%20-%20Nintendo%20Entertainment%20System/Named_Boxarts/Super%20Mario%20Bros.%20%28World%29.png");
        assert_eq!(u[1], "https://raw.githubusercontent.com/libretro-thumbnails/Nintendo_-_Nintendo_Entertainment_System/HEAD/Named_Boxarts/Super%20Mario%20Bros.%20%28World%29.png");
        assert!(thumb_urls("MAME", Kind::Title, "sf2")[0].contains("/Named_Titles/sf2.png"));
        assert!(thumb_urls("TIC-80", Kind::Play, "8 Bit Panda")[0].ends_with("/TIC-80/Named_Snaps/8%20Bit%20Panda.png"));
        // a DAT of libretro's own is not under metadat
        assert_eq!(
            dat_url(&sources("nes")[0]),
            "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/no-intro/Nintendo%20-%20Nintendo%20Entertainment%20System.dat"
        );
        assert_eq!(
            dat_url(&sources("lowresnx")[0]),
            "https://raw.githubusercontent.com/libretro/libretro-database/master/dat/LowRes%20NX.dat"
        );
        assert_eq!(sources("thomson")[0].dir, "tosec");
        for none in ["pico8", "chip8", "j2me", "openbor", "pocketstation", "vaporspec"] {
            assert!(sources(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn source_order() {
        let names = |s: Vec<Source>| s.iter().map(|x| x.dat).collect::<Vec<_>>();
        assert_eq!(names(sources("fbneo")), ["FBNeo - Arcade Games", "MAME"]);
        assert_eq!(names(sources("mame")), ["MAME", "FBNeo - Arcade Games"]);
        assert_eq!(names(sources("neogeo")), ["FBNeo - Arcade Games", "MAME"]);
        assert_eq!(sources("wswan")[0].dat, "Bandai - WonderSwan");
        assert_eq!(sources("amstradcpc")[0].dat, "Amstrad - CPC");
        assert!(sources("unknown").is_empty());
    }

    /// A Game Boy Advance file's game code is no proof: a hack has the one
    /// of the game it was made from.
    #[tokio::test]
    async fn names_by_checksum_or_by_code() {
        let cache = std::env::temp_dir().join(format!("x7code-{}", std::process::id()));
        let dat = cache.join("libretro").join("dat");
        std::fs::create_dir_all(&dat).unwrap();
        let emerald = "Pokemon - Emerald Version (USA, Europe)";
        std::fs::write(
            dat.join("Nintendo - Game Boy Advance.dat"),
            format!("game (\n\tname \"{emerald}\"\n\trom ( name \"{emerald}.gba\" crc 1F1C08FB serial \"BPEE\" )\n)\n"),
        )
        .unwrap();
        // (nothing is sent: this scrape is stopped)
        let net = Net::with_cancel(Arc::new(true.into())).unwrap();
        let s = Session::new(Arc::new(net), cache.clone());
        let mut rom = vec![0u8; 0xC0];
        rom[0xAC..0xB0].copy_from_slice(b"BPEE");
        let look = |file: &str, crc: Option<&'static str>| {
            let path = cache.join(file);
            std::fs::write(&path, &rom).unwrap();
            let s = &s;
            async move {
                let id = s.identify("gba", &path, crc).await;
                (id.names.join("|"), id.by_code.join("|"))
            }
        };
        let (sure, code) = (|| (emerald.to_string(), String::new()), || (String::new(), emerald.to_string()));
        assert_eq!(look("Pokemon Emerald Kaizo.gba", None).await, code());
        assert_eq!(look("game.gba", None).await, code());
        // the checksum, the DAT's own file name, or the code and the title
        assert_eq!(look("emerald.gba", Some("1F1C08FB")).await.0, emerald);
        assert_eq!(look("Pokemon - Emerald Version (USA, Europe).gba", None).await.0, emerald);
        assert_eq!(look("Pokemon_Emerald_Version_(U).gba", None).await, sure());
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// GitHub has the DATs, and may be out of reach where libretro's own
    /// server with the lists of pictures is not.
    #[tokio::test]
    async fn without_a_list() {
        let cache = std::env::temp_dir().join(format!("x7lists-{}", std::process::id()));
        let game = cache.join("Contra (USA).nes");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(&game, "not a real rom").unwrap();
        let g = Wanted { folder: "nes", path: &game, stem: "Contra (USA)", crc: None, known: &[], picked: false, prefs: &[] };
        // (nothing is sent: this scrape is stopped, and every list fails)
        let session = || {
            let net = Net::with_cancel(Arc::new(true.into())).unwrap();
            Session::new(Arc::new(net), cache.clone())
        };
        assert!(matches!(session().find(&g, Kind::Box).await, Err(NetError::Down(m)) if m.contains("lists")));
        // the list of the pictures is there and does not have the game,
        // whatever the DAT may have known
        let s = session();
        let names = Arc::new(HashSet::from(["1942 (Japan, USA)".to_string()]));
        for src in sources("nes") {
            let cell = Arc::new(OnceCell::new_with(Some(Some(names.clone()))));
            s.indexes.lock().unwrap().insert((src.thumbs.to_string(), Kind::Box), cell);
        }
        assert!(matches!(s.find(&g, Kind::Box).await, Err(NetError::NoList(m)) if m.contains("lists")));
        // it has it, and the picture does not come
        let s2 = session();
        let names = Arc::new(HashSet::from(["Contra (USA)".to_string()]));
        for src in sources("nes") {
            let cell = Arc::new(OnceCell::new_with(Some(Some(names.clone()))));
            s2.indexes.lock().unwrap().insert((src.thumbs.to_string(), Kind::Box), cell);
        }
        assert!(matches!(s2.find(&g, Kind::Box).await, Err(NetError::Stopped)));
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// Live smoke check, run with:
    ///   cargo test --manifest-path src-tauri/Cargo.toml freeart_live -- --ignored
    #[tokio::test]
    #[ignore]
    async fn freeart_live() {
        let net = Arc::new(Net::new().unwrap());
        let cache = std::env::temp_dir().join(format!("x7livecheck-{}", std::process::id()));
        let s = Session::new(net, cache.clone());
        let set = "Nintendo - Nintendo Entertainment System";
        let index = s.index(set, Kind::Box).await.expect("NES index");
        println!("NES boxart index: {} names", index.len());
        assert!(index.len() > 1000);
        assert!(index.contains("Super Mario Bros. (World)"));

        let src = sources("nes")[0];
        let dat = s.dat(&src).await.expect("NES DAT");
        println!("NES DAT: {} names, {} CRCs", dat.names.len(), dat.by_crc.len());
        assert!(dat.names.len() > 1000);
        assert!(dat.by_crc.len() > 1000);

        // A game whose file name is the canonical name: no DAT hit, so it is
        // matched by title against the index, then downloaded from GitHub
        // (the thumbnail server has no copy of this set).
        let game = cache.join("Super Mario Bros. (World).nes");
        std::fs::write(&game, b"not a real rom").unwrap();
        let g = Wanted { folder: "nes", path: &game, stem: "Super Mario Bros. (World)", crc: None, known: &[], picked: false, prefs: &[] };
        let found = s.find(&g, Kind::Box)
            .await.unwrap().expect("find Super Mario Bros. (World)");
        assert_eq!(found.name, "Super Mario Bros. (World)");
        assert!(image::guess_format(&found.bytes).is_ok());
        println!("found {}: {} bytes", found.name, found.bytes.len());
        let _ = std::fs::remove_dir_all(&cache);
    }
}
