// SPDX-License-Identifier: GPL-3.0-or-later
//! Box art from the sources that need no account, the ones MainUI uses
//! besides ScreenScraper (MainUI app/.../scraper/FreeArt.kt):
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
    /// the title screen (the arcade boards: fbneo, mame)
    Title,
}

/// Every picture source, in the order they are tried: (settings id,
/// the name shown).
pub const SOURCES: &[(&str, &str)] = &[
    ("ss", "ScreenScraper"),
    ("libretro", "libretro thumbnails"),
    ("launchbox", "LaunchBox"),
    ("thegamesdb", "TheGamesDB"),
];

/// the name shown for a source id
pub fn source_name(id: &str) -> &'static str {
    SOURCES.iter().find(|(k, _)| *k == id).map_or("?", |(_, n)| n)
}

/// A picture a free source found.
pub struct Art {
    pub bytes: Vec<u8>,
    /// the source's id ("libretro", "launchbox", "thegamesdb")
    pub source: &'static str,
}

/// The free sources of one scrape: their per-run caches and lookups.
pub struct FreeArt {
    net: Arc<Net>,
    cache: PathBuf,
    /// the free sources turned on, in the order they are tried
    order: Vec<&'static str>,
    libretro: libretro::Session,
    launchbox: Arc<launchbox::Session>,
    tgdb: Arc<thegamesdb::Session>,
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
        let order = SOURCES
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
            order,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// some free source covers the system folder
    pub fn supports(&self, folder: &str) -> bool {
        self.order.iter().any(|s| match *s {
            "libretro" => !libretro::sources(folder).is_empty(),
            "launchbox" => launchbox::supports(folder),
            "thegamesdb" => thegamesdb::supports(folder),
            _ => false,
        })
    }

    /// Before the games: the LaunchBox and TheGamesDB databases are read
    /// into their indexes when the scrape's systems need them (a download
    /// of about 110 MB and 40 MB, once a month). download false: only an
    /// index that is there already is used (a single game's scrape).
    /// Returns the warnings.
    pub async fn prepare(
        &self,
        folders: &[String],
        download: bool,
        progress: &(dyn Fn(String) + Send + Sync),
        cancel: &AtomicBool,
    ) -> Vec<String> {
        let mut warn = Vec::new();
        if self.order.contains(&"launchbox")
            && folders.iter().any(|f| launchbox::supports(f))
            && !launchbox::ensure(&self.net, &self.cache, progress, cancel, download).await
            && download
            && !cancel.load(Ordering::SeqCst)
        {
            warn.push("The LaunchBox database could not be downloaded: it was left out".to_string());
        }
        if !cancel.load(Ordering::SeqCst)
            && self.order.contains(&"thegamesdb")
            && folders.iter().any(|f| thegamesdb::supports(f))
            && !thegamesdb::ensure(&self.net, &self.cache, progress, cancel, download).await
            && download
            && !cancel.load(Ordering::SeqCst)
        {
            warn.push("The TheGamesDB database could not be downloaded: it was left out".to_string());
        }
        warn
    }

    /// The box front (or, for the arcade boards, the title screen) of the
    /// game whose startable file is `path`. Ok(None): no source has it;
    /// Err: none had it and some source could not be asked (the network).
    /// `file_stem`: the name to match by title (the game's file or folder
    /// name without its extension); `prefs`: No-Intro region words in the
    /// user's order; `crc`: the file's CRC32 when it was read already.
    pub async fn find(
        &self,
        folder: &str,
        path: &Path,
        file_stem: &str,
        kind: Kind,
        prefs: &[String],
        crc: Option<&str>,
    ) -> Result<Option<Art>, String> {
        let mut err: Option<String> = None;
        // the canonical names (libretro's DATs), for LaunchBox and
        // TheGamesDB's title match too: read once
        let mut names: Option<Vec<String>> = None;
        for src in &self.order {
            match *src {
                "libretro" => match self.libretro.find(folder, path, file_stem, kind, prefs, crc).await {
                    Ok(Some(f)) if is_picture(&f.bytes) => return Ok(Some(Art { bytes: f.bytes, source: "libretro" })),
                    Ok(_) => {}
                    Err(e) => {
                        err.get_or_insert(e);
                    }
                },
                "launchbox" | "thegamesdb" => {
                    let lb = *src == "launchbox";
                    if !(if lb { launchbox::supports(folder) } else { thegamesdb::supports(folder) }) {
                        continue;
                    }
                    if names.is_none() {
                        let mut n: Vec<String> = self.libretro.identify(folder, path, crc).await.into_iter().take(4).collect();
                        if !n.iter().any(|x| x == file_stem) {
                            n.push(file_stem.to_string());
                        }
                        names = Some(n);
                    }
                    let names = names.as_deref().unwrap_or_default();
                    // the index lookups read and parse files: off the async threads
                    let (f, n, pr) = (folder.to_string(), names.to_vec(), prefs.to_vec());
                    let url = if lb {
                        let s = self.launchbox.clone();
                        tokio::task::spawn_blocking(move || s.image_url_for(&f, &n, kind, &pr)).await.ok().flatten()
                    } else {
                        let p = path.to_path_buf();
                        let sf = folder.to_string();
                        let serials = tokio::task::spawn_blocking(move || romident::serials(&p, &sf))
                            .await
                            .unwrap_or_default();
                        let s = self.tgdb.clone();
                        tokio::task::spawn_blocking(move || s.image_url_for(&f, &serials, &n, kind, &pr)).await.ok().flatten()
                    };
                    let Some(url) = url else { continue };
                    match self.net.get(&url).await {
                        Ok(Some(b)) if is_picture(&b) => {
                            return Ok(Some(Art { bytes: b, source: if lb { "launchbox" } else { "thegamesdb" } }))
                        }
                        Ok(_) => {}
                        Err(e) => {
                            err.get_or_insert(e);
                        }
                    }
                }
                _ => {}
            }
        }
        match err {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                let r = rt.block_on(fa.find(folder, &path, stem, *kind, &prefs, None));
                match r {
                    Ok(Some(a)) => {
                        let sys = crate::systems::by_folder(folder).unwrap();
                        let fit = if *kind == Kind::Title { crate::label::Fit::Screen } else { crate::label::Fit::Crop };
                        let lab = crate::label::convert(&a.bytes, sys.aspect(), fit);
                        eprintln!("  {src:10} {folder:12} {file:40} -> {} bytes from {}, label {:?}", a.bytes.len(), a.source, lab.as_ref().map(|(w, h, _)| (*w, *h)));
                    }
                    Ok(None) => eprintln!("  {src:10} {folder:12} {file:40} -> not found"),
                    Err(e) => eprintln!("  {src:10} {folder:12} {file:40} -> ERROR {e}"),
                }
            }
        }
        let _ = std::fs::remove_dir_all(&roms);
    }
}