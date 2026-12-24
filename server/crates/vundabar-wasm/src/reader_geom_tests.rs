use super::*;
use serde_json::Value;

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{what}: expected {expected}, got {actual}"
    );
}

#[test]
fn reading_direction_helpers() {
    assert!(ReadingDirection::from_rtl(true).is_rtl());
    assert!(!ReadingDirection::from_rtl(false).is_rtl());
    assert_eq!(ReadingDirection::from_rtl(true), ReadingDirection::Rtl);
    assert_eq!(ReadingDirection::from_rtl(false), ReadingDirection::Ltr);
}

#[test]
fn clamp_page_bounds() {
    assert_eq!(clamp_page(0, 0), 0);
    assert_eq!(clamp_page(5, 0), 0);
    assert_eq!(clamp_page(0, 1), 0);
    assert_eq!(clamp_page(3, 5), 3);
    assert_eq!(clamp_page(4, 5), 4);
    assert_eq!(clamp_page(5, 5), 4);
    assert_eq!(clamp_page(u32::MAX, 7), 6);
}

#[test]
fn ltr_track_translation_is_negative_stride() {
    // content 600 + gap 40 = 640 stride.
    assert_eq!(page_translate_x(0, 10, 600.0, 40.0, false), 0.0);
    assert_eq!(page_translate_x(1, 10, 600.0, 40.0, false), -640.0);
    assert_eq!(page_translate_x(3, 10, 600.0, 40.0, false), -1920.0);
    assert_eq!(page_translate_x(9, 10, 600.0, 40.0, false), -5760.0);
}

#[test]
fn rtl_track_translation_is_positive_stride() {
    assert_eq!(page_translate_x(0, 10, 600.0, 40.0, true), 0.0);
    assert_eq!(page_translate_x(1, 10, 600.0, 40.0, true), 640.0);
    assert_eq!(page_translate_x(3, 10, 600.0, 40.0, true), 1920.0);
    assert_eq!(page_translate_x(9, 10, 600.0, 40.0, true), 5760.0);
}

#[test]
fn track_translation_clamps_and_handles_empty_books() {
    // Page past the end clamps to the last page (index 9).
    assert_eq!(page_translate_x(99, 10, 600.0, 40.0, false), -5760.0);
    assert_eq!(page_translate_x(99, 10, 600.0, 40.0, true), 5760.0);
    // Empty book: always 0.0, never -0.0 / NaN.
    let zero = page_translate_x(3, 0, 600.0, 40.0, false);
    assert_eq!(zero, 0.0);
    assert!(zero.is_sign_positive());
    // Degenerate geometry: zero width/gap -> 0.0; non-finite -> 0.0.
    assert_eq!(page_translate_x(4, 10, 0.0, 0.0, false), 0.0);
    assert_eq!(page_translate_x(4, 10, f64::NAN, f64::INFINITY, true), 0.0);
    assert_eq!(page_translate_x(4, 10, -100.0, -10.0, false), 0.0);
    // Positive gap alone still advances by the gap.
    assert_eq!(page_translate_x(2, 5, 0.0, 30.0, false), -60.0);
}

#[test]
fn page_count_estimate_latin_and_cjk() {
    // 600x800, 20px text, 1.5 line-height: 26 lines/page.
    // Latin avg 0.5em -> 60 chars/line -> 1560 chars/page.
    assert_eq!(page_count_estimate(10_000, 600.0, 800.0, 20.0, 1.5, 0.5), 7);
    assert_eq!(page_count_estimate(1_560, 600.0, 800.0, 20.0, 1.5, 0.5), 1);
    assert_eq!(page_count_estimate(1_561, 600.0, 800.0, 20.0, 1.5, 0.5), 2);
    assert_eq!(page_count_estimate(3_120, 600.0, 800.0, 20.0, 1.5, 0.5), 2);
    // CJK avg 1.0em -> 30 chars/line -> 780 chars/page.
    assert_eq!(
        page_count_estimate(10_000, 600.0, 800.0, 20.0, 1.5, 1.0),
        13
    );
    assert_eq!(page_count_estimate(780, 600.0, 800.0, 20.0, 1.5, 1.0), 1);
}

