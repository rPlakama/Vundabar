//! Unit tests for trickplay frame/tile math and manifest shaping.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use super::*;

use super::*;

#[test]
fn frame_and_tile_math() {
    assert_eq!(frame_count(1500, 10), 1);
    assert_eq!(frame_count(0, 10), 1);
    assert_eq!(frame_count(10_000, 10), 1);
    assert_eq!(frame_count(10_001, 10), 2);
    assert_eq!(frame_count(30_000, 10), 3);
    assert_eq!(frame_count(260_000, 10), 26);
    assert_eq!(tile_count(1, 5, 5), 1);
    assert_eq!(tile_count(25, 5, 5), 1);
    assert_eq!(tile_count(26, 5, 5), 2);
    assert_eq!(tile_start_ms(0, 10, 5, 5), 0);
    assert_eq!(tile_start_ms(1, 10, 5, 5), 250_000);
    assert_eq!(tile_start_ms(2, 10, 5, 5), 500_000);
}

#[test]
fn manifest_lists_only_available_tiles() {
    let cache = TrickplayCacheRow {
        interval_secs: 10,
        tile_width: 320,
        tile_height: 180,
        cols: 5,
        rows: 5,
        count: 26,
        duration_ms: 260_000,
        sprite_dir: "/tmp/x".into(),
        updated_at: 1,
    };
    let manifest = manifest_from_cache(3, 7, &cache, 2, true);
    assert!(manifest.available);
    assert!(manifest.generated);
    assert_eq!(manifest.count, 26);
    assert_eq!(manifest.tiles.len(), 2);
    assert_eq!(manifest.tiles[0].start_ms, 0);
    assert_eq!(manifest.tiles[1].start_ms, 250_000);
    assert_eq!(manifest.tiles[1].url, "/api/v1/watch/trickplay/7/1");

    // Missing files → unavailable with no tiles.
    let missing = manifest_from_cache(3, 7, &cache, 0, false);
    assert!(!missing.available);
    assert!(missing.tiles.is_empty());
    assert_eq!(missing.count, 26);

    // A partial sheet exposes only the tiles that exist.
    let partial = manifest_from_cache(3, 7, &cache, 1, false);
    assert!(partial.available);
    assert_eq!(partial.tiles.len(), 1);
}

#[test]
fn trickplay_option_and_unavailable_manifest() {
    assert!(trickplay_enabled(
        &serde_json::json!({"trickplay_enabled": true})
    ));
    assert!(!trickplay_enabled(
        &serde_json::json!({"trickplay_enabled": false})
    ));
    assert!(!trickplay_enabled(&serde_json::json!({})));
    assert!(!trickplay_enabled(&serde_json::json!(null)));
    let manifest = unavailable_manifest(5, 9);
    assert_eq!(manifest.item_id, 5);
    assert_eq!(manifest.media_file_id, 9);
    assert!(!manifest.available);
    assert_eq!(manifest.interval_secs, 10);
    assert_eq!((manifest.tile_width, manifest.tile_height), (320, 180));
    assert_eq!((manifest.cols, manifest.rows), (5, 5));
    assert_eq!(manifest.count, 0);
    assert!(manifest.tiles.is_empty());
}
