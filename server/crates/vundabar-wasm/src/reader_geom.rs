//! Reader layout geometry for the Web Shell's reflowable novel reader and
//! fixed-page (manga / PDF) reader.
//!
//! Pure Rust: no DOM, no `wasm-bindgen`, compiled and unit-tested on the host
//! and re-exported from [`crate`] for `wasm32` as `reader_*` functions.
//!
//! # Reading direction
//!
//! [`ReadingDirection::Ltr`] / [`ReadingDirection::Rtl`] drive page-track
//! translation and dual-page spread placement. The WASM boundary takes a plain
//! `rtl: bool` (`true` = right-to-left, manga style).
//!
//! # Reflowable pagination (CSS multi-column novels)
//!
//! The novel reader lays a chapter out as a native CSS multi-column track: one
//! column (page) of `content_width` CSS px, `column_gap` px between columns.
//! The track is translated rather than repaginated on page turns:
//!
//! * **LTR** — column `p` starts at `p * (content_width + column_gap)` in the
//!   track, so the track moves **left**: `translateX = -p * stride`.
//! * **RTL** — the track is laid out right-to-left (column `0` at its right
//!   edge), so advancing reveals columns to the left and the track moves
//!   **right**: `translateX = +p * stride`.
//!
//! [`ReflowConfig::translate_x`] / [`page_translate_x`] clamp `page_index` to
//! `0..page_count-1` (an empty book yields `0.0`). [`page_count_estimate`]
//! gives a deterministic pre-measurement guess from character count, content
//! box, font size, CSS `line_height` multiplier and average glyph width; once
//! the DOM is measured, [`pages_from_track_width`] converts the measured
//! multi-column `scrollWidth` into a page count.
//!
//! # Webtoon (continuous vertical) scroll
//!
//! Pages are stacked vertically with `gap` px between them and may have
//! arbitrary natural heights (`page_heights`, one entry per page, e.g. image
//! aspect height × column width). [`webtoon_total_height`],
//! [`webtoon_scroll_for_page`], [`webtoon_page_at_scroll`] and
//! [`webtoon_progress`] cover the scroll math. "Current page" means the page
//! containing the vertical centre of the viewport (`scroll_top + viewport / 2`),
//! clamped to the last page; gaps are attributed to the following page.
//! [`webtoon_progress`] is the fraction of the *scrollable range* travelled
//! (`0` at the top, `1` at the bottom, `0` when the content fits the viewport).
//!
//! # Fixed-page fit, zoom and spreads
//!
//! * [`fit_scale`] returns the CSS `transform: scale()` needed to fit a page
//!   image into the viewport: **contain** (`cover = false`, whole page visible)
//!   or **cover** (`cover = true`, fill the viewport and crop the overflow).
//!   Both may upscale; callers that want to avoid upscaling clamp the result
//!   with `min(1.0)`.
//! * [`clamp_zoom`] clamps an interactive zoom factor into `[min, max]`
//!   (recommended `1.0..=5.0`, [`DEFAULT_MIN_ZOOM`] / [`DEFAULT_MAX_ZOOM`]).
//! * [`spread_for_page`] resolves a dual-page spread into physical `left` and
//!   `right` slots. Reading order is left-to-right: `cover_single` keeps page
//!   `0` alone, then pairs are `(1,2), (3,4), …`; without it pairs are
//!   `(0,1), (2,3), …`. A lone final page stays alone. In RTL mode the
//!   reading-first page occupies the **right** slot, so a pair `(1,2)` becomes
//!   `left: 2, right: 1` and a lone page sits on the right.
//!
//! # Robustness
//!
//! Every helper sanitizes its inputs: non-finite/negative geometry becomes
//! `0` (or the documented fallback), dimensions are capped at `1e7` px, and
//! no division can produce `NaN`/`inf`. Functions are pure and deterministic
//! (no clocks, no randomness), and no helper panics for any input, including
//! empty page lists and zero sizes.

/// Fallback body font size (CSS px) when the caller supplies a degenerate value.
pub const DEFAULT_FONT_SIZE: f64 = 16.0;

/// Fallback CSS `line-height` multiplier when the caller supplies a degenerate value.
pub const DEFAULT_LINE_HEIGHT: f64 = 1.5;