#[test]
fn page_count_estimate_line_height_is_a_multiplier() {
    // 800 / (20 * 1.0) = 40 lines; 800 / (20 * 2.0) = 20 lines.
    let tight = page_count_estimate(10_000, 600.0, 800.0, 20.0, 1.0, 0.5);
    let loose = page_count_estimate(10_000, 600.0, 800.0, 20.0, 2.0, 0.5);
    assert_eq!(tight, 5); // 40 * 60 = 2400/page -> ceil(10000/2400) = 5
    assert_eq!(loose, 9); // 20 * 60 = 1200/page -> ceil(10000/1200) = 9
    assert!(loose > tight);
}

#[test]
fn page_count_estimate_empty_chapter_is_one_page() {
    assert_eq!(page_count_estimate(0, 600.0, 800.0, 20.0, 1.5, 0.5), 1);
    assert_eq!(page_count_estimate(0, 0.0, 0.0, 0.0, 0.0, 0.0), 1);
}

#[test]
fn page_count_estimate_survives_degenerate_typography() {
    // Zero width/height -> 1 char per line, 1 line per page -> one page
    // per character (deterministic, no division by zero).
    assert_eq!(page_count_estimate(100, 0.0, 0.0, 0.0, 0.0, 0.0), 100);
    // Zero font size falls back to 16px: 600/(16*0.5)=75 chars/line,
    // 800/(16*1.5)=33 lines/page -> 2475 chars/page -> 10000 -> 5 pages.
    assert_eq!(page_count_estimate(10_000, 600.0, 800.0, 0.0, 0.0, 0.0), 5);
    // Negative / NaN inputs are sanitized, never NaN/panic.
    let pages = page_count_estimate(50_000, f64::NAN, -10.0, -5.0, f64::NAN, f64::NAN);
    assert!(pages >= 1);
    // Huge char count saturates instead of overflowing.
    let pages = page_count_estimate(u32::MAX, 1.0, 1.0, 1.0, 1.0, 4.0);
    assert!(pages >= 1);
}

#[test]
fn pages_from_track_width_matches_multicol_geometry() {
    // content 600, gap 40: n pages -> n*600 + (n-1)*40.
    assert_eq!(pages_from_track_width(600.0, 600.0, 40.0), 1);
    assert_eq!(pages_from_track_width(1240.0, 600.0, 40.0), 2);
    assert_eq!(pages_from_track_width(1880.0, 600.0, 40.0), 3);
    assert_eq!(pages_from_track_width(3160.0, 600.0, 40.0), 5);
    // A trailing gap or sub-pixel report still rounds to the same count.
    assert_eq!(pages_from_track_width(1920.0, 600.0, 40.0), 3);
    assert_eq!(pages_from_track_width(1880.4, 600.0, 40.0), 3);
    assert_eq!(pages_from_track_width(1879.6, 600.0, 40.0), 3);
    // A sliver of an extra column counts as a page.
    assert_eq!(pages_from_track_width(1921.0, 600.0, 40.0), 3);
    assert_eq!(pages_from_track_width(2241.0, 600.0, 40.0), 4);
}

#[test]
fn pages_from_track_width_degenerate_inputs_return_one() {
    assert_eq!(pages_from_track_width(0.0, 600.0, 40.0), 1);
    assert_eq!(pages_from_track_width(-50.0, 600.0, 40.0), 1);
    assert_eq!(pages_from_track_width(f64::NAN, 600.0, 40.0), 1);
    assert_eq!(pages_from_track_width(1880.0, 0.0, 40.0), 1);
    assert_eq!(pages_from_track_width(1880.0, -600.0, 40.0), 1);
    assert_eq!(pages_from_track_width(1880.0, f64::NAN, 40.0), 1);
    // Huge track widths saturate rather than wrap.
    assert_eq!(pages_from_track_width(f64::INFINITY, 600.0, 40.0), 1);
    assert!(pages_from_track_width(1e300, 600.0, 40.0) > 1);
}

