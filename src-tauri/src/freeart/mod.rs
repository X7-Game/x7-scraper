// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures from the sources that need no account, the ones MainUI uses
//! besides ScreenScraper (MainUI app/.../scraper/FreeArt.kt): box fronts,
//! title screens and pictures of the game being played for the systems
//! whose sticker is a screen (the arcade boards, a Game & Watch's LCD) and,
//! from LaunchBox, photos of the cartridges, disks and discs:
//!
//! - libretro thumbnails: the dump identified exactly through
//!   libretro-database's DATs (CRC, serial or dump name -> the canonical
//!   No-Intro / Redump / FBNeo / MAME name), else matched by title with
//!   [boxart_match]'s strict rules (libretro.rs, romident.rs);
//! - the LaunchBox Games Database: its Metadata.zip read into small
//!   per-platform indexes, matched by title (launchbox.rs);
//! - TheGamesDB: its JSON dump read into per-platform indexes, matched by
//!   disc serial, else by title and region (thegamesdb.rs).
//!
//! (MainUI's fifth source, GameTDB, covers GameCube, Wii, DS, 3DS and PS3
//! only: no system of X7 Game, so it is not here.)
//!
//! Every module speaks of X7 Game's system folders ("nes", "megadrive",
//! "mame", "fbneo", ...), never MainUI's system ids.

pub mod boxart_match;
pub mod cheats;
pub mod launchbox;
pub mod libretro;
pub mod net;
pub mod romident;
pub mod thegamesdb;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use net::{Asks, Net, NetError};

/// The picture a sticker is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// the front of the box (cartridge and disc systems)
    Box,
    /// the title screen (the arcade boards, and the other systems whose
    /// sticker is a screen)
    Title,
    /// a picture of the game being played, for want of a title screen
    Play,
}

/// Every picture source, in the order they are tried: (settings id,
/// the name shown). ScreenScraper is asked about every game all the same, and
/// first: the names and details come from there.
pub const SOURCES: &[(&str, &str)] = &[
    ("launchbox", "LaunchBox"),
    ("libretro", "libretro thumbnails"),
    ("ss", "ScreenScraper"),
    ("thegamesdb", "TheGamesDB"),
];

/// the free source with pictures of the cartridges and discs themselves
pub const MEDIA_SOURCE: &str = "launchbox";

/// the name shown for a source id
pub fn source_name(id: &str) -> &'static str {
    SOURCES.iter().find(|(k, _)| *k == id).map_or("?", |(_, n)| n)
}

/// A game to find pictures of.
pub struct Wanted<'a> {
    /// its system's folder
    pub folder: &'a str,
    /// its startable file
    pub path: &'a Path,
    /// the name to match by title: the game's file or folder name without
    /// its extension
    pub stem: &'a str,
    /// the file's CRC32, when it was read already
    pub crc: Option<&'a str>,
    /// what ScreenScraper calls it: tried when the file's own names find
    /// nothing
    pub known: &'a [String],
    /// The user picked the match by hand: the file's name and what is in it
    /// were wrong about the game, only `known` counts.
    pub picked: bool,
    /// No-Intro region words in the user's order
    pub prefs: &'a [String],
}

impl Wanted<'_> {
    /// The names a game code gave, for when nothing else finds the game; none
    /// when ScreenScraper knows the file as another one: it is a hack.
    fn by_code<'a>(&self, id: &'a libretro::Identified) -> &'a [String] {
        let title = |n: &String| boxart_match::loose_title(n);
        let same = id.by_code.iter().any(|n| self.known.iter().any(|k| title(k) == title(n)));
        if same || self.known.is_empty() { &id.by_code } else { &[] }
    }
}

/// The free sources of one scrape: their per-run caches and lookups.
pub struct FreeArt {
    net: Arc<Net>,
    cache: PathBuf,
    /// the free sources turned on
    on: Vec<&'static str>,
    libretro: libretro::Session,
    launchbox: Arc<launchbox::Session>,
    tgdb: Arc<thegamesdb::Session>,
    /// the LaunchBox database was asked for in this scrape
    asked: tokio::sync::OnceCell<()>,
}

