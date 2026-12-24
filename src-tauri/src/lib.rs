// SPDX-License-Identifier: GPL-3.0-or-later
//! X7 Game Scraper: the commands the window calls.

mod awake;
mod card;
mod fit;
mod freeart;
mod gamelist;
mod hash;
mod label;
mod notes;
mod regions;
mod scan;
mod scrape;
mod settings;
mod ss;
mod systems;
mod xml;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, PhysicalSize, RunEvent, State, WindowEvent};

use notes::Notes;
use settings::{Settings, SettingsPatch, SettingsView};

/// A scrape, from START until its last file is written.
#[derive(Clone, Default)]
struct Job {
    /// it is to stop
    cancel: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
}

/// How long the window waits for a stopped scrape to write what it found
/// before it closes; and the app, when it is ended without its window (the
/// computer shuts down).
const CLOSE_WAIT: Duration = Duration::from_secs(8);
const EXIT_WAIT: Duration = Duration::from_secs(3);

struct AppState {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    /// they could not be written: the file has older ones
    unsaved: AtomicBool,
    /// the free sources' downloads and indexes
    cache_dir: PathBuf,
    job: Mutex<Option<Job>>,
}

impl AppState {
    fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Change the settings, and their file: only what `how` changes, for the
    /// app may be open twice, each time with settings of its own.
    fn change(&self, how: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        let mut now = self.settings.lock().unwrap();
        let file = if self.unsaved.load(Ordering::SeqCst) { None } else { Settings::read(&self.settings_path) };
        let mut new = file.unwrap_or_else(|| now.clone());
        how(&mut new);
        *now = new.clone();
        let saved = new.save(&self.settings_path);
        self.unsaved.store(saved.is_err(), Ordering::SeqCst);
        saved.map(|()| new).map_err(|e| format!("The settings could not be saved: {e}"))
    }

    /// The scrape that runs now.
    fn running(&self) -> Option<Job> {
        self.job.lock().unwrap().clone().filter(|j| !j.over.load(Ordering::SeqCst))
    }

    fn client(&self, user: Option<(String, String)>) -> Result<ss::Client, String> {
        let dev = ss::DevKey::from_build().ok_or_else(no_dev_key)?;
        let user = user.or_else(|| {
            let s = self.settings();
            Some((s.ss_user, s.ss_password))
        });
        ss::Client::new(dev, user)
    }
}

