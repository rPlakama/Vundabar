//! Watch home shelves + user-state integration tests: continue watching,
//! next up, recently added, progress/played/favorite/series-favorite flows,
//! likes/history/continue lists and their pagination.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod watch_support;

use axum::http::StatusCode;
use serde_json::json;
use vundabar_types::OkResponse;
use vundabar_types::watch::{
    WatchHomeDto, WatchItemCard, WatchItemDetail, WatchItemKind, WatchItemsPage, WatchListDto,
    WatchProgressDto, WatchSeriesDetail,
};

use common::TestApp;
use watch_support::{member, scan_fixture};

fn episode_of(cards: &[WatchItemCard], season: i32, episode: i32) -> WatchItemCard {
    cards
        .iter()
        .find(|card| {
            card.kind == WatchItemKind::Episode
                && card.season_number == Some(season)
                && card.episode_number == Some(episode)
        })
        .unwrap_or_else(|| panic!("episode S{season:02}E{episode:02} not found"))
        .clone()
}

fn ids(items: &[WatchItemCard]) -> Vec<i64> {
    items.iter().map(|card| card.id).collect()
}

#[tokio::test]
async fn home_shelves_progress_played_favorites_and_lists() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    let bob = member(&app, "bob", &[library_id]).await;

    let page: WatchItemsPage = bob
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?limit=50"
        ))
        .await
        .json();
    let film = page
        .items
        .iter()
        .find(|c| c.kind == WatchItemKind::Film)
        .expect("film")
        .clone();
    let e01 = episode_of(&page.items, 1, 1);
    let e02 = episode_of(&page.items, 1, 2);
    let s02e01 = episode_of(&page.items, 2, 1);
    let series_id = e01.series_id.expect("series id");

    // --- initial home: no progress, recently added ordered id desc ---------
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert_eq!(home.libraries.len(), 1);
    assert_eq!(home.libraries[0].id, library_id);
    assert_eq!(home.libraries[0].entry_count, Some(4));
    assert!(home.continue_watching.is_empty());
    assert!(home.next_up.is_empty());
    assert_eq!(
        ids(&home.recently_added),
        vec![s02e01.id, e02.id, e01.id, film.id]
    );
    let libs: Vec<vundabar_types::LibraryDto> = bob.get("/api/v1/watch/libraries").await.json();
    assert_eq!(libs.len(), 1);
    assert_eq!(libs[0].id, library_id);

    // --- progress on E01: continue watching + next up ----------------------
    let response = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 500, "duration_ms": 1500})),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let progress: WatchProgressDto = response.json();
    assert_eq!(progress.position_ms, 500);
    assert_eq!(progress.duration_ms, 1500);
    assert!(!progress.watched);
    assert!(progress.updated_at > 0);

    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert_eq!(home.continue_watching.len(), 1);
    let cont = &home.continue_watching[0];
    assert_eq!(cont.id, e01.id);
    assert_eq!(cont.progress.as_ref().map(|p| p.position_ms), Some(500));
    assert!((cont.progress_pct - 500.0 / 1500.0 * 100.0).abs() < 0.01);
    assert_eq!(home.next_up.len(), 1);
    assert_eq!(
        home.next_up[0].id, e02.id,
        "next up after in-progress E01 is E02"
    );
    assert_eq!(home.next_up[0].subtitle.as_deref(), Some("Test Show"));
    assert_eq!(home.recently_added.len(), 4);

    // `/watch/continue` mirrors the shelf; `/watch/history` lists progress rows.
    let continue_page: WatchListDto = bob.get("/api/v1/watch/continue").await.json();
    assert_eq!(ids(&continue_page.items), vec![e01.id]);
    assert_eq!(continue_page.page.limit, 24);
    assert!(continue_page.page.next_cursor.is_none());
    let history: WatchListDto = bob.get("/api/v1/watch/history").await.json();
    assert_eq!(ids(&history.items), vec![e01.id]);
    assert_eq!(
        history.items[0].progress.as_ref().map(|p| p.watched),
        Some(false)
    );

    // --- auto-watch at >= 90% ------------------------------------------------
    let dto: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 1400, "duration_ms": 1500})),
        )
        .await
        .json();
    assert!(dto.watched, "position/duration >= 0.9 auto-marks watched");
    assert_eq!(dto.position_ms, 1400);
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert!(
        home.continue_watching.is_empty(),
        "watched item leaves continue watching"
    );
    assert_eq!(home.next_up[0].id, e02.id);

    // Explicit watched:false wins over the auto rule.
    let dto: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 1400, "duration_ms": 1500, "watched": false})),
        )
        .await
        .json();
    assert!(!dto.watched);
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert_eq!(home.continue_watching.len(), 1);

    // --- mark E02 played: next up advances to S02E01 ------------------------
    let played: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/played", e02.id),
            Some(json!({"watched": true})),
        )
        .await
        .json();
    assert!(played.watched);
    assert_eq!(played.position_ms, played.duration_ms);
    assert!(played.duration_ms > 1000);
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert_eq!(ids(&home.continue_watching), vec![e01.id]);
    assert_eq!(home.next_up.len(), 1);
    assert_eq!(
        home.next_up[0].id, s02e01.id,
        "after E02 the next up episode is S02E01"
    );
    let history: WatchListDto = bob.get("/api/v1/watch/history").await.json();
    assert_eq!(history.items.len(), 2);
    assert_eq!(history.items[0].id, e02.id, "most recently updated first");
    assert_eq!(history.items[1].id, e01.id);

    // --- unmark played resets progress and next up --------------------------
    let reset: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/played", e02.id),
            Some(json!({"watched": false})),
        )
        .await
        .json();
    assert!(!reset.watched);
    assert_eq!(reset.position_ms, 0);
    let reset: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/played", e01.id),
            Some(json!({"watched": false})),
        )
        .await
        .json();
    assert!(!reset.watched);
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert!(home.continue_watching.is_empty());
    assert!(home.next_up.is_empty(), "no engaged progress => no next up");
    assert!(
        bob.get("/api/v1/watch/history")
            .await
            .json::<WatchListDto>()
            .items
            .is_empty()
    );

    // --- clamping / defaults / explicit watched:true with position 0 --------
    let dto: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 999_999, "duration_ms": 1500})),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 1500);
    assert!(dto.watched);
    let dto: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 100})),
        )
        .await
        .json();
    assert_eq!(
        dto.duration_ms, e01.duration_ms,
        "duration omitted => item duration"
    );
    assert_eq!(dto.position_ms, 100);
    assert!(!dto.watched);
    let dto: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 0, "duration_ms": 1500, "watched": true})),
        )
        .await
        .json();
    assert_eq!(
        dto.position_ms, 1500,
        "watched:true with position 0 fast-forwards"
    );
    assert!(dto.watched);
    // Invalid payload => typed validation envelope.
    let bad = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"duration_ms": 10})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad.error_code().as_deref(), Some("validation_failed"));

    // --- favorites + likes pagination ---------------------------------------
    let ok: OkResponse = bob
        .post(
            &format!("/api/v1/watch/items/{}/favorite", film.id),
            Some(json!({"favorite": true})),
        )
        .await
        .json();
    assert!(ok.ok);
    let detail: WatchItemDetail = bob
        .get(&format!("/api/v1/watch/items/{}", film.id))
        .await
        .json();
    assert!(detail.item.favorite);
    let ok: OkResponse = bob
        .post(
            &format!("/api/v1/watch/items/{}/favorite", e01.id),
            Some(json!({"favorite": true})),
        )
        .await
        .json();
    assert!(ok.ok);
    let likes: WatchListDto = bob.get("/api/v1/watch/likes").await.json();
    assert_eq!(
        ids(&likes.items),
        vec![e01.id, film.id],
        "most recently liked first"
    );

    // likes pagination (limit=1)
    let likes_p1: WatchListDto = bob.get("/api/v1/watch/likes?limit=1").await.json();
    assert_eq!(ids(&likes_p1.items), vec![e01.id]);
    let cursor = likes_p1.page.next_cursor.clone().expect("likes cursor");
    let likes_p2: WatchListDto = bob
        .get(&format!("/api/v1/watch/likes?limit=1&cursor={cursor}"))
        .await
        .json();
    assert_eq!(ids(&likes_p2.items), vec![film.id]);
    assert!(likes_p2.page.next_cursor.is_none());

    // Unfavorite film => gone from likes; item detail reflects it.
    let _: OkResponse = bob
        .post(
            &format!("/api/v1/watch/items/{}/favorite", film.id),
            Some(json!({"favorite": false})),
        )
        .await
        .json();
    let likes: WatchListDto = bob.get("/api/v1/watch/likes").await.json();
    assert_eq!(ids(&likes.items), vec![e01.id]);
    let detail: WatchItemDetail = bob
        .get(&format!("/api/v1/watch/items/{}", film.id))
        .await
        .json();
    assert!(!detail.item.favorite);

    // Series favorites use a separate likes key: series detail reflects it,
    // item favorites and `/watch/likes` are unaffected.
    let series: WatchSeriesDetail = bob
        .get(&format!("/api/v1/watch/series/{series_id}"))
        .await
        .json();
    assert!(!series.favorite);
    let ok: OkResponse = bob
        .post(
            &format!("/api/v1/watch/series/{series_id}/favorite"),
            Some(json!({"favorite": true})),
        )
        .await
        .json();
    assert!(ok.ok);
    let series: WatchSeriesDetail = bob
        .get(&format!("/api/v1/watch/series/{series_id}"))
        .await
        .json();
    assert!(series.favorite);
    let likes: WatchListDto = bob.get("/api/v1/watch/likes").await.json();
    assert_eq!(
        ids(&likes.items),
        vec![e01.id],
        "series favorite is not listed as an item like"
    );
    let e01_detail: WatchItemDetail = bob
        .get(&format!("/api/v1/watch/items/{}", e01.id))
        .await
        .json();
    assert!(e01_detail.item.favorite);
    let _: OkResponse = bob
        .post(
            &format!("/api/v1/watch/series/{series_id}/favorite"),
            Some(json!({"favorite": false})),
        )
        .await
        .json();
    let series: WatchSeriesDetail = bob
        .get(&format!("/api/v1/watch/series/{series_id}"))
        .await
        .json();
    assert!(!series.favorite);
}

