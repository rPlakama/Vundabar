//! Watch catalog/home/user-state integration tests: listing sort/filter/keyset
//! pagination + facets, home shelves, progress/played/favorite/likes/history
//! flows and ACL/CSRF isolation.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod watch_support;

use axum::http::StatusCode;
use serde_json::json;
use vundabar_types::WatchFacetsDto;
use vundabar_types::watch::{
    WatchHomeDto, WatchItemCard, WatchItemDetail, WatchItemKind, WatchItemsPage, WatchListDto,
    WatchProgressDto, WatchSeriesDetail,
};

use common::TestApp;
use watch_support::{
    assert_completed, copy_tree, fixture_root, get_with_headers, insert_watch_library,
    scan_fixture, scan_now,
};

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

async fn listing(admin: &common::TestClient, library_id: i64, query: &str) -> WatchItemsPage {
    let response = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?{query}"
        ))
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "listing {query}: {}",
        response.text()
    );
    response.json()
}

#[tokio::test]
async fn library_listing_sorts_filters_paginates_and_exposes_facets() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;

    let all = listing(&admin, library_id, "limit=50").await;
    let film = all
        .items
        .iter()
        .find(|c| c.kind == WatchItemKind::Film)
        .expect("film")
        .clone();
    let e01 = episode_of(&all.items, 1, 1);
    let e02 = episode_of(&all.items, 1, 2);
    let s02e01 = episode_of(&all.items, 2, 1);
    assert_eq!(all.items.len(), 4);

    // Default sort: title asc => film, S01E01, S01E02, S02E01.
    assert_eq!(ids(&all.items), vec![film.id, e01.id, e02.id, s02e01.id]);
    // Explicit title asc agrees.
    let title_asc = listing(&admin, library_id, "sort=title&order=asc").await;
    assert_eq!(
        ids(&title_asc.items),
        vec![film.id, e01.id, e02.id, s02e01.id]
    );
    let title_desc = listing(&admin, library_id, "sort=title&order=desc").await;
    assert_eq!(
        ids(&title_desc.items),
        vec![s02e01.id, e02.id, e01.id, film.id]
    );

    // Year desc: episodes (2021) before the film (2020), ties by id desc.
    let year_desc = listing(&admin, library_id, "sort=year&order=desc").await;
    assert_eq!(
        ids(&year_desc.items),
        vec![s02e01.id, e02.id, e01.id, film.id]
    );
    let year_asc = listing(&admin, library_id, "sort=year&order=asc").await;
    assert_eq!(
        ids(&year_asc.items),
        vec![film.id, e01.id, e02.id, s02e01.id]
    );

    // Rating desc: the rated film first; unrated episodes follow.
    let rating = listing(&admin, library_id, "sort=rating&order=desc").await;
    assert_eq!(rating.items[0].id, film.id);
    assert_eq!(rating.items.len(), 4);

    // Added desc: all created in one scan => id desc.
    let added = listing(&admin, library_id, "sort=added&order=desc").await;
    assert_eq!(ids(&added.items), vec![s02e01.id, e02.id, e01.id, film.id]);

    // Duration: monotonically sorted in the requested direction.
    let dur_desc = listing(&admin, library_id, "sort=duration&order=desc").await;
    let durations: Vec<i64> = dur_desc.items.iter().map(|c| c.duration_ms).collect();
    assert!(durations.windows(2).all(|w| w[0] >= w[1]), "{durations:?}");
    assert_eq!(
        dur_desc.items[0].duration_ms, 1521,
        "E01 is the longest file"
    );

    // --- filters ------------------------------------------------------------
    let check = |page: &WatchItemsPage, expected: Vec<i64>| {
        let mut got = ids(&page.items);
        got.sort_unstable();
        let mut want = expected;
        want.sort_unstable();
        assert_eq!(got, want);
    };
    check(
        &listing(&admin, library_id, "genre=Drama").await,
        vec![film.id, e01.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "genre=Sci-Fi").await,
        vec![film.id],
    );
    check(&listing(&admin, library_id, "genre=Unknown").await, vec![]);
    check(
        &listing(&admin, library_id, "year=2020").await,
        vec![film.id],
    );
    check(
        &listing(&admin, library_id, "year=2021").await,
        vec![e01.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "studio=Fixture%20Studio").await,
        vec![film.id, e01.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "person=Ada%20Actor").await,
        vec![film.id],
    );
    check(
        &listing(&admin, library_id, "person=Dana%20Director").await,
        vec![film.id],
    );
    check(
        &listing(&admin, library_id, "tag=sci-fi").await,
        vec![film.id],
    );
    check(
        &listing(&admin, library_id, "tag=fixture").await,
        vec![film.id, e01.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "q=test%20film").await,
        vec![film.id],
    );
    check(
        &listing(&admin, library_id, "q=show").await,
        vec![e01.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "q=deterministic%20series").await,
        vec![e01.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "q=does-not-exist").await,
        vec![],
    );
    // Combined filters.
    check(
        &listing(
            &admin,
            library_id,
            "genre=Drama&year=2021&tag=fixture&studio=Fixture%20Studio",
        )
        .await,
        vec![e01.id, e02.id, s02e01.id],
    );

    // Unwatched filter: mark E01 played => excluded only when `unwatched=true`.
    let played: WatchProgressDto = admin
        .post(
            &format!("/api/v1/watch/items/{}/played", e01.id),
            Some(json!({"watched": true})),
        )
        .await
        .json();
    assert!(played.watched);
    check(
        &listing(&admin, library_id, "unwatched=true").await,
        vec![film.id, e02.id, s02e01.id],
    );
    check(
        &listing(&admin, library_id, "unwatched=false").await,
        vec![film.id, e01.id, e02.id, s02e01.id],
    );

    // --- keyset pagination (limit=2 => 2 pages of 2) ------------------------
    let expected = vec![film.id, e01.id, e02.id, s02e01.id];
    let page1 = listing(&admin, library_id, "sort=title&order=asc&limit=2").await;
    assert_eq!(ids(&page1.items), expected[0..2].to_vec());
    assert_eq!(page1.page.limit, 2);
    assert_eq!(page1.page.total, Some(4));
    let cursor = page1
        .next_cursor
        .clone()
        .expect("next cursor on first page");
    assert_eq!(page1.page.next_cursor.as_deref(), Some(cursor.as_str()));
    let page2 = listing(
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
        let page = listing(&admin, library_id, &query).await;
        walked.extend(ids(&page.items));
        next = page.next_cursor.clone();
        if next.is_none() {
            break;
        }
    }
    assert_eq!(walked, expected);
    // Cursor works with other sorts too (year desc).
    let year_page1 = listing(&admin, library_id, "sort=year&order=desc&limit=1").await;
    let year_cursor = year_page1.next_cursor.clone().expect("year cursor");
    let year_page2 = listing(
        &admin,
        library_id,
        &format!("sort=year&order=desc&limit=1&cursor={year_cursor}"),
    )
    .await;
    assert_eq!(year_page2.items[0].id, e02.id);

    // Limit clamping + invalid parameters.
    let clamped = listing(&admin, library_id, "limit=999").await;
    assert_eq!(clamped.page.limit, 200);
    let minimum = listing(&admin, library_id, "limit=0").await;
    assert_eq!(minimum.page.limit, 1);
    let bad_sort = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?sort=bogus"
        ))
        .await;
    assert_eq!(bad_sort.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_sort.error_code().as_deref(), Some("validation_failed"));
    let bad_order = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?order=sideways"
        ))
        .await;
    assert_eq!(bad_order.status, StatusCode::UNPROCESSABLE_ENTITY);
    let bad_cursor = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?cursor=not-a-cursor"
        ))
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
async fn acl_isolation_csrf_and_router_errors() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    // Fixture ids (admin can read the library).
    let all: WatchItemsPage = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?limit=50"
        ))
        .await
        .json();
    let film = all
        .items
        .iter()
        .find(|c| c.kind == WatchItemKind::Film)
        .expect("film")
        .clone();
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
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "ungranted GET {path}: {}",
            response.text()
        );
        assert_eq!(
            response.error_code().as_deref(),
            Some("forbidden"),
            "GET {path}"
        );
    }
    for path in [
        format!("/api/v1/watch/items/{}/progress", film.id),
        format!("/api/v1/watch/items/{}/played", film.id),
        format!("/api/v1/watch/items/{}/favorite", film.id),
        format!("/api/v1/watch/series/{series_id}/favorite"),
    ] {
        let response = bob
            .post(
                &path,
                Some(json!({"position_ms": 10, "watched": true, "favorite": true})),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "ungranted POST {path}"
        );
        assert_eq!(response.error_code().as_deref(), Some("forbidden"));
    }
    // User lists stay empty rather than leaking ungranted libraries.
    assert!(
        bob.get("/api/v1/watch/likes")
            .await
            .json::<WatchListDto>()
            .items
            .is_empty()
    );
    assert!(
        bob.get("/api/v1/watch/history")
            .await
            .json::<WatchListDto>()
            .items
            .is_empty()
    );
    assert!(
        bob.get("/api/v1/watch/continue")
            .await
            .json::<WatchListDto>()
            .items
            .is_empty()
    );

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
    let poster = bob
        .get(&format!("/api/v1/watch/artwork/{}/poster", film.id))
        .await;
    assert_eq!(poster.status, StatusCode::OK);
    assert_eq!(poster.header("content-type").as_deref(), Some("image/jpeg"));
    let series: WatchSeriesDetail = bob
        .get(&format!("/api/v1/watch/series/{series_id}"))
        .await
        .json();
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
    assert!(
        history.items.is_empty(),
        "rejected CSRF must not write progress"
    );
    let response = no_csrf
        .post(
            &format!("/api/v1/watch/items/{}/favorite", film.id),
            Some(json!({"favorite": true})),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert_eq!(response.error_code().as_deref(), Some("invalid_csrf"));
    let response = no_csrf
        .post(
            &format!("/api/v1/watch/series/{series_id}/favorite"),
            Some(json!({"favorite": true})),
        )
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
    assert_eq!(
        bob.get("/api/v1/watch/history")
            .await
            .json::<WatchListDto>()
            .items
            .len(),
        1
    );

    // Unknown ids => 404 (never 403/500) for an authorized account.
    for path in [
        "/api/v1/watch/items/999999".to_owned(),
        "/api/v1/watch/series/999999".to_owned(),
        "/api/v1/watch/artwork/999999/poster".to_owned(),
        "/api/v1/watch/items/999999/trickplay".to_owned(),
    ] {
        let response = bob.get(&path).await;
        assert_eq!(
            response.status,
            StatusCode::NOT_FOUND,
            "GET {path}: {}",
            response.text()
        );
        assert_eq!(response.error_code().as_deref(), Some("not_found"));
    }
    let missing_mutation = bob
        .post(
            "/api/v1/watch/items/999999/progress",
            Some(json!({"position_ms": 1})),
        )
        .await;
    assert_eq!(missing_mutation.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn artwork_is_served_with_etag_and_missing_artwork_is_not_advertised() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (library_id, _) = scan_fixture(&app, json!({})).await;
    let page: WatchItemsPage = admin
        .get(&format!(
            "/api/v1/watch/libraries/{library_id}/items?limit=50"
        ))
        .await
        .json();
    let film = page
        .items
        .iter()
        .find(|c| c.kind == WatchItemKind::Film)
        .expect("film");
    let e01 = episode_of(&page.items, 1, 1);
    let series_id = e01.series_id.expect("series id");

    // Film poster: JPEG bytes, ETag, private cache, 304 on If-None-Match.
    let response = admin
        .get(&format!("/api/v1/watch/artwork/{}/poster", film.id))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert!(
        response.body.starts_with(&[0xFF, 0xD8, 0xFF]),
        "served bytes are a JPEG"
    );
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
    let backdrop = admin
        .get(&format!("/api/v1/watch/artwork/{}/backdrop", film.id))
        .await;
    assert_eq!(backdrop.status, StatusCode::OK);
    assert_eq!(
        backdrop.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    // Series artwork has an explicit, collision-free URL; the series detail
    // URL is distinct from the film poster even though `series_id == film.id`.
    let series_poster = admin
        .get(&format!("/api/v1/watch/artwork/series/{series_id}/poster"))
        .await;
    assert_eq!(series_poster.status, StatusCode::OK);
    assert_eq!(
        series_poster.header("cache-control").as_deref(),
        Some("private, no-cache")
    );
    assert_eq!(
        series_poster.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert_ne!(
        series_poster.body, film_poster_bytes,
        "series art differs from film art"
    );
    // `{id}` = episode id resolves the item first, then falls back to series art.
    let episode_fallback = admin
        .get(&format!("/api/v1/watch/artwork/{}/poster", e01.id))
        .await;
    assert_eq!(episode_fallback.status, StatusCode::OK);
    assert_eq!(episode_fallback.body, series_poster.body);
    let episode_url = e01.poster_url.as_deref().expect("episode poster url");
    assert!(
        episode_url.contains("?v="),
        "expected versioned poster URL, got {episode_url}"
    );
    let from_dto = admin.get(episode_url).await;
    assert_eq!(from_dto.status, StatusCode::OK);
    assert_eq!(
        from_dto.header("cache-control").as_deref(),
        Some("private, max-age=86400, immutable")
    );
    assert_eq!(from_dto.body, series_poster.body);
    // Unknown kind / unknown entry => 404 envelope.
    let logo = admin
        .get(&format!("/api/v1/watch/artwork/{}/logo", film.id))
        .await;
    assert_eq!(logo.status, StatusCode::NOT_FOUND);
    assert_eq!(logo.error_code().as_deref(), Some("not_found"));
    let bogus_kind = admin
        .get(&format!("/api/v1/watch/artwork/{}/banner", film.id))
        .await;
    assert_eq!(bogus_kind.status, StatusCode::NOT_FOUND);
    let missing = admin.get("/api/v1/watch/artwork/999999/poster").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // --- artwork-less library: no poster advertised, no 404 image requests ---
    let no_art_root = app.dir.path().join("watch-no-art");
    copy_tree(&fixture_root(), &no_art_root);
    std::fs::remove_file(no_art_root.join("Films/Test Film (2020)/poster.jpg"))
        .expect("rm film poster");
    std::fs::remove_file(no_art_root.join("Series/Test Show/poster.jpg"))
        .expect("rm series poster");

    let no_art_library =
        insert_watch_library(&app, "No Art", "films", &no_art_root, json!({})).await;
    let snapshot = scan_now(&app, no_art_library).await;
    assert_completed(&snapshot);
    let page: WatchItemsPage = admin
        .get(&format!(
            "/api/v1/watch/libraries/{no_art_library}/items?limit=50"
        ))
        .await
        .json();
    assert_eq!(page.items.len(), 4);
    let film = page
        .items
        .iter()
        .find(|c| c.kind == WatchItemKind::Film)
        .expect("film");
    let e01 = episode_of(&page.items, 1, 1);
    assert_eq!(
        film.poster_url, None,
        "no poster file => poster_url must be None"
    );
    assert!(film.backdrop_url.is_some(), "backdrop still exists");
    assert_eq!(e01.poster_url, None);
    assert!(
        e01.backdrop_url.is_some(),
        "episodes inherit the series backdrop"
    );
    assert_eq!(
        admin
            .get(&format!("/api/v1/watch/artwork/{}/poster", film.id))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let series_poster = admin
        .get(&format!(
            "/api/v1/watch/artwork/series/{}/poster",
            e01.series_id.expect("series id")
        ))
        .await;
    assert_eq!(series_poster.status, StatusCode::NOT_FOUND);
    let backdrop = admin
        .get(&format!("/api/v1/watch/artwork/{}/backdrop", film.id))
        .await;
    assert_eq!(backdrop.status, StatusCode::OK);
    let detail: WatchItemDetail = admin
        .get(&format!("/api/v1/watch/items/{}", film.id))
        .await
        .json();
    assert!(detail.palette.is_some(), "backdrop still yields a palette");
}

#[tokio::test]
async fn admin_read_watch_key_and_cross_space_library_404() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (watch_lib, _) = scan_fixture(&app, json!({})).await;
    let all = listing(&admin, watch_lib, "limit=50").await;
    let film = all
        .items
        .iter()
        .find(|c| c.kind == WatchItemKind::Film)
        .expect("film")
        .clone();
    let e01 = episode_of(&all.items, 1, 1);

    // Seed admin like + in-progress watch state via cookie session.
    assert_eq!(
        admin
            .post(
                &format!("/api/v1/watch/items/{}/favorite", film.id),
                Some(json!({"favorite": true})),
            )
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        admin
            .post(
                &format!("/api/v1/watch/items/{}/progress", e01.id),
                Some(json!({"position_ms": 500, "watched": false})),
            )
            .await
            .status,
        StatusCode::OK
    );

    // R-P0-1: Admin API key scoped strictly to `read:watch` (no `admin` scope)
    // must still bypass per-library ACL in likes, history, and continue.
    let key_resp = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "admin-watch-only", "scopes": ["read:watch"]})),
        )
        .await;
    assert_eq!(key_resp.status, StatusCode::OK, "{}", key_resp.text());
    let token = key_resp.json_value()["token"]
        .as_str()
        .expect("api key token")
        .to_owned();
    let scoped_admin = app.client().with_bearer(&token);

    let likes: WatchListDto = scoped_admin.get("/api/v1/watch/likes").await.json();
    assert_eq!(ids(&likes.items), vec![film.id]);
    let history: WatchListDto = scoped_admin.get("/api/v1/watch/history").await.json();
    assert_eq!(ids(&history.items), vec![e01.id]);
    let cont: WatchListDto = scoped_admin.get("/api/v1/watch/continue").await.json();
    assert_eq!(ids(&cont.items), vec![e01.id]);

    // R-P0-4: Cross-space library id must return 404 (not 403) even when the
    // caller lacks ACL access to that foreign-space library.
    let (read_lib, _) = app
        .insert_library_with_dir("Private Read", "read", "books")
        .await;
    let (_, bob) = app.create_member(&admin, "bob", "memberpass1").await;
    for path in [
        format!("/api/v1/watch/libraries/{read_lib}/items"),
        format!("/api/v1/watch/libraries/{read_lib}/series"),
        format!("/api/v1/watch/libraries/{read_lib}/facets"),
    ] {
        let resp = bob.get(&path).await;
        assert_eq!(resp.status, StatusCode::NOT_FOUND, "GET {path}");
        assert_eq!(resp.error_code().as_deref(), Some("not_found"));
    }
}
