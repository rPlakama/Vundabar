//! Watch scanner integration tests: NFO/probe persistence, streams/chapters/
//! segments/attachments, artwork pipeline, idempotency, read-only guard and
//! prune/empty-root safety.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod watch_support;

use axum::http::StatusCode;
use serde_json::json;
use vundabar_types::watch::{
    WatchItemCard, WatchItemDetail, WatchItemKind, WatchItemsPage, WatchSeriesDetail,
};
use vundabar_types::events::ScanPhase;

use common::TestApp;
use watch_support::{
    assert_completed, copy_tree, db_i64, db_row, db_string, fixture_root, get_with_headers,
    insert_watch_library, row_i64, row_string, scalar, scan_fixture, scan_now, tree_snapshot,
};

fn episode_of<'a>(cards: &'a [WatchItemCard], season: i32, episode: i32) -> &'a WatchItemCard {
    cards
        .iter()
        .find(|card| card.kind == WatchItemKind::Episode
            && card.season_number == Some(season)
            && card.episode_number == Some(episode))
        .unwrap_or_else(|| panic!("episode S{season:02}E{episode:02} not found in {cards:?}"))
}

#[tokio::test]
async fn scan_populates_catalog_nfo_streams_chapters_and_segments() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, snapshot) = scan_fixture(&app, json!({})).await;
    assert_eq!(snapshot.files_total, 4);
    assert_eq!(snapshot.files_done, 4);
    assert_eq!(snapshot.items_created, 4);
    assert_eq!(snapshot.items_updated, 0);
    assert_eq!(snapshot.items_skipped, 0);
    assert_eq!(snapshot.errors, 0);

    // --- catalog listing ---------------------------------------------------
    let response = admin
        .get(&format!("/api/v1/watch/libraries/{library_id}/items?limit=50"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let page: WatchItemsPage = response.json();
    assert_eq!(page.library.id, library_id);
    assert_eq!(page.library.entry_count, Some(4));
    assert_eq!(page.page.total, Some(4));
    assert_eq!(page.items.len(), 4);
    assert!(page.next_cursor.is_none());
    let film = page
        .items
        .iter()
        .find(|card| card.kind == WatchItemKind::Film)
        .expect("film card");
    let e01 = episode_of(&page.items, 1, 1);
    let e02 = episode_of(&page.items, 1, 2);
    let s02e01 = episode_of(&page.items, 2, 1);
    let series_id = e01.series_id.expect("episode series id");
    assert_eq!(e02.series_id, Some(series_id));
    assert_eq!(s02e01.series_id, Some(series_id));

    // Cards: film metadata + episode subtitle/poster fallback.
    assert_eq!(film.title, "Test Film");
    assert_eq!(film.subtitle, None);
    assert_eq!(film.year, Some(2020));
    assert_eq!(film.duration_ms, 1500);
    assert_eq!(
        film.poster_url.as_deref(),
        Some(format!("/api/v1/watch/artwork/{}/poster", film.id).as_str())
    );
    assert!(film.backdrop_url.is_some());
    assert!(!film.favorite);
    assert!(film.progress.is_none());
    assert_eq!(film.progress_pct, 0.0);
    assert!(film.palette_seed.is_some());
    assert_eq!(e01.title, "Episode 1");
    assert_eq!(e01.subtitle.as_deref(), Some("Test Show"));
    assert_eq!(e01.year, Some(2021));
    assert_eq!(e02.title, "Episode 2");
    assert_eq!(
        e01.poster_url.as_deref(),
        Some(format!("/api/v1/watch/artwork/{}/poster", e01.id).as_str())
    );
    assert_eq!(
        e01.backdrop_url.as_deref(),
        Some(format!("/api/v1/watch/artwork/{}/backdrop", e01.id).as_str())
    );
    assert!(e01.palette_seed.is_some());

    // --- film detail (movie NFO) -------------------------------------------
    let response = admin.get(&format!("/api/v1/watch/items/{}", film.id)).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let detail: WatchItemDetail = response.json();
    assert_eq!(detail.item.title, "Test Film");
    assert_eq!(detail.item.kind, WatchItemKind::Film);
    assert_eq!(detail.rating, Some(7.5));
    assert_eq!(detail.genres, vec!["Drama", "Sci-Fi"]);
    assert_eq!(detail.tags, vec!["fixture", "sci-fi"]);
    assert_eq!(detail.studios, vec!["Fixture Studio"]);
    assert_eq!(detail.people.len(), 2);
    assert_eq!(detail.people[0].name, "Ada Actor");
    assert_eq!(detail.people[0].role, "actor");
    assert_eq!(detail.people[0].character.as_deref(), Some("Lead"));
    assert_eq!(detail.people[1].name, "Dana Director");
    assert_eq!(detail.people[1].role, "director");
    assert_eq!(detail.people[1].character, None);
    assert!(detail.overview.as_deref().is_some_and(|o| o.contains("tiny deterministic film")));
    assert!(detail.series.is_none());
    assert!(detail.season.is_none());
    assert!(detail.playable);
    assert!(detail.palette.is_some());
    assert!(detail.collections.is_empty());
    assert!(detail.next_episode.is_none());
    let media = detail.media_file.as_ref().expect("film media file");
    assert_eq!(media.container, "mp4");
    assert_eq!(media.duration_ms, 1500);
    assert_eq!(media.width, Some(320));
    assert_eq!(media.height, Some(180));
    assert_eq!(media.video_codec.as_deref(), Some("h264"));
    assert_eq!(media.audio_codec.as_deref(), Some("aac"));
    assert!(media.size_bytes > 10_000);
    let kind_count = |kind: &str| detail.streams.iter().filter(|s| s.kind == kind).count();
    assert_eq!(kind_count("video"), 1);
    assert_eq!(kind_count("audio"), 1);
    assert_eq!(kind_count("subtitle"), 1);
    assert_eq!(kind_count("attachment"), 0);
    let film_video = detail.streams.iter().find(|s| s.kind == "video").expect("film video");
    assert_eq!(film_video.codec, "h264");
    assert_eq!((film_video.width, film_video.height), (Some(320), Some(180)));
    let film_sub = detail.streams.iter().find(|s| s.kind == "subtitle").expect("film sub");
    assert!(film_sub.is_external);
    assert_eq!(film_sub.language.as_deref(), Some("en"));
    assert_eq!(film_sub.codec, "subrip");
    assert!(detail.chapters.is_empty());
    assert!(detail.segments.is_empty());

    // --- E01 detail (probe: 2 audio, embedded subtitle, attachment, chapters) ---
    let response = admin.get(&format!("/api/v1/watch/items/{}", e01.id)).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let detail: WatchItemDetail = response.json();
    assert_eq!(detail.item.title, "Episode 1");
    assert_eq!(detail.item.kind, WatchItemKind::Episode);
    assert_eq!(detail.item.season_number, Some(1));
    assert_eq!(detail.item.episode_number, Some(1));
    assert_eq!(detail.genres, vec!["Drama"]);
    assert_eq!(detail.tags, vec!["fixture"]);
    assert_eq!(detail.studios, vec!["Fixture Studio"]);
    assert!(detail.people.is_empty());
    assert_eq!(detail.rating, None);
    assert!(
        detail.overview.as_deref().is_some_and(|o| o.contains("tiny deterministic series")),
        "episodes inherit the series overview when no episode NFO exists"
    );
    let series_summary = detail.series.as_ref().expect("series summary on episode");
    assert_eq!(series_summary.id, series_id);
    assert_eq!(series_summary.title, "Test Show");
    assert_eq!(series_summary.year, Some(2021));
    assert_eq!(series_summary.season_count, 2);
    assert_eq!(series_summary.episode_count, 3);
    assert!(series_summary.poster_url.is_some());
    let season = detail.season.as_ref().expect("season summary on episode");
    assert_eq!(season.season_number, 1);
    assert_eq!(season.title, "Season 01");
    assert_eq!(season.poster_url, series_summary.poster_url);
    assert_eq!(detail.next_episode.as_ref().map(|c| c.id), Some(e02.id));
    assert!(detail.playable);
    assert!(detail.palette.is_some());
    let media = detail.media_file.as_ref().expect("E01 media file");
    assert_eq!(media.container, "mkv");
    assert_eq!(media.duration_ms, 1521);
    assert_eq!(media.video_codec.as_deref(), Some("h264"));
    assert_eq!(media.audio_codec.as_deref(), Some("aac"));
    assert_eq!(media.label.as_deref(), Some("1080p"));
    let e01_media_file_id = media.id;

    let video: Vec<_> = detail.streams.iter().filter(|s| s.kind == "video").collect();
    assert_eq!(video.len(), 1);
    assert_eq!(video[0].codec, "h264");
    assert_eq!(video[0].profile.as_deref(), Some("Main"));
    assert_eq!(video[0].level, Some(12));
    assert_eq!((video[0].width, video[0].height), (Some(320), Some(180)));
    let audio: Vec<_> = detail.streams.iter().filter(|s| s.kind == "audio").collect();
    assert_eq!(audio.len(), 2, "E01 has two audio tracks");
    assert_eq!(audio[0].index, 1);
    assert_eq!(audio[0].language.as_deref(), Some("eng"));
    assert_eq!(audio[0].title.as_deref(), Some("English"));
    assert!(audio[0].is_default);
    assert_eq!(audio[0].channels, Some(2));
    assert_eq!(audio[1].index, 2);
    assert_eq!(audio[1].language.as_deref(), Some("jpn"));
    assert!(!audio[1].is_default);
    let subtitles: Vec<_> = detail.streams.iter().filter(|s| s.kind == "subtitle").collect();
    assert_eq!(subtitles.len(), 2, "1 embedded + 1 external sidecar subtitle");
    let embedded = subtitles.iter().find(|s| !s.is_external).expect("embedded subtitle");
    assert_eq!(embedded.index, 3);
    assert_eq!(embedded.codec, "subrip");
    assert_eq!(embedded.language.as_deref(), Some("eng"));
    assert_eq!(embedded.title.as_deref(), Some("English"));
    let external = subtitles.iter().find(|s| s.is_external).expect("external subtitle");
    assert_eq!(external.language.as_deref(), Some("en"));
    assert_eq!(external.codec, "subrip");
    assert!(external.index > 4);
    let attachments: Vec<_> = detail.streams.iter().filter(|s| s.kind == "attachment").collect();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].codec, "font/ttf");
    assert_eq!(attachments[0].index, 4);

    assert_eq!(detail.chapters.len(), 2);
    assert_eq!(detail.chapters[0].start_ms, 0);
    assert_eq!(detail.chapters[0].end_ms, Some(750));
    assert_eq!(detail.chapters[0].title.as_deref(), Some("Opening"));
    assert_eq!(detail.chapters[1].start_ms, 750);
    assert_eq!(detail.chapters[1].end_ms, Some(1500));
    assert_eq!(detail.chapters[1].title.as_deref(), Some("Closing"));
    let segments: Vec<_> = detail.segments.iter().map(|s| (s.kind.as_str(), s.start_ms, s.end_ms, s.source.as_str())).collect();
    assert_eq!(
        segments,
        vec![("intro", 0, 750, "auto"), ("outro", 750, 1500, "auto")]
    );

    // --- E02: single audio, no subs/chapters/attachments --------------------
    let detail: WatchItemDetail = admin
        .get(&format!("/api/v1/watch/items/{}", e02.id))
        .await
        .json();
    assert_eq!(detail.streams.iter().filter(|s| s.kind == "audio").count(), 1);
    assert_eq!(detail.streams.iter().filter(|s| s.kind == "subtitle").count(), 0);
    assert_eq!(detail.streams.iter().filter(|s| s.kind == "attachment").count(), 0);
    assert!(detail.chapters.is_empty());
    assert!(detail.segments.is_empty());
    assert!(detail.next_episode.is_some(), "E02 has S02E01 as next episode");

    // --- S02E01: MP4, one audio ---------------------------------------------
    let detail: WatchItemDetail = admin
        .get(&format!("/api/v1/watch/items/{}", s02e01.id))
        .await
        .json();
    assert_eq!(detail.media_file.as_ref().map(|m| m.container.as_str()), Some("mp4"));
    assert_eq!(detail.streams.iter().filter(|s| s.kind == "audio").count(), 1);
    assert_eq!(detail.streams.iter().filter(|s| s.kind == "video").count(), 1);
    assert!(detail.next_episode.is_none());

    // --- series detail ------------------------------------------------------
    let response = admin.get(&format!("/api/v1/watch/series/{series_id}")).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let series: WatchSeriesDetail = response.json();
    assert_eq!(series.series.title, "Test Show");
    assert_eq!(series.series.year, Some(2021));
    assert_eq!(series.series.rating, None);
    assert_eq!(series.series.season_count, 2);
    assert_eq!(series.series.episode_count, 3);
    assert_eq!(
        series.series.poster_url.as_deref(),
        Some(format!("/api/v1/watch/artwork/series/{series_id}/poster").as_str())
    );
    assert_eq!(
        series.series.backdrop_url.as_deref(),
        Some(format!("/api/v1/watch/artwork/series/{series_id}/backdrop").as_str())
    );
    assert!(series.palette.is_some());
    assert!(!series.favorite);
    assert!(series.next_up.is_none(), "no progress => no next up");
    assert!(series.similar.iter().any(|card| card.id == film.id), "film shares the Drama genre");
    assert!(series.collections.is_empty());
    assert_eq!(series.seasons.len(), 2);
    assert_eq!(series.seasons[0].season.season_number, 1);
    assert_eq!(series.seasons[0].season.title, "Season 01");
    assert_eq!(series.seasons[0].season.poster_url, series.series.poster_url);
    assert_eq!(
        series.seasons[0].episodes.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![e01.id, e02.id]
    );
    assert_eq!(series.seasons[1].season.season_number, 2);
    assert_eq!(series.seasons[1].episodes.len(), 1);
    assert_eq!(series.seasons[1].episodes[0].id, s02e01.id);

    // --- persisted DB shape -------------------------------------------------
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_series").await, 1);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_seasons").await, 2);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_items").await, 4);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_media_files").await, 4);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_chapters").await, 2);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_segments").await, 2);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_attachments").await, 1);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_item_genres").await, 5);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_item_tags").await, 5);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_item_studios").await, 4);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_item_people").await, 2);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_genres").await, 2);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_people").await, 2);

    // Re-query E01's media file row from the DB by id.
    let row = db_row(
        &app,
        "SELECT id, fs_path, container, duration_ms FROM watch_media_files WHERE id = ?1",
        e01_media_file_id,
    )
    .await
    .expect("E01 media row");
    let e01_media_id = row_i64(&row, "id");
    assert_eq!(e01_media_id, e01_media_file_id);
    let fs_path = row_string(&row, "fs_path");
    let canonical_root = std::fs::canonicalize(fixture_root()).expect("canonical fixture root");
    assert!(
        std::path::Path::new(&fs_path).starts_with(&canonical_root),
        "fs_path must be canonical within the library root"
    );
    assert_eq!(row_string(&row, "container"), "mkv");
    assert_eq!(row_i64(&row, "duration_ms"), 1521);

    let attachment = db_row(
        &app,
        "SELECT attachment_index, stream_index, file_name, mime_type FROM watch_attachments WHERE media_file_id = ?1",
        e01_media_id,
    )
    .await
    .expect("attachment row");
    assert_eq!(row_i64(&attachment, "attachment_index"), 0);
    assert_eq!(row_i64(&attachment, "stream_index"), 4);
    assert_eq!(row_string(&attachment, "file_name"), "Font.ttf");
    assert_eq!(row_string(&attachment, "mime_type"), "font/ttf");

    let external = db_row(
        &app,
        "SELECT stream_index, ext_path, language, is_external, codec FROM watch_streams
         WHERE media_file_id = ?1 AND is_external = 1",
        e01_media_id,
    )
    .await
    .expect("external subtitle row");
    assert_eq!(row_i64(&external, "is_external"), 1);
    assert_eq!(row_i64(&external, "stream_index"), 5);
    assert_eq!(row_string(&external, "language"), "en");
    assert_eq!(row_string(&external, "codec"), "subrip");
    let ext_path = row_string(&external, "ext_path");
    assert!(std::path::Path::new(&ext_path).starts_with(&canonical_root));
    assert!(std::path::Path::new(&ext_path).is_file());

    // Palette + artwork caches: film/handled item art + series art + inherited
    // episode palettes.
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_items WHERE palette_seed IS NOT NULL").await, 4);
    assert_eq!(
        db_i64(&app, "SELECT count(*) FROM watch_media_files WHERE library_id = ?1", library_id).await,
        Some(4)
    );
    assert_eq!(
        db_i64(&app, "SELECT palette_seed FROM watch_items WHERE id = ?1", e01.id).await,
        e01.palette_seed.map(i64::from)
    );
    let media_palette_count: i64 = sqlx::query_scalar("SELECT count(*) FROM palette_cache WHERE space = 'watch'")
        .fetch_one(app.state.db.media())
        .await
        .expect("palette_cache count");
    assert_eq!(media_palette_count, 4, "film + 3 episodes + series palettes");
    let media_artwork_count: i64 = sqlx::query_scalar("SELECT count(*) FROM artwork_cache WHERE space = 'watch'")
        .fetch_one(app.state.db.media())
        .await
        .expect("artwork_cache count");
    assert_eq!(media_artwork_count, 4, "film poster/backdrop + series poster/backdrop");

    // The fixture root was passed to the scanner via a direct path; the DB
    // stores the canonical form.
    assert!(db_string(&app, "SELECT fs_path FROM watch_media_files WHERE id = ?1", e01_media_id).await.is_some());
}

