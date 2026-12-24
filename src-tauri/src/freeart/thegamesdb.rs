// SPDX-License-Identifier: GPL-3.0-or-later
//! TheGamesDB (thegamesdb.net): its public dump (about 146 MB of JSON)
//! holds every game with platform, title, alternates, region and, for
//! disc systems, serials, plus its box art file names. The index built
//! from it keeps front boxes only; games are matched by disc serial,
//! else by title and region. Images come from
//! cdn.thegamesdb.net/images/<size>/<file>. Ported from MainUI's
//! TheGamesDb.kt and the THEGAMESDB branch of FreeArt.kt.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde::de::{
    self, Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor,
};

use super::boxart_match;
use super::launchbox;
use super::{net, Kind};

/// X7 folder -> TheGamesDB platform ids.
pub fn platforms(folder: &str) -> &'static [u32] {
    match folder {
        "nes" => &[7],
        "fds" => &[4936],
        "snes" => &[6],
        "gb" => &[4],
        "gbc" => &[41],
        "gba" => &[5],
        "pokemini" => &[4957],
        "virtualboy" => &[4918],
        "mastersystem" => &[35],
        "megadrive" => &[18, 36],
        "gamegear" => &[20],
        "sg1000" => &[4949],
        "segacd" => &[21],
        "sega32x" => &[33],
        "pico" => &[4958],
        "pcengine" => &[34],
        "pcenginecd" => &[4955],
        "ngp" => &[4922],
        "ngpc" => &[4923],
        "wswan" => &[4925],
        "wswanc" => &[4926],
        "atari2600" => &[22],
        "atari5200" => &[26],
        "atari7800" => &[27],
        "lynx" => &[4924],
        "colecovision" => &[31],
        "intellivision" => &[32],
        "vectrex" => &[4939],
        "o2em" => &[4927],
        "msx1" | "msx2" => &[4929],
        "zxspectrum" => &[4913],
        "amstradcpc" => &[4914],
        "psx" => &[10],
        "neogeo" => &[24],
        "fbneo" | "mame" => &[23],
        _ => &[],
    }
}

pub fn supports(folder: &str) -> bool {
    !platforms(folder).is_empty()
}

const FOLDERS: &[&str] = &[
    "nes",
    "fds",
    "snes",
    "gb",
    "gbc",
    "gba",
    "pokemini",
    "virtualboy",
    "mastersystem",
    "megadrive",
    "gamegear",
    "sg1000",
    "segacd",
    "sega32x",
    "pico",
    "pcengine",
    "pcenginecd",
    "ngp",
    "ngpc",
    "wswan",
    "wswanc",
    "atari2600",
    "atari5200",
    "atari7800",
    "lynx",
    "colecovision",
    "intellivision",
    "vectrex",
    "o2em",
    "msx1",
    "msx2",
    "zxspectrum",
    "amstradcpc",
    "psx",
    "neogeo",
    "fbneo",
    "mame",
];

pub const DUMP_URL: &str = "https://cdn.thegamesdb.net/json/database-latest.json";
/// what comes over the line, about: the server packs it
pub const MB: u32 = 40;

/// The image URL for a TheGamesDB box art file at a size ("medium", ...).
pub fn image_url(size: &str, file: &str) -> String {
    let mut out = format!("https://cdn.thegamesdb.net/images/{}/", net::enc(size));
    for (i, seg) in file.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(&net::enc(seg));
    }
    out
}

/// TheGamesDB country ids seen on its site; others fall back to the region.
fn country(id: i64) -> Option<&'static str> {
    Some(match id {
        50 => "USA",
        8 => "Canada",
        28 => "Japan",
        18 => "UK",
        4 => "Australia",
        13 => "Germany",
        17 => "France",
        15 => "Spain",
        37 => "Poland",
        40 => "Russia",
        14 => "Denmark",
        11 => "China",
        7 => "Brazil",
        _ => return None,
    })
}

/// Region ids: 1 NTSC, 2 NTSC-U, 3 NTSC-C, 4 NTSC-J, 5 NTSC-K, 6 PAL, 9
/// Other, 0 not set.
fn region_word(id: i64) -> Option<&'static str> {
    Some(match id {
        1 | 2 => "USA",
        3 => "China",
        4 => "Japan",
        5 => "Korea",
        6 => "Europe",
        _ => return None,
    })
}

pub fn region(region_id: Option<i64>, country_id: Option<i64>) -> String {
    if let Some(c) = country_id {
        if let Some(name) = country(c) {
            return name.to_string();
        }
    }
    if let Some(r) = region_id {
        if let Some(name) = region_word(r) {
            return name.to_string();
        }
    }
    String::new()
}

/// A country's wider region.
fn parent(region: &str) -> Option<&'static str> {
    Some(match region {
        "Canada" | "Brazil" => "USA",
        "UK" | "Australia" | "Germany" | "France" | "Spain" | "Poland" | "Russia" | "Denmark"
        | "Italy" | "Netherlands" | "Sweden" => "Europe",
        _ => return None,
    })
}

/// Keys a serial is indexed and looked up by: upper-case letters and
/// digits only ("SLUS-00594" -> "SLUS00594"), plus the forms other
/// sources give for the same game: Sony ids without a suffix
/// ("SLPM-65002-0" -> "SLPM65002"), and the 4 character disc id of
/// GameCube / Wii serials ("DL-DOL-GW7P-EUR" -> "GW7P"). Mirrors
/// MainUI's LibretroDb.serialKeys.
fn serial_keys(serial: &str) -> Vec<String> {
    let s = serial.trim().to_uppercase();
    let mut keys: Vec<String> = Vec::new();
    let push = |k: String, keys: &mut Vec<String>| {
        if !k.is_empty() && !keys.contains(&k) {
            keys.push(k);
        }
    };
    let plain: String = s.chars().filter(|c| c.is_alphanumeric()).collect();
    if plain.chars().count() >= 4 {
        push(plain, &mut keys);
    }
    // Sony: ^([A-Z]{4})-?(\d{5})
    let bytes: Vec<char> = s.chars().collect();
    if bytes.len() >= 9 && bytes[..4].iter().all(|c| c.is_ascii_uppercase()) {
        let digits_at = if bytes[4] == '-' { 5 } else { 4 };
        if bytes.len() >= digits_at + 5
            && bytes[digits_at..digits_at + 5]
                .iter()
                .all(|c| c.is_ascii_digit())
        {
            let key: String = bytes[..4]
                .iter()
                .chain(&bytes[digits_at..digits_at + 5])
                .collect();
            push(key, &mut keys);
        }
    }
    // Nintendo disc: (?:DOL|RVL)-([A-Z0-9]{4})
    for prefix in ["DOL-", "RVL-"] {
        if let Some(i) = s.find(prefix) {
            let after = &s[i + prefix.len()..];
            let take: String = after.chars().take(4).collect();
            if take.chars().count() == 4
                && take
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            {
                push(take, &mut keys);
            }
        }
    }
    keys
}