/// Fallback average glyph width in `em` (proportional Latin text) when the
/// caller supplies a degenerate value. CJK callers should pass `~1.0`.
pub const DEFAULT_AVG_CHAR_WIDTH_EM: f64 = 0.5;

/// Recommended lower zoom bound for the fixed-page reader.
pub const DEFAULT_MIN_ZOOM: f64 = 1.0;

/// Recommended upper zoom bound for the fixed-page reader.
pub const DEFAULT_MAX_ZOOM: f64 = 5.0;

/// Upper bound (px) applied to every geometry input so sums stay finite.
const MAX_EXTENT: f64 = 10_000_000.0;

/// Cap on estimated characters per line / lines per page (prevents `u64`
/// overflow for absurd typography inputs).
const MAX_PER_PAGE_FACTOR: f64 = 100_000.0;

/// Page advance direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingDirection {
    /// Left-to-right (Western books, most comics).
    Ltr,
    /// Right-to-left (manga, traditional CJK books).
    Rtl,
}

impl ReadingDirection {
    /// Build a direction from the WASM-friendly `rtl` boolean.
    #[must_use]
    pub const fn from_rtl(rtl: bool) -> Self {
        if rtl { Self::Rtl } else { Self::Ltr }
    }

    /// `true` for [`ReadingDirection::Rtl`].
    #[must_use]
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }
}

/// Clamp `page_index` into `0..page_count`; an empty book (`page_count == 0`)
/// clamps to `0` so callers can still do arithmetic.
#[must_use]
pub fn clamp_page(page_index: u32, page_count: u32) -> u32 {
    if page_count == 0 {
        0
    } else {
        page_index.min(page_count - 1)
    }
}

/// Column-track `translateX` (CSS px) that brings `page_index` into view.
///
/// LTR returns `-page * (content_width + column_gap)`; RTL returns
/// `+page * (content_width + column_gap)`. The page index is clamped to
/// `0..page_count`; page `0` (or an empty book) always returns `0.0`.
///
/// ```
/// use vundabar_wasm::reader_geom::page_translate_x;
///
/// assert_eq!(page_translate_x(0, 10, 600.0, 40.0, false), 0.0);
/// assert_eq!(page_translate_x(2, 10, 600.0, 40.0, false), -1280.0);
/// assert_eq!(page_translate_x(2, 10, 600.0, 40.0, true), 1280.0);
/// assert_eq!(page_translate_x(99, 10, 600.0, 40.0, false), -5760.0);
/// ```
#[must_use]
pub fn page_translate_x(
    page_index: u32,
    page_count: u32,
    content_width: f64,
    column_gap: f64,
    rtl: bool,
) -> f64 {
    let stride = extent(content_width) + extent(column_gap);
    let page = clamp_page(page_index, page_count);
    let offset = f64::from(page) * stride;
    let signed = if rtl { offset } else { -offset };
    // Normalize -0.0 to 0.0 so page 0 is always a clean zero.
    if signed == 0.0 { 0.0 } else { signed }
}

/// Convert a measured multi-column track width (`scrollWidth` of the column
/// track) into a page count.
///
/// With one column per page and `column_gap` between pages, a track holding
/// `n` pages is `n * content_width + (n - 1) * column_gap` wide, so
/// `n = round((track_width + column_gap) / (content_width + column_gap))`.
/// Rounding tolerates sub-pixel `scrollWidth` reports and a trailing gap.
/// Degenerate inputs (`content_width <= 0`, non-finite/zero track) return `1`.
#[must_use]
pub fn pages_from_track_width(track_width: f64, content_width: f64, column_gap: f64) -> u32 {
    let width = extent(content_width);
    if width <= 0.0 || !track_width.is_finite() || track_width <= 0.0 {
        return 1;
    }
    let gap = extent(column_gap);
    let stride = width + gap;
    if stride <= 0.0 {
        return 1;
    }
    let pages = ((track_width.min(MAX_EXTENT * 1_000_000.0) + gap) / stride).round();
    if !pages.is_finite() || pages < 1.0 {
        1
    } else if pages >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        pages as u32
    }
}