/// The sources whose database is not on this computer yet, and how many MB
/// there are to download.
pub fn downloads(cache: &Path) -> Vec<(&'static str, u32)> {
    let mut out = Vec::new();
    if !launchbox::has_photos(cache) {
        out.push(("launchbox", launchbox::MB));
    }
    if !thegamesdb::has_index(cache) {
        out.push(("thegamesdb", thegamesdb::MB));
    }
    out
}

/// What the user is told about a database that could not be had.
fn no_database(whose: &str, why: &str) -> String {
    let why = why.trim_end_matches(" Try again later.").trim_end_matches('.');
    format!("{whose}'s database could not be downloaded: {why}.")
}

/// The servers that have a free source's pictures (libretro's are kept in two
/// places).
fn servers(source: &str) -> &'static [&'static str] {
    match source {
        "launchbox" => &["https://images.launchbox-app.com/"],
        "libretro" => &["https://thumbnails.libretro.com/", GITHUB],
        "thegamesdb" => &["https://cdn.thegamesdb.net/"],
        _ => &[],
    }
}

/// It has the lists that tell what a game file is, too: whichever free source
/// is on, they are asked for.
const GITHUB: &str = "https://raw.githubusercontent.com/";

/// a body that is a picture the label maker can read
fn is_picture(b: &[u8]) -> bool {
    b.len() > 32 && image::guess_format(b).is_ok()
}