// ---- reading the dump, streaming -------------------------------------
//
// serde_json drives the visitors below over a counting reader: only
// wanted platforms' games and their front box file are kept, the rest
// is skipped without building values. "data.games" comes before
// "include.boxart" in the file, so the kept ids are known by then.

struct CountingReader<R: Read> {
    inner: R,
    count: Arc<AtomicU64>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::SeqCst);
        Ok(n)
    }
}

struct Kept {
    platform: u32,
    names: Vec<String>,
    serials: Vec<String>,
    region: String,
}

struct Ctx<'a> {
    platforms: &'a HashSet<u32>,
    games: HashMap<String, Kept>,
    fronts: HashMap<String, String>,
    counter: Arc<AtomicU64>,
    last_report: u64,
    progress: &'a mut dyn FnMut(u64),
    cancel: &'a AtomicBool,
}

impl Ctx<'_> {
    fn report<E: de::Error>(&mut self) -> Result<(), E> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(de::Error::custom("stopped"));
        }
        let read = self.counter.load(Ordering::SeqCst);
        if read - self.last_report >= (1 << 20) {
            self.last_report = read;
            (self.progress)(read);
        }
        Ok(())
    }
}

/// A JSON string or number (or bool / null) as text; containers become None.
#[derive(Debug, Clone, Default)]
struct MaybeString(Option<String>);

