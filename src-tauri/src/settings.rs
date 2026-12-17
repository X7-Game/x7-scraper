// SPDX-License-Identifier: GPL-3.0-or-later
//! The app's settings, kept as JSON in the app's configuration folder
//! (Windows: %APPDATA%\game.x7.scraper, macOS: ~/Library/Application
//! Support/game.x7.scraper, Linux: ~/.config/game.x7.scraper).
//!
//! The ScreenScraper password is stored there too, readable by the user's
//! account only on macOS and Linux (as other scrapers keep it); it is never
//! sent to the window.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub ss_user: String,
    pub ss_password: String,
    /// the preferred ScreenScraper region ("us", "eu", "jp", ...)
    pub region: String,
    /// the language of descriptions and genres ("en", "fr", ...)
    pub language: String,
    /// "label-box" (label, else box front), "label", "box-label"
    pub sticker: String,
    /// replace names already in gamelist.xml
    pub replace_names: bool,
    /// write the details besides the names
    pub metadata: bool,
    /// files bigger than this (MiB) are sent by name and size only
    pub hash_limit_mb: u64,
    /// 0: as many as ScreenScraper allows the account
    pub threads: u32,
    /// the interface size in percent of the frontend's 640x480; 0: fit
    /// the window
    pub ui_scale: u32,
    /// the picture sources turned on (crate::freeart::SOURCES ids)
    pub sources: Vec<String>,
    pub last_card: Option<String>,
}

/// every picture source, in the order they are tried
fn all_sources() -> Vec<String> {
    crate::freeart::SOURCES.iter().map(|(k, _)| k.to_string()).collect()
}

/// the known source ids of , each once, in the order they are tried
fn clean_sources(v: &[String]) -> Vec<String> {
    all_sources().into_iter().filter(|k| v.contains(k)).collect()
}

/// the interface sizes on offer (0: fit the window)
pub const UI_SCALES: [u32; 6] = [100, 125, 150, 175, 200, 0];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ss_user: String::new(),
            ss_password: String::new(),
            region: "us".into(),
            language: "en".into(),
            sticker: "label-box".into(),
            replace_names: false,
            metadata: true,
            hash_limit_mb: 128,
            threads: 0,
            ui_scale: 100,
            sources: all_sources(),
            last_card: None,
        }
    }
}

/// What the window sees: everything but the password.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub ss_user: String,
    pub signed_in: bool,
    pub region: String,
    pub language: String,
    pub sticker: String,
    pub replace_names: bool,
    pub metadata: bool,
    pub hash_limit_mb: u64,
    pub threads: u32,
    pub ui_scale: u32,
    pub sources: Vec<String>,
    pub last_card: Option<String>,
}

/// The changes the window may make.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub region: Option<String>,
    pub language: Option<String>,
    pub sticker: Option<String>,
    pub replace_names: Option<bool>,
    pub metadata: Option<bool>,
    pub hash_limit_mb: Option<u64>,
    pub threads: Option<u32>,
    pub ui_scale: Option<u32>,
    pub sources: Option<Vec<String>>,
}

impl Settings {
    pub fn view(&self) -> SettingsView {
        SettingsView {
            ss_user: self.ss_user.clone(),
            signed_in: !self.ss_user.is_empty() && !self.ss_password.is_empty(),
            region: self.region.clone(),
            language: self.language.clone(),
            sticker: self.sticker.clone(),
            replace_names: self.replace_names,
            metadata: self.metadata,
            hash_limit_mb: self.hash_limit_mb,
            threads: self.threads,
            ui_scale: self.ui_scale,
            sources: self.sources.clone(),
            last_card: self.last_card.clone(),
        }
    }

    pub fn apply(&mut self, p: SettingsPatch) {
        if let Some(v) = p.region {
            self.region = v;
        }
        if let Some(v) = p.language {
            self.language = v;
        }
        if let Some(v) = p.sticker {
            if ["label-box", "label", "box-label"].contains(&v.as_str()) {
                self.sticker = v;
            }
        }
        if let Some(v) = p.replace_names {
            self.replace_names = v;
        }
        if let Some(v) = p.metadata {
            self.metadata = v;
        }
        if let Some(v) = p.hash_limit_mb {
            self.hash_limit_mb = v.clamp(16, 4096);
        }
        if let Some(v) = p.threads {
            self.threads = v.min(16);
        }
        if let Some(v) = p.ui_scale {
            if UI_SCALES.contains(&v) {
                self.ui_scale = v;
            }
        }
        if let Some(v) = p.sources {
            self.sources = clean_sources(&v);
        }
    }

    pub fn load(path: &Path) -> Settings {
        let mut s: Settings = fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.sources = clean_sources(&s.sources);
        s
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let tmp: PathBuf = path.with_extension("json.tmp");
        fs::write(&tmp, data).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}
