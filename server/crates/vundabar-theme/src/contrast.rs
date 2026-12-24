//! WCAG 2.2 relative luminance, contrast ratio and deterministic tone repair.
//!
//! Material 3's own tonal scheme already targets accessible pairings, but the
//! Vundabar contract is stricter and audited: **every** text role must reach
//! `>= 4.5:1` against the surfaces it is rendered on and **every** interactive
//! UI role (`outline`, accents) must reach `>= 3:1` (`WCAG 2.2 AA`).
//!
//! [`enforce_contrast`] is the deterministic safety net used by
//! [`crate::scheme`]. If a generated pair falls short it re-tones the
//! foreground in HCT space:
//!
//! 1. Keep the foreground's HCT hue and chroma so the role still reads as the
//!    same color family (at the extremes the HCT gamut solver desaturates it
//!    naturally towards white/black).
//! 2. Move its tone *away* from the background's luminance: lighten on dark
//!    backgrounds, darken on light backgrounds, and fall back to the other
//!    direction when the preferred one cannot reach the budget.
//! 3. Start from the analytically required luminance (so the first candidate
//!    is already at the threshold), then nudge in `0.25`-tone steps until the
//!    quantized RGB hex actually satisfies the budget; pure white/black is the
//!    final fallback (one of them always reaches `>= 4.5:1` on any background).
//!
//! The whole procedure is a pure function of `(foreground, background, ratio)`:
//! no randomness, no iteration over hash maps, identical input => identical
//! output.

use material_colors::{color::Rgb, hct::Hct};

use crate::extract::rgb_from_argb;

/// Minimum WCAG 2.2 contrast ratio for text and text-equivalent roles.
pub const TEXT_CONTRAST_MIN: f64 = 4.5;

/// Minimum WCAG 2.2 contrast ratio for interactive UI boundaries and accents.
pub const UI_CONTRAST_MIN: f64 = 3.0;

/// Step size (HCT tone units) used when nudging a repaired foreground tone.
const TONE_NUDGE: f64 = 0.05;

/// Step size (HCT tone units) for the verification loop after the analytic
/// first guess.
const TONE_STEP: f64 = 0.25;

/// Maximum number of nudges before falling back to pure white/black.
const MAX_NUDGE_STEPS: u32 = 48;

/// Relative luminance of an opaque sRGB color, per WCAG 2.2.
///
/// The alpha channel is ignored (Material roles are opaque). The sRGB
/// linearization threshold is the WCAG 2.x `0.04045` value.
#[must_use]
pub fn relative_luminance(argb: u32) -> f64 {
    let (red, green, blue) = rgb_from_argb(argb);
    let channel = |value: u8| -> f64 {
        let srgb = f64::from(value) / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue)
}

/// Contrast ratio between two opaque colors, in `1.0..=21.0`.
#[must_use]
pub fn contrast_ratio(foreground_argb: u32, background_argb: u32) -> f64 {
    contrast_from_luminance(
        relative_luminance(foreground_argb),
        relative_luminance(background_argb),
    )
}

/// Contrast ratio from two precomputed relative luminances.
fn contrast_from_luminance(first: f64, second: f64) -> f64 {
    let (lighter, darker) = if first >= second {
        (first, second)
    } else {
        (second, first)
    };
    (lighter + 0.05) / (darker + 0.05)
}

