use super::*;
use serde_json::Value;

fn config(columns: u32, item_height: f64, gap: f64, viewport_height: f64) -> GridConfig {
    GridConfig {
        columns,
        item_width: 180.0,
        item_height,
        gap,
        viewport_height,
        overscan: 1,
    }
}

#[test]
fn responsive_columns_cover_2_to_6() {
    // 140 px minimum tile width.
    assert_eq!(columns_for_width(320.0, 140.0, 6), 2);
    assert_eq!(columns_for_width(400.0, 140.0, 6), 2);
    assert_eq!(columns_for_width(420.0, 140.0, 6), 3);
    assert_eq!(columns_for_width(560.0, 140.0, 6), 4);
    assert_eq!(columns_for_width(700.0, 140.0, 6), 5);
    assert_eq!(columns_for_width(768.0, 140.0, 6), 5);
    assert_eq!(columns_for_width(840.0, 140.0, 6), 6);
    assert_eq!(columns_for_width(1280.0, 140.0, 6), 6);
    assert_eq!(columns_for_width(1600.0, 180.0, 6), 6);
    // Every result over a width sweep stays inside 2..=6.
    for width in (0..=2400).step_by(10) {
        let columns = columns_for_width(f64::from(width), 140.0, 6);
        assert!((2..=6).contains(&columns), "width {width} -> {columns}");
    }
}

#[test]
fn responsive_columns_honour_and_clamp_the_caller_cap() {
    assert_eq!(columns_for_width(1280.0, 140.0, 3), 3);
    assert_eq!(columns_for_width(1280.0, 140.0, 2), 2);
    assert_eq!(columns_for_width(1280.0, 140.0, 0), 2);
    assert_eq!(columns_for_width(1280.0, 140.0, 1), 2);
    assert_eq!(columns_for_width(1280.0, 140.0, 99), 6);
    assert_eq!(columns_for_width(10_000.0, 140.0, 99), 6);
}

#[test]
fn responsive_columns_survive_degenerate_inputs() {
    assert_eq!(columns_for_width(0.0, 140.0, 6), 2);
    assert_eq!(columns_for_width(-500.0, 140.0, 6), 2);
    assert_eq!(columns_for_width(f64::NAN, 140.0, 6), 2);
    assert_eq!(columns_for_width(f64::INFINITY, 140.0, 6), 2);
    // Non-positive minimum width falls back to 1 px -> capped at max.
    assert_eq!(columns_for_width(1280.0, 0.0, 6), 6);
    assert_eq!(columns_for_width(1280.0, -20.0, 6), 6);
    assert_eq!(columns_for_width(1280.0, f64::NAN, 6), 6);
    assert_eq!(columns_for_width(1280.0, f64::INFINITY, 6), 6);
}

#[test]
fn row_for_index_is_floor_division() {
    assert_eq!(row_for_index(0, 4), 0);
    assert_eq!(row_for_index(3, 4), 0);
    assert_eq!(row_for_index(4, 4), 1);
    assert_eq!(row_for_index(19, 4), 4);
    assert_eq!(row_for_index(9, 1), 9);
    // Zero columns behave like one column instead of dividing by zero.
    assert_eq!(row_for_index(9, 0), 9);
}

#[test]
fn empty_grid_returns_an_empty_window() {
    let cfg = config(4, 270.0, 12.0, 800.0);
    let win = window(500.0, 0, &cfg);
    assert_eq!(
        win,
        GridWindow {
            start_index: 0,
            end_index: 0,
            top_offset: 0.0,
            total_height: 0.0,
        }
    );
}

#[test]
fn short_content_renders_every_item() {
    // 3 items in 4 columns = 1 row; total height is a single tile (no gap).
    let cfg = config(4, 270.0, 12.0, 800.0);
    let win = window(0.0, 3, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 3);
    assert_eq!(win.top_offset, 0.0);
    assert_eq!(win.total_height, 270.0);
    // Overscrolled past the end still renders the whole short grid.
    let win = window(9000.0, 3, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 3);
    assert_eq!(win.total_height, 270.0);
}

