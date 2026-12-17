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
use std::sync::{Arc, Mutex};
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
        }
        deserializer.deserialize_map(V { ctx: self.ctx })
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
        }
        deserializer.deserialize_seq(V { ctx: self.ctx })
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
        }
        deserializer.deserialize_seq(V {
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
                }
                deserializer.deserialize_map(V { ctx: self.ctx })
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
        }
        deserializer.deserialize_map(V { ctx: self.ctx })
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
        }
        deserializer.deserialize_map(V { ctx: self.ctx })
    }
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "stopped")
}

/// Streams database-latest.json and writes `<platform id>.tsv` into
/// `out_dir` for `platforms`: `id \t names \t serial keys \t region \t
/// front box file`, games with a front box only. Bounded memory: the
/// dump is read through visitors, never into a whole value.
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
    /// by Nintendo and by Tengen) can't be told apart: null.
    pub fn find(&self, source: &str, prefs: &[String]) -> Option<&Game> {
        for k in keys(source) {
            if let Some(hits) = self.by_title.get(&k) {
                let hit_games: Vec<&Game> = hits.iter().map(|&i| &self.games[i]).collect();
                return choose(&hit_games, source, prefs);
            }
        }
        None
    }
}

fn choose<'a>(hits: &[&'a Game], source: &str, prefs: &[String]) -> Option<&'a Game> {
    if hits.len() == 1 {
        return hits.first().copied();
    }
    let own = boxart_match::regions(source);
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
    for r in &wanted {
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
            return None;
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

#[allow(dead_code)] // for a later single-game note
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

/// `index.new` in place of `index` (the old index gone first).
fn swap_index(tmp: &Path, index: &Path) -> io::Result<()> {
    if index.exists() {
        std::fs::remove_dir_all(index)?;
    }
    match std::fs::rename(tmp, index) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::create_dir_all(index)?;
            for entry in std::fs::read_dir(tmp)? {
                let entry = entry?;
                if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    std::fs::copy(entry.path(), index.join(entry.file_name()))?;
                }
            }
            let _ = std::fs::remove_dir_all(tmp);
            Ok(())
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
/// deletes the dump either way. False when there is no index to use.
pub async fn ensure(
    net: &net::Net,
    cache: &Path,
    progress: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
) -> bool {
    use super::net::Fetched;
    let dir = cache.join("thegamesdb");
    let index = dir.join("index");
    let stamp = dir.join("dump.lastmodified");
    let have = dir_nonempty(&index);
    if have && stamp_fresh(&stamp) {
        return true;
    }
    let json = dir.join("database-latest.json");
    let result: bool = async {
        let _ = std::fs::create_dir_all(&dir);
        progress("Downloading TheGamesDB...".to_string());
        let ims = if have { stamp_text(&stamp) } else { None };
        let fetched = match net
            .download_to(
                DUMP_URL,
                &json,
                ims.as_deref(),
                &|done: u64, total: Option<u64>| {
                    let total_mb = total
                        .map(|t| (t >> 20).to_string())
                        .unwrap_or_else(|| "?".to_string());
                    progress(format!(
                        "Downloading TheGamesDB: {} / {total_mb} MB",
                        done >> 20
                    ));
                },
                cancel,
            )
            .await
        {
            Ok(f) => f,
            Err(_) => return have,
        };
        let last_modified = match fetched {
            Fetched::NotModified => {
                touch_stamp(&stamp);
                return true;
            }
            Fetched::Done { last_modified } => last_modified,
        };
        if cancel.load(Ordering::SeqCst) {
            return have;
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
                    return have;
                }
                match swap_index(&tmp, &index) {
                    Ok(()) => {
                        let _ = std::fs::write(&stamp, last_modified.as_deref().unwrap_or(""));
                        true
                    }
                    Err(_) => {
                        let _ = std::fs::remove_dir_all(&tmp);
                        have
                    }
                }
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&tmp);
                have
            }
        }
    }
    .await;
    let _ = std::fs::remove_file(&json);
    let _ = std::fs::remove_file(dir.join("database-latest.json.part"));
    result
}

/// Per scrape run: a folder's platform indexes are loaded once, on
/// first use.
pub struct Session {
    cache: PathBuf,
    lookups: Mutex<HashMap<String, Option<Arc<Lookup>>>>,
}

impl Session {
    pub fn new(cache: PathBuf) -> Session {
        Session {
            cache,
            lookups: Mutex::new(HashMap::new()),
        }
    }

    fn lookup(&self, folder: &str) -> Option<Arc<Lookup>> {
        if let Some(v) = self.lookups.lock().unwrap().get(folder) {
            return v.clone();
        }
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
        let loaded = if games.is_empty() {
            None
        } else {
            Some(Arc::new(Lookup::new(games)))
        };
        self.lookups
            .lock()
            .unwrap()
            .insert(folder.to_string(), loaded.clone());
        loaded
    }

    /// The image URL for a game: by disc serial first, else by title
    /// over `names_to_try` in order. Front boxes only, at "medium" size
    /// (the stickers are tiny): [Kind::Title] is always None.
    pub fn image_url_for(
        &self,
        folder: &str,
        serials: &[String],
        names_to_try: &[String],
        kind: Kind,
        prefs: &[String],
    ) -> Option<String> {
        if kind == Kind::Title {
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
        let lookup = Lookup::new(games);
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
        let ok = ensure(&net, &cache, &|m: String| println!("{m}"), &cancel).await;
        println!("ensure -> {ok} in {:?}", started.elapsed());
        assert!(ok && has_index(&cache));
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