impl FreeArt {
    /// `enabled`: the source ids of the settings (ScreenScraper's is left
    /// to the caller); `cache`: the app's cache folder.
    /// cancel: the scrape's stop, which ends a request in flight.
    pub fn new(cache: &Path, enabled: &[String], cancel: Arc<AtomicBool>) -> Result<FreeArt, String> {
        let net = Arc::new(Net::with_cancel(cancel)?);
        let on = SOURCES
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| *k != "ss" && enabled.iter().any(|e| e == k))
            .collect();
        Ok(FreeArt {
            libretro: libretro::Session::new(net.clone(), cache.to_path_buf()),
            launchbox: Arc::new(launchbox::Session::new(cache.to_path_buf())),
            tgdb: Arc::new(thegamesdb::Session::new(cache.to_path_buf())),
            net,
            cache: cache.to_path_buf(),
            on,
            asked: tokio::sync::OnceCell::new(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.on.is_empty()
    }

    /// the free source is on, and covers the system folder
    pub fn has(&self, source: &str, folder: &str) -> bool {
        self.on.contains(&source)
            && match source {
                "libretro" => !libretro::sources(folder).is_empty(),
                "launchbox" => launchbox::supports(folder),
                "thegamesdb" => thegamesdb::supports(folder),
                _ => false,
            }
    }

    /// Whether the internet is there: one of the servers of the sources that
    /// are on answers, with whatever it says. They are really asked, a server
    /// that is left alone too. (No free source on: false.)
    pub async fn reachable(&self) -> bool {
        let mut urls: Vec<&str> = self.on.iter().flat_map(|s| servers(s)).copied().collect();
        if !self.on.is_empty() && !urls.contains(&GITHUB) {
            urls.push(GITHUB);
        }
        self.net.reachable(&urls).await
    }

    /// Whether the source can be asked now. One without its database can't,
    /// unless that is still to be downloaded ([FreeArt::get_photos]).
    pub fn asks(&self, source: &str) -> Asks {
        let ready = match source {
            "launchbox" => launchbox::has_index(&self.cache) || !self.asked.initialized(),
            "thegamesdb" => thegamesdb::has_index(&self.cache),
            _ => true,
        };
        // (of two servers the one that can be asked first)
        servers(source).iter().filter(|_| ready).map(|url| self.net.asks(url)).min().unwrap_or(Asks::Never)
    }

    /// The internet was gone, and is back: no server is left alone for that.
    pub fn wake(&self) {
        self.net.wake();
    }

    /// Before the games: the LaunchBox and TheGamesDB databases are read
    /// into their indexes when the scrape's systems need them (a download
    /// of about 110 MB and 40 MB, once a month). download false: only an
    /// index that is there already is used (a single game's scrape, see
    /// [FreeArt::get_photos]). Returns the warnings.
    pub async fn prepare(
        &self,
        folders: &[String],
        download: bool,
        progress: &(dyn Fn(String) + Send + Sync),
        cancel: &AtomicBool,
    ) -> Vec<String> {
        let mut warn = Vec::new();
        let tgdb = folders.iter().any(|f| self.has("thegamesdb", f));
        let mut offline = false;
        if download {
            let _ = self.asked.set(());
        }
        if folders.iter().any(|f| self.has("launchbox", f)) {
            if let Err(why) = launchbox::ensure(&self.net, &self.cache, progress, cancel, download).await {
                if download && !cancel.load(Ordering::SeqCst) {
                    let mut said = no_database("LaunchBox", &why);
                    said += match launchbox::has_index(&self.cache) {
                        true => " The older one was used.",
                        false => " Use \"Every game again\" later to get its pictures.",
                    };
                    warn.push(said);
                    // (then the next one is not worth waiting for)
                    offline = tgdb && !self.reachable().await;
                }
            }
        }
        if !cancel.load(Ordering::SeqCst) && tgdb {
            if let Err(why) = thegamesdb::ensure(&self.net, &self.cache, progress, cancel, download && !offline).await {
                if download && !cancel.load(Ordering::SeqCst) {
                    warn.push(no_database("TheGamesDB", if offline { "there is no internet connection" } else { &why }));
                }
            }
        }
        warn
    }

    /// A single game's scrape does not wait for the databases at its start.
    /// When it is about to look for a photo of the cartridge and this
    /// computer has LaunchBox's database without them, or not at all, it is
    /// downloaded after all: once, the next games use it as it is. Returns a
    /// warning when that failed.
    pub async fn get_photos(
        &self,
        folder: &str,
        progress: &(dyn Fn(String) + Send + Sync),
        cancel: &AtomicBool,
    ) -> Option<String> {
        if !self.has(MEDIA_SOURCE, folder) {
            return None;
        }
        let mut failed = None;
        self.asked
            .get_or_init(|| async {
                if launchbox::has_photos(&self.cache) {
                    return;
                }
                failed = launchbox::ensure(&self.net, &self.cache, progress, cancel, true).await.err();
                self.launchbox.forget();
            })
            .await;
        failed.filter(|_| !cancel.load(Ordering::SeqCst)).map(|why| no_database("LaunchBox", &why))
    }

    /// The names to look a game up by at LaunchBox and TheGamesDB: the
    /// canonical ones (libretro's DATs), the file's own, then
    /// ScreenScraper's. Only when LaunchBox knows none of them, the name its
    /// game code gives: that is what a hack was made from. For a match picked
    /// by hand ScreenScraper's names that say which game it is. The number:
    /// how many of them are its own, not of its game code.
    async fn names(&self, g: &Wanted<'_>) -> (Vec<String>, usize) {
        let (lb, folder) = (self.launchbox.clone(), g.folder.to_string());
        if g.picked {
            let known = g.known.to_vec();
            let names = tokio::task::spawn_blocking(move || lb.telling(&folder, known)).await.unwrap_or_default();
            let own = names.len();
            return (names, own);
        }
        let id = self.libretro.identify(g.folder, g.path, g.crc).await;
        let mut n: Vec<String> = id.names.iter().take(4).cloned().collect();
        for name in std::iter::once(g.stem).chain(g.known.iter().map(String::as_str)) {
            if !n.iter().any(|x| x == name) {
                n.push(name.to_string());
            }
        }
        let own = n.len();
        let by_code = g.by_code(&id).to_vec();
        if by_code.is_empty() {
            return (n, own);
        }
        let more = tokio::task::spawn_blocking(move || {
            if !lb.knows(&folder, &n) {
                n.extend(by_code.into_iter().take(4));
            }
            n
        });
        (more.await.unwrap_or_default(), own)
    }

    /// The pictures of the game's cartridge or disc from the front, the
    /// best first: their URLs, for [FreeArt::get]. LaunchBox is the one
    /// source that has them ([MEDIA_SOURCE]). true: they may be another
    /// game's (see [FreeArt::find]).
    pub async fn media(&self, g: &Wanted<'_>) -> (Vec<String>, bool) {
        if !self.has(MEDIA_SOURCE, g.folder) {
            return Default::default();
        }
        let (n, own) = self.names(g).await;
        let (s, f, pr) = (self.launchbox.clone(), g.folder.to_string(), g.prefs.to_vec());
        // it reads and parses files: off the async threads
        let look = move || {
            let urls = s.media_urls(&f, &n, &pr);
            let guess = !urls.is_empty() && s.guess(&f, &n[..own]);
            (urls, guess)
        };
        tokio::task::spawn_blocking(look).await.unwrap_or_default()
    }

    /// A picture by its URL. Ok(None): it is not there, or not a picture.
    pub async fn get(&self, url: &str) -> Result<Option<Vec<u8>>, NetError> {
        Ok(self.net.get(url).await?.filter(|b| is_picture(b)))
    }

    /// The game's picture of that kind at one source (never a photo of its
    /// cartridge: see [FreeArt::media]). true: it may be another game's, found
    /// by a title that is only like the game's, or by the game code that a hack
    /// has from the game it was made from. Ok(None): it has none; Err: it could
    /// not be asked (the network).
    pub async fn find(&self, source: &str, g: &Wanted<'_>, kind: Kind) -> Result<Option<(Vec<u8>, bool)>, NetError> {
        if !self.has(source, g.folder) {
            return Ok(None);
        }
        let (names, own) = self.names(g).await;
        if source == "libretro" {
            let known = if g.picked { &names } else { g.known };
            let f = self.libretro.find(&Wanted { known, ..*g }, kind).await?;
            return Ok(f.filter(|f| is_picture(&f.bytes)).map(|f| (f.bytes, f.guess)));
        }
        let (folder, path, prefs) = (g.folder.to_string(), g.path.to_path_buf(), g.prefs.to_vec());
        let (lb, tgdb) = (self.launchbox.clone(), self.tgdb.clone());
        let (launchbox, picked) = (source == "launchbox", g.picked);
        // the index lookups read and parse files: off the async threads
        let url = tokio::task::spawn_blocking(move || {
            if launchbox {
                let url = lb.image_url_for(&folder, &names, kind, &prefs)?;
                return Some((url, lb.guess(&folder, &names[..own])));
            }
            let serials = if picked { Vec::new() } else { romident::serials(&path, &folder) };
            let of = |names: &[String]| tgdb.image_url_for(&folder, &serials, names, kind, &prefs);
            let url = of(&names[..own]).map(|url| (url, false));
            url.or_else(|| of(&names[own..]).map(|url| (url, true)))
        });
        match url.await.ok().flatten() {
            Some((url, guess)) => Ok(self.get(&url).await?.map(|b| (b, guess))),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::{self, Shows};

    #[test]
    fn what_is_left_to_ask() {
        // every free source has a server that can be asked whether it is there
        assert!(SOURCES.iter().all(|(k, _)| *k == "ss" || !servers(k).is_empty()));
        let cache = std::env::temp_dir().join(format!("x7paused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let art = |src: &[&str]| {
            let on: Vec<String> = src.iter().map(|s| s.to_string()).collect();
            FreeArt::new(&cache, &on, Arc::new(AtomicBool::new(false))).unwrap()
        };
        // libretro's server can be asked; LaunchBox and TheGamesDB not
        // without their databases, but LaunchBox's is still to come
        let free = art(&["libretro", "launchbox", "thegamesdb"]);
        let asks = |f: &FreeArt| ["libretro", "launchbox", "thegamesdb", "ss"].map(|s| f.asks(s));
        assert_eq!(asks(&free), [Asks::Now, Asks::Now, Asks::Never, Asks::Never]);
        assert_eq!(downloads(&cache), [("launchbox", 110), ("thegamesdb", 40)]);
        free.asked.set(()).unwrap();
        assert_eq!(asks(&free), [Asks::Now, Asks::Never, Asks::Never, Asks::Never]);
        for db in ["launchbox", "thegamesdb"] {
            let index = cache.join(db).join("index");
            std::fs::create_dir_all(&index).unwrap();
            std::fs::write(index.join("x.tsv"), "").unwrap();
        }
        assert_eq!(asks(&free), [Asks::Now, Asks::Now, Asks::Now, Asks::Never]);
        // (LaunchBox's is an older version's)
        assert_eq!(downloads(&cache), [("launchbox", 110)]);
        let _ = std::fs::remove_dir_all(&cache);
        // what the user reads about it
        assert_eq!(
            no_database("LaunchBox", "LaunchBox is busy right now (503). Try again later."),
            "LaunchBox's database could not be downloaded: LaunchBox is busy right now (503)."
        );
        assert_eq!(
            no_database("LaunchBox", "it could not be saved on this computer: There is not enough space on the disk. (os error 112)"),
            "LaunchBox's database could not be downloaded: it could not be saved on this computer: There is not enough space on the disk. (os error 112)."
        );
    }

    #[tokio::test]
    async fn photos_for_one_game() {
        let cache = std::env::temp_dir().join(format!("x7photos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let quiet = |_m: String| {};
        let art = |src: &str| FreeArt::new(&cache, &[src.to_string()], Arc::new(AtomicBool::new(false))).unwrap();
        let (go, stop) = (AtomicBool::new(false), AtomicBool::new(true));
        // nothing to get: a source without photos, a system without any
        assert!(art("libretro").get_photos("nes", &quiet, &go).await.is_none());
        assert!(art("launchbox").get_photos("3ds", &quiet, &go).await.is_none());
        // stopped: no download, and that is no failure
        let a = art("launchbox");
        assert!(a.get_photos("nes", &quiet, &stop).await.is_none());
        // asked once a scrape; at the start of a scrape of whole systems
        assert!(a.get_photos("nes", &quiet, &go).await.is_none());
        let b = art("launchbox");
        b.prepare(&["nes".to_string()], true, &quiet, &stop).await;
        assert!(b.get_photos("nes", &quiet, &go).await.is_none());
        // the photos are here: they are used as they are
        let index = cache.join("launchbox").join("index");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::write(index.join(launchbox::LAYOUT), "").unwrap();
        std::fs::write(index.join("Nintendo_Entertainment_System.tsv"), "1\tContra\t\t\t=contra.png\n").unwrap();
        let c = art("launchbox");
        assert!(c.get_photos("nes", &quiet, &go).await.is_none());
        assert_eq!(c.launchbox.media_urls("nes", &["Contra".to_string()], &[]).len(), 1);
        // a match picked by hand: the game goes by its names at
        // ScreenScraper, whatever the file is called
        std::fs::write(index.join("Nintendo_Entertainment_System.tsv"), "1\tContra\t\t\t=contra.png\n2\tSuper C\t\t\t=superc.png\n").unwrap();
        let d = art("launchbox");
        let known = ["Probotector".to_string(), "Contra".to_string()];
        let g = Wanted { folder: "nes", path: Path::new("Super C (USA).nes"), stem: "Super C (USA)", crc: None, known: &known, picked: true, prefs: &[] };
        let (urls, guess) = d.media(&g).await;
        assert!(urls.len() == 1 && urls[0].ends_with("/contra.png") && !guess, "{urls:?}");
        assert!(d.media(&Wanted { known: &[], ..g }).await.0.is_empty());
        // not by a title that two games have
        std::fs::write(index.join("Nintendo_Entertainment_System.tsv"), "1\tTetris\t\t\t=nintendo.png|=n2.png|=n3.png|=n4.png\n2\tTetris (Tengen)\t\t\t=tengen.png\n").unwrap();
        let e = art("launchbox");
        let tetris = ["Tetris".to_string()];
        assert!(e.media(&Wanted { known: &tetris, ..g }).await.0.is_empty());
        assert_eq!(e.media(&Wanted { known: &tetris, picked: false, stem: "Tetris", ..g }).await.0.len(), 4);
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// A hack keeps the game code of the game it was made from.
    #[tokio::test]
    async fn names_of_a_hack() {
        let cache = std::env::temp_dir().join(format!("x7hack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let (dat, index) = (cache.join("libretro").join("dat"), cache.join("launchbox").join("index"));
        std::fs::create_dir_all(&dat).unwrap();
        std::fs::create_dir_all(&index).unwrap();
        let fire_red = "Pokemon - FireRed Version (USA, Europe)";
        std::fs::write(
            dat.join("Nintendo - Game Boy Advance.dat"),
            format!("game (\n\tname \"{fire_red}\"\n\trom ( name \"{fire_red}.gba\" crc DD88761C serial \"BPRE\" )\n)\n"),
        )
        .unwrap();
        std::fs::write(
            index.join("Nintendo_Game_Boy_Advance.tsv"),
            "3490\tPokémon FireRed Version\t=red-box.png\t\t=red.png\n204122\tPokémon Unbound\t=unbound-box.png\t\t=unbound.png\n\
             173883\tPokémon FireRed Evolution\t=evolution-box.png\n",
        )
        .unwrap();
        // (nothing is sent: this scrape is stopped)
        let a = FreeArt::new(&cache, &["launchbox".to_string(), "libretro".to_string()], Arc::new(AtomicBool::new(true))).unwrap();
        let mut rom = vec![0u8; 0xC0];
        rom[0xAC..0xB0].copy_from_slice(b"BPRE");
        let look = |file: &str, crc: Option<&'static str>, known: &[&str]| {
            let path = cache.join(file);
            std::fs::write(&path, &rom).unwrap();
            let known: Vec<String> = known.iter().map(|k| k.to_string()).collect();
            let (a, stem) = (&a, file.trim_end_matches(".gba").to_string());
            async move {
                let g = Wanted { folder: "gba", path: &path, stem: &stem, crc, known: &known, picked: false, prefs: &[] };
                let (urls, guess) = a.media(&g).await;
                let photos: Vec<&str> = urls.iter().map(|u| u.rsplit('/').next().unwrap()).chain(guess.then_some("?")).collect();
                (a.names(&g).await.0, photos.join(" "))
            }
        };
        // the hack's own cartridge
        let (names, photo) = look("Pokemon Unbound (v2.1.1.1).gba", None, &[]).await;
        assert_eq!((names, photo.as_str()), (vec!["Pokemon Unbound (v2.1.1.1)".to_string()], "unbound.png"));
        // LaunchBox has its box only: not the other game's cartridge
        assert_eq!(look("Pokemon FireRed Evolution v1.2.gba", None, &[]).await.1, "");
        // nobody knows it: the game it was made from
        let (names, photo) = look("1636 - Pokemon Fire Red (U)(Squirrels).gba", None, &[]).await;
        assert_eq!((names.len(), names[1].as_str(), photo.as_str()), (2, fire_red, "red.png ?"));
        // ScreenScraper says it is that one, or another
        assert_eq!(look("game.gba", None, &["Pokémon FireRed Version"]).await.1, "red.png");
        assert_eq!(look("game.gba", None, &["Pokemon Some Unknown Hack"]).await.0, ["game", "Pokemon Some Unknown Hack"]);
        // the game itself, by its title or its checksum
        assert_eq!(look("Pokemon - Fire Red Version (U).gba", None, &[]).await.0, [fire_red, "Pokemon - Fire Red Version (U)"]);
        let (names, photo) = look("totally other name.gba", Some("DD88761C"), &[]).await;
        assert_eq!((names[0].as_str(), photo.as_str()), (fire_red, "red.png"));
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// The whole chain on the network, as a scrape runs it: fake game
    /// files named like real dumps, each source on its own, then the label.
    /// cargo test freeart::tests::live_chain -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_chain() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let base = std::env::temp_dir().join(format!("x7chain-{}", std::process::id()));
        let cache = base.join("cache");
        let roms = base.join("roms");
        let games: &[(&str, &str, Kind)] = &[
            ("nes", "Super Mario Bros. 3 (USA).nes", Kind::Box),
            ("gba", "Advance Wars (USA).gba", Kind::Box),
            ("pokemini", "Pokemon Tetris (Europe) (En,Fr,De).min", Kind::Box),
            ("colecovision", "Donkey Kong (USA).col", Kind::Box),
            ("amstradcpc", "Gryzor (1987)(Ocean).dsk", Kind::Box),
            ("psx", "Crash Bandicoot (USA).cue", Kind::Box),
            ("mame", "sf2.zip", Kind::Title),
            ("fbneo", "mslug.zip", Kind::Title),
        ];
        let prefs: Vec<String> = vec!["USA".into(), "World".into(), "Europe".into(), "Japan".into()];
        for src in ["libretro", "launchbox", "thegamesdb"] {
            let fa = FreeArt::new(&cache, &[src.to_string()], Arc::new(AtomicBool::new(false))).unwrap();
            let folders: Vec<String> = games.iter().map(|g| g.0.to_string()).collect();
            let cancel = AtomicBool::new(false);
            let t0 = std::time::Instant::now();
            let w = rt.block_on(fa.prepare(&folders, true, &|m| eprintln!("  .. {m}"), &cancel));
            eprintln!("{src}: prepared in {:.1}s {w:?}", t0.elapsed().as_secs_f64());
            for (folder, file, kind) in games {
                let dir = roms.join(folder);
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join(file);
                std::fs::write(&path, b"not a real dump").unwrap();
                let stem = file.rsplit_once('.').map_or(*file, |(s, _)| s);
                let g = Wanted { folder, path: &path, stem, crc: None, known: &[], picked: false, prefs: &prefs };
                let r = rt.block_on(fa.find(src, &g, *kind));
                match r {
                    Ok(Some((bytes, _))) => {
                        let sys = crate::systems::by_folder(folder).unwrap();
                        let shows = if *kind == Kind::Title { Shows::Screen } else { Shows::Box };
                        let loss = fit::sticker(&bytes, sys, shows).map(|s| s.loss);
                        eprintln!("  {src:10} {folder:12} {file:40} -> {} bytes, cut off {loss:.2?}", bytes.len());
                    }
                    Ok(None) => eprintln!("  {src:10} {folder:12} {file:40} -> not found"),
                    Err(e) => eprintln!("  {src:10} {folder:12} {file:40} -> ERROR {e}"),
                }
                // the photos of its cartridge
                for url in rt.block_on(fa.media(&g)).0.iter().take(3) {
                    let sys = crate::systems::by_folder(folder).unwrap();
                    let loss = rt.block_on(fa.get(url)).map(|b| b.map(|b| fit::sticker(&b, sys, Shows::Media).map(|s| s.loss)));
                    eprintln!("  {src:10} {folder:12} {file:40} -> photo {url}, cut off {loss:.2?}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&roms);
    }
}