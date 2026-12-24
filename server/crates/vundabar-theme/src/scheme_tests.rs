use super::*;
use crate::contrast::{contrast_ratio, relative_luminance};
use crate::extract::{argb_from_hex, rgb_from_argb};

/// Seeds required by the theme contract, plus a few extra hue families and
/// the M3 baseline purple itself.
const SEEDS: [u32; 10] = [
    0xFF67_50A4,
    0xFF33_6699,
    0xFFFF_0000,
    0xFF00_FF00,
    0xFFFF_FFFF,
    0xFF00_0000,
    0xFF1D_B954,
    0xFF00_BCD4,
    0xFFFF_B300,
    0xFF8E_24AA,
];

fn hex_argb(hex: &str) -> u32 {
    match argb_from_hex(hex) {
        Some(argb) => argb,
        None => panic!("test fixture {hex:?} is not a valid hex color"),
    }
}

fn role<'a>(roles: &'a PaletteRoles, key: &str) -> &'a str {
    for (candidate, value) in roles.iter_pairs() {
        if candidate == key {
            return value;
        }
    }
    panic!("role {key:?} is missing from PaletteRoles");
}

fn pair_ratio(roles: &PaletteRoles, foreground: &str, background: &str) -> f64 {
    contrast_ratio(
        hex_argb(role(roles, foreground)),
        hex_argb(role(roles, background)),
    )
}

fn assert_text(roles: &PaletteRoles, foreground: &str, background: &str, mode: &str) {
    let ratio = pair_ratio(roles, foreground, background);
    assert!(
        ratio >= TEXT_CONTRAST_MIN,
        "{mode}: {foreground} on {background} is {ratio:.2}:1 (need >= {TEXT_CONTRAST_MIN}:1)"
    );
}

fn assert_ui(roles: &PaletteRoles, foreground: &str, background: &str, mode: &str) {
    let ratio = pair_ratio(roles, foreground, background);
    assert!(
        ratio >= UI_CONTRAST_MIN,
        "{mode}: {foreground} on {background} is {ratio:.2}:1 (need >= {UI_CONTRAST_MIN}:1)"
    );
}

/// Assert the full WCAG budget on one mode's role map.
fn assert_budget(roles: &PaletteRoles, mode: &str) {
    for &(foreground, background) in ON_CONTAINER_PAIRS {
        assert_text(roles, foreground, background, mode);
    }
    for &surface in &SURFACE_ROLES {
        assert_text(roles, "on-surface", surface, mode);
        assert_text(roles, "on-surface-variant", surface, mode);
        for &accent in &ACCENT_ROLES {
            assert_text(roles, accent, surface, mode);
        }
        assert_ui(roles, "outline", surface, mode);
    }
    assert_text(roles, "on-surface-variant", "surface-variant", mode);
    assert_text(roles, "on-background", "background", mode);
    assert_ui(roles, "outline", "background", mode);
}

#[test]
fn role_table_matches_the_types_contract() {
    let scheme = palette_for_seed(0xFF67_50A4);
    // 36 roles today; the assertion pins the macro table to the DTO so a
    // new role in `vundabar-types` cannot silently fall out of sync.
    assert_eq!(ROLE_KEYS.len(), 36);
    assert_eq!(scheme.dark.iter_pairs().count(), ROLE_KEYS.len());
    assert_eq!(scheme.light.iter_pairs().count(), ROLE_KEYS.len());
    let dark_keys: Vec<&str> = scheme.dark.iter_pairs().map(|(key, _)| key).collect();
    let light_keys: Vec<&str> = scheme.light.iter_pairs().map(|(key, _)| key).collect();
    assert_eq!(dark_keys, ROLE_KEYS);
    assert_eq!(light_keys, ROLE_KEYS);
    // Every key is kebab-case (lowercase alphanumerics + single hyphens).
    for key in ROLE_KEYS {
        assert!(!key.is_empty());
        assert!(
            key.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "role key {key:?} is not kebab-case"
        );
        assert!(!key.starts_with('-') && !key.ends_with('-') && !key.contains("--"));
    }
}