#[tokio::test]
async fn artwork_is_served_with_etag_and_missing_artwork_is_not_advertised() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    let page: WatchItemsPage = admin
        .get(&format!("/api/v1/watch/libraries/{library_id}/items?limit=50"))
        .await
        .json();
    let film = page.items.iter().find(|c| c.kind == WatchItemKind::Film).expect("film");
    let e01 = episode_of(&page.items, 1, 1);
    let series_id = e01.series_id.expect("series id");

    // Film poster: JPEG bytes, ETag, private cache, 304 on If-None-Match.
    let response = admin.get(&format!("/api/v1/watch/artwork/{}/poster", film.id)).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(response.header("content-type").as_deref(), Some("image/jpeg"));
    assert!(response.body.starts_with(&[0xFF, 0xD8, 0xFF]), "served bytes are a JPEG");
    let film_poster_bytes = response.body.clone();
    let etag = response.header("etag").expect("etag header");
    assert!(etag.starts_with('"') && etag.ends_with('"'));
    let cache_control = response.header("cache-control").expect("cache-control");
    assert!(cache_control.contains("private"), "got {cache_control}");
    let not_modified = get_with_headers(
        &admin,
        &format!("/api/v1/watch/artwork/{}/poster", film.id),
        &[("if-none-match", &etag)],
    )
    .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    assert!(not_modified.body.is_empty());
    assert_eq!(not_modified.header("etag").as_deref(), Some(etag.as_str()));

    // Backdrop + series poster resolve; episodes fall back to series artwork.
    let backdrop = admin.get(&format!("/api/v1/watch/artwork/{}/backdrop", film.id)).await;
    assert_eq!(backdrop.status, StatusCode::OK);
    assert_eq!(backdrop.header("content-type").as_deref(), Some("image/jpeg"));
    // Series artwork has an explicit, collision-free URL; the series detail
    // URL is distinct from the film poster even though `series_id == film.id`.
    let series_poster = admin
        .get(&format!("/api/v1/watch/artwork/series/{series_id}/poster"))
        .await;
    assert_eq!(series_poster.status, StatusCode::OK);
    assert_eq!(series_poster.header("content-type").as_deref(), Some("image/jpeg"));
    assert_ne!(series_poster.body, film_poster_bytes, "series art differs from film art");
    // `{id}` = episode id resolves the item first, then falls back to series art.
    let episode_fallback = admin.get(&format!("/api/v1/watch/artwork/{}/poster", e01.id)).await;
    assert_eq!(episode_fallback.status, StatusCode::OK);
    assert_eq!(episode_fallback.body, series_poster.body);
    let episode_url = e01.poster_url.as_deref().expect("episode poster url");
    let from_dto = admin.get(episode_url).await;
    assert_eq!(from_dto.status, StatusCode::OK);
    assert_eq!(from_dto.body, series_poster.body);
    // Unknown kind / unknown entry => 404 envelope.
    let logo = admin.get(&format!("/api/v1/watch/artwork/{}/logo", film.id)).await;
    assert_eq!(logo.status, StatusCode::NOT_FOUND);
    assert_eq!(logo.error_code().as_deref(), Some("not_found"));
    let bogus_kind = admin.get(&format!("/api/v1/watch/artwork/{}/banner", film.id)).await;
    assert_eq!(bogus_kind.status, StatusCode::NOT_FOUND);
    let missing = admin.get("/api/v1/watch/artwork/999999/poster").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // --- artwork-less library: no poster advertised, no 404 image requests ---
    let no_art_root = app.dir.path().join("watch-no-art");
    copy_tree(&fixture_root(), &no_art_root);
    std::fs::remove_file(no_art_root.join("Films/Test Film (2020)/poster.jpg")).expect("rm film poster");
    std::fs::remove_file(no_art_root.join("Series/Test Show/poster.jpg")).expect("rm series poster");

    let no_art_library = insert_watch_library(&app, "No Art", "films", &no_art_root, json!({})).await;
    let snapshot = scan_now(&app, no_art_library).await;
    assert_completed(&snapshot);
    let page: WatchItemsPage = admin
        .get(&format!("/api/v1/watch/libraries/{no_art_library}/items?limit=50"))
        .await
        .json();
    assert_eq!(page.items.len(), 4);
    let film = page.items.iter().find(|c| c.kind == WatchItemKind::Film).expect("film");
    let e01 = episode_of(&page.items, 1, 1);
    assert_eq!(film.poster_url, None, "no poster file => poster_url must be None");
    assert!(film.backdrop_url.is_some(), "backdrop still exists");
    assert_eq!(e01.poster_url, None);
    assert!(e01.backdrop_url.is_some(), "episodes inherit the series backdrop");
    assert_eq!(
        admin.get(&format!("/api/v1/watch/artwork/{}/poster", film.id)).await.status,
        StatusCode::NOT_FOUND
    );
    let series_poster = admin
        .get(&format!(
            "/api/v1/watch/artwork/series/{}/poster",
            e01.series_id.expect("series id")
        ))
        .await;
    assert_eq!(series_poster.status, StatusCode::NOT_FOUND);
    let backdrop = admin.get(&format!("/api/v1/watch/artwork/{}/backdrop", film.id)).await;
    assert_eq!(backdrop.status, StatusCode::OK);
    let detail: WatchItemDetail = admin.get(&format!("/api/v1/watch/items/{}", film.id)).await.json();
    assert!(detail.palette.is_some(), "backdrop still yields a palette");
}