#[test]
fn first_window_includes_visible_rows_and_overscan() {
    // 20 items / 4 columns = 5 rows. stride = 282.
    // Viewport [0, 800) shows rows 0, 1, 2 (row 2 spans 564..834).
    // overscan 1 adds row 3 -> items 0..16, top offset 0.
    let cfg = config(4, 270.0, 12.0, 800.0);
    let win = window(0.0, 20, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 16);
    assert_eq!(win.top_offset, 0.0);
    assert_eq!(win.total_height, 5.0 * 270.0 + 4.0 * 12.0);
}

#[test]
fn mid_scroll_window_shifts_with_overscan() {
    // scroll 600: rows 2, 3, 4 visible (row 2 starts 564, row 4 ends 1398).
    // overscan 1 -> rows 1..=4 -> items 4..20, top offset 282.
    let cfg = config(4, 270.0, 12.0, 800.0);
    let win = window(600.0, 20, &cfg);
    assert_eq!(win.start_index, 4);
    assert_eq!(win.end_index, 20);
    assert_eq!(win.top_offset, 282.0);
}

#[test]
fn oversized_scroll_clamps_to_the_bottom_of_the_grid() {
    let cfg = config(4, 270.0, 12.0, 800.0);
    // total_height 1398, viewport 800 -> max scroll 598. Row 2 spans
    // 564..834, so scroll 598 shows rows 2, 3, 4; overscan 1 adds row 1 ->
    // items 4..20 with top offset 1 * 282.
    let win = window(50_000.0, 20, &cfg);
    assert_eq!(win.start_index, 4);
    assert_eq!(win.end_index, 20);
    assert_eq!(win.top_offset, 282.0);
    assert_eq!(win.total_height, 1398.0);
    // Oversized scroll and the exact maximum scroll are equivalent.
    assert_eq!(win, window(598.0, 20, &cfg));
}

#[test]
fn negative_and_non_finite_scroll_are_treated_as_zero() {
    let cfg = config(4, 270.0, 12.0, 800.0);
    let baseline = window(0.0, 20, &cfg);
    for scroll in [-1.0, -100_000.0, f64::NAN, f64::NEG_INFINITY] {
        assert_eq!(window(scroll, 20, &cfg), baseline, "scroll {scroll}");
    }
    // +infinity clamps to the bottom of the scroll range, like an
    // oversized finite scroll.
    assert_eq!(window(f64::INFINITY, 20, &cfg), window(50_000.0, 20, &cfg));
    assert_eq!(window(f64::INFINITY, 20, &cfg), window(598.0, 20, &cfg));
}

#[test]
fn row_boundary_scrolls_do_not_render_rows_starting_at_the_viewport_bottom() {
    // 12 items / 3 columns = 4 rows, item_height 200, gap 10, stride 210.
    let mut cfg = config(3, 200.0, 10.0, 420.0);
    cfg.overscan = 0;
    // Viewport [0, 420) shows rows 0 and 1; row 2 starts exactly at 420.
    let win = window(0.0, 12, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 6);
    assert_eq!(win.total_height, 4.0 * 200.0 + 3.0 * 10.0);

    // One pixel lower and row 2 becomes visible.
    let win = window(1.0, 12, &cfg);
    assert_eq!(win.end_index, 9);

    // scroll exactly at row 1 start: row 1..=2 visible (row 1 spans 210..410,
    // row 2 spans 420..620) -> row 2 is visible from 420 to 630.
    let win = window(210.0, 12, &cfg);
    assert_eq!(win.start_index, 3);
    assert_eq!(win.end_index, 9);
    assert_eq!(win.top_offset, 210.0);
}

