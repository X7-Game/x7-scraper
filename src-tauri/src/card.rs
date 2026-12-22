// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding X7 Game SD cards: the data partition is the drive labelled
//! X7DATA (exFAT, or FAT32 when it was made on a PC), with the games in
//! roms/<system>/. On Windows it is a drive letter, on macOS
//! /Volumes/X7DATA, on Linux usually /media/<user>/X7DATA or
//! /run/media/<user>/X7DATA.

use std::path::{Path, PathBuf};

use serde::Serialize;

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
            leaf.clone()
        } else {
            dev_name
        };
        let x7 = name.eq_ignore_ascii_case(DATA_LABEL) || leaf.eq_ignore_ascii_case(DATA_LABEL);
        if !x7 {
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
pub fn systems(root: &Path) -> Vec<SystemView> {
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
                listed: i < LISTED,
            })
        })
        .collect()
}