fn no_dev_key() -> String {
    "This build of X7 Game Scraper has no ScreenScraper developer key, so it cannot use ScreenScraper. Turn on a free picture source in Settings, or use a release build from GitHub.".into()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    has_dev_key: bool,
    regions: Vec<(String, String)>,
    languages: Vec<(String, String)>,
    /// the picture sources: (id, name), in the order they are tried
    sources: Vec<(String, String)>,
    /// the sources whose list of pictures is not on this computer yet:
    /// (id, MB to download)
    downloads: Vec<(String, u32)>,
    systems: Vec<SystemInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemInfo {
    folder: String,
    name: String,
    model: String,
    aspect: f64,
    /// ScreenScraper has the system: its games can be looked for there
    ss: bool,
}

#[tauri::command]
fn app_info(app: tauri::AppHandle, state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        has_dev_key: ss::DevKey::from_build().is_some(),
        regions: regions::REGIONS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        languages: regions::LANGUAGES.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        sources: freeart::SOURCES.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        downloads: freeart::downloads(&state.cache_dir).into_iter().map(|(id, mb)| (id.to_string(), mb)).collect(),
        systems: systems::SYSTEMS
            .iter()
            .map(|s| SystemInfo {
                folder: s.folder.into(),
                name: s.name.into(),
                model: s.model.into(),
                aspect: s.aspect(),
                ss: !s.ss_ids.is_empty(),
            })
            .collect(),
    }
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> SettingsView {
    state.settings().view()
}

#[tauri::command]
fn set_settings(state: State<'_, AppState>, patch: SettingsPatch) -> Result<SettingsView, String> {
    Ok(state.change(|s| s.apply(patch))?.view())
}

#[tauri::command]
async fn account(state: State<'_, AppState>) -> Result<ss::UserInfo, String> {
    let client = state.client(None)?;
    if !client.signed_in() {
        return Err("Not signed in".into());
    }
    client.user_info_quick().await.map_err(|e| e.to_string())
}

/// Whether ScreenScraper takes the account; [keep_account] keeps it.
#[tauri::command]
async fn sign_in(state: State<'_, AppState>, user: String, password: String) -> Result<ss::UserInfo, String> {
    let user = user.trim().to_string();
    if user.is_empty() || password.is_empty() {
        return Err("Type your ScreenScraper user name and password".into());
    }
    let client = state.client(Some((user, password)))?;
    let info = client.user_info_quick().await.map_err(|e| e.to_string())?;
    if info.id.trim().is_empty() {
        return Err("ScreenScraper did not accept the user name and password".into());
    }
    Ok(info)
}

/// The account that [sign_in] found good is the one to use from now on. The
/// window says so when it was not cancelled meanwhile.
#[tauri::command]
fn keep_account(state: State<'_, AppState>, user: String, password: String) -> Result<SettingsView, String> {
    let s = state.change(|s| (s.ss_user, s.ss_password) = (user.trim().to_string(), password))?;
    Ok(s.view())
}

#[tauri::command]
fn sign_out(state: State<'_, AppState>) -> Result<SettingsView, String> {
    let s = state.change(|s| {
        s.ss_user.clear();
        s.ss_password.clear();
    })?;
    Ok(s.view())
}

/// Work that waits for a disk. A command that is no async fn runs on the
/// window's own thread: an SD card that is busy, as it is while a scrape
/// reads and writes it, would hold the mouse and the keys up.
async fn off_the_window<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_cards() -> Result<Vec<card::Card>, String> {
    off_the_window(card::detect).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CardView {
    card: card::Card,
    systems: Vec<card::SystemView>,
    /// where "Every game again" was stopped, the last one first
    go_on: Vec<notes::Place>,
    /// the games that lie in roms/ itself, where the console does not look
    loose: usize,
    /// the folders with files in roms/ that no system of X7 Game has
    unknown: Vec<String>,
    /// the systems whose folders can't be read, by name
    unreadable: Vec<String>,
}

/// The folder the user picked has no games of the console.
fn no_card(picked: &Path) -> String {
    // the card's small drive (a new card has only this one)
    if picked.join("x7game").is_dir() || picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case("x7game")) {
        return "That is the card's X7GAME drive, with the console's system. The games are on X7DATA: \
                a new card has that drive after the console's first start."
            .into();
    }
    "That folder is not an X7 Game card: it has no roms folder".into()
}

/// Open a card (or a folder the user picked): its systems with games.
#[tauri::command]
async fn open_card(state: State<'_, AppState>, path: String) -> Result<CardView, String> {
    let picked = PathBuf::from(&path);
    let busy = state.running().is_some();
    let (root, view) = off_the_window(move || {
        let root = card::root_of(Path::new(&path)).or_else(|| {
            // a fresh X7DATA without roms/ yet is still the card
            card::detect()
                .into_iter()
                .find(|c| Path::new(&c.path) == Path::new(&path))
                .map(|c| PathBuf::from(c.path))
        })?;
        if let Some(why) = card::unreadable(&root) {
            return Some(Err(why));
        }
        let notes = if busy { Notes::load(&root) } else { scrape::settle(&root) };
        let systems = card::systems(&root, &notes);
        let (loose, unknown) = card::strays(&root);
        let unreadable = card::unreadable_systems(&root);
        let card = card::describe(&root);
        Some(Ok((root, CardView { card, systems, go_on: notes.places, loose, unknown, unreadable })))
    })
    .await?
    .ok_or_else(|| no_card(&picked))??;
    let (last, x7) = (Some(root.to_string_lossy().into_owned()), view.card.x7);
    let s = state.settings();
    if (&s.last_card, s.last_card_x7) != (&last, x7) {
        let _ = state.change(|s| (s.last_card, s.last_card_x7) = (last, x7));
    }
    Ok(view)
}

#[tauri::command]
async fn list_games(path: String, folder: String) -> Result<Vec<scan::Game>, String> {
    if systems::by_folder(&folder).is_none() {
        return Err("unknown system".into());
    }
    let root = PathBuf::from(path);
    off_the_window(move || {
        if !root.join("roms").is_dir() {
            return Err("The card is not there any more".into());
        }
        let mut games = scan::scan(&root.join("roms").join(&folder));
        let notes = Notes::load(&root);
        for g in &mut games {
            g.picked = notes.picked(&folder, &g.key).is_some();
        }
        Ok(games)
    })
    .await?
}

/// Forget the match the user picked by hand: the next scrape looks for the
/// game by itself again.
#[tauri::command]
async fn forget_match(path: String, folder: String, key: String) -> Result<(), String> {
    off_the_window(move || {
        Notes::change(Path::new(&path), |n| {
            if let Some(games) = n.picked.get_mut(&folder) {
                games.remove(&key);
            }
        })
    })
    .await?
    .map_err(|e| format!("The match could not be forgotten: {e}"))
}

/// The card's roms folder in the computer's file manager (the card itself
/// when it has none yet).
#[tauri::command]
fn open_roms(app: tauri::AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = PathBuf::from(path);
    let roms = root.join("roms");
    let dir = if roms.is_dir() { roms } else { root };
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| format!("The folder could not be opened: {e}"))
}