#[test]
fn every_role_is_a_lowercase_rrggbb_hex_string() {
    let scheme = palette_for_seed(0xFF33_6699);
    for roles in [&scheme.dark, &scheme.light] {
        for (key, value) in roles.iter_pairs() {
            assert_eq!(value.len(), 7, "{key}: {value:?}");
            assert!(value.starts_with('#'), "{key}: {value:?}");
            assert!(
                value[1..].bytes().all(|byte| byte.is_ascii_hexdigit()),
                "{key}: {value:?}"
            );
            assert_eq!(value, value.to_ascii_lowercase(), "{key}: {value:?}");
            assert!(argb_from_hex(value).is_some(), "{key}: {value:?}");
        }
    }
}

#[test]
fn dark_and_light_are_distinct_and_tonally_polar() {
    let scheme = palette_for_seed(0xFF67_50A4);
    assert_ne!(scheme.dark.surface, scheme.light.surface);
    assert_ne!(scheme.dark.on_surface, scheme.light.on_surface);
    assert_ne!(scheme.dark.primary, scheme.light.primary);
    assert_ne!(
        scheme.dark.surface_container_highest,
        scheme.light.surface_container_highest
    );
    // Dark mode: text is lighter than the surface; light mode: darker.
    let dark_on = relative_luminance(hex_argb(&scheme.dark.on_surface));
    let dark_surface = relative_luminance(hex_argb(&scheme.dark.surface));
    assert!(dark_on > dark_surface);
    let light_on = relative_luminance(hex_argb(&scheme.light.on_surface));
    let light_surface = relative_luminance(hex_argb(&scheme.light.surface));
    assert!(light_on < light_surface);
    // Surface container hierarchy is monotonic in both modes.
    let dark_tones: Vec<f64> = [
        &scheme.dark.surface_container_lowest,
        &scheme.dark.surface_container_low,
        &scheme.dark.surface_container,
        &scheme.dark.surface_container_high,
        &scheme.dark.surface_container_highest,
    ]
    .iter()
    .map(|hex| relative_luminance(hex_argb(hex)))
    .collect();
    for pair in dark_tones.windows(2) {
        assert!(
            pair[0] < pair[1],
            "dark surface container tones must ascend"
        );
    }
    let light_tones: Vec<f64> = [
        &scheme.light.surface_container_lowest,
        &scheme.light.surface_container_low,
        &scheme.light.surface_container,
        &scheme.light.surface_container_high,
        &scheme.light.surface_container_highest,
    ]
    .iter()
    .map(|hex| relative_luminance(hex_argb(hex)))
    .collect();
    for pair in light_tones.windows(2) {
        assert!(
            pair[0] > pair[1],
            "light surface container tones must descend"
        );
    }
}

#[test]
fn contrast_budget_holds_for_required_seed_matrix() {
    for seed in SEEDS {
        let scheme = palette_for_seed(seed);
        assert_budget(&scheme.dark, &format!("seed {seed:#010x} dark"));
        assert_budget(&scheme.light, &format!("seed {seed:#010x} light"));
    }
}

#[test]
fn contrast_budget_holds_across_a_deterministic_hue_sweep() {
    // Every 15 degrees around the hue wheel at several chroma/tone levels,
    // including gamut-clipped extremes.
    for hue_step in 0..24 {
        let hue = f64::from(hue_step) * 15.0;
        for (chroma, tone) in [(8.0, 50.0), (36.0, 40.0), (80.0, 70.0), (120.0, 30.0)] {
            let hct = Hct::from(hue, chroma, tone);
            let seed = Rgb::from(hct).as_argb_u32();
            let scheme = palette_for_seed(seed);
            assert_budget(&scheme.dark, &format!("hue {hue} dark"));
            assert_budget(&scheme.light, &format!("hue {hue} light"));
        }
    }
}

#[test]
fn source_hex_reports_the_seed_without_alpha() {
    assert_eq!(source_hex(0xFF67_50A4), "#6750a4");
    assert_eq!(source_hex(0x0067_50A4), "#6750a4");
    assert_eq!(source_hex(0x0012_3456), "#123456");
    assert_eq!(source_hex(0xFFFF_FFFF), "#ffffff");
    assert_eq!(source_hex(0xFF00_0000), "#000000");
    assert_eq!(source_hex(0x80FF_0000), "#ff0000");
}

