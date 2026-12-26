// SPDX-License-Identifier: GPL-3.0-or-later
//! What the scraper keeps on the card for the next time, in
//! system/x7-scraper/notes.json: where "Every game again" was stopped, the
//! games ScreenScraper could not be asked about, and the matches the user
//! picked by hand. It is on the card so that it goes with it to another
//! computer, and so that another card under the same drive letter has its
//! own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::gamelist;
use crate::scrape::{by_file, GameId};
use crate::systems;

/// "Every game again", stopped before its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// what it was about: these systems; none: the whole card
    pub folders: Vec<String>,
    /// the first game that was not done
    pub from: GameId,
    /// how many games were left
    pub left: usize,
}

/// A match the user picked by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    /// ScreenScraper's numbers for the system and the game
    pub system: u32,
    pub id: String,
    /// what the game is called there: the other sources go by these
    #[serde(default)]
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Notes {
    /// the one stopped last comes first, one for each thing it was about
    pub places: Vec<Place>,
    /// the games without names and details because ScreenScraper could not
    /// be asked about them: their keys, by system folder
    pub no_details: BTreeMap<String, BTreeSet<String>>,
    /// While a scrape goes on: the games that it may have made a sticker for
    /// since it wrote this. One that ends clears it; what a scrape that was cut
    /// off left here is for [crate::scrape::settle].
    pub pending: BTreeMap<String, BTreeSet<String>>,
    /// by system folder and key
    pub picked: BTreeMap<String, BTreeMap<String, Picked>>,
}

/// held while the notes are read, changed and written back
static CHANGING: Mutex<()> = Mutex::new(());

fn file(card: &Path) -> PathBuf {
    card.join("system").join("x7-scraper").join("notes.json")
}

impl Notes {
    /// The card's notes; none when there are none, or they can't be read.
    pub fn load(card: &Path) -> Notes {
        Notes::read(card).unwrap_or_default()
    }

    /// Err: there are some that can't be read now. (Damaged ones are none.)
    fn read(card: &Path) -> io::Result<Notes> {
        match fs::read(file(card)) {
            Ok(b) => Ok(serde_json::from_slice(&b).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Notes::default()),
            Err(e) => Err(e),
        }
    }

