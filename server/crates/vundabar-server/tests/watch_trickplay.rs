//! Watch trickplay integration tests: lazy sprite generation, manifest shape,
//! sprite bytes/ETag, disabled-library behaviour, force regeneration, ACL and
//! the scheduled-task `spawn_library_jobs` entry point.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod watch_support;

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::json;
use vundabar_server::auth::acl::get_library;
use vundabar_server::watch::trickplay::spawn_library_jobs;
use vundabar_types::events::JobStatus;
use vundabar_types::watch::{TrickplayManifestDto, WatchItemKind, WatchItemsPage};

use common::TestApp;
use watch_support::{
    assert_completed, copy_tree, db_i64, fixture_root, insert_watch_library, media_i64,
    scan_fixture, scan_now, set_library_options, tree_snapshot,
};

async fn items(app: &TestApp, admin: &common::TestClient, library_id: i64) -> WatchItemsPage {
    let response = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?limit=50"
        ))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.json()
}

fn film_of(page: &WatchItemsPage) -> vundabar_types::watch::WatchItemCard {
    page.items
        .iter()
        .find(|card| card.kind == WatchItemKind::Film)
        .expect("film card")
        .clone()
}

async fn spawn_and_wait_jobs(app: &TestApp, library_id: i64, expected_cache_rows: i64) {
    for _ in 0..800 {
        let cached = media_i64(
            app,
            "SELECT count(*) FROM trickplay_cache WHERE media_file_id > ?1",
            0,
        )
        .await
        .unwrap_or(0);
        let jobs: Vec<_> = app
            .state
            .jobs
            .jobs()
            .into_iter()
            .filter(|job| job.kind == "trickplay")
            .collect();
        if cached >= expected_cache_rows && !jobs.is_empty() && jobs.iter().all(|job| job.done) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "trickplay jobs did not finish in time (library {library_id}, cache rows target {expected_cache_rows}; cached={:?}, jobs={:?})",
        media_i64(
            app,
            "SELECT count(*) FROM trickplay_cache WHERE media_file_id > ?1",
            0
        )
        .await,
        app.state.jobs.jobs()
    );
}

