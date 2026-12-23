// SPDX-License-Identifier: GPL-3.0-or-later
//! A scrape: for each game, find it on ScreenScraper (by checksums, then by
//! name) and collect its name and details, then look for a picture that
//! suits the system's 3D cartridge and turn it into
//! roms/<system>/media/x7/<key>.x7l (fit). The sources are gone through in
//! the order of [freeart::SOURCES]. With the default setting that is: the
//! label on LaunchBox's photo of the cartridge, else its box front; the box
//! front of libretro's thumbnails; ScreenScraper's scan of the label, else
//! its box front; TheGamesDB's box front (plan). The free sources are the
//! ones MainUI uses (freeart), and go on without ScreenScraper. The arcade
//! boards get the title screen. When a system's games are done, their
//! details are merged into its gamelist.xml. The window follows along
//! through events:
//!
//!   scrape-started   { total }
//!   scrape-status    { message }   (getting ready: database downloads)
//!   scrape-progress  { done, total, folder, key, name, status, source,
//!                      byName, message, label }
//!   scrape-finished  { found, noPicture, notFound, errors, skipped, total,
//!                      cancelled, message, warnings, left, leftSystems,
//!                      next, bySource }

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter};

use crate::fit::{self, Shows, Sticker};
use crate::freeart::{self, boxart_match, FreeArt, Kind, Wanted};
use crate::gamelist::{self, GameMeta, WriteOptions};
use crate::hash::{self, RomInfo};
use crate::regions;
use crate::scan::{self, Game};
use crate::settings::Settings;
use crate::ss::{self, Client, SsError};
use crate::systems::{self, Face, System};

