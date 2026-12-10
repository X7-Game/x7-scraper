// SPDX-License-Identifier: GPL-3.0-or-later
//! A scrape: for each game, find it on ScreenScraper (by checksums, then by
//! name), turn its label (or box front) into roms/<system>/media/x7/<key>.x7l
//! and collect its name and details; when a system's games are done, merge
//! them into its gamelist.xml. The window follows along through events:
//!
//!   scrape-started   { total }
//!   scrape-progress  { done, total, folder, key, name, status, message, label }
//!   scrape-finished  { found, noPicture, notFound, errors, skipped, total,
//!                      cancelled, message, warnings }

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter};

use crate::gamelist::{self, GameMeta, WriteOptions};
use crate::hash;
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
}

struct Task {
    folder: String,
    game: Game,
}

enum Outcome {
    Sticker(GameMeta, Vec<u8>, bool),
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
    client: Client,
    settings: Settings,
    cancel: Arc<AtomicBool>,
    game_id: Option<String>,
    queue: Mutex<VecDeque<Task>>,
    acc: Mutex<HashMap<String, SysAcc>>,
    done: AtomicUsize,
    total: usize,
    result: Mutex<Finished>,
    fatal: Mutex<Option<String>>,
}

/// ScreenScraper's title screen: the arcade games' sticker when there is
/// no label or box (arcade boards have neither, most of the time)
const TITLE: &str = "sstitle";

/// the picture kinds to try, in order, for the sticker setting
fn sticker_kinds(setting: &str, sys: &System) -> Vec<&'static str> {
    let mut v = match setting {
        "label" => vec!["support-texture"],
        "box-label" => vec!["box-2D", "support-texture"],
        _ => vec!["support-texture", "box-2D"],
    };
    // the arcade board (fbneo): an arcade game's "box" on ScreenScraper
    // is a flyer or a photo of the cabinet, never a box. The neogeo
    // folder's cartridges keep it: there it is the AES box.
    if sys.model == "arcade" {
        v.retain(|k| *k != "box-2D");
    }
    if sys.arcade {
        v.push(TITLE);
    }
    v
}