#[tokio::test]
async fn lazy_generation_manifest_sprite_bytes_and_cache() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({"trickplay_enabled": true})).await;
    let page = items(&app, &admin, library_id).await;
    let film = film_of(&page);
    let film_media_id = db_i64(
        &app,
        "SELECT id FROM watch_media_files WHERE item_id = ?1",
        film.id,
    )
    .await
    .expect("film media file id");
    let fixture = fixture_root();
    let before = tree_snapshot(&fixture);

    // First manifest request generates the sheet lazily.
    let response = admin
        .get(&format!("/api/v1/watch/items/{}/trickplay", film.id))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let manifest: TrickplayManifestDto = response.json();
    assert_eq!(manifest.item_id, film.id);
    assert_eq!(manifest.media_file_id, film_media_id);
    assert!(manifest.available);
    assert!(
        manifest.generated,
        "first request generated the sprite sheet"
    );
    assert_eq!(manifest.interval_secs, 10);
    assert_eq!(manifest.tile_width, 320);
    assert_eq!(manifest.tile_height, 180);
    assert_eq!(manifest.cols, 5);
    assert_eq!(manifest.rows, 5);
    assert_eq!(manifest.count, 1, "1.5 s video at 10 s interval => 1 frame");
    assert_eq!(manifest.tiles.len(), 1);
    assert_eq!(manifest.tiles[0].index, 0);
    assert_eq!(manifest.tiles[0].start_ms, 0);
    assert_eq!(
        manifest.tiles[0].url,
        format!("/api/v1/watch/trickplay/{film_media_id}/0")
    );

    // Second request is served from cache (no regeneration).
    let cached: TrickplayManifestDto = admin
        .get(&format!("/api/v1/watch/items/{}/trickplay", film.id))
        .await
        .json();
    assert!(cached.available);
    assert!(!cached.generated, "cached manifest is not regenerated");
    assert_eq!(cached.media_file_id, film_media_id);
    assert_eq!(cached.tiles.len(), 1);

    // Cache DB row + sprite file live under cache_dir, never in the library.
    assert_eq!(
        media_i64(
            &app,
            "SELECT count(*) FROM trickplay_cache WHERE media_file_id = ?1",
            film_media_id
        )
        .await,
        Some(1)
    );
    let sprite_dir = app
        .state
        .config
        .cache_dir
        .join("trickplay")
        .join(film_media_id.to_string());
    let tile_path = sprite_dir.join("tile_001.jpg");
    assert!(
        tile_path.is_file(),
        "sprite tile missing at {}",
        tile_path.display()
    );
    assert!(
        !sprite_dir.starts_with(&fixture),
        "sprites must not be written into the library root"
    );
    assert_eq!(
        tree_snapshot(&fixture),
        before,
        "trickplay generation must not touch the library root"
    );

    // Sprite bytes endpoint: JPEG, ETag + private cache, ACL-checked.
    let response = admin.get(&manifest.tiles[0].url).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert!(
        response.body.starts_with(&[0xFF, 0xD8, 0xFF]),
        "sprite is a JPEG"
    );
    assert!(!response.body.is_empty());
    assert!(response.header("etag").is_some());
    assert!(
        response
            .header("cache-control")
            .as_deref()
            .is_some_and(|v| v.contains("private"))
    );
    // Out-of-range tiles => 404.
    let out_of_range = admin
        .get(&format!("/api/v1/watch/trickplay/{film_media_id}/1"))
        .await;
    assert_eq!(out_of_range.status, StatusCode::NOT_FOUND);
    let negative = admin
        .get(&format!("/api/v1/watch/trickplay/{film_media_id}/-1"))
        .await;
    assert_eq!(negative.status, StatusCode::NOT_FOUND);
    let unknown_media = admin.get("/api/v1/watch/trickplay/999999/0").await;
    assert_eq!(unknown_media.status, StatusCode::NOT_FOUND);

    // Episode sheet: E01 is also generated lazily on its own manifest request.
    let e01 = page
        .items
        .iter()
        .find(|c| {
            c.kind == WatchItemKind::Episode
                && c.season_number == Some(1)
                && c.episode_number == Some(1)
        })
        .expect("E01")
        .clone();
    let response = admin
        .get(&format!("/api/v1/watch/items/{}/trickplay", e01.id))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let manifest: TrickplayManifestDto = response.json();
    assert!(manifest.available);
    assert!(manifest.generated);
    assert_eq!(manifest.count, 1);
    let tile = admin.get(&manifest.tiles[0].url).await;
    assert_eq!(tile.status, StatusCode::OK);
    assert_eq!(tile.header("content-type").as_deref(), Some("image/jpeg"));
}

