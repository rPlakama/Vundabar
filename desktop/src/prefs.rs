//! Persisted desktop preference structs shared between the headless core daemon
//! (`store.rs`, `player.rs`, `protocol.rs`) and the GPUI UI (`--features gpuui`).
//!
//! Keeping these types outside `src/ui/` keeps the headless core free of any
//! Wayland/X11/GPUI dependencies while providing a single source of truth (`/inherit`).

use serde::{Deserialize, Serialize};

/// Surface polarity (including OS `Auto` detection via `gsettings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeModePref {
    Auto,
    #[default]
    Dark,
    Amoled,
    Light,
}

impl ThemeModePref {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Dark, Self::Amoled, Self::Light];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Amoled => "amoled",
            Self::Light => "light",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Dark => "Dark",
            Self::Amoled => "AMOLED",
            Self::Light => "Light",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Self::Auto,
            "amoled" => Self::Amoled,
            "light" => Self::Light,
            _ => Self::Dark,
        }
    }
}

/// Device-local `mpv` options persisted in `desktop_prefs.mpv_prefs_json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MpvPrefs {
    pub hwdec: bool,
    pub default_speed: f64,
    pub default_volume: f64,
    pub subtitle_scale: f64,
}

impl Default for MpvPrefs {
    fn default() -> Self {
        Self {
            hwdec: true,
            default_speed: 1.0,
            default_volume: 100.0,
            subtitle_scale: 1.0,
        }
    }
}

impl MpvPrefs {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            hwdec: self.hwdec,
            default_speed: self.default_speed.clamp(0.5, 3.0),
            default_volume: self.default_volume.clamp(0.0, 150.0),
            subtitle_scale: self.subtitle_scale.clamp(0.5, 2.5),
        }
    }
}

/// Default cache limit for purgeable `CoverCache` tier (512 MiB).
pub const DEFAULT_CACHE_LIMIT_BYTES: i64 = 512 * 1024 * 1024;

/// Top-level persisted desktop preferences stored in SQLite WAL (`desktop_prefs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPrefs {
    pub theme_mode: ThemeModePref,
    pub locale: String,
    pub novel_prefs_json: String,
    pub manga_prefs_json: String,
    pub mpv_prefs: MpvPrefs,
    pub cache_limit_bytes: i64,
    pub last_route_json: Option<String>,
    pub window_state_json: Option<String>,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            theme_mode: ThemeModePref::Dark,
            locale: "en".to_owned(),
            novel_prefs_json: "{}".to_owned(),
            manga_prefs_json: "{}".to_owned(),
            mpv_prefs: MpvPrefs::default(),
            cache_limit_bytes: DEFAULT_CACHE_LIMIT_BYTES,
            last_route_json: None,
            window_state_json: None,
        }
    }
}