/// A game of the window's list (scan::Game).
#[derive(Deserialize)]
struct GameRef {
    folder: String,
    key: String,
    rel: String,
    legacy: Option<String>,
}

/// The path of a file or a folder below the system's folder, and never one
/// that leads out of it.
fn inside(p: &str) -> bool {
    let odd = |c: char| c == '\\' || c == '\0' || cfg!(windows) && c == ':';
    !p.contains(odd) && p.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

fn label_file(path: &str, folder: &str, key: &str) -> Result<PathBuf, String> {
    if systems::by_folder(folder).is_none() || !inside(key) {
        return Err("bad game".into());
    }
    Ok(scan::label_path(&Path::new(path).join("roms").join(folder), key))
}

/// Where the game's label may be: under its key, else where it was when its
/// folder was taken for one game.
fn label_files(path: &str, g: &GameRef) -> Result<Vec<PathBuf>, String> {
    [Some(&g.key), g.legacy.as_ref()].into_iter().flatten().map(|k| label_file(path, &g.folder, k)).collect()
}

/// The game's label file as base64, or nothing when it has none. A PICO-8
/// cart that is a picture and has no label file: that picture as a label,
/// as the console shows it.
#[tauri::command]
async fn read_label(path: String, game: GameRef) -> Result<Option<String>, String> {
    let files = label_files(&path, &game)?;
    off_the_window(move || {
        let data = files.iter().find_map(|p| std::fs::read(p).ok().filter(|d| label::valid_bytes(d)));
        let data = data.or_else(|| own_picture(&path, &game.folder, &game.rel));
        data.map(|d| base64::engine::general_purpose::STANDARD.encode(d))
    })
    .await
}

/// The picture a game file is of itself (a PICO-8 cart, name.p8.png), as a
/// label file's bytes. None: it is no such file, or can't be read.
fn own_picture(path: &str, folder: &str, rel: &str) -> Option<Vec<u8>> {
    let sys = systems::by_folder(folder).filter(|s| s.face == systems::Face::Own)?;
    if !inside(rel) || !scan::p8_png(scan::last_part(rel)) {
        return None;
    }
    let file = Path::new(path).join("roms").join(folder).join(rel);
    // a cart is some tens of kilobytes
    if !file.is_file() || std::fs::metadata(&file).ok()?.len() > 4 << 20 {
        return None;
    }
    let (w, h, px) = label::convert(&std::fs::read(&file).ok()?, sys.aspect(), label::Fit::Crop).ok()?;
    Some(label::encode(w, h, &px))
}

#[tauri::command]
async fn remove_label(path: String, game: GameRef) -> Result<(), String> {
    let files = label_files(&path, &game)?;
    off_the_window(move || {
        files.iter().try_for_each(|p| match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("The sticker could not be removed: {e}")),
            _ => Ok(()),
        })
    })
    .await?
}

/// the picture files a sticker can be made from
const PICTURE_EXT: &[&str] = &["png", "jpg", "jpeg", "jfif", "jpe", "pjpeg", "webp", "gif", "bmp"];

/// The picture file `src` as the sticker `dest` of a game of `sys`
/// ([fit::own_sticker]): the label file's bytes.
fn make_custom_label(dest: &Path, sys: &systems::System, src: &Path) -> Result<Vec<u8>, String> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !PICTURE_EXT.contains(&ext.as_str()) {
        return Err("That is not a picture: use a PNG, JPEG, WebP, GIF or BMP file".into());
    }
    let size = std::fs::metadata(src).map_err(|e| format!("The picture could not be read: {e}"))?.len();
    if size > 64 << 20 {
        return Err("The picture is too big (more than 64 MB)".into());
    }
    let bytes = std::fs::read(src).map_err(|e| format!("The picture could not be read: {e}"))?;
    let data = fit::own_sticker(&bytes, sys).map_err(|_| "That file is not a picture the app can read".to_string())?;
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("The sticker could not be written: {e}"))?;
    }
    gamelist::write_atomic(dest, &data).map_err(|e| format!("The sticker could not be written: {e}"))?;
    Ok(data)
}

