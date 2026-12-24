//! `vundabar-wasm` — the Web Shell's shared compute core (virtual grid,
//! Material 3 theme helpers, reader layout geometry) compiled to
//! `wasm32-unknown-unknown` and bound through `wasm-bindgen`.
//!
//! The crate has two layers:
//!
//! * **Pure Rust math** in [`grid`], [`reader_geom`] and [`theme`] — no
//!   `wasm-bindgen`, no DOM, no OS calls. These modules compile and are unit
//!   tested on the host and are the single source of truth for every formula.
//! * **`wasm-bindgen` exports** collected in this module (grid + reader) and in
//!   [`theme`] (palette + seed extraction), all gated behind
//!   `#[cfg(target_arch = "wasm32")]` so host tests never link wasm-bindgen.
//!
//! # Build and loading
//!
//! `scripts/build-wasm.sh` builds this crate for `wasm32-unknown-unknown` in
//! release mode, runs `wasm-bindgen --target web --no-typescript` and
//! `wasm-opt -Oz`, and writes:
//!
//! * `server/crates/vundabar-wasm/pkg/vundabar_wasm.js`
//! * `server/crates/vundabar-wasm/pkg/vundabar_wasm_bg.wasm`
//! * `server/crates/vundabar-wasm/pkg/manifest.json`
//!
//! `web/js/core/wasm.js` loads the ES module from `/wasm/vundabar_wasm.js`,
//! calls the default `init()` once, then invokes the named exports below.
//! `init()` fetches `vundabar_wasm_bg.wasm` relative to the JS module URL, so
//! no explicit `wasmUrl` is needed when both are served from `/wasm/`.
//!
//! # WASM interface contract (exact export names + JS signatures)
//!
//! All names are exported verbatim by `wasm-bindgen` (snake_case, no renaming).
//! Numbers are JS `number` (Rust `f64`/`u32`); `boolean` is JS `true`/`false`.
//! Optional values are `undefined` when absent (Rust `Option<u32>`). Functions
//! returning `String` return **JSON text**; parse with `JSON.parse` (cache the
//! result per scroll/key — a small JSON parse per animation frame is fine).
//! Functions taking `&[f64]` / `&[u8]` accept a `Float64Array` / `Uint8Array`
//! (or `Uint8ClampedArray` such as `ImageData.data`): pass
//! `new Float64Array([h0, h1, ...])` for page heights and the raw pixel buffer
//! for `dominant_seed_from_rgba`. Note these slices are **copied** into WASM
//! memory for the duration of the call; they are not retained.
//!
//! ## Theme (defined in [`theme`])
//!
//! | export | JS signature | returns |
//! | :--- | :--- | :--- |
//! | `theme_for_seed` | `(seed: number) => string` | JSON `PaletteScheme` (see below) |
//! | `palette_css_vars` | `(seed: number) => string` | JSON `{dark:{--md-sys-color-*},light:{...}}` |
//! | `dominant_seed_from_rgba` | `(width: number, height: number, rgba: Uint8Array) => number \| undefined` | opaque ARGB seed `0xFFRRGGBB`; `undefined` when empty/all-transparent |
//!
//! `theme_for_seed(seed)` returns the exact server/DTO shape:
//!
//! ```json
//! {
//!   "seed_argb": 4284948132,
//!   "source_hex": "#6750a4",
//!   "dark":  { "primary": "#cfbdfe", "on-primary": "#36275d", "...": "36 roles total" },
//!   "light": { "primary": "#65558f", "on-primary": "#ffffff", "...": "36 roles total" }
//! }
//! ```
//!
//! * Role keys are kebab-case (`on-primary`, `surface-container-high`, …); map
//!   each to `--md-sys-color-<key>` in `core/theme.js`. Values are lowercase
//!   `#rrggbb`.
//! * Segment themes by calling `theme_for_seed(seed)` (or reuse the palette
//!   already attached to an item DTO) and applying the chosen mode's roles
//!   only on the scoped container; reset on route leave.
//! * `palette_css_vars(seed)` is the same data pre-mapped to full CSS custom
//!   property names in `iter_pairs` order for adopted stylesheets.
//! * Achromatic seeds (black/white/gray covers, HCT chroma `< 5`) expand to
//!   the Material 3 baseline purple palette; `seed_argb`/`source_hex` still
//!   report the real extracted seed. See `vundabar_theme::scheme`.
//!
//! ## Virtual grid (defined below / math in [`grid`])
//!
//! | export | JS signature | returns |
//! | :--- | :--- | :--- |
//! | `grid_columns_for_width` | `(width: number, min_item_width: number, max_columns: number) => number` | column count, clamped to `2..=6` |
//! | `grid_window` | `(scroll_top: number, item_count: number, columns: number, item_height: number, gap: number, viewport_height: number, overscan: number) => string` | JSON `{startIndex,endIndex,topOffset,totalHeight}` |
//! | `grid_index_at_point` | `(x: number, y: number, columns: number, item_width: number, item_height: number, gap: number, item_count: number) => number \| undefined` | item index, or `undefined` outside the items |
//!
//! Grid contract:
//!
//! * Tile width is **not** needed for windowing (only for hit-testing):
//!   `item_width` is passed solely to `grid_index_at_point`.
//! * Rows sit `item_height + gap` px apart; `totalHeight = rows*item_height +
//!   (rows-1)*gap` with `rows = ceil(item_count / columns)`. Use `totalHeight`
//!   for the spacer element's height and position the rendered slice at
//!   `transform: translateY(topOffset)` (or `top: topOffset` absolutely) inside
//!   it. Render items `startIndex .. endIndex` in order; `endIndex` is
//!   **exclusive**.
//! * `scroll_top` is the scroll container's `scrollTop`; pass
//!   `viewport_height` of the scroll viewport (not `window.innerHeight` if the
//!   grid scrolls inside a pane). `overscan` is extra rows above and below
//!   (clamped to 64); `0` renders only visible rows.
//! * `grid_index_at_point` takes **content-space** coordinates:
//!   `x = clientX - gridContentRect.left`, `y = clientY - gridContentRect.top +
//!   scrollTop`. Points in the gaps count as the preceding item; points past
//!   the last column/row or past `item_count` return `undefined`. Touch/click
//!   handlers can also just read `data-index` from the rendered card — this
//!   helper is for keyboard/pointer math where no element exists yet.
//! * Window edges are exact: a row starting exactly at the viewport bottom is
//!   not rendered; `scroll_top` past the end clamps to the last rows; an empty
//!   list returns `{startIndex:0,endIndex:0,topOffset:0,totalHeight:0}`.
//!
//! ## Reader geometry (defined below / math in [`reader_geom`])
//!
//! | export | JS signature | returns |
//! | :--- | :--- | :--- |
//! | `reader_page_translate_x` | `(page_index: number, page_count: number, content_width: number, column_gap: number, rtl: boolean) => number` | CSS `translateX` px for the column track |
//! | `reader_page_count_estimate` | `(total_chars: number, content_width: number, content_height: number, font_size: number, line_height: number, avg_char_width_em: number) => number` | estimated page count (`>= 1`) |
//! | `reader_pages_from_track_width` | `(track_width: number, content_width: number, column_gap: number) => number` | page count from measured multi-column `scrollWidth` (`>= 1`) |
//! | `reader_clamp_page` | `(page_index: number, page_count: number) => number` | page clamped to `0..page_count` |
//! | `reader_spread_json` | `(page_index: number, page_count: number, rtl: boolean, cover_single: boolean) => string` | JSON `{left:number\|null,right:number\|null}` |
//! | `reader_fit_scale` | `(media_width: number, media_height: number, viewport_width: number, viewport_height: number, cover: boolean) => number` | contain (`cover=false`) / cover (`cover=true`) CSS scale |
//! | `reader_clamp_zoom` | `(zoom: number, min_zoom: number, max_zoom: number) => number` | zoom clamped to `[min,max]` (recommended `1..=5`) |
//! | `reader_webtoon_total_height` | `(page_heights: Float64Array, gap: number) => number` | stacked strip height px |
//! | `reader_webtoon_page_at_scroll` | `(scroll_top: number, viewport_height: number, page_heights: Float64Array, gap: number) => number` | page containing the viewport centre |
//! | `reader_webtoon_scroll_for_page` | `(page_index: number, page_heights: Float64Array, gap: number) => number` | y of the page's top edge (clamp to `maxScroll` in JS) |
//! | `reader_webtoon_progress` | `(scroll_top: number, viewport_height: number, total_height: number) => number` | scrollable-range fraction `0..=1` |
//!
//! Novel (reflowable) reader:
//!
//! * Lay the chapter out as a native CSS multi-column track: one column of
//!   `content_width` px per page, `column_gap` px between columns, track height
//!   = `content_height`.
//! * Page turn: `track.style.transform = \`translateX(${reader_page_translate_x(page,
//!   pageCount, contentWidth, gap, rtl)}px)\``. **LTR** returns negative values
//!   (track moves left, column 0 on the left); **RTL** returns positive values
//!   (track is laid out right-to-left, column 0 at its right edge, and moving
//!   right reveals the next column) — set `direction: rtl` on the track in RTL
//!   mode so the browser fills columns right-to-left.
//! * Page count: measure the track's `scrollWidth` once per resize/typography
//!   change and call `reader_pages_from_track_width(scrollWidth, contentWidth,
//!   gap)`; `reader_page_count_estimate(...)` is only a pre-measurement guess
//!   (e.g. for a progress bar before layout). `line_height` is the CSS
//!   `line-height` **multiplier** (e.g. `1.6`), not pixels; `avg_char_width_em`
//!   is `~0.5` for Latin, `~1.0` for CJK.
//! * `reader_clamp_page` guards `page +/- 1` / scrubber input before translating.
//!
//! Fixed-page (manga/PDF) reader:
//!
//! * Single page: `img.style.transform = \`scale(${reader_fit_scale(w, h, vw,
//!   vh, false)})\`` for contain (or `true` for cover). Upscaling is allowed by
//!   design; clamp to `1` in JS if the reader should never upscale.
//! * Zoom: `reader_clamp_zoom(nextZoom, 1, 5)` (multiplicative zoom steps should
//!   be clamped before writing the transform).
//! * Dual-page spread: `const { left, right } = JSON.parse(reader_spread_json(
//!   page, pageCount, rtl, coverSingle))`. `cover_single = true` keeps page `0`
//!   alone and pairs `(1,2), (3,4), …`; `false` pairs `(0,1), (2,3), …`. RTL
//!   puts the reading-first page in the `right` slot; a lone final page sits in
//!   the reading-first slot (`left` in LTR, `right` in RTL). `null` = empty slot.
//! * Webtoon: pass natural page heights (`image.naturalHeight * columnWidth /
//!   image.naturalWidth`, or the laid-out element heights) as a `Float64Array`
//!   to `reader_webtoon_page_at_scroll` / `reader_webtoon_scroll_for_page` /
//!   `reader_webtoon_total_height`; `gap` is the px gap between pages. The
//!   "current page" is the page containing the viewport centre; gaps belong to
//!   the following page; `reader_webtoon_progress` is `scrollTop / (total -
//!   viewport)`, `0` when everything fits.
//!
//! # Robustness and determinism
//!
//! * Every export is total: `NaN`, `±inf`, negative geometry and empty/zero
//!   inputs are sanitized to documented fallbacks (never `NaN`/`inf` out, never
//!   a panic). Dimensions are capped at `1e7` px; `overscan` at 64 rows.
//! * Outputs are pure functions of the arguments (no clocks, no randomness, no
//!   global state); the same arguments always produce identical results, and
//!   theme output is byte-identical to the server's palette JSON.
//! * No `unwrap`/`expect`/panic in non-test code; all array access is checked.
//! * The gzipped bundle is gated `< 350 KiB` by `scripts/check-wasm-size.sh`
//!   (target well under that; the crate is deliberately lean — only
//!   `vundabar-theme`, `vundabar-types`, `serde_json` and the gated
//!   `wasm-bindgen` stack).
//!
//! # Host testing
//!
//! `cargo test -p vundabar-wasm` runs `grid`, `reader_geom` and `theme` unit
//! tests natively: only the pure modules and `serde_json` are compiled on the
//! host, so no wasm toolchain is required. Export wrappers below are
//! one-liners over the same pure functions the host tests cover; the wasm build
//! (`scripts/build-wasm.sh`) compiles and exercises them for
//! `wasm32-unknown-unknown`.

