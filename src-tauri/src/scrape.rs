// SPDX-License-Identifier: GPL-3.0-or-later
//! A scrape: for each game, find it on ScreenScraper (by checksums, then by
//! name), turn its label (or box front) into roms/<system>/media/x7/<key>.x7l
//! and collect its name and details; when ScreenScraper has no picture, or
//! does not know the game, or cannot be used, the free sources are asked
//! for the box front (the title screen for the arcade boards): libretro's
//! thumbnails, LaunchBox and TheGamesDB, the ones MainUI uses (freeart).
//! When a system's games are done, their details are merged into its
//! gamelist.xml. The window follows along through events:
//!
//!   scrape-started   { total }
//!   scrape-status    { message }   (getting ready: database downloads)
//!   scrape-progress  { done, total, folder, key, name, status, source,
//!                      byName, message, label }
//!   scrape-finished  { found, noPicture, notFound, errors, skipped, total,
//!                      cancelled, message, warnings, left, leftSystems,
//!                      bySource }

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter};

use crate::freeart::{self, boxart_match, FreeArt, Kind};
use crate::gamelist::{self, GameMeta, WriteOptions};
use crate::hash::{self, RomInfo};
use crate::label;
use crate::regions;
use crate::scan::{self, Game};
use crate::settings::Settings;
use crate::ss::{self, Client, SsError};
use crate::systems::{self, System};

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
    pub skipped: usize,
    pub total: usize,
    pub cancelled: bool,
    pub message: Option<String>,
    pub warnings: Vec<String>,
    /// stopped early: the games not reached, and their systems' names
    pub left: usize,
    pub left_systems: Vec<String>,
    /// the stickers made, by source (its name), in the sources' order
    pub by_source: Vec<(String, usize)>,
}

struct Task {
    folder: String,
    game: Game,
}