#[test]
fn alpha_is_ignored_and_normalized_to_opaque() {
    let opaque = palette_for_seed(0xFFFF_0000);
    let transparent = palette_for_seed(0x00FF_0000);
    assert_eq!(opaque.seed_argb, 0xFFFF_0000);
    assert_eq!(transparent.seed_argb, 0xFFFF_0000);
    assert_eq!(opaque, transparent);
    assert_eq!(transparent.source_hex, "#ff0000");
}

#[test]
fn palette_is_deterministic() {
    for seed in SEEDS {
        let first = palette_for_seed(seed);
        let second = palette_for_seed(seed);
        assert_eq!(first, second, "seed {seed:#010x}");
        assert_eq!(first.source_hex, source_hex(seed));
    }
}

#[test]
fn achromatic_seeds_fall_back_to_the_baseline_palette() {
    let baseline = palette_for_seed(BASELINE_SEED_ARGB);
    // The baseline itself is colorful enough to be a real scheme source.
    let baseline_hct = Hct::new(Rgb::from_u32(BASELINE_SEED_ARGB));
    assert!(
        baseline_hct.get_chroma() >= ACHROMATIC_CHROMA_CUTOFF,
        "baseline seed chroma {} must clear the achromatic cutoff",
        baseline_hct.get_chroma()
    );
    for gray in [
        0xFF00_0000,
        0xFFFF_FFFF,
        0xFF80_8080,
        0xFF20_2020,
        0xFFF0_F0F0,
    ] {
        let scheme = palette_for_seed(gray);
        // The real seed is still reported truthfully...
        assert_eq!(scheme.seed_argb, gray | 0xFF00_0000);
        assert_eq!(scheme.source_hex, source_hex(gray));
        // ...while both modes match the baseline purple palette.
        assert_eq!(scheme.dark, baseline.dark, "gray {gray:#010x} dark");
        assert_eq!(scheme.light, baseline.light, "gray {gray:#010x} light");
    }
}

#[test]
fn chroma_cutoff_separates_achromatic_from_colorful_seeds() {
    let baseline = palette_for_seed(BASELINE_SEED_ARGB);
    let near_gray = Rgb::from(Hct::from(210.0, 2.0, 55.0)).as_argb_u32();
    let muted = Rgb::from(Hct::from(210.0, 24.0, 55.0)).as_argb_u32();
    assert!(Hct::new(Rgb::from_u32(near_gray)).get_chroma() < ACHROMATIC_CHROMA_CUTOFF);
    assert!(Hct::new(Rgb::from_u32(muted)).get_chroma() >= ACHROMATIC_CHROMA_CUTOFF);
    let near_gray_scheme = palette_for_seed(near_gray);
    assert_eq!(near_gray_scheme.dark, baseline.dark);
    assert_eq!(near_gray_scheme.light, baseline.light);
    let muted_scheme = palette_for_seed(muted);
    assert_ne!(muted_scheme.dark, baseline.dark);
    assert_ne!(muted_scheme.light, baseline.light);
    assert_budget(&muted_scheme.dark, "muted dark");
    assert_budget(&muted_scheme.light, "muted light");
}

#[test]
fn colorful_seeds_keep_their_hue_family() {
    // Pure red seed: the light primary should stay red-dominant (hue ~27°),
    // and dark/light primaries should share the same hue family.
    let scheme = palette_for_seed(0xFFFF_0000);
    let light = hex_argb(&scheme.light.primary);
    let (r, g, b) = rgb_from_argb(light);
    assert!(
        r > g && r > b,
        "expected red-dominant light primary, got {light:#010x}"
    );
    let dark = hex_argb(&scheme.dark.primary);
    let (r, g, b) = rgb_from_argb(dark);
    assert!(
        r > g && r > b,
        "expected red-dominant dark primary, got {dark:#010x}"
    );
    // Green seed stays green (hue ~142°), not red.
    let green = palette_for_seed(0xFF00_FF00);
    let (r, g, b) = rgb_from_argb(hex_argb(&green.light.primary));
    assert!(g > r && g > b, "expected green-dominant light primary");
}

