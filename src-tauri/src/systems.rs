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
//! After the systems of X7 Game's systems.txt come four it has a model for,
//! but no emulator that runs on the console (X7 Game's
//! docs/NEW-SYSTEMS-HANDOFF.md): a card can have their games all the same.
//! Nintendo DS and PSP are not planned, so not here.
//!
//! The label aspect of each system comes from the `# image_aspect` line of
//! its media model (models/media/<model>.obj, copied from X7 Game's
//! assets/models), the same line X7 Game's tools/frontend/mklabel.py reads.

use std::sync::OnceLock;

/// What the picture area of a system's medium is, which says what kind of
/// picture belongs on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// a printed label (a cartridge, a card, a disc): the label, cut out
    /// of a photo of the medium or scanned, else the box front
    Label,
    /// the same on a computer's medium (a floppy disk, a cassette, a
    /// cartridge). Many of these games came in no box worth the name: for
    /// want of both, the title screen
    Computer,
    /// a screen: an LCD (Game & Watch, PocketStation), a label in the
    /// shape of the system's own screen (TIC-80, LowRes NX, VaporSpec) or
    /// the medium of games that never had a label or a box (Arduboy,
    /// CHIP-8, Java). The title screen, else a picture of the game being
    /// played, else the box front
    Screen,
    /// an arcade board: the title screen and nothing else. For an arcade
    /// game, a "label" and a "box" are photos of the cabinet or flyers
    Board,
    /// the game file is its own picture: a PICO-8 cart (.p8.png) is a
    /// picture of a cartridge, which the console shows as it is. Only a
    /// cart that is not one (.p8) gets a sticker: that picture of it
    Own,
}

pub struct System {
    pub folder: &'static str,
    pub name: &'static str,
    pub model: &'static str,
    /// ScreenScraper system ids, the first is the main one; none: it does
    /// not have the system
    pub ss_ids: &'static [u32],
    /// arcade sets: matched by their set name, not by checksums
    pub arcade: bool,
    pub face: Face,
    media_obj: &'static str,
}

impl System {
    /// the sticker is a screen's picture: shown whole, on black where the
    /// shapes differ, not cut to the area like a label
    pub fn screen(&self) -> bool {
        matches!(self.face, Face::Board | Face::Screen)
    }
}

macro_rules! sys {
    ($folder:literal, $name:literal, $model:literal, $ids:expr) => {
        sys!($folder, $name, $model, $ids, false, Face::Label)
    };
    ($folder:literal, $name:literal, $ids:expr, $face:expr) => {
        sys!($folder, $name, $folder, $ids, false, $face)
    };
    ($folder:literal, $name:literal, $model:literal, $ids:expr, $arcade:expr, $face:expr) => {
        System {
            folder: $folder,
            name: $name,
            model: $model,
            ss_ids: $ids,
            arcade: $arcade,
            face: $face,
            media_obj: include_str!(concat!("../../models/media/", $model, ".obj")),
        }
    };
}

/// How many of [SYSTEMS] X7 Game's systems.txt lists (v0.5.0-rc3): the
/// console does not show the games of the ones after them.
pub const LISTED: usize = 58;