/// Estimate how many paginated columns a chapter will occupy before the DOM is
/// measured.
///
/// * `total_chars` — character count of the chapter (UTF-16/Unicode scalar
///   count; CJK characters count as one wide glyph via `avg_char_width_em`).
/// * `content_width` / `content_height` — the CSS px box of one page column.
/// * `font_size` — body font size in CSS px.
/// * `line_height` — CSS `line-height` **multiplier** of `font_size`
///   (e.g. `1.6`, not pixels). Line height in px is `font_size * line_height`.
/// * `avg_char_width_em` — average glyph width in `em` (`~0.5` for
///   proportional Latin text, `~1.0` for CJK). Clamped to `0.05..=4.0`.
///
/// Returns at least `1` (an empty chapter still occupies one blank page).
/// Non-finite/non-positive sizes fall back to [`DEFAULT_FONT_SIZE`],
/// [`DEFAULT_LINE_HEIGHT`] and [`DEFAULT_AVG_CHAR_WIDTH_EM`]; a zero-sized box
/// degrades to one character per page rather than dividing by zero. This is a
/// deterministic *estimate*: use [`pages_from_track_width`] after measuring
/// the real DOM track for the authoritative count.
///
/// ```
/// use vundabar_wasm::reader_geom::page_count_estimate;
///
/// // 600x800 box, 20px text, 1.5 line-height, ~0.5em Latin glyphs:
/// // 26 lines x 60 chars = 1560 chars per page.
/// assert_eq!(page_count_estimate(10_000, 600.0, 800.0, 20.0, 1.5, 0.5), 7);
/// // Same text with full-width CJK glyphs needs roughly twice the pages.
/// assert_eq!(page_count_estimate(10_000, 600.0, 800.0, 20.0, 1.5, 1.0), 13);
/// assert_eq!(page_count_estimate(0, 600.0, 800.0, 20.0, 1.5, 0.5), 1);
/// ```
#[must_use]
pub fn page_count_estimate(
    total_chars: u32,
    content_width: f64,
    content_height: f64,
    font_size: f64,
    line_height: f64,
    avg_char_width_em: f64,
) -> u32 {
    let font_size = positive(font_size, DEFAULT_FONT_SIZE);
    let line_height = positive(line_height, DEFAULT_LINE_HEIGHT);
    let avg_char_width = positive(avg_char_width_em, DEFAULT_AVG_CHAR_WIDTH_EM).clamp(0.05, 4.0);
    let width = extent(content_width);
    let height = extent(content_height);

    let chars_per_line =
        ((width / (font_size * avg_char_width)).floor()).clamp(1.0, MAX_PER_PAGE_FACTOR) as u64;
    let lines_per_page =
        ((height / (font_size * line_height)).floor()).clamp(1.0, MAX_PER_PAGE_FACTOR) as u64;
    let chars_per_page = chars_per_line.saturating_mul(lines_per_page).max(1);

    let total = u64::from(total_chars);
    if total == 0 {
        return 1;
    }
    let pages = total.div_ceil(chars_per_page);
    if pages > u64::from(u32::MAX) {
        u32::MAX
    } else {
        pages as u32
    }
}

/// Reflowable novel-reader geometry inputs.
///
/// `line_height` is a CSS `line-height` multiplier of `font_size` (not px);
/// see [`page_count_estimate`] for the estimate policy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReflowConfig {
    /// Page column width in CSS px.
    pub content_width: f64,
    /// Page column height in CSS px.
    pub content_height: f64,
    /// Body font size in CSS px.
    pub font_size: f64,
    /// CSS `line-height` multiplier of `font_size`.
    pub line_height: f64,
    /// Gap between columns in CSS px.
    pub column_gap: f64,
    /// Reading / track-translation direction.
    pub direction: ReadingDirection,
}

impl Default for ReflowConfig {
    fn default() -> Self {
        Self {
            content_width: 640.0,
            content_height: 800.0,
            font_size: 18.0,
            line_height: 1.6,
            column_gap: 48.0,
            direction: ReadingDirection::Ltr,
        }
    }
}

impl ReflowConfig {
    /// Column advance (`content_width + column_gap`) in CSS px.
    #[must_use]
    pub fn track_stride(&self) -> f64 {
        extent(self.content_width) + extent(self.column_gap)
    }

