//! Material 3 HCT tonal scheme generation.
//!
//! [`palette_for_seed`] expands one opaque ARGB seed into the 36-role dark and
//! light [`PaletteScheme`] consumed by the server palette cache and the Web
//! Shell theme controller.
//!
//! # Generation
//!
//! 1. The seed is converted to HCT and expanded with `material-colors`'
//!    [`SchemeTonalSpot`] (the calm Material You default) at standard contrast,
//!    once in dark mode and once in light mode. Both modes share the seed's
//!    hue/chroma palettes; only the tone assignments differ.
//! 2. Every role is resolved through one [`SchemeResolver`] so the scheme's
//!    tone memo is shared across the 36 lookups.
//! 3. The raw role set is passed through the contrast budget in
//!    [`apply_contrast_budget`] (see [`crate::contrast`] for the tone-repair
//!    algorithm). Material 3 already targets the Vundabar budget; the pass is
//!    a deterministic safety net that guarantees the published contract for
//!    every seed, including extreme/gamut-clipped hues.
//! 4. Roles are formatted as lowercase `#rrggbb` CSS hex strings.
//!
//! # Achromatic seeds
//!
//! A seed with HCT chroma below [`ACHROMATIC_CHROMA_CUTOFF`] has no meaningful
//! hue: CAM16 reports an arbitrary wrap-around hue for pure gray, which would
//! turn a monochrome cover into a red or green theme. For such seeds the scheme
//! falls back to the Material 3 baseline purple ([`BASELINE_SEED_ARGB`],
//! `#6750a4`) as its *scheme source*, so black/white/gray artwork yields the
//! default Vundabar palette. [`PaletteScheme::seed_argb`] and
//! [`PaletteScheme::source_hex`] still report the real extracted seed so the
//! palette cache key and UI diagnostics stay truthful.
//!
//! # Contrast budget
//!
//! Per mode, the following pairings are enforced (WCAG 2.2 AA):
//!
//! * **Text (`>= 4.5:1`)** — every `on-*` role over the container/surface it
//!   belongs to; `primary`, `secondary`, `tertiary`, `error` and
//!   `inverse-primary` over every tonal surface role (`surface`, `surface-dim`,
//!   `surface-bright`, `surface-container-*`); `on-surface` and
//!   `on-surface-variant` over every tonal surface; `on-surface-variant` over
//!   `surface-variant`; `on-background` over `background`;
//!   `inverse-on-surface` over `inverse-surface`.
//! * **UI (`>= 3:1`)** — `outline` over every tonal surface and `background`
//!   (interactive boundaries/focus rings). `outline-variant` and `scrim` are
//!   decorative and intentionally *not* contrast-guaranteed; use `outline` for
//!   anything that must be perceivable.
//!
//! # Determinism
//!
//! `palette_for_seed` is a pure function: identical seeds yield byte-identical
//! schemes, no randomness or time is involved, and the tone repair is
//! deterministic (see [`crate::contrast::enforce_contrast`]).

use material_colors::{
    color::Rgb,
    dynamic_color::{DynamicScheme, Role},
    hct::Hct,
    scheme::variant::SchemeTonalSpot,
};

use vundabar_types::{PaletteRoles, PaletteScheme};

use crate::contrast::{TEXT_CONTRAST_MIN, UI_CONTRAST_MIN, enforce_contrast};
use crate::extract::hex_for_argb;

/// ARGB seed whose Material 3 palette is the Vundabar baseline palette
/// (`#6750a4`, the Material 3 reference purple).
///
/// Used as the scheme source for achromatic seeds; see the module docs.
pub const BASELINE_SEED_ARGB: u32 = 0xFF67_50A4;

/// HCT chroma below which a seed is treated as achromatic.
///
/// `5.0` is the same cutoff Material Color Utilities' [`Score`] uses to reject
/// colors that are too gray to theme a UI. Seeds below it fall back to
/// [`BASELINE_SEED_ARGB`].
///
/// [`Score`]: https://docs.rs/material-colors/0.5.0/material_colors/score/struct.Score.html
pub const ACHROMATIC_CHROMA_CUTOFF: f64 = 5.0;

/// Tonal surface roles that can sit behind text or accent colors.
///
/// `background` is handled separately because its text role is `on-background`.
const SURFACE_ROLES: [&str; 8] = [
    "surface",
    "surface-dim",
    "surface-bright",
    "surface-container-lowest",
    "surface-container-low",
    "surface-container",
    "surface-container-high",
    "surface-container-highest",
];

