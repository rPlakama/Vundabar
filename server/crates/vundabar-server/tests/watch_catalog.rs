//! Watch catalog/home/user-state integration tests: listing sort/filter/keyset
//! pagination + facets, home shelves, progress/played/favorite/likes/history
//! flows and ACL/CSRF isolation.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod watch_support;

use axum::http::StatusCode;
use serde_json::json;
use vundabar_types::watch::{
    WatchHomeDto, WatchItemCard, WatchItemDetail, WatchItemKind, WatchItemsPage, WatchListDto,
    WatchProgressDto, WatchSeriesDetail,
};
use vundabar_types::{OkResponse, WatchFacetsDto};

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

async fn listing(app: &TestApp, admin: &common::TestClient, library_id: i64, query: &str) -> WatchItemsPage {
    let response = admin
        .get(&format!("/api/v1/watch/libraries/{library_id}/items?{query}"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "listing {query}: {}", response.text());
    response.json()
}

#[tokio::test]
async fn library_listing_sorts_filters_paginates_and_exposes_facets() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;

    let all = listing(&app, &admin, library_id, "limit=50").await;
    let film = all.items.iter().find(|c| c.kind == WatchItemKind::Film).expect("film").clone();
    let e01 = episode_of(&all.items, 1, 1);
    let e02 = episode_of(&all.items, 1, 2);
    let s02e01 = episode_of(&all.items, 2, 1);
    assert_eq!(all.items.len(), 4);

    // Default sort: title asc => film, S01E01, S01E02, S02E01.
    assert_eq!(ids(&all.items), vec![film.id, e01.id, e02.id, s02e01.id]);
    // Explicit title asc agrees.
    let title_asc = listing(&app, &admin, library_id, "sort=title&order=asc").await;
    assert_eq!(ids(&title_asc.items), vec![film.id, e01.id, e02.id, s02e01.id]);
    let title_desc = listing(&app, &admin, library_id, "sort=title&order=desc").await;
    assert_eq!(ids(&title_desc.items), vec![s02e01.id, e02.id, e01.id, film.id]);

    // Year desc: episodes (2021) before the film (2020), ties by id desc.
    let year_desc = listing(&app, &admin, library_id, "sort=year&order=desc").await;
    assert_eq!(ids(&year_desc.items), vec![s02e01.id, e02.id, e01.id, film.id]);
    let year_asc = listing(&app, &admin, library_id, "sort=year&order=asc").await;
    assert_eq!(ids(&year_asc.items), vec![film.id, e01.id, e02.id, s02e01.id]);

    // Rating desc: the rated film first; unrated episodes follow.
    let rating = listing(&app, &admin, library_id, "sort=rating&order=desc").await;
    assert_eq!(rating.items[0].id, film.id);
    assert_eq!(rating.items.len(), 4);

    // Added desc: all created in one scan => id desc.
    let added = listing(&app, &admin, library_id, "sort=added&order=desc").await;
    assert_eq!(ids(&added.items), vec![s02e01.id, e02.id, e01.id, film.id]);

    // Duration: monotonically sorted in the requested direction.
    let dur_desc = listing(&app, &admin, library_id, "sort=duration&order=desc").await;
    let durations: Vec<i64> = dur_desc.items.iter().map(|c| c.duration_ms).collect();
    assert!(durations.windows(2).all(|w| w[0] >= w[1]), "{durations:?}");
    assert_eq!(dur_desc.items[0].duration_ms, 1521, "E01 is the longest file");

    // --- filters ------------------------------------------------------------
    let check = |page: &WatchItemsPage, expected: Vec<i64>| {
        let mut got = ids(&page.items);
        got.sort_unstable();
        let mut want = expected;
        want.sort_unstable();
        assert_eq!(got, want);
    };
    check(&listing(&app, &admin, library_id, "genre=Drama").await, vec![film.id, e01.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "genre=Sci-Fi").await, vec![film.id]);
    check(&listing(&app, &admin, library_id, "genre=Unknown").await, vec![]);
    check(&listing(&app, &admin, library_id, "year=2020").await, vec![film.id]);
    check(&listing(&app, &admin, library_id, "year=2021").await, vec![e01.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "studio=Fixture%20Studio").await, vec![film.id, e01.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "person=Ada%20Actor").await, vec![film.id]);
    check(&listing(&app, &admin, library_id, "person=Dana%20Director").await, vec![film.id]);
    check(&listing(&app, &admin, library_id, "tag=sci-fi").await, vec![film.id]);
    check(&listing(&app, &admin, library_id, "tag=fixture").await, vec![film.id, e01.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "q=test%20film").await, vec![film.id]);
    check(&listing(&app, &admin, library_id, "q=show").await, vec![e01.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "q=deterministic%20series").await, vec![e01.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "q=does-not-exist").await, vec![]);
    // Combined filters.
    check(
        &listing(&app, &admin, library_id, "genre=Drama&year=2021&tag=fixture&studio=Fixture%20Studio").await,
        vec![e01.id, e02.id, s02e01.id],
    );

    // Unwatched filter: mark E01 played => excluded only when `unwatched=true`.
    let played: WatchProgressDto = admin
        .post(&format!("/api/v1/watch/items/{}/played", e01.id), Some(json!({"watched": true})))
        .await
        .json();
    assert!(played.watched);
    check(&listing(&app, &admin, library_id, "unwatched=true").await, vec![film.id, e02.id, s02e01.id]);
    check(&listing(&app, &admin, library_id, "unwatched=false").await, vec![film.id, e01.id, e02.id, s02e01.id]);

    // --- keyset pagination (limit=2 => 2 pages of 2) ------------------------
    let expected = vec![film.id, e01.id, e02.id, s02e01.id];
    let page1 = listing(&app, &admin, library_id, "sort=title&order=asc&limit=2").await;
    assert_eq!(ids(&page1.items), expected[0..2].to_vec());
    assert_eq!(page1.page.limit, 2);
    assert_eq!(page1.page.total, Some(4));
    let cursor = page1.next_cursor.clone().expect("next cursor on first page");
    assert_eq!(page1.page.next_cursor.as_deref(), Some(cursor.as_str()));
    let page2 = listing(
        &app,
        &admin,
        library_id,
        &format!("sort=title&order=asc&limit=2&cursor={cursor}"),
    )
    .await;
    assert_eq!(ids(&page2.items), expected[2..4].to_vec());
    assert!(page2.next_cursor.is_none());
    assert_eq!(page2.page.total, Some(4));

    // limit=1 walk: all four pages exactly once, no duplicates/skips.
    let mut walked = Vec::new();
    let mut next: Option<String> = None;
    for _ in 0..8 {
        let query = match &next {
            Some(cursor) => format!("sort=title&order=asc&limit=1&cursor={cursor}"),
            None => "sort=title&order=asc&limit=1".to_owned(),
        };
        let page = listing(&app, &admin, library_id, &query).await;
        walked.extend(ids(&page.items));
        next = page.next_cursor.clone();
        if next.is_none() {
            break;
        }
    }
    assert_eq!(walked, expected);
    // Cursor works with other sorts too (year desc).
    let year_page1 = listing(&app, &admin, library_id, "sort=year&order=desc&limit=1").await;
    let year_cursor = year_page1.next_cursor.clone().expect("year cursor");
    let year_page2 = listing(
        &app,
        &admin,
        library_id,
        &format!("sort=year&order=desc&limit=1&cursor={year_cursor}"),
    )
    .await;
    assert_eq!(year_page2.items[0].id, e02.id);

    // Limit clamping + invalid parameters.
    let clamped = listing(&app, &admin, library_id, "limit=999").await;
    assert_eq!(clamped.page.limit, 200);
    let minimum = listing(&app, &admin, library_id, "limit=0").await;
    assert_eq!(minimum.page.limit, 1);
    let bad_sort = admin.get(&format!("/api/v1/watch/libraries/{library_id}/items?sort=bogus")).await;
    assert_eq!(bad_sort.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_sort.error_code().as_deref(), Some("validation_failed"));
    let bad_order = admin.get(&format!("/api/v1/watch/libraries/{library_id}/items?order=sideways")).await;
    assert_eq!(bad_order.status, StatusCode::UNPROCESSABLE_ENTITY);
    let bad_cursor = admin
        .get(&format!("/api/v1/watch/libraries/{library_id}/items?cursor=not-a-cursor"))
        .await;
    assert_eq!(bad_cursor.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Numeric cursor reused with a text sort is rejected.
    let cross_cursor = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?sort=added&cursor={}",
            page1.next_cursor.clone().expect("cursor")
        ))
        .await;
    assert_eq!(cross_cursor.status, StatusCode::UNPROCESSABLE_ENTITY);

    // --- facets -------------------------------------------------------------
    let response = admin
        .get(&format!("/api/v1/watch/libraries/{library_id}/facets"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let facets: WatchFacetsDto = response.json();
    assert_eq!(facets.genres, vec!["Drama", "Sci-Fi"]);
    assert_eq!(facets.years, vec![2021, 2020]);
    assert_eq!(facets.studios, vec!["Fixture Studio"]);
    assert_eq!(facets.people, vec!["Ada Actor", "Dana Director"]);
    assert_eq!(facets.tags, vec!["fixture", "sci-fi"]);

    // Unknown library => 404.
    let missing = admin.get("/api/v1/watch/libraries/999999/items").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let missing_facets = admin.get("/api/v1/watch/libraries/999999/facets").await;
    assert_eq!(missing_facets.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn home_shelves_progress_played_favorites_and_lists() {
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    let bob = member(&app, "bob", &[library_id]).await;

    let page: WatchItemsPage = bob
        .get(&format!("/api/v1/watch/libraries/{library_id}/items?limit=50"))
        .await
        .json();
    let film = page.items.iter().find(|c| c.kind == WatchItemKind::Film).expect("film").clone();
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
    assert_eq!(ids(&home.recently_added), vec![s02e01.id, e02.id, e01.id, film.id]);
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
    assert_eq!(home.next_up[0].id, e02.id, "next up after in-progress E01 is E02");
    assert_eq!(home.next_up[0].subtitle.as_deref(), Some("Test Show"));
    assert_eq!(home.recently_added.len(), 4);

    // `/watch/continue` mirrors the shelf; `/watch/history` lists progress rows.
    let continue_page: WatchListDto = bob.get("/api/v1/watch/continue").await.json();
    assert_eq!(ids(&continue_page.items), vec![e01.id]);
    assert_eq!(continue_page.page.limit, 24);
    assert!(continue_page.page.next_cursor.is_none());
    let history: WatchListDto = bob.get("/api/v1/watch/history").await.json();
    assert_eq!(ids(&history.items), vec![e01.id]);
    assert_eq!(history.items[0].progress.as_ref().map(|p| p.watched), Some(false));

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
    assert!(home.continue_watching.is_empty(), "watched item leaves continue watching");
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
    assert_eq!(states(&home.continue_watching, &[e01.id]), true);
    assert_eq!(home.next_up.len(), 1);
    assert_eq!(home.next_up[0].id, s02e01.id, "after E02 the next up episode is S02E01");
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
    assert!(bob.get("/api/v1/watch/history").await.json::<WatchListDto>().items.is_empty());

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
    assert_eq!(dto.duration_ms, e01.duration_ms, "duration omitted => item duration");
    assert_eq!(dto.position_ms, 100);
    assert!(!dto.watched);
    let dto: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 0, "duration_ms": 1500, "watched": true})),
        )
        .await
        .json();
    assert_eq!(dto.position_ms, 1500, "watched:true with position 0 fast-forwards");
    assert!(dto.watched);
    // Invalid payload => typed validation envelope.
    let bad = bob
        .post(&format!("/api/v1/watch/items/{}/progress", e01.id), Some(json!({"duration_ms": 10})))
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad.error_code().as_deref(), Some("validation_failed"));

    // --- favorites + likes pagination ---------------------------------------
    let ok: OkResponse = bob
        .post(&format!("/api/v1/watch/items/{}/favorite", film.id), Some(json!({"favorite": true})))
        .await
        .json();
    assert!(ok.ok);
    let detail: WatchItemDetail = bob.get(&format!("/api/v1/watch/items/{}", film.id)).await.json();
    assert!(detail.item.favorite);
    let ok: OkResponse = bob
        .post(&format!("/api/v1/watch/items/{}/favorite", e01.id), Some(json!({"favorite": true})))
        .await
        .json();
    assert!(ok.ok);
    let likes: WatchListDto = bob.get("/api/v1/watch/likes").await.json();
    assert_eq!(ids(&likes.items), vec![e01.id, film.id], "most recently liked first");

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
        .post(&format!("/api/v1/watch/items/{}/favorite", film.id), Some(json!({"favorite": false})))
        .await
        .json();
    let likes: WatchListDto = bob.get("/api/v1/watch/likes").await.json();
    assert_eq!(ids(&likes.items), vec![e01.id]);
    let detail: WatchItemDetail = bob.get(&format!("/api/v1/watch/items/{}", film.id)).await.json();
    assert!(!detail.item.favorite);

    // Series favorites use a separate likes key: series detail reflects it,
    // item favorites and `/watch/likes` are unaffected.
    let series: WatchSeriesDetail = bob.get(&format!("/api/v1/watch/series/{series_id}")).await.json();
    assert!(!series.favorite);
    let ok: OkResponse = bob
        .post(&format!("/api/v1/watch/series/{series_id}/favorite"), Some(json!({"favorite": true})))
        .await
        .json();
    assert!(ok.ok);
    let series: WatchSeriesDetail = bob.get(&format!("/api/v1/watch/series/{series_id}")).await.json();
    assert!(series.favorite);
    let likes: WatchListDto = bob.get("/api/v1/watch/likes").await.json();
    assert_eq!(ids(&likes.items), vec![e01.id], "series favorite is not listed as an item like");
    let e01_detail: WatchItemDetail = bob.get(&format!("/api/v1/watch/items/{}", e01.id)).await.json();
    assert!(e01_detail.item.favorite);
    let _: OkResponse = bob
        .post(&format!("/api/v1/watch/series/{series_id}/favorite"), Some(json!({"favorite": false})))
        .await
        .json();
    let series: WatchSeriesDetail = bob.get(&format!("/api/v1/watch/series/{series_id}")).await.json();
    assert!(!series.favorite);
}

