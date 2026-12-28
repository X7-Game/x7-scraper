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
    /// copy the games' cheat files from libretro-database into cheats/
    pub cheats: bool,
    /// files bigger than this (MiB) are sent by name and size only
    pub hash_limit_mb: u64,
    /// 0: as many as ScreenScraper allows the account
    pub threads: u32,
    /// the interface size in percent of the frontend's 640x480; 0: fit
    /// the window
    pub ui_scale: u32,
    /// the picture sources turned on (crate::freeart::SOURCES ids)
    pub sources: Vec<String>,
    /// which buttons a gamepad's are: "auto", "console" (A is on the right,
    /// as on the R36SX), "xbox" (A is at the bottom)
    pub gamepad: String,
    pub last_card: Option<String>,
    /// the last card was a drive labelled X7DATA, not a folder of the computer
    pub last_card_x7: bool,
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
            cheats: true,
            hash_limit_mb: 128,
            threads: 0,
            ui_scale: 100,
            sources: all_sources(),
            gamepad: "auto".into(),
            last_card: None,
            last_card_x7: false,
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
    pub cheats: bool,
    pub hash_limit_mb: u64,
    pub threads: u32,
    pub ui_scale: u32,
    pub sources: Vec<String>,
    pub gamepad: String,
    pub last_card: Option<String>,
    pub last_card_x7: bool,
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
    pub cheats: Option<bool>,
    pub hash_limit_mb: Option<u64>,
    pub threads: Option<u32>,
    pub ui_scale: Option<u32>,
    pub sources: Option<Vec<String>>,
    pub gamepad: Option<String>,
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
            cheats: self.cheats,
            hash_limit_mb: self.hash_limit_mb,
            threads: self.threads,
            ui_scale: self.ui_scale,
            sources: self.sources.clone(),
            gamepad: self.gamepad.clone(),
            last_card: self.last_card.clone(),
            last_card_x7: self.last_card_x7,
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
        if let Some(v) = p.cheats {
            self.cheats = v;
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
        if let Some(v) = p.gamepad {
            if ["auto", "console", "xbox"].contains(&v.as_str()) {
                self.gamepad = v;
            }
        }
    }

    pub fn load(path: &Path) -> Settings {
        Settings::read(path).unwrap_or_default()
    }

    /// The settings in the file; none when there is none, or it is damaged.
    pub fn read(path: &Path) -> Option<Settings> {
        let file: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        // before 0.6 it was not kept whether that was a card: a whole drive
        // was one, a folder was not
        let before = file.get("lastCardX7").is_none();
        let mut s: Settings = serde_json::from_value(file).ok()?;
        s.sources = clean_sources(&s.sources);
        if before {
            s.last_card_x7 = s.last_card.as_deref().map(Path::new).is_some_and(|p| {
                p.has_root() && (p.parent().is_none() || p.file_name().is_some_and(|n| n == crate::card::DATA_LABEL))
            });
        }
        Some(s)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_an_older_version() {
        let path = std::env::temp_dir().join(format!("x7settings-{}.json", std::process::id()));
        let read = |json: &str| {
            fs::write(&path, json).unwrap();
            Settings::read(&path)
        };
        let s = read(r#"{"region":"eu","sources":["ss","gone","launchbox","ss"],"other":[1]}"#).unwrap();
        assert_eq!((s.region.as_str(), s.language.as_str(), s.last_card_x7), ("eu", "en", false));
        assert_eq!(s.sources, ["launchbox", "ss"]);
        // whether its last card was one
        let card = if cfg!(windows) { r#"{"lastCard":"E:\\"}"# } else { r#"{"lastCard":"/run/media/a/X7DATA"}"# };
        let folder = if cfg!(windows) { r#"{"lastCard":"C:\\Games\\card"}"# } else { r#"{"lastCard":"/home/a/card"}"# };
        assert!(read(card).unwrap().last_card_x7);
        assert!(!read(folder).unwrap().last_card_x7);
        assert!(!read(r#"{"lastCard":null}"#).unwrap().last_card_x7);
        assert!(!read(&card.replace('}', ",\"lastCardX7\":false}")).unwrap().last_card_x7);
        // damaged
        assert!(read("{\"region\":\"e").is_none());
        fs::remove_file(&path).unwrap();
        assert!(Settings::read(&path).is_none());
        assert_eq!(Settings::load(&path).region, "us");
        // written, and read again
        let mut s = Settings { ss_user: "a".into(), last_card_x7: true, ..Default::default() };
        assert!(s.cheats);
        s.apply(serde_json::from_str(r#"{"threads":99,"uiScale":3,"gamepad":"xbox","sticker":"x","cheats":false}"#).unwrap());
        s.save(&path).unwrap();
        let t = Settings::read(&path).unwrap();
        assert_eq!((t.ss_user.as_str(), t.last_card_x7, t.threads, t.ui_scale), ("a", true, 16, 100));
        assert_eq!((t.gamepad.as_str(), t.sticker.as_str()), ("xbox", "label-box"));
        assert!(!t.cheats);
        fs::remove_file(&path).unwrap();
    }
}
