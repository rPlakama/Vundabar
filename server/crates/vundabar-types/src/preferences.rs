//! Synchronized per-account user preferences DTOs (`GET|PATCH /api/v1/account/preferences`).
//!
//! Pure-Rust and `wasm32`-safe (depends only on `serde` / `serde_json`).

use serde::{Deserialize, Deserializer, Serialize};

use crate::watch::{PlaybackPreferencesDto, SubtitleMode};

/// Current wire/storage schema version for [`UserPreferencesDto`].
pub const PREFERENCES_SCHEMA_VERSION: u32 = 1;

/// Maximum accepted request body size (bytes) for `PATCH /api/v1/account/preferences`.
pub const PREFERENCES_MAX_BODY_BYTES: usize = 8 * 1024;

fn default_schema_version() -> u32 {
    PREFERENCES_SCHEMA_VERSION
}

fn default_true() -> bool {
    true
}

/// Deserialize a nullable patch field while distinguishing omitted (`None`),
/// explicit `null` (`Some(None)`), and a concrete value (`Some(Some(T))`).
///
/// Must be paired with `#[serde(default)]` so omitted fields evaluate to `None`
/// rather than failing as missing.
fn deserialize_nullable_patch<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Application color scheme mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Dark,
    Light,
}

/// Per-account theme preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePreferencesDto {
    #[serde(default)]
    pub mode: ThemeMode,
    #[serde(default)]
    pub amoled_dark: bool,
    /// Optional user accent color override in strict lowercase `#rrggbb` format.
    #[serde(default)]
    pub accent_hex: Option<String>,
    #[serde(default = "default_true")]
    pub dynamic_cover_palette: bool,
}

impl Default for ThemePreferencesDto {
    fn default() -> Self {
        Self {
            mode: ThemeMode::Auto,
            amoled_dark: false,
            accent_hex: None,
            dynamic_cover_palette: true,
        }
    }
}

/// Partial update for [`ThemePreferencesDto`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePreferencesPatchDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ThemeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amoled_dark: Option<bool>,
    /// Omitted = keep current; `null` = clear; `"#rrggbb"` = set.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nullable_patch"
    )]
    pub accent_hex: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_cover_palette: Option<bool>,
}

/// Subtitle presentation preset mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleStyleMode {
    #[default]
    System,
    Custom,
    Large,
    Contrast,
}

/// Subtitle text size preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleTextSize {
    Smaller,
    Small,
    #[default]
    Normal,
    Large,
    ExtraLarge,
}

/// Subtitle font family preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFontFamily {
    #[default]
    Default,
    Serif,
    Mono,
    Casual,
}

/// Subtitle text weight preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleTextWeight {
    #[default]
    Normal,
    Bold,
}

/// Subtitle foreground color preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleTextColor {
    #[default]
    White,
    Yellow,
    Cyan,
    Silver,
    Green,
}

/// Subtitle glyph edge/outline style preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleEdgeStyle {
    #[default]
    DropShadow,
    Outline,
    Raised,
    Depressed,
    None,
}

/// Subtitle backdrop box preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleBackground {
    #[default]
    None,
    Semi,
    Black,
    Gray,
}

/// Subtitle vertical placement preset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlePosition {
    #[default]
    Bottom,
    Lower,
    Top,
}

/// Per-account subtitle appearance preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleStylePreferencesDto {
    #[serde(default)]
    pub mode: SubtitleStyleMode,
    #[serde(default)]
    pub text_size: SubtitleTextSize,
    #[serde(default)]
    pub font_family: SubtitleFontFamily,
    #[serde(default)]
    pub text_weight: SubtitleTextWeight,
    #[serde(default)]
    pub text_color: SubtitleTextColor,
    #[serde(default)]
    pub edge_style: SubtitleEdgeStyle,
    #[serde(default)]
    pub background: SubtitleBackground,
    #[serde(default)]
    pub position: SubtitlePosition,
    #[serde(default)]
    pub prefer_plain_subtitles: bool,
}

/// Partial update for [`SubtitleStylePreferencesDto`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleStylePreferencesPatchDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<SubtitleStyleMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<SubtitleTextSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<SubtitleFontFamily>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_weight: Option<SubtitleTextWeight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<SubtitleTextColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_style: Option<SubtitleEdgeStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SubtitleBackground>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<SubtitlePosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefer_plain_subtitles: Option<bool>,
}