fn states(items: &[WatchItemCard], expected: &[i64]) -> bool {
    ids(items) == expected
}

#[tokio::test]
async fn acl_isolation_csrf_and_router_errors() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    // Fixture ids (admin can read the library).
    let all: WatchItemsPage = admin
        .get(&format!("/api/v1/watch/libraries/{library_id}/items?limit=50"))
        .await
        .json();
    let film = all.items.iter().find(|c| c.kind == WatchItemKind::Film).expect("film").clone();
    let e01 = episode_of(&all.items, 1, 1);
    let series_id = e01.series_id.expect("series id");

    // Anonymous requests are rejected with 401 on every Watch route.
    let anon = app.client();
    for path in [
        "/api/v1/watch/home".to_owned(),
        "/api/v1/watch/libraries".to_owned(),
        format!("/api/v1/watch/libraries/{library_id}/items"),
        format!("/api/v1/watch/items/{}", film.id),
        format!("/api/v1/watch/series/{series_id}"),
        format!("/api/v1/watch/artwork/{}/poster", film.id),
        format!("/api/v1/watch/items/{}/trickplay", film.id),
        "/api/v1/watch/likes".to_owned(),
        "/api/v1/watch/history".to_owned(),
        "/api/v1/watch/continue".to_owned(),
    ] {
        let response = anon.get(&path).await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED, "anon GET {path}");
        assert_eq!(response.error_code().as_deref(), Some("unauthorized"));
    }

    // A member with no grant sees an empty home and 403 on library resources.
    let bob_id = app.insert_account("bob", "memberpass1", "member").await;
    let bob = app.login("bob", "memberpass1").await;
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert!(home.libraries.is_empty());
    assert!(home.continue_watching.is_empty());
    assert!(home.next_up.is_empty());
    assert!(home.recently_added.is_empty());
    let libs: Vec<vundabar_types::LibraryDto> = bob.get("/api/v1/watch/libraries").await.json();
    assert!(libs.is_empty());
    for path in [
        format!("/api/v1/watch/libraries/{library_id}/items"),
        format!("/api/v1/watch/libraries/{library_id}/facets"),
        format!("/api/v1/watch/items/{}", film.id),
        format!("/api/v1/watch/series/{series_id}"),
        format!("/api/v1/watch/artwork/{}/poster", film.id),
        format!("/api/v1/watch/artwork/{series_id}/poster"),
        format!("/api/v1/watch/items/{}/trickplay", film.id),
    ] {
        let response = bob.get(&path).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "ungranted GET {path}: {}", response.text());
        assert_eq!(response.error_code().as_deref(), Some("forbidden"), "GET {path}");
    }
    for path in [
        format!("/api/v1/watch/items/{}/progress", film.id),
        format!("/api/v1/watch/items/{}/played", film.id),
        format!("/api/v1/watch/items/{}/favorite", film.id),
        format!("/api/v1/watch/series/{series_id}/favorite", series_id),
    ] {
        let response = bob
            .post(
                &path,
                Some(json!({"position_ms": 10, "watched": true, "favorite": true})),
            )
            .await;
        assert_eq!(response.status, StatusCode::FORBIDDEN, "ungranted POST {path}");
        assert_eq!(response.error_code().as_deref(), Some("forbidden"));
    }
    // User lists stay empty rather than leaking ungranted libraries.
    assert!(bob.get("/api/v1/watch/likes").await.json::<WatchListDto>().items.is_empty());
    assert!(bob.get("/api/v1/watch/history").await.json::<WatchListDto>().items.is_empty());
    assert!(bob.get("/api/v1/watch/continue").await.json::<WatchListDto>().items.is_empty());

    // Grant access: the same session now sees the catalog and artwork.
    app.grant_access(bob_id, library_id).await;
    let home: WatchHomeDto = bob.get("/api/v1/watch/home").await.json();
    assert_eq!(home.libraries.len(), 1);
    assert_eq!(home.recently_added.len(), 4);
    let page: WatchItemsPage = bob
        .get(&format!("/api/v1/watch/libraries/{library_id}/items"))
        .await
        .json();
    assert_eq!(page.items.len(), 4);
    let poster = bob.get(&format!("/api/v1/watch/artwork/{}/poster", film.id)).await;
    assert_eq!(poster.status, StatusCode::OK);
    assert_eq!(poster.header("content-type").as_deref(), Some("image/jpeg"));
    let series: WatchSeriesDetail = bob.get(&format!("/api/v1/watch/series/{series_id}")).await.json();
    assert_eq!(series.seasons.len(), 2);

    // Cookie-session mutations require CSRF; Bearer-less requests without the
    // header are rejected with 401 invalid_csrf before any write happens.
    let no_csrf = bob.without_csrf();
    let response = no_csrf
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 100})),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert_eq!(response.error_code().as_deref(), Some("invalid_csrf"));
    let history: WatchListDto = bob.get("/api/v1/watch/history").await.json();
    assert!(history.items.is_empty(), "rejected CSRF must not write progress");
    let response = no_csrf
        .post(&format!("/api/v1/watch/items/{}/favorite", film.id), Some(json!({"favorite": true})))
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert_eq!(response.error_code().as_deref(), Some("invalid_csrf"));
    let response = no_csrf
        .post(&format!("/api/v1/watch/series/{series_id}/favorite"), Some(json!({"favorite": true})))
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert_eq!(response.error_code().as_deref(), Some("invalid_csrf"));

    // With CSRF the mutation succeeds and is visible to the account.
    let ok: WatchProgressDto = bob
        .post(
            &format!("/api/v1/watch/items/{}/progress", e01.id),
            Some(json!({"position_ms": 250})),
        )
        .await
        .json();
    assert_eq!(ok.position_ms, 250);
    assert_eq!(bob.get("/api/v1/watch/history").await.json::<WatchListDto>().items.len(), 1);

    // Unknown ids => 404 (never 403/500) for an authorized account.
    for path in [
        "/api/v1/watch/items/999999".to_owned(),
        "/api/v1/watch/series/999999".to_owned(),
        "/api/v1/watch/artwork/999999/poster".to_owned(),
        "/api/v1/watch/items/999999/trickplay".to_owned(),
    ] {
        let response = bob.get(&path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "GET {path}: {}", response.text());
        assert_eq!(response.error_code().as_deref(), Some("not_found"));
    }
    let missing_mutation = bob
        .post("/api/v1/watch/items/999999/progress", Some(json!({"position_ms": 1})))
        .await;
    assert_eq!(missing_mutation.status, StatusCode::NOT_FOUND);
}
