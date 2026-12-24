// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding X7 Game SD cards: the data partition is the drive labelled
//! X7DATA (exFAT, or FAT32 when it was made on a PC), with the games in
//! roms/<system>/. On Windows it is a drive letter, on macOS
//! /Volumes/X7DATA, on Linux usually /media/<user>/X7DATA or
//! /run/media/<user>/X7DATA.

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::notes::Notes;
use crate::scan;
use crate::systems::{LISTED, SYSTEMS};

pub const DATA_LABEL: &str = "X7DATA";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub path: String,
    /// what the drive is called ("X7DATA (E:)")
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
    /// it is labelled X7DATA (not just a folder the user picked)
    pub x7: bool,
    /// roms/ exists
    pub has_roms: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemView {
    pub folder: String,
    pub name: String,
    pub model: String,
    pub games: usize,
    /// the games with a picture on the cartridge: a sticker, or a game
    /// file that is its own (a PICO-8 cart)
    pub labels: usize,
    /// the games without names and details because ScreenScraper could not
    /// be asked about them (notes.rs)
    pub no_details: usize,
    /// X7 Game lists the system today (the others come with its next
    /// update: their games are on the card, the console does not show them
    /// yet)
    pub listed: bool,
}

fn display_label(name: &str, mount: &Path) -> String {
    let m = mount.to_string_lossy();
    if cfg!(windows) {
        let letter = m.trim_end_matches(['\\', '/']);
        if name.is_empty() {
            letter.to_string()
        } else {
            format!("{name} ({letter})")
        }
    } else if name.is_empty() {
        m.into_owned()
    } else {
        name.to_string()
    }
}

/// A volume labelled X7DATA by its label, or by the folder it is mounted on:
/// Linux names a second one X7DATA1, also when the folder of a card that was
/// pulled out was left behind.
fn is_x7(name: &str, mount: &Path) -> bool {
    let leaf = mount.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let counted = cfg!(target_os = "linux")
        && leaf.strip_prefix(DATA_LABEL).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    name.eq_ignore_ascii_case(DATA_LABEL)
        || leaf.eq_ignore_ascii_case(DATA_LABEL)
        || counted && mount.join("roms").is_dir()
}

/// The X7 cards that are plugged in.
pub fn detect() -> Vec<Card> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return Vec::new() };
    let mut out: Vec<Card> = Vec::new();
    for d in disks.iter() {
        let mount = d.mount_point();
        let dev_name = d.name().to_string_lossy().into_owned();
        let leaf = mount
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Windows and macOS give the volume label as the name; Linux gives
        // the device, but mounts the volume under its label
        let name = if dev_name.starts_with("/dev/") || dev_name.is_empty() {
            leaf
        } else {
            dev_name
        };
        if !is_x7(&name, mount) {
            continue;
        }
        if out.iter().any(|c| Path::new(&c.path) == mount) {
            continue;
        }
        out.push(Card {
            path: mount.to_string_lossy().into_owned(),
            label: display_label(&name, mount),
            total: d.total_space(),
            free: d.available_space(),
            removable: d.is_removable(),
            x7: true,
            has_roms: mount.join("roms").is_dir(),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The X7DATA root for a folder the user picked: the folder itself when it
/// holds roms/, or the folder above roms/ or above a system folder.
pub fn root_of(pick: &Path) -> Option<PathBuf> {
    if pick.join("roms").is_dir() {
        return Some(pick.to_path_buf());
    }
    let name = pick.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name == "roms" {
        return pick.parent().map(Path::to_path_buf);
    }
    let parent = pick.parent()?;
    if parent.file_name()?.to_string_lossy().eq_ignore_ascii_case("roms") {
        return parent.parent().map(Path::to_path_buf);
    }
    None
}

/// A card or folder, described: the drive's space when it is a drive.
pub fn describe(root: &Path) -> Card {
    if let Some(c) = detect().into_iter().find(|c| Path::new(&c.path) == root) {
        return c;
    }
    let disks = sysinfo::Disks::new_with_refreshed_list().ok();
    let mut best: Option<&sysinfo::Disk> = None;
    for d in disks.iter().flat_map(|d| d.iter()) {
        if root.starts_with(d.mount_point())
            && best.is_none_or(|b| d.mount_point().as_os_str().len() > b.mount_point().as_os_str().len())
        {
            best = Some(d);
        }
    }
    Card {
        path: root.to_string_lossy().into_owned(),
        label: root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().into_owned()),
        total: best.map(|d| d.total_space()).unwrap_or(0),
        free: best.map(|d| d.available_space()).unwrap_or(0),
        removable: best.map(|d| d.is_removable()).unwrap_or(false),
        x7: false,
        has_roms: root.join("roms").is_dir(),
    }
}

/// The systems of the card that have games, in the order of the console.
pub fn systems(root: &Path, notes: &Notes) -> Vec<SystemView> {
    let roms = root.join("roms");
    SYSTEMS
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let dir = roms.join(s.folder);
            if !dir.is_dir() {
                return None;
            }
            let (games, labels) = scan::count(&dir);
            (games > 0).then(|| SystemView {
                folder: s.folder.into(),
                name: s.name.into(),
                model: s.model.into(),
                games,
                labels,
                no_details: notes.no_details.get(s.folder).map_or(0, |keys| keys.len()),
                listed: i < LISTED,
            })
        })
        .collect()
}

