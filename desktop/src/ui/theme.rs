//! Material Design 3 GPUI theme tokens derived from `vundabar-theme`.
//!
//! Reuses `vundabar_theme::palette_for_seed` so Desktop Linux renders the exact
//! same WCAG 2.2 AA HCT tonal roles as the Web Shell and Android client,
//! including Auto (system via `gsettings`), Light, Dark, AMOLED pure-black,
//! and cover-derived dynamic palettes.

use std::process::Command;

use gpui::{Rgba, rgb};
use vundabar_theme::{
    BASELINE_SEED_ARGB, PaletteRoles, PaletteScheme, argb_from_hex, palette_for_seed,
};

pub use crate::prefs::ThemeModePref as ThemeMode;

/// Resolve OS light/dark preference on Linux via `gsettings` (fallback: dark).
#[must_use]
pub fn detect_system_prefers_light() -> bool {
    let Ok(out) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    text.contains("default") && !text.contains("dark")
}

/// Semantic M3 color roles ready for GPUI styling.
#[derive(Debug, Clone, Copy)]
pub struct DesktopTheme {
    pub surface_container_lowest: Rgba,
    pub surface: Rgba,
    pub surface_container_low: Rgba,
    pub surface_container: Rgba,
    pub surface_container_high: Rgba,
    pub surface_container_highest: Rgba,
    pub on_surface: Rgba,
    pub on_surface_variant: Rgba,
    pub primary: Rgba,
    pub on_primary: Rgba,
    pub primary_container: Rgba,
    pub on_primary_container: Rgba,
    pub secondary_container: Rgba,
    pub on_secondary_container: Rgba,
    pub tertiary_container: Rgba,
    pub on_tertiary_container: Rgba,
    pub outline: Rgba,
    pub outline_variant: Rgba,
    pub error: Rgba,
    pub error_container: Rgba,
    pub on_error_container: Rgba,
}

impl DesktopTheme {
    /// Build the default dark M3 desktop theme from Vundabar's baseline seed.
    #[must_use]
    pub fn dark_default() -> Self {
        Self::for_mode(ThemeMode::Dark, None)
    }

    /// Build an M3 desktop theme for `mode` and optional cover `seed_argb`.
    #[must_use]
    pub fn for_mode(mode: ThemeMode, seed_argb: Option<u32>) -> Self {
        let scheme = palette_for_seed(seed_argb.unwrap_or(BASELINE_SEED_ARGB));
        Self::from_scheme(mode, &scheme)
    }

    /// Build a GPUI theme from any server-supplied [`PaletteScheme`] + [`ThemeMode`].
    #[must_use]
    pub fn from_scheme(mode: ThemeMode, scheme: &PaletteScheme) -> Self {
        match mode {
            ThemeMode::Auto => {
                if detect_system_prefers_light() {
                    Self::from_roles(&scheme.light, false)
                } else {
                    Self::from_roles(&scheme.dark, false)
                }
            }
            ThemeMode::Light => Self::from_roles(&scheme.light, false),
            ThemeMode::Dark => Self::from_roles(&scheme.dark, false),
            ThemeMode::Amoled => Self::from_roles(&scheme.dark, true),
        }
    }

    /// Build a GPUI theme from any `vundabar-theme` [`PaletteRoles`] set.
    #[must_use]
    pub fn from_roles(roles: &PaletteRoles, amoled: bool) -> Self {
        let mut t = Self {
            surface_container_lowest: hex_rgba(&roles.surface_container_lowest, 0x0f0d13),
            surface: hex_rgba(&roles.surface, 0x141218),
            surface_container_low: hex_rgba(&roles.surface_container_low, 0x1d1b20),
            surface_container: hex_rgba(&roles.surface_container, 0x211f26),
            surface_container_high: hex_rgba(&roles.surface_container_high, 0x2b2930),
            surface_container_highest: hex_rgba(&roles.surface_container_highest, 0x36343b),
            on_surface: hex_rgba(&roles.on_surface, 0xe6e0e9),
            on_surface_variant: hex_rgba(&roles.on_surface_variant, 0xcac4d0),
            primary: hex_rgba(&roles.primary, 0xd0bcff),
            on_primary: hex_rgba(&roles.on_primary, 0x381e72),
            primary_container: hex_rgba(&roles.primary_container, 0x4f378b),
            on_primary_container: hex_rgba(&roles.on_primary_container, 0xeaddff),
            secondary_container: hex_rgba(&roles.secondary_container, 0x4a4458),
            on_secondary_container: hex_rgba(&roles.on_secondary_container, 0xe8def8),
            tertiary_container: hex_rgba(&roles.tertiary_container, 0x633b48),
            on_tertiary_container: hex_rgba(&roles.on_tertiary_container, 0xffd8e4),
            outline: hex_rgba(&roles.outline, 0x938f99),
            outline_variant: hex_rgba(&roles.outline_variant, 0x49454f),
            error: hex_rgba(&roles.error, 0xf2b8b5),
            error_container: hex_rgba(&roles.error_container, 0x8c1d18),
            on_error_container: hex_rgba(&roles.on_error_container, 0xf9dedc),
        };
        if amoled {
            t.surface_container_lowest = rgb(0x000000);
            t.surface = rgb(0x000000);
            t.surface_container_low = rgb(0x09090b);
            t.surface_container = rgb(0x111114);
            t.surface_container_high = rgb(0x18181d);
            t.surface_container_highest = rgb(0x222229);
            t.outline_variant = rgb(0x26262f);
        }
        t
    }
}

fn hex_rgba(hex: &str, fallback: u32) -> Rgba {
    let color = argb_from_hex(hex)
        .map(|argb| argb & 0x00FF_FFFF)
        .unwrap_or(fallback);
    rgb(color)
}