/// The user's own picture (a file they chose or dropped) as the game's
/// sticker; the new label file as base64.
#[tauri::command]
async fn set_custom_label(path: String, game: GameRef, image: String) -> Result<String, String> {
    let files = label_files(&path, &game)?;
    let sys = systems::by_folder(&game.folder).ok_or("unknown system")?;
    off_the_window(move || {
        let data = make_custom_label(&files[0], sys, Path::new(&image))?;
        // the only one it has now
        files[1..].iter().for_each(|old| drop(std::fs::remove_file(old)));
        Ok(base64::engine::general_purpose::STANDARD.encode(data))
    })
    .await?
}

#[tauri::command]
async fn start_scrape(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    path: String,
    request: scrape::ScrapeRequest,
) -> Result<(), String> {
    let root = off_the_window(move || card::root_of(Path::new(&path)))
        .await?
        .ok_or("The card is not there any more")?;
    let settings = state.settings();
    // ScreenScraper when it is on, or for a match that was picked from it, and
    // when this build has its developer key; the free sources work without
    // one
    let ss_on = settings.sources.iter().any(|s| s == "ss");
    let use_ss = ss_on || request.game_id.is_some();
    let free_on = settings.sources.iter().any(|s| s != "ss");
    let mut client = if use_ss && ss::DevKey::from_build().is_some() { Some(state.client(None)?) } else { None };
    if client.is_none() && (!free_on || request.details_only) {
        return Err(if use_ss {
            no_dev_key()
        } else if request.details_only {
            "Names and details come from ScreenScraper. Turn it on in Settings > Picture sources.".into()
        } else {
            scrape::ALL_OFF.into()
        });
    }
    let mut job = state.job.lock().unwrap();
    if job.as_ref().is_some_and(|j| !j.over.load(Ordering::SeqCst)) {
        return Err("A scrape is running already".into());
    }
    let this = Job::default();
    if let Some(c) = &mut client {
        c.stop_with(this.cancel.clone());
    }
    *job = Some(this.clone());
    let cache = state.cache_dir.clone();
    tauri::async_runtime::spawn(async move {
        let run = scrape::run(app.clone(), root, cache, settings, client, request, this.cancel.clone());
        // (a mistake in it must not leave the window waiting for its end)
        if tauri::async_runtime::spawn(run).await.is_err() {
            scrape::broke_off(&app);
        }
        this.over.store(true, Ordering::SeqCst);
    });
    Ok(())
}

#[tauri::command]
fn cancel_scrape(state: State<'_, AppState>) {
    if let Some(j) = state.running() {
        j.cancel.store(true, Ordering::SeqCst);
    }
}

/// Closing the window while a scrape runs: it is stopped, and what it found is
/// written first. That takes a moment.
fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else { return };
    let Some(job) = window.state::<AppState>().running() else { return };
    api.prevent_close();
    job.cancel.store(true, Ordering::SeqCst);
    let _ = window.emit("app-closing", ());
    let window = window.clone();
    tauri::async_runtime::spawn(async move {
        let end = Instant::now() + CLOSE_WAIT;
        while !job.over.load(Ordering::SeqCst) && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = window.destroy();
    });
}