#[test]
fn reflow_config_defaults_and_helpers() {
    let cfg = ReflowConfig::default();
    assert_eq!(cfg.direction, ReadingDirection::Ltr);
    assert_eq!(cfg.track_stride(), 688.0); // 640 + 48
    assert_close(cfg.line_height_px(), 28.8, "line_height_px");
    // 800 / 28.8 = 27.77 -> 27 lines.
    assert_eq!(cfg.lines_per_page(), 27);
    // 640 / (18 * 0.5) = 71.11 -> 71 chars.
    assert_eq!(cfg.chars_per_line(0.5), 71);
    // 27 * 71 = 1917 chars/page -> ceil(100000 / 1917) = 53 pages.
    assert_eq!(cfg.estimate_page_count(100_000, 0.5), 53);
    assert_eq!(cfg.translate_x(2, 10), -1376.0); // 2 * 688
    // RTL config flips the translation sign.
    let rtl = ReflowConfig {
        direction: ReadingDirection::Rtl,
        ..cfg
    };
    assert_eq!(rtl.translate_x(2, 10), 1376.0);
    assert_eq!(rtl.translate_x(0, 10), 0.0);
}

#[test]
fn reflow_config_sanitizes_degenerate_values() {
    let cfg = ReflowConfig {
        content_width: 0.0,
        content_height: 0.0,
        font_size: 0.0,
        line_height: 0.0,
        column_gap: -20.0,
        direction: ReadingDirection::Ltr,
    };
    assert_eq!(cfg.track_stride(), 0.0);
    assert_eq!(cfg.translate_x(3, 5), 0.0);
    // Lines/chars clamp to at least one; estimate reflects 1 char/page.
    assert_eq!(cfg.lines_per_page(), 1);
    assert_eq!(cfg.chars_per_line(0.5), 1);
    assert_eq!(cfg.estimate_page_count(12, 0.5), 12);
    // NaN font size falls back to defaults instead of poisoning the math.
    let cfg = ReflowConfig {
        font_size: f64::NAN,
        line_height: f64::NAN,
        ..ReflowConfig::default()
    };
    assert!(cfg.line_height_px().is_finite());
    assert!(cfg.lines_per_page() >= 1);
}

#[test]
fn webtoon_total_height_sums_pages_and_gaps() {
    // 800 + 1200 + 600 + 2 gaps of 8 = 2616.
    assert_eq!(webtoon_total_height(&[800.0, 1200.0, 600.0], 8.0), 2616.0);
    assert_eq!(webtoon_total_height(&[800.0], 8.0), 800.0);
    assert_eq!(webtoon_total_height(&[], 8.0), 0.0);
    // Negative/NaN heights and gaps sanitize to 0.
    assert_eq!(webtoon_total_height(&[-10.0, f64::NAN, 50.0], -4.0), 50.0);
}

#[test]
fn webtoon_page_at_scroll_uses_the_viewport_centre() {
    let heights = [800.0, 1200.0, 600.0];
    // Strip: page 0 [0,800), gap [800,808), page 1 [808,2008),
    // gap [2008,2016), page 2 [2016,2616).
    assert_eq!(webtoon_page_at_scroll(0.0, 600.0, &heights, 8.0), 0);
    assert_eq!(webtoon_page_at_scroll(200.0, 600.0, &heights, 8.0), 0);
    // centre 500 -> page 0; centre 800.1 -> page 1.
    assert_eq!(webtoon_page_at_scroll(500.0, 600.0, &heights, 8.0), 1);
    assert_eq!(webtoon_page_at_scroll(800.0, 600.0, &heights, 8.0), 1);
    assert_eq!(webtoon_page_at_scroll(1600.0, 600.0, &heights, 8.0), 1);
    // centre 2100 -> page 2.
    assert_eq!(webtoon_page_at_scroll(1800.0, 600.0, &heights, 8.0), 2);
    // Overscrolled past the end clamps to the last page.
    assert_eq!(webtoon_page_at_scroll(50_000.0, 600.0, &heights, 8.0), 2);
    // Negative / NaN scroll falls back to the top.
    assert_eq!(webtoon_page_at_scroll(-400.0, 600.0, &heights, 8.0), 0);
    assert_eq!(webtoon_page_at_scroll(f64::NAN, 600.0, &heights, 8.0), 0);
    // Empty strip -> 0.
    assert_eq!(webtoon_page_at_scroll(100.0, 600.0, &[], 8.0), 0);
}

