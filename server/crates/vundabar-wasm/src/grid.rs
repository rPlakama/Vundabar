//! Virtual-grid window math for the Web Shell's poster and work grids.
//!
//! Pure geometry: no DOM, no `wasm-bindgen`, no allocation beyond the small
//! JSON builders — compiled and unit-tested on the host and re-exported from
//! [`crate`] for `wasm32` (`grid_columns_for_width`, `grid_window`,
//! `grid_index_at_point`).
//!
//! # Layout contract
//!
//! * `columns` is the responsive column count; [`columns_for_width`] returns a
//!   value in `2..=6` and every other helper clamps a zero column count to `1`
//!   so degenerate configs stay total and panic-free.
//! * Rows are stacked top-to-bottom with stride `item_height + gap`; the gap
//!   only sits *between* rows, so `total_height = rows * item_height +
//!   (rows - 1) * gap`. Columns are likewise spaced `item_width + gap` apart.
//! * [`window`] returns `start_index..end_index` (**end exclusive**) covering
//!   the visible rows plus `overscan` extra rows above and below. `top_offset`
//!   is the content-space Y of the first rendered row (`start_row * stride`);
//!   the DOM places the rendered window at `translateY(topOffset)` inside a
//!   spacer of height `total_height`.
//! * [`index_at_point`] takes **content-space** coordinates relative to the
//!   grid content box: `x = clientX - gridRect.left`, `y = clientY -
//!   gridRect.top + scrollTop`. Points in a gap belong to the preceding
//!   item; points beyond the last column or before the origin return `None`.
//!   The helper does not know `item_count`; use [`index_at_point_for_count`]
//!   (the WASM export does) to reject indices past the end of the list.
//! * All inputs are sanitized: non-finite or negative geometry becomes `0`
//!   (or the documented fallback), and dimensions are capped at
//!   [`MAX_EXTENT`] px so totals never overflow into `NaN`/`inf`. The same
//!   input always yields the same window (no clocks, no randomness).
//!
//! # Edge cases
//!
//! | input | result |
//! | :--- | :--- |
//! | `item_count == 0` | `{ start_index: 0, end_index: 0, top_offset: 0.0, total_height: 0.0 }` |
//! | `scroll_top < 0` / `NaN` | treated as `0.0` |
//! | `scroll_top` past the end | clamped to the last row(s) |
//! | `viewport_height == 0` | the row at `scroll_top` is still returned |
//! | `item_height + gap <= 0` | empty window, `total_height` still computed |
//! | `overscan` | clamped to [`MAX_OVERSCAN`] rows, then to the row range |

/// Minimum responsive column count (compact phones).
pub const MIN_COLUMNS: u32 = 2;

/// Maximum responsive column count (wide expanded layouts).
pub const MAX_COLUMNS: u32 = 6;

/// Default value returned by the responsive helper when `max_columns` is out
/// of range on the low side.
const DEFAULT_MIN_COLUMNS: u32 = MIN_COLUMNS;

/// Upper bound on the extra rows rendered above/below the viewport.
pub const MAX_OVERSCAN: u32 = 64;

/// Upper bound (px) applied to every geometry input so sums stay finite.
pub const MAX_EXTENT: f64 = 10_000_000.0;

/// Default grid configuration: four columns of 180×270 tiles with 12 px gaps,
/// an 800 px viewport and two overscan rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridConfig {
    /// Number of columns (clamped to `>= 1` by the math helpers).
    pub columns: u32,
    /// Tile width in CSS px (used for hit-testing only).
    pub item_width: f64,
    /// Tile height in CSS px.
    pub item_height: f64,
    /// Gap between rows and between columns in CSS px.
    pub gap: f64,
    /// Visible scroll viewport height in CSS px.
    pub viewport_height: f64,
    /// Extra rows rendered above and below the viewport.
    pub overscan: u32,
}

impl Default for GridConfig {
    fn default() -> Self {
        Self {
            columns: 4,
            item_width: 180.0,
            item_height: 270.0,
            gap: 12.0,
            viewport_height: 800.0,
            overscan: 2,
        }
    }
}