/// In the order of X7 Game's systems.txt (the order of the Home page), then
/// the systems it has a model for, but no emulator that runs on the console.
pub static SYSTEMS: &[System] = &[
    sys!("nes", "Nintendo NES / Famicom", "nes", &[3]),
    sys!("fds", "Famicom Disk System", "fds", &[106]),
    sys!("snes", "Super Nintendo / Super Famicom", "snes", &[4]),
    sys!("gb", "Game Boy", "gb", &[9]),
    sys!("gbc", "Game Boy Color", "gbc", &[10]),
    sys!("gba", "Game Boy Advance", "gba", &[12]),
    sys!("pokemini", "Pokémon mini", "pokemini", &[211]),
    sys!("virtualboy", "Virtual Boy", "virtualboy", &[11]),
    // the medium is the LCD panel with its printed scene
    sys!("gw", "Game & Watch", &[52], Face::Screen),
    sys!("mastersystem", "Sega Master System", "mastersystem", &[2]),
    sys!("megadrive", "Sega Mega Drive / Genesis", "megadrive", &[1]),
    sys!("gamegear", "Sega Game Gear", "gamegear", &[21]),
    sys!("sg1000", "Sega SG-1000", "sg1000", &[109]),
    sys!("segacd", "Sega CD / Mega CD", "segacd", &[20]),
    sys!("sega32x", "Sega 32X", "sega32x", &[19]),
    sys!("pico", "Sega Pico", "pico", &[250]),
    sys!("pcengine", "PC Engine / TurboGrafx-16", "pcengine", &[31]),
    sys!("pcenginecd", "PC Engine CD / TurboGrafx-CD", "pcenginecd", &[114]),
    sys!("supergrafx", "PC Engine SuperGrafx", &[105], Face::Label),
    sys!("ngp", "Neo Geo Pocket", "ngp", &[25]),
    sys!("ngpc", "Neo Geo Pocket Color", "ngpc", &[82]),
    sys!("wswan", "WonderSwan", "wswan", &[45]),
    sys!("wswanc", "WonderSwan Color", "wswanc", &[46]),
    sys!("supervision", "Watara Supervision", &[207], Face::Label),
    sys!("atari2600", "Atari 2600", "atari2600", &[26]),
    sys!("atari5200", "Atari 5200", "atari5200", &[40]),
    sys!("atari7800", "Atari 7800", "atari7800", &[41]),
    sys!("lynx", "Atari Lynx", "lynx", &[28]),
    sys!("colecovision", "ColecoVision", "colecovision", &[48]),
    sys!("intellivision", "Intellivision", "intellivision", &[115]),
    sys!("vectrex", "Vectrex", "vectrex", &[102]),
    sys!("o2em", "Odyssey² / Videopac", "o2em", &[104]),
    sys!("channelf", "Fairchild Channel F", &[80], Face::Label),
    sys!("msx1", "MSX", &[113], Face::Computer),
    sys!("msx2", "MSX2", &[116, 113], Face::Computer),
    sys!("zxspectrum", "ZX Spectrum", &[76], Face::Computer),
    sys!("zx81", "Sinclair ZX81", &[77], Face::Computer),
    sys!("amstradcpc", "Amstrad CPC", &[65], Face::Computer),
    sys!("c64", "Commodore 64", &[66], Face::Computer),
    sys!("vic20", "Commodore VIC-20", &[73], Face::Computer),
    sys!("amiga600", "Amiga", &[64, 111], Face::Computer),
    sys!("atari800", "Atari 800", &[43], Face::Computer),
    sys!("atarist", "Atari ST", &[42], Face::Computer),
    sys!("pc88", "NEC PC-8800", &[221], Face::Computer),
    sys!("x1", "Sharp X1", &[220], Face::Computer),
    sys!("dos", "DOS", &[135], Face::Computer),
    sys!("scummvm", "ScummVM", &[123], Face::Computer),
    sys!("pico8", "PICO-8", &[234], Face::Own),
    sys!("tic80", "TIC-80", &[222], Face::Screen),
    sys!("lowresnx", "LowRes NX", &[244], Face::Screen),
    sys!("arduboy", "Arduboy", &[263], Face::Screen),
    // a cassette, as the COSMAC VIP loaded its programs from. No source
    // has pictures of this system's games or of VaporSpec's (libretro has
    // a DAT for CHIP-8 and no thumbnails): a picture of the user's own is
    // the sticker
    sys!("chip8", "CHIP-8", &[], Face::Screen),
    sys!("vaporspec", "VaporSpec", &[], Face::Screen),
    sys!("psx", "PlayStation", "psx", &[57]),
    // the medium is the PocketStation, the picture is on its LCD.
    // ScreenScraper does not have it
    sys!("pocketstation", "PocketStation", &[], Face::Screen),
    // Neo Geo cartridges: the AES label and box, the title screen last
    sys!("neogeo", "Neo Geo", "neogeo", &[142, 75], true, Face::Label),
    // the "Arcade" system: roms/mame on the MAME cabinet (model arcade);
    // the FB Alpha 2012 cores run the sets they know
    sys!("mame", "Arcade", "arcade", &[75], true, Face::Board),
    sys!("fbneo", "FB Alpha (CPS-1, CPS-2, Neo Geo)", "fbneo", &[75, 142], true, Face::Board),
    // ---- not on the console: X7 Game has no emulator for them ----
    sys!("pcfx", "PC-FX", &[72], Face::Label),
    sys!("thomson", "Thomson MO/TO", &[141], Face::Computer),
    sys!("j2me", "Java ME", &[302], Face::Screen),
    // the same board as the arcade cabinets'
    sys!("openbor", "OpenBOR", &[214], Face::Board),
];

/// The order in which a scrape goes through the systems. Where one was
/// stopped ([crate::notes::Place]) is a place in it, and the card may have
/// that from an older version: this is the order of 0.4.0 to 0.6.0. So it
/// stays, whatever becomes of the console's. A new system goes to the end.
#[rustfmt::skip]
static SCRAPE_ORDER: &[&str] = &[
    "nes", "fds", "snes", "gb", "gbc", "gba", "pokemini", "virtualboy", "mastersystem", "megadrive",
    "gamegear", "sg1000", "segacd", "sega32x", "pico", "pcengine", "pcenginecd", "ngp", "ngpc",
    "wswan", "wswanc", "atari2600", "atari5200", "atari7800", "lynx", "colecovision",
    "intellivision", "vectrex", "o2em", "msx1", "msx2", "zxspectrum", "amstradcpc", "pico8", "psx",
    "neogeo", "mame", "fbneo", "supergrafx", "pcfx", "channelf", "supervision", "gw", "arduboy",
    "pocketstation", "c64", "vic20", "amiga600", "atari800", "atarist", "zx81", "thomson", "pc88",
    "x1", "dos", "j2me", "scummvm", "openbor", "tic80", "lowresnx", "chip8", "vaporspec",
];

