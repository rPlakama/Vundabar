//! W5-C1 security & privacy regression suite — Watch Space RBAC/ACL.
//!
//! Two Watch libraries share identical fixture content but distinct roots and
//! ids: `granted` is granted to member `bob`, `denied` is not. The suite then
//! proves that every Watch surface only exposes accessible libraries/entries
//! and that direct URL/id guessing gets a typed 403/404 (never 200, never
//! bytes), while the admin still gets 200:
//!
//! * `/watch/home`, `/watch/libraries`, `/watch/libraries/{id}/items|facets`,
//!   `/watch/items/{id}`, `/watch/series/{id}`, search;
//! * collections detail hides ungranted entries (including stale rows after a
//!   grant is revoked), and revoking access immediately removes the library
//!   and all its entries from home/libraries/search/item routes.
//!
//! Artwork, playback-info, direct Range streaming, subtitles, fonts and
//! trickplay ACL/media-header tests live in `security_watch_media.rs`. Read
//! Space ACL lives in `security_read.rs`; CSRF mutations for both spaces are
//! in `security_csrf.rs` / `security_read.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestClient, TestResponse};
use security_support::*;
use serde_json::{Value, json};

struct WatchFixture {
    admin: TestClient,
    bob: TestClient,
    bob_id: i64,
    granted_lib: i64,
    denied_lib: i64,
    allowed_items: Vec<i64>,
    denied_items: Vec<i64>,
    allowed_series: Vec<i64>,
    denied_series: Vec<i64>,
}

/// Seed two Watch libraries with identical fixture content, grant bob only the
/// first one, scan both, and return discovered ids.
async fn seed_watch(app: &TestApp) -> WatchFixture {
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    let granted_lib = app
        .insert_library("Watch Allowed", "watch", "films", &watch_library_root())
        .await;
    let denied_root = copy_fixture_dir(app, "watch-library", "watch-denied");
    let denied_lib = app
        .insert_library("Watch Denied", "watch", "films", &denied_root)
        .await;
    // Enable lazy trickplay generation for both libraries (used by the media
    // route test; harmless for catalog tests).
    for lib in [granted_lib, denied_lib] {
        sqlx::query(
            "UPDATE libraries SET options_json = '{\"trickplay_enabled\":true}' WHERE id = ?1",
        )
        .bind(lib)
        .execute(app.state.db.library())
        .await
        .expect("enable trickplay option");
    }
    app.grant_access(bob_id, granted_lib).await;
    scan_library(app, granted_lib).await;
    scan_library(app, denied_lib).await;

    WatchFixture {
        admin,
        bob,
        bob_id,
        granted_lib,
        denied_lib,
        allowed_items: watch_item_ids(app, granted_lib).await,
        denied_items: watch_item_ids(app, denied_lib).await,
        allowed_series: watch_series_ids(app, granted_lib).await,
        denied_series: watch_series_ids(app, denied_lib).await,
    }
}