/// the text to search ScreenScraper for: the name the file gives
fn search_name(g: &Game) -> String {
    let n = g.file_name_title.replace(['_', '.'], " ");
    let n = n.trim();
    // "Legend of Zelda, The - ..." -> "Legend of Zelda - ..."
    n.replace(", The", "").replace(", the", "")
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

/// find the game: the user's pick, the checksums, then the name
async fn find(ctx: &Ctx, sys: &System, t: &Task) -> Result<Result<Option<(Value, bool)>, String>, String> {
    if let Some(id) = &ctx.game_id {
        return match ctx.client.game_by_id(sys.ss_ids[0], id).await {
            Ok(j) => Ok(Ok(j.map(|j| (j, false)))),
            Err(SsError::Fatal(m)) => Err(m),
            Err(SsError::NotFound) => Ok(Ok(None)),
            Err(SsError::Other(m)) => Ok(Err(m)),
        };
    }
    let file = ctx.card.join("roms").join(&t.folder).join(&t.game.rel);
    let limit = ctx.settings.hash_limit_mb.saturating_mul(1 << 20);
    let arcade = sys.arcade;
    let rom = tokio::task::spawn_blocking(move || hash::rom_info(&file, arcade, limit)).await;
    let rom = match rom {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return Ok(Err(format!("reading the game file: {e}"))),
        Err(_) => return Ok(Err("reading the game file failed".into())),
    };
    for &sid in sys.ss_ids {
        match ctx.client.game_by_rom(sid, &rom).await {
            Ok(Some(j)) => return Ok(Ok(Some((j, false)))),
            Ok(None) | Err(SsError::NotFound) => {}
            Err(SsError::Fatal(m)) => return Err(m),
            Err(SsError::Other(m)) => return Ok(Err(m)),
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
    let list = match ctx.client.search(sys.ss_ids[0], &q).await {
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
        match ctx.client.game_by_id(sys.ss_ids[0], &id).await {
            Ok(Some(full)) => j = full,
            Err(SsError::Fatal(m)) => return Err(m),
            _ => {}
        }
    }
    Ok(Ok(Some((j, true))))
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
    let (j, by_name) = match find(ctx, sys, t).await? {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(Outcome::NotFound),
        Err(m) => return Ok(Outcome::Error(m)),
    };
    let meta = meta_of(&j, t, &order, &ctx.settings.language);

    let sys_dir = ctx.card.join("roms").join(&t.folder);
    for kind in sticker_kinds(&ctx.settings.sticker, sys) {
        let Some(url) = ss::media_url(&j, kind, &order) else { continue };
        let bytes = match ctx.client.download(&url).await {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(SsError::Fatal(m)) => return Err(m),
            Err(_) => continue,
        };
        let aspect = sys.aspect();
        let fit = if kind == TITLE { label::Fit::Screen } else { label::Fit::Crop };
        let conv = tokio::task::spawn_blocking(move || label::convert(&bytes, aspect, fit)).await;
        let Ok(Ok((w, h, px))) = conv else { continue };
        let data = label::encode(w, h, &px);
        let path = scan::label_path(&sys_dir, &t.game.key);
        let write = path
            .parent()
            .map(std::fs::create_dir_all)
            .unwrap_or(Ok(()))
            .and_then(|_| gamelist::write_atomic(&path, &data));
        if let Err(e) = write {
            return Ok(Outcome::Error(format!("writing the sticker to the card: {e}")));
        }
        return Ok(Outcome::Sticker(meta, data, by_name));
    }
    Ok(Outcome::NoPicture(meta, by_name))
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
            Ok(o) => o,
            Err(fatal) => {
                *ctx.fatal.lock().unwrap() = Some(fatal.clone());
                ctx.cancel.store(true, Ordering::SeqCst);
                // the game is not counted: it was not really tried
                ctx.queue.lock().unwrap().push_front(task);
                break;
            }
        };
        let (status, message, label_b64, meta, by_name) = match outcome {
            Outcome::Sticker(m, data, bn) => {
                ctx.result.lock().unwrap().found += 1;
                let b = base64::engine::general_purpose::STANDARD.encode(&data);
                ("sticker", None, Some(b), Some(m), bn)
            }
            Outcome::NoPicture(m, bn) => {
                ctx.result.lock().unwrap().no_picture += 1;
                ("nopicture", Some("ScreenScraper has no picture for the sticker".to_string()), None, Some(m), bn)
            }
            Outcome::NotFound => {
                ctx.result.lock().unwrap().not_found += 1;
                ("notfound", None, None, None, false)
            }
            Outcome::Error(e) => {
                ctx.result.lock().unwrap().errors += 1;
                ("error", Some(e), None, None, false)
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

pub async fn run(
    app: AppHandle,
    card: PathBuf,
    settings: Settings,
    client: Client,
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
        let _ = app.emit("scrape-finished", fin);
        return;
    }

    // the account: the threads and the pace it may use. Without one,
    // ScreenScraper's anonymous pace: one thread, the default interval
    // (ssuserInfos needs a signed-in user).
    let mut threads = 1u32;
    let account = if client.signed_in() {
        client.user_info().await
    } else {
        Err(SsError::Other("not signed in".into()))
    };
    match account {
        Ok(u) => {
            if u.max_requests_per_day > 0 && u.requests_today >= u.max_requests_per_day {
                fin.message = Some("Your ScreenScraper quota for today is used up. Try again tomorrow.".into());
                let _ = app.emit("scrape-finished", fin);
                return;
            }
            threads = if settings.threads > 0 {
                settings.threads.min(u.max_threads)
            } else {
                u.max_threads
            }
            .clamp(1, 8);
            client.set_rate(u.max_requests_per_min, threads);
        }
        Err(SsError::Fatal(m)) => {
            fin.message = Some(m);
            let _ = app.emit("scrape-finished", fin);
            return;
        }
        Err(_) => client.set_rate(0, 1),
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
        settings,
        cancel: cancel.clone(),
        game_id: req.game_id.clone(),
        queue: Mutex::new(list.into_iter().collect()),
        acc: Mutex::new(acc),
        done: AtomicUsize::new(0),
        total,
        result: Mutex::new(fin),
        fatal: Mutex::new(None),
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
    let _ = app.emit("scrape-finished", fin);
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
        assert_eq!(sticker_kinds("label-box", fbneo), ["support-texture", "sstitle"]);
        assert_eq!(sticker_kinds("box-label", fbneo), ["support-texture", "sstitle"]);
        assert_eq!(sticker_kinds("label", fbneo), ["support-texture", "sstitle"]);
        let mame = systems::by_folder("arcade").unwrap();
        assert_eq!(sticker_kinds("label-box", mame), ["support-texture", "sstitle"]);
        let neogeo = systems::by_folder("neogeo").unwrap();
        assert_eq!(sticker_kinds("box-label", neogeo), ["box-2D", "support-texture", "sstitle"]);
    }
}