    /// Line box height in CSS px (`font_size * line_height`, with fallbacks).
    #[must_use]
    pub fn line_height_px(&self) -> f64 {
        positive(self.font_size, DEFAULT_FONT_SIZE)
            * positive(self.line_height, DEFAULT_LINE_HEIGHT)
    }

    /// Whole lines that fit in one page column (at least `1`).
    #[must_use]
    pub fn lines_per_page(&self) -> u32 {
        ((extent(self.content_height) / self.line_height_px()).floor())
            .clamp(1.0, MAX_PER_PAGE_FACTOR) as u32
    }

    /// Whole average glyphs that fit on one line (at least `1`).
    #[must_use]
    pub fn chars_per_line(&self, avg_char_width_em: f64) -> u32 {
        let font_size = positive(self.font_size, DEFAULT_FONT_SIZE);
        let avg_char_width =
            positive(avg_char_width_em, DEFAULT_AVG_CHAR_WIDTH_EM).clamp(0.05, 4.0);
        ((extent(self.content_width) / (font_size * avg_char_width)).floor())
            .clamp(1.0, MAX_PER_PAGE_FACTOR) as u32
    }

    /// Estimated page count for `total_chars`; delegates to
    /// [`page_count_estimate`].
    #[must_use]
    pub fn estimate_page_count(&self, total_chars: u32, avg_char_width_em: f64) -> u32 {
        page_count_estimate(
            total_chars,
            self.content_width,
            self.content_height,
            self.font_size,
            self.line_height,
            avg_char_width_em,
        )
    }

    /// Column-track `translateX` for `page_index`; delegates to
    /// [`page_translate_x`].
    #[must_use]
    pub fn translate_x(&self, page_index: u32, page_count: u32) -> f64 {
        page_translate_x(
            page_index,
            page_count,
            self.content_width,
            self.column_gap,
            self.direction.is_rtl(),
        )
    }
}

/// Total height (CSS px) of a continuous webtoon strip holding `page_heights`
/// stacked with `gap` px between pages. Empty list -> `0.0`.
#[must_use]
pub fn webtoon_total_height(page_heights: &[f64], gap: f64) -> f64 {
    let gap = extent(gap);
    let mut total = 0.0;
    for (index, height) in page_heights.iter().enumerate() {
        if index > 0 {
            total += gap;
        }
        total += extent(*height);
    }
    total
}

/// Scroll offset (CSS px) of the top of `page_index` in a webtoon strip.
///
/// The index is clamped to the available pages and the returned offset is the
/// page's top edge (`sum of previous heights + gaps`). It is **not** clamped to
/// `maxScroll` because the viewport height is unknown here; callers should
/// clamp with `min(offset, total_height - viewport_height)` when scrolling.
/// An empty strip returns `0.0`.
#[must_use]
pub fn webtoon_scroll_for_page(page_index: u32, page_heights: &[f64], gap: f64) -> f64 {
    let Some(last) = page_heights.len().checked_sub(1) else {
        return 0.0;
    };
    let gap = extent(gap);
    let index = (page_index as usize).min(last);
    let mut offset = 0.0;
    for height in page_heights.iter().take(index) {
        offset += extent(*height) + gap;
    }
    if offset.is_finite() {
        offset.max(0.0)
    } else {
        0.0
    }
}

/// Index of the webtoon page containing the vertical centre of the viewport.
///
/// `focus = clamp(scroll_top, 0, ..) + max(viewport_height, 0) / 2`; the page
/// whose `[top, bottom)` span contains `focus` wins. Gaps between pages belong
/// to the following page; a focus past the last page (or inside trailing
/// zero-height pages) clamps to the last page. An empty strip returns `0`.
#[must_use]
pub fn webtoon_page_at_scroll(
    scroll_top: f64,
    viewport_height: f64,
    page_heights: &[f64],
    gap: f64,
) -> u32 {
    let Some(last) = page_heights.len().checked_sub(1) else {
        return 0;
    };
    let gap = extent(gap);
    let scroll = finite_non_negative(scroll_top);
    let viewport = extent(viewport_height);
    let focus = scroll + viewport * 0.5;

    let mut offset = 0.0;
    for (index, height) in page_heights.iter().enumerate() {
        let end = offset + extent(*height);
        if focus < end {
            return index_to_u32(index);
        }
        offset = end + gap;
    }
    index_to_u32(last)
}

