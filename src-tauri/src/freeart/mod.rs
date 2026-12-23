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
pub mod launchbox;
pub mod libretro;
pub mod net;
pub mod romident;
pub mod thegamesdb;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use net::Net;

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

const NO_LAUNCHBOX: &str = "The LaunchBox database could not be downloaded: it was left out";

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

    /// some free source covers the system folder
    pub fn supports(&self, folder: &str) -> bool {
        self.on.iter().any(|s| self.has(s, folder))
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
        if download {
            let _ = self.asked.set(());
        }
        if folders.iter().any(|f| self.has("launchbox", f))
            && !launchbox::ensure(&self.net, &self.cache, progress, cancel, download).await
            && download
            && !cancel.load(Ordering::SeqCst)
        {
            warn.push(NO_LAUNCHBOX.to_string());
        }
        if !cancel.load(Ordering::SeqCst)
            && folders.iter().any(|f| self.has("thegamesdb", f))
            && !thegamesdb::ensure(&self.net, &self.cache, progress, cancel, download).await
            && download
            && !cancel.load(Ordering::SeqCst)
        {
            warn.push("The TheGamesDB database could not be downloaded: it was left out".to_string());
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
        let mut failed = false;
        self.asked
            .get_or_init(|| async {
                if launchbox::has_photos(&self.cache) {
                    return;
                }
                launchbox::ensure(&self.net, &self.cache, progress, cancel, true).await;
                failed = !launchbox::has_photos(&self.cache) && !cancel.load(Ordering::SeqCst);
                self.launchbox.forget();
            })
            .await;
        failed.then(|| NO_LAUNCHBOX.to_string())
    }

    /// The names to look a game up by at LaunchBox and TheGamesDB: the
    /// canonical ones (libretro's DATs), the file's own, then
    /// ScreenScraper's.
    async fn names(&self, g: &Wanted<'_>) -> Vec<String> {
        if g.picked {
            return g.known.to_vec();
        }
        let mut n: Vec<String> = self.libretro.identify(g.folder, g.path, g.crc).await.into_iter().take(4).collect();
        for name in std::iter::once(g.stem).chain(g.known.iter().map(String::as_str)) {
            if !n.iter().any(|x| x == name) {
                n.push(name.to_string());
            }
        }
        n
    }

    /// The pictures of the game's cartridge or disc from the front, the
    /// best first: their URLs, for [FreeArt::get]. LaunchBox is the one
    /// source that has them ([MEDIA_SOURCE]).
    pub async fn media(&self, g: &Wanted<'_>) -> Vec<String> {
        if !self.has(MEDIA_SOURCE, g.folder) {
            return Vec::new();
        }
        let n = self.names(g).await;
        let (s, f, pr) = (self.launchbox.clone(), g.folder.to_string(), g.prefs.to_vec());
        // it reads and parses files: off the async threads
        tokio::task::spawn_blocking(move || s.media_urls(&f, &n, &pr)).await.unwrap_or_default()
    }

    /// A picture by its URL. Ok(None): it is not there, or not a picture.
    pub async fn get(&self, url: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.net.get(url).await?.filter(|b| is_picture(b)))
    }

    /// The game's picture of that kind at one source (never a photo of its
    /// cartridge: see [FreeArt::media]). Ok(None): it has none; Err: it could
    /// not be asked (the network).
    pub async fn find(&self, source: &str, g: &Wanted<'_>, kind: Kind) -> Result<Option<Vec<u8>>, String> {
        if !self.has(source, g.folder) {
            return Ok(None);
        }
        if source == "libretro" {
            let f = self.libretro.find(g, kind).await?;
            return Ok(f.map(|f| f.bytes).filter(|b| is_picture(b)));
        }
        let names = self.names(g).await;
        let (folder, path, prefs) = (g.folder.to_string(), g.path.to_path_buf(), g.prefs.to_vec());
        let (lb, tgdb) = (self.launchbox.clone(), self.tgdb.clone());
        let (launchbox, picked) = (source == "launchbox", g.picked);
        // the index lookups read and parse files: off the async threads
        let url = tokio::task::spawn_blocking(move || {
            if launchbox {
                lb.image_url_for(&folder, &names, kind, &prefs)
            } else {
                let serials = if picked { Vec::new() } else { romident::serials(&path, &folder) };
                tgdb.image_url_for(&folder, &serials, &names, kind, &prefs)
            }
        });
        match url.await.ok().flatten() {
            Some(url) => self.get(&url).await,
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::{self, Shows};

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
        let urls = d.media(&g).await;
        assert!(urls.len() == 1 && urls[0].ends_with("/contra.png"), "{urls:?}");
        assert!(d.media(&Wanted { known: &[], ..g }).await.is_empty());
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
                    Ok(Some(bytes)) => {
                        let sys = crate::systems::by_folder(folder).unwrap();
                        let shows = if *kind == Kind::Title { Shows::Screen } else { Shows::Box };
                        let loss = fit::sticker(&bytes, sys, shows).map(|s| s.loss);
                        eprintln!("  {src:10} {folder:12} {file:40} -> {} bytes, cut off {loss:.2?}", bytes.len());
                    }
                    Ok(None) => eprintln!("  {src:10} {folder:12} {file:40} -> not found"),
                    Err(e) => eprintln!("  {src:10} {folder:12} {file:40} -> ERROR {e}"),
                }
                // the photos of its cartridge
                for url in rt.block_on(fa.media(&g)).iter().take(3) {
                    let sys = crate::systems::by_folder(folder).unwrap();
                    let loss = rt.block_on(fa.get(url)).map(|b| b.map(|b| fit::sticker(&b, sys, Shows::Media).map(|s| s.loss)));
                    eprintln!("  {src:10} {folder:12} {file:40} -> photo {url}, cut off {loss:.2?}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&roms);
    }
}