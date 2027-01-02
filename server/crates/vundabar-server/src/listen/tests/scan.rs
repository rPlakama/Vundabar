//! Listen scanner tests: catalog population, idempotent rescans, incremental
//! updates, pruning/orphan cleanup, artwork extraction, empty-root guard,
//! read-only media guard, corrupt-file accounting and cancellation.

use std::path::Path;

use vundabar_types::events::ScanPhase;

use super::support::*;

async fn count_library(app: &TestApp, sql: &'static str, library_id: i64) -> i64 {
    sqlx::query_scalar(sql)
        .bind(library_id)
        .fetch_one(app.state.db.library())
        .await
        .expect("count query")
}

async fn count_media(app: &TestApp, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(app.state.db.media())
        .await
        .expect("media count query")
}

async fn track_id(app: &TestApp, title: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM listen_tracks WHERE title = ?1")
        .bind(title)
        .fetch_one(app.state.db.library())
        .await
        .unwrap_or_else(|err| panic!("track {title}: {err}"))
}

#[tokio::test]
#[allow(clippy::type_complexity, reason = "test row tuples")]
async fn scan_populates_catalog_is_idempotent_and_prunes() {
    let app = TestApp::new().await;
    let root = app.library_root("music");
    seed_music_library(&root);
    let fingerprint_before = tree_fingerprint(&root);
    let lib = app.insert_listen_library("Music", &root).await;

    // --- first scan: create everything -----------------------------------
    let first = app.scan_via_coordinator(lib).await;
    assert_eq!(first.phase, ScanPhase::Completed, "snapshot: {first:?}");
    assert!(first.done);
    assert_eq!(first.files_total, 4);
    assert_eq!(first.files_done, 4);
    assert_eq!(first.items_created, 4);
    assert_eq!(first.items_updated, 0);
    assert_eq!(first.items_skipped, 0);
    assert_eq!(first.errors, 0);

    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_artists WHERE library_id = ?1",
            lib
        )
        .await,
        2,
        "Ada + Beta"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_albums WHERE library_id = ?1",
            lib
        )
        .await,
        3,
        "Dawn, Night, First"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        4
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_audio_files WHERE library_id = ?1",
            lib
        )
        .await,
        4
    );

    // Album aggregates: Dawn has two tracks totalling 380 s; disc/year/title
    // identity from the embedded tags.
    let dawn_id: i64 = sqlx::query_scalar("SELECT id FROM listen_albums WHERE title = ?1")
        .bind(ALBUM_DAWN)
        .fetch_one(app.state.db.library())
        .await
        .expect("Dawn album");
    let (track_count, duration_ms, disc_count, year): (i64, i64, i64, Option<i64>) =
        sqlx::query_as(
            "SELECT track_count, duration_ms, disc_count, year FROM listen_albums WHERE id = ?1",
        )
        .bind(dawn_id)
        .fetch_one(app.state.db.library())
        .await
        .expect("Dawn aggregate");
    assert_eq!(track_count, 2);
    assert_eq!(duration_ms, 380_000);
    assert_eq!(disc_count, 1);
    assert_eq!(year, Some(2024));

    let first_id: i64 = sqlx::query_scalar("SELECT id FROM listen_albums WHERE title = ?1")
        .bind(ALBUM_FIRST)
        .fetch_one(app.state.db.library())
        .await
        .expect("First album");
    let first_seed: Option<i64> =
        sqlx::query_scalar("SELECT palette_seed FROM listen_albums WHERE id = ?1")
            .bind(first_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("First palette seed");
    assert_eq!(first_seed, None, "no cover => no palette seed");

    // Track + audio metadata.
    let morning_id = track_id(&app, TITLE_MORNING).await;
    let morning: (
        String,
        String,
        Option<i64>,
        i64,
        i64,
        Option<i64>,
        i64,
        Option<i64>,
    ) = sqlx::query_as(
        "SELECT artist_name, album_title, track_no, disc_no, duration_ms, year, play_count,
                    (SELECT id FROM listen_albums WHERE title = 'Dawn')
             FROM listen_tracks WHERE id = ?1",
    )
    .bind(morning_id)
    .fetch_one(app.state.db.library())
    .await
    .expect("Morning track");
    assert_eq!(morning.0, ARTIST_ADA);
    assert_eq!(morning.1, ALBUM_DAWN);
    assert_eq!(morning.2, Some(1));
    assert_eq!(morning.3, 1);
    assert_eq!(morning.4, 180_000);
    assert_eq!(morning.5, Some(2024));
    assert_eq!(morning.6, 0);
    assert_eq!(morning.7, Some(dawn_id));
    let audio: (
        String,
        String,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        i64,
        i64,
        i64,
    ) = sqlx::query_as(
        "SELECT container, codec, sample_rate, channels, bits_per_sample, is_lossless,
                    has_embedded_cover, duration_ms
             FROM listen_audio_files WHERE track_id = ?1",
    )
    .bind(morning_id)
    .fetch_one(app.state.db.library())
    .await
    .expect("Morning audio");
    assert_eq!(audio.0, "flac");
    assert_eq!(audio.1, "flac");
    assert_eq!(audio.2, Some(44_100));
    assert_eq!(audio.3, Some(2));
    assert_eq!(audio.4, Some(16));
    assert_eq!(audio.5, 1);
    assert_eq!(audio.6, 1);
    assert_eq!(audio.7, 180_000);

    // Taxonomy: genres + tags (genres mirrored into tags; explicit TAG kept).
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_genres WHERE name IN ('Ambient', 'Electronic', 'Rock')",
            lib
        )
        .await,
        3
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_track_genres WHERE genre_id IN (SELECT id FROM listen_genres WHERE name = 'Ambient')",
            lib
        )
        .await,
        2
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_track_tags WHERE tag_id IN (SELECT id FROM listen_tags WHERE name = 'late-night')",
            lib
        )
        .await,
        1,
        "explicit TAG comment"
    );

    // Artwork: embedded cover for Dawn + sibling cover for Night, none for First.
    assert_eq!(
        count_media(
            &app,
            "SELECT COUNT(*) FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND kind = 'cover'"
        )
        .await,
        2
    );
    assert_eq!(
        count_media(
            &app,
            "SELECT COUNT(*) FROM palette_cache WHERE space = 'listen' AND entry_kind = 'listen_album'"
        )
        .await,
        2
    );
    let dawn_seed: Option<i64> =
        sqlx::query_scalar("SELECT palette_seed FROM listen_albums WHERE id = ?1")
            .bind(dawn_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("Dawn palette seed");
    assert!(dawn_seed.is_some(), "embedded cover should yield a palette");
    let ada_seed: Option<i64> =
        sqlx::query_scalar("SELECT palette_seed FROM listen_artists WHERE name = 'Ada'")
            .fetch_one(app.state.db.library())
            .await
            .expect("Ada palette seed");
    assert!(ada_seed.is_some(), "artist inherits first album palette");
    let cover_files: Vec<String> = sqlx::query_scalar(
        "SELECT cache_path FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album'",
    )
    .fetch_all(app.state.db.media())
    .await
    .expect("cover paths");
    for path in &cover_files {
        assert!(
            Path::new(path).is_file(),
            "cover cache file must exist: {path}"
        );
        assert!(
            path.starts_with(
                &app.state
                    .config
                    .cache_dir
                    .join("artwork")
                    .join("listen")
                    .to_string_lossy()
                    .into_owned()
            ),
            "cover cache file must live under cache_dir/artwork/listen: {path}"
        );
    }

    // Read-only media guard: no library file was created, modified or removed.
    assert_eq!(tree_fingerprint(&root), fingerprint_before);

    // --- second scan: unchanged stat-gate, nothing created/updated --------
    let ids_before: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, fs_path FROM listen_audio_files ORDER BY id")
            .fetch_all(app.state.db.library())
            .await
            .expect("audio ids");
    let second = app.scan_via_coordinator(lib).await;
    assert_eq!(second.phase, ScanPhase::Completed);
    assert_eq!(second.files_total, 4);
    assert_eq!(second.files_done, 4);
    assert_eq!(second.items_created, 0);
    assert_eq!(second.items_updated, 0);
    assert_eq!(second.items_skipped, 4);
    assert_eq!(second.errors, 0);
    let ids_after: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, fs_path FROM listen_audio_files ORDER BY id")
            .fetch_all(app.state.db.library())
            .await
            .expect("audio ids");
    assert_eq!(ids_before, ids_after, "rescan keeps file/track ids stable");
    assert_eq!(
        count_media(
            &app,
            "SELECT COUNT(*) FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album'"
        )
        .await,
        2,
        "unchanged covers are not re-extracted",
    );

    // --- incremental update: one modified file is re-probed in place -------
    let evening_id = track_id(&app, TITLE_EVENING).await;
    write_flac(
        &root,
        "Ada/Dawn/02 Evening Glow.flac",
        &FlacSpec::new("Evening Glow (Remastered)")
            .artist(ARTIST_ADA)
            .album_artist(ARTIST_ADA)
            .album(ALBUM_DAWN)
            .track_no(2)
            .disc_no(1)
            .year("2024-05-01")
            .genre(GENRE_AMBIENT)
            .duration_secs(200)
            .pad_bytes(5000),
    );
    let third = app.scan_via_coordinator(lib).await;
    assert_eq!(third.items_created, 0);
    assert_eq!(third.items_updated, 1);
    assert_eq!(third.items_skipped, 3);
    assert_eq!(third.errors, 0);
    assert_eq!(
        track_id(&app, "Evening Glow (Remastered)").await,
        evening_id,
        "modified file updates the same track row"
    );
    let old_title_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM listen_tracks WHERE title = 'Evening Glow'")
            .fetch_one(app.state.db.library())
            .await
            .expect("old title count");
    assert_eq!(old_title_count, 0);

    // --- delete one file: track/album/artist/taxonomy pruning --------------
    std::fs::remove_file(root.join("Bands/Beta/01 First Signal.flac")).expect("remove file");
    let fourth = app.scan_via_coordinator(lib).await;
    assert_eq!(fourth.phase, ScanPhase::Completed);
    assert_eq!(fourth.items_created, 0);
    assert_eq!(fourth.items_updated, 0);
    assert_eq!(fourth.items_skipped, 3);
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        3
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_audio_files WHERE library_id = ?1",
            lib
        )
        .await,
        3
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_albums WHERE library_id = ?1",
            lib
        )
        .await,
        2,
        "orphan album 'First' pruned"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_artists WHERE library_id = ?1",
            lib
        )
        .await,
        1,
        "orphan artist 'Beta' pruned"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_genres WHERE name = 'Rock'",
            lib
        )
        .await,
        0,
        "orphan genre pruned"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE title = 'First Signal'",
            lib
        )
        .await,
        0
    );

    // --- delete all Dawn files: album pruned and its artwork purged --------
    std::fs::remove_dir_all(root.join("Ada/Dawn")).expect("remove Dawn dir");
    let fifth = app.scan_via_coordinator(lib).await;
    assert_eq!(fifth.phase, ScanPhase::Completed);
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        1,
        "only City Lights remains"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_albums WHERE library_id = ?1",
            lib
        )
        .await,
        1
    );
    let dawn_remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM listen_albums WHERE id = ?1")
            .bind(dawn_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("Dawn row count");
    assert_eq!(dawn_remaining, 0);
    let dawn_art: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id = ?1",
    )
    .bind(dawn_id)
    .fetch_one(app.state.db.media())
    .await
    .expect("Dawn artwork count");
    assert_eq!(dawn_art, 0, "removed album artwork row purged");
    let dawn_palette: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM palette_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id = ?1",
    )
    .bind(dawn_id)
    .fetch_one(app.state.db.media())
    .await
    .expect("Dawn palette count");
    assert_eq!(dawn_palette, 0);
    let remaining_covers: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album'",
    )
    .fetch_one(app.state.db.media())
    .await
    .expect("remaining covers");
    assert_eq!(remaining_covers, 1, "Night sibling cover remains");
}