/// Fraction (`0.0..=1.0`) of the scrollable range travelled.
///
/// `0.0` at the very top, `1.0` at the bottom (`scroll_top =
/// total_height - viewport_height`). When the content fits entirely in the
/// viewport there is no scrollable range, so the result is `0.0`. Non-finite
/// or negative scroll positions clamp to `0.0`; non-finite sizes to `0.0`.
#[must_use]
pub fn webtoon_progress(scroll_top: f64, viewport_height: f64, total_height: f64) -> f64 {
    let total = extent(total_height);
    let viewport = extent(viewport_height);
    let max_scroll = total - viewport;
    if max_scroll <= 0.0 {
        return 0.0;
    }
    let scroll = finite_non_negative(scroll_top);
    (scroll / max_scroll).clamp(0.0, 1.0)
}

/// CSS `scale()` to fit a `media_width × media_height` page image into a
/// `viewport_width × viewport_height` viewport.
///
/// * `cover == false` — **contain**: the whole page is visible
///   (`min(viewport_w / media_w, viewport_h / media_h)`).
/// * `cover == true` — **cover**: the viewport is filled and the overflowing
///   axis is cropped (`max(...)`).
///
/// Upscaling is allowed (small pages fill the viewport); apply `min(scale, 1.0)`
/// at the call site if the reader should never upscale. Degenerate geometry
/// (any non-positive/non-finite size) returns `1.0` so the page still renders.
///
/// ```
/// use vundabar_wasm::reader_geom::fit_scale;
///
/// // A 1000x1500 portrait page in an 800x600 viewport.
/// assert!((fit_scale(1000.0, 1500.0, 800.0, 600.0, false) - 0.4).abs() < 1e-9);
/// assert!((fit_scale(1000.0, 1500.0, 800.0, 600.0, true) - 0.8).abs() < 1e-9);
/// assert_eq!(fit_scale(0.0, 100.0, 800.0, 600.0, false), 1.0);
/// ```
#[must_use]
pub fn fit_scale(
    media_width: f64,
    media_height: f64,
    viewport_width: f64,
    viewport_height: f64,
    cover: bool,
) -> f64 {
    let media_width = extent(media_width);
    let media_height = extent(media_height);
    let viewport_width = extent(viewport_width);
    let viewport_height = extent(viewport_height);
    if media_width <= 0.0 || media_height <= 0.0 || viewport_width <= 0.0 || viewport_height <= 0.0
    {
        return 1.0;
    }
    let scale_x = viewport_width / media_width;
    let scale_y = viewport_height / media_height;
    let scale = if cover {
        scale_x.max(scale_y)
    } else {
        scale_x.min(scale_y)
    };
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Clamp an interactive zoom factor into `[min_zoom, max_zoom]` (absolute
/// CSS scale factors, e.g. `1.0..=5.0`; not relative multipliers).
///
/// Non-finite or non-positive `min_zoom` falls back to [`DEFAULT_MIN_ZOOM`];
/// a missing/too-small `max_zoom` is raised to `min_zoom`. Non-finite `zoom`
/// clamps to `min_zoom`.
///
/// ```
/// use vundabar_wasm::reader_geom::clamp_zoom;
///
/// assert_eq!(clamp_zoom(0.5, 1.0, 5.0), 1.0);
/// assert_eq!(clamp_zoom(9.0, 1.0, 5.0), 5.0);
/// assert_eq!(clamp_zoom(2.5, 1.0, 5.0), 2.5);
/// assert_eq!(clamp_zoom(f64::NAN, 1.0, 5.0), 1.0);
/// ```
#[must_use]
pub fn clamp_zoom(zoom: f64, min_zoom: f64, max_zoom: f64) -> f64 {
    let min = if min_zoom.is_finite() && min_zoom > 0.0 {
        min_zoom.min(MAX_EXTENT)
    } else {
        DEFAULT_MIN_ZOOM
    };
    let max = if max_zoom.is_finite() && max_zoom > 0.0 {
        max_zoom.min(MAX_EXTENT)
    } else {
        min
    };
    let max = max.max(min);
    if zoom.is_finite() {
        zoom.clamp(min, max)
    } else {
        min
    }
}

/// Physical slot placement of one dual-page spread.
///
/// `left` / `right` are page indices (`None` when that half of the spread is
/// empty — a lone cover or a lone final page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spread {
    /// Page rendered in the left slot, if any.
    pub left: Option<u32>,
    /// Page rendered in the right slot, if any.
    pub right: Option<u32>,
}

/// Resolve the dual-page spread containing `page_index`.
///
/// * `cover_single` — page `0` is shown alone (book-cover convention); pairs
///   are then `(1,2), (3,4), …`.
/// * `cover_single == false` — pairs start at page `0`: `(0,1), (2,3), …`.
/// * A pair whose second page does not exist leaves the second slot `None`.
/// * LTR places the reading-first page on the **left**; RTL places it on the
///   **right** (so a pair `(1,2)` is `left: 1, right: 2` in LTR and
///   `left: 2, right: 1` in RTL; a lone page sits on the left in LTR and on the
///   right in RTL).
/// * `page_index` is clamped to the available pages; an empty book
///   (`page_count == 0`) yields `Spread { left: None, right: None }`.
///
/// ```
/// use vundabar_wasm::reader_geom::{ReadingDirection, spread_for_page};
///
/// let ltr = spread_for_page(4, 6, ReadingDirection::Ltr, true);
/// assert_eq!((ltr.left, ltr.right), (Some(3), Some(4)));
/// let rtl = spread_for_page(4, 6, ReadingDirection::Rtl, true);
/// assert_eq!((rtl.left, rtl.right), (Some(4), Some(3)));
/// let cover = spread_for_page(0, 6, ReadingDirection::Ltr, true);
/// assert_eq!((cover.left, cover.right), (Some(0), None));
/// ```
#[must_use]
pub fn spread_for_page(
    page_index: u32,
    page_count: u32,
    direction: ReadingDirection,
    cover_single: bool,
) -> Spread {
    if page_count == 0 {
        return Spread {
            left: None,
            right: None,
        };
    }
    let current = clamp_page(page_index, page_count);
    let base = if cover_single {
        if current == 0 {
            0
        } else {
            1 + ((current - 1) / 2) * 2
        }
    } else {
        (current / 2) * 2
    };
    let second = if cover_single && base == 0 {
        None
    } else {
        base.checked_add(1).filter(|index| *index < page_count)
    };
    let first = Some(base);
    match direction {
        ReadingDirection::Ltr => Spread {
            left: first,
            right: second,
        },
        ReadingDirection::Rtl => Spread {
            left: second,
            right: first,
        },
    }
}

/// JSON encoding of [`spread_for_page`] for the `reader_spread_json` WASM
/// export: `{"left":u32|null,"right":u32|null}`.
#[must_use]
pub fn spread_json(page_index: u32, page_count: u32, rtl: bool, cover_single: bool) -> String {
    let spread = spread_for_page(
        page_index,
        page_count,
        ReadingDirection::from_rtl(rtl),
        cover_single,
    );
    struct OptU32Json(Option<u32>);
    impl std::fmt::Display for OptU32Json {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self.0 {
                Some(n) => write!(f, "{n}"),
                None => f.write_str("null"),
            }
        }
    }
    format!(
        "{{\"left\":{},\"right\":{}}}",
        OptU32Json(spread.left),
        OptU32Json(spread.right),
    )
}

/// Clamp a geometry input into `0.0..=MAX_EXTENT`; non-finite/negative -> `0.0`.
fn extent(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value.min(MAX_EXTENT)
    } else {
        0.0
    }
}

/// Positive, finite, capped input or `fallback`.
fn positive(value: f64, fallback: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value.min(MAX_EXTENT)
    } else {
        fallback
    }
}

/// Non-negative finite input (`NaN`/`-inf`/negatives -> `0.0`).
fn finite_non_negative(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, MAX_EXTENT * 1_000_000.0)
    } else {
        0.0
    }
}

/// Convert a slice index to `u32`, saturating for absurdly long inputs.
fn index_to_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[path = "reader_geom_tests.rs"]
mod tests;