pub mod grid;
pub mod reader_geom;
pub mod theme;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

// ---------------------------------------------------------------------------
// Virtual grid exports (math in `grid.rs`).
// ---------------------------------------------------------------------------

/// Responsive column count for a grid width, clamped to `2..=6`.
///
/// JS: `grid_columns_for_width(width: number, min_item_width: number, max_columns: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn grid_columns_for_width(width: f64, min_item_width: f64, max_columns: u32) -> u32 {
    grid::columns_for_width(width, min_item_width, max_columns)
}

/// Render window for a scroll position as JSON
/// `{"startIndex":u32,"endIndex":u32,"topOffset":f64,"totalHeight":f64}`.
///
/// JS: `grid_window(scroll_top: number, item_count: number, columns: number, item_height: number, gap: number, viewport_height: number, overscan: number): string`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn grid_window(
    scroll_top: f64,
    item_count: u32,
    columns: u32,
    item_height: f64,
    gap: f64,
    viewport_height: f64,
    overscan: u32,
) -> String {
    grid::window_json(
        scroll_top,
        item_count,
        columns,
        item_height,
        gap,
        viewport_height,
        overscan,
    )
}

/// Logical item index at content-space `(x, y)`, or `undefined` when the point
/// is outside the grid or past `item_count`.
///
/// JS: `grid_index_at_point(x: number, y: number, columns: number, item_width: number, item_height: number, gap: number, item_count: number): number | undefined`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn grid_index_at_point(
    x: f64,
    y: f64,
    columns: u32,
    item_width: f64,
    item_height: f64,
    gap: f64,
    item_count: u32,
) -> Option<u32> {
    let config = grid::GridConfig {
        columns,
        item_width,
        item_height,
        gap,
        viewport_height: 0.0,
        overscan: 0,
    };
    grid::index_at_point_for_count(x, y, &config, item_count)
}