#[test]
fn every_role_survives_serialization_keys_are_kebab() {
    // The DTO is serialized by the WASM layer with serde; this test pins the
    // kebab-case key set on the theme side so both crates agree.
    let scheme = palette_for_seed(0xFF33_6699);
    let dark: Vec<&str> = scheme.dark.iter_pairs().map(|(key, _)| key).collect();
    for expected in [
        "on-primary",
        "on-primary-container",
        "surface-container-highest",
        "on-surface-variant",
        "inverse-on-surface",
        "outline-variant",
    ] {
        assert!(dark.contains(&expected), "missing key {expected}");
    }
    assert!(!dark.contains(&"onPrimary"));
    assert!(!dark.contains(&"surface_container_high"));
}

#[test]
fn contrast_budget_repairs_a_deliberately_broken_role_table() {
    // Every role starts at the same mid grey: every enforced pair is exactly
    // 1:1, so the budget pass must re-tone nearly every foreground role. This
    // exercises `apply_contrast_budget` directly (the raw TonalSpot output
    // already passes the budget, so the safety net would otherwise only be
    // covered through `enforce_contrast`).
    let mid_grey = 0xFF80_8080u32;
    let mut raw = [mid_grey; ROLE_COUNT];
    apply_contrast_budget(&mut raw);
    let repaired = roles_from_raw(&raw);
    assert_budget(&repaired, "repaired grey table");

    // The pass is a deterministic pure function of its input.
    let mut again = [mid_grey; ROLE_COUNT];
    apply_contrast_budget(&mut again);
    assert_eq!(raw, again);

    // Background roles are never modified: only foreground roles are tuned.
    assert_eq!(repaired.primary_container, "#808080");
    assert_eq!(repaired.secondary_container, "#808080");
    assert_eq!(repaired.error_container, "#808080");
    assert_eq!(repaired.surface, "#808080");
    assert_eq!(repaired.surface_container_highest, "#808080");
    assert_eq!(repaired.background, "#808080");
    assert_eq!(repaired.inverse_surface, "#808080");

    // Mid grey's luminance (~0.216) is below 0.5, so lightening is preferred,
    // but white only reaches 3.95:1 there — below the 4.5:1 text budget. The
    // repair must flip to darkening for accents and text, then lighten
    // `on-primary` back against the now-dark primary.
    let grey_luminance = relative_luminance(mid_grey);
    let primary_luminance = relative_luminance(hex_argb(&repaired.primary));
    let on_primary_luminance = relative_luminance(hex_argb(&repaired.on_primary));
    assert!(
        primary_luminance < grey_luminance,
        "primary should darken against mid grey"
    );
    assert!(
        on_primary_luminance > primary_luminance,
        "on-primary should lighten against the repaired primary"
    );
    assert!(contrast_ratio(hex_argb(&repaired.primary), mid_grey) >= TEXT_CONTRAST_MIN);
    assert!(
        contrast_ratio(hex_argb(&repaired.on_primary), hex_argb(&repaired.primary))
            >= TEXT_CONTRAST_MIN
    );

    // UI outline only needs 3:1, so on mid grey it can lighten instead of
    // flipping direction: it ends lighter than the surface.
    assert!(relative_luminance(hex_argb(&repaired.outline)) > grey_luminance);
    assert!(contrast_ratio(hex_argb(&repaired.outline), mid_grey) >= UI_CONTRAST_MIN);
}

#[test]
fn baseline_palette_tones_are_pinned() {
    // Regression guard for the scheme source: the M3 baseline purple must
    // expand through TonalSpot to the same dark/light primaries (and the
    // achromatic fallback must reuse exactly this palette).
    let baseline = palette_for_seed(BASELINE_SEED_ARGB);
    assert_eq!(baseline.dark.primary, "#cfbdfe");
    assert_eq!(baseline.dark.on_primary, "#36275d");
    assert_eq!(baseline.dark.surface, "#141218");
    assert_eq!(baseline.light.primary, "#65558f");
    assert_eq!(baseline.light.on_primary, "#ffffff");
    assert_eq!(baseline.light.surface, "#fdf7ff");
    // A colorful blue seed must not collapse to the baseline.
    let blue = palette_for_seed(0xFF33_6699);
    assert_ne!(blue.dark.primary, baseline.dark.primary);
    assert_ne!(blue.light.primary, baseline.light.primary);
}