/// Why a system's folder of the card can't be used now, for the user to
/// read; none: it is there, and takes a file as big as a sticker. A game
/// that could not be read or written tells nothing about the others: this
/// does.
pub fn trouble(root: &Path, folder: Option<&str>) -> Option<String> {
    let roms = root.join("roms");
    let dir = folder.map_or_else(|| roms.clone(), |f| roms.join(f));
    if !dir.is_dir() {
        return Some("The SD card is not there any more. Put it back, then try again.".into());
    }
    // (a dot name: the console never lists it)
    let probe = dir.join(".x7-scraper.x7tmp");
    let wrote = fs::File::create(&probe).and_then(|mut f| {
        f.write_all(&[0; 1 << 16])?;
        f.sync_all()
    });
    let _ = fs::remove_file(&probe);
    let e = wrote.err()?;
    // (39: ERROR_HANDLE_DISK_FULL)
    let full = e.kind() == ErrorKind::StorageFull || cfg!(windows) && e.raw_os_error() == Some(39);
    Some(match e.kind() {
        _ if full => "The SD card is full. Delete something from it, then try again.".into(),
        ErrorKind::ReadOnlyFilesystem => {
            "The SD card is write-protected. Move the small switch on its adapter, then try again.".into()
        }
        ErrorKind::PermissionDenied => {
            "The app is not allowed to write to the SD card. Check that it is not write-protected.".into()
        }
        _ if !dir.is_dir() => "The SD card is not there any more. Put it back, then try again.".into(),
        _ => format!("The SD card can't be written to: {e}"),
    })
}

/// Why the card's list of systems can't be read, for the user to read.
/// (No roms folder at all is no trouble: a new card has none yet.)
pub fn unreadable(root: &Path) -> Option<String> {
    match fs::read_dir(root.join("roms")) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied && cfg!(target_os = "macos") => Some(
            "macOS does not let the app read the SD card. Allow it in System Settings > Privacy & Security > Files and Folders, then open the card again.".into(),
        ),
        Err(e) if e.kind() != ErrorKind::NotFound => Some(format!("The games on the SD card can't be read: {e}")),
        _ => None,
    }
}

/// The systems whose folders are there but can't be read: their names.
pub fn unreadable_systems(root: &Path) -> Vec<String> {
    let failed = |e: io::Error| e.kind() != ErrorKind::NotFound;
    let roms = root.join("roms");
    SYSTEMS
        .iter()
        .filter(|s| fs::read_dir(roms.join(s.folder)).is_err_and(failed))
        .map(|s| s.name.to_string())
        .collect()
}

/// Folders of roms/ that hold no games of a system: the console's own, and
/// what computers, other systems and other scrapers leave on a card.
const NO_SYSTEM: &[&str] = &[
    "ports", "media", "bios", "saves", "images", "videos", "manuals", "music", "screenshots", "themes", "backup",
    "downloaded_images", "downloaded_media", "system volume information", "$recycle.bin", "lost.dir", "lost+found",
];

