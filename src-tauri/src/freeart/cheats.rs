// SPDX-License-Identifier: GPL-3.0-or-later
//! Cheat files from libretro-database's archive (RetroArch's "Update
//! Cheats"): for a game whose system has a cheat file there, the file goes
//! to the card as cheats/<system>/<game file>.cht, and the cheat-device
//! endings with it ("<game file> (Action Replay).cht"), as the console looks
//! them up: the content file's name with ".cht", in the folder named like
//! the system's folder under roms/ (X7 Game's 0015-x7-cheats.patch). The
//! games are known the way the pictures are: by the file itself (its CRC or
//! serial in libretro's DAT), else by its name. A cheat file that is on the
//! card already is left as it is, for the console writes the toggled cheats
//! back to it. "(Rumbles)" files are not cheats and are never copied.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::libretro;
use super::net;
use super::FreeArt;
use crate::scan::{self, Game};
use crate::scrape::ScrapeRequest;
use crate::systems;

/// RetroArch's "Update Cheats" archive: the libretro-database cheats.
pub const URL: &str = "https://buildbot.libretro.com/assets/frontend/cheats.zip";
/// a copy that is this old is asked for again (as a DAT is)
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// The cheat-device endings libretro-database puts on its names, in the
/// order the console tries them. "(Rumbles)" is not a cheat.
pub const ENDINGS: [&str; 8] = [
    "GameShark",
    "Action Replay",
    "Game Genie",
    "Game Buster",
    "Code Breaker",
    "CodeBreaker",
    "Xploder",
    "Pro Action Replay",
];

/// The folder of the archive that holds a system's cheats; None: it has
/// none (the archive has no folder for it). The names are libretro-database's:
/// mostly those of the systems' DATs. libretro-database keeps the Amstrad
/// cheats under its GX4000; the FBNeo sets serve both arcade folders; the
/// archive has no MAME cheats (FBNeo's are not the MAME cores').
pub fn folder_for(folder: &str) -> Option<&'static str> {
    Some(match folder {
        "nes" => "Nintendo - Nintendo Entertainment System",
        "fds" => "Nintendo - Family Computer Disk System",
        "snes" => "Nintendo - Super Nintendo Entertainment System",
        "gb" => "Nintendo - Game Boy",
        "gbc" => "Nintendo - Game Boy Color",
        "gba" => "Nintendo - Game Boy Advance",
        "virtualboy" => "Nintendo - Virtual Boy",
        "mastersystem" => "Sega - Master System - Mark III",
        "megadrive" => "Sega - Mega Drive - Genesis",
        "gamegear" => "Sega - Game Gear",
        "sg1000" => "Sega - SG-1000",
        "segacd" => "Sega - Mega-CD - Sega CD",
        "sega32x" => "Sega - 32X",
        "pcengine" => "NEC - PC Engine - TurboGrafx 16",
        "pcenginecd" => "NEC - PC Engine CD - TurboGrafx-CD",
        "supergrafx" => "NEC - PC Engine SuperGrafx",
        "pcfx" => "NEC - PC-FX",
        "ngp" => "SNK - Neo Geo Pocket",
        "ngpc" => "SNK - Neo Geo Pocket Color",
        "wswan" => "Bandai - WonderSwan",
        "wswanc" => "Bandai - WonderSwan Color",
        "atari2600" => "Atari - 2600",
        "atari5200" => "Atari - 5200",
        "atari7800" => "Atari - 7800",
        "lynx" => "Atari - Lynx",
        "colecovision" => "Coleco - ColecoVision",
        "intellivision" => "Mattel - Intellivision",
        "msx1" => "Microsoft - MSX",
        "msx2" => "Microsoft - MSX2",
        "zxspectrum" => "Sinclair - ZX Spectrum +3",
        "amstradcpc" => "Amstrad - GX4000",
        "atari800" => "Atari - 8-bit Family",
        "thomson" => "Thomson - MOTO",
        "dos" => "DOS",
        "tic80" => "TIC-80",
        "psx" => "Sony - PlayStation",
        "neogeo" | "fbneo" => "FBNeo - Arcade Games",
        _ => return None,
    })
}