#[test]
fn zero_height_viewport_still_returns_the_row_at_scroll() {
    let cfg = config(4, 270.0, 12.0, 0.0);
    let win = window(300.0, 20, &cfg);
    // scroll 300 is inside row 1 (282..552); overscan 1 -> rows 0..=2.
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 12);
}

#[test]
fn overscan_zero_renders_only_visible_rows() {
    let mut cfg = config(4, 270.0, 12.0, 800.0);
    cfg.overscan = 0;
    // scroll 600: rows 2, 3, 4 visible.
    let win = window(600.0, 20, &cfg);
    assert_eq!(win.start_index, 8);
    assert_eq!(win.end_index, 20);
    assert_eq!(win.top_offset, 564.0);
    // scroll 0: rows 0, 1, 2 visible.
    let win = window(0.0, 20, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 12);
}

#[test]
fn huge_overscan_is_clamped_to_the_row_range() {
    let mut cfg = config(4, 270.0, 12.0, 800.0);
    cfg.overscan = u32::MAX;
    let win = window(600.0, 20, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 20);
    // Even at the tail, saturation must not wrap.
    let win = window(1_000_000.0, 20, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 20);
}

#[test]
fn single_and_zero_column_configs_are_total() {
    // columns = 1: 5 items -> 5 rows of 210 px.
    let mut cfg = config(1, 200.0, 10.0, 400.0);
    cfg.overscan = 0;
    let win = window(0.0, 5, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 2);
    assert_eq!(win.total_height, 5.0 * 200.0 + 4.0 * 10.0);

    // columns = 0 behaves as one column.
    let mut zero = config(0, 200.0, 10.0, 400.0);
    zero.overscan = 0;
    assert_eq!(window(0.0, 5, &zero).end_index, 2);
}

#[test]
fn partial_last_row_is_not_overcounted() {
    // 10 items / 4 columns -> rows 0, 1 full and row 2 with 2 items.
    let mut cfg = config(4, 270.0, 12.0, 800.0);
    cfg.overscan = 10;
    let win = window(0.0, 10, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 10);
    assert_eq!(win.total_height, 3.0 * 270.0 + 2.0 * 12.0);
}

#[test]
fn zero_sized_tiles_yield_an_empty_window_without_panicking() {
    let cfg = config(4, 0.0, 0.0, 800.0);
    let win = window(100.0, 20, &cfg);
    assert_eq!(win.start_index, 0);
    assert_eq!(win.end_index, 0);
    assert_eq!(win.top_offset, 0.0);
    assert_eq!(win.total_height, 0.0);

    // Zero tile height with a positive gap still lays out rows in the gaps.
    let cfg = config(4, 0.0, 10.0, 100.0);
    let win = window(0.0, 20, &cfg);
    assert_eq!(win.total_height, 4.0 * 10.0);
    assert_eq!(win.start_index, 0);
    assert!(win.end_index <= 20);
}

#[test]
fn non_finite_geometry_never_escapes() {
    let cfg = GridConfig {
        columns: 4,
        item_width: f64::NAN,
        item_height: f64::INFINITY,
        gap: f64::NAN,
        viewport_height: f64::NEG_INFINITY,
        overscan: 2,
    };
    let win = window(100.0, 20, &cfg);
    assert!(win.total_height.is_finite());
    assert!(win.top_offset.is_finite());
    assert!(win.start_index <= win.end_index);
}

#[test]
fn window_is_deterministic_across_scroll_sweep() {
    let cfg = config(5, 240.0, 14.0, 720.0);
    for scroll in (0..=4000).step_by(37) {
        let first = window(f64::from(scroll), 97, &cfg);
        let second = window(f64::from(scroll), 97, &cfg);
        assert_eq!(first, second, "scroll {scroll}");
        assert!(first.start_index <= first.end_index);
        assert!(first.end_index <= 97);
        assert!(first.top_offset <= first.total_height);
    }
}