// ---------------------------------------------------------------------------
// Reader geometry exports (math in `reader_geom.rs`).
// ---------------------------------------------------------------------------

/// Column-track `translateX` (CSS px) for a reflowable reader page.
///
/// LTR: `-page * (content_width + column_gap)`; RTL: `+page * (...)`. The page
/// index is clamped to `0..page_count`.
///
/// JS: `reader_page_translate_x(page_index: number, page_count: number, content_width: number, column_gap: number, rtl: boolean): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_page_translate_x(
    page_index: u32,
    page_count: u32,
    content_width: f64,
    column_gap: f64,
    rtl: bool,
) -> f64 {
    reader_geom::page_translate_x(page_index, page_count, content_width, column_gap, rtl)
}

/// Pre-measurement page count estimate for a reflowable chapter.
///
/// `line_height` is a CSS `line-height` multiplier of `font_size` (not px);
/// `avg_char_width_em` is `~0.5` for Latin and `~1.0` for CJK. Always `>= 1`.
///
/// JS: `reader_page_count_estimate(total_chars: number, content_width: number, content_height: number, font_size: number, line_height: number, avg_char_width_em: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_page_count_estimate(
    total_chars: u32,
    content_width: f64,
    content_height: f64,
    font_size: f64,
    line_height: f64,
    avg_char_width_em: f64,
) -> u32 {
    reader_geom::page_count_estimate(
        total_chars,
        content_width,
        content_height,
        font_size,
        line_height,
        avg_char_width_em,
    )
}