/// Accent roles used as text/icon foregrounds on tonal surfaces.
const ACCENT_ROLES: [&str; 4] = ["primary", "secondary", "tertiary", "error"];

/// `(foreground, background)` text pairs where the background is a fixed
/// container role and the foreground is its dedicated `on-*` role.
///
/// These are applied after [`ACCENT_ROLES`] on [`SURFACE_ROLES`] so that the
/// accent containers (`primary`, `secondary`, `tertiary`, `error`) are final
/// before their `on-*` foregrounds are tuned against them.
const ON_CONTAINER_PAIRS: &[(&str, &str)] = &[
    ("on-primary", "primary"),
    ("on-primary-container", "primary-container"),
    ("on-secondary", "secondary"),
    ("on-secondary-container", "secondary-container"),
    ("on-tertiary", "tertiary"),
    ("on-tertiary-container", "tertiary-container"),
    ("on-error", "error"),
    ("on-error-container", "error-container"),
    ("on-background", "background"),
    ("inverse-on-surface", "inverse-surface"),
    ("inverse-primary", "inverse-surface"),
];

macro_rules! palette_roles {
    ($($field:ident => $key:literal),+ $(,)?) => {
        /// Kebab-case role keys in the same order as `PaletteRoles` fields and
        /// `PaletteRoles::iter_pairs`.
        const ROLE_KEYS: &[&str] = &[$($key),+];

        /// Number of semantic roles published in a scheme.
        const ROLE_COUNT: usize = ROLE_KEYS.len();

        /// Convert raw ARGB roles into the wire `PaletteRoles` hex map.
        fn roles_from_raw(raw: &[u32; ROLE_COUNT]) -> PaletteRoles {
            PaletteRoles {
                $($field: hex_for_argb(raw_at(raw, $key)),)+
            }
        }
    };
}

// The fields are listed in `PaletteRoles` / `iter_pairs` order; the kebab-case
// keys are the CSS custom-property suffixes (`--md-sys-color-<key>`).
palette_roles! {
    primary => "primary",
    on_primary => "on-primary",
    primary_container => "primary-container",
    on_primary_container => "on-primary-container",
    secondary => "secondary",
    on_secondary => "on-secondary",
    secondary_container => "secondary-container",
    on_secondary_container => "on-secondary-container",
    tertiary => "tertiary",
    on_tertiary => "on-tertiary",
    tertiary_container => "tertiary-container",
    on_tertiary_container => "on-tertiary-container",
    error => "error",
    on_error => "on-error",
    error_container => "error-container",
    on_error_container => "on-error-container",
    background => "background",
    on_background => "on-background",
    surface => "surface",
    on_surface => "on-surface",
    surface_variant => "surface-variant",
    on_surface_variant => "on-surface-variant",
    surface_container_lowest => "surface-container-lowest",
    surface_container_low => "surface-container-low",
    surface_container => "surface-container",
    surface_container_high => "surface-container-high",
    surface_container_highest => "surface-container-highest",
    surface_dim => "surface-dim",
    surface_bright => "surface-bright",
    outline => "outline",
    outline_variant => "outline-variant",
    inverse_surface => "inverse-surface",
    inverse_on_surface => "inverse-on-surface",
    inverse_primary => "inverse-primary",
    scrim => "scrim",
    shadow => "shadow",
}

/// Return the CSS hex color of `seed_argb` as lowercase `#rrggbb`.
///
/// The source hex always describes the caller's seed (alpha ignored), even
/// when an achromatic seed falls back to the baseline scheme source.
#[must_use]
pub fn source_hex(seed_argb: u32) -> String {
    hex_for_argb(seed_argb)
}