#[test]
fn index_at_point_maps_cells_and_attributes_gaps_to_the_preceding_item() {
    let cfg = GridConfig {
        columns: 4,
        item_width: 180.0,
        item_height: 270.0,
        gap: 12.0,
        viewport_height: 800.0,
        overscan: 2,
    };
    // Cell (row, col) has origin (col * 192, row * 282).
    assert_eq!(index_at_point(0.0, 0.0, &cfg), Some(0));
    assert_eq!(index_at_point(179.9, 269.9, &cfg), Some(0));
    // Horizontal gap after column 0 belongs to item 0.
    assert_eq!(index_at_point(180.0, 0.0, &cfg), Some(0));
    assert_eq!(index_at_point(191.9, 0.0, &cfg), Some(0));
    // Column 1 starts at x = 192.
    assert_eq!(index_at_point(192.0, 0.0, &cfg), Some(1));
    assert_eq!(index_at_point(383.9, 0.0, &cfg), Some(1));
    assert_eq!(index_at_point(384.0, 0.0, &cfg), Some(2));
    assert_eq!(index_at_point(768.0 - 0.1, 0.0, &cfg), Some(3));
    // Beyond the last column.
    assert_eq!(index_at_point(768.0, 0.0, &cfg), None);
    assert_eq!(index_at_point(5_000.0, 0.0, &cfg), None);
    // Vertical gap after row 0 belongs to row 0; row 1 starts at y = 282.
    assert_eq!(index_at_point(0.0, 270.0, &cfg), Some(0));
    assert_eq!(index_at_point(0.0, 281.9, &cfg), Some(0));
    assert_eq!(index_at_point(0.0, 282.0, &cfg), Some(4));
    assert_eq!(index_at_point(192.0, 282.0, &cfg), Some(5));
    assert_eq!(index_at_point(384.0, 564.0, &cfg), Some(10));
    // Negative, non-finite and out-of-column points return None.
    assert_eq!(index_at_point(-0.1, 0.0, &cfg), None);
    assert_eq!(index_at_point(0.0, -0.1, &cfg), None);
    assert_eq!(index_at_point(f64::NAN, 0.0, &cfg), None);
    assert_eq!(index_at_point(0.0, f64::INFINITY, &cfg), None);
}

#[test]
fn index_at_point_for_count_filters_past_the_end() {
    let cfg = GridConfig {
        columns: 4,
        item_width: 180.0,
        item_height: 270.0,
        gap: 12.0,
        viewport_height: 800.0,
        overscan: 2,
    };
    // 10 items: row 2 has only items 8 and 9, but the grid still maps x/y
    // to logical cells 10 and 11.
    assert_eq!(index_at_point(384.0, 564.0, &cfg), Some(10));
    assert_eq!(index_at_point_for_count(384.0, 564.0, &cfg, 10), None);
    assert_eq!(index_at_point_for_count(192.0, 564.0, &cfg, 10), Some(9));
    assert_eq!(index_at_point_for_count(0.0, 0.0, &cfg, 10), Some(0));
    assert_eq!(index_at_point_for_count(0.0, 0.0, &cfg, 0), None);
}

#[test]
fn index_at_point_rejects_degenerate_geometry() {
    let zero_width = GridConfig {
        item_width: 0.0,
        ..GridConfig::default()
    };
    assert_eq!(index_at_point(10.0, 10.0, &zero_width), None);
    let zero_height = GridConfig {
        item_height: 0.0,
        ..GridConfig::default()
    };
    assert_eq!(index_at_point(10.0, 10.0, &zero_height), None);
    let zero_columns = GridConfig {
        columns: 0,
        ..GridConfig::default()
    };
    // columns = 0 behaves as one column.
    assert_eq!(index_at_point(10.0, 10.0, &zero_columns), Some(0));
    assert_eq!(index_at_point(200.0, 10.0, &zero_columns), None);
}