/// Authoritative page count from a measured multi-column track `scrollWidth`.
///
/// JS: `reader_pages_from_track_width(track_width: number, content_width: number, column_gap: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_pages_from_track_width(track_width: f64, content_width: f64, column_gap: f64) -> u32 {
    reader_geom::pages_from_track_width(track_width, content_width, column_gap)
}

/// Clamp a page index into `0..page_count` (empty book -> `0`).
///
/// JS: `reader_clamp_page(page_index: number, page_count: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_clamp_page(page_index: u32, page_count: u32) -> u32 {
    reader_geom::clamp_page(page_index, page_count)
}

/// Dual-page spread slots as JSON `{"left":u32|null,"right":u32|null}`.
///
/// `cover_single` keeps page `0` alone and pairs `(1,2),(3,4),…`; RTL puts the
/// reading-first page in the `right` slot.
///
/// JS: `reader_spread_json(page_index: number, page_count: number, rtl: boolean, cover_single: boolean): string`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_spread_json(
    page_index: u32,
    page_count: u32,
    rtl: bool,
    cover_single: bool,
) -> String {
    reader_geom::spread_json(page_index, page_count, rtl, cover_single)
}

/// Contain (`cover = false`) / cover (`cover = true`) CSS scale for a fixed page.
///
/// JS: `reader_fit_scale(media_width: number, media_height: number, viewport_width: number, viewport_height: number, cover: boolean): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_fit_scale(
    media_width: f64,
    media_height: f64,
    viewport_width: f64,
    viewport_height: f64,
    cover: bool,
) -> f64 {
    reader_geom::fit_scale(
        media_width,
        media_height,
        viewport_width,
        viewport_height,
        cover,
    )
}