/// The app is ended some other way: the same, for a shorter time.
fn on_exit(app: &tauri::AppHandle) {
    let Some(job) = app.state::<AppState>().running() else { return };
    job.cancel.store(true, Ordering::SeqCst);
    let end = Instant::now() + EXIT_WAIT;
    while !job.over.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchHit {
    id: String,
    name: String,
    year: Option<String>,
    system: String,
    /// ScreenScraper's number for that system, for the scrape
    system_id: u32,
}

/// The name search, for picking the right game by hand.
#[tauri::command]
async fn search_games(state: State<'_, AppState>, folder: String, text: String) -> Result<Vec<SearchHit>, String> {
    let sys = systems::by_folder(&folder).ok_or("unknown system")?;
    if ss::DevKey::from_build().is_none() {
        return Err("The search uses ScreenScraper, and this build of X7 Game Scraper has no developer key for it. Use a release build from GitHub.".into());
    }
    if sys.ss_ids.is_empty() {
        return Err(format!("ScreenScraper does not have {}", sys.name));
    }
    let client = state.client(None)?;
    let order = regions::order(&[], &state.settings().region);
    let (mut hits, mut failed) = (Vec::<SearchHit>::new(), None);
    for &id in sys.ss_ids {
        match client.search(id, text.trim()).await {
            Ok(list) => {
                for j in &list {
                    let id = ss::game_id(j);
                    if !hits.iter().any(|h| h.id == id) {
                        hits.push(SearchHit {
                            id,
                            name: ss::game_name(j, &order).unwrap_or_default(),
                            year: ss::game_year(j),
                            system: ss::text(&j["systeme"]),
                            system_id: ss::game_system_id(j),
                        });
                    }
                }
            }
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    match failed {
        Some(e) if hits.is_empty() => Err(e.to_string()),
        _ => Ok(hits),
    }
}

#[tauri::command]
fn open_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !(url.starts_with("https://www.screenscraper.fr") || url.starts_with("https://github.com/X7-Game/")) {
        return Err("not an address this app opens".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// The window as large as the chosen interface size needs (`percent` of
/// 640x480), as far as the screen goes; it is made for the usual one.
fn open_larger(app: &tauri::App, percent: u32) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window("main") else { return Ok(()) };
    let Some(screen) = window.current_monitor()? else { return Ok(()) };
    // in the screen's pixels: the room without the taskbar and the frame
    let (inner, outer, area) = (window.inner_size()?, window.outer_size()?, screen.work_area().size);
    let room = |all: u32, outer: u32, inner: u32| f64::from((all + inner).saturating_sub(outer));
    let (width, height) = (room(area.width, outer.width, inner.width), room(area.height, outer.height, inner.height));
    let scale = (f64::from(percent) / 100.0 * window.scale_factor()?).min(width / 640.0).min(height / 480.0);
    let size = PhysicalSize::new(inner.width.max((640.0 * scale).ceil() as u32), inner.height.max((480.0 * scale).ceil() as u32));
    if size != inner {
        window.set_size(size)?;
        window.center()?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let settings_path = dir.join("settings.json");
            let settings = Settings::load(&settings_path);
            let _ = open_larger(app, settings.ui_scale);
            let cache_dir = app.path().app_cache_dir().unwrap_or_else(|_| dir.join("cache"));
            app.manage(AppState {
                settings: Mutex::new(settings),
                settings_path,
                unsaved: AtomicBool::new(false),
                cache_dir,
                job: Mutex::new(None),
            });
            Ok(())
        })
        .on_window_event(on_window_event)
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_settings,
            set_settings,
            account,
            sign_in,
            keep_account,
            sign_out,
            list_cards,
            open_card,
            list_games,
            read_label,
            remove_label,
            set_custom_label,
            start_scrape,
            cancel_scrape,
            search_games,
            forget_match,
            open_roms,
            open_url,
        ])
        .build(tauri::generate_context!())
        .expect("error while running X7 Game Scraper")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                on_exit(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_stay_in_the_folder() {
        for key in ["a.nes", "Sport/A (USA).sfc", "a..b", "...", "Dr. Mario", "é/作.zip"] {
            assert!(inside(key), "{key}");
            assert!(label_file("E:/", "nes", key).is_ok());
        }
        for key in ["", "..", "../a", "a/../b", "a/..", "/a", "a//b", "a/", ".", "a\\b", "a\0"] {
            assert!(!inside(key), "{key:?}");
            assert!(label_file("E:/", "nes", key).is_err());
        }
        assert_eq!(inside("C:x"), !cfg!(windows));
        assert!(label_file("E:/", "../nes", "a").is_err());
    }

    #[test]
    fn own_picture_sticker() {
        let dir = std::env::temp_dir().join(format!("x7own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("cover.PNG");
        image::RgbImage::from_pixel(300, 200, image::Rgb([255, 0, 0])).save_with_format(&png, image::ImageFormat::Png).unwrap();
        let snes = systems::by_folder("snes").unwrap();
        let dest = dir.join("roms/snes/media/x7/Game (USA).sfc.x7l");
        let data = make_custom_label(&dest, snes, &png).unwrap();
        assert!(label::valid_bytes(&data));
        assert!(label::valid_file(&dest));
        // not a picture by name, or by content
        assert!(make_custom_label(&dest, snes, &dir.join("game.sfc")).is_err());
        let fake = dir.join("fake.jpg");
        std::fs::write(&fake, b"not a jpeg at all").unwrap();
        assert!(make_custom_label(&dest, snes, &fake).is_err());
        // the good sticker is still there
        assert!(label::valid_file(&dest));
        let _ = std::fs::remove_dir_all(&dir);
    }
}