/// The slice of items a virtualized grid should render for one scroll position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridWindow {
    /// First rendered item index (inclusive).
    pub start_index: u32,
    /// One past the last rendered item index (exclusive).
    pub end_index: u32,
    /// Content-space Y of the first rendered row in CSS px.
    pub top_offset: f64,
    /// Full content height in CSS px (spacer height).
    pub total_height: f64,
}

/// Responsive column count for a viewport width: how many tiles at least
/// `min_item_width` wide fit, clamped to `2..=6` (and to `max_columns`, which
/// itself is clamped into `2..=6`).
///
/// Degenerate inputs stay deterministic: a non-positive/non-finite width or
/// `min_item_width` falls back to the minimum column count (width `0`) or to a
/// `1.0` px minimum (so absurdly small minimums clamp to `max_columns`).
///
/// ```
/// use vundabar_wasm::grid::columns_for_width;
///
/// assert_eq!(columns_for_width(320.0, 140.0, 6), 2); // compact phone
/// assert_eq!(columns_for_width(768.0, 140.0, 6), 5); // tablet
/// assert_eq!(columns_for_width(1280.0, 140.0, 6), 6); // desktop, capped at 6
/// assert_eq!(columns_for_width(1280.0, 140.0, 3), 3); // honour the caller cap
/// assert_eq!(columns_for_width(-10.0, 140.0, 6), 2); // degenerate -> minimum
/// ```
#[must_use]
pub fn columns_for_width(width: f64, min_item_width: f64, max_columns: u32) -> u32 {
    let max_columns = max_columns.clamp(MIN_COLUMNS, MAX_COLUMNS);
    let min_width = if min_item_width.is_finite() && min_item_width > 0.0 {
        min_item_width.min(MAX_EXTENT)
    } else {
        1.0
    };
    let width = if width.is_finite() {
        width.clamp(0.0, MAX_EXTENT)
    } else {
        0.0
    };
    // `as u32` saturates on overflow in Rust, so huge ratios cap at the max.
    let fit = (width / min_width).floor() as u32;
    fit.clamp(DEFAULT_MIN_COLUMNS, max_columns)
}

/// Zero-based row containing `index` for a `columns`-wide grid.
///
/// A zero column count is treated as one column so the helper is total.
#[must_use]
pub fn row_for_index(index: u32, columns: u32) -> u32 {
    index / columns.max(1)
}

/// Logical item index at content-space point `(x, y)`.
///
/// Returns `None` when the point is outside the grid's columns or origin, when
/// geometry is degenerate, or when the resulting index would overflow `u32`.
/// The point is assumed to be inside the grid's content box; the caller checks
/// it against `item_count` (or uses [`index_at_point_for_count`]).
#[must_use]
pub fn index_at_point(x: f64, y: f64, config: &GridConfig) -> Option<u32> {
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return None;
    }
    let columns = config.columns.max(1);
    let item_width = extent(config.item_width);
    let item_height = extent(config.item_height);
    let gap = extent(config.gap);
    if item_width <= 0.0 || item_height <= 0.0 {
        return None;
    }
    let column_f = (x / (item_width + gap)).floor();
    let row_f = (y / (item_height + gap)).floor();
    if !column_f.is_finite() || column_f < 0.0 || column_f >= f64::from(columns) {
        return None;
    }
    if !row_f.is_finite() || row_f < 0.0 {
        return None;
    }
    let column = column_f as u32;
    let row = row_f as u32;
    row.checked_mul(columns)?.checked_add(column)
}

/// [`index_at_point`] bounded by `item_count`: points past the last item return
/// `None`. This is the exact behavior of the `grid_index_at_point` WASM export.
#[must_use]
pub fn index_at_point_for_count(
    x: f64,
    y: f64,
    config: &GridConfig,
    item_count: u32,
) -> Option<u32> {
    index_at_point(x, y, config).filter(|index| *index < item_count)
}