/// The name the console gives the game's cheat file without its ".cht":
/// the content file's name without its extension (the start file's, for a
/// game in a folder).
pub fn content_stem(g: &Game) -> &str {
    let name = scan::last_part(&g.rel);
    let end = if scan::p8_png(name) {
        Some(name.len() - 7)
    } else {
        name.rfind('.').filter(|&i| i > 0)
    };
    &name[..end.unwrap_or(name.len())]
}

/// What the copy did.
#[derive(Debug, Default)]
pub struct Added {
    /// games that got at least one new cheat file
    pub games: usize,
    /// files or systems that could not be written (one per kind)
    pub warnings: Vec<String>,
}

/// The archive's files for one name: the name itself, then with each
/// cheat-device ending. (what is added to the game's file name, the entry).
/// The names are not told apart by case (the card is not, and FBNeo's
/// cheats are lower case set names).
fn found_for(name: &str, cheats: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lower = name.to_lowercase();
    if let Some(e) = cheats.get(&lower) {
        out.push((String::new(), e.clone()));
    }
    for ending in ENDINGS {
        let key = format!("{lower} ({})", ending.to_lowercase());
        if let Some(e) = cheats.get(&key) {
            out.push((format!(" ({ending})"), e.clone()));
        }
    }
    out
}

/// What the archive has for a game, trying its names in order: the first
/// name with any file wins. (what is added to the game's file name, the
/// entry); empty: none of the names has a cheat file.
pub fn found(names: &[String], cheats: &HashMap<String, String>) -> Vec<(String, String)> {
    for n in names {
        let hits = found_for(n, cheats);
        if !hits.is_empty() {
            return hits;
        }
    }
    Vec::new()
}