/// Partial update for [`PlaybackPreferencesDto`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackPreferencesPatchDto {
    /// Omitted = keep current; `null` = clear; tag = normalize and set.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nullable_patch"
    )]
    pub audio_language: Option<Option<String>>,
    /// Omitted = keep current; `null` = clear; tag = normalize and set.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nullable_patch"
    )]
    pub subtitle_language: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_mode: Option<SubtitleMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_play_next: Option<bool>,
}

/// Full synchronized preference snapshot for one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPreferencesDto {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub revision: u64,
    /// Last modification timestamp in Unix milliseconds (`0` for unsaved defaults).
    #[serde(default)]
    pub updated_at: i64,
    /// Preferred UI language tag (normalized lowercase BCP-47-like); `None` = system default.
    #[serde(default)]
    pub ui_language: Option<String>,
    #[serde(default)]
    pub theme: ThemePreferencesDto,
    #[serde(default)]
    pub playback: PlaybackPreferencesDto,
    #[serde(default)]
    pub subtitles: SubtitleStylePreferencesDto,
}

impl Default for UserPreferencesDto {
    fn default() -> Self {
        Self {
            schema_version: PREFERENCES_SCHEMA_VERSION,
            revision: 0,
            updated_at: 0,
            ui_language: None,
            theme: ThemePreferencesDto::default(),
            playback: PlaybackPreferencesDto::default(),
            subtitles: SubtitleStylePreferencesDto::default(),
        }
    }
}