#[test]
fn webtoon_page_at_scroll_boundary_and_zero_height_cases() {
    // Zero viewport: the page at scroll_top itself.
    let heights = [800.0, 1200.0];
    assert_eq!(webtoon_page_at_scroll(0.0, 0.0, &heights, 8.0), 0);
    assert_eq!(webtoon_page_at_scroll(800.0, 0.0, &heights, 8.0), 1);
    assert_eq!(webtoon_page_at_scroll(807.9, 0.0, &heights, 8.0), 1);
    // Leading zero-height pages are skipped in favour of the visible one.
    assert_eq!(webtoon_page_at_scroll(0.0, 0.0, &[0.0, 0.0, 800.0], 0.0), 2);
    assert_eq!(
        webtoon_page_at_scroll(0.0, 600.0, &[0.0, 0.0, 800.0], 0.0),
        2
    );
    // Trailing zero-height pages still clamp to the last index.
    assert_eq!(webtoon_page_at_scroll(5000.0, 600.0, &[800.0, 0.0], 8.0), 1);
    // All-zero strip -> last page.
    assert_eq!(webtoon_page_at_scroll(0.0, 0.0, &[0.0, 0.0], 0.0), 1);
}

#[test]
fn webtoon_scroll_for_page_returns_page_tops() {
    let heights = [800.0, 1200.0, 600.0];
    assert_eq!(webtoon_scroll_for_page(0, &heights, 8.0), 0.0);
    assert_eq!(webtoon_scroll_for_page(1, &heights, 8.0), 808.0);
    assert_eq!(webtoon_scroll_for_page(2, &heights, 8.0), 2016.0);
    // Out-of-range clamps to the last page top.
    assert_eq!(webtoon_scroll_for_page(99, &heights, 8.0), 2016.0);
    // Empty strip -> 0.0.
    assert_eq!(webtoon_scroll_for_page(3, &[], 8.0), 0.0);
    // Single page starts at 0.
    assert_eq!(webtoon_scroll_for_page(0, &[640.0], 8.0), 0.0);
    // Two pages: second starts at height0 + gap.
    assert_eq!(webtoon_scroll_for_page(1, &[100.0, 200.0], 10.0), 110.0);
    // Degenerate values sanitize.
    assert_eq!(
        webtoon_scroll_for_page(2, &[0.0, f64::NAN, 0.0], f64::NAN),
        0.0
    );
}

#[test]
fn webtoon_progress_clamps_the_scrollable_range() {
    // total 2616, viewport 600 -> max scroll 2016.
    assert_eq!(webtoon_progress(0.0, 600.0, 2616.0), 0.0);
    assert_close(webtoon_progress(1008.0, 600.0, 2616.0), 0.5, "halfway");
    assert_eq!(webtoon_progress(2016.0, 600.0, 2616.0), 1.0);
    assert_eq!(webtoon_progress(5000.0, 600.0, 2616.0), 1.0);
    assert_eq!(webtoon_progress(-50.0, 600.0, 2616.0), 0.0);
    assert_eq!(webtoon_progress(f64::NAN, 600.0, 2616.0), 0.0);
    // Content fits in the viewport -> no scrollable range -> 0.0.
    assert_eq!(webtoon_progress(0.0, 600.0, 500.0), 0.0);
    assert_eq!(webtoon_progress(0.0, 600.0, 600.0), 0.0);
    // Zero-height viewport: the whole total is scrollable.
    assert_close(webtoon_progress(250.0, 0.0, 1000.0), 0.25, "no viewport");
    // Degenerate sizes.
    assert_eq!(webtoon_progress(10.0, 600.0, 0.0), 0.0);
    assert_eq!(webtoon_progress(10.0, 600.0, f64::NAN), 0.0);
}