/// The names a game's cheats are looked for by: what libretro's DAT knows
/// the file as first (the dump it is), then the file's own names.
fn names_for(identified: Vec<String>, target: &str, key: String) -> Vec<String> {
    let mut names = identified;
    for n in [target.to_string(), key] {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    names
}

/// The files to write for a game whose content file is `<target>.<ext>`:
/// (archive entry, card file) for each of its cheat files. Empty: none.
fn plan_game(
    target: &str,
    names: &[String],
    cheats: &HashMap<String, String>,
    dir: &Path,
) -> Vec<(String, PathBuf)> {
    found(names, cheats)
        .into_iter()
        .map(|(suffix, entry)| (entry, dir.join(format!("{target}{suffix}.cht"))))
        .collect()
}

/// The names of the wanted systems' cheats in the archive: per system
/// folder, the file's name without ".cht" in lower case -> the archive
/// entry.
fn read_index(
    path: &Path,
    wanted: &[(String, &'static str)],
) -> Result<HashMap<String, HashMap<String, String>>, String> {
    let f = File::open(path).map_err(|e| format!("The cheats could not be read: {e}"))?;
    let mut ar =
        zip::ZipArchive::new(f).map_err(|e| format!("The cheats could not be read: {e}"))?;
    let mut out: HashMap<String, HashMap<String, String>> = HashMap::new();
    for i in 0..ar.len() {
        let Ok(z) = ar.by_index_raw(i) else { continue };
        if z.is_dir() {
            continue;
        }
        let entry = match z.name() {
            Ok(n) => n.into_owned(),
            Err(_) => continue,
        };
        let Some((top, rest)) = entry.split_once('/') else { continue };
        if rest.contains('/') {
            continue;
        }
        let Some((stem, ext)) = rest.rsplit_once('.') else { continue };
        if !ext.eq_ignore_ascii_case("cht") {
            continue;
        }
        let stem = stem.to_lowercase();
        // (rumble-pak files, not cheats; two in the archive lack the space)
        if stem.ends_with("rumbles)") {
            continue;
        }
        for (folder, lib) in wanted {
            if *lib == top {
                out.entry(folder.clone())
                    .or_default()
                    .insert(stem.clone(), entry.clone());
            }
        }
    }
    Ok(out)
}

/// Writes the planned files; one that is on the card already stays as it
/// is. One file that cannot be written is told of and the rest go on.
/// Returns how many games got at least one file, and the warnings.
fn write_files(zip: &Path, plan: &[Vec<(String, PathBuf)>]) -> Result<(usize, Vec<String>), String> {
    let f = File::open(zip).map_err(|e| format!("The cheats could not be read: {e}"))?;
    let mut ar =
        zip::ZipArchive::new(f).map_err(|e| format!("The cheats could not be read: {e}"))?;
    let mut games = 0;
    let mut warn: Vec<String> = Vec::new();
    for files in plan {
        let mut wrote = false;
        for (entry, dest) in files {
            if dest.exists() {
                continue;
            }
            let r = (|| -> Result<(), String> {
                let mut z = ar
                    .by_name(entry)
                    .map_err(|e| format!("The cheats could not be read: {e}"))?;
                let mut data = Vec::with_capacity(z.size() as usize);
                z.read_to_end(&mut data)
                    .map_err(|e| format!("The cheats could not be read: {e}"))?;
                if let Some(d) = dest.parent() {
                    std::fs::create_dir_all(d)
                        .map_err(|e| format!("The cheats could not be written: {e}"))?;
                }
                crate::gamelist::write_atomic(dest, &data)
                    .map_err(|e| format!("The cheats could not be written: {e}"))
            })();
            match r {
                Ok(()) => wrote = true,
                Err(e) => {
                    if warn.len() < 3 && !warn.contains(&e) {
                        warn.push(e);
                    }
                }
            }
        }
        games += usize::from(wrote);
    }
    Ok((games, warn))
}

/// Copies the games' cheat files into the card's cheats/<system>/: the
/// games the scrape is about (its systems, a single game, and on from a
/// stopped scrape the same games the stickers are for). A game that has
/// its cheat file (`<game>.cht`) already is not looked at. What libretro's
/// DAT knows the file as (its checksum or serial, as for the pictures) is
/// tried first, then the game's own names; files bigger than `hash_limit`
/// go by their names (a PSX or Sega CD disc by its serial). Returns how
/// many games got a new cheat file, and what could not be written; Err:
/// the archive could not be had (the scrape goes on without the cheats).
pub async fn copy(
    free: &FreeArt,
    cache: &Path,
    card: &Path,
    req: &ScrapeRequest,
    hash_limit: u64,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
) -> Result<Added, String> {
    let from = req
        .from
        .as_ref()
        .and_then(|f| Some((systems::turn(&f.folder)?, f.key.clone())));
    let wanted: Vec<(String, &'static str)> = systems::scraped()
        .enumerate()
        .filter(|(i, s)| {
            (req.folders.is_empty() || req.folders.iter().any(|f| f == s.folder))
                && !from.as_ref().is_some_and(|(at, _)| *i < *at)
        })
        .filter_map(|(_, s)| folder_for(s.folder).map(|lib| (s.folder.to_string(), lib)))
        .collect();
    if wanted.is_empty() {
        return Ok(Added::default());
    }
    if cancel.load(Ordering::SeqCst) {
        return Err("stopped".into());
    }
    // the archive: downloaded when it is not on this computer or a month old
    let zip = cache.join("libretro").join("cheats.zip");
    let (there, stale) = libretro::file_state(&zip, MAX_AGE).await;
    if !there || stale {
        if let Some(d) = zip.parent() {
            let _ = tokio::fs::create_dir_all(d).await;
        }
        progress("Downloading cheats...".into());
        let r = free
            .net
            .download_to(
                URL,
                &zip,
                None,
                &net::BIG,
                &|done, total| {
                    progress(format!(
                        "Downloading cheats: {}",
                        net::megabytes(done, total)
                    ));
                },
                cancel,
            )
            .await;
        if let Err(e) = r {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            if !there {
                return Err(format!("The cheats could not be downloaded: {e}"));
            }
            // (the month-old copy is used)
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err("stopped".into());
    }
    let (zip_index, wanted_index) = (zip.clone(), wanted.clone());
    let read = tokio::task::spawn_blocking(move || read_index(&zip_index, &wanted_index)).await;
    let index = match read {
        Ok(Ok(index)) => index,
        Ok(Err(e)) => {
            // a cut or wrong file is not used again for the next month
            let _ = tokio::fs::remove_file(&zip).await;
            return Err(e);
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&zip).await;
            return Err(format!("The cheats could not be read: {e}"));
        }
    };
    let mut out = Added::default();
    for (i, sys) in systems::scraped().enumerate() {
        let folder = sys.folder;
        let Some(cheats) = index.get(folder) else { continue };
        let sys_dir = card.join("roms").join(folder);
        if !sys_dir.is_dir() {
            continue;
        }
        progress(format!("Cheats: {}...", sys.name));
        let games = {
            let dir = sys_dir.clone();
            tokio::task::spawn_blocking(move || scan::scan(&dir))
                .await
                .unwrap_or_default()
        };
        let dest = card.join("cheats").join(folder);
        let mut plan: Vec<Vec<(String, PathBuf)>> = Vec::new();
        for g in games {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            if req.keys.as_ref().is_some_and(|keys| !keys.contains(&g.key)) {
                continue;
            }
            if from
                .as_ref()
                .is_some_and(|(at, key)| i == *at && crate::scrape::by_file(&g.key, key).is_lt())
            {
                continue;
            }
            let target = content_stem(&g);
            // the console uses <game>.cht first: with it there the game has
            // its cheats
            if dest.join(format!("{target}.cht")).exists() {
                continue;
            }
            // what libretro's DAT knows the file as (a disc's serial, its
            // track's or the file's CRC, the dump's name) comes first: a
            // file that is named otherwise gets its own dump's cheats, not
            // those of a file it is named like
            let path = sys_dir.join(&g.rel);
            let size = std::fs::metadata(&path).map_or(0, |m| m.len());
            let look = size <= hash_limit || matches!(folder, "psx" | "segacd");
            let id = if look {
                free.libretro.identify(folder, &path, None).await
            } else {
                libretro::Identified::default()
            };
            let names = names_for(id.names, target, crate::scrape::file_stem(&g));
            let files = plan_game(target, &names, cheats, &dest);
            if !files.is_empty() {
                plan.push(files);
            }
        }
        if !plan.is_empty() {
            let (zip2, plan2) = (zip.clone(), plan);
            let (games, warn) = tokio::task::spawn_blocking(move || write_files(&zip2, &plan2))
                .await
                .map_err(|e| format!("The cheats could not be written: {e}"))??;
            out.games += games;
            for w in warn {
                if !out.warnings.contains(&w) {
                    out.warnings.push(w);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folders of RetroArch's cheats archive (its central directory).
    const ARCHIVE_FOLDERS: &[&str] = &[
        "Amstrad - GX4000",
        "Atari - 2600",
        "Atari - 5200",
        "Atari - 7800",
        "Atari - 8-bit Family",
        "Atari - Jaguar",
        "Atari - Lynx",
        "Bandai - WonderSwan",
        "Bandai - WonderSwan Color",
        "ChaiLove",
        "Coleco - ColecoVision",
        "DOS",
        "FBNeo - Arcade Games",
        "Mattel - Intellivision",
        "Microsoft - MSX",
        "Microsoft - MSX2",
        "NEC - PC Engine - TurboGrafx 16",
        "NEC - PC Engine CD - TurboGrafx-CD",
        "NEC - PC Engine SuperGrafx",
        "NEC - PC-FX",
        "Nintendo - Family Computer Disk System",
        "Nintendo - Game Boy",
        "Nintendo - Game Boy Advance",
        "Nintendo - Game Boy Color",
        "Nintendo - Nintendo 64",
        "Nintendo - Nintendo 64 (Aleck64)",
        "Nintendo - Nintendo 64 (Unreleased)",
        "Nintendo - Nintendo 64 (iQue)",
        "Nintendo - Nintendo DS",
        "Nintendo - Nintendo Entertainment System",
        "Nintendo - Satellaview",
        "Nintendo - Super Nintendo Entertainment System",
        "Nintendo - Virtual Boy",
        "PrBoom",
        "PuzzleScript",
        "SNK - Neo Geo Pocket",
        "SNK - Neo Geo Pocket Color",
        "Sega - 32X",
        "Sega - Dreamcast",
        "Sega - Game Gear",
        "Sega - Master System - Mark III",
        "Sega - Mega Drive - Genesis",
        "Sega - Mega-CD - Sega CD",
        "Sega - SG-1000",
        "Sega - Saturn",
        "Sinclair - ZX Spectrum +3",
        "Sony - PlayStation",
        "Sony - PlayStation Portable",
        "TIC-80",
        "Thomson - MOTO",
        "Wolfenstein 3D",
    ];

    fn game(key: &str, rel: &str) -> Game {
        Game {
            key: key.into(),
            rel: rel.into(),
            sub_folder: key != rel,
            ..Default::default()
        }
    }

    #[test]
    fn folders_and_names() {
        // every system that has cheats in the archive reports its folder
        // there, and none reports one the archive does not have
        for s in systems::SYSTEMS {
            if let Some(lib) = folder_for(s.folder) {
                assert!(ARCHIVE_FOLDERS.contains(&lib), "{} -> {}", s.folder, lib);
            }
        }
        assert_eq!(folder_for("nes"), Some("Nintendo - Nintendo Entertainment System"));
        assert_eq!(folder_for("snes"), Some("Nintendo - Super Nintendo Entertainment System"));
        assert_eq!(folder_for("segacd"), Some("Sega - Mega-CD - Sega CD"));
        assert_eq!(folder_for("dos"), Some("DOS"));
        assert_eq!(folder_for("tic80"), Some("TIC-80"));
        assert_eq!(folder_for("fbneo"), Some("FBNeo - Arcade Games"));
        assert_eq!(folder_for("amstradcpc"), Some("Amstrad - GX4000"));
        assert_eq!(folder_for("mame"), None);
        assert_eq!(folder_for("pokemini"), None);
        assert_eq!(folder_for("pico8"), None);
        // the content file's name: the start file's, for a game in a folder
        assert_eq!(content_stem(&game("Super Mario World (USA).sfc", "Super Mario World (USA).sfc")), "Super Mario World (USA)");
        assert_eq!(content_stem(&game("Sub/Game.sfc", "Sub/Game.sfc")), "Game");
        assert_eq!(content_stem(&game("Final Fantasy VII (USA)", "Final Fantasy VII (USA)/FF7.m3u")), "FF7");
        assert_eq!(content_stem(&game("Game (USA).chd", "Game (USA).chd")), "Game (USA)");
        assert_eq!(content_stem(&game("noext", "noext")), "noext");
        // the names a game goes by in the archive: the start file's, then
        // the folder's
        let g = game("Final Fantasy VII (USA)", "Final Fantasy VII (USA)/FF7.m3u");
        assert_eq!(crate::scrape::file_stem(&g), "Final Fantasy VII (USA)");
    }

    #[test]
    fn picks_the_files() {
        let mut cheats = HashMap::new();
        for n in ["game (usa)", "game (usa) (action replay)", "game (usa) (rumbles)", "other", "msh"] {
            cheats.insert(n.to_string(), format!("fold/{n}.cht"));
        }
        // the name itself first, then the endings in their order; Rumbles never
        let hits = found(&["Game (USA)".into()], &cheats);
        let suffixes: Vec<&str> = hits.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(suffixes, ["", " (Action Replay)"]);
        // the first name that has any wins
        assert!(found(&["Nothing".into(), "Other".into(), "Game (USA)".into()], &cheats).len() == 1);
        assert!(found(&["Nothing".into()], &cheats).is_empty());
        assert!(found(&[], &cheats).is_empty());
        // the archive's lower case set names find a file named in capitals,
        // and the card file keeps the game file's capitals
        let dir = Path::new("E:/cheats/fbneo");
        let plan = plan_game("MSH", &["MSH".into()], &cheats, dir);
        let names: Vec<String> = plan.iter().map(|(_, d)| d.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["MSH.cht"]);
        let dir = Path::new("E:/cheats/snes");
        let plan = plan_game("Game", &["Game (USA)".into()], &cheats, dir);
        let names: Vec<String> = plan.iter().map(|(_, d)| d.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Game.cht", "Game (Action Replay).cht"]);
        assert!(plan.iter().all(|(_, d)| d.parent() == Some(dir)));
    }

    #[test]
    fn names_try_the_dump_first() {
        // a file named like another dump: the identified name wins over the
        // name it has
        let names = names_for(
            vec!["Super Mario World (USA)".into()],
            "Super Mario World (World)",
            "Super Mario World (World)".into(),
        );
        assert_eq!(names, ["Super Mario World (USA)", "Super Mario World (World)"]);
        let mut cheats = HashMap::new();
        cheats.insert("super mario world (usa)".to_string(), "usa".to_string());
        cheats.insert("super mario world (world) (action replay)".to_string(), "world".to_string());
        let hits = found(&names, &cheats);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, "usa");
        // nothing identified: the file's names, the start file's first
        let names = names_for(vec![], "FF7", "Final Fantasy VII (USA)".into());
        assert_eq!(names, ["FF7", "Final Fantasy VII (USA)"]);
        // no name twice
        let names = names_for(vec!["Game (USA)".into()], "Game (USA)", "Game (USA)".into());
        assert_eq!(names, ["Game (USA)"]);
    }

    #[test]
    fn index_and_write() {
        let dir = std::env::temp_dir().join(format!("x7cheats-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("cheats.zip");
        let mut w = zip::ZipWriter::new(File::create(&zip).unwrap());
        let opt = zip::write::SimpleFileOptions::default();
        for (entry, data) in [
            ("Nintendo - Super Nintendo Entertainment System/Game (USA).cht", "cheats = 1"),
            ("Nintendo - Super Nintendo Entertainment System/Game (USA) (Action Replay).cht", "ar"),
            ("Nintendo - Super Nintendo Entertainment System/Game (USA) (Rumbles).cht", "r"),
            ("Nintendo - Super Nintendo Entertainment System/Rumbles).cht", "bad"),
            ("Atari - 5200/Asteroids-Vectoredition(Rumbles).cht", "bad"),
            ("Sega - Mega Drive - Genesis/Game (USA).cht", "md"),
            ("Nintendo - Super Nintendo Entertainment System/Sub/Deep.cht", "deep"),
            ("Nintendo - Super Nintendo Entertainment System/readme.txt", "txt"),
        ] {
            w.start_file(entry, opt).unwrap();
            use std::io::Write;
            w.write_all(data.as_bytes()).unwrap();
        }
        w.finish().unwrap();

        let wanted = vec![
            ("snes".to_string(), "Nintendo - Super Nintendo Entertainment System"),
            ("atari5200".to_string(), "Atari - 5200"),
        ];
        let index = read_index(&zip, &wanted).unwrap();
        let snes = &index["snes"];
        assert_eq!(snes.len(), 2);
        assert!(snes.contains_key("game (usa)"));
        assert!(!snes.keys().any(|k| k.ends_with("rumbles)")));
        assert!(!snes.contains_key("sub/deep"));
        assert!(!index.contains_key("atari5200"));
        assert!(!index.contains_key("megadrive"));

        // the card files, named after the game file
        let card = dir.join("card");
        let dest = card.join("cheats").join("snes");
        let plan = vec![plan_game(
            "Super Game (USA)",
            &["Game (USA)".into()],
            snes,
            &dest,
        )];
        let (n, warn) = write_files(&zip, &plan).unwrap();
        assert_eq!((n, warn.len()), (1, 0));
        assert_eq!(std::fs::read_to_string(dest.join("Super Game (USA).cht")).unwrap(), "cheats = 1");
        assert_eq!(std::fs::read_to_string(dest.join("Super Game (USA) (Action Replay).cht")).unwrap(), "ar");
        assert!(!dest.join("Super Game (USA) (Rumbles).cht").exists());
        // a file that is on the card already stays as it is (toggled cheats)
        std::fs::write(dest.join("Super Game (USA).cht"), "my toggles").unwrap();
        let (n, warn) = write_files(&zip, &plan).unwrap();
        assert_eq!((n, warn.len()), (0, 0));
        assert_eq!(std::fs::read_to_string(dest.join("Super Game (USA).cht")).unwrap(), "my toggles");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