/// Compute the render window for `scroll_top` over `item_count` items.
///
/// See the module docs for the layout contract and edge cases.
#[must_use]
pub fn window(scroll_top: f64, item_count: u32, config: &GridConfig) -> GridWindow {
    let columns = config.columns.max(1);
    let item_height = extent(config.item_height);
    let gap = extent(config.gap);
    let viewport_height = extent(config.viewport_height);
    let overscan = config.overscan.min(MAX_OVERSCAN);

    let rows = item_count.div_ceil(columns);
    let total_height = f64::from(rows) * item_height + f64::from(rows.saturating_sub(1)) * gap;
    let total_height = if total_height.is_finite() {
        total_height.max(0.0)
    } else {
        0.0
    };
    let stride = item_height + gap;
    if rows == 0 || stride <= 0.0 || !stride.is_finite() {
        return GridWindow {
            start_index: 0,
            end_index: 0,
            top_offset: 0.0,
            total_height,
        };
    }

    // Clamp to the browser's scrollable range: a real scroll container can
    // never sit past `total_height - viewport_height`, so oversized/stale
    // scroll positions resolve to the bottom of the grid.
    let max_scroll = (total_height - viewport_height).max(0.0);
    let scroll = if scroll_top.is_finite() {
        scroll_top.clamp(0.0, max_scroll)
    } else if scroll_top == f64::INFINITY {
        max_scroll
    } else {
        0.0
    };
    let last_row = rows - 1;

    // First row whose top is at or above the viewport top.
    let first_visible_row = ((scroll / stride).floor() as u32).min(last_row);

    // Last row intersecting [scroll, scroll + viewport_height). A row starting
    // exactly at the viewport bottom is not visible, so subtract one when the
    // bottom lands exactly on a row boundary. A zero-height viewport keeps the
    // row at `scroll_top` so the grid never renders nothing.
    let last_visible_row = if viewport_height <= 0.0 {
        first_visible_row
    } else {
        let bottom = scroll + viewport_height;
        let raw = (bottom / stride).floor();
        let adjusted = if raw > 0.0 && raw * stride >= bottom {
            raw - 1.0
        } else {
            raw
        };
        let clamped = (adjusted.max(0.0) as u32).min(last_row);
        clamped.max(first_visible_row)
    };

    let start_row = first_visible_row.saturating_sub(overscan);
    let end_row = last_visible_row
        .saturating_add(1)
        .saturating_add(overscan)
        .min(rows);
    let start_index = start_row.saturating_mul(columns).min(item_count);
    let end_index = end_row.saturating_mul(columns).min(item_count);
    let top_offset = f64::from(start_row) * stride;

    GridWindow {
        start_index,
        end_index,
        top_offset,
        total_height,
    }
}

/// JSON encoding of [`window`] for the `grid_window` WASM export.
///
/// `{"startIndex":u32,"endIndex":u32,"topOffset":f64,"totalHeight":f64}` with
/// camelCase keys, `endIndex` exclusive.
#[must_use]
pub fn window_json(
    scroll_top: f64,
    item_count: u32,
    columns: u32,
    item_height: f64,
    gap: f64,
    viewport_height: f64,
    overscan: u32,
) -> String {
    let config = GridConfig {
        columns,
        item_width: 0.0,
        item_height,
        gap,
        viewport_height,
        overscan,
    };
    let result = window(scroll_top, item_count, &config);
    format!(
        "{{\"startIndex\":{},\"endIndex\":{},\"topOffset\":{},\"totalHeight\":{}}}",
        result.start_index,
        result.end_index,
        json_finite(result.top_offset),
        json_finite(result.total_height),
    )
}

/// Normalize non-finite floats and `-0.0` to `0.0` so JSON output stays valid.
fn json_finite(value: f64) -> f64 {
    if value.is_finite() && value != 0.0 {
        value
    } else {
        0.0
    }
}

/// Clamp a geometry input into `0.0..=MAX_EXTENT`; non-finite/negative -> `0.0`.
fn extent(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value.min(MAX_EXTENT)
    } else {
        0.0
    }
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