#[tokio::test]
async fn second_scan_skips_unchanged_files_and_never_writes_the_library_root() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let fixture = fixture_root();
    let before = tree_snapshot(&fixture);

    let library_id = insert_watch_library(&app, "Read Only", "series", &fixture, json!({})).await;
    let first = scan_now(&app, library_id).await;
    assert_completed(&first);
    assert_eq!(first.files_total, 4);
    assert_eq!(first.items_created, 4);
    assert_eq!(first.items_updated, 0);
    assert_eq!(first.items_skipped, 0);

    let counts_after_first = (
        scalar(&app, "SELECT count(*) FROM watch_items").await,
        scalar(&app, "SELECT count(*) FROM watch_media_files").await,
        scalar(&app, "SELECT count(*) FROM watch_streams").await,
        scalar(&app, "SELECT count(*) FROM watch_chapters").await,
        scalar(&app, "SELECT count(*) FROM watch_segments").await,
        scalar(&app, "SELECT count(*) FROM watch_attachments").await,
    );
    assert_eq!(counts_after_first.0, 4);
    assert_eq!(counts_after_first.4, 2);

    // Second scan: every file hits the `(size, mtime)` stat-gate.
    let second = scan_now(&app, library_id).await;
    assert_completed(&second);
    assert_eq!(second.files_total, 4);
    assert_eq!(second.items_created, 0);
    assert_eq!(second.items_updated, 0);
    assert_eq!(second.items_skipped, 4);
    assert_eq!(second.files_done, 4);
    let counts_after_second = (
        scalar(&app, "SELECT count(*) FROM watch_items").await,
        scalar(&app, "SELECT count(*) FROM watch_media_files").await,
        scalar(&app, "SELECT count(*) FROM watch_streams").await,
        scalar(&app, "SELECT count(*) FROM watch_chapters").await,
        scalar(&app, "SELECT count(*) FROM watch_segments").await,
        scalar(&app, "SELECT count(*) FROM watch_attachments").await,
    );
    assert_eq!(counts_after_first, counts_after_second);

    // The committed fixture tree is untouched: same files, sizes and mtimes.
    let after = tree_snapshot(&fixture);
    assert_eq!(before, after, "scanner must not write/rename/delete inside the library root");
}