#[tokio::test]
async fn disabled_library_reports_unavailable_until_forced_then_jobs_fill_the_rest() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({"trickplay_enabled": false})).await;
    let page = items(&app, &admin, library_id).await;
    let film = film_of(&page);
    let film_media_id = db_i64(
        &app,
        "SELECT id FROM watch_media_files WHERE item_id = ?1",
        film.id,
    )
    .await
    .expect("film media file id");
    let e02 = page
        .items
        .iter()
        .find(|c| {
            c.kind == WatchItemKind::Episode
                && c.season_number == Some(1)
                && c.episode_number == Some(2)
        })
        .expect("E02")
        .clone();

    // Library option disabled: manifest is unavailable and nothing is generated.
    let manifest: TrickplayManifestDto = admin
        .get(&format!("/api/v1/watch/items/{}/trickplay", film.id))
        .await
        .json();
    assert!(!manifest.available);
    assert!(!manifest.generated);
    assert_eq!(manifest.media_file_id, film_media_id);
    assert_eq!(manifest.count, 0);
    assert!(manifest.tiles.is_empty());
    assert_eq!(
        media_i64(
            &app,
            "SELECT count(*) FROM trickplay_cache WHERE media_file_id = ?1",
            film_media_id
        )
        .await,
        Some(0)
    );
    let tile = admin
        .get(&format!("/api/v1/watch/trickplay/{film_media_id}/0"))
        .await;
    assert_eq!(tile.status, StatusCode::NOT_FOUND);

    // A member without access cannot read the manifest or sprites (403).
    let bob_id = app.insert_account("bob", "memberpass1", "member").await;
    let bob = app.login("bob", "memberpass1").await;
    assert_eq!(
        bob.get(&format!("/api/v1/watch/items/{}/trickplay", film.id))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        bob.get(&format!("/api/v1/watch/trickplay/{film_media_id}/0"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // POST force regenerates regardless of the library option; CSRF required.
    let no_csrf = admin.without_csrf();
    let rejected = no_csrf
        .post(
            &format!("/api/v1/watch/items/{}/trickplay", film.id),
            Some(json!({})),
        )
        .await;
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected.error_code().as_deref(), Some("invalid_csrf"));
    let response = admin
        .post(
            &format!("/api/v1/watch/items/{}/trickplay", film.id),
            Some(json!({})),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let forced: TrickplayManifestDto = response.json();
    assert!(forced.available);
    assert!(forced.generated);
    assert_eq!(forced.tiles.len(), 1);
    assert_eq!(
        admin
            .get(&forced.tiles[0].url)
            .await
            .header("content-type")
            .as_deref(),
        Some("image/jpeg")
    );

    app.grant_access(bob_id, library_id).await;
    assert_eq!(
        bob.get(&format!("/api/v1/watch/trickplay/{film_media_id}/0"))
            .await
            .status,
        StatusCode::OK
    );
    // Still disabled: E02 manifest is unavailable until forced/jobs run.
    let e02_manifest: TrickplayManifestDto = bob
        .get(&format!("/api/v1/watch/items/{}/trickplay", e02.id))
        .await
        .json();
    assert!(!e02_manifest.available);

    // `spawn_library_jobs` does nothing while the option is disabled.
    let library = get_library(&app.state.db, library_id)
        .await
        .expect("library");
    assert_eq!(
        spawn_library_jobs(&app.state, &library)
            .await
            .expect("jobs"),
        0
    );

    // Enable + force E02 so the fixture has 2 fresh entries and 2 missing ones.
    set_library_options(&app, library_id, json!({"trickplay_enabled": true})).await;
    let response = admin
        .post(
            &format!("/api/v1/watch/items/{}/trickplay", e02.id),
            Some(json!({})),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let library = get_library(&app.state.db, library_id)
        .await
        .expect("library");
    let queued = spawn_library_jobs(&app.state, &library)
        .await
        .expect("spawn jobs");
    assert_eq!(
        queued, 2,
        "E01 and S02E01 lack trickplay; film + E02 are fresh"
    );
    spawn_and_wait_jobs(&app, library_id, 4).await;

    let jobs: Vec<_> = app
        .state
        .jobs
        .jobs()
        .into_iter()
        .filter(|job| job.kind == "trickplay")
        .collect();
    assert_eq!(jobs.len(), 2);
    for job in &jobs {
        assert_eq!(job.status, JobStatus::Completed, "job {:?}", job);
        assert!(job.done);
        assert_eq!(job.pct, Some(100));
        assert!(!job.label.is_empty(), "job label carries the item title");
        assert!(job.job_id.starts_with("trickplay-"));
    }
    // All four items now serve a cached manifest without regenerating.
    for card in &page.items {
        let manifest: TrickplayManifestDto = admin
            .get(&format!("/api/v1/watch/items/{}/trickplay", card.id))
            .await
            .json();
        assert!(manifest.available, "item {} unavailable", card.id);
        assert!(!manifest.generated, "item {} served from cache", card.id);
        let tile = admin.get(&manifest.tiles[0].url).await;
        assert_eq!(tile.status, StatusCode::OK);
        assert_eq!(tile.header("content-type").as_deref(), Some("image/jpeg"));
    }
    // A second run queues nothing.
    let library = get_library(&app.state.db, library_id)
        .await
        .expect("library");
    assert_eq!(
        spawn_library_jobs(&app.state, &library)
            .await
            .expect("jobs"),
        0
    );

    // A second, freshly scanned enabled library queues one job per item.
    let other_root = app.dir.path().join("watch-other");
    copy_tree(&fixture_root(), &other_root);
    let other_library = insert_watch_library(
        &app,
        "Other",
        "films",
        &other_root,
        json!({"trickplay_enabled": true}),
    )
    .await;
    let other = scan_now(&app, other_library).await;
    assert_completed(&other);
    let other_row = get_library(&app.state.db, other_library)
        .await
        .expect("other library");
    assert_eq!(
        spawn_library_jobs(&app.state, &other_row)
            .await
            .expect("jobs"),
        4,
        "a fresh enabled library queues one job per item"
    );
    spawn_and_wait_jobs(&app, other_library, 8).await;
}
