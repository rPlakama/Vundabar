//! Dominant-color extraction from raw RGBA pixels.
//!
//! This module is the entry point of the Vundabar theme pipeline: cover/poster
//! artwork (decoded to RGBA8 by the server scanner or by a `<canvas>` in the
//! Web Shell) is reduced to a single theme-suitable seed color that
//! [`palette_for_seed`](crate::palette_for_seed) expands into a full Material 3
//! scheme.
//!
//! # Policy
//!
//! 1. **Sampling** — at most [`MAX_SAMPLES`] pixels are inspected, chosen by a
//!    fixed row-major stride over the frame. The stride depends only on the
//!    pixel count, so the same image always produces the same sample set.
//! 2. **Transparency** — pixels with alpha below [`ALPHA_CUTOFF`] are ignored.
//!    If every pixel is near-transparent (or the image is empty), extraction
//!    returns `None`.
//! 3. **Quantization + scoring** — the opaque samples are clustered with
//!    Material Color Utilities' Celebi quantizer (Wu histogram + weighted
//!    k-means, fixed RNG seed) and ranked by [`Score`], which rewards chroma
//!    near the Material target and a high *excited* population (the share of
//!    pixels in the color's 30° hue neighbourhood) while rejecting near-gray
//!    and vanishingly rare colors.
//! 4. **Fallback** — when no colorful candidate survives (grayscale or
//!    monochrome artwork), the population-weighted average of the opaque
//!    samples is returned instead so the caller still gets a faithful seed.
//!
//! Every step is deterministic: no clocks, no randomness beyond the
//! quantizer's fixed seed, no hash-map iteration order dependence.
//!
//! Rates are taken from `material-colors` (the upstream material-color-utilities
//! port); this module owns the RGBA sampling, transparency handling, fallback
//! and the public API only.

use material_colors::{
    color::Rgb,
    quantize::{Quantizer, QuantizerCelebi},
    score::Score,
};

/// Pixels whose alpha channel is below this value are treated as transparent
/// and excluded from quantization and from the average fallback.
pub const ALPHA_CUTOFF: u8 = 128;

/// Upper bound on the number of pixels inspected per extraction.
///
/// Covers are downscaled in spirit: 8 192 samples is enough to capture the
/// dominant color masses of a poster while keeping a WASM call in the low
/// milliseconds and the quantizer allocation small.
pub const MAX_SAMPLES: usize = 8_192;

/// Maximum number of clusters requested from the quantizer.
const MAX_CLUSTERS: usize = 128;

/// Sentinel "fallback" color handed to [`Score`] so we can tell when no
/// colorful candidate survived (the wall color `(1, 2, 3)` is far below the
/// scorer's chroma cutoff and can never be selected as a candidate).
const NO_MATCH: Rgb = Rgb::new(1, 2, 3);

/// Build an opaque ARGB word (`0xFFRRGGBB`) from 8-bit RGB components.
#[must_use]
pub const fn argb_from_rgb(red: u8, green: u8, blue: u8) -> u32 {
    0xFF00_0000 | ((red as u32) << 16) | ((green as u32) << 8) | (blue as u32)
}

/// Split an ARGB word into its `(red, green, blue)` components, ignoring alpha.
#[must_use]
pub const fn rgb_from_argb(argb: u32) -> (u8, u8, u8) {
    (
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    )
}

/// Extract the alpha channel of an ARGB word.
#[must_use]
pub const fn alpha_from_argb(argb: u32) -> u8 {
    (argb >> 24) as u8
}

/// Format 8-bit RGB components as a lowercase `#rrggbb` CSS hex color.
#[must_use]
pub fn hex_for_rgb(red: u8, green: u8, blue: u8) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// Format an ARGB word as a lowercase `#rrggbb` CSS hex color.
///
/// The alpha channel is intentionally dropped: every Material role is opaque
/// and the Web Shell maps the hex string straight onto `--md-sys-color-*`
/// custom properties.
#[must_use]
pub fn hex_for_argb(argb: u32) -> String {
    let (red, green, blue) = rgb_from_argb(argb);
    hex_for_rgb(red, green, blue)
}

/// Parse a CSS-style hex color into an opaque ARGB word.
///
/// Accepts `#rrggbb`, `rrggbb`, `0xrrggbb`, `#aarrggbb`, `aarrggbb` and
/// `0xaarrggbb` in either letter case. Returns `None` for anything else
/// (wrong length, stray characters, empty string). Six-digit colors are
/// treated as opaque; eight-digit colors carry an explicit alpha byte first.
#[must_use]
pub fn argb_from_hex(hex: &str) -> Option<u32> {
    let trimmed = hex.trim();
    let digits = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(0xFF00_0000 | value),
        8 => Some(value),
        _ => None,
    }
}