/// Expand an ARGB seed into a full dark + light Material 3 [`PaletteScheme`].
///
/// The seed's alpha channel is ignored for color math and normalized to
/// opaque in `PaletteScheme::seed_argb` (`0xFFRRGGBB`) so palette-cache keys
/// are stable regardless of how the cover pixels were encoded. See the module
/// docs for the achromatic-seed and contrast-budget policies.
///
/// # Example
///
/// ```
/// use vundabar_theme::{palette_for_seed, source_hex};
///
/// let scheme = palette_for_seed(0xff6750a4);
/// assert_eq!(scheme.seed_argb, 0xff6750a4);
/// assert_eq!(scheme.source_hex, "#6750a4");
/// // Alpha is ignored and normalized away.
/// assert_eq!(palette_for_seed(0x006750a4), scheme);
/// assert_eq!(source_hex(0x00123456), "#123456");
/// ```
#[must_use]
pub fn palette_for_seed(seed_argb: u32) -> PaletteScheme {
    let seed = seed_argb | 0xFF00_0000;
    let source = Hct::new(Rgb::from_u32(seed));
    let scheme_source = if source.get_chroma() < ACHROMATIC_CHROMA_CUTOFF {
        Hct::new(Rgb::from_u32(BASELINE_SEED_ARGB))
    } else {
        source
    };
    PaletteScheme {
        seed_argb: seed,
        source_hex: hex_for_argb(seed),
        dark: roles_for(scheme_source, true),
        light: roles_for(scheme_source, false),
    }
}

/// Build one mode's contrast-checked role map from the scheme source HCT.
fn roles_for(source_hct: Hct, is_dark: bool) -> PaletteRoles {
    let scheme = SchemeTonalSpot::new(source_hct, is_dark, None).scheme;
    let mut raw = raw_roles(&scheme);
    apply_contrast_budget(&mut raw);
    roles_from_raw(&raw)
}

/// Resolve every published role from a [`DynamicScheme`], sharing one tone memo.
fn raw_roles(scheme: &DynamicScheme) -> [u32; ROLE_COUNT] {
    let resolver = scheme.resolver();
    let mut raw = [0u32; ROLE_COUNT];
    assign(&mut raw, "primary", resolver.rgb(Role::Primary));
    assign(&mut raw, "on-primary", resolver.rgb(Role::OnPrimary));
    assign(
        &mut raw,
        "primary-container",
        resolver.rgb(Role::PrimaryContainer),
    );
    assign(
        &mut raw,
        "on-primary-container",
        resolver.rgb(Role::OnPrimaryContainer),
    );
    assign(&mut raw, "secondary", resolver.rgb(Role::Secondary));
    assign(&mut raw, "on-secondary", resolver.rgb(Role::OnSecondary));
    assign(
        &mut raw,
        "secondary-container",
        resolver.rgb(Role::SecondaryContainer),
    );
    assign(
        &mut raw,
        "on-secondary-container",
        resolver.rgb(Role::OnSecondaryContainer),
    );
    assign(&mut raw, "tertiary", resolver.rgb(Role::Tertiary));
    assign(&mut raw, "on-tertiary", resolver.rgb(Role::OnTertiary));
    assign(
        &mut raw,
        "tertiary-container",
        resolver.rgb(Role::TertiaryContainer),
    );
    assign(
        &mut raw,
        "on-tertiary-container",
        resolver.rgb(Role::OnTertiaryContainer),
    );
    assign(&mut raw, "error", resolver.rgb(Role::Error));
    assign(&mut raw, "on-error", resolver.rgb(Role::OnError));
    assign(
        &mut raw,
        "error-container",
        resolver.rgb(Role::ErrorContainer),
    );
    assign(
        &mut raw,
        "on-error-container",
        resolver.rgb(Role::OnErrorContainer),
    );
    assign(&mut raw, "background", resolver.rgb(Role::Background));
    assign(&mut raw, "on-background", resolver.rgb(Role::OnBackground));
    assign(&mut raw, "surface", resolver.rgb(Role::Surface));
    assign(&mut raw, "on-surface", resolver.rgb(Role::OnSurface));
    assign(
        &mut raw,
        "surface-variant",
        resolver.rgb(Role::SurfaceVariant),
    );
    assign(
        &mut raw,
        "on-surface-variant",
        resolver.rgb(Role::OnSurfaceVariant),
    );
    assign(
        &mut raw,
        "surface-container-lowest",
        resolver.rgb(Role::SurfaceContainerLowest),
    );
    assign(
        &mut raw,
        "surface-container-low",
        resolver.rgb(Role::SurfaceContainerLow),
    );
    assign(
        &mut raw,
        "surface-container",
        resolver.rgb(Role::SurfaceContainer),
    );
    assign(
        &mut raw,
        "surface-container-high",
        resolver.rgb(Role::SurfaceContainerHigh),
    );
    assign(
        &mut raw,
        "surface-container-highest",
        resolver.rgb(Role::SurfaceContainerHighest),
    );
    assign(&mut raw, "surface-dim", resolver.rgb(Role::SurfaceDim));
    assign(
        &mut raw,
        "surface-bright",
        resolver.rgb(Role::SurfaceBright),
    );
    assign(&mut raw, "outline", resolver.rgb(Role::Outline));
    assign(
        &mut raw,
        "outline-variant",
        resolver.rgb(Role::OutlineVariant),
    );
    assign(
        &mut raw,
        "inverse-surface",
        resolver.rgb(Role::InverseSurface),
    );
    assign(
        &mut raw,
        "inverse-on-surface",
        resolver.rgb(Role::InverseOnSurface),
    );
    assign(
        &mut raw,
        "inverse-primary",
        resolver.rgb(Role::InversePrimary),
    );
    assign(&mut raw, "scrim", resolver.rgb(Role::Scrim));
    assign(&mut raw, "shadow", resolver.rgb(Role::Shadow));
    raw
}