impl<'de> Deserialize<'de> for MaybeString {
    fn deserialize<D>(deserializer: D) -> Result<MaybeString, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MaybeString;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a string or a number")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<MaybeString, E> {
                Ok(MaybeString(Some(v.to_string())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<MaybeString, E> {
                Ok(MaybeString(Some(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<MaybeString, E> {
                Ok(MaybeString(Some(v.to_string())))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<MaybeString, E> {
                Ok(MaybeString(Some(v.to_string())))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<MaybeString, E> {
                Ok(MaybeString(Some(v.to_string())))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<MaybeString, E> {
                Ok(MaybeString(Some(v.to_string())))
            }
            fn visit_none<E: de::Error>(self) -> Result<MaybeString, E> {
                Ok(MaybeString(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<MaybeString, E> {
                Ok(MaybeString(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MaybeString, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeString(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MaybeString, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeString(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

fn parse_int(s: &Option<String>) -> Option<i64> {
    s.as_ref().and_then(|x| x.trim().parse::<i64>().ok())
}

/// A JSON array of strings (alternates): strings kept, the rest skipped.
struct StringList(Vec<String>);

impl<'de> Deserialize<'de> for StringList {
    fn deserialize<D>(deserializer: D) -> Result<StringList, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StringList;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of strings")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<StringList, A::Error> {
                let mut out = Vec::new();
                while let Some(item) = seq.next_element::<MaybeString>()? {
                    if let Some(s) = item.0 {
                        out.push(s);
                    }
                }
                Ok(StringList(out))
            }
            fn visit_none<E: de::Error>(self) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            // not an array (a string, a number, ...): empty, as after
            // JsonPull.enter() declines a non-array
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<StringList, E> {
                Ok(StringList(Vec::new()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StringList, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(StringList(Vec::new()))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// One `uids` entry: its "uid" text, if any.
struct UidEntry(Option<String>);

impl<'de> Deserialize<'de> for UidEntry {
    fn deserialize<D>(deserializer: D) -> Result<UidEntry, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = UidEntry;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object with a uid")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UidEntry, A::Error> {
                let mut uid = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "uid" {
                        uid = map.next_value::<MaybeString>()?.0;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(UidEntry(uid))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<UidEntry, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(UidEntry(None))
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_none<E: de::Error>(self) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<UidEntry, E> {
                Ok(UidEntry(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// A JSON array of `uids` entries -> their serial texts.
struct UidList(Vec<String>);

impl<'de> Deserialize<'de> for UidList {
    fn deserialize<D>(deserializer: D) -> Result<UidList, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = UidList;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of uid objects")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<UidList, A::Error> {
                let mut out = Vec::new();
                while let Some(item) = seq.next_element::<UidEntry>()? {
                    if let Some(s) = item.0 {
                        out.push(s);
                    }
                }
                Ok(UidList(out))
            }
            fn visit_none<E: de::Error>(self) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<UidList, E> {
                Ok(UidList(Vec::new()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UidList, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(UidList(Vec::new()))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// One boxart entry: type, side, filename.
#[derive(Default)]
struct BoxEntry {
    typ: String,
    side: String,
    file: String,
}

impl<'de> Deserialize<'de> for BoxEntry {
    fn deserialize<D>(deserializer: D) -> Result<BoxEntry, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = BoxEntry;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a boxart object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<BoxEntry, A::Error> {
                let mut entry = BoxEntry::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "type" => {
                            entry.typ = map.next_value::<MaybeString>()?.0.unwrap_or_default()
                        }
                        "side" => {
                            entry.side = map.next_value::<MaybeString>()?.0.unwrap_or_default()
                        }
                        "filename" => {
                            entry.file = map.next_value::<MaybeString>()?.0.unwrap_or_default()
                        }
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(entry)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<BoxEntry, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(BoxEntry::default())
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_none<E: de::Error>(self) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
            fn visit_unit<E: de::Error>(self) -> Result<BoxEntry, E> {
                Ok(BoxEntry::default())
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct GameSeed<'a, 'b> {
    ctx: &'b mut Ctx<'a>,
}

impl<'de> DeserializeSeed<'de> for GameSeed<'_, '_> {
    type Value = Option<(String, Kept)>;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V<'a, 'b> {
            ctx: &'b mut Ctx<'a>,
        }
        impl<'de> Visitor<'de> for V<'_, '_> {
            type Value = Option<(String, Kept)>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a game object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut id: Option<String> = None;
                let mut title: Option<String> = None;
                let mut platform: i64 = -1;
                let mut region_id: Option<i64> = None;
                let mut country_id: Option<i64> = None;
                let mut alternates: Vec<String> = Vec::new();
                let mut raw_serials: Vec<String> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "id" => id = map.next_value::<MaybeString>()?.0,
                        "game_title" => title = map.next_value::<MaybeString>()?.0,
                        "platform" => {
                            platform = parse_int(&map.next_value::<MaybeString>()?.0).unwrap_or(-1);
                        }
                        "region_id" => region_id = parse_int(&map.next_value::<MaybeString>()?.0),
                        "country_id" => country_id = parse_int(&map.next_value::<MaybeString>()?.0),
                        "alternates" => alternates = map.next_value::<StringList>()?.0,
                        "uids" => raw_serials = map.next_value::<UidList>()?.0,
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                let (Some(id), Some(title)) = (id, title) else {
                    return Ok(None);
                };
                if platform < 0 || platform > u32::MAX as i64 {
                    return Ok(None);
                }
                let platform = platform as u32;
                if !self.ctx.platforms.contains(&platform) {
                    return Ok(None);
                }
                let mut names: Vec<String> = Vec::new();
                for name in std::iter::once(title).chain(alternates) {
                    let cleaned = launchbox::unescape(&name)
                        .replace('|', "/")
                        .replace('\t', " ")
                        .trim()
                        .to_string();
                    if !cleaned.is_empty() && !names.contains(&cleaned) {
                        names.push(cleaned);
                    }
                }
                let mut serials: Vec<String> = Vec::new();
                for raw in &raw_serials {
                    for key in serial_keys(raw) {
                        if !serials.contains(&key) {
                            serials.push(key);
                        }
                    }
                }
                Ok(Some((
                    id,
                    Kept {
                        platform,
                        names,
                        serials,
                        region: region(region_id, country_id),
                    },
                )))
            }
            // not an object (a string, a number, null, an array):
            // skipped, as JsonPull.skipRest skips it
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(None)
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
        }
        deserializer.deserialize_any(V { ctx: self.ctx })
    }
}

struct GamesSeed<'a, 'b> {
    ctx: &'b mut Ctx<'a>,
}

impl<'de> DeserializeSeed<'de> for GamesSeed<'_, '_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V<'a, 'b> {
            ctx: &'b mut Ctx<'a>,
        }
        impl<'de> Visitor<'de> for V<'_, '_> {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of games")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                // Field takes &mut because the seed borrows it for each game.
                let ctx = self.ctx;
                while let Some(game) = seq.next_element_seed(GameSeed { ctx: &mut *ctx })? {
                    if let Some((id, kept)) = game {
                        ctx.games.insert(id, kept);
                    }
                    ctx.report()?;
                }
                Ok(())
            }
            // not an array: no games from it, no error
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(())
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<(), E> {
                Ok(())
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<(), E> {
                Ok(())
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<(), E> {
                Ok(())
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<(), E> {
                Ok(())
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<(), E> {
                Ok(())
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<(), E> {
                Ok(())
            }
            fn visit_none<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
            fn visit_unit<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
        }
        deserializer.deserialize_any(V { ctx: self.ctx })
    }
}

struct BoxListSeed<'a, 'b> {
    ctx: &'b mut Ctx<'a>,
    gid: String,
}

impl<'de> DeserializeSeed<'de> for BoxListSeed<'_, '_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V<'a, 'b> {
            ctx: &'b mut Ctx<'a>,
            gid: String,
        }
        impl<'de> Visitor<'de> for V<'_, '_> {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of boxart entries")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(entry) = seq.next_element::<BoxEntry>()? {
                    if entry.typ == "boxart"
                        && entry.side == "front"
                        && !entry.file.is_empty()
                        && !self.ctx.fronts.contains_key(&self.gid)
                    {
                        self.ctx.fronts.insert(self.gid.clone(), entry.file);
                    }
                    self.ctx.report()?;
                }
                Ok(())
            }
            // not an array: no front from it, no error
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(())
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<(), E> {
                Ok(())
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<(), E> {
                Ok(())
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<(), E> {
                Ok(())
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<(), E> {
                Ok(())
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<(), E> {
                Ok(())
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<(), E> {
                Ok(())
            }
            fn visit_none<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
            fn visit_unit<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
        }
        deserializer.deserialize_any(V {
            ctx: self.ctx,
            gid: self.gid,
        })
    }
}

macro_rules! map_seed {
    ($name:ident, $key:expr, $child:ident) => {
        struct $name<'a, 'b> {
            ctx: &'b mut Ctx<'a>,
        }
        impl<'de> DeserializeSeed<'de> for $name<'_, '_> {
            type Value = ();

            fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
            where
                D: Deserializer<'de>,
            {
                struct V<'a, 'b> {
                    ctx: &'b mut Ctx<'a>,
                }
                impl<'de> Visitor<'de> for V<'_, '_> {
                    type Value = ();

                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("an object")
                    }
                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                        while let Some(key) = map.next_key::<String>()? {
                            if key == $key {
                                map.next_value_seed($child {
                                    ctx: &mut *self.ctx,
                                })?;
                            } else {
                                let _ = map.next_value::<IgnoredAny>()?;
                            }
                        }
                        Ok(())
                    }
                    // not an object: nothing in it, no error (JsonPull
                    // enter() declining a value and skipping it)
                    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                        while seq.next_element::<IgnoredAny>()?.is_some() {}
                        Ok(())
                    }
                    fn visit_str<E: de::Error>(self, _v: &str) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_string<E: de::Error>(self, _v: String) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_i64<E: de::Error>(self, _v: i64) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_u64<E: de::Error>(self, _v: u64) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_f64<E: de::Error>(self, _v: f64) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_bool<E: de::Error>(self, _v: bool) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_none<E: de::Error>(self) -> Result<(), E> {
                        Ok(())
                    }
                    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
                        Ok(())
                    }
                }
                deserializer.deserialize_any(V { ctx: self.ctx })
            }
        }
    };
}

// "data": { "games": [...] }
map_seed!(DataSeed, "games", GamesSeed);
// "include": { "boxart": { "data": {...} } } -- two nested levels.
map_seed!(IncludeSeed, "boxart", BoxartSeed);
map_seed!(BoxartSeed, "data", BoxDataSeed);

struct BoxDataSeed<'a, 'b> {
    ctx: &'b mut Ctx<'a>,
}

impl<'de> DeserializeSeed<'de> for BoxDataSeed<'_, '_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V<'a, 'b> {
            ctx: &'b mut Ctx<'a>,
        }
        impl<'de> Visitor<'de> for V<'_, '_> {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("boxart by game id")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                while let Some(gid) = map.next_key::<String>()? {
                    let keep =
                        self.ctx.games.contains_key(&gid) && !self.ctx.fronts.contains_key(&gid);
                    if keep {
                        map.next_value_seed(BoxListSeed {
                            ctx: &mut *self.ctx,
                            gid,
                        })?;
                    } else {
                        let _ = map.next_value::<IgnoredAny>()?;
                    }
                    self.ctx.report()?;
                }
                Ok(())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(())
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<(), E> {
                Ok(())
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<(), E> {
                Ok(())
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<(), E> {
                Ok(())
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<(), E> {
                Ok(())
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<(), E> {
                Ok(())
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<(), E> {
                Ok(())
            }
            fn visit_none<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
            fn visit_unit<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
        }
        deserializer.deserialize_any(V { ctx: self.ctx })
    }
}

struct TopSeed<'a, 'b> {
    ctx: &'b mut Ctx<'a>,
}

impl<'de> DeserializeSeed<'de> for TopSeed<'_, '_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        struct V<'a, 'b> {
            ctx: &'b mut Ctx<'a>,
        }
        impl<'de> Visitor<'de> for V<'_, '_> {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a TheGamesDB dump object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "data" => map.next_value_seed(DataSeed {
                            ctx: &mut *self.ctx,
                        })?,
                        "include" => map.next_value_seed(IncludeSeed {
                            ctx: &mut *self.ctx,
                        })?,
                        _ => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(())
            }
            fn visit_str<E: de::Error>(self, _v: &str) -> Result<(), E> {
                Ok(())
            }
            fn visit_string<E: de::Error>(self, _v: String) -> Result<(), E> {
                Ok(())
            }
            fn visit_i64<E: de::Error>(self, _v: i64) -> Result<(), E> {
                Ok(())
            }
            fn visit_u64<E: de::Error>(self, _v: u64) -> Result<(), E> {
                Ok(())
            }
            fn visit_f64<E: de::Error>(self, _v: f64) -> Result<(), E> {
                Ok(())
            }
            fn visit_bool<E: de::Error>(self, _v: bool) -> Result<(), E> {
                Ok(())
            }
            fn visit_none<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
            fn visit_unit<E: de::Error>(self) -> Result<(), E> {
                Ok(())
            }
        }
        deserializer.deserialize_any(V { ctx: self.ctx })
    }
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "stopped")
}

/// Streams database-latest.json and writes `<platform id>.tsv` into
/// `out_dir` for `platforms`: `id \t names \t serial keys \t region \t
/// front box file`, games with a front box only. Bounded memory: the
/// dump is read through visitors, never into a whole value. Odd
/// entries (a non-object game, a non-array list, a null) are skipped,
/// never an error for the whole build; writing no game at all is.
pub fn build_index<R: Read>(
    reader: R,
    platforms: &HashSet<u32>,
    out_dir: &Path,
    progress: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> io::Result<HashMap<u32, usize>> {
    let counter = Arc::new(AtomicU64::new(0));
    let counting = CountingReader {
        inner: reader,
        count: counter.clone(),
    };
    let mut de = serde_json::Deserializer::from_reader(counting);
    let mut ctx = Ctx {
        platforms,
        games: HashMap::new(),
        fronts: HashMap::new(),
        counter,
        last_report: 0,
        progress,
        cancel,
    };
    match (TopSeed { ctx: &mut ctx }).deserialize(&mut de) {
        Ok(()) => {}
        Err(e) => {
            if cancel.load(Ordering::SeqCst) {
                return Err(stopped());
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("reading the TheGamesDB dump: {e}"),
            ));
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(stopped());
    }
    if ctx.games.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no games in the TheGamesDB dump",
        ));
    }
    std::fs::create_dir_all(out_dir)?;
    let mut count: HashMap<u32, usize> = HashMap::new();
    let mut writers: HashMap<u32, BufWriter<File>> = HashMap::new();
    for (id, game) in &ctx.games {
        let Some(front) = ctx.fronts.get(id) else {
            continue;
        };
        let w = match writers.get_mut(&game.platform) {
            Some(w) => w,
            None => {
                let f = File::create(out_dir.join(format!("{}.tsv", game.platform)))?;
                writers.insert(game.platform, BufWriter::new(f));
                writers.get_mut(&game.platform).unwrap()
            }
        };
        writeln!(
            w,
            "{id}\t{}\t{}\t{}\t{front}",
            game.names.join("|"),
            game.serials.join("|"),
            game.region
        )?;
        *count.entry(game.platform).or_insert(0) += 1;
    }
    for w in writers.values_mut() {
        w.flush()?;
    }
    if count.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "no front box art in the TheGamesDB dump",
        ));
    }
    Ok(count)
}

/// A game of a platform index: names, serial keys, region ("USA",
/// "Japan", "Germany"... or ""), front box file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Game {
    pub id: String,
    pub names: Vec<String>,
    pub serials: Vec<String>,
    pub region: String,
    pub file: String,
}

pub fn parse_index(text: &str) -> Vec<Game> {
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 5 || parts[4].is_empty() {
                return None;
            }
            Some(Game {
                id: parts[0].to_string(),
                names: parts[1]
                    .split('|')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                serials: parts[2]
                    .split('|')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                region: parts[3].to_string(),
                file: parts[4].to_string(),
            })
        })
        .collect()
}

/// Titles compared with spaces removed too.
fn keys(name: &str) -> Vec<String> {
    let t = boxart_match::title(name);
    let nospace = t.replace(' ', "");
    if nospace == t {
        vec![t]
    } else {
        vec![t, nospace]
    }
}

/// One system's games by title and by serial.
pub struct Lookup {
    games: Vec<Game>,
    by_title: HashMap<String, Vec<usize>>,
    by_serial: HashMap<String, Vec<usize>>,
}

impl Lookup {
    pub fn new(games: Vec<Game>) -> Lookup {
        let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_serial: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, game) in games.iter().enumerate() {
            for name in &game.names {
                for k in keys(name) {
                    if !k.is_empty() {
                        let hits = by_title.entry(k).or_default();
                        if !hits.contains(&i) {
                            hits.push(i);
                        }
                    }
                }
            }
            for serial in &game.serials {
                let hits = by_serial.entry(serial.clone()).or_default();
                if !hits.contains(&i) {
                    hits.push(i);
                }
            }
        }
        Lookup {
            games,
            by_title,
            by_serial,
        }
    }

    /// The one game with one of `serials` (read from the disc), or null.
    pub fn by_serial(&self, serials: &[String]) -> Option<&Game> {
        let mut found: Vec<usize> = Vec::new();
        for serial in serials {
            for key in serial_keys(serial) {
                if let Some(hits) = self.by_serial.get(&key) {
                    for &i in hits {
                        if !found.contains(&i) {
                            found.push(i);
                        }
                    }
                }
            }
        }
        if found.len() == 1 {
            Some(&self.games[found[0]])
        } else {
            None
        }
    }

    /// The game called `source` (a canonical dump name or a file name).
    /// TheGamesDB often has an entry per region for the same game: the
    /// dump's own region decides, then its wider region, then `prefs`.
    /// Two different entries for one title in that region (NES "Tetris"
    /// by Nintendo and by Tengen) can't be told apart: null. When nothing
    /// is called so, what else the name may mean ([boxart_match::parts]).
    pub fn find(&self, source: &str, prefs: &[String]) -> Option<&Game> {
        for name in std::iter::once(source.to_string()).chain(boxart_match::parts(source)) {
            for k in keys(&name) {
                if let Some(hits) = self.by_title.get(&k) {
                    let hit_games: Vec<&Game> = hits.iter().map(|&i| &self.games[i]).collect();
                    return choose(&hit_games, &name, prefs);
                }
            }
        }
        None
    }
}

fn choose<'a>(hits: &[&'a Game], source: &str, prefs: &[String]) -> Option<&'a Game> {
    if hits.len() == 1 {
        return hits.first().copied();
    }
    let mut own = boxart_match::regions(source);
    // a worldwide release is "(Japan, USA)", whoever it is for: the user's
    // region is the first of them
    own.sort_by_key(|r| prefs.iter().position(|p| p == r || parent(p) == Some(r)).unwrap_or(prefs.len()));
    let mut wanted: Vec<String> = Vec::new();
    let push = |r: &str, wanted: &mut Vec<String>| {
        if !wanted.iter().any(|x| x == r) {
            wanted.push(r.to_string());
        }
    };
    for r in &own {
        push(r, &mut wanted);
    }
    for r in &own {
        if let Some(p) = parent(r) {
            push(p, &mut wanted);
        }
    }
    for r in prefs {
        push(r, &mut wanted);
    }
    push("World", &mut wanted);
    push("", &mut wanted);
    let mut unclear = false;
    for r in &wanted {
        if unclear && !own.contains(r) {
            return None;
        }
        let mut same: Vec<&Game> = hits.iter().filter(|g| g.region == *r).copied().collect();
        if same.is_empty() && !r.is_empty() {
            same = hits
                .iter()
                .filter(|g| parent(&g.region).is_some_and(|p| p == r.as_str()))
                .copied()
                .collect();
        }
        if same.len() == 1 {
            return same.first().copied();
        }
        if same.len() > 1 {
            // (of a "(Japan, USA)" its other region may tell)
            if !own.contains(r) {
                return None;
            }
            unclear = true;
        }
    }
    None
}

fn dir_nonempty(path: &Path) -> bool {
    path.is_dir()
        && std::fs::read_dir(path)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
}

pub fn has_index(cache: &Path) -> bool {
    dir_nonempty(&cache.join("thegamesdb").join("index"))
}

fn stamp_fresh(stamp: &Path) -> bool {
    match std::fs::metadata(stamp).and_then(|m| m.modified()) {
        Ok(t) => match SystemTime::now().duration_since(t) {
            Ok(age) => age < Duration::from_secs(30 * 24 * 3600),
            Err(_) => true,
        },
        Err(_) => false,
    }
}

fn touch_stamp(stamp: &Path) {
    let content = std::fs::read_to_string(stamp).unwrap_or_default();
    let _ = std::fs::write(stamp, content);
}

fn stamp_text(stamp: &Path) -> Option<String> {
    std::fs::read_to_string(stamp)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn remove_tree(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else if path.exists() {
        std::fs::remove_file(path)
    } else {
        Ok(())
    }
}

fn index_old(index: &Path) -> PathBuf {
    index.with_file_name("index.old")
}

/// A crash between the two renames of [swap_index] can leave the index
/// only in `index.old`: put it back.
fn restore_old_index(index: &Path) {
    let old = index_old(index);
    if !index.exists() && old.exists() {
        let _ = std::fs::rename(&old, index);
    }
}

/// `index.new` in place of `index`, crash-safe: index -> index.old,
/// index.new -> index, then index.old is removed; if the second rename
/// fails, index.old is renamed back.
fn swap_index(tmp: &Path, index: &Path) -> io::Result<()> {
    let old = index_old(index);
    if index.exists() {
        // a leftover from a crash after an earlier successful swap
        if old.exists() {
            remove_tree(&old)?;
        }
        std::fs::rename(index, &old)?;
    }
    match std::fs::rename(tmp, index) {
        Ok(()) => {
            if old.exists() {
                let _ = remove_tree(&old);
            }
            Ok(())
        }
        Err(e) => {
            if old.exists() {
                let _ = std::fs::rename(&old, index);
            }
            Err(e)
        }
    }
}

/// Runs a spawn_blocking build, forwarding its progress messages and
/// mirroring `cancel` into the build's own flag while it runs.
async fn finish_build<T>(
    mut handle: tokio::task::JoinHandle<io::Result<T>>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<String>,
    mirror: Arc<AtomicBool>,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
) -> io::Result<T> {
    loop {
        if cancel.load(Ordering::SeqCst) {
            mirror.store(true, Ordering::SeqCst);
        }
        while let Ok(m) = rx.try_recv() {
            progress(m);
        }
        match tokio::time::timeout(Duration::from_millis(20), &mut handle).await {
            Ok(Ok(result)) => {
                while let Ok(m) = rx.try_recv() {
                    progress(m);
                }
                return result;
            }
            Ok(Err(e)) => return Err(io::Error::other(e.to_string())),
            Err(_) => {}
        }
    }
}

fn all_platform_ids() -> HashSet<u32> {
    let mut out = HashSet::new();
    for folder in FOLDERS {
        out.extend(platforms(folder).iter().copied());
    }
    out
}

/// Makes sure the TheGamesDB indexes exist and are at most a month old:
/// downloads the dump to a file, streams it into the indexes, then
/// deletes the dump either way. Err, with the reason: there is no index to
/// use.
/// With `download` false (a single-game scrape) an existing index is
/// used as it is -- stale or not -- and with none there is no download
/// at all. A `cancel` already set on entry returns at once, without
/// any request.
pub async fn ensure(
    net: &net::Net,
    cache: &Path,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
    download: bool,
) -> Result<(), String> {
    use super::net::Fetched;
    let dir = cache.join("thegamesdb");
    let index = dir.join("index");
    let stamp = dir.join("dump.lastmodified");
    restore_old_index(&index);
    let have = dir_nonempty(&index);
    if cancel.load(Ordering::SeqCst) || !download {
        return if have { Ok(()) } else { Err("it is not on this computer".into()) };
    }
    if have && stamp_fresh(&stamp) {
        return Ok(());
    }
    let json = dir.join("database-latest.json");
    let result: Result<(), String> = async {
        let _ = std::fs::create_dir_all(&dir);
        progress("Downloading TheGamesDB...".to_string());
        let ims = if have { stamp_text(&stamp) } else { None };
        let fetched = match net
            .download_to(
                DUMP_URL,
                &json,
                ims.as_deref(),
                &net::BIG_BRIEF,
                &|done: u64, total: Option<u64>| {
                    progress(format!("Downloading TheGamesDB: {}", net::megabytes(done, total)));
                },
                cancel,
            )
            .await
        {
            Ok(f) => f,
            Err(e) => return Err(e.to_string()),
        };
        let last_modified = match fetched {
            Fetched::NotModified => {
                touch_stamp(&stamp);
                return Ok(());
            }
            Fetched::Done { last_modified } => last_modified,
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(stopped().to_string());
        }
        let tmp = dir.join("index.new");
        let _ = std::fs::remove_dir_all(&tmp);
        let mirror = Arc::new(AtomicBool::new(false));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let tx2 = tx.clone();
        let mirror2 = mirror.clone();
        let json2 = json.clone();
        let tmp2 = tmp.clone();
        let owned_platforms = all_platform_ids();
        let handle = tokio::task::spawn_blocking(move || -> io::Result<HashMap<u32, usize>> {
            let file = File::open(&json2)?;
            let reader = BufReader::with_capacity(1 << 16, file);
            let mut prog = |read: u64| {
                let _ = tx2.send(format!("Reading TheGamesDB: {} MB", read >> 20));
            };
            build_index(reader, &owned_platforms, &tmp2, &mut prog, &mirror2)
        });
        drop(tx);
        match finish_build(handle, rx, mirror, progress, cancel).await {
            Ok(_) => {
                if cancel.load(Ordering::SeqCst) {
                    let _ = std::fs::remove_dir_all(&tmp);
                    return Err(stopped().to_string());
                }
                match swap_index(&tmp, &index) {
                    Ok(()) => {
                        let _ = std::fs::write(&stamp, last_modified.as_deref().unwrap_or(""));
                        Ok(())
                    }
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&tmp);
                        Err(net::unusable("TheGamesDB", &e))
                    }
                }
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                Err(net::unusable("TheGamesDB", &e))
            }
        }
    }
    .await;
    let _ = std::fs::remove_file(&json);
    let _ = std::fs::remove_file(dir.join("database-latest.json.part"));
    if have { Ok(()) } else { result }
}

/// Per scrape run: a folder's platform indexes are loaded once, on
/// first use (one [OnceLock] per folder, so concurrent callers share a
/// single load; the caller runs [Session::image_url_for] off the async
/// workers, in `spawn_blocking`). Owns its cache path only.
type FolderLookup = Arc<OnceLock<Option<Arc<Lookup>>>>;

pub struct Session {
    cache: PathBuf,
    lookups: Mutex<HashMap<String, FolderLookup>>,
}

impl Session {
    pub fn new(cache: PathBuf) -> Session {
        Session {
            cache,
            lookups: Mutex::new(HashMap::new()),
        }
    }

    fn lookup(&self, folder: &str) -> Option<Arc<Lookup>> {
        let cell = {
            let mut map = self.lookups.lock().unwrap();
            map.entry(folder.to_string())
                .or_insert_with(|| Arc::new(OnceLock::new()))
                .clone()
        };
        cell.get_or_init(|| self.load(folder)).clone()
    }

    fn load(&self, folder: &str) -> Option<Arc<Lookup>> {
        let dir = self.cache.join("thegamesdb").join("index");
        let mut games: Vec<Game> = Vec::new();
        for platform in platforms(folder) {
            let f = dir.join(format!("{platform}.tsv"));
            if f.is_file() {
                if let Ok(text) = std::fs::read_to_string(&f) {
                    games.extend(parse_index(&text));
                }
            }
        }
        if games.is_empty() {
            None
        } else {
            Some(Arc::new(Lookup::new(games)))
        }
    }

    /// The image URL for a game: by disc serial first, else by title
    /// over `names_to_try` in order. Front boxes only, at "medium" size
    /// (the stickers are tiny): a screen ([Kind::Title], [Kind::Play]) is
    /// always None.
    pub fn image_url_for(
        &self,
        folder: &str,
        serials: &[String],
        names_to_try: &[String],
        kind: Kind,
        prefs: &[String],
    ) -> Option<String> {
        if kind != Kind::Box {
            return None;
        }
        let lookup = self.lookup(folder)?;
        let game = lookup.by_serial(serials).or_else(|| {
            names_to_try
                .iter()
                .find_map(|name| lookup.find(name, prefs))
        })?;
        Some(image_url("medium", &game.file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn dump() -> Vec<u8> {
        // numbers as strings where the real dump has them as numbers and
        // vice versa; region entries for one title; a serial game.
        br#"{
          "data": { "games": [
            {"id": 1, "game_title": "Tetris", "platform": 7, "region_id": 2, "country_id": null,
             "alternates": ["Tetris (Nintendo)"], "uids": [{"uid": "unused-1"}],
             "extra": {"deep": [1, 2, 3]}},
            {"id": "2", "game_title": "Tetris", "platform": "7", "region_id": "6", "country_id": null,
             "alternates": [], "uids": []},
            {"id": 3, "game_title": "Super Mario Bros.", "platform": 7, "region_id": 6, "country_id": 50,
             "alternates": ["Super Mario Bros. (World)"], "uids": [{"uid": "SLUS-00594"}]},
            {"id": 4, "game_title": "Other Platform Game", "platform": 9999, "region_id": 6,
             "alternates": [], "uids": []},
            {"id": 5, "game_title": "No Box Game", "platform": 7, "region_id": 6,
             "alternates": [], "uids": []}
          ]},
          "include": { "boxart": {
            "base_url": {"medium": "https://cdn.thegamesdb.net/images/medium/"},
            "data": {
              "1": [{"type": "boxart", "side": "back", "filename": "boxart/back/1-1.jpg"},
                    {"type": "boxart", "side": "front", "filename": "boxart/front/1-1.jpg"},
                    {"type": "screenshot", "side": "front", "filename": "screenshots/1-1.jpg"}],
              "2": [{"type": "boxart", "side": "front", "filename": "boxart/front/2-1.jpg"}],
              "3": [{"type": "boxart", "side": "front", "filename": "boxart/front/3-1.jpg"}],
              "4": [{"type": "boxart", "side": "front", "filename": "boxart/front/4-1.jpg"}]
            }
          } }
        }"#
        .to_vec()
    }

    fn fixture() -> (std::path::PathBuf, HashMap<u32, usize>) {
        let dir = std::env::temp_dir().join(format!(
            "x7thegamesdb-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let platforms: HashSet<u32> = [7].into_iter().collect();
        let counts = build_index(
            Cursor::new(dump()),
            &platforms,
            &dir,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        (dir, counts)
    }

    #[test]
    fn the_users_region_first() {
        let game = |region: &str| Game { id: region.into(), names: vec!["Super Metroid".into()], serials: vec![], region: region.into(), file: "a.jpg".into() };
        let (jp, us, eu) = (game("Japan"), game("USA"), game("Europe"));
        let pick = |name: &str, prefs: &[&str]| {
            let prefs: Vec<String> = prefs.iter().map(|r| r.to_string()).collect();
            choose(&[&jp, &us, &eu], name, &prefs).map(|g| g.id.clone())
        };
        // of several regions in a name the user's comes first
        assert_eq!(pick("Super Metroid (Japan, USA)", &["USA", "World", "Europe", "Japan"]).as_deref(), Some("USA"));
        assert_eq!(pick("Super Metroid (Japan, USA)", &["Japan", "World", "USA", "Europe"]).as_deref(), Some("Japan"));
        assert_eq!(pick("Super Metroid (USA, Europe)", &["Germany", "Europe", "World", "USA"]).as_deref(), Some("Europe"));
        // a dump of one region keeps it
        assert_eq!(pick("Super Metroid (Japan)", &["USA", "World", "Europe", "Japan"]).as_deref(), Some("Japan"));
        assert_eq!(pick("Super Metroid", &["Europe", "World", "USA"]).as_deref(), Some("Europe"));
    }

    #[test]
    fn builds_and_matches() {
        let (dir, counts) = fixture();
        assert_eq!(counts.get(&7), Some(&3)); // unwanted platform and box-less games dropped
        let text = std::fs::read_to_string(dir.join("7.tsv")).unwrap();
        let games = parse_index(&text);
        assert_eq!(games.len(), 3);
        // game 3's country 50 beats its region 6
        assert_eq!(
            games
                .iter()
                .find(|g| g.id == "3")
                .map(|g| g.region.as_str()),
            Some("USA")
        );
        let lookup = Lookup::new(games);
        // serial by its plain form
        assert_eq!(
            lookup
                .by_serial(&["SLUS-00594".to_string()])
                .map(|g| g.id.as_str()),
            Some("3")
        );
        assert_eq!(
            lookup
                .by_serial(&["SLUS00594".to_string()])
                .map(|g| g.id.as_str()),
            Some("3")
        );
        // region decides between the two Tetris entries (game 1 USA by
        // region_id 2, game 2 Europe by region_id "6" as a string)
        assert_eq!(
            lookup
                .find("Tetris (Europe)", &["USA".to_string()])
                .map(|g| g.id.as_str()),
            Some("2")
        );
        assert_eq!(
            lookup.find("Tetris (USA)", &[]).map(|g| g.id.as_str()),
            Some("1")
        );
        assert_eq!(
            lookup
                .find("Tetris", &["Europe".to_string()])
                .map(|g| g.id.as_str()),
            Some("2")
        );
        assert_eq!(
            lookup
                .find("Super Mario Bros. (World)", &[])
                .map(|g| g.id.as_str()),
            Some("3")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn region_choice() {
        let games = vec![
            Game {
                id: "1".into(),
                names: vec!["Tetris".into()],
                serials: vec![],
                region: "USA".into(),
                file: "a.jpg".into(),
            },
            Game {
                id: "2".into(),
                names: vec!["Tetris".into()],
                serials: vec![],
                region: "Europe".into(),
                file: "b.jpg".into(),
            },
            Game {
                id: "3".into(),
                names: vec!["Duo".into()],
                serials: vec![],
                region: "Germany".into(),
                file: "c.jpg".into(),
            },
            Game {
                id: "4".into(),
                names: vec!["Duo".into()],
                serials: vec![],
                region: "Japan".into(),
                file: "d.jpg".into(),
            },
            Game {
                id: "5".into(),
                names: vec!["Twin".into()],
                serials: vec![],
                region: "USA".into(),
                file: "e.jpg".into(),
            },
            Game {
                id: "6".into(),
                names: vec!["Twin".into()],
                serials: vec![],
                region: "USA".into(),
                file: "f.jpg".into(),
            },
        ];
        let more = [("7", "Both", "USA"), ("8", "Both", "USA"), ("9", "Both", "Japan"), ("10", "Pair", "USA"), ("11", "Pair", "USA"), ("12", "Pair", "Europe")];
        let more = more.map(|(id, name, region)| Game {
            id: id.into(),
            names: vec![name.into()],
            serials: vec![],
            region: region.into(),
            file: format!("{id}.jpg"),
        });
        let lookup = Lookup::new(games.into_iter().chain(more).collect());
        // the dump's own region first
        assert_eq!(
            lookup
                .find("Tetris (Europe)", &["USA".into()])
                .map(|g| g.id.as_str()),
            Some("2")
        );
        // then prefs
        assert_eq!(
            lookup
                .find("Tetris", &["USA".into()])
                .map(|g| g.id.as_str()),
            Some("1")
        );
        // a European country's wider region (Germany -> Europe) decides Duo for Europe
        assert_eq!(
            lookup.find("Duo (Europe)", &[]).map(|g| g.id.as_str()),
            Some("3")
        );
        // two entries in the wanted region: ambiguous
        assert!(lookup.find("Twin (USA)", &[]).is_none());
        assert!(lookup.find("Twin", &["USA".into()]).is_none());
        // of a dump for two regions the other one may tell, but no third
        assert_eq!(lookup.find("Both (Japan, USA)", &["USA".into()]).map(|g| g.id.as_str()), Some("9"));
        assert!(lookup.find("Both (USA)", &["Japan".into()]).is_none());
        assert!(lookup.find("Pair (Japan, USA)", &["USA".into(), "Europe".into()]).is_none());
        // written another way: no space, a disc without brackets, two titles
        for (name, game) in [("Tetris_(Europe)", "2"), ("Duo CD2 (Japan)", "4"), ("Duo / Futari Asobi (Europe)", "3")] {
            assert_eq!(lookup.find(name, &["USA".into()]).map(|g| g.id.as_str()), Some(game), "{name}");
        }
    }

    #[test]
    fn session_and_cancel() {
        let (dir, _) = fixture();
        // a cancelled build errors even on a small dump
        let out = dir.join("cancelled");
        let platforms: HashSet<u32> = [7].into_iter().collect();
        let cancelled = AtomicBool::new(true);
        assert!(build_index(
            Cursor::new(dump()),
            &platforms,
            &out,
            &mut |_| {},
            &cancelled
        )
        .is_err());

        let cache = dir.join("cache");
        let idx = cache.join("thegamesdb").join("index");
        std::fs::create_dir_all(&idx).unwrap();
        std::fs::copy(dir.join("7.tsv"), idx.join("7.tsv")).unwrap();
        assert!(has_index(&cache));
        let session = Session::new(cache);
        assert_eq!(
            session
                .image_url_for("nes", &["SLUS-00594".to_string()], &[], Kind::Box, &[])
                .as_deref(),
            Some("https://cdn.thegamesdb.net/images/medium/boxart/front/3-1.jpg")
        );
        assert_eq!(
            session
                .image_url_for(
                    "nes",
                    &[],
                    &["Super Mario Bros.".to_string()],
                    Kind::Box,
                    &[]
                )
                .as_deref(),
            Some("https://cdn.thegamesdb.net/images/medium/boxart/front/3-1.jpg")
        );
        // box fronts only
        assert!(session
            .image_url_for("nes", &["SLUS-00594".to_string()], &[], Kind::Title, &[])
            .is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn regions_and_serial_keys() {
        assert_eq!(region(Some(2), None), "USA");
        assert_eq!(region(Some(6), Some(50)), "USA"); // country wins
        assert_eq!(region(Some(6), Some(999)), "Europe"); // unknown country falls back
        assert_eq!(region(None, None), "");
        assert_eq!(region(Some(9), None), "");
        assert!(serial_keys("SLUS-00594").contains(&"SLUS00594".to_string()));
        assert!(serial_keys("SLPM-65002-0").contains(&"SLPM65002".to_string()));
        assert!(serial_keys("DL-DOL-GW7P-EUR").contains(&"GW7P".to_string()));
        assert_eq!(platforms("megadrive"), [18, 36]);
        assert_eq!(platforms("msx1"), [4929]);
        assert!(supports("lynx") && !supports("3ds"));
        assert_eq!(
            image_url("medium", "boxart/front/123-1.jpg"),
            "https://cdn.thegamesdb.net/images/medium/boxart/front/123-1.jpg"
        );
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "x7{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn odd_entries_are_skipped() {
        // non-object games, non-array alternates/uids/boxart lists,
        // non-object boxart entries, nulls: skipped, never an error
        let odd = br#"{
          "data": { "games": [
            "not a game", 42, null, true, ["nested", "array"],
            {"id": 1, "game_title": "Odd Game", "platform": 7, "region_id": 6,
             "country_id": null, "alternates": "not-an-array", "uids": 17},
            {"id": "2", "game_title": "Second Odd", "platform": "7",
             "alternates": [null, 5, {"x": 1}, "Second Odd Alt"],
             "uids": ["plain string", 9, null, {"uid": "SLUS-00594"}, {"nope": 1}, ["array"]]},
            {"id": 3, "game_title": "Third Odd", "platform": 7,
             "alternates": null, "uids": null}
          ]},
          "include": { "boxart": { "data": {
            "1": "not an array",
            "2": [42, null, "skip",
                  {"type": null, "side": "front", "filename": "boxart/front/nope.jpg"},
                  {"type": "boxart", "side": "front", "filename": "boxart/front/2-1.jpg"}],
            "3": {"type": "boxart", "side": "front", "filename": "boxart/front/3-1.jpg"}
          } } }
        }"#;
        let dir = temp_dir("tgdb-odd");
        let platforms: HashSet<u32> = [7].into_iter().collect();
        let counts = build_index(
            Cursor::new(odd.to_vec()),
            &platforms,
            &dir,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        // only game 2 ends up with a front box
        assert_eq!(counts.get(&7), Some(&1));
        let games = parse_index(&std::fs::read_to_string(dir.join("7.tsv")).unwrap());
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "2");
        assert!(games[0].names.iter().any(|n| n == "Second Odd Alt"));
        let lookup = Lookup::new(games);
        assert_eq!(
            lookup
                .by_serial(&["SLUS-00594".to_string()])
                .map(|g| g.id.as_str()),
            Some("2")
        );
        let _ = std::fs::remove_dir_all(&dir);
        // games kept but no front box at all: an error
        let no_fronts = br#"{"data": {"games": [
            {"id": 1, "game_title": "Boxless", "platform": 7, "alternates": [], "uids": []}]},
          "include": {"boxart": {"data": {
            "1": [{"type": "boxart", "side": "back", "filename": "boxart/back/1-1.jpg"}]}}}}"#;
        let dir = temp_dir("tgdb-nofront");
        assert!(build_index(
            Cursor::new(no_fronts.to_vec()),
            &platforms,
            &dir,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_loads_once_concurrently() {
        fn assert_send_sync_static<T: Send + Sync + 'static>() {}
        assert_send_sync_static::<Session>();
        let dir = temp_dir("tgdb-session");
        let idx = dir.join("thegamesdb").join("index");
        std::fs::create_dir_all(&idx).unwrap();
        std::fs::write(
            idx.join("7.tsv"),
            "1\tOdd Game\tSLUS00594\tUSA\tboxart/front/1-1.jpg\n",
        )
        .unwrap();
        let session = Arc::new(Session::new(dir.clone()));
        let want =
            Some("https://cdn.thegamesdb.net/images/medium/boxart/front/1-1.jpg".to_string());
        let results: Vec<Option<String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let session = Arc::clone(&session);
                    s.spawn(move || {
                        session.image_url_for(
                            "nes",
                            &["SLUS-00594".to_string()],
                            &[],
                            Kind::Box,
                            &[],
                        )
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(results.iter().all(|r| *r == want));
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swap_restores_on_failed_rename() {
        let dir = temp_dir("tgdb-swap");
        let index = dir.join("index");
        let tmp = dir.join("index.new");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(index.join("f"), "old").unwrap();
        std::fs::write(tmp.join("f"), "new").unwrap();
        swap_index(&tmp, &index).unwrap();
        assert_eq!(std::fs::read_to_string(index.join("f")).unwrap(), "new");
        assert!(!index_old(&index).exists());
        let missing = dir.join("index.missing");
        assert!(swap_index(&missing, &index).is_err());
        assert_eq!(std::fs::read_to_string(index.join("f")).unwrap(), "new");
        assert!(!index_old(&index).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ensure_download_flag_cancel_and_restore() {
        let cache = temp_dir("tgdb-ensure");
        let net = net::Net::new().unwrap();
        let cancel = AtomicBool::new(false);
        let progress = |_m: String| {};
        assert!(ensure(&net, &cache, &progress, &cancel, false).await.is_err());
        let index = cache.join("thegamesdb").join("index");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::write(index.join("x.tsv"), "x").unwrap();
        assert!(ensure(&net, &cache, &progress, &cancel, false).await.is_ok());
        let cancelled = AtomicBool::new(true);
        assert!(ensure(&net, &cache, &progress, &cancelled, true).await.is_ok());
        std::fs::remove_dir_all(&index).unwrap();
        assert!(ensure(&net, &cache, &progress, &cancelled, true).await.is_err());
        let old = cache.join("thegamesdb").join("index.old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("y.tsv"), "y").unwrap();
        assert!(ensure(&net, &cache, &progress, &cancel, false).await.is_ok());
        assert!(index.join("y.tsv").is_file());
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// Live check (ignored): real download into a temp cache.
    /// `cargo test -- --ignored live_ --nocapture`
    #[tokio::test]
    #[ignore = "live network check"]
    async fn live_ensure() {
        let cache = std::env::temp_dir().join(format!("x7thegamesdb-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let net = net::Net::new().unwrap();
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let ok = ensure(&net, &cache, &|m: String| println!("{m}"), &cancel, true).await;
        println!("ensure -> {ok:?} in {:?}", started.elapsed());
        assert!(ok.is_ok() && has_index(&cache));
        let text =
            std::fs::read_to_string(cache.join("thegamesdb").join("index").join("7.tsv")).unwrap();
        println!("platform 7: {} games", text.lines().count());
        let session = Session::new(cache.clone());
        // ("Super Mario Bros." is ambiguous in this dump: two USA entries
        // share its title key, so choose() refuses it -- as MainUI does.
        // This one is unique.)
        let url = session
            .image_url_for(
                "nes",
                &[],
                &["Pony Poki Panic".to_string()],
                Kind::Box,
                &["USA".to_string()],
            )
            .expect("Pony Poki Panic box URL");
        println!("url: {url}");
        let bytes = net.get(&url).await.unwrap().expect("image bytes");
        println!(
            "image: {} bytes, magic {:02x?}",
            bytes.len(),
            &bytes[..bytes.len().min(4)]
        );
        assert!(!bytes.is_empty());
        let _ = std::fs::remove_dir_all(&cache);
    }
}