#[tokio::test]
async fn prune_removes_deleted_files_but_empty_or_missing_root_never_prunes() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let root = app.dir.path().join("watch-prune");
    copy_tree(&fixture_root(), &root);
    let library_id = insert_watch_library(&app, "Prune", "series", &root, json!({})).await;
    let first = scan_now(&app, library_id).await;
    assert_completed(&first);
    assert_eq!(first.items_created, 4);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_items").await, 4);

    // Delete S02E01-1080p.mp4 (and nothing else) and rescan.
    std::fs::remove_file(root.join("Series/Test Show/Season 02/Test.Show.S02E01.1080p.mp4"))
        .expect("remove S02E01");
    let second = scan_now(&app, library_id).await;
    assert_completed(&second);
    assert_eq!(second.files_total, 3);
    assert_eq!(second.items_created, 0);
    assert_eq!(second.items_updated, 0);
    assert_eq!(second.items_skipped, 3);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_items").await, 3);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_media_files").await, 3);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_seasons").await, 1);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_series").await, 1);
    // The orphaned season/item cache rows were pruned too.
    let palette_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM palette_cache WHERE space = 'watch' AND entry_id = 4")
        .fetch_one(app.state.db.media())
        .await
        .expect("palette rows");
    assert_eq!(palette_rows, 0, "stale palette cache for removed item is cleaned");

    // Empty-root guard: remove every remaining video. Rescan completes with
    // zero files and must NOT prune the existing catalog.
    for rel in [
        "Films/Test Film (2020)/Test Film (2020).mp4",
        "Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv",
        "Series/Test Show/Season 01/Test.Show.S01E02.1080p.mkv",
    ] {
        std::fs::remove_file(root.join(rel)).expect("remove video");
    }
    let third = scan_now(&app, library_id).await;
    assert_completed(&third);
    assert_eq!(third.files_total, 0);
    assert_eq!(third.items_created, 0);
    assert_eq!(third.items_updated, 0);
    assert_eq!(third.items_skipped, 0);
    assert_eq!(
        scalar(&app, "SELECT count(*) FROM watch_items").await,
        3,
        "empty-root guard must never prune"
    );
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_media_files").await, 3);

    // Missing root (vanished mount): scan fails and never prunes.
    std::fs::remove_dir_all(&root).expect("remove root");
    let fourth = scan_now(&app, library_id).await;
    assert_eq!(fourth.phase, ScanPhase::Failed);
    assert!(fourth.error.is_some());
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_items").await, 3);
    assert_eq!(scalar(&app, "SELECT count(*) FROM watch_media_files").await, 3);
}
