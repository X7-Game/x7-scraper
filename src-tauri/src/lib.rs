// SPDX-License-Identifier: GPL-3.0-or-later
//! X7 Game Scraper: the commands the window calls.

mod card;
mod fit;
mod freeart;
mod gamelist;
mod hash;
mod label;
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

use base64::Engine;
use serde::Serialize;
use tauri::{Manager, State};

use settings::{Settings, SettingsPatch, SettingsView};

struct AppState {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    /// the free sources' downloads and indexes
    cache_dir: PathBuf,
    job: Mutex<Option<Arc<AtomicBool>>>,
}

impl AppState {
    fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    fn save(&self, s: &Settings) -> Result<(), String> {
        s.save(&self.settings_path)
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
    systems: Vec<SystemInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemInfo {
    folder: String,
    name: String,
    model: String,
    aspect: f64,
}

#[tauri::command]
fn app_info(app: tauri::AppHandle) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        has_dev_key: ss::DevKey::from_build().is_some(),
        regions: regions::REGIONS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        languages: regions::LANGUAGES.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        sources: freeart::SOURCES.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        systems: systems::SYSTEMS
            .iter()
            .map(|s| SystemInfo {
                folder: s.folder.into(),
                name: s.name.into(),
                model: s.model.into(),
                aspect: s.aspect(),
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
    let mut s = state.settings.lock().unwrap();
    s.apply(patch);
    state.save(&s)?;
    Ok(s.view())
}

#[tauri::command]
async fn account(state: State<'_, AppState>) -> Result<ss::UserInfo, String> {
    let client = state.client(None)?;
    if !client.signed_in() {
        return Err("Not signed in".into());
    }
    client.user_info().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn sign_in(state: State<'_, AppState>, user: String, password: String) -> Result<ss::UserInfo, String> {
    let user = user.trim().to_string();
    if user.is_empty() || password.is_empty() {
        return Err("Type your ScreenScraper user name and password".into());
    }
    let client = state.client(Some((user.clone(), password.clone())))?;
    let info = client.user_info().await.map_err(|e| e.to_string())?;
    if info.id.trim().is_empty() {
        return Err("ScreenScraper did not accept the user name and password".into());
    }
    let mut s = state.settings.lock().unwrap();
    s.ss_user = user;
    s.ss_password = password;
    state.save(&s)?;
    Ok(info)
}

#[tauri::command]
fn sign_out(state: State<'_, AppState>) -> Result<SettingsView, String> {
    let mut s = state.settings.lock().unwrap();
    s.ss_user.clear();
    s.ss_password.clear();
    state.save(&s)?;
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
}

/// Open a card (or a folder the user picked): its systems with games.
#[tauri::command]
async fn open_card(state: State<'_, AppState>, path: String) -> Result<CardView, String> {
    let (root, c, systems) = off_the_window(move || {
        let root = card::root_of(Path::new(&path)).or_else(|| {
            // a fresh X7DATA without roms/ yet is still the card
            card::detect()
                .into_iter()
                .find(|c| Path::new(&c.path) == Path::new(&path))
                .map(|c| PathBuf::from(c.path))
        })?;
        Some((root.clone(), card::describe(&root), card::systems(&root)))
    })
    .await?
    .ok_or_else(|| "That folder is not an X7 Game card: it has no roms folder".to_string())?;
    {
        let mut s = state.settings.lock().unwrap();
        s.last_card = Some(root.to_string_lossy().into_owned());
        let _ = state.save(&s);
    }
    Ok(CardView { card: c, systems })
}

#[tauri::command]
async fn list_games(path: String, folder: String) -> Result<Vec<scan::Game>, String> {
    if systems::by_folder(&folder).is_none() {
        return Err("unknown system".into());
    }
    let dir = Path::new(&path).join("roms").join(&folder);
    off_the_window(move || scan::scan(&dir)).await
}

fn label_file(path: &str, folder: &str, key: &str) -> Result<PathBuf, String> {
    if systems::by_folder(folder).is_none() || key.contains(['/', '\\']) || key == ".." {
        return Err("bad game".into());
    }
    Ok(scan::label_path(&Path::new(path).join("roms").join(folder), key))
}

/// The game's label file as base64, or nothing when it has none. A PICO-8
/// cart that is a picture and has no label file: that picture as a label,
/// as the console shows it.
#[tauri::command]
async fn read_label(path: String, folder: String, key: String) -> Result<Option<String>, String> {
    let p = label_file(&path, &folder, &key)?;
    off_the_window(move || {
        let data = std::fs::read(&p).ok().filter(|d| label::valid_bytes(d));
        let data = data.or_else(|| own_picture(&path, &folder, &key));
        data.map(|d| base64::engine::general_purpose::STANDARD.encode(d))
    })
    .await
}

/// The picture a game file is of itself (a PICO-8 cart, name.p8.png), as a
/// label file's bytes. None: it is no such file, or can't be read.
fn own_picture(path: &str, folder: &str, key: &str) -> Option<Vec<u8>> {
    let sys = systems::by_folder(folder).filter(|s| s.face == systems::Face::Own)?;
    if !scan::p8_png(key) {
        return None;
    }
    let file = Path::new(path).join("roms").join(folder).join(key);
    // a cart is some tens of kilobytes
    if !file.is_file() || std::fs::metadata(&file).ok()?.len() > 4 << 20 {
        return None;
    }
    let (w, h, px) = label::convert(&std::fs::read(&file).ok()?, sys.aspect(), label::Fit::Crop).ok()?;
    Some(label::encode(w, h, &px))
}

#[tauri::command]
async fn remove_label(path: String, folder: String, key: String) -> Result<(), String> {
    let p = label_file(&path, &folder, &key)?;
    match off_the_window(move || std::fs::remove_file(&p)).await? {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("The sticker could not be removed: {e}")),
    }
}

/// the picture files a sticker can be made from
const PICTURE_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];

/// The picture file `src` as the sticker `dest` of a game of `sys`, made
/// like a scraped one: the label file's bytes.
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
    let fit = if sys.screen() { label::Fit::Screen } else { label::Fit::Crop };
    let (w, h, px) =
        label::convert(&bytes, sys.aspect(), fit).map_err(|_| "That file is not a picture the app can read".to_string())?;
    let data = label::encode(w, h, &px);
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("The sticker could not be written: {e}"))?;
    }
    gamelist::write_atomic(dest, &data).map_err(|e| format!("The sticker could not be written: {e}"))?;
    Ok(data)
}

