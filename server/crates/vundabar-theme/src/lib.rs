//! Vundabar's Material 3 HCT theme engine: dominant-color extraction and
//! dynamic tonal schemes, pure Rust and safe for both Linux and
//! `wasm32-unknown-unknown`.
//!
//! The crate has **zero OS/server dependencies** — only `material-colors`
//! (the upstream material-color-utilities port, with its `quantize` feature)
//! and the shared `vundabar-types` wire DTOs — so the server palette cache
//! (`media.db:palette_cache`) and the Web Shell's `vundabar-wasm` client
//! compute byte-identical schemes from the same cover artwork.
//!
//! # Pipeline
//!
//! 1. [`dominant_seed_rgba`] reduces raw RGBA cover pixels to one opaque ARGB
//!    seed (Celebi quantizer + Material [`Score`] ranking, transparent pixels
//!    skipped, population-weighted average fallback for grayscale art).
//! 2. [`palette_for_seed`] expands that seed through `SchemeTonalSpot` into a
//!    [`PaletteScheme`]: a dark and a light [`PaletteRoles`] map with the 36
//!    Material 3 semantic roles as lowercase `#rrggbb` strings keyed in
//!    kebab-case (`on-primary`, `surface-container-high`, ...).
//! 3. [`contrast_ratio`] / [`enforce_contrast`] implement the WCAG 2.2 AA
//!    budget: text roles `>= 4.5:1` and interactive UI roles `>= 3:1` over the
//!    surfaces they are rendered on. If a generated pair falls short, the
//!    foreground is deterministically re-toned in HCT space (same hue/chroma,
//!    tone moved away from the background) until the budget is met — see
//!    [`contrast`] for the exact policy.
//!
//! # Color policy
//!
//! * Seeds are opaque ARGB words; alpha is ignored and normalized to `0xFF` so
//!   palette-cache keys stay stable.
//! * Hex colors are lowercase `#rrggbb`; the alpha channel is never emitted.
//! * Achromatic seeds (HCT chroma `< 5`, e.g. black/white/gray artwork) use
//!   the Material 3 baseline purple `#6750a4` as their scheme source so
//!   monochrome covers receive the default Vundabar palette instead of an
//!   arbitrary wrap-around hue. `seed_argb`/`source_hex` still report the real
//!   extracted seed — see [`scheme`].
//! * `outline-variant` and `scrim` are decorative and deliberately not
//!   contrast-guaranteed; interactive boundaries use `outline` (`>= 3:1`).
//!
//! # Guarantees
//!
//! * **Deterministic** — same input bytes / seed always produce the same
//!   output; no clocks, no random seeds of our own, no hash-map ordering.
//! * **Panic-free** — no `unwrap`/`expect`/panics or unchecked indexing in
//!   non-test code; empty, truncated, oversized and transparent inputs all
//!   return `None` or a clamped result.
//! * **WASM-safe** — no `std::fs`, no threads, no `std::time`, no OS calls;
//!   the crate compiles for `wasm32-unknown-unknown` unchanged.
//!
//! # Example
//!
//! ```
//! use vundabar_theme::{contrast_ratio, dominant_seed_rgba, palette_for_seed, TEXT_CONTRAST_MIN};
//!
//! // A solid #336699 cover image.
//! let rgba: Vec<u8> = [0x33u8, 0x66, 0x99, 0xFF].repeat(16);
//! let seed = dominant_seed_rgba(4, 4, &rgba);
//! assert_eq!(seed, Some(0xFF33_6699));
//!
//! let scheme = palette_for_seed(0xFF33_6699);
//! assert_eq!(scheme.source_hex, "#336699");
//! // Text roles always clear the WCAG AA text budget.
//! let on_primary = u32::from_str_radix(scheme.dark.on_primary.trim_start_matches('#'), 16);
//! let primary = u32::from_str_radix(scheme.dark.primary.trim_start_matches('#'), 16);
//! if let (Ok(on_primary), Ok(primary)) = (on_primary, primary) {
//!     assert!(contrast_ratio(on_primary | 0xFF00_0000, primary | 0xFF00_0000) >= TEXT_CONTRAST_MIN);
//! }
//! ```
//!
//! # Clean-room
//!
//! All code and tests in this crate are original Vundabar work. `material-colors`
//! is a third-party crates.io dependency (MIT/Apache-2.0) like any other;
//! reference clones (`Luthesca/`, `ivikwe/`, `Musika/`, `jellyfin/`) were not
//! consulted for implementation.