/// Return `foreground_argb`, or a deterministically re-toned color that
/// reaches `minimum_ratio` contrast against `background_argb`.
///
/// The returned value is unchanged when the pair already passes (or when
/// `minimum_ratio` is not a finite value above `1.0`). When adjustment is
/// needed the foreground keeps its HCT hue/chroma and only moves in tone — see
/// the module docs for the full policy.
#[must_use]
pub fn enforce_contrast(foreground_argb: u32, background_argb: u32, minimum_ratio: f64) -> u32 {
    if !minimum_ratio.is_finite() || minimum_ratio <= 1.0 {
        return foreground_argb;
    }
    if contrast_ratio(foreground_argb, background_argb) >= minimum_ratio {
        return foreground_argb;
    }

    let background_luminance = relative_luminance(background_argb);
    // Preferred direction: away from the background's luminance. On dark
    // backgrounds lighten the foreground; on light backgrounds darken it.
    let prefer_lighten = background_luminance < 0.5;
    for lighten in [prefer_lighten, !prefer_lighten] {
        if let Some(candidate) = adjust_tone(
            foreground_argb,
            background_luminance,
            minimum_ratio,
            lighten,
        ) {
            return candidate;
        }
    }

    // Unreachable for the WCAG AA budgets used by `scheme` (one of pure white
    // or pure black always reaches 4.5:1 on any background); still return the
    // stronger extreme deterministically for extreme callers.
    if contrast_ratio(0xFFFF_FFFF, background_argb) >= contrast_ratio(0xFF00_0000, background_argb)
    {
        0xFFFF_FFFF
    } else {
        0xFF00_0000
    }
}