#[test]
fn window_json_encodes_camel_case_fields() {
    let json = window_json(600.0, 20, 4, 270.0, 12.0, 800.0, 1);
    let value: Value = match serde_json::from_str(&json) {
        Ok(value) => value,
        Err(err) => panic!("window_json produced invalid JSON: {err}"),
    };
    let object = match value.as_object() {
        Some(object) => object,
        None => panic!("window_json must be a JSON object"),
    };
    assert_eq!(object.len(), 4);
    assert_eq!(object.get("startIndex").and_then(Value::as_u64), Some(4));
    assert_eq!(object.get("endIndex").and_then(Value::as_u64), Some(20));
    assert_eq!(object.get("topOffset").and_then(Value::as_f64), Some(282.0));
    assert_eq!(
        object.get("totalHeight").and_then(Value::as_f64),
        Some(1398.0)
    );
    assert!(object.get("start_index").is_none());
}

#[test]
fn window_json_empty_grid_is_stable() {
    let json = window_json(0.0, 0, 4, 270.0, 12.0, 800.0, 2);
    let value: Value = match serde_json::from_str(&json) {
        Ok(value) => value,
        Err(err) => panic!("window_json produced invalid JSON: {err}"),
    };
    assert_eq!(value.get("startIndex").and_then(Value::as_u64), Some(0));
    assert_eq!(value.get("endIndex").and_then(Value::as_u64), Some(0));
    assert_eq!(value.get("topOffset").and_then(Value::as_f64), Some(0.0));
    assert_eq!(value.get("totalHeight").and_then(Value::as_f64), Some(0.0));
}

#[test]
fn window_math_holds_from_two_to_six_columns() {
    // Exercise every responsive column count the helper can return.
    for columns in 2..=6u32 {
        let cfg = GridConfig {
            columns,
            item_width: 160.0,
            item_height: 240.0,
            gap: 16.0,
            viewport_height: 700.0,
            overscan: 1,
        };
        let item_count = 53u32;
        let rows = item_count.div_ceil(columns);
        let total = f64::from(rows) * 240.0 + f64::from(rows - 1) * 16.0;

        let top = window(0.0, item_count, &cfg);
        assert_eq!(top.total_height, total, "columns {columns}");
        assert_eq!(top.start_index, 0);
        assert_eq!(top.top_offset, 0.0);
        assert!(top.end_index >= columns, "at least the first row renders");
        assert!(top.end_index <= item_count);
        // The first rendered index is always on a row boundary.
        assert_eq!(top.start_index % columns, 0);

        // Walk the whole scroll range (including the bottom clamp) and check
        // the invariants that the Web Shell relies on.
        for scroll in (0i32..=total as i32).step_by(37) {
            let win = window(f64::from(scroll), item_count, &cfg);
            assert!(
                win.start_index <= win.end_index,
                "columns {columns} scroll {scroll}"
            );
            assert!(
                win.end_index <= item_count,
                "columns {columns} scroll {scroll}"
            );
            assert_eq!(win.start_index % columns, 0);
            assert!(win.top_offset <= win.total_height + 1e-9);
            // The rendered window contains at least the row at the scroll top
            // (unless the list is empty, which it is not here).
            let visible_row =
                ((f64::from(scroll).min(total - 700.0).max(0.0)) / 256.0).floor() as u32;
            let start_row = win.start_index / columns;
            let end_row = win.end_index.div_ceil(columns);
            assert!(
                start_row <= visible_row && visible_row < end_row,
                "columns {columns} scroll {scroll}: visible row {visible_row} not in {start_row}..{end_row}"
            );
        }
        // Hit-testing works for each column count: first cell of row 2.
        let x = 10.0;
        let y = 2.0 * 256.0 + 5.0;
        assert_eq!(index_at_point(x, y, &cfg), Some(2 * columns));
        // Out past the last column is not a cell.
        let past_last = f64::from(columns) * 176.0;
        assert_eq!(index_at_point(past_last, 0.0, &cfg), None);
        assert_eq!(row_for_index(2 * columns + 1, columns), 2);
    }
}
