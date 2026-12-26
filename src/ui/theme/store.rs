//! What is saved about themes, next to `config.toml`: `theme.json` (the values on top of the
//! appearance settings), its last good copy, and `theme-settings.json` (library, projects, rules).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::document::ThemeDocument;
use super::resolve::{Quality, Rules};
use super::tokens::Color;
use crate::config::{AppearanceSettings, MuConfig};
use crate::storage::{atomic_write, backup_corrupt};

/// Set by `mu --safe-theme`: this start shows the standard look and changes nothing saved.
static SAFE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn start_safe() {
    SAFE.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_safe_start() -> bool {
    SAFE.load(std::sync::atomic::Ordering::Relaxed)
}

fn at(name: &str) -> PathBuf {
    MuConfig::config_dir().join(name)
}

pub fn theme_path() -> PathBuf {
    at("theme.json")
}

pub fn settings_path() -> PathBuf {
    at("theme-settings.json")
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeSettings {
    /// Off: mu draws exactly as without themes, and keeps them.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "yes")]
    pub readable: bool,
    pub quality: Quality,
    /// The library theme the current look came from.
    pub current: Option<String>,
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
    /// Project folder and the theme it shows. Kept here, never in the project.
    pub projects: BTreeMap<String, String>,
    pub swatches: Vec<Color>,
    pub colors: Vec<Color>,
    /// `config.toml` was copied before the first theme was saved.
    pub backed_up: bool,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            readable: true,
            quality: Quality::Full,
            current: None,
            favorites: vec![],
            recent: vec![],
            projects: BTreeMap::new(),
            swatches: vec![],
            colors: vec![],
            backed_up: false,
        }
    }
}

impl ThemeSettings {
    pub fn load() -> Self {
        let path = settings_path();
        match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|_| {
                backup_corrupt(&path);
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        atomic_write(&settings_path(), serde_json::to_string_pretty(self)?)
    }

    pub fn rules(&self) -> Rules {
        Rules { readable: self.readable, quality: self.quality }
    }

    pub fn used(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.into());
        self.recent.truncate(8);
    }

    pub fn note_color(&mut self, c: Color) {
        self.colors.retain(|o| *o != c);
        self.colors.insert(0, c);
        self.colors.truncate(12);
    }
}

/// The saved theme and, if it could not be used, why.
pub fn load(look: &AppearanceSettings) -> (ThemeDocument, Option<String>) {
    let plain = || ThemeDocument::of(look);
    let path = theme_path();
    let read = |p: &PathBuf| std::fs::read_to_string(p).ok().and_then(|t| ThemeDocument::read(&t).ok()).map(|(d, _)| d);
    // The appearance settings are the truth for what they hold: an older mu may have changed them.
    let with_settings = |d: ThemeDocument| ThemeDocument { foundation: super::document::Foundation::of(look), ..d };
    if !path.exists() {
        return (plain(), None);
    }
    if let Some(doc) = read(&path) {
        return (with_settings(doc), None);
    }
    let newer = std::fs::read_to_string(&path).ok().and_then(|t| ThemeDocument::read(&t).err()).is_some_and(|e| e.contains("newer mu"));
    let why = if newer { "Your theme was saved by a newer mu" } else { "Your theme file was damaged" };
    backup_corrupt(&path);
    match read(&at("theme.last-good.json")) {
        Some(doc) => (with_settings(doc), Some(format!("{why}, so mu went back to the last good one. A copy of the file was kept."))),
        None => (plain(), Some(format!("{why}, so mu shows its standard look. A copy of the file was kept."))),
    }
}

/// Saves the theme; the one before stays as the last good one.
pub fn save(doc: &ThemeDocument) -> anyhow::Result<()> {
    let path = theme_path();
    let json = doc.to_json();
    // Never put something on disk that could not be read again.
    ThemeDocument::read(&json).map_err(anyhow::Error::msg)?;
    if let Ok(old) = std::fs::read_to_string(&path)
        && ThemeDocument::read(&old).is_ok()
    {
        atomic_write(&at("theme.last-good.json"), old)?;
    }
    atomic_write(&path, json)
}

/// A copy of the settings as they were before the first theme, once.
pub fn back_up_settings(settings: &mut ThemeSettings) {
    if settings.backed_up {
        return;
    }
    let from = MuConfig::config_path();
    let to = at("config.before-themes.toml");
    settings.backed_up = to.exists() || !from.exists() || std::fs::copy(from, to).is_ok();
}

// ---- a theme that keeps mu from starting

fn marker() -> PathBuf {
    at("theme.starting")
}

/// Whether the last start with a theme did not get as far as a drawn window. Marks this start.
pub fn begin_start(has_theme: bool) -> bool {
    let failed = marker().exists();
    if has_theme && !failed {
        let _ = std::fs::write(marker(), b"");
    } else {
        // Shown without the theme now; the next start tries it again.
        let _ = std::fs::remove_file(marker());
    }
    failed && has_theme
}

/// The window has been drawn for a while, or mu is closing properly.
pub fn end_start() {
    let _ = std::fs::remove_file(marker());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_files_and_missing_fields_read_well() {
        let s: ThemeSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, ThemeSettings::default());
        assert!(s.enabled && s.readable);
    }

    #[test]
    fn recent_choices_stay_short_and_single() {
        let mut s = ThemeSettings::default();
        (0..20).for_each(|i| s.used(&i.to_string()));
        s.used("15");
        assert_eq!((s.recent.len(), s.recent[0].as_str()), (8, "15"));
        (0..20).for_each(|i| s.note_color(Color(i)));
        assert_eq!(s.colors.len(), 12);
    }
}