/// A denied direct URL must yield a typed 403 or 404 JSON envelope — never 200,
/// never HTML, never media bytes.
fn assert_denied(response: &TestResponse, label: &str) {
    assert!(
        matches!(
            response.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "{label}: ungranted direct URL must be 403/404, got {} (body: {})",
        response.status,
        response.text().chars().take(160).collect::<String>()
    );
    assert_not_html(response, label);
    let code = response.error_code();
    assert!(
        matches!(code.as_deref(), Some("forbidden") | Some("not_found")),
        "{label}: expected typed forbidden/not_found envelope, got {code:?}"
    );
}

fn ids_of(values: &[Value], field: &str) -> Vec<i64> {
    let mut ids: Vec<i64> = values
        .iter()
        .filter_map(|value| value[field].as_i64())
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn watch_acl_isolates_libraries_items_series_search_and_collections() {
    let app = TestApp::new().await;
    let fx = seed_watch(&app).await;
    let anon = app.client();

    // Sanity: both fixture copies indexed the same number of entries.
    assert!(
        !fx.allowed_items.is_empty(),
        "granted library must index items"
    );
    assert_eq!(
        fx.allowed_items.len(),
        fx.denied_items.len(),
        "both copies of the fixture must index the same item count"
    );
    assert!(
        !fx.allowed_series.is_empty(),
        "granted library must index the series"
    );
    assert_eq!(fx.allowed_series.len(), fx.denied_series.len());

    // --- /watch/libraries is ACL-filtered. ---
    let bob_libs: Vec<Value> = fx.bob.get("/api/v1/watch/libraries").await.json();
    assert_eq!(
        ids_of(&bob_libs, "id"),
        vec![fx.granted_lib],
        "member must see only the granted Watch library"
    );
    let admin_libs: Vec<Value> = fx.admin.get("/api/v1/watch/libraries").await.json();
    let mut expected_admin = vec![fx.granted_lib, fx.denied_lib];
    expected_admin.sort_unstable();
    assert_eq!(
        ids_of(&admin_libs, "id"),
        expected_admin,
        "admin sees both libraries"
    );
    assert_error_envelope(
        &anon.get("/api/v1/watch/libraries").await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous /watch/libraries",
    );

    // --- Library items + facets: ungranted library → 403; admin → 200. ---
    let allowed_page: Value = fx
        .bob
        .get(&format!(
            "/api/v1/watch/libraries/{}/items?limit=50",
            fx.granted_lib
        ))
        .await
        .json();
    let items = allowed_page["items"].as_array().expect("items array");
    assert!(
        !items.is_empty(),
        "granted library listing must not be empty"
    );
    assert_eq!(allowed_page["library"]["id"], fx.granted_lib);
    for item in items {
        let item_id = item["id"].as_i64().expect("item id");
        assert_eq!(
            item["library_id"].as_i64(),
            Some(fx.granted_lib),
            "items page leaked a foreign library entry: {item}"
        );
        assert!(fx.allowed_items.contains(&item_id));
        assert!(!fx.denied_items.contains(&item_id));
    }
    let denied_items = fx
        .bob
        .get(&format!("/api/v1/watch/libraries/{}/items", fx.denied_lib))
        .await;
    assert_error_envelope(
        &denied_items,
        StatusCode::FORBIDDEN,
        "forbidden",
        "ungranted library items",
    );
    let admin_denied_page: Value = fx
        .admin
        .get(&format!("/api/v1/watch/libraries/{}/items", fx.denied_lib))
        .await
        .json();
    assert!(
        admin_denied_page["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["library_id"] == fx.denied_lib)),
        "admin must see the ungranted library's items"
    );
    assert_error_envelope(
        &fx.bob
            .get(&format!("/api/v1/watch/libraries/{}/facets", fx.denied_lib))
            .await,
        StatusCode::FORBIDDEN,
        "forbidden",
        "ungranted library facets",
    );
    assert_eq!(
        fx.bob
            .get(&format!(
                "/api/v1/watch/libraries/{}/facets",
                fx.granted_lib
            ))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/watch/libraries/{}/facets", fx.denied_lib))
            .await
            .status,
        StatusCode::OK
    );
    // Nonexistent library is a 404 for both member and admin.
    assert_error_envelope(
        &fx.bob.get("/api/v1/watch/libraries/999999/items").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "missing library items",
    );

    // --- /watch/home: libraries + every shelf card must be from granted libs. ---
    let home: Value = fx.bob.get("/api/v1/watch/home").await.json();
    assert_eq!(
        ids_of(home["libraries"].as_array().expect("home libraries"), "id"),
        vec![fx.granted_lib],
        "home must only list granted libraries"
    );
    let mut home_cards = 0usize;
    for shelf in ["continue_watching", "next_up", "recently_added"] {
        for card in home[shelf]
            .as_array()
            .unwrap_or_else(|| panic!("home shelf {shelf}"))
        {
            home_cards += 1;
            let card_id = card["id"].as_i64().expect("card id");
            assert_eq!(
                card["library_id"].as_i64(),
                Some(fx.granted_lib),
                "home shelf {shelf} leaked a foreign card: {card}"
            );
            assert!(fx.allowed_items.contains(&card_id));
            assert!(!fx.denied_items.contains(&card_id));
        }
    }
    assert!(
        home_cards > 0,
        "home should surface recently added fixture items"
    );
    let admin_home: Value = fx.admin.get("/api/v1/watch/home").await.json();
    assert!(
        admin_home["recently_added"]
            .as_array()
            .is_some_and(|cards| cards.iter().any(|card| card["library_id"] == fx.denied_lib)),
        "admin home should include items from both libraries"
    );

    // --- Item detail: direct id guessing is denied; admin gets 200. ---
    let allowed_film = watch_item_for_media(&app, fx.granted_lib, "Test Film")
        .await
        .expect("allowed film item");
    let denied_film = watch_item_for_media(&app, fx.denied_lib, "Test Film")
        .await
        .expect("denied film item");
    let denied_e01 = watch_item_for_media(&app, fx.denied_lib, "S01E01")
        .await
        .expect("denied E01 item");

    let allowed_detail: Value = fx
        .bob
        .get(&format!("/api/v1/watch/items/{allowed_film}"))
        .await
        .json();
    assert_eq!(allowed_detail["item"]["id"], allowed_film);
    assert_eq!(allowed_detail["item"]["library_id"], fx.granted_lib);
    assert!(allowed_detail["media_file"]["id"].as_i64().is_some());
    for denied_item in [denied_film, denied_e01] {
        let guessed = fx
            .bob
            .get(&format!("/api/v1/watch/items/{denied_item}"))
            .await;
        assert_denied(&guessed, &format!("ungranted item {denied_item}"));
        assert_eq!(
            fx.admin
                .get(&format!("/api/v1/watch/items/{denied_item}"))
                .await
                .status,
            StatusCode::OK,
            "admin must read the ungranted item"
        );
    }
    assert_error_envelope(
        &fx.bob.get("/api/v1/watch/items/999999").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "nonexistent watch item",
    );
    assert_error_envelope(
        &anon
            .get(&format!("/api/v1/watch/items/{allowed_film}"))
            .await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous item detail",
    );

    // --- Series detail: denied id → 403/404; allowed 200; admin both. ---
    let allowed_series = fx.allowed_series[0];
    let denied_series = fx.denied_series[0];
    let series: Value = fx
        .bob
        .get(&format!("/api/v1/watch/series/{allowed_series}"))
        .await
        .json();
    assert_eq!(series["series"]["id"], allowed_series);
    for season in series["seasons"].as_array().expect("seasons array") {
        for episode in season["episodes"].as_array().expect("episodes array") {
            assert_eq!(
                episode["library_id"].as_i64(),
                Some(fx.granted_lib),
                "series detail leaked a foreign episode: {episode}"
            );
            assert!(
                fx.allowed_items
                    .contains(&episode["id"].as_i64().expect("episode id"))
            );
        }
    }
    for similar in series["similar"].as_array().expect("similar array") {
        assert_eq!(
            similar["library_id"].as_i64(),
            Some(fx.granted_lib),
            "series 'similar' leaked a foreign card: {similar}"
        );
    }
    if let Some(next_up) = series["next_up"].as_object() {
        assert_eq!(next_up["library_id"].as_i64(), Some(fx.granted_lib));
    }
    let denied_series_resp = fx
        .bob
        .get(&format!("/api/v1/watch/series/{denied_series}"))
        .await;
    assert_denied(&denied_series_resp, "ungranted series");
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/watch/series/{denied_series}"))
            .await
            .status,
        StatusCode::OK,
        "admin must read the ungranted series"
    );
    assert_error_envelope(
        &fx.bob.get("/api/v1/watch/series/999999").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "nonexistent watch series",
    );

    // --- Search never returns ungranted libraries; admin sees both. ---
    let bob_search: Value = fx
        .bob
        .get("/api/v1/search?space=watch&q=Test&limit=50")
        .await
        .json();
    let bob_hits = bob_search["results"].as_array().expect("search results");
    assert!(
        !bob_hits.is_empty(),
        "watch search should match the fixture titles: {bob_search}"
    );
    for hit in bob_hits {
        assert_eq!(
            hit["library_id"].as_i64(),
            Some(fx.granted_lib),
            "search leaked an ungranted library hit: {hit}"
        );
        let entry_id = hit["entry_id"].as_i64().expect("hit entry id");
        // Item ids and series ids share a numeric space but are distinct
        // entities: check the denied id set matching the hit kind.
        if hit["kind"] == "series" {
            assert!(
                !fx.denied_series.contains(&entry_id),
                "search leaked an ungranted series id: {hit}"
            );
        } else {
            assert!(
                !fx.denied_items.contains(&entry_id),
                "search leaked an ungranted item id: {hit}"
            );
        }
    }
    let admin_search: Value = fx
        .admin
        .get("/api/v1/search?space=watch&q=Test&limit=50")
        .await
        .json();
    let admin_hits = admin_search["results"]
        .as_array()
        .expect("admin search results");
    assert!(
        admin_hits
            .iter()
            .any(|hit| hit["library_id"] == fx.denied_lib),
        "admin search must include the ungranted library: {admin_search}"
    );
    assert!(
        admin_hits
            .iter()
            .any(|hit| hit["library_id"] == fx.granted_lib),
        "admin search must include the granted library"
    );
    // A query for nothing matching returns no leak either.
    let miss: Value = fx
        .bob
        .get("/api/v1/search?space=watch&q=zzzz-nothing")
        .await
        .json();
    assert!(miss["results"].as_array().is_some_and(Vec::is_empty));

    // --- /watch/likes, /history, /continue: own-account + ACL-filtered. ---
    let bob_progress = fx
        .bob
        .post(
            &format!("/api/v1/watch/items/{allowed_film}/progress"),
            Some(json!({"position_ms": 30_000, "duration_ms": 90_000})),
        )
        .await;
    assert_eq!(
        bob_progress.status,
        StatusCode::OK,
        "member progress: {}",
        bob_progress.text()
    );
    let bob_favorite = fx
        .bob
        .post(
            &format!("/api/v1/watch/items/{allowed_film}/favorite"),
            Some(json!({"favorite": true})),
        )
        .await;
    assert_eq!(
        bob_favorite.status,
        StatusCode::OK,
        "member favorite: {}",
        bob_favorite.text()
    );
    let admin_denied_progress = fx
        .admin
        .post(
            &format!("/api/v1/watch/items/{denied_film}/progress"),
            Some(json!({"position_ms": 10_000, "duration_ms": 90_000})),
        )
        .await;
    assert_eq!(
        admin_denied_progress.status,
        StatusCode::OK,
        "admin progress on denied film: {}",
        admin_denied_progress.text()
    );
    let admin_denied_favorite = fx
        .admin
        .post(
            &format!("/api/v1/watch/items/{denied_film}/favorite"),
            Some(json!({"favorite": true})),
        )
        .await;
    assert_eq!(
        admin_denied_favorite.status,
        StatusCode::OK,
        "admin favorite on denied film: {}",
        admin_denied_favorite.text()
    );
    for (label, path) in [
        ("likes", "/api/v1/watch/likes"),
        ("history", "/api/v1/watch/history"),
        ("continue", "/api/v1/watch/continue"),
    ] {
        let bob_list: Value = fx.bob.get(path).await.json();
        let cards = bob_list["items"]
            .as_array()
            .unwrap_or_else(|| panic!("watch {label} items array: {bob_list}"));
        for card in cards {
            assert_eq!(
                card["library_id"].as_i64(),
                Some(fx.granted_lib),
                "/watch/{label} leaked a foreign card: {card}"
            );
            assert!(
                fx.allowed_items
                    .contains(&card["id"].as_i64().expect("card id"))
            );
        }
        if label == "likes" {
            assert!(
                cards.iter().any(|card| card["id"] == allowed_film),
                "watch likes must include the member's favorite: {bob_list}"
            );
        }
        if label == "continue" {
            assert!(
                cards.iter().any(|card| card["id"] == allowed_film),
                "watch continue must include the in-progress item: {bob_list}"
            );
        }
        // Admin lists are own-account and include the ungranted favorite/progress.
        let admin_list: Value = fx.admin.get(path).await.json();
        let admin_cards = admin_list["items"]
            .as_array()
            .unwrap_or_else(|| panic!("admin watch {label} items array"));
        assert!(
            admin_cards.iter().all(|card| {
                let id = card["id"].as_i64().unwrap_or_default();
                fx.allowed_items.contains(&id) || fx.denied_items.contains(&id)
            }),
            "admin /watch/{label} returned an unknown item: {admin_list}"
        );
        if label == "likes" {
            assert!(
                admin_cards.iter().any(|card| card["id"] == denied_film),
                "admin watch likes must include the denied-library favorite: {admin_list}"
            );
        }
        if label == "continue" {
            assert!(
                admin_cards.iter().any(|card| card["id"] == denied_film),
                "admin watch continue must include the denied-library progress: {admin_list}"
            );
        }
    }
    assert_error_envelope(
        &anon.get("/api/v1/watch/likes").await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous /watch/likes",
    );

    // --- Collections: ungranted entries cannot be added and are hidden in detail. ---
    let collection_id = create_collection(&fx.bob, "watch", "bob-watch-list").await;
    let added = fx
        .bob
        .post(
            &format!("/api/v1/collections/{collection_id}/items"),
            Some(json!({"space": "watch", "entry_id": allowed_film})),
        )
        .await;
    assert_eq!(
        added.status,
        StatusCode::OK,
        "add granted item: {}",
        added.text()
    );
    let add_denied = fx
        .bob
        .post(
            &format!("/api/v1/collections/{collection_id}/items"),
            Some(json!({"space": "watch", "entry_id": denied_film})),
        )
        .await;
    assert_error_envelope(
        &add_denied,
        StatusCode::FORBIDDEN,
        "forbidden",
        "add ungranted item to collection",
    );
    // Stale/forged row for an ungranted entry (e.g. grant revoked later): the
    // detail endpoint resolves entries with ACL and must hide it.
    let now = vundabar_server::db::now_ms();
    sqlx::query(
        "INSERT OR IGNORE INTO collection_items (collection_id, entry_id, added_at) VALUES (?1, ?2, ?3)",
    )
    .bind(collection_id)
    .bind(denied_film)
    .bind(now)
    .execute(app.state.db.library())
    .await
    .expect("insert stale collection entry");
    assert_eq!(
        collection_entry_ids(&fx.bob, collection_id).await,
        vec![allowed_film],
        "collection detail must hide ungranted entries"
    );
    // The admin cannot read bob's collection (per-account ownership → 404).
    assert_error_envelope(
        &fx.admin
            .get(&format!("/api/v1/collections/{collection_id}"))
            .await,
        StatusCode::NOT_FOUND,
        "not_found",
        "another account's collection",
    );

    // --- Revoking the grant removes everything from the member's view. ---
    sqlx::query("DELETE FROM account_library_access WHERE account_id = ?1 AND library_id = ?2")
        .bind(fx.bob_id)
        .bind(fx.granted_lib)
        .execute(app.state.db.library())
        .await
        .expect("revoke grant");
    assert!(
        collection_entry_ids(&fx.bob, collection_id)
            .await
            .is_empty(),
        "collection detail must hide entries once access is revoked"
    );
    let libs_after: Vec<Value> = fx.bob.get("/api/v1/watch/libraries").await.json();
    assert!(
        libs_after.is_empty(),
        "revoked library must leave /watch/libraries: {libs_after:?}"
    );
    let home_after: Value = fx.bob.get("/api/v1/watch/home").await.json();
    assert!(
        home_after["libraries"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    for shelf in ["continue_watching", "next_up", "recently_added"] {
        assert!(
            home_after[shelf].as_array().is_some_and(Vec::is_empty),
            "home shelf {shelf} must be empty after grant revocation: {home_after}"
        );
    }
    assert_denied(
        &fx.bob
            .get(&format!("/api/v1/watch/items/{allowed_film}"))
            .await,
        "item after grant revocation",
    );
    assert_error_envelope(
        &fx.bob
            .get(&format!("/api/v1/watch/libraries/{}/items", fx.granted_lib))
            .await,
        StatusCode::FORBIDDEN,
        "forbidden",
        "items after grant revocation",
    );
    let search_after: Value = fx
        .bob
        .get("/api/v1/search?space=watch&q=Test&limit=50")
        .await
        .json();
    assert!(
        search_after["results"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "search must return nothing after grant revocation: {search_after}"
    );
    for (label, path) in [
        ("likes", "/api/v1/watch/likes"),
        ("history", "/api/v1/watch/history"),
        ("continue", "/api/v1/watch/continue"),
    ] {
        let after: Value = fx.bob.get(path).await.json();
        assert!(
            after["items"].as_array().is_some_and(Vec::is_empty),
            "/watch/{label} must be empty after grant revocation: {after}"
        );
    }
    // Admin is unaffected by member grants.
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/watch/items/{allowed_film}"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/watch/libraries/{}/items", fx.denied_lib))
            .await
            .status,
        StatusCode::OK
    );

    app.shutdown().await;
}
