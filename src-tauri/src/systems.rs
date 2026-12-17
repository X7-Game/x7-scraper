// SPDX-License-Identifier: GPL-3.0-or-later
//! The systems the X7 Game frontend shows: the folder in X7DATA/roms, the
//! display name (the name column of X7 Game's systems.txt), the 3D model
//! id (x7-frontend games.c model_id(): the folder, except mame -> the MAME
//! cabinet called arcade) and the ScreenScraper system ids to ask, best
//! first.
//!
//! The Ports system (roms/ports) is not here: each port of the TreeFrogUI
//! collection brings its own boxart.png, which the console shows as it is.
//!
//! The label aspect of each system comes from the `# image_aspect` line of
//! its media model (models/media/<model>.obj, copied from X7 Game's
//! assets/models), the same line X7 Game's tools/frontend/mklabel.py reads.

use std::sync::OnceLock;

pub struct System {
    pub folder: &'static str,
    pub name: &'static str,
    pub model: &'static str,
    /// ScreenScraper system ids, the first is the main one
    pub ss_ids: &'static [u32],
    /// arcade sets: matched by their set name, not by checksums
    pub arcade: bool,
    /// an arcade board (no label, no box): the sticker is the title screen
    pub board: bool,
    media_obj: &'static str,
}

macro_rules! sys {
    ($folder:literal, $name:literal, $model:literal, $ids:expr) => {
        sys!($folder, $name, $model, $ids, false, false)
    };
    ($folder:literal, $name:literal, $model:literal, $ids:expr, $arcade:expr, $board:expr) => {
        System {
            folder: $folder,
            name: $name,
            model: $model,
            ss_ids: $ids,
            arcade: $arcade,
            board: $board,
            media_obj: include_str!(concat!("../../models/media/", $model, ".obj")),
        }
    };
}

/// In the order of X7 Game's systems.txt (the order of the Home page).
pub static SYSTEMS: &[System] = &[
    sys!("nes", "Nintendo NES / Famicom", "nes", &[3]),
    sys!("fds", "Famicom Disk System", "fds", &[106]),
    sys!("snes", "Super Nintendo / Super Famicom", "snes", &[4]),
    sys!("gb", "Game Boy", "gb", &[9]),
    sys!("gbc", "Game Boy Color", "gbc", &[10]),
    sys!("gba", "Game Boy Advance", "gba", &[12]),
    sys!("pokemini", "Pokémon mini", "pokemini", &[211]),
    sys!("virtualboy", "Virtual Boy", "virtualboy", &[11]),
    sys!("mastersystem", "Sega Master System", "mastersystem", &[2]),
    sys!("megadrive", "Sega Mega Drive / Genesis", "megadrive", &[1]),
    sys!("gamegear", "Sega Game Gear", "gamegear", &[21]),
    sys!("sg1000", "Sega SG-1000", "sg1000", &[109]),
    sys!("segacd", "Sega CD / Mega CD", "segacd", &[20]),
    sys!("sega32x", "Sega 32X", "sega32x", &[19]),
    sys!("pico", "Sega Pico", "pico", &[250]),
    sys!("pcengine", "PC Engine / TurboGrafx-16", "pcengine", &[31]),
    sys!("pcenginecd", "PC Engine CD / TurboGrafx-CD", "pcenginecd", &[114]),
    sys!("ngp", "Neo Geo Pocket", "ngp", &[25]),
    sys!("ngpc", "Neo Geo Pocket Color", "ngpc", &[82]),
    sys!("wswan", "WonderSwan", "wswan", &[45]),
    sys!("wswanc", "WonderSwan Color", "wswanc", &[46]),
    sys!("atari2600", "Atari 2600", "atari2600", &[26]),
    sys!("atari5200", "Atari 5200", "atari5200", &[40]),
    sys!("atari7800", "Atari 7800", "atari7800", &[41]),
    sys!("lynx", "Atari Lynx", "lynx", &[28]),
    sys!("colecovision", "ColecoVision", "colecovision", &[48]),
    sys!("intellivision", "Intellivision", "intellivision", &[115]),
    sys!("vectrex", "Vectrex", "vectrex", &[102]),
    sys!("o2em", "Odyssey² / Videopac", "o2em", &[104]),
    sys!("msx1", "MSX", "msx1", &[113]),
    sys!("msx2", "MSX2", "msx2", &[116, 113]),
    sys!("zxspectrum", "ZX Spectrum", "zxspectrum", &[76]),
    sys!("amstradcpc", "Amstrad CPC", "amstradcpc", &[65]),
    sys!("psx", "PlayStation", "psx", &[57]),
    // Neo Geo cartridges: the AES label and box, the title screen last
    sys!("neogeo", "Neo Geo", "neogeo", &[142, 75], true, false),
    // the "Arcade" system: roms/mame on the MAME cabinet (model arcade);
    // the FB Alpha 2012 cores run the sets they know
    sys!("mame", "Arcade", "arcade", &[75], true, true),
    sys!("fbneo", "FB Alpha (CPS-1, CPS-2, Neo Geo)", "fbneo", &[75, 142], true, true),
];