#[test]
fn fit_scale_contain_and_cover() {
    // Portrait page 1000x1500 in 800x600 viewport.
    assert_close(
        fit_scale(1000.0, 1500.0, 800.0, 600.0, false),
        0.4,
        "contain",
    );
    assert_close(fit_scale(1000.0, 1500.0, 800.0, 600.0, true), 0.8, "cover");
    // Wide page 1500x1000 in 800x600 viewport: width is the constraint.
    assert_close(
        fit_scale(1500.0, 1000.0, 800.0, 600.0, false),
        800.0 / 1500.0,
        "wide contain",
    );
    assert_close(
        fit_scale(1500.0, 1000.0, 800.0, 600.0, true),
        0.6,
        "wide cover",
    );
    // Tall page 600x1000 in 800x600.
    assert_close(
        fit_scale(600.0, 1000.0, 800.0, 600.0, false),
        0.6,
        "tall contain",
    );
    assert_close(
        fit_scale(600.0, 1000.0, 800.0, 600.0, true),
        800.0 / 600.0,
        "tall cover",
    );
    // Square page: contain bounded by height, cover by width.
    assert_close(
        fit_scale(500.0, 500.0, 800.0, 600.0, false),
        1.2,
        "square contain",
    );
    assert_close(
        fit_scale(500.0, 500.0, 800.0, 600.0, true),
        1.6,
        "square cover",
    );
    // Upscaling is allowed: a 100x100 image fills 800x600.
    assert_close(
        fit_scale(100.0, 100.0, 800.0, 600.0, false),
        6.0,
        "upscale contain",
    );
    assert_close(
        fit_scale(100.0, 100.0, 800.0, 600.0, true),
        8.0,
        "upscale cover",
    );
}

#[test]
fn fit_scale_degenerate_geometry_returns_one() {
    for (mw, mh, vw, vh) in [
        (0.0, 100.0, 800.0, 600.0),
        (100.0, 0.0, 800.0, 600.0),
        (100.0, 100.0, 0.0, 600.0),
        (100.0, 100.0, 800.0, 0.0),
        (-100.0, 100.0, 800.0, 600.0),
        (f64::NAN, 100.0, 800.0, 600.0),
        (100.0, 100.0, f64::INFINITY, 600.0),
    ] {
        assert_eq!(
            fit_scale(mw, mh, vw, vh, false),
            1.0,
            "contain {mw}x{mh} in {vw}x{vh}"
        );
        assert_eq!(
            fit_scale(mw, mh, vw, vh, true),
            1.0,
            "cover {mw}x{mh} in {vw}x{vh}"
        );
    }
}