/// Partial update body for `PATCH /api/v1/account/preferences`.
///
/// Nullable fields distinguish omitted (`None`), explicit `null` (`Some(None)`),
/// and concrete values (`Some(Some(v))`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPreferencesPatchDto {
    /// Optional optimistic concurrency guard (checked in addition to `If-Match`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<u64>,
    /// Omitted = keep current; `null` = clear; tag = normalize and set.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nullable_patch"
    )]
    pub ui_language: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemePreferencesPatchDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<PlaybackPreferencesPatchDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitleStylePreferencesPatchDto>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_contract() {
        let prefs = UserPreferencesDto::default();
        assert_eq!(prefs.schema_version, PREFERENCES_SCHEMA_VERSION);
        assert_eq!(prefs.revision, 0);
        assert_eq!(prefs.updated_at, 0);
        assert_eq!(prefs.ui_language, None);
        assert_eq!(prefs.theme.mode, ThemeMode::Auto);
        assert!(!prefs.theme.amoled_dark);
        assert_eq!(prefs.theme.accent_hex, None);
        assert!(prefs.theme.dynamic_cover_palette);
        assert_eq!(prefs.playback, PlaybackPreferencesDto::default());
        assert_eq!(prefs.subtitles.mode, SubtitleStyleMode::System);
        assert_eq!(prefs.subtitles.text_size, SubtitleTextSize::Normal);
        assert_eq!(prefs.subtitles.font_family, SubtitleFontFamily::Default);
        assert_eq!(prefs.subtitles.text_weight, SubtitleTextWeight::Normal);
        assert_eq!(prefs.subtitles.text_color, SubtitleTextColor::White);
        assert_eq!(prefs.subtitles.edge_style, SubtitleEdgeStyle::DropShadow);
        assert_eq!(prefs.subtitles.background, SubtitleBackground::None);
        assert_eq!(prefs.subtitles.position, SubtitlePosition::Bottom);
        assert!(!prefs.subtitles.prefer_plain_subtitles);
    }

    #[test]
    fn user_preferences_round_trips_and_defaults_missing_fields() {
        let prefs = UserPreferencesDto {
            schema_version: PREFERENCES_SCHEMA_VERSION,
            revision: 7,
            updated_at: 1_700_000_000_000,
            ui_language: Some("zh-cn".to_owned()),
            theme: ThemePreferencesDto {
                mode: ThemeMode::Dark,
                amoled_dark: true,
                accent_hex: Some("#6750a4".to_owned()),
                dynamic_cover_palette: false,
            },
            playback: PlaybackPreferencesDto {
                audio_language: Some("ja".to_owned()),
                subtitle_language: Some("en".to_owned()),
                subtitle_mode: SubtitleMode::Smart,
                auto_play_next: false,
            },
            subtitles: SubtitleStylePreferencesDto {
                mode: SubtitleStyleMode::Contrast,
                text_size: SubtitleTextSize::ExtraLarge,
                font_family: SubtitleFontFamily::Casual,
                text_weight: SubtitleTextWeight::Bold,
                text_color: SubtitleTextColor::Yellow,
                edge_style: SubtitleEdgeStyle::Outline,
                background: SubtitleBackground::Semi,
                position: SubtitlePosition::Lower,
                prefer_plain_subtitles: true,
            },
        };

        let encoded = serde_json::to_string(&prefs).ok();
        assert!(encoded.is_some());
        if let Some(json) = encoded {
            let decoded: Result<UserPreferencesDto, _> = serde_json::from_str(&json);
            assert_eq!(decoded.ok(), Some(prefs));
        }

        let sparse: Result<UserPreferencesDto, _> = serde_json::from_str("{}");
        assert_eq!(sparse.ok(), Some(UserPreferencesDto::default()));
    }

    #[test]
    fn nullable_patch_distinguishes_omitted_null_and_value() {
        let omitted: Result<UserPreferencesPatchDto, _> = serde_json::from_str("{}");
        assert_eq!(
            omitted.ok(),
            Some(UserPreferencesPatchDto {
                base_revision: None,
                ui_language: None,
                theme: None,
                playback: None,
                subtitles: None,
            })
        );

        let cleared: Result<UserPreferencesPatchDto, _> = serde_json::from_str(
            r##"{
                "base_revision": 3,
                "ui_language": null,
                "theme": { "accent_hex": null },
                "playback": { "audio_language": null, "subtitle_language": "en" }
            }"##,
        );
        assert_eq!(
            cleared.ok(),
            Some(UserPreferencesPatchDto {
                base_revision: Some(3),
                ui_language: Some(None),
                theme: Some(ThemePreferencesPatchDto {
                    mode: None,
                    amoled_dark: None,
                    accent_hex: Some(None),
                    dynamic_cover_palette: None,
                }),
                playback: Some(PlaybackPreferencesPatchDto {
                    audio_language: Some(None),
                    subtitle_language: Some(Some("en".to_owned())),
                    subtitle_mode: None,
                    auto_play_next: None,
                }),
                subtitles: None,
            })
        );

        let set_values: Result<UserPreferencesPatchDto, _> = serde_json::from_str(
            r##"{
                "ui_language": "ja",
                "theme": { "accent_hex": "#6750a4", "amoled_dark": true }
            }"##,
        );
        assert_eq!(
            set_values.ok(),
            Some(UserPreferencesPatchDto {
                base_revision: None,
                ui_language: Some(Some("ja".to_owned())),
                theme: Some(ThemePreferencesPatchDto {
                    mode: None,
                    amoled_dark: Some(true),
                    accent_hex: Some(Some("#6750a4".to_owned())),
                    dynamic_cover_palette: None,
                }),
                playback: None,
                subtitles: None,
            })
        );

        let serialized_null = serde_json::to_string(&UserPreferencesPatchDto {
            ui_language: Some(None),
            ..UserPreferencesPatchDto::default()
        });
        assert_eq!(
            serialized_null.ok().as_deref(),
            Some(r#"{"ui_language":null}"#)
        );
    }

    #[test]
    fn enum_wire_names_are_snake_case() {
        assert_eq!(
            serde_json::to_string(&ThemeMode::Auto).ok().as_deref(),
            Some("\"auto\"")
        );
        assert_eq!(
            serde_json::to_string(&SubtitleStyleMode::Contrast)
                .ok()
                .as_deref(),
            Some("\"contrast\"")
        );
        assert_eq!(
            serde_json::to_string(&SubtitleTextSize::ExtraLarge)
                .ok()
                .as_deref(),
            Some("\"extra_large\"")
        );
        assert_eq!(
            serde_json::to_string(&SubtitleEdgeStyle::DropShadow)
                .ok()
                .as_deref(),
            Some("\"drop_shadow\"")
        );
        assert_eq!(
            serde_json::to_string(&SubtitlePosition::Lower)
                .ok()
                .as_deref(),
            Some("\"lower\"")
        );
    }
}