/// Move `foreground_argb`'s HCT tone in one direction until it satisfies
/// `minimum_ratio` against a background of `background_luminance`.
///
/// Returns `None` when the direction cannot possibly reach the budget (even
/// pure white/black would fall short).
fn adjust_tone(
    foreground_argb: u32,
    background_luminance: f64,
    minimum_ratio: f64,
    lighten: bool,
) -> Option<u32> {
    // Ceiling for this direction: white on a dark background, or black on a
    // light one.
    let ceiling = if lighten {
        1.05 / (background_luminance + 0.05)
    } else {
        (background_luminance + 0.05) / 0.05
    };
    if ceiling < minimum_ratio {
        return None;
    }

    // Analytic first guess: the luminance that hits the ratio exactly.
    let target_luminance = if lighten {
        minimum_ratio * (background_luminance + 0.05) - 0.05
    } else {
        (background_luminance + 0.05) / minimum_ratio - 0.05
    };
    let target_tone =
        material_colors::color::lstar_from_y(target_luminance.clamp(0.0, 1.0) * 100.0);

    let (red, green, blue) = rgb_from_argb(foreground_argb);
    let source = Hct::new(Rgb::new(red, green, blue));
    let hue = source.get_hue();
    let chroma = source.get_chroma();

    let mut nudge = 0;
    while nudge <= MAX_NUDGE_STEPS {
        let offset = f64::from(nudge) * TONE_STEP + TONE_NUDGE;
        let tone = if lighten {
            (target_tone + offset).min(100.0)
        } else {
            (target_tone - offset).max(0.0)
        };
        let candidate = Rgb::from(Hct::from(hue, chroma, tone)).as_argb_u32();
        if contrast_from_luminance(relative_luminance(candidate), background_luminance)
            >= minimum_ratio
        {
            return Some(candidate);
        }
        if (lighten && tone >= 100.0) || (!lighten && tone <= 0.0) {
            break;
        }
        nudge += 1;
    }

    // Extreme fallback within this direction, in case the HCT round-trip lost
    // a fraction at the gamut edge.
    let extreme = if lighten { 0xFFFF_FFFF } else { 0xFF00_0000 };
    if contrast_from_luminance(relative_luminance(extreme), background_luminance) >= minimum_ratio {
        Some(extreme)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::argb_from_hex;

    fn color(hex: &str) -> u32 {
        match argb_from_hex(hex) {
            Some(argb) => argb,
            None => panic!("test fixture {hex:?} is not a valid hex color"),
        }
    }

    fn assert_ratio_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 0.02,
            "expected contrast ~{expected}, got {actual}"
        );
    }

    #[test]
    fn luminance_endpoints_are_white_and_black() {
        assert!((relative_luminance(0xFFFF_FFFF) - 1.0).abs() < 1e-9);
        assert!(relative_luminance(0xFF00_0000).abs() < 1e-9);
        assert!((relative_luminance(0xFF80_8080) - 0.215_86).abs() < 1e-3);
    }

    #[test]
    fn black_on_white_is_21_to_1() {
        assert_ratio_close(contrast_ratio(0xFF00_0000, 0xFFFF_FFFF), 21.0);
        assert_ratio_close(contrast_ratio(0xFFFF_FFFF, 0xFF00_0000), 21.0);
        assert_ratio_close(contrast_ratio(0xFF12_3456, 0xFF12_3456), 1.0);
    }

    #[test]
    fn known_wcag_pairs_match_reference_values() {
        // #767676 on white is the classic 4.54:1 AA boundary; #777777 is 4.48:1.
        let grey_aa = color("#767676");
        let grey_fail = color("#777777");
        assert!(contrast_ratio(grey_aa, 0xFFFF_FFFF) >= 4.5);
        assert!(contrast_ratio(grey_fail, 0xFFFF_FFFF) < 4.5);
        // #595959 on white is 7.0:1 (AAA).
        assert_ratio_close(contrast_ratio(color("#595959"), 0xFFFF_FFFF), 7.0);
        // Pure blue on white is ~8.59:1.
        assert_ratio_close(contrast_ratio(color("#0000ff"), 0xFFFF_FFFF), 8.59);
    }

    #[test]
    fn passing_pairs_are_returned_unchanged() {
        let bg = color("#ffffff");
        let fg = color("#1a1a1a");
        assert_eq!(enforce_contrast(fg, bg, 4.5), fg);
        assert_eq!(
            enforce_contrast(0xFF00_0000, 0xFFFF_FFFF, 21.0),
            0xFF00_0000
        );
    }

    #[test]
    fn non_finite_or_degenerate_budgets_are_no_ops() {
        let fg = color("#777777");
        let bg = color("#ffffff");
        assert_eq!(enforce_contrast(fg, bg, 0.0), fg);
        assert_eq!(enforce_contrast(fg, bg, -3.0), fg);
        assert_eq!(enforce_contrast(fg, bg, 1.0), fg);
        assert_eq!(enforce_contrast(fg, bg, f64::NAN), fg);
        assert_eq!(enforce_contrast(fg, bg, f64::INFINITY), fg);
    }

    #[test]
    fn white_on_white_darkens_to_aa() {
        let bg = color("#ffffff");
        let fixed = enforce_contrast(0xFFFF_FFFF, bg, 4.5);
        assert_ne!(fixed, 0xFFFF_FFFF);
        assert!(contrast_ratio(fixed, bg) >= 4.5);
        // Light background => darken; expected result is a mid-dark grey.
        // (Pure white carries a trace of CAM16 chroma, so allow a tiny tint.)
        let (r, g, b) = rgb_from_argb(fixed);
        let spread = r.max(g).max(b) - r.min(g).min(b);
        assert!(
            spread <= 4,
            "expected a near-neutral grey, got {fixed:#010x}"
        );
        assert!(r < 0x90, "expected a dark grey, got {fixed:#010x}");
        // Deterministic.
        assert_eq!(fixed, enforce_contrast(0xFFFF_FFFF, bg, 4.5));
    }

    #[test]
    fn black_on_black_lightens_to_aa() {
        let bg = color("#000000");
        let fixed = enforce_contrast(0xFF00_0000, bg, 4.5);
        assert_ne!(fixed, 0xFF00_0000);
        assert!(contrast_ratio(fixed, bg) >= 4.5);
        let (r, g, b) = rgb_from_argb(fixed);
        assert_eq!((r, g, b), (r, r, r));
        assert!(r > 0x60, "expected a light grey, got {fixed:#010x}");
    }

    #[test]
    fn ui_budget_accepts_lower_contrast_than_text_budget() {
        // A mid grey needs a larger tone move for 4.5 than for 3.0.
        let bg = color("#ffffff");
        let fg = color("#999999");
        let ui = enforce_contrast(fg, bg, UI_CONTRAST_MIN);
        let text = enforce_contrast(fg, bg, TEXT_CONTRAST_MIN);
        assert!(contrast_ratio(ui, bg) >= UI_CONTRAST_MIN);
        assert!(contrast_ratio(text, bg) >= TEXT_CONTRAST_MIN);
        assert!(
            relative_luminance(ui) > relative_luminance(text),
            "the 3:1 repair should stay lighter than the 4.5:1 repair"
        );
    }

    #[test]
    fn mid_background_where_lightening_is_impossible_uses_darkening() {
        // #808080 has luminance ~0.216 < 0.5, so lightening is preferred, but
        // white only reaches 1.05 / 0.266 = 3.95:1 — below 4.5. The repair must
        // flip to darkening.
        let bg = color("#808080");
        let fixed = enforce_contrast(0xFF80_8080, bg, 4.5);
        assert!(contrast_ratio(fixed, bg) >= 4.5);
        assert!(
            relative_luminance(fixed) < relative_luminance(bg),
            "expected darkening for a 4.5:1 repair on mid grey, got {fixed:#010x}"
        );
    }

    #[test]
    fn lightening_is_preferred_on_dark_backgrounds() {
        let bg = color("#303030");
        let fg = color("#404040");
        let fixed = enforce_contrast(fg, bg, 4.5);
        assert!(contrast_ratio(fixed, bg) >= 4.5);
        assert!(relative_luminance(fixed) > relative_luminance(bg));
    }

    #[test]
    fn repair_keeps_the_hue_family_for_saturated_colors() {
        // Red text on white must be repaired by darkening along the red hue.
        let bg = color("#ffffff");
        let fixed = enforce_contrast(color("#ff6b6b"), bg, 4.5);
        assert!(contrast_ratio(fixed, bg) >= 4.5);
        let (r, g, b) = rgb_from_argb(fixed);
        assert!(
            r > g && r > b,
            "expected a red-family repair, got {fixed:#010x}"
        );
        let source_hue = Hct::new(Rgb::new(255, 107, 107)).get_hue();
        let fixed_hue = Hct::new(Rgb::new(r, g, b)).get_hue();
        let mut delta = (source_hue - fixed_hue).abs();
        if delta > 180.0 {
            delta = 360.0 - delta;
        }
        assert!(delta < 20.0, "hue drifted by {delta} degrees");
    }

    #[test]
    fn repair_is_deterministic_across_many_inputs() {
        let backgrounds = ["#ffffff", "#000000", "#808080", "#303030", "#f0e8dd"];
        let foregrounds = [
            "#ffffff", "#000000", "#777777", "#ff0000", "#00ff00", "#0000ff", "#ffd700",
        ];
        for bg_hex in backgrounds {
            let bg = color(bg_hex);
            for fg_hex in foregrounds {
                let fg = color(fg_hex);
                for budget in [TEXT_CONTRAST_MIN, UI_CONTRAST_MIN] {
                    let first = enforce_contrast(fg, bg, budget);
                    let second = enforce_contrast(fg, bg, budget);
                    assert_eq!(first, second, "{fg_hex} on {bg_hex} @ {budget}");
                    // If the original pair already passed it must be untouched;
                    // otherwise the repaired pair must pass.
                    if contrast_ratio(fg, bg) >= budget {
                        assert_eq!(first, fg);
                    } else {
                        assert!(
                            contrast_ratio(first, bg) >= budget,
                            "{fg_hex} on {bg_hex} @ {budget}: got {first:#010x} at {}",
                            contrast_ratio(first, bg)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn repair_returns_unchanged_when_alpha_differs() {
        // Alpha is ignored by contrast math, so an alpha-only difference must
        // not trigger a repair.
        let fg = 0x80_1A1A1A;
        let bg = 0xFFFF_FFFF;
        assert_eq!(enforce_contrast(fg, bg, 4.5), fg);
    }
}
