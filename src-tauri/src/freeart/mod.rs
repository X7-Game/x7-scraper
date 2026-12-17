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

/// The picture a sticker is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// the front of the box (cartridge and disc systems)
    Box,
    /// the title screen (the arcade boards: fbneo, mame)
    Title,
}
