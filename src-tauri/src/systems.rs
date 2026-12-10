// SPDX-License-Identifier: GPL-3.0-or-later
//! The systems the X7 Game frontend shows: the folder in X7DATA/roms, the
//! display name (the name column of X7 Game's systems.txt), the 3D model
//! id (the folder, except fbneo -> arcade) and the ScreenScraper system
//! ids to ask, best first.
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
    media_obj: &'static str,
}

macro_rules! sys {
    ($folder:literal, $name:literal, $model:literal, $ids:expr, $arcade:expr) => {
        System {
            folder: $folder,
            name: $name,
            model: $model,
            ss_ids: $ids,
            arcade: $arcade,
            media_obj: include_str!(concat!("../../models/media/", $model, ".obj")),
        }
    };
}

/// In the order of X7 Game's systems.txt (the order of the Home page).
pub static SYSTEMS: &[System] = &[
    sys!("nes", "Nintendo NES / Famicom", "nes", &[3], false),
    sys!("fds", "Famicom Disk System", "fds", &[106], false),
    sys!("snes", "Super Nintendo / Super Famicom", "snes", &[4], false),
    sys!("gb", "Game Boy", "gb", &[9], false),
    sys!("gbc", "Game Boy Color", "gbc", &[10], false),
    sys!("gba", "Game Boy Advance", "gba", &[12], false),
    sys!("mastersystem", "Sega Master System", "mastersystem", &[2], false),
    sys!("megadrive", "Sega Mega Drive / Genesis", "megadrive", &[1], false),
    sys!("gamegear", "Sega Game Gear", "gamegear", &[21], false),
    sys!("sg1000", "Sega SG-1000", "sg1000", &[109], false),
    sys!("segacd", "Sega CD / Mega CD", "segacd", &[20], false),
    sys!("sega32x", "Sega 32X", "sega32x", &[19], false),
    sys!("pcengine", "PC Engine / TurboGrafx-16", "pcengine", &[31], false),
    sys!("pcenginecd", "PC Engine CD / TurboGrafx-CD", "pcenginecd", &[114], false),
    sys!("ngp", "Neo Geo Pocket", "ngp", &[25], false),
    sys!("ngpc", "Neo Geo Pocket Color", "ngpc", &[82], false),
    sys!("wswan", "WonderSwan", "wswan", &[45], false),
    sys!("wswanc", "WonderSwan Color", "wswanc", &[46], false),
    sys!("atari2600", "Atari 2600", "atari2600", &[26], false),
    sys!("atari7800", "Atari 7800", "atari7800", &[41], false),
    sys!("lynx", "Atari Lynx", "lynx", &[28], false),
    sys!("psx", "PlayStation", "psx", &[57], false),
    sys!("neogeo", "Neo Geo", "neogeo", &[142, 75], true),
    sys!("fbneo", "Arcade (CPS-1, CPS-2, Neo Geo)", "arcade", &[75, 142], true),
    // MAME sets (roms/fbneo holds the FinalBurn sets), on the arcade board
    sys!("arcade", "Arcade (MAME)", "arcade", &[75], true),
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
        assert!((by_folder("arcade").unwrap().aspect() - 1.3333).abs() < 1e-6);
    }
}