/// The user's own picture (a file they chose or dropped) as the game's
/// sticker; the new label file as base64.
#[tauri::command]
async fn set_custom_label(path: String, folder: String, key: String, image: String) -> Result<String, String> {
    let dest = label_file(&path, &folder, &key)?;
    let sys = systems::by_folder(&folder).ok_or("unknown system")?;
    off_the_window(move || make_custom_label(&dest, sys, Path::new(&image)))
        .await?
        .map(|d| base64::engine::general_purpose::STANDARD.encode(d))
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
    let mut job = state.job.lock().unwrap();
    if job.as_ref().is_some_and(|c| !c.load(Ordering::SeqCst)) {
        return Err("A scrape is running already".into());
    }
    let settings = state.settings();
    // ScreenScraper when it is on and this build has its developer key;
    // the free sources work without one
    let use_ss = settings.sources.iter().any(|s| s == "ss");
    let free_on = settings.sources.iter().any(|s| s != "ss");
    let mut client = if use_ss && ss::DevKey::from_build().is_some() { Some(state.client(None)?) } else { None };
    if client.is_none() && !free_on {
        return Err(if use_ss {
            no_dev_key()
        } else {
            "Every picture source is off. Turn one on in Settings > Picture sources.".into()
        });
    }
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(c) = &mut client {
        c.stop_with(cancel.clone());
    }
    *job = Some(cancel.clone());
    let cache = state.cache_dir.clone();
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        scrape::run(app2.clone(), root, cache, settings, client, request, cancel.clone()).await;
        // the job is over: a new one may start
        cancel.store(true, Ordering::SeqCst);
    });
    Ok(())
}

#[tauri::command]
fn cancel_scrape(state: State<'_, AppState>) {
    if let Some(c) = state.job.lock().unwrap().as_ref() {
        c.store(true, Ordering::SeqCst);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchHit {
    id: String,
    name: String,
    year: Option<String>,
    system: String,
}

/// The name search, for picking the right game by hand.
#[tauri::command]
async fn search_games(state: State<'_, AppState>, folder: String, text: String) -> Result<Vec<SearchHit>, String> {
    let sys = systems::by_folder(&folder).ok_or("unknown system")?;
    let client = state.client(None)?;
    let s = state.settings();
    let order = regions::order(&[], &s.region);
    let Some(&id) = sys.ss_ids.first() else {
        return Err(format!("ScreenScraper does not have {}", sys.name));
    };
    let list = client.search(id, text.trim()).await.map_err(|e| e.to_string())?;
    Ok(list
        .iter()
        .map(|j| SearchHit {
            id: ss::game_id(j),
            name: ss::game_name(j, &order).unwrap_or_default(),
            year: ss::game_year(j),
            system: ss::text(&j["systeme"]),
        })
        .collect())
}

#[tauri::command]
fn open_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !(url.starts_with("https://www.screenscraper.fr") || url.starts_with("https://github.com/X7-Game/")) {
        return Err("not an address this app opens".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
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
            let cache_dir = app.path().app_cache_dir().unwrap_or_else(|_| dir.join("cache"));
            app.manage(AppState {
                settings: Mutex::new(settings),
                settings_path,
                cache_dir,
                job: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_settings,
            set_settings,
            account,
            sign_in,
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
            open_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running X7 Game Scraper");
}

#[cfg(test)]
mod tests {
    use super::*;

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