#[tokio::test]
async fn scan_counts_corrupt_files_and_guards_empty_roots() {
    let app = TestApp::new().await;
    let root = app.library_root("mixed");
    write_flac(
        &root,
        "Good/01 Good Track.flac",
        &FlacSpec::new("Good Track")
            .artist("Good Artist")
            .album("Good Album")
            .track_no(1)
            .duration_secs(60),
    );
    std::fs::write(root.join("broken.flac"), b"this is not audio at all").expect("write broken");
    std::fs::write(root.join("ignored.m4a"), b"unsupported container").expect("write m4a");
    let lib = app.insert_listen_library("Mixed", &root).await;

    let snapshot = app.scan_via_coordinator(lib).await;
    assert_eq!(
        snapshot.phase,
        ScanPhase::Completed,
        "snapshot: {snapshot:?}"
    );
    assert_eq!(
        snapshot.files_total, 3,
        "m4a is now discovered and probed via ffprobe fallback"
    );
    assert_eq!(snapshot.files_done, 3);
    assert_eq!(snapshot.items_created, 1);
    assert_eq!(
        snapshot.errors, 2,
        "corrupt FLAC and corrupt m4a counted, not fatal"
    );
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        1
    );

    // Empty-root guard: after removing every audio file the existing catalog
    // survives a scan (a vanished mount must never wipe rows).
    std::fs::remove_dir_all(root.join("Good")).expect("remove Good dir");
    std::fs::remove_file(root.join("broken.flac")).expect("remove broken");
    std::fs::remove_file(root.join("ignored.m4a")).expect("remove m4a");
    let empty = app.scan_via_coordinator(lib).await;
    assert_eq!(empty.phase, ScanPhase::Completed);
    assert_eq!(empty.files_total, 0);
    assert_eq!(empty.items_created, 0);
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        1,
        "empty root may not prune"
    );

    // Missing/unreadable root fails the scan (empty-root guard still counts).
    let missing_root = app.dir.path().join("does-not-exist");
    let missing_lib = app.insert_listen_library("Missing", &missing_root).await;
    let failed = app.scan_via_coordinator(missing_lib).await;
    assert_eq!(failed.phase, ScanPhase::Failed, "snapshot: {failed:?}");
    assert!(failed.done);
    assert!(failed.error.is_some());
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            missing_lib
        )
        .await,
        0
    );
}