enum Outcome {
    /// the details (when ScreenScraper knew the game), the label file,
    /// found by name, the source id
    Sticker(Option<GameMeta>, Vec<u8>, bool, &'static str),
    NoPicture(GameMeta, bool),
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

/// ScreenScraper's title screen: the arcade games' sticker (arcade boards
/// have no label or box)
const TITLE: &str = "sstitle";

/// the picture kinds to try, in order, for the sticker setting
fn sticker_kinds(setting: &str, sys: &System) -> Vec<&'static str> {
    // the arcade boards (mame, fbneo): always the title screen. For an
    // arcade game, ScreenScraper's "label" and "box" are photos of the
    // cabinet or flyers. The neogeo folder's cartridges keep the AES
    // label and box, then the title screen.
    if sys.board {
        return vec![TITLE];
    }
    let mut v = match setting {
        "label" => vec!["support-texture"],
        "box-label" => vec!["box-2D", "support-texture"],
        _ => vec!["support-texture", "box-2D"],
    };
    if sys.arcade {
        v.push(TITLE);
    }
    v
}

/// the picture the free sources are asked for: the title screen for the
/// arcade boards, else the box front, which "Label only" rules out
fn free_kind(setting: &str, sys: &System) -> Option<Kind> {
    if sys.board {
        Some(Kind::Title)
    } else if setting == "label" {
        None
    } else {
        Some(Kind::Box)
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

/// the picture as the game's label file on the card: the file's bytes;
/// Ok(None) when the picture could not be read
async fn write_sticker(
    ctx: &Ctx,
    sys: &System,
    t: &Task,
    bytes: Vec<u8>,
    fit: label::Fit,
) -> Result<Option<Vec<u8>>, String> {
    let aspect = sys.aspect();
    let conv = tokio::task::spawn_blocking(move || label::convert(&bytes, aspect, fit)).await;
    let Ok(Ok((w, h, px))) = conv else { return Ok(None) };
    let data = label::encode(w, h, &px);
    let path = scan::label_path(&ctx.card.join("roms").join(&t.folder), &t.game.key);
    path.parent()
        .map(std::fs::create_dir_all)
        .unwrap_or(Ok(()))
        .and_then(|_| gamelist::write_atomic(&path, &data))
        .map_err(|e| format!("writing the sticker to the card: {e}"))?;
    Ok(Some(data))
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

    // 1. ScreenScraper: the game, its details and its picture
    let mut meta: Option<GameMeta> = None;
    let mut by_name = false;
    let mut ss_err: Option<String> = None;
    let mut crc: Option<String> = None;
    if let Some(client) = ctx.ss() {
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
                let m = meta_of(&j, t, &order, &ctx.settings.language);
                for kind in sticker_kinds(&ctx.settings.sticker, sys) {
                    let Some(url) = ss::media_url(&j, kind, &order) else { continue };
                    let bytes = match client.download(&url).await {
                        Ok(Some(b)) => b,
                        Ok(None) => continue,
                        Err(SsError::Fatal(why)) => {
                            ctx.ss_refused(why)?;
                            break;
                        }
                        Err(_) => continue,
                    };
                    let fit = if kind == TITLE { label::Fit::Screen } else { label::Fit::Crop };
                    match write_sticker(ctx, sys, t, bytes, fit).await {
                        Ok(Some(data)) => return Ok(Outcome::Sticker(Some(m), data, by_name, "ss")),
                        Ok(None) => continue,
                        Err(e) => return Ok(Outcome::Error(e)),
                    }
                }
                meta = Some(m);
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => ss_err = Some(e),
            Err(why) => ctx.ss_refused(why)?,
        }
    } else if ctx.client.is_some() && ctx.settings.sources.iter().any(|s| s == "ss") && !ctx.free.supports(&t.folder) {
        // only ScreenScraper covers this system, and it was left out
        return Ok(Outcome::Error("ScreenScraper was left out of this scrape".into()));
    }

    // 2. the free sources: the box front (the title screen of a board).
    // Not for a match the user picked by hand: they match by the file's
    // own name and checksum, which is what the pick was meant to override
    let free_kind = free_kind(&ctx.settings.sticker, sys)
        .filter(|_| ctx.game_id.is_none() && ctx.free.supports(&t.folder));
    if let Some(kind) = free_kind {
        let path = ctx.card.join("roms").join(&t.folder).join(&t.game.rel);
        let prefs = boxart_match::region_prefs(&regions::order(&[], &ctx.settings.region));
        let fit = if kind == Kind::Title { label::Fit::Screen } else { label::Fit::Crop };
        match ctx.free.find(&t.folder, &path, &file_stem(&t.game), kind, &prefs, crc.as_deref()).await {
            Ok(Some(art)) => match write_sticker(ctx, sys, t, art.bytes, fit).await {
                Ok(Some(data)) => return Ok(Outcome::Sticker(meta, data, by_name, art.source)),
                Ok(None) => {}
                Err(e) => return Ok(Outcome::Error(e)),
            },
            Ok(None) => {}
            Err(e) => {
                if meta.is_none() && ss_err.is_none() {
                    ss_err = Some(e);
                }
            }
        }
    }
    if let Some(m) = meta {
        return Ok(Outcome::NoPicture(m, by_name));
    }
    match ss_err {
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

/// The games a request covers.
fn tasks(card: &std::path::Path, req: &ScrapeRequest) -> (Vec<Task>, usize) {
    let folders: Vec<String> = if req.folders.is_empty() {
        systems::SYSTEMS.iter().map(|s| s.folder.to_string()).collect()
    } else {
        req.folders.clone()
    };
    let mut out = Vec::new();
    let mut skipped = 0;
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
            if req.missing_only && g.has_label {
                skipped += 1;
                continue;
            }
            out.push(Task { folder: f.clone(), game: g });
        }
    }
    (out, skipped)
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
    let (list, skipped) = tokio::task::spawn_blocking(move || tasks(&card2, &req2))
        .await
        .unwrap_or_default();
    let total = list.len();
    let _ = app.emit("scrape-started", serde_json::json!({ "total": total }));
    let mut fin = Finished { skipped, total, ..Default::default() };
    if total == 0 {
        fin.message = Some(if skipped > 0 {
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
        let say = move |m: String| {
            let _ = app2.emit("scrape-status", serde_json::json!({ "message": m }));
        };
        // the LaunchBox and TheGamesDB downloads (100 MB and more) only for
        // a scrape of whole systems; one game uses what is there already
        let download = req.keys.is_none() && req.game_id.is_none();
        let w = free.prepare(&folders, download, &say, &cancel).await;
        fin.warnings.extend(w);
        if cancel.load(Ordering::SeqCst) {
            fin.cancelled = true;
            fin.left = total;
            for t in &list {
                let n = systems::by_folder(&t.folder).map_or(t.folder.as_str(), |s| s.name).to_string();
                if !fin.left_systems.contains(&n) {
                    fin.left_systems.push(n);
                }
            }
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
    {
        let queue = ctx.queue.lock().unwrap();
        fin.left = queue.len();
        for t in queue.iter() {
            let name = systems::by_folder(&t.folder).map_or(t.folder.as_str(), |s| s.name).to_string();
            if !fin.left_systems.contains(&name) {
                fin.left_systems.push(name);
            }
        }
    }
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
        let snes = systems::by_folder("snes").unwrap();
        let fbneo = systems::by_folder("fbneo").unwrap();
        assert_eq!(sticker_kinds("label-box", snes), ["support-texture", "box-2D"]);
        assert_eq!(sticker_kinds("label", snes), ["support-texture"]);
        assert_eq!(sticker_kinds("box-label", snes), ["box-2D", "support-texture"]);
        assert_eq!(sticker_kinds("label-box", fbneo), ["sstitle"]);
        assert_eq!(sticker_kinds("box-label", fbneo), ["sstitle"]);
        assert_eq!(sticker_kinds("label", fbneo), ["sstitle"]);
        let mame = systems::by_folder("mame").unwrap();
        assert_eq!(sticker_kinds("label-box", mame), ["sstitle"]);
        let neogeo = systems::by_folder("neogeo").unwrap();
        assert_eq!(sticker_kinds("box-label", neogeo), ["box-2D", "support-texture", "sstitle"]);
    }

    #[test]
    fn free_source_pictures() {
        let snes = systems::by_folder("snes").unwrap();
        let mame = systems::by_folder("mame").unwrap();
        let neogeo = systems::by_folder("neogeo").unwrap();
        assert_eq!(free_kind("label-box", snes), Some(Kind::Box));
        assert_eq!(free_kind("box-label", snes), Some(Kind::Box));
        // "Label only": no box fronts from anywhere
        assert_eq!(free_kind("label", snes), None);
        assert_eq!(free_kind("label", mame), Some(Kind::Title));
        assert_eq!(free_kind("label-box", neogeo), Some(Kind::Box));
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
            sub_folder: sub,
        };
        assert_eq!(file_stem(&g("Tetris (World).gb", false)), "Tetris (World)");
        assert_eq!(file_stem(&g("Final Fantasy VII (USA)", true)), "Final Fantasy VII (USA)");
        assert_eq!(file_stem(&g("sf2.zip", false)), "sf2");
    }
}