/// Games that lie where the console does not look: how many files that
/// could be games are in roms/ itself, and the folders in it that no system
/// has.
pub fn strays(root: &Path) -> (usize, Vec<String>) {
    let (mut loose, mut unknown) = (0, Vec::new());
    for e in fs::read_dir(root.join("roms")).into_iter().flatten().flatten() {
        let (Ok(name), Ok(kind)) = (e.file_name().into_string(), e.file_type()) else { continue };
        if kind.is_file() {
            loose += usize::from(!scan::hidden(&name, scan::Roms::Plain));
        } else if kind.is_dir() && !name.starts_with('.') {
            let known = |s: &str| s.eq_ignore_ascii_case(&name);
            // (FOUND.000: what chkdsk rescued)
            let other = NO_SYSTEM.iter().any(|s| known(s)) || name.to_ascii_lowercase().starts_with("found.");
            if !other && !SYSTEMS.iter().any(|s| known(s.folder)) && holds_files(&e.path(), 3) {
                unknown.push(name);
            }
        }
    }
    unknown.sort_by_key(|n| n.to_lowercase());
    (loose, unknown)
}

/// There is a file in the folder that could be a game, or in one of its
/// folders.
fn holds_files(dir: &Path, depth: usize) -> bool {
    fs::read_dir(dir).into_iter().flatten().flatten().any(|e| match (e.file_name().into_string(), e.file_type()) {
        (Ok(name), Ok(kind)) if kind.is_file() => !scan::hidden(&name, scan::Roms::Plain),
        (Ok(name), Ok(kind)) if kind.is_dir() => name != "media" && depth > 0 && holds_files(&e.path(), depth - 1),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("x7card-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for f in files {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        root
    }

    #[test]
    fn a_card_that_can_be_used() {
        let root = card("trouble", &["roms/nes/a.nes"]);
        assert_eq!(trouble(&root, None), None);
        assert_eq!(trouble(&root, Some("nes")), None);
        // nothing is left behind
        assert_eq!(fs::read_dir(root.join("roms/nes")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root.join("roms")).unwrap().count(), 1);
        // pulled out: and it is not made anew
        assert!(trouble(&root, Some("snes")).unwrap().contains("not there"));
        assert!(!root.join("roms/snes").exists());
        fs::remove_dir_all(&root).unwrap();
        assert!(trouble(&root, None).unwrap().contains("not there"));
        assert!(!root.exists());
    }

    #[test]
    fn games_in_the_wrong_place() {
        let root = card(
            "strays",
            &[
                "roms/Contra.nes", "roms/readme.txt", "roms/gamelist.xml", "roms/Tetris.gb", // two could be games
                "roms/nes/a.nes", "roms/SNES/a.sfc", "roms/ports/x/start.sh", "roms/media/x7/a.x7l",
                "roms/Genesis/Sonic.md2", "roms/n64/USA/Zelda.z64", "roms/empty/notes.txt",
                "roms/System Volume Information/WPSettings.dat", "roms/FOUND.000/FILE0000.CHK", "roms/.Trashes/a.nes",
            ],
        );
        assert_eq!(strays(&root), (2, vec!["Genesis".to_string(), "n64".to_string()]));
        assert_eq!(unreadable(&root), None);
        assert!(unreadable_systems(&root).is_empty());
        fs::remove_dir_all(&root).unwrap();
        // a new card
        assert_eq!((strays(&root), unreadable(&root)), ((0, vec![]), None));
    }

    #[test]
    fn mounted_twice() {
        let root = card("X7DATA", &["X7DATA1/roms/nes/a.nes", "X7DATA2/a.txt", "X7DATAold/roms/nes/a.nes", "X7DATA/a.txt"]);
        assert!(is_x7("X7DATA", Path::new("E:\\")) && is_x7("x7data", Path::new("/media/a/b")));
        assert!(is_x7("/dev/sdb2", &root.join("X7DATA")));
        assert_eq!(is_x7("X7DATA1", &root.join("X7DATA1")), cfg!(target_os = "linux"));
        assert!(!is_x7("X7DATA2", &root.join("X7DATA2")) && !is_x7("X7DATAold", &root.join("X7DATAold")));
        assert!(!is_x7("USB", Path::new("F:\\")));
        fs::remove_dir_all(&root).unwrap();
    }
}