/// Clamp an interactive zoom factor into `[min_zoom, max_zoom]`.
///
/// JS: `reader_clamp_zoom(zoom: number, min_zoom: number, max_zoom: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_clamp_zoom(zoom: f64, min_zoom: f64, max_zoom: f64) -> f64 {
    reader_geom::clamp_zoom(zoom, min_zoom, max_zoom)
}

/// Total height of a continuous webtoon strip.
///
/// JS: `reader_webtoon_total_height(page_heights: Float64Array, gap: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_webtoon_total_height(page_heights: &[f64], gap: f64) -> f64 {
    reader_geom::webtoon_total_height(page_heights, gap)
}

/// Webtoon page index containing the viewport's vertical centre.
///
/// JS: `reader_webtoon_page_at_scroll(scroll_top: number, viewport_height: number, page_heights: Float64Array, gap: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_webtoon_page_at_scroll(
    scroll_top: f64,
    viewport_height: f64,
    page_heights: &[f64],
    gap: f64,
) -> u32 {
    reader_geom::webtoon_page_at_scroll(scroll_top, viewport_height, page_heights, gap)
}

/// Scroll offset (CSS px) of a webtoon page's top edge.
///
/// Clamp the result to `maxScroll` in JS before calling `scrollTo`.
///
/// JS: `reader_webtoon_scroll_for_page(page_index: number, page_heights: Float64Array, gap: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_webtoon_scroll_for_page(page_index: u32, page_heights: &[f64], gap: f64) -> f64 {
    reader_geom::webtoon_scroll_for_page(page_index, page_heights, gap)
}

/// Fraction (`0..=1`) of the webtoon scrollable range travelled.
///
/// JS: `reader_webtoon_progress(scroll_top: number, viewport_height: number, total_height: number): number`
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn reader_webtoon_progress(scroll_top: f64, viewport_height: f64, total_height: f64) -> f64 {
    reader_geom::webtoon_progress(scroll_top, viewport_height, total_height)
}

#[cfg(test)]
mod tests {
    // Export wrappers are `cfg(target_arch = "wasm32")` one-liners over the pure
    // modules; host coverage lives in `grid`, `reader_geom` and `theme`. This
    // test pins the public pure API surface that the wrappers and the server
    // depend on.
    use super::*;

    #[test]
    fn pure_modules_are_reachable_and_consistent() {
        assert_eq!(grid::columns_for_width(320.0, 140.0, 6), 2);
        let window = grid::window(
            0.0,
            20,
            &grid::GridConfig {
                columns: 4,
                item_width: 180.0,
                item_height: 270.0,
                gap: 12.0,
                viewport_height: 800.0,
                overscan: 1,
            },
        );
        assert_eq!((window.start_index, window.end_index), (0, 16));
        assert_eq!(
            reader_geom::page_translate_x(2, 10, 600.0, 40.0, false),
            -1280.0
        );
        assert!(reader_geom::fit_scale(1000.0, 1500.0, 800.0, 600.0, false) > 0.0);
        assert!(
            serde_json::from_str::<serde_json::Value>(&theme::theme_json_for_seed(0xFF67_50A4))
                .is_ok()
        );
    }
}