pub mod contrast;
pub mod extract;
pub mod scheme;

pub use contrast::{
    TEXT_CONTRAST_MIN, UI_CONTRAST_MIN, contrast_ratio, enforce_contrast, relative_luminance,
};
pub use extract::{
    ALPHA_CUTOFF, MAX_SAMPLES, alpha_from_argb, argb_from_hex, argb_from_rgb, dominant_seed_rgba,
    hex_for_argb, hex_for_rgb, rgb_from_argb,
};
pub use scheme::{ACHROMATIC_CHROMA_CUTOFF, BASELINE_SEED_ARGB, palette_for_seed, source_hex};
pub use vundabar_types::{PaletteRoles, PaletteScheme};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_to_end_cover_to_palette_pipeline() {
        // 4x4 cover: 12 pixels of #336699, 4 pixels of #cc3300 (minority accent).
        let mut rgba: Vec<u8> = [0x33u8, 0x66, 0x99, 0xFF].repeat(12);
        rgba.extend_from_slice(&[0xCC, 0x33, 0x00, 0xFF].repeat(4));

        let seed = dominant_seed_rgba(4, 4, &rgba);
        assert_eq!(seed, Some(0xFF33_6699));

        let Some(seed) = seed else {
            panic!("cover must yield a seed");
        };
        let scheme = palette_for_seed(seed);
        assert_eq!(scheme.seed_argb, 0xFF33_6699);
        assert_eq!(scheme.source_hex, "#336699");
        assert_eq!(scheme.source_hex, source_hex(seed));

        // The scheme is complete, and on-primary is legible on primary.
        assert_eq!(scheme.dark.iter_pairs().count(), 36);
        assert_eq!(scheme.light.iter_pairs().count(), 36);
        let dark_primary = argb_from_hex(&scheme.dark.primary);
        let dark_on_primary = argb_from_hex(&scheme.dark.on_primary);
        assert!(dark_primary.is_some() && dark_on_primary.is_some());
        if let (Some(primary), Some(on_primary)) = (dark_primary, dark_on_primary) {
            assert!(contrast_ratio(on_primary, primary) >= TEXT_CONTRAST_MIN);
        }
    }

    #[test]
    fn transparent_cover_yields_no_seed_and_no_palette() {
        let rgba = [0u8; 64];
        assert_eq!(dominant_seed_rgba(4, 4, &rgba), None);
        // Callers must guard `None`; the palette API only accepts a real seed.
        let scheme = palette_for_seed(0xFF00_0000);
        assert_eq!(scheme.seed_argb, 0xFF00_0000);
        assert_eq!(scheme.source_hex, "#000000");
    }

    #[test]
    fn reexports_cover_the_documented_surface() {
        // Compile-time pin on the public API surface consumed by
        // `vundabar-wasm` and `vundabar-server`.
        let _: fn(u32) -> PaletteScheme = palette_for_seed;
        let _: fn(u32) -> String = source_hex;
        let _: fn(u32, u32, &[u8]) -> Option<u32> = dominant_seed_rgba;
        let _: fn(u32) -> String = hex_for_argb;
        let _: fn(u8, u8, u8) -> u32 = argb_from_rgb;
        let _: fn(u32, u32, f64) -> u32 = enforce_contrast;
        let _: fn(u32, u32) -> f64 = contrast_ratio;
    }
}