#[test]
fn clamp_zoom_bounds_and_fallbacks() {
    assert_eq!(clamp_zoom(0.25, 1.0, 5.0), 1.0);
    assert_eq!(clamp_zoom(0.999, 1.0, 5.0), 1.0);
    assert_eq!(clamp_zoom(1.0, 1.0, 5.0), 1.0);
    assert_eq!(clamp_zoom(2.5, 1.0, 5.0), 2.5);
    assert_eq!(clamp_zoom(5.0, 1.0, 5.0), 5.0);
    assert_eq!(clamp_zoom(5.001, 1.0, 5.0), 5.0);
    assert_eq!(clamp_zoom(1e9, 1.0, 5.0), 5.0);
    assert_eq!(clamp_zoom(f64::NAN, 1.0, 5.0), 1.0);
    assert_eq!(clamp_zoom(f64::INFINITY, 1.0, 5.0), 1.0);
    assert_eq!(clamp_zoom(f64::NEG_INFINITY, 2.0, 4.0), 2.0);
    // Degenerate bounds: non-positive min -> DEFAULT_MIN_ZOOM (1.0).
    assert_eq!(clamp_zoom(0.5, 0.0, 5.0), 1.0);
    assert_eq!(clamp_zoom(3.0, 0.0, 5.0), 3.0);
    assert_eq!(clamp_zoom(3.0, f64::NAN, 5.0), 3.0);
    // max below min -> raised to min, so the result is the min.
    assert_eq!(clamp_zoom(2.0, 3.0, 1.0), 3.0);
    assert_eq!(clamp_zoom(2.0, 3.0, f64::NAN), 3.0);
    // min above max: min wins, max is raised.
    assert_eq!(clamp_zoom(9.0, 2.0, 1.0), 2.0);
}

#[test]
fn spread_ltr_cover_single() {
    let dir = ReadingDirection::Ltr;
    // 6 pages: [0], [1,2], [3,4], [5].
    let cases = [
        (0, Some(0), None),
        (1, Some(1), Some(2)),
        (2, Some(1), Some(2)),
        (3, Some(3), Some(4)),
        (4, Some(3), Some(4)),
        (5, Some(5), None),
        // Out-of-range clamps to the last page.
        (99, Some(5), None),
    ];
    for (page, left, right) in cases {
        let spread = spread_for_page(page, 6, dir, true);
        assert_eq!(spread, Spread { left, right }, "page {page}");
    }
    // 5 pages: [0], [1,2], [3,4] -> last pair is complete.
    assert_eq!(
        spread_for_page(4, 5, dir, true),
        Spread {
            left: Some(3),
            right: Some(4)
        }
    );
    // 1 page: just the cover.
    assert_eq!(
        spread_for_page(0, 1, dir, true),
        Spread {
            left: Some(0),
            right: None
        }
    );
    // 2 pages: cover alone, second alone.
    assert_eq!(
        spread_for_page(1, 2, dir, true),
        Spread {
            left: Some(1),
            right: None
        }
    );
}

#[test]
fn spread_rtl_puts_the_reading_first_page_on_the_right() {
    let dir = ReadingDirection::Rtl;
    // 6 pages: [0], [1,2], [3,4], [5]; first page of each spread is right.
    let cases = [
        (0, None, Some(0)),
        (1, Some(2), Some(1)),
        (2, Some(2), Some(1)),
        (3, Some(4), Some(3)),
        (4, Some(4), Some(3)),
        (5, None, Some(5)),
        (99, None, Some(5)),
    ];
    for (page, left, right) in cases {
        let spread = spread_for_page(page, 6, dir, true);
        assert_eq!(spread, Spread { left, right }, "page {page}");
    }
    // 5 pages: [0], [1,2], [3,4]; second page in reading order is left.
    assert_eq!(
        spread_for_page(3, 5, dir, true),
        Spread {
            left: Some(4),
            right: Some(3)
        }
    );
    // 1 page sits on the right in RTL.
    assert_eq!(
        spread_for_page(0, 1, dir, true),
        Spread {
            left: None,
            right: Some(0)
        }
    );
}