#[tokio::test]
async fn cancelled_scan_skips_persisting_and_pruning() {
    let app = TestApp::new().await;
    let root = app.library_root("cancel");
    seed_music_library(&root);
    let lib = app.insert_listen_library("Cancel", &root).await;
    app.scan_direct(lib).await;
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        4
    );

    // New file + immediate cancellation before the scanner runs: nothing is
    // persisted.
    write_flac(
        &root,
        "Ada/Dawn/03 Bonus.flac",
        &FlacSpec::new("Bonus Track")
            .artist(ARTIST_ADA)
            .album_artist(ARTIST_ADA)
            .album(ALBUM_DAWN)
            .track_no(3)
            .duration_secs(45),
    );
    let library = crate::auth::acl::get_library(&app.state.db, lib)
        .await
        .expect("library row");
    let accepted =
        crate::scanners::spawn_library_scan(&app.state, &library, "test").expect("spawn scan");
    assert!(
        crate::scanners::cancel_scan(&app.state, &accepted.scan_id),
        "scan must be cancellable while queued/running"
    );
    let mut terminal = None;
    for _ in 0..400 {
        if let Some(snapshot) = app.state.jobs.scan(&accepted.scan_id)
            && snapshot.done
        {
            terminal = Some(snapshot);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let snapshot = terminal.expect("cancelled scan did not finish");
    assert_eq!(
        snapshot.phase,
        ScanPhase::Cancelled,
        "snapshot: {snapshot:?}"
    );
    assert!(snapshot.cancelled);
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        4,
        "cancelled scan must not add the new file"
    );

    // Cancellation also skips prune: a removed file's track stays until a
    // later successful scan.
    std::fs::remove_file(root.join("Bands/Beta/01 First Signal.flac")).expect("remove file");
    let accepted =
        crate::scanners::spawn_library_scan(&app.state, &library, "test").expect("spawn scan");
    assert!(crate::scanners::cancel_scan(&app.state, &accepted.scan_id));
    for _ in 0..400 {
        if let Some(snapshot) = app.state.jobs.scan(&accepted.scan_id)
            && snapshot.done
        {
            assert_eq!(snapshot.phase, ScanPhase::Cancelled);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        count_library(
            &app,
            "SELECT COUNT(*) FROM listen_tracks WHERE library_id = ?1",
            lib
        )
        .await,
        4,
        "cancelled scan must not prune"
    );

    // A normal scan afterwards catches up: both the new file and the removal.
    let recovered = app.scan_via_coordinator(lib).await;
    assert_eq!(recovered.phase, ScanPhase::Completed);
    assert_eq!(recovered.items_created, 1);
    let titles: Vec<String> =
        sqlx::query_scalar("SELECT title FROM listen_tracks WHERE library_id = ?1 ORDER BY title")
            .bind(lib)
            .fetch_all(app.state.db.library())
            .await
            .expect("track titles");
    assert_eq!(
        titles,
        vec![
            "Bonus Track".to_owned(),
            TITLE_CITY.to_owned(),
            TITLE_EVENING.to_owned(),
            TITLE_MORNING.to_owned(),
        ]
    );
}