    fn save(&self, card: &Path) -> io::Result<()> {
        let path = file(card);
        if *self == Notes::default() {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => {
                    // (only when it is empty: the backups are in it)
                    path.parent().map(fs::remove_dir);
                    Ok(())
                }
            };
        }
        if let Some(d) = path.parent() {
            fs::create_dir_all(d)?;
        }
        gamelist::write_atomic(&path, &serde_json::to_vec_pretty(self)?)
    }

    /// Read the card's notes, change them, and write them back when they are
    /// different. Err: that could not be done, and they are as they were.
    pub fn change<R>(card: &Path, how: impl FnOnce(&mut Notes) -> R) -> io::Result<R> {
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let old = Notes::read(card)?;
        let mut new = old.clone();
        let r = how(&mut new);
        new.no_details.retain(|_, keys| !keys.is_empty());
        new.picked.retain(|_, games| !games.is_empty());
        if new != old {
            new.save(card)?;
        }
        Ok(r)
    }

    /// Where the scrape of these systems (none: the whole card) stopped.
    pub fn set_place(&mut self, place: Place) {
        // the scrape of the whole card has gone past where these stopped
        let at = |p: &Place| systems::turn(&p.from.folder);
        let past = |p: &Place| {
            let key = || by_file(&p.from.key, &place.from.key);
            place.folders.is_empty() && at(p).cmp(&at(&place)).then_with(key).is_le()
        };
        self.places.retain(|p| p.folders != place.folders && !past(p));
        self.places.insert(0, place);
    }

    /// Every game of these systems was scraped again, to the end.
    pub fn finished(&mut self, folders: &[String]) {
        // the whole card: that was every system too
        self.places.retain(|p| !folders.is_empty() && p.folders != folders);
    }

    pub fn picked(&self, folder: &str, key: &str) -> Option<&Picked> {
        self.picked.get(folder)?.get(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("x7notes-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn place(folders: &[&str], folder: &str, key: &str, left: usize) -> Place {
        Place {
            folders: folders.iter().map(|s| s.to_string()).collect(),
            from: GameId { folder: folder.into(), key: key.into() },
            left,
        }
    }

    #[test]
    fn kept_on_the_card() {
        let card = Dir::new("kept");
        assert_eq!(Notes::load(&card.0), Notes::default());
        // nothing to keep: no file, and no folder for it
        Notes::change(&card.0, |_| ()).unwrap();
        assert!(!card.0.join("system").exists());
        Notes::change(&card.0, |n| {
            n.set_place(place(&["nes"], "nes", "Contra (USA).nes", 3));
            n.no_details.entry("snes".into()).or_default().insert("A \"b\" é.sfc".into());
            n.picked.entry("gb".into()).or_default().insert("x.gb".into(), Picked { system: 9, id: "12".into(), names: vec!["X".into()] });
            n.picked.entry("gba".into()).or_default();
        })
        .unwrap();
        let n = Notes::load(&card.0);
        assert_eq!(n.places, [place(&["nes"], "nes", "Contra (USA).nes", 3)]);
        assert!(n.no_details["snes"].contains("A \"b\" é.sfc"));
        assert_eq!(n.picked("gb", "x.gb").unwrap().id, "12");
        assert!(n.picked("gb", "y.gb").is_none() && !n.picked.contains_key("gba"));
        // damaged, or of another version
        fs::write(file(&card.0), b"{\"places\":[{\"folders\"").unwrap();
        assert_eq!(Notes::load(&card.0), Notes::default());
        fs::write(file(&card.0), b"{\"new\":1,\"noDetails\":{\"nes\":[\"a\"]}}").unwrap();
        assert_eq!(Notes::load(&card.0).no_details["nes"].len(), 1);
        // nothing left to keep
        Notes::change(&card.0, |n| n.no_details.clear()).unwrap();
        assert!(card.0.join("system").exists() && !card.0.join("system/x7-scraper").exists());
        // they are there and can't be read: not to be written over
        fs::create_dir_all(file(&card.0)).unwrap();
        assert_eq!(Notes::load(&card.0), Notes::default());
        assert!(Notes::change(&card.0, |n| n.set_place(place(&[], "nes", "a", 1))).is_err());
        assert!(file(&card.0).is_dir());
    }

    #[test]
    fn one_place_for_each() {
        let all: [String; 0] = [];
        let nes = ["nes".to_string()];
        let mut n = Notes::default();
        n.set_place(place(&[], "nes", "a", 100));
        n.set_place(place(&["nes"], "nes", "b", 5));
        n.set_place(place(&["gb"], "gb", "x", 7));
        n.set_place(place(&[], "nes", "aa", 99));
        assert_eq!(n.places, [place(&[], "nes", "aa", 99), place(&["gb"], "gb", "x", 7), place(&["nes"], "nes", "b", 5)]);
        // the whole card's goes on past the one of a system: that is done
        n.set_place(place(&[], "nes", "C", 95));
        assert_eq!(n.places, [place(&[], "nes", "C", 95), place(&["gb"], "gb", "x", 7)]);
        n.set_place(place(&["nes"], "nes", "b", 5));
        assert_eq!(n.places.len(), 3);
        n.finished(&nes);
        assert_eq!(n.places, [place(&[], "nes", "C", 95), place(&["gb"], "gb", "x", 7)]);
        n.finished(&all);
        assert!(n.places.is_empty());
        // the console shows Game & Watch first, a scrape comes to it later:
        // the whole card's has not been there
        n.set_place(place(&["gw"], "gw", "a", 5));
        n.set_place(place(&[], "mastersystem", "b", 50));
        assert_eq!(n.places.len(), 2);
        n.set_place(place(&[], "gw", "b", 4));
        assert_eq!(n.places, [place(&[], "gw", "b", 4)]);
    }
}