#[tokio::test]
async fn progress_conflict_resolution_and_force_reset() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    let bob = member(&app, "bob", &[library_id]).await;

    let page: WatchItemsPage = bob
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?limit=50"
        ))
        .await
        .json();
    let e01 = episode_of(&page.items, 1, 1);
    let path = format!("/api/v1/watch/items/{}/progress", e01.id);
    let base_now = vundabar_server::db::now_ms();
    let t_older = base_now - 60_000;
    let t_newer = base_now - 30_000;
    let t_stale = base_now - 45_000;

    // Initial offline write preserves its real client timestamp.
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 300,
                "duration_ms": 1500,
                "client_updated_at": t_older,
            })),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 300);
    assert_eq!(dto.updated_at, t_older);

    // Newer write advances position and updated_at.
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 700,
                "duration_ms": 1500,
                "client_updated_at": t_newer,
            })),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 700);
    assert_eq!(dto.updated_at, t_newer);

    // Strictly older write is ignored and returns the existing server DTO.
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 100,
                "duration_ms": 1500,
                "client_updated_at": t_stale,
            })),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 700);
    assert_eq!(dto.updated_at, t_newer);

    // Equal timestamp is accepted (no clock-skew tolerance).
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 750,
                "duration_ms": 1500,
                "client_updated_at": t_newer,
            })),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 750);
    assert_eq!(dto.updated_at, t_newer);

    // force_reset bypasses the stale-timestamp rejection.
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 50,
                "duration_ms": 1500,
                "client_updated_at": t_stale,
                "force_reset": true,
            })),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 50);
    assert_eq!(dto.updated_at, t_stale);

    // Future client timestamp is clamped to server now.
    let before_future = vundabar_server::db::now_ms();
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 900,
                "duration_ms": 1500,
                "client_updated_at": before_future + 86_400_000,
            })),
        )
        .await
        .json();
    let after_future = vundabar_server::db::now_ms();
    assert_eq!(dto.position_ms, 900);
    assert!(
        dto.updated_at >= before_future && dto.updated_at <= after_future,
        "expected clamped updated_at in [{before_future}, {after_future}], got {}",
        dto.updated_at
    );

    // Non-positive client_updated_at writes using server time instead of rejecting.
    let before_zero = vundabar_server::db::now_ms();
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 400,
                "duration_ms": 1500,
                "client_updated_at": 0,
            })),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 400);
    assert!(dto.updated_at >= before_zero);

    // force_reset with a future client_updated_at is still clamped to server now.
    let before_reset_future = vundabar_server::db::now_ms();
    let dto: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 1100,
                "duration_ms": 1500,
                "client_updated_at": before_reset_future + 86_400_000,
                "force_reset": true,
            })),
        )
        .await
        .json();
    let after_reset_future = vundabar_server::db::now_ms();
    assert_eq!(dto.position_ms, 1100);
    assert!(dto.updated_at >= before_reset_future && dto.updated_at <= after_reset_future);

    // Concurrent old + new POST never regresses below the newer timestamp.
    let race_base = after_reset_future - 30_000;
    let _: WatchProgressDto = bob
        .post(
            &path,
            Some(json!({
                "position_ms": 100,
                "duration_ms": 1500,
                "client_updated_at": race_base,
                "force_reset": true,
            })),
        )
        .await
        .json();
    let race_old_ts = race_base + 5_000;
    let race_new_ts = race_base + 10_000;
    let (r_old, r_new) = tokio::join!(
        bob.post(
            &path,
            Some(json!({
                "position_ms": 200,
                "duration_ms": 1500,
                "client_updated_at": race_old_ts,
            })),
        ),
        bob.post(
            &path,
            Some(json!({
                "position_ms": 1250,
                "duration_ms": 1500,
                "client_updated_at": race_new_ts,
            })),
        ),
    );
    let _old_dto: WatchProgressDto = r_old.json();
    let _new_dto: WatchProgressDto = r_new.json();
    let final_detail: WatchItemDetail = bob
        .get(&format!("/api/v1/watch/items/{}", e01.id))
        .await
        .json();
    assert_eq!(
        final_detail
            .item
            .progress
            .map(|prog| (prog.position_ms, prog.updated_at)),
        Some((1250, race_new_ts))
    );
}