#[test]
fn spread_without_cover_single_pairs_from_page_zero() {
    let ltr = ReadingDirection::Ltr;
    let rtl = ReadingDirection::Rtl;
    // 5 pages: [0,1], [2,3], [4].
    for (page, left, right) in [
        (0, Some(0), Some(1)),
        (1, Some(0), Some(1)),
        (2, Some(2), Some(3)),
        (3, Some(2), Some(3)),
        (4, Some(4), None),
        (99, Some(4), None),
    ] {
        assert_eq!(
            spread_for_page(page, 5, ltr, false),
            Spread { left, right },
            "ltr page {page}"
        );
    }
    // RTL: [1,0], [3,2], [4] on the right.
    for (page, left, right) in [
        (0, Some(1), Some(0)),
        (1, Some(1), Some(0)),
        (2, Some(3), Some(2)),
        (3, Some(3), Some(2)),
        (4, None, Some(4)),
    ] {
        assert_eq!(
            spread_for_page(page, 5, rtl, false),
            Spread { left, right },
            "rtl page {page}"
        );
    }
    // 2 pages: one full spread.
    assert_eq!(
        spread_for_page(1, 2, ltr, false),
        Spread {
            left: Some(0),
            right: Some(1)
        }
    );
    // 3 pages: pair + lone final page.
    assert_eq!(
        spread_for_page(2, 3, ltr, false),
        Spread {
            left: Some(2),
            right: None
        }
    );
    // 1 page.
    assert_eq!(
        spread_for_page(0, 1, rtl, false),
        Spread {
            left: None,
            right: Some(0)
        }
    );
}

#[test]
fn spread_empty_book_has_no_slots() {
    for dir in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
        for cover_single in [true, false] {
            assert_eq!(
                spread_for_page(0, 0, dir, cover_single),
                Spread {
                    left: None,
                    right: None
                }
            );
            assert_eq!(
                spread_for_page(42, 0, dir, cover_single),
                Spread {
                    left: None,
                    right: None
                }
            );
        }
    }
}

#[test]
fn spread_json_encodes_left_and_right_slots() {
    let value: Value = match serde_json::from_str(&spread_json(1, 6, true, true)) {
        Ok(value) => value,
        Err(err) => panic!("spread_json produced invalid JSON: {err}"),
    };
    assert_eq!(value.get("left").and_then(Value::as_u64), Some(2));
    assert_eq!(value.get("right").and_then(Value::as_u64), Some(1));

    // Lone pages serialize the empty slot as JSON null.
    let value: Value = match serde_json::from_str(&spread_json(0, 6, false, true)) {
        Ok(value) => value,
        Err(err) => panic!("spread_json produced invalid JSON: {err}"),
    };
    assert_eq!(value.get("left").and_then(Value::as_u64), Some(0));
    assert!(value.get("right").is_some_and(Value::is_null));

    // Empty book: both slots null, exactly two keys.
    let value: Value = match serde_json::from_str(&spread_json(0, 0, false, false)) {
        Ok(value) => value,
        Err(err) => panic!("spread_json produced invalid JSON: {err}"),
    };
    let object = match value.as_object() {
        Some(object) => object,
        None => panic!("spread_json must be a JSON object"),
    };
    assert_eq!(object.len(), 2);
    assert!(value.get("left").is_some_and(Value::is_null));
    assert!(value.get("right").is_some_and(Value::is_null));
}

#[test]
fn spread_for_page_never_panics_over_a_page_sweep() {
    for page_count in 0..=40 {
        for page_index in 0..=45 {
            for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
                for cover_single in [true, false] {
                    let spread = spread_for_page(page_index, page_count, direction, cover_single);
                    if page_count == 0 {
                        assert_eq!(spread.left, None);
                        assert_eq!(spread.right, None);
                        continue;
                    }
                    // Every non-empty slot is a valid in-range page index.
                    for slot in [spread.left, spread.right].into_iter().flatten() {
                        assert!(slot < page_count, "page {slot} out of {page_count}");
                    }
                    // At least one slot is populated and no page repeats.
                    assert!(spread.left.is_some() || spread.right.is_some());
                    assert_ne!(spread.left, spread.right);
                    // The requested page always appears in its own spread.
                    let clamped = clamp_page(page_index, page_count);
                    assert!(
                        spread.left == Some(clamped) || spread.right == Some(clamped),
                        "page {clamped} missing from spread {spread:?} (count {page_count})"
                    );
                }
            }
        }
    }
}