/// Pick the dominant, theme-suitable seed color from raw RGBA8 pixels.
///
/// `width` and `height` describe the full frame; `rgba` is a tightly packed
/// row-major slice of `width * height * 4` bytes (`R, G, B, A`). If `rgba`
/// holds fewer pixels than `width * height` (truncated buffer), only the
/// available pixels are considered; trailing bytes are ignored. The function
/// never panics and never indexes outside `rgba`, for any combination of
/// arguments.
///
/// Returns an opaque ARGB seed (`0xFFRRGGBB`), or `None` when there is no
/// pixel to score (zero-sized frame, empty buffer, or every pixel below
/// [`ALPHA_CUTOFF`]).
///
/// # Example
///
/// ```
/// use vundabar_theme::{argb_from_rgb, dominant_seed_rgba};
///
/// // Two opaque red pixels and one transparent green pixel.
/// let rgba = [255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 0];
/// assert_eq!(dominant_seed_rgba(3, 1, &rgba), Some(argb_from_rgb(255, 0, 0)));
/// assert_eq!(dominant_seed_rgba(0, 0, &[]), None);
/// ```
#[must_use]
pub fn dominant_seed_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<u32> {
    let declared = (width as usize).saturating_mul(height as usize);
    let available = rgba.len() / 4;
    let total = declared.min(available);
    if total == 0 {
        return None;
    }

    // Fixed row-major stride: deterministic, bounded work for huge frames.
    let stride = total.div_ceil(MAX_SAMPLES).max(1);
    let mut samples: Vec<Rgb> = Vec::with_capacity(total.div_ceil(stride));
    let mut opaque: u64 = 0;
    let mut sum_red: u64 = 0;
    let mut sum_green: u64 = 0;
    let mut sum_blue: u64 = 0;

    for index in (0..total).step_by(stride) {
        let base = index * 4;
        // Bounds are guaranteed by `total <= rgba.len() / 4`; `get` keeps the
        // function panic-free even if that invariant ever changes.
        let Some(pixel) = rgba.get(base..base + 4) else {
            continue;
        };
        if pixel[3] < ALPHA_CUTOFF {
            continue;
        }
        opaque += 1;
        sum_red += u64::from(pixel[0]);
        sum_green += u64::from(pixel[1]);
        sum_blue += u64::from(pixel[2]);
        samples.push(Rgb::new(pixel[0], pixel[1], pixel[2]));
    }

    if opaque == 0 {
        return None;
    }

    let quantized = QuantizerCelebi::quantize(&samples, MAX_CLUSTERS);
    let scored = Score::score(
        &quantized.color_to_count,
        Some(1),
        Some(NO_MATCH),
        Some(true),
    );
    if let Some(rgb) = scored.first()
        && *rgb != NO_MATCH
    {
        return Some(rgb.as_argb_u32());
    }

    // No colorful candidate survived (grayscale / monochrome artwork): fall
    // back to the population-weighted average of the opaque samples.
    let average = |sum: u64| -> u8 { ((sum + opaque / 2) / opaque) as u8 };
    Some(argb_from_rgb(
        average(sum_red),
        average(sum_green),
        average(sum_blue),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build `width * height` RGBA pixels from a closure, row-major.
    fn image(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for y in 0..height {
            for x in 0..width {
                out.extend_from_slice(&pixel(x, y));
            }
        }
        out
    }

    #[test]
    fn rgb_and_argb_round_trip() {
        let argb = argb_from_rgb(0x12, 0x34, 0x56);
        assert_eq!(argb, 0xFF12_3456);
        assert_eq!(rgb_from_argb(argb), (0x12, 0x34, 0x56));
        assert_eq!(alpha_from_argb(argb), 0xFF);
        assert_eq!(alpha_from_argb(0x7F12_3456), 0x7F);
        assert_eq!(hex_for_argb(argb), "#123456");
        assert_eq!(hex_for_rgb(0x12, 0x34, 0x56), "#123456");
    }

    #[test]
    fn hex_for_argb_ignores_alpha_and_pads_short_channels() {
        assert_eq!(hex_for_argb(0x0000_0000), "#000000");
        assert_eq!(hex_for_argb(0x80FF_FFFF), "#ffffff");
        assert_eq!(hex_for_argb(0xFF00_0A0B), "#000a0b");
    }

    #[test]
    fn argb_from_hex_accepts_css_forms() {
        assert_eq!(argb_from_hex("#6750a4"), Some(0xFF67_50A4));
        assert_eq!(argb_from_hex("6750A4"), Some(0xFF67_50A4));
        assert_eq!(argb_from_hex("  #6750a4  "), Some(0xFF67_50A4));
        assert_eq!(argb_from_hex("0x6750a4"), Some(0xFF67_50A4));
        assert_eq!(argb_from_hex("0X6750A4"), Some(0xFF67_50A4));
        assert_eq!(argb_from_hex("#806750a4"), Some(0x8067_50A4));
        assert_eq!(argb_from_hex("806750a4"), Some(0x8067_50A4));
    }

    #[test]
    fn argb_from_hex_rejects_malformed_input() {
        for bad in [
            "", "#", "0x", "#fff", "#gggggg", "#12345", "#1234567", "6750a4zz", "#+6750a",
        ] {
            assert_eq!(argb_from_hex(bad), None, "expected None for {bad:?}");
        }
    }

    #[test]
    fn empty_and_zero_sized_inputs_return_none() {
        assert_eq!(dominant_seed_rgba(0, 0, &[]), None);
        assert_eq!(dominant_seed_rgba(16, 16, &[]), None);
        assert_eq!(dominant_seed_rgba(0, 16, &[255, 0, 0, 255]), None);
        assert_eq!(dominant_seed_rgba(16, 0, &[255, 0, 0, 255]), None);
        assert_eq!(dominant_seed_rgba(1, 1, &[]), None);
    }

    #[test]
    fn truncated_and_oversized_buffers_do_not_panic() {
        // Declared 4x4 but only one red pixel is present: clamp to what exists.
        let rgba = [255u8, 0, 0, 255];
        assert_eq!(
            dominant_seed_rgba(4, 4, &rgba),
            Some(argb_from_rgb(255, 0, 0))
        );
        // Trailing bytes beyond width*height are ignored.
        let rgba = [0u8, 0, 255, 255, 0, 0, 255, 255, 9, 9, 9, 9];
        assert_eq!(
            dominant_seed_rgba(2, 1, &rgba),
            Some(argb_from_rgb(0, 0, 255))
        );
        // Non-multiple-of-four buffer: leftover bytes are ignored.
        assert_eq!(
            dominant_seed_rgba(8, 8, &[1, 2, 3, 255, 7]),
            Some(0xFF01_0203)
        );
    }

    #[test]
    fn all_transparent_pixels_return_none() {
        let rgba = image(8, 8, |_, _| [200, 100, 50, 0]);
        assert_eq!(dominant_seed_rgba(8, 8, &rgba), None);
        let rgba = image(8, 8, |_, _| [200, 100, 50, ALPHA_CUTOFF - 1]);
        assert_eq!(dominant_seed_rgba(8, 8, &rgba), None);
    }

    #[test]
    fn alpha_at_cutoff_is_included() {
        let rgba = image(4, 4, |_, _| [10, 20, 30, ALPHA_CUTOFF]);
        assert_eq!(
            dominant_seed_rgba(4, 4, &rgba),
            Some(argb_from_rgb(10, 20, 30))
        );
    }

    #[test]
    fn transparent_pixels_are_skipped_not_averaged() {
        // Half transparent bright green, half opaque red: the seed must be red.
        let rgba = image(4, 2, |x, _| {
            if x < 2 {
                [0, 255, 0, 0]
            } else {
                [255, 0, 0, 255]
            }
        });
        assert_eq!(
            dominant_seed_rgba(4, 2, &rgba),
            Some(argb_from_rgb(255, 0, 0))
        );
    }

    #[test]
    fn solid_color_returns_exact_color() {
        for rgb in [
            (18u8, 52u8, 86u8),
            (255, 255, 255),
            (0, 0, 0),
            (232, 96, 42),
        ] {
            let rgba = image(32, 32, |_, _| [rgb.0, rgb.1, rgb.2, 255]);
            assert_eq!(
                dominant_seed_rgba(32, 32, &rgba),
                Some(argb_from_rgb(rgb.0, rgb.1, rgb.2))
            );
        }
    }

    #[test]
    fn population_wins_between_two_vivid_colors() {
        // 70% orange, 30% purple.
        let rgba = image(10, 10, |x, y| {
            if (y * 10 + x) % 10 < 7 {
                [255, 128, 0, 255]
            } else {
                [128, 0, 255, 255]
            }
        });
        let seed = dominant_seed_rgba(10, 10, &rgba);
        let Some(seed) = seed else {
            panic!("expected a seed for a colorful image");
        };
        let (r, g, b) = rgb_from_argb(seed);
        assert!(
            r > 200 && g > 80 && b < 60,
            "expected orange-dominant seed, got {seed:#010x}"
        );
    }

    #[test]
    fn chroma_wins_over_a_larger_achromatic_field() {
        // 60% neutral gray, 40% vivid teal: gray is filtered out by the scorer.
        let rgba = image(10, 10, |x, y| {
            if (y * 10 + x) % 10 < 6 {
                [128, 128, 128, 255]
            } else {
                [0, 170, 170, 255]
            }
        });
        let seed = dominant_seed_rgba(10, 10, &rgba);
        let Some(seed) = seed else {
            panic!("expected a seed for a teal + gray image");
        };
        let (r, g, b) = rgb_from_argb(seed);
        assert!(
            r < 80 && g > 110 && b > 110,
            "expected teal seed, got {seed:#010x}"
        );
    }

    #[test]
    fn grayscale_image_falls_back_to_average_color() {
        // Top half 0x20, bottom half 0x80 -> average 0x50.
        let rgba = image(40, 40, |_, y| {
            if y < 20 {
                [0x20, 0x20, 0x20, 255]
            } else {
                [0x80, 0x80, 0x80, 255]
            }
        });
        assert_eq!(
            dominant_seed_rgba(40, 40, &rgba),
            Some(argb_from_rgb(0x50, 0x50, 0x50))
        );
    }

    #[test]
    fn grayscale_fallback_is_population_weighted() {
        // 3/4 at 0x10, 1/4 at 0x90 -> (3*16 + 144) / 4 = 48 = 0x30.
        let rgba = image(8, 8, |x, y| {
            let dark = y < 6 || x < 4 && y < 7;
            let value = if dark { 0x10 } else { 0x90 };
            [value, value, value, 255]
        });
        // Rows 0..5 (48 px) dark; row 6 dark for x<4 (4 px); row 7 bright (8 px);
        // row 6 bright for x>=4 (4 px) -> 52 dark, 12 bright -> (52*16+12*144)/64 = 40 = 0x28.
        let expected = ((52u32 * 0x10 + 12 * 0x90 + 32) / 64) as u8;
        assert_eq!(
            dominant_seed_rgba(8, 8, &rgba),
            Some(argb_from_rgb(expected, expected, expected))
        );
    }

    #[test]
    fn extraction_is_deterministic() {
        // A noisy multi-hue image forces the k-means path (non-trivial clusters).
        let rgba = image(64, 48, |x, y| {
            let r = ((x * 7 + y * 3) % 256) as u8;
            let g = ((x * 5 + y * 11 + 40) % 256) as u8;
            let b = ((x * 13 + y * 2 + 90) % 256) as u8;
            [r, g, b, 255]
        });
        let first = dominant_seed_rgba(64, 48, &rgba);
        let second = dominant_seed_rgba(64, 48, &rgba);
        assert!(first.is_some());
        assert_eq!(first, second);
    }

    #[test]
    fn large_image_sampling_is_deterministic_and_bounded() {
        // 512x512 = 262 144 pixels > MAX_SAMPLES, so the stride path runs.
        let rgba = image(512, 512, |x, y| {
            if (x / 64 + y / 64) % 2 == 0 {
                [220, 40, 40, 255]
            } else {
                [40, 60, 220, 255]
            }
        });
        let first = dominant_seed_rgba(512, 512, &rgba);
        let second = dominant_seed_rgba(512, 512, &rgba);
        assert!(first.is_some());
        assert_eq!(first, second);
        // Equal areas of red and blue: either vivid color is a valid outcome,
        // but it must be one of the two, not a blend.
        let Some(seed) = first else {
            panic!("expected a seed");
        };
        let (r, _, b) = rgb_from_argb(seed);
        assert!(
            (r > 150 && b < 100) || (b > 150 && r < 100),
            "expected a red or blue seed, got {seed:#010x}"
        );
    }

    #[test]
    fn huge_declared_dimensions_do_not_overflow() {
        // Declared dimensions overflow usize on 32-bit targets and multiply to
        // a huge number on 64-bit; only the supplied pixels may be read.
        let rgba = image(2, 2, |_, _| [0, 128, 255, 255]);
        let seed = dominant_seed_rgba(u32::MAX, u32::MAX, &rgba);
        assert_eq!(seed, Some(argb_from_rgb(0, 128, 255)));
    }
}