pub fn by_folder(folder: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| s.folder == folder)
}

fn parse_aspect(obj: &str) -> Option<f64> {
    obj.lines()
        .find_map(|l| l.strip_prefix("# image_aspect "))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|a| *a > 0.0)
}

impl System {
    /// The width / height of the picture area of this system's media.
    pub fn aspect(&self) -> f64 {
        static ASPECTS: OnceLock<Vec<f64>> = OnceLock::new();
        let all = ASPECTS.get_or_init(|| {
            SYSTEMS
                .iter()
                .map(|s| parse_aspect(s.media_obj).unwrap_or(1.0))
                .collect()
        });
        let i = SYSTEMS
            .iter()
            .position(|s| s.folder == self.folder)
            .unwrap_or(0);
        all[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_media_model_has_an_aspect() {
        for s in SYSTEMS {
            assert!(parse_aspect(s.media_obj).is_some(), "{}", s.folder);
        }
        assert!((by_folder("snes").unwrap().aspect() - 2.2857).abs() < 1e-6);
        assert!((by_folder("fbneo").unwrap().aspect() - 1.3333).abs() < 1e-6);
        assert!((by_folder("mame").unwrap().aspect() - 1.3333).abs() < 1e-6);
        assert!((by_folder("intellivision").unwrap().aspect() - 3.7384).abs() < 1e-6);
    }

    /// the folders of X7 Game's systems.txt, in its order (x7game commit
    /// 5161e85 and later): a system the console lists must be here
    #[test]
    fn the_consoles_systems() {
        let folders: Vec<&str> = SYSTEMS.iter().map(|s| s.folder).collect();
        assert_eq!(
            folders,
            [
                "nes", "fds", "snes", "gb", "gbc", "gba", "pokemini", "virtualboy", "mastersystem",
                "megadrive", "gamegear", "sg1000", "segacd", "sega32x", "pico", "pcengine", "pcenginecd",
                "ngp", "ngpc", "wswan", "wswanc", "atari2600", "atari5200", "atari7800", "lynx",
                "colecovision", "intellivision", "vectrex", "o2em", "msx1", "msx2", "zxspectrum",
                "amstradcpc", "psx", "neogeo", "mame", "fbneo",
            ]
        );
        // the console never scans roms/arcade: "arcade" is mame's model
        assert!(by_folder("arcade").is_none());
        assert_eq!(by_folder("mame").unwrap().model, "arcade");
        for s in SYSTEMS {
            assert!(!s.ss_ids.is_empty(), "{}", s.folder);
            assert_eq!(s.board, s.folder == "mame" || s.folder == "fbneo", "{}", s.folder);
        }
    }
}
