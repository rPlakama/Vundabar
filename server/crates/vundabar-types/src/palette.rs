//! Material 3 dynamic color roles derived from a cover/poster HCT seed.
//!
//! Produced by `vundabar-theme` on the server/WASM and applied by the Web Shell
//! (`core/theme.js`) to scoped container boundaries only (detail hero, reader,
//! player accents). Keys are kebab-case (`on-primary`, `surface-container-high`)
//! so the client can map each key directly to `--md-sys-color-<key>`.

use serde::{Deserialize, Serialize};

/// One complete Material 3 semantic color-role set (dark or light).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PaletteRoles {
    pub primary: String,
    pub on_primary: String,
    pub primary_container: String,
    pub on_primary_container: String,
    pub secondary: String,
    pub on_secondary: String,
    pub secondary_container: String,
    pub on_secondary_container: String,
    pub tertiary: String,
    pub on_tertiary: String,
    pub tertiary_container: String,
    pub on_tertiary_container: String,
    pub error: String,
    pub on_error: String,
    pub error_container: String,
    pub on_error_container: String,
    pub background: String,
    pub on_background: String,
    pub surface: String,
    pub on_surface: String,
    pub surface_variant: String,
    pub on_surface_variant: String,
    pub surface_container_lowest: String,
    pub surface_container_low: String,
    pub surface_container: String,
    pub surface_container_high: String,
    pub surface_container_highest: String,
    pub surface_dim: String,
    pub surface_bright: String,
    pub outline: String,
    pub outline_variant: String,
    pub inverse_surface: String,
    pub inverse_on_surface: String,
    pub inverse_primary: String,
    pub scrim: String,
    pub shadow: String,
}

impl PaletteRoles {
    /// Iterate over every role as `(kebab-case-key, hex-color)` pairs.
    pub fn iter_pairs(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("primary", self.primary.as_str()),
            ("on-primary", self.on_primary.as_str()),
            ("primary-container", self.primary_container.as_str()),
            ("on-primary-container", self.on_primary_container.as_str()),
            ("secondary", self.secondary.as_str()),
            ("on-secondary", self.on_secondary.as_str()),
            ("secondary-container", self.secondary_container.as_str()),
            (
                "on-secondary-container",
                self.on_secondary_container.as_str(),
            ),
            ("tertiary", self.tertiary.as_str()),
            ("on-tertiary", self.on_tertiary.as_str()),
            ("tertiary-container", self.tertiary_container.as_str()),
            ("on-tertiary-container", self.on_tertiary_container.as_str()),
            ("error", self.error.as_str()),
            ("on-error", self.on_error.as_str()),
            ("error-container", self.error_container.as_str()),
            ("on-error-container", self.on_error_container.as_str()),
            ("background", self.background.as_str()),
            ("on-background", self.on_background.as_str()),
            ("surface", self.surface.as_str()),
            ("on-surface", self.on_surface.as_str()),
            ("surface-variant", self.surface_variant.as_str()),
            ("on-surface-variant", self.on_surface_variant.as_str()),
            (
                "surface-container-lowest",
                self.surface_container_lowest.as_str(),
            ),
            ("surface-container-low", self.surface_container_low.as_str()),
            ("surface-container", self.surface_container.as_str()),
            (
                "surface-container-high",
                self.surface_container_high.as_str(),
            ),
            (
                "surface-container-highest",
                self.surface_container_highest.as_str(),
            ),
            ("surface-dim", self.surface_dim.as_str()),
            ("surface-bright", self.surface_bright.as_str()),
            ("outline", self.outline.as_str()),
            ("outline-variant", self.outline_variant.as_str()),
            ("inverse-surface", self.inverse_surface.as_str()),
            ("inverse-on-surface", self.inverse_on_surface.as_str()),
            ("inverse-primary", self.inverse_primary.as_str()),
            ("scrim", self.scrim.as_str()),
            ("shadow", self.shadow.as_str()),
        ]
        .into_iter()
    }
}

/// A complete dynamic palette: one HCT seed expanded to dark and light roles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteScheme {
    /// Source seed ARGB (`0xAARRGGBB`) used for palette caching.
    pub seed_argb: u32,
    /// Source cover dominant color as `#RRGGBB`.
    pub source_hex: String,
    pub dark: PaletteRoles,
    pub light: PaletteRoles,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_keys_are_kebab_case() {
        let roles = PaletteRoles {
            primary: "#000000".into(),
            on_primary: "#ffffff".into(),
            primary_container: "#000000".into(),
            on_primary_container: "#ffffff".into(),
            secondary: "#000000".into(),
            on_secondary: "#ffffff".into(),
            secondary_container: "#000000".into(),
            on_secondary_container: "#ffffff".into(),
            tertiary: "#000000".into(),
            on_tertiary: "#ffffff".into(),
            tertiary_container: "#000000".into(),
            on_tertiary_container: "#ffffff".into(),
            error: "#000000".into(),
            on_error: "#ffffff".into(),
            error_container: "#000000".into(),
            on_error_container: "#ffffff".into(),
            background: "#000000".into(),
            on_background: "#ffffff".into(),
            surface: "#000000".into(),
            on_surface: "#ffffff".into(),
            surface_variant: "#000000".into(),
            on_surface_variant: "#ffffff".into(),
            surface_container_lowest: "#000000".into(),
            surface_container_low: "#000000".into(),
            surface_container: "#000000".into(),
            surface_container_high: "#000000".into(),
            surface_container_highest: "#000000".into(),
            surface_dim: "#000000".into(),
            surface_bright: "#ffffff".into(),
            outline: "#000000".into(),
            outline_variant: "#000000".into(),
            inverse_surface: "#000000".into(),
            inverse_on_surface: "#ffffff".into(),
            inverse_primary: "#000000".into(),
            scrim: "#000000".into(),
            shadow: "#000000".into(),
        };
        let value = serde_json::to_value(&roles);
        assert!(value.is_ok());
        if let Ok(value) = value {
            assert!(value.get("on-primary").is_some());
            assert!(value.get("surface-container-highest").is_some());
            assert!(value.get("onPrimary").is_none());
        }
        assert_eq!(roles.iter_pairs().count(), 36);
    }
}