/// A game of the card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameId {
    pub folder: String,
    pub key: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapeRequest {
    /// the systems; empty: every system of the card
    #[serde(default)]
    pub folders: Vec<String>,
    /// only these games (of the one system in `folders`)
    pub keys: Option<Vec<String>>,
    /// skip the games that have a sticker already
    #[serde(default)]
    pub missing_only: bool,
    /// a match the user picked: this ScreenScraper id for the one game
    pub game_id: Option<String>,
    /// go on at this game: the ones before it were done by a scrape that was
    /// stopped ([Finished::next])
    pub from: Option<GameId>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub folder: String,
    pub key: String,
    pub name: String,
    /// "sticker", "nopicture", "notfound", "error"
    pub status: String,
    /// where the sticker came from (its name), for "sticker"
    pub source: Option<String>,
    pub by_name: bool,
    pub message: Option<String>,
    /// the new label file, base64, for the window to show at once
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Finished {
    pub found: usize,
    pub no_picture: usize,
    pub not_found: usize,
    pub errors: usize,
    /// the games that are their own picture (PICO-8 carts): no sticker made
    pub own: usize,
    pub skipped: usize,
    pub total: usize,
    pub cancelled: bool,
    pub message: Option<String>,
    pub warnings: Vec<String>,
    /// stopped early: the games not reached, and their systems' names
    pub left: usize,
    pub left_systems: Vec<String>,
    /// the first game not reached
    pub next: Option<GameId>,
    /// the stickers made, by source (its name), in the sources' order
    pub by_source: Vec<(String, usize)>,
}

struct Task {
    /// its place in the scrape
    n: usize,
    folder: String,
    game: Game,
}

impl Finished {
    /// stopped early: these games were not reached
    fn leave(&mut self, left: &[&Task]) {
        self.left = left.len();
        self.next = left
            .iter()
            .min_by_key(|t| t.n)
            .map(|t| GameId { folder: t.folder.clone(), key: t.game.key.clone() });
        for t in left {
            let name = systems::by_folder(&t.folder).map_or(t.folder.as_str(), |s| s.name).to_string();
            if !self.left_systems.contains(&name) {
                self.left_systems.push(name);
            }
        }
    }
}

enum Outcome {
    /// the details (when ScreenScraper knew the game), the label file,
    /// found by name, the source id
    Sticker(Option<GameMeta>, Vec<u8>, bool, &'static str),
    NoPicture(GameMeta, bool),
    /// the game file is its own picture (a PICO-8 cart): no sticker is
    /// made, a label file would only hide it. The details, if any
    Own(Option<GameMeta>, bool),
    NotFound,
    Error(String),
}

struct SysAcc {
    remaining: usize,
    metas: Vec<GameMeta>,
}

struct Ctx {
    app: AppHandle,
    card: PathBuf,
    /// ScreenScraper, when it is one of the sources and this build has a
    /// developer key
    client: Option<Client>,
    /// set when ScreenScraper refused the account (quota, sign-in,
    /// closed) while free sources are on: they go on without it
    ss_off: AtomicBool,
    free: FreeArt,
    settings: Settings,
    cancel: Arc<AtomicBool>,
    game_id: Option<String>,
    queue: Mutex<VecDeque<Task>>,
    acc: Mutex<HashMap<String, SysAcc>>,
    done: AtomicUsize,
    total: usize,
    result: Mutex<Finished>,
    fatal: Mutex<Option<String>>,
    by_source: Mutex<HashMap<&'static str, usize>>,
}

impl Ctx {
    /// ScreenScraper, while it may be asked
    fn ss(&self) -> Option<&Client> {
        if self.ss_off.load(Ordering::SeqCst) {
            None
        } else {
            self.client.as_ref()
        }
    }

    /// ScreenScraper refused the account. With free sources on it is left
    /// out for the rest of the scrape (said once); otherwise the scrape
    /// stops (Err).
    fn ss_refused(&self, why: String) -> Result<(), String> {
        if self.free.is_empty() {
            return Err(why);
        }
        if !self.ss_off.swap(true, Ordering::SeqCst) {
            self.result
                .lock()
                .unwrap()
                .warnings
                .insert(0, format!("ScreenScraper was left out: {why}"));
        }
        Ok(())
    }
}

/// A kind of picture to look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    /// the cartridge's label (the disc, the card)
    Label,
    /// the front of the box
    Box,
    /// the title screen: the arcade games' sticker (arcade boards have no
    /// label or box), and that of the systems whose sticker is a screen
    Title,
    /// a picture of the game being played, for want of a title screen
    Play,
}

/// What to look for and at which source, one after the other: the first
/// picture that suits the cartridge is the sticker.
fn plan(setting: &str, sys: &System) -> Vec<(Want, &'static str)> {
    let has = |source: &str, want: Want| match want {
        Want::Label => source == freeart::MEDIA_SOURCE || source == "ss",
        Want::Box => true,
        // a cartridge system's title screen (neogeo's) is ScreenScraper's
        // only: LaunchBox's index has none for it
        Want::Title | Want::Play if matches!(sys.face, Face::Label | Face::Own) => source == "ss",
        Want::Title | Want::Play => source != "thegamesdb",
    };
    let mut out = Vec::new();
    // each of these kinds at the first source, then at the next
    let mut look = |kinds: &[Want]| {
        for (source, _) in freeart::SOURCES {
            out.extend(kinds.iter().filter(|k| has(source, **k)).map(|k| (*k, *source)));
        }
    };
    match wants(setting, sys).as_slice() {
        // the source comes before the kind: LaunchBox's box front before
        // another source's label
        [Want::Label, Want::Box, rest @ ..] => {
            look(&[Want::Label, Want::Box]);
            rest.iter().for_each(|k| look(&[*k]));
        }
        kinds => kinds.iter().for_each(|k| look(&[*k])),
    }
    out
}

/// How many pictures of a label a source is asked for, in the hope of one
/// that suits the cartridge.
const TRIES: usize = 3;

/// the kinds of picture to look for, in order, for the sticker setting
fn wants(setting: &str, sys: &System) -> Vec<Want> {
    match sys.face {
        // the arcade boards (mame, fbneo, openbor): always the title
        // screen. For an arcade game, ScreenScraper's "label" and "box" are
        // photos of the cabinet or flyers.
        Face::Board => return vec![Want::Title],
        // the sticker is a screen (a Game & Watch's LCD, a TIC-80
        // cartridge's label in the shape of its screen): what the game
        // shows, and the box only for want of that
        Face::Screen => {
            let mut v = vec![Want::Title, Want::Play];
            if setting != "label" {
                v.push(Want::Box);
            }
            return v;
        }
        Face::Label | Face::Computer | Face::Own => {}
    }
    let mut v = match setting {
        "label" => vec![Want::Label],
        "box-label" => vec![Want::Box, Want::Label],
        _ => vec![Want::Label, Want::Box],
    };
    // for want of both, the title screen: the neogeo folder's cartridges
    // (the AES label and box first), and the computers' cartridges, disks
    // and cassettes, whose games often came in no box the sources have
    if sys.arcade || sys.face == Face::Computer {
        v.push(Want::Title);
    }
    v
}

/// How a picture of that kind goes on the system's medium.
fn shows_as(want: Want, sys: &System) -> Shows {
    match want {
        Want::Label => Shows::Label,
        Want::Box => Shows::Box,
        // on a label that is no screen (a disk's, a cassette's) a screen is
        // cut to it like a box front, to where the title is, not shown
        // whole between black bars
        Want::Title | Want::Play if sys.face == Face::Computer => Shows::Box,
        Want::Title | Want::Play => Shows::Screen,
    }
}

/// ScreenScraper's pictures of the game, the ones to try first at the front
fn ss_pictures(j: &Value, want: Want, sys: &System, order: &[String]) -> Vec<String> {
    let kind = match want {
        Want::Label => "support-texture",
        Want::Box => "box-2D",
        Want::Title => "sstitle",
        Want::Play => "ss",
    };
    let mut order = order.to_vec();
    if want == Want::Label && sys.folder == "nes" {
        // a Famicom label is far from a Game Pak's: after all the others
        order.retain(|r| r != "jp");
    }
    ss::media_urls(j, kind, &order)
}

/// The stickers made while the pictures of a game are gone through: the
/// first that suits the cartridge, else the one that lost the least of its
/// picture.
#[derive(Default)]
struct Pick(Option<(Sticker, &'static str)>);

impl Pick {
    /// One more, from the source. True: nothing more to look for, for this
    /// kind of picture. (There is always more than one kind of label: other
    /// regions, other sources.)
    fn offer(&mut self, want: Want, s: Sticker, source: &'static str) -> bool {
        let enough = want != Want::Label || s.suits();
        if self.0.as_ref().is_none_or(|(b, _)| s.loss < b.loss) {
            self.0 = Some((s, source));
        }
        enough
    }
}

/// the text to search ScreenScraper for: the name the file gives
fn search_name(g: &Game) -> String {
    let n = g.file_name_title.replace(['_', '.'], " ");
    let n = n.trim();
    // "Legend of Zelda, The - ..." -> "Legend of Zelda - ..."
    n.replace(", The", "").replace(", the", "")
}

/// the game's name to match the free sources' pictures by title: its file
/// (or sub-folder) name without the extension
fn file_stem(g: &Game) -> String {
    if g.sub_folder {
        return g.key.clone();
    }
    if scan::p8_png(&g.key) {
        return g.key[..g.key.len() - 7].to_string();
    }
    match g.key.rfind('.') {
        Some(i) if i > 0 => g.key[..i].to_string(),
        _ => g.key.clone(),
    }
}

fn meta_of(j: &Value, t: &Task, order: &[String], lang: &str) -> GameMeta {
    GameMeta {
        key: t.game.key.clone(),
        rel: t.game.rel.clone(),
        ss_id: Some(ss::game_id(j)).filter(|s| !s.is_empty()),
        name: ss::game_name(j, order),
        desc: ss::game_desc(j, lang),
        rating: ss::game_rating(j),
        releasedate: ss::game_date(j, order),
        developer: ss::game_simple(j, "developpeur"),
        publisher: ss::game_simple(j, "editeur"),
        genre: ss::game_genre(j, lang),
        players: ss::game_simple(j, "joueurs"),
    }
}

/// What reading the game file gave: the description ScreenScraper is
/// sent, or why it could not be read.
async fn read_rom(ctx: &Ctx, sys: &System, t: &Task) -> Result<RomInfo, String> {
    let file = ctx.card.join("roms").join(&t.folder).join(&t.game.rel);
    let limit = ctx.settings.hash_limit_mb.saturating_mul(1 << 20);
    let arcade = sys.arcade;
    match tokio::task::spawn_blocking(move || hash::rom_info(&file, arcade, limit)).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => Err(format!("reading the game file: {e}")),
        Err(_) => Err("reading the game file failed".into()),
    }
}

/// find the game on ScreenScraper: the user's pick, the checksums, then
/// the name. Err: ScreenScraper refused the account (the whole scrape);
/// Ok(Err): this game failed.
async fn find(
    ctx: &Ctx,
    client: &Client,
    sys: &System,
    t: &Task,
    rom: Option<&RomInfo>,
) -> Result<Result<Option<(Value, bool)>, String>, String> {
    if let Some(id) = &ctx.game_id {
        return match client.game_by_id(sys.ss_ids[0], id).await {
            Ok(j) => Ok(Ok(j.map(|j| (j, false)))),
            Err(SsError::Fatal(m)) => Err(m),
            Err(SsError::NotFound) => Ok(Ok(None)),
            Err(SsError::Other(m)) => Ok(Err(m)),
        };
    }
    if let Some(rom) = rom {
        for &sid in sys.ss_ids {
            match client.game_by_rom(sid, rom).await {
                Ok(Some(j)) => return Ok(Ok(Some((j, false)))),
                Ok(None) | Err(SsError::NotFound) => {}
                Err(SsError::Fatal(m)) => return Err(m),
                Err(SsError::Other(m)) => return Ok(Err(m)),
            }
        }
    }
    // arcade sets are known by their set name only: no name search
    if sys.arcade {
        return Ok(Ok(None));
    }
    let q = search_name(&t.game);
    if q.chars().count() < 2 {
        return Ok(Ok(None));
    }
    let list = match client.search(sys.ss_ids[0], &q).await {
        Ok(l) => l,
        Err(SsError::Fatal(m)) => return Err(m),
        Err(_) => return Ok(Ok(None)),
    };
    let hit = list
        .iter()
        .find(|j| sys.ss_ids.contains(&ss::game_system_id(j)))
        .cloned();
    let Some(mut j) = hit else { return Ok(Ok(None)) };
    if !j["medias"].is_array() && !j["medias"].is_object() {
        let id = ss::game_id(&j);
        match client.game_by_id(sys.ss_ids[0], &id).await {
            Ok(Some(full)) => j = full,
            Err(SsError::Fatal(m)) => return Err(m),
            _ => {}
        }
    }
    Ok(Ok(Some((j, true))))
}

/// the picture as a sticker; None when it can't be read or is not one of
/// the system's cartridge
async fn make(bytes: Vec<u8>, sys: &'static System, shows: Shows) -> Option<Sticker> {
    tokio::task::spawn_blocking(move || fit::sticker(&bytes, sys, shows)).await.ok()?.ok()
}

/// the sticker as the game's label file on the card
fn write_sticker(ctx: &Ctx, t: &Task, data: &[u8]) -> Result<(), String> {
    let path = scan::label_path(&ctx.card.join("roms").join(&t.folder), &t.game.key);
    path.parent()
        .map(std::fs::create_dir_all)
        .unwrap_or(Ok(()))
        .and_then(|_| gamelist::write_atomic(&path, data))
        .map_err(|e| format!("writing the sticker to the card: {e}"))
}

/// ScreenScraper's pictures of the game `j`. Ok(true): one suits the
/// cartridge, nothing more to look for; Err: ScreenScraper refused the
/// account (the whole scrape).
async fn from_ss(
    ctx: &Ctx,
    j: &Value,
    want: Want,
    sys: &'static System,
    order: &[String],
    pick: &mut Pick,
) -> Result<bool, String> {
    for url in ss_pictures(j, want, sys, order).iter().take(TRIES) {
        // (refused while this game was looked at)
        let Some(client) = ctx.ss() else { break };
        let bytes = match client.download(url).await {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(SsError::Fatal(why)) => {
                ctx.ss_refused(why)?;
                break;
            }
            Err(_) => continue,
        };
        if let Some(s) = make(bytes, sys, shows_as(want, sys)).await {
            if pick.offer(want, s, "ss") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A free source's pictures of the game. True: one suits the cartridge.
/// `err` gets the first trouble with the network.
async fn from_free(
    ctx: &Ctx,
    source: &'static str,
    g: &Wanted<'_>,
    want: Want,
    sys: &'static System,
    pick: &mut Pick,
    err: &mut Option<String>,
) -> bool {
    let kind = match want {
        Want::Label => {
            let say = |m: String| {
                let _ = ctx.app.emit("scrape-status", serde_json::json!({ "message": m }));
            };
            if let Some(w) = ctx.free.get_photos(g.folder, &say, &ctx.cancel).await {
                ctx.result.lock().unwrap().warnings.push(w);
            }
            for url in ctx.free.media(g).await.iter().take(TRIES) {
                match ctx.free.get(url).await {
                    Ok(Some(b)) => {
                        if let Some(s) = make(b, sys, Shows::Media).await {
                            if pick.offer(want, s, source) {
                                return true;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        err.get_or_insert(e);
                    }
                }
            }
            return false;
        }
        Want::Box => Kind::Box,
        Want::Title => Kind::Title,
        Want::Play => Kind::Play,
    };
    match ctx.free.find(source, g, kind).await {
        Ok(Some(b)) => match make(b, sys, shows_as(want, sys)).await {
            Some(s) => pick.offer(want, s, source),
            None => false,
        },
        Ok(None) => false,
        Err(e) => {
            err.get_or_insert(e);
            false
        }
    }
}

async fn process(ctx: &Ctx, t: &Task) -> Result<Outcome, String> {
    let Some(sys) = systems::by_folder(&t.folder) else {
        return Ok(Outcome::Error("unknown system".into()));
    };
    let mut file_regions = regions::from_file_name(&t.game.key);
    for r in regions::from_file_name(&t.game.rel) {
        if !file_regions.contains(&r) {
            file_regions.push(r);
        }
    }
    let order = regions::order(&file_regions, &ctx.settings.region);
    if ctx.game_id.is_some() && ctx.ss().is_none() {
        return Ok(Outcome::Error("A match picked by hand needs ScreenScraper, which is not used now".into()));
    }

    // 1. ScreenScraper: the game and its details (it does not have every
    // system)
    let mut meta: Option<GameMeta> = None;
    let mut found: Option<Value> = None;
    let mut by_name = false;
    let mut err: Option<String> = None;
    let mut crc: Option<String> = None;
    let has_ss = !sys.ss_ids.is_empty();
    if let Some(client) = ctx.ss().filter(|_| has_ss) {
        let rom = if ctx.game_id.is_some() {
            None
        } else {
            match read_rom(ctx, sys, t).await {
                Ok(r) => Some(r),
                Err(e) => return Ok(Outcome::Error(e)),
            }
        };
        // the checksum of the game itself (not of an arcade set's zip)
        // spares the free sources reading the file again
        if !sys.arcade {
            crc = rom.as_ref().and_then(|r| r.crc.clone());
        }
        match find(ctx, client, sys, t, rom.as_ref()).await {
            Ok(Ok(Some((j, bn)))) => {
                by_name = bn;
                meta = Some(meta_of(&j, t, &order, &ctx.settings.language));
                found = Some(j);
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => err = Some(e),
            Err(why) => ctx.ss_refused(why)?,
        }
    } else if has_ss
        && ctx.client.is_some()
        && ctx.settings.sources.iter().any(|s| s == "ss")
        && !ctx.free.supports(&t.folder)
    {
        // only ScreenScraper covers this system, and it was left out
        return Ok(Outcome::Error("ScreenScraper was left out of this scrape".into()));
    }

    // a cart that is its own picture gets none
    if t.game.own_picture {
        return Ok(match err {
            Some(e) if meta.is_none() => Outcome::Error(e),
            _ => Outcome::Own(meta, by_name),
        });
    }

    // 2. the picture
    let path = ctx.card.join("roms").join(&t.folder).join(&t.game.rel);
    let stem = file_stem(&t.game);
    let prefs = boxart_match::region_prefs(&regions::order(&[], &ctx.settings.region));
    let known = found.as_ref().map(|j| ss::game_names(j, &order)).unwrap_or_default();
    let g = Wanted { folder: &t.folder, path: &path, stem: &stem, crc: crc.as_deref(), known: &known, picked: ctx.game_id.is_some(), prefs: &prefs };
    let mut pick = Pick::default();
    for (want, source) in plan(&ctx.settings.sticker, sys) {
        // the title screen of a cartridge or disk: for want of anything else
        if want == Want::Title && pick.0.is_some() {
            break;
        }
        let enough = match (source, &found) {
            ("ss", Some(j)) => from_ss(ctx, j, want, sys, &order, &mut pick).await?,
            ("ss", None) => false,
            _ => ctx.free.has(source, &t.folder) && from_free(ctx, source, &g, want, sys, &mut pick, &mut err).await,
        };
        if enough {
            break;
        }
        if ctx.cancel.load(Ordering::SeqCst) {
            // stopped: not a second-best sticker for want of a better one
            return Ok(Outcome::Error("stopped".into()));
        }
    }
    if let Some((s, source)) = pick.0 {
        return Ok(match write_sticker(ctx, t, &s.data) {
            Ok(()) => Outcome::Sticker(meta, s.data, by_name, source),
            Err(e) => Outcome::Error(e),
        });
    }
    if let Some(m) = meta {
        return Ok(Outcome::NoPicture(m, by_name));
    }
    match err {
        Some(e) => Ok(Outcome::Error(e)),
        None => Ok(Outcome::NotFound),
    }
}

async fn flush(ctx: &Ctx, folder: &str, metas: Vec<GameMeta>) {
    if metas.is_empty() {
        return;
    }
    let card = ctx.card.clone();
    let folder_s = folder.to_string();
    let opts = WriteOptions {
        replace_names: ctx.settings.replace_names,
        metadata: ctx.settings.metadata,
    };
    let r = tokio::task::spawn_blocking(move || gamelist::merge(&card, &folder_s, &metas, opts)).await;
    let warn = match r {
        Ok(Ok(w)) => w,
        Ok(Err(e)) => Some(format!("gamelist.xml not written: {e}")),
        Err(_) => Some(format!("roms/{folder}/gamelist.xml not written")),
    };
    if let Some(w) = warn {
        ctx.result.lock().unwrap().warnings.push(w);
    }
}

async fn worker(ctx: Arc<Ctx>) {
    loop {
        if ctx.cancel.load(Ordering::SeqCst) {
            break;
        }
        let Some(task) = ctx.queue.lock().unwrap().pop_front() else { break };
        let outcome = match process(&ctx, &task).await {
            // stopped in the middle of the game: not counted, it is left
            Ok(Outcome::Error(_)) if ctx.cancel.load(Ordering::SeqCst) => {
                ctx.queue.lock().unwrap().push_front(task);
                break;
            }
            Ok(o) => o,
            Err(fatal) => {
                *ctx.fatal.lock().unwrap() = Some(fatal.clone());
                ctx.cancel.store(true, Ordering::SeqCst);
                // the game is not counted: it was not really tried
                ctx.queue.lock().unwrap().push_front(task);
                break;
            }
        };
        let (status, source, message, label_b64, meta, by_name) = match outcome {
            Outcome::Sticker(m, data, bn, src) => {
                ctx.result.lock().unwrap().found += 1;
                *ctx.by_source.lock().unwrap().entry(src).or_default() += 1;
                let b = base64::engine::general_purpose::STANDARD.encode(&data);
                ("sticker", Some(freeart::source_name(src).to_string()), None, Some(b), m, bn)
            }
            Outcome::NoPicture(m, bn) => {
                ctx.result.lock().unwrap().no_picture += 1;
                ("nopicture", None, Some("Found, but no source has a picture for the sticker".to_string()), None, Some(m), bn)
            }
            Outcome::Own(m, bn) => {
                ctx.result.lock().unwrap().own += 1;
                ("own", None, None, None, m, bn)
            }
            Outcome::NotFound => {
                ctx.result.lock().unwrap().not_found += 1;
                ("notfound", None, None, None, None, false)
            }
            Outcome::Error(e) => {
                ctx.result.lock().unwrap().errors += 1;
                ("error", None, Some(e), None, None, false)
            }
        };
        let name = meta
            .as_ref()
            .and_then(|m| m.name.clone())
            .unwrap_or_else(|| task.game.name.clone());
        let to_flush = {
            let mut acc = ctx.acc.lock().unwrap();
            let a = acc.get_mut(&task.folder).unwrap();
            if let Some(m) = meta {
                a.metas.push(m);
            }
            a.remaining -= 1;
            (a.remaining == 0).then(|| std::mem::take(&mut a.metas))
        };
        if let Some(metas) = to_flush {
            flush(&ctx, &task.folder, metas).await;
        }
        let done = ctx.done.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = ctx.app.emit(
            "scrape-progress",
            Progress {
                done,
                total: ctx.total,
                folder: task.folder.clone(),
                key: task.game.key.clone(),
                name,
                status: status.into(),
                source,
                by_name,
                message,
                label: label_b64,
            },
        );
    }
}

/// The games a request covers, and of the games it leaves out how many have
/// a sticker already and how many are their own picture.
fn tasks(card: &std::path::Path, req: &ScrapeRequest) -> (Vec<Task>, usize, usize) {
    let folders: Vec<String> = if req.folders.is_empty() {
        systems::SYSTEMS.iter().map(|s| s.folder.to_string()).collect()
    } else {
        req.folders.clone()
    };
    let mut out: Vec<Task> = Vec::new();
    let mut skipped = 0;
    let mut own = 0;
    let mut n = 0;
    for f in folders {
        if systems::by_folder(&f).is_none() {
            continue;
        }
        let dir = card.join("roms").join(&f);
        if !dir.is_dir() {
            continue;
        }
        for g in scan::scan(&dir) {
            if let Some(keys) = &req.keys {
                if !keys.contains(&g.key) {
                    continue;
                }
            }
            // a cart that is its own picture misses none
            if req.missing_only && g.own_picture {
                own += 1;
                continue;
            }
            if req.missing_only && g.has_label {
                skipped += 1;
                continue;
            }
            out.push(Task { n, folder: f.clone(), game: g });
            n += 1;
        }
    }
    // going on: a game that is gone since then starts it all over
    if let Some(from) = &req.from {
        if let Some(i) = out.iter().position(|t| t.folder == from.folder && t.game.key == from.key) {
            out.drain(..i);
        }
    }
    (out, skipped, own)
}

fn finish(app: &AppHandle, fin: Finished) {
    let _ = app.emit("scrape-finished", fin);
}

pub async fn run(
    app: AppHandle,
    card: PathBuf,
    cache: PathBuf,
    settings: Settings,
    client: Option<Client>,
    req: ScrapeRequest,
    cancel: Arc<AtomicBool>,
) {
    let card2 = card.clone();
    let req2 = req.clone();
    let (list, skipped, own) = tokio::task::spawn_blocking(move || tasks(&card2, &req2))
        .await
        .unwrap_or_default();
    let total = list.len();
    let _ = app.emit("scrape-started", serde_json::json!({ "total": total }));
    let mut fin = Finished { skipped, own, total, ..Default::default() };
    if total == 0 {
        fin.message = Some(if skipped + own > 0 {
            "Every game already has a sticker".into()
        } else {
            "No games to scrape".into()
        });
        return finish(&app, fin);
    }
    let free = match FreeArt::new(&cache, &settings.sources, cancel.clone()) {
        Ok(f) => f,
        Err(e) => {
            fin.message = Some(e);
            return finish(&app, fin);
        }
    };

    // ScreenScraper's account: the threads and the pace it may use.
    // Without one, its anonymous pace: one thread, the default interval
    // (ssuserInfos needs a signed-in user). Without ScreenScraper, the
    // free sources' own threads.
    let mut threads = if settings.threads > 0 { settings.threads } else { 4 }.clamp(1, 8);
    let mut ss_off = false;
    if let Some(client) = &client {
        threads = 1;
        let account = if client.signed_in() {
            client.user_info().await
        } else {
            Err(SsError::Other("not signed in".into()))
        };
        let refused = match account {
            Ok(u) => {
                threads = if settings.threads > 0 {
                    settings.threads.min(u.max_threads)
                } else {
                    u.max_threads
                }
                .clamp(1, 8);
                client.set_rate(u.max_requests_per_min, threads);
                (u.max_requests_per_day > 0 && u.requests_today >= u.max_requests_per_day)
                    .then(|| "Your ScreenScraper quota for today is used up. Try again tomorrow.".to_string())
            }
            Err(SsError::Fatal(m)) => Some(m),
            Err(_) => {
                client.set_rate(0, 1);
                None
            }
        };
        if let Some(why) = refused {
            if free.is_empty() {
                fin.message = Some(why);
                return finish(&app, fin);
            }
            fin.warnings.push(format!("ScreenScraper was left out: {why}"));
            ss_off = true;
            threads = if settings.threads > 0 { settings.threads } else { 4 }.clamp(1, 8);
        }
    }

    // the databases the free sources match against, before the games
    let mut folders: Vec<String> = list.iter().map(|t| t.folder.clone()).collect();
    folders.dedup();
    if !free.is_empty() {
        let app2 = app.clone();
        // (a download tells of every piece that comes in: said when it reads
        // differently)
        let last = Mutex::new(String::new());
        let say = move |m: String| {
            let mut last = last.lock().unwrap();
            if *last != m {
                let _ = app2.emit("scrape-status", serde_json::json!({ "message": m }));
                *last = m;
            }
        };
        // the LaunchBox and TheGamesDB downloads (100 MB and more) only for
        // a scrape of whole systems; one game uses what is there already, and
        // gets LaunchBox's photos when it comes to that
        let download = req.keys.is_none() && req.game_id.is_none();
        let w = free.prepare(&folders, download, &say, &cancel).await;
        fin.warnings.extend(w);
        if cancel.load(Ordering::SeqCst) {
            fin.cancelled = true;
            fin.leave(&list.iter().collect::<Vec<_>>());
            return finish(&app, fin);
        }
    }

    let mut acc: HashMap<String, SysAcc> = HashMap::new();
    for t in &list {
        acc.entry(t.folder.clone())
            .or_insert(SysAcc { remaining: 0, metas: vec![] })
            .remaining += 1;
    }
    let ctx = Arc::new(Ctx {
        app: app.clone(),
        card,
        client,
        ss_off: AtomicBool::new(ss_off),
        free,
        settings,
        cancel: cancel.clone(),
        game_id: req.game_id.clone(),
        queue: Mutex::new(list.into_iter().collect()),
        acc: Mutex::new(acc),
        done: AtomicUsize::new(0),
        total,
        result: Mutex::new(fin),
        fatal: Mutex::new(None),
        by_source: Mutex::new(HashMap::new()),
    });
    let mut handles = Vec::new();
    for _ in 0..threads {
        handles.push(tauri::async_runtime::spawn(worker(ctx.clone())));
    }
    for h in handles {
        let _ = h.await;
    }
    // stopped early: the systems that were not finished keep what was found
    let rest: Vec<(String, Vec<GameMeta>)> = {
        let mut acc = ctx.acc.lock().unwrap();
        acc.iter_mut()
            .filter(|(_, a)| a.remaining > 0 && !a.metas.is_empty())
            .map(|(f, a)| (f.clone(), std::mem::take(&mut a.metas)))
            .collect()
    };
    for (f, metas) in rest {
        flush(&ctx, &f, metas).await;
    }
    let mut fin = ctx.result.lock().unwrap().clone();
    fin.cancelled = cancel.load(Ordering::SeqCst);
    {
        let by = ctx.by_source.lock().unwrap();
        fin.by_source = freeart::SOURCES
            .iter()
            .filter_map(|(id, name)| by.get(id).map(|n| (name.to_string(), *n)))
            .collect();
    }
    // stopped early: what was not reached (the systems in scrape order)
    fin.leave(&ctx.queue.lock().unwrap().iter().collect::<Vec<_>>());
    if let Some(m) = ctx.fatal.lock().unwrap().clone() {
        fin.message = Some(m);
    }
    finish(&app, fin);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticker_order() {
        use Want::*;
        let sys = |f| systems::by_folder(f).unwrap();
        assert_eq!(wants("label-box", sys("snes")), [Label, Box]);
        assert_eq!(wants("label", sys("snes")), [Label]);
        assert_eq!(wants("box-label", sys("snes")), [Box, Label]);
        for board in ["fbneo", "mame"] {
            for setting in ["label-box", "box-label", "label"] {
                assert_eq!(wants(setting, sys(board)), [Title]);
            }
        }
        assert_eq!(wants("box-label", sys("neogeo")), [Box, Label, Title]);
        // "Label only": no box fronts from anywhere
        assert_eq!(wants("label", sys("neogeo")), [Label, Title]);
        // OpenBOR's games go on the arcade board: the title screen only
        assert_eq!(wants("box-label", sys("openbor")), [Title]);
        // a screen for a sticker: what the game shows, the box last
        for screen in ["gw", "arduboy", "pocketstation", "j2me", "tic80", "lowresnx", "chip8", "vaporspec"] {
            assert_eq!(wants("label-box", sys(screen)), [Title, Play, Box], "{screen}");
            assert_eq!(wants("box-label", sys(screen)), [Title, Play, Box], "{screen}");
            assert_eq!(wants("label", sys(screen)), [Title, Play], "{screen}");
            assert_eq!(shows_as(Title, sys(screen)), Shows::Screen);
            assert_eq!(shows_as(Play, sys(screen)), Shows::Screen);
        }
        // a computer's disk or cassette: its label, its box, and the title
        // screen for want of both, cut to the label
        for computer in ["c64", "vic20", "amiga600", "atari800", "atarist", "zx81", "thomson", "pc88", "x1", "dos", "scummvm"] {
            assert_eq!(wants("label-box", sys(computer)), [Label, Box, Title], "{computer}");
            assert_eq!(wants("label", sys(computer)), [Label, Title], "{computer}");
            assert_eq!(shows_as(Title, sys(computer)), Shows::Box);
            assert_eq!(shows_as(Label, sys(computer)), Shows::Label);
        }
        // the new cartridge and disc systems: as every console's
        for label in ["supergrafx", "pcfx", "channelf", "supervision", "pico8"] {
            assert_eq!(wants("label-box", sys(label)), [Label, Box], "{label}");
        }
        // the title screen of an arcade game stays whole
        assert_eq!(shows_as(Title, sys("neogeo")), Shows::Screen);
        assert_eq!(shows_as(Title, sys("mame")), Shows::Screen);
        assert_eq!(shows_as(Box, sys("gw")), Shows::Box);
    }

    #[test]
    fn source_order() {
        use Want::*;
        let of = |setting: &str, f: &str| plan(setting, systems::by_folder(f).unwrap());
        // LaunchBox first, then libretro, then ScreenScraper: a source's
        // label, else its box front, before the next source is asked
        let cart = [(Label, "launchbox"), (Box, "launchbox"), (Box, "libretro"), (Label, "ss"), (Box, "ss"), (Box, "thegamesdb")];
        assert_eq!(of("label-box", "nes"), cart);
        assert_eq!(of("label", "nes"), [(Label, "launchbox"), (Label, "ss")]);
        // a box front from anywhere before any label
        assert_eq!(
            of("box-label", "nes"),
            [(Box, "launchbox"), (Box, "libretro"), (Box, "ss"), (Box, "thegamesdb"), (Label, "launchbox"), (Label, "ss")]
        );
        // for want of both, the title screen: neogeo's from ScreenScraper
        assert_eq!(of("label-box", "neogeo")[..6], cart);
        assert_eq!(of("label-box", "neogeo")[6..], [(Title, "ss")]);
        let titles = [(Title, "launchbox"), (Title, "libretro"), (Title, "ss")];
        assert_eq!(of("label-box", "c64")[6..], titles);
        assert_eq!(of("label-box", "mame"), titles);
        // a screen: every source's title screen before any other picture
        let gw = of("label-box", "gw");
        assert_eq!(gw[..3], titles);
        assert_eq!(gw[3..6], [(Play, "launchbox"), (Play, "libretro"), (Play, "ss")]);
        assert_eq!(gw[6..], [(Box, "launchbox"), (Box, "libretro"), (Box, "ss"), (Box, "thegamesdb")]);
    }

    #[test]
    fn what_a_scrape_leaves_out() {
        use std::fs;
        let card = std::env::temp_dir().join(format!("x7tasks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&card);
        let roms = card.join("roms");
        for sys in ["pico8", "nes"] {
            fs::create_dir_all(roms.join(sys).join("media/x7")).unwrap();
        }
        fs::write(roms.join("pico8/celeste.p8.png"), "x").unwrap();
        fs::write(roms.join("pico8/Jelpi (demo).p8"), "x").unwrap();
        fs::write(roms.join("nes/Has one.nes"), "x").unwrap();
        fs::write(roms.join("nes/Has none.nes"), "x").unwrap();
        // a sticker of one pixel
        let mut sticker = b"X7L1".to_vec();
        sticker.extend([1, 0, 1, 0, 0, 0]);
        fs::write(scan::label_path(&roms.join("nes"), "Has one.nes"), sticker).unwrap();
        let req = |missing_only| ScrapeRequest { folders: vec![], keys: None, missing_only, game_id: None, from: None };
        let keys = |t: &[Task]| t.iter().map(|t| format!("{}/{}", t.folder, t.game.key)).collect::<Vec<_>>();
        // the missing stickers only: the game that has one is left out, and
        // so is the cart that is its own picture, counted apart
        let (list, skipped, own) = tasks(&card, &req(true));
        assert_eq!(keys(&list), ["nes/Has none.nes", "pico8/Jelpi (demo).p8"]);
        assert_eq!((skipped, own), (1, 1));
        // every game: the cart too, for its name and details
        let (list, skipped, own) = tasks(&card, &req(false));
        assert_eq!(keys(&list), ["nes/Has none.nes", "nes/Has one.nes", "pico8/celeste.p8.png", "pico8/Jelpi (demo).p8"]);
        assert_eq!((skipped, own), (0, 0));
        // stopped with the games of two workers given back: the next scrape
        // goes on at the first of them
        let mut fin = Finished::default();
        fin.leave(&[&list[2], &list[1], &list[3]]);
        assert_eq!((fin.left, fin.left_systems.len()), (3, 2));
        let next = GameId { folder: "nes".into(), key: "Has one.nes".into() };
        assert_eq!(fin.next.as_ref(), Some(&next));
        let (rest, ..) = tasks(&card, &ScrapeRequest { from: fin.next, ..req(false) });
        assert_eq!(keys(&rest), keys(&list[1..]));
        // that game is gone from the card: all of them
        let gone = Some(GameId { key: "Gone.nes".into(), ..next });
        assert_eq!(tasks(&card, &ScrapeRequest { from: gone, ..req(false) }).0.len(), 4);
        // nothing left
        let mut fin = Finished::default();
        fin.leave(&[]);
        assert!(fin.left == 0 && fin.next.is_none());
        let _ = fs::remove_dir_all(&card);
    }

    #[test]
    fn label_regions() {
        let media = |r: &str| serde_json::json!({"type": "support-texture", "url": format!("https://x/{r}"), "region": r});
        let j = serde_json::json!({ "medias": [media("jp"), media("eu"), media("us")] });
        let order: Vec<String> = ["jp", "us"].map(String::from).to_vec();
        let of = |f| ss_pictures(&j, Want::Label, systems::by_folder(f).unwrap(), &order);
        assert_eq!(of("snes"), ["https://x/jp", "https://x/us", "https://x/eu"]);
        // the Famicom's label only when there is no Game Pak's
        assert_eq!(of("nes")[0], "https://x/us");
        assert!(ss_pictures(&j, Want::Box, systems::by_folder("nes").unwrap(), &order).is_empty());
    }

    #[test]
    fn the_best_sticker() {
        let s = |loss| Sticker { data: vec![], loss };
        let mut p = Pick::default();
        // a label that is cut too much: another one is looked for
        assert!(!p.offer(Want::Label, s(0.7), "ss"));
        assert!(!p.offer(Want::Label, s(0.8), "launchbox"));
        assert_eq!(p.0.as_ref().map(|b| b.1), Some("ss"));
        // a box front ends the search, and is used when it is cut less
        assert!(p.offer(Want::Box, s(0.75), "libretro"));
        assert_eq!(p.0.as_ref().map(|b| b.1), Some("ss"));
        assert!(p.offer(Want::Box, s(0.2), "libretro"));
        assert_eq!(p.0.as_ref().map(|b| b.1), Some("libretro"));
        assert!(Pick::default().offer(Want::Label, s(0.1), "ss"));
    }

    #[test]
    fn stems() {
        let g = |key: &str, sub: bool| Game {
            key: key.into(),
            rel: key.into(),
            name: String::new(),
            file_name_title: String::new(),
            size: 0,
            has_label: false,
            own_picture: false,
            sub_folder: sub,
        };
        assert_eq!(file_stem(&g("Tetris (World).gb", false)), "Tetris (World)");
        assert_eq!(file_stem(&g("Final Fantasy VII (USA)", true)), "Final Fantasy VII (USA)");
        assert_eq!(file_stem(&g("sf2.zip", false)), "sf2");
        assert_eq!(file_stem(&g("celeste.p8.png", false)), "celeste");
        assert_eq!(file_stem(&g("celeste.p8", false)), "celeste");
    }
}
