//! Persisted Novel Reader surface presets, fonts, margins, and typography prefs.
//!
//! Mirrors Android `NovelReaderPrefs.kt` (exact high-contrast color pairs,
//! font families, margins, and clamped ranges).

use serde::{Deserialize, Serialize};

/// High-contrast reading surface preset (exact Android/Web parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadingPreset {
    #[default]
    AppTheme,
    WarmPaper,
    Sepia,
    SoftSage,
    DeepSlate,
    OledBlack,
}

impl ReadingPreset {
    pub const ALL: [Self; 6] = [
        Self::AppTheme,
        Self::WarmPaper,
        Self::Sepia,
        Self::SoftSage,
        Self::DeepSlate,
        Self::OledBlack,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::AppTheme => "App theme",
            Self::WarmPaper => "Warm Paper",
            Self::Sepia => "Sepia",
            Self::SoftSage => "Soft Sage",
            Self::DeepSlate => "Deep Slate",
            Self::OledBlack => "OLED Black",
        }
    }

    /// `(background_rgb, foreground_rgb, muted_rgb)` overrides when not using app theme.
    #[must_use]
    pub fn colors(self) -> Option<(u32, u32, u32)> {
        match self {
            Self::AppTheme => None,
            Self::WarmPaper => Some((0xF9F5EB, 0x241E16, 0x5F5547)),
            Self::Sepia => Some((0xF1E5CD, 0x352718, 0x6B553D)),
            Self::SoftSage => Some((0xEBF1EA, 0x1D2A21, 0x4A5D50)),
            Self::DeepSlate => Some((0x181D24, 0xDDE4EE, 0x9AA8BA)),
            Self::OledBlack => Some((0x000000, 0xE6E6E6, 0x9E9E9E)),
        }
    }
}

/// Reader typeface choice matching Android `ReadingFont`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingFont {
    #[default]
    Serif,
    Sans,
    Humanist,
    Slab,
    Mono,
    Dyslexic,
}

impl ReadingFont {
    pub const ALL: [Self; 6] = [
        Self::Serif,
        Self::Sans,
        Self::Humanist,
        Self::Slab,
        Self::Mono,
        Self::Dyslexic,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Serif => "Serif",
            Self::Sans => "Sans",
            Self::Humanist => "Humanist",
            Self::Slab => "Literary",
            Self::Mono => "Mono",
            Self::Dyslexic => "Dyslexic",
        }
    }

    #[must_use]
    pub fn family_hint(self) -> &'static str {
        match self {
            Self::Serif | Self::Slab => "serif",
            Self::Sans | Self::Humanist | Self::Dyslexic => "sans-serif",
            Self::Mono => "monospace",
        }
    }

    #[must_use]
    pub fn letter_spacing_px(self) -> f32 {
        match self {
            Self::Humanist => 0.25,
            Self::Slab => 0.15,
            Self::Dyslexic => 0.75,
            Self::Serif | Self::Sans | Self::Mono => 0.0,
        }
    }
}

/// Horizontal measure / margin preset (desktop width caps tuned for comfort).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingMargin {
    Wide,
    #[default]
    Medium,
    Narrow,
}

impl ReadingMargin {
    pub const ALL: [Self; 3] = [Self::Narrow, Self::Medium, Self::Wide];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Narrow => "Narrow",
            Self::Medium => "Medium",
            Self::Wide => "Wide",
        }
    }

    /// Maximum reading column width in logical px (single-page / scroll mode).
    #[must_use]
    pub fn max_width_px(self) -> f32 {
        match self {
            Self::Narrow => 580.0,
            Self::Medium => 740.0,
            Self::Wide => 960.0,
        }
    }

    /// Side inset in logical px for paginated layouts.
    #[must_use]
    pub fn horizontal_inset_px(self) -> f32 {
        match self {
            Self::Wide => 24.0,
            Self::Medium => 40.0,
            Self::Narrow => 64.0,
        }
    }
}

/// Full persisted novel reader preferences.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NovelReaderPrefs {
    pub preset: ReadingPreset,
    pub font: ReadingFont,
    pub font_size: f32,
    pub line_height: f32,
    pub margin: ReadingMargin,
    pub scroll_mode: bool,
    pub two_column_spread: bool,
}

impl NovelReaderPrefs {
    pub const MIN_FONT_SIZE: f32 = 14.0;
    pub const MAX_FONT_SIZE: f32 = 28.0;
    pub const DEFAULT_FONT_SIZE: f32 = 18.0;

    pub const MIN_LINE_HEIGHT: f32 = 1.35;
    pub const MAX_LINE_HEIGHT: f32 = 2.0;
    pub const DEFAULT_LINE_HEIGHT: f32 = 1.6;

    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            font_size: self
                .font_size
                .clamp(Self::MIN_FONT_SIZE, Self::MAX_FONT_SIZE),
            line_height: self
                .line_height
                .clamp(Self::MIN_LINE_HEIGHT, Self::MAX_LINE_HEIGHT),
            ..self
        }
    }
}

impl Default for NovelReaderPrefs {
    fn default() -> Self {
        Self {
            preset: ReadingPreset::AppTheme,
            font: ReadingFont::Serif,
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            margin: ReadingMargin::Medium,
            scroll_mode: false,
            two_column_spread: false,
        }
    }
}