/// Apply the WCAG 2.2 AA contrast budget to a raw role table in place.
///
/// Pass order matters: accent colors are repaired against surfaces *before*
/// the `on-*` roles are repaired against those accents, because
/// `primary`/`secondary`/`tertiary`/`error` double as the backgrounds of
/// `on-primary`/`on-secondary`/`on-tertiary`/`on-error`. All other background
/// roles (`*-container`, `surface*`, `background`, `inverse-surface`) are
/// never adjusted, so a single ordered pass reaches the fixpoint; no role is
/// ever tuned against a background that changes afterwards.
fn apply_contrast_budget(raw: &mut [u32; ROLE_COUNT]) {
    // Pass 1: accents and outline as foregrounds on every tonal surface.
    for &surface in &SURFACE_ROLES {
        for &accent in &ACCENT_ROLES {
            adjust_pair(raw, accent, surface, TEXT_CONTRAST_MIN);
        }
        adjust_pair(raw, "outline", surface, UI_CONTRAST_MIN);
    }
    adjust_pair(raw, "outline", "background", UI_CONTRAST_MIN);

    // Pass 2: dedicated text roles over their final containers/surfaces.
    for &(foreground, background) in ON_CONTAINER_PAIRS {
        adjust_pair(raw, foreground, background, TEXT_CONTRAST_MIN);
    }
    for &surface in &SURFACE_ROLES {
        adjust_pair(raw, "on-surface", surface, TEXT_CONTRAST_MIN);
        adjust_pair(raw, "on-surface-variant", surface, TEXT_CONTRAST_MIN);
    }
    adjust_pair(
        raw,
        "on-surface-variant",
        "surface-variant",
        TEXT_CONTRAST_MIN,
    );
}

/// Repair one foreground role against one background role in `raw`.
///
/// Unknown keys are ignored (never panic); every key used by this module is a
/// compile-time constant that exists in [`ROLE_KEYS`].
fn adjust_pair(
    raw: &mut [u32; ROLE_COUNT],
    foreground: &str,
    background: &str,
    minimum_ratio: f64,
) {
    let Some(foreground_index) = role_position(foreground) else {
        return;
    };
    let Some(background_index) = role_position(background) else {
        return;
    };
    let Some(foreground_argb) = raw.get(foreground_index).copied() else {
        return;
    };
    let Some(background_argb) = raw.get(background_index).copied() else {
        return;
    };
    let adjusted = enforce_contrast(foreground_argb, background_argb, minimum_ratio);
    if let Some(slot) = raw.get_mut(foreground_index) {
        *slot = adjusted;
    }
}

/// Index of a kebab-case role key in [`ROLE_KEYS`].
fn role_position(key: &str) -> Option<usize> {
    ROLE_KEYS.iter().position(|candidate| *candidate == key)
}

/// Raw ARGB value for `key`, or opaque black if the key is unknown.
fn raw_at(raw: &[u32], key: &str) -> u32 {
    role_position(key)
        .and_then(|index| raw.get(index).copied())
        .unwrap_or(0xFF00_0000)
}

/// Store `color` under `key` in `raw`.
fn assign(raw: &mut [u32], key: &str, color: Rgb) {
    if let Some(slot) = role_position(key).and_then(|index| raw.get_mut(index)) {
        *slot = color.as_argb_u32();
    }
}

#[cfg(test)]
#[path = "scheme_tests.rs"]
mod tests;