/// The systems in the order of a scrape.
pub fn scraped() -> impl Iterator<Item = &'static System> {
    SCRAPE_ORDER.iter().filter_map(|f| by_folder(f))
}

/// When a scrape comes to this system: its place in [scraped].
pub fn turn(folder: &str) -> Option<usize> {
    scraped().position(|s| s.folder == folder)
}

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
        // the whole of a .p8.png, 160 x 205
        assert!((by_folder("pico8").unwrap().aspect() - 160.0 / 205.0).abs() < 1e-4);
        // the shapes of their own screens: 240 x 136, 160 x 128
        assert!((by_folder("tic80").unwrap().aspect() - 240.0 / 136.0).abs() < 1e-4);
        assert!((by_folder("lowresnx").unwrap().aspect() - 1.25).abs() < 1e-6);
        // one model for two systems: the 3.5" disk, the 5.25" one, the cassette
        let same = |a: &str, b: &str| by_folder(a).unwrap().aspect() == by_folder(b).unwrap().aspect();
        assert!(same("atarist", "amiga600") && same("dos", "pc88") && same("dos", "x1"));
        assert!(same("zx81", "zxspectrum") && same("chip8", "zx81") && same("openbor", "mame"));
    }

    /// the folders of X7 Game's systems.txt, in its order (v0.5.0-rc3): a
    /// system the console lists must be here
    #[test]
    fn the_consoles_systems() {
        let folders: Vec<&str> = SYSTEMS.iter().map(|s| s.folder).collect();
        assert_eq!(
            folders[..LISTED],
            [
                "nes", "fds", "snes", "gb", "gbc", "gba", "pokemini", "virtualboy", "gw", "mastersystem",
                "megadrive", "gamegear", "sg1000", "segacd", "sega32x", "pico", "pcengine", "pcenginecd",
                "supergrafx", "ngp", "ngpc", "wswan", "wswanc", "supervision", "atari2600", "atari5200",
                "atari7800", "lynx", "colecovision", "intellivision", "vectrex", "o2em", "channelf", "msx1",
                "msx2", "zxspectrum", "zx81", "amstradcpc", "c64", "vic20", "amiga600", "atari800",
                "atarist", "pc88", "x1", "dos", "scummvm", "pico8", "tic80", "lowresnx", "arduboy", "chip8",
                "vaporspec", "psx", "pocketstation", "neogeo", "mame", "fbneo",
            ]
        );
        // no emulator for these on the console
        assert_eq!(folders[LISTED..], ["pcfx", "thomson", "j2me", "openbor"]);
        // the console never scans roms/arcade: "arcade" is mame's model
        assert!(by_folder("arcade").is_none());
        assert_eq!(by_folder("mame").unwrap().model, "arcade");
        // not planned for X7 Game (the handoff's group D)
        assert!(by_folder("nds").is_none() && by_folder("psp").is_none());
        let mut seen = std::collections::HashSet::new();
        for s in SYSTEMS {
            assert!(seen.insert(s.folder), "{} twice", s.folder);
            // ScreenScraper has all but these three
            let none = ["pocketstation", "chip8", "vaporspec"].contains(&s.folder);
            assert_eq!(s.ss_ids.is_empty(), none, "{}", s.folder);
            // the arcade boards: no label, no box
            let board = s.face == Face::Board;
            assert_eq!(board, ["mame", "fbneo", "openbor"].contains(&s.folder), "{}", s.folder);
            assert!(!board || s.screen());
            // the home computers, and the systems whose medium shows a screen
            let computer = [
                "msx1", "msx2", "zxspectrum", "zx81", "amstradcpc", "c64", "vic20", "amiga600", "atari800",
                "atarist", "pc88", "x1", "dos", "scummvm", "thomson",
            ];
            assert_eq!(s.face == Face::Computer, computer.contains(&s.folder), "{}", s.folder);
            let screen = [
                "gw", "tic80", "lowresnx", "arduboy", "chip8", "vaporspec", "pocketstation", "j2me",
            ];
            assert_eq!(s.face == Face::Screen, screen.contains(&s.folder), "{}", s.folder);
        }
        assert_eq!(by_folder("pico8").unwrap().face, Face::Own);
    }

    /// a system that is not in the order of a scrape would never get stickers
    #[test]
    fn a_scrape_comes_to_each_once() {
        let mut order = SCRAPE_ORDER.to_vec();
        let mut folders: Vec<&str> = SYSTEMS.iter().map(|s| s.folder).collect();
        order.sort_unstable();
        folders.sort_unstable();
        assert_eq!(order, folders);
    }
}
