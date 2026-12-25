//! W5-C1 security & privacy regression suite — Read Space catalog RBAC/ACL.
//!
//! Two Read libraries with distinct fixture content: `granted` (manga, granted
//! to member `bob`) and `denied` (novels, not granted). The suite proves every
//! catalog surface filters by library ACL and that direct URL/id guessing is
//! denied with a typed 403/404 while the admin gets 200:
//!
//! * `/read/libraries`, `/read/libraries/{id}/works|facets`, `/read/home`;
//! * `/read/works/{id}`, `/read/series/{id}`, `/read/works/{id}/neighbors`,
//!   `/read/works/{id}/bookmarks|annotations`;
//! * `/read/likes`, `/read/history`, `/read/continue` (own-account + ACL);
//! * search (`/api/v1/search?space=read`) never returns ungranted libraries;
//! * collections detail hides ungranted entries (including stale rows) and a
//!   revoked grant removes everything from the member's view immediately.
//!
//! Pages/chapters/resources/artwork ACL + media headers are in
//! `security_read_content.rs`; EPUB SVG XSS + traversal in `security_epub.rs`
//! and `security_traversal.rs`; mutations/CSRF in `security_csrf_spaces.rs`.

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

struct ReadFixture {
    admin: TestClient,
    bob: TestClient,
    bob_id: i64,
    granted_lib: i64,
    denied_lib: i64,
    allowed_works: Vec<i64>,
    denied_works: Vec<i64>,
    allowed_series: Vec<i64>,
    denied_series: Vec<i64>,
}

async fn seed_read(app: &TestApp) -> ReadFixture {
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    let granted_lib = app
        .insert_library("Read Allowed", "read", "manga", &read_manga_root())
        .await;
    let denied_root = copy_fixture_dir(app, "read-library/novels", "read-denied");
    let denied_lib = app
        .insert_library("Read Denied", "read", "novels", &denied_root)
        .await;
    app.grant_access(bob_id, granted_lib).await;
    scan_library(app, granted_lib).await;
    scan_library(app, denied_lib).await;

    ReadFixture {
        admin,
        bob,
        bob_id,
        granted_lib,
        denied_lib,
        allowed_works: read_work_ids(app, granted_lib).await,
        denied_works: read_work_ids(app, denied_lib).await,
        allowed_series: read_series_ids(app, granted_lib).await,
        denied_series: read_series_ids(app, denied_lib).await,
    }
}

/// A denied direct URL must yield a typed 403/404 JSON envelope — never 200,
/// never HTML, never catalog bytes.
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
async fn read_acl_isolates_libraries_works_series_neighbors_lists_search_and_collections() {
    let app = TestApp::new().await;
    let fx = seed_read(&app).await;
    let anon = app.client();

    // Sanity: the fixture scanner indexed both libraries.
    assert!(
        fx.allowed_works.len() >= 4,
        "manga library must index >= 4 works: {:?}",
        fx.allowed_works
    );
    assert!(
        fx.denied_works.len() >= 7,
        "novels library must index >= 7 works: {:?}",
        fx.denied_works
    );
    assert!(
        !fx.allowed_series.is_empty(),
        "manga library must index the Test Manga series"
    );
    assert!(
        !fx.denied_series.is_empty(),
        "novels library must index the Test Novel series"
    );

    let allowed_cbz = read_work_for(&app, fx.granted_lib, "Vol. 1 Ch. 1.cbz")
        .await
        .expect("granted CBZ work");
    let allowed_solo = read_work_for(&app, fx.granted_lib, "Solo Comic")
        .await
        .expect("granted standalone work");
    let denied_epub = read_work_for(&app, fx.denied_lib, "Test Novel.epub")
        .await
        .expect("denied EPUB work");
    let denied_pdf = read_work_for(&app, fx.denied_lib, "Mini Book.pdf")
        .await
        .expect("denied PDF work");

    // --- /read/libraries is ACL-filtered. ---
    let bob_libs: Vec<Value> = fx.bob.get("/api/v1/read/libraries").await.json();
    assert_eq!(
        ids_of(&bob_libs, "id"),
        vec![fx.granted_lib],
        "member must see only the granted Read library"
    );
    let admin_libs: Vec<Value> = fx.admin.get("/api/v1/read/libraries").await.json();
    let mut expected_admin = vec![fx.granted_lib, fx.denied_lib];
    expected_admin.sort_unstable();
    assert_eq!(
        ids_of(&admin_libs, "id"),
        expected_admin,
        "admin sees both Read libraries"
    );
    assert_error_envelope(
        &anon.get("/api/v1/read/libraries").await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous /read/libraries",
    );

    // --- Library works + facets. ---
    let allowed_page: Value = fx
        .bob
        .get(&format!(
            "/api/v1/read/libraries/{}/works?limit=50",
            fx.granted_lib
        ))
        .await
        .json();
    let works = allowed_page["works"].as_array().expect("works array");
    assert!(
        !works.is_empty(),
        "granted library listing must not be empty"
    );
    assert_eq!(allowed_page["library"]["id"], fx.granted_lib);
    for work in works {
        let work_id = work["id"].as_i64().expect("work id");
        assert_eq!(
            work["library_id"].as_i64(),
            Some(fx.granted_lib),
            "works listing leaked a foreign library entry: {work}"
        );
        assert!(fx.allowed_works.contains(&work_id));
        assert!(!fx.denied_works.contains(&work_id));
    }
    let denied_works = fx
        .bob
        .get(&format!("/api/v1/read/libraries/{}/works", fx.denied_lib))
        .await;
    assert_error_envelope(
        &denied_works,
        StatusCode::FORBIDDEN,
        "forbidden",
        "ungranted read library works",
    );
    let admin_denied_page: Value = fx
        .admin
        .get(&format!(
            "/api/v1/read/libraries/{}/works?limit=50",
            fx.denied_lib
        ))
        .await
        .json();
    assert!(
        admin_denied_page["works"]
            .as_array()
            .is_some_and(|works| works.iter().any(|work| work["library_id"] == fx.denied_lib)),
        "admin must see the ungranted library's works"
    );
    assert_error_envelope(
        &fx.bob
            .get(&format!("/api/v1/read/libraries/{}/facets", fx.denied_lib))
            .await,
        StatusCode::FORBIDDEN,
        "forbidden",
        "ungranted read library facets",
    );
    assert_eq!(
        fx.bob
            .get(&format!("/api/v1/read/libraries/{}/facets", fx.granted_lib))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/read/libraries/{}/facets", fx.denied_lib))
            .await
            .status,
        StatusCode::OK
    );
    assert_error_envelope(
        &fx.bob.get("/api/v1/read/libraries/999999/works").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "missing read library works",
    );

    // --- /read/home: libraries + shelves only from granted libraries, even
    //     when the admin has progress in the ungranted library. ---
    let admin_progress = fx
        .admin
        .post(
            &format!("/api/v1/read/works/{denied_pdf}/progress"),
            Some(json!({"chapter_idx": 0, "pct": 0.4})),
        )
        .await;
    assert_eq!(
        admin_progress.status,
        StatusCode::OK,
        "admin progress on denied work: {}",
        admin_progress.text()
    );
    let bob_progress = fx
        .bob
        .post(
            &format!("/api/v1/read/works/{allowed_cbz}/progress"),
            Some(json!({"chapter_idx": 0, "pct": 0.3})),
        )
        .await;
    assert_eq!(
        bob_progress.status,
        StatusCode::OK,
        "member progress on granted work: {}",
        bob_progress.text()
    );

    let home: Value = fx.bob.get("/api/v1/read/home").await.json();
    assert_eq!(
        ids_of(home["libraries"].as_array().expect("home libraries"), "id"),
        vec![fx.granted_lib],
        "read home must only list granted libraries"
    );
    assert!(
        home["continue_reading"]
            .as_array()
            .is_some_and(|cards| cards.iter().any(|card| card["id"] == allowed_cbz)),
        "member's own progress on the granted work must appear in continue_reading: {home}"
    );
    for shelf in ["continue_reading", "recently_added"] {
        for card in home[shelf]
            .as_array()
            .unwrap_or_else(|| panic!("home shelf {shelf}"))
        {
            let card_id = card["id"].as_i64().expect("card id");
            assert_eq!(
                card["library_id"].as_i64(),
                Some(fx.granted_lib),
                "read home shelf {shelf} leaked a foreign card: {card}"
            );
            assert!(fx.allowed_works.contains(&card_id));
            assert!(!fx.denied_works.contains(&card_id));
        }
    }
    let admin_home: Value = fx.admin.get("/api/v1/read/home").await.json();
    assert!(
        admin_home["recently_added"]
            .as_array()
            .is_some_and(|cards| cards.iter().any(|card| card["library_id"] == fx.denied_lib)),
        "admin read home should include items from both libraries"
    );
    assert!(
        admin_home["continue_reading"]
            .as_array()
            .is_some_and(|cards| cards.iter().any(|card| card["id"] == denied_pdf)),
        "admin's own continue_reading should include the denied-library PDF"
    );
    // The admin's progress in the ungranted library must never surface for bob.
    for shelf in ["continue_reading", "recently_added"] {
        assert!(
            !home[shelf]
                .as_array()
                .is_some_and(|cards| cards.iter().any(|card| card["id"] == denied_pdf)),
            "admin's ungranted progress leaked into bob's {shelf}: {home}"
        );
    }

    // --- Work detail: direct id guessing denied, admin 200, missing 404. ---
    let allowed_detail: Value = fx
        .bob
        .get(&format!("/api/v1/read/works/{allowed_cbz}"))
        .await
        .json();
    assert_eq!(allowed_detail["work"]["id"], allowed_cbz);
    assert_eq!(allowed_detail["work"]["library_id"], fx.granted_lib);
    assert_eq!(allowed_detail["work"]["liked"], false);
    assert_eq!(
        allowed_detail["work"]["progress"]["pct"].as_f64(),
        Some(0.3)
    );
    for denied_work in [denied_epub, denied_pdf] {
        let guessed = fx
            .bob
            .get(&format!("/api/v1/read/works/{denied_work}"))
            .await;
        assert_denied(&guessed, &format!("ungranted read work {denied_work}"));
        assert_eq!(
            fx.admin
                .get(&format!("/api/v1/read/works/{denied_work}"))
                .await
                .status,
            StatusCode::OK,
            "admin must read the ungranted work"
        );
    }
    assert_error_envelope(
        &fx.bob.get("/api/v1/read/works/999999").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "nonexistent read work",
    );
    assert_error_envelope(
        &anon.get(&format!("/api/v1/read/works/{allowed_cbz}")).await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous read work",
    );

    // --- Series detail. ---
    let allowed_series = fx.allowed_series[0];
    let denied_series = fx.denied_series[0];
    let series: Value = fx
        .bob
        .get(&format!("/api/v1/read/series/{allowed_series}"))
        .await
        .json();
    assert_eq!(series["series"]["id"], allowed_series);
    for work in series["works"].as_array().expect("series works") {
        assert_eq!(
            work["library_id"].as_i64(),
            Some(fx.granted_lib),
            "series detail leaked a foreign work: {work}"
        );
        assert!(
            fx.allowed_works
                .contains(&work["id"].as_i64().expect("work id"))
        );
    }
    if let Some(resume) = series["resume_work"].as_object() {
        assert_eq!(resume["library_id"].as_i64(), Some(fx.granted_lib));
    }
    let denied_series_resp = fx
        .bob
        .get(&format!("/api/v1/read/series/{denied_series}"))
        .await;
    assert_denied(&denied_series_resp, "ungranted read series");
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/read/series/{denied_series}"))
            .await
            .status,
        StatusCode::OK,
        "admin must read the ungranted series"
    );
    assert_error_envelope(
        &fx.bob.get("/api/v1/read/series/999999").await,
        StatusCode::NOT_FOUND,
        "not_found",
        "nonexistent read series",
    );

    // --- Neighbors: library sequence only, never cross-library. ---
    let neighbors: Value = fx
        .bob
        .get(&format!("/api/v1/read/works/{allowed_cbz}/neighbors"))
        .await
        .json();
    assert_eq!(
        neighbors["total"].as_i64(),
        Some(fx.allowed_works.len() as i64),
        "member neighbor sequence must cover only accessible works: {neighbors}"
    );
    let index = neighbors["index"].as_i64().expect("neighbor index");
    assert!(
        (0..fx.allowed_works.len() as i64).contains(&index),
        "neighbor index out of range: {neighbors}"
    );
    for slot in ["prev_work", "next_work"] {
        if let Some(work) = neighbors[slot].as_object() {
            let work_id = work["id"].as_i64().expect("neighbor id");
            assert_eq!(
                work["library_id"].as_i64(),
                Some(fx.granted_lib),
                "neighbors[{slot}] leaked a foreign work: {neighbors}"
            );
            assert!(fx.allowed_works.contains(&work_id));
        }
    }
    let denied_neighbors = fx
        .bob
        .get(&format!("/api/v1/read/works/{denied_epub}/neighbors"))
        .await;
    assert_denied(&denied_neighbors, "ungranted work neighbors");
    let admin_denied_neighbors: Value = fx
        .admin
        .get(&format!("/api/v1/read/works/{denied_epub}/neighbors"))
        .await
        .json();
    assert_eq!(
        admin_denied_neighbors["total"].as_i64(),
        Some(fx.denied_works.len() as i64),
        "admin neighbors for the ungranted work must stay within its library: {admin_denied_neighbors}"
    );
    for slot in ["prev_work", "next_work"] {
        if let Some(work) = admin_denied_neighbors[slot].as_object() {
            let work_id = work["id"].as_i64().expect("neighbor id");
            assert!(
                fx.denied_works.contains(&work_id) && !fx.allowed_works.contains(&work_id),
                "admin neighbors[{slot}] leaked a work from another library: {admin_denied_neighbors}"
            );
        }
    }

    // --- Bookmarks/annotations list endpoints enforce scope + ACL. ---
    for (label, path) in [
        (
            "bookmarks",
            format!("/api/v1/read/works/{denied_epub}/bookmarks"),
        ),
        (
            "annotations",
            format!("/api/v1/read/works/{denied_epub}/annotations"),
        ),
    ] {
        let denied = fx.bob.get(&path).await;
        assert_denied(&denied, &format!("ungranted work {label}"));
        assert_eq!(
            fx.admin.get(&path).await.status,
            StatusCode::OK,
            "admin {label} on ungranted work"
        );
        assert_eq!(
            fx.bob
                .get(&format!("/api/v1/read/works/{allowed_cbz}/{label}"))
                .await
                .status,
            StatusCode::OK,
            "member {label} on granted work"
        );
    }

    // --- /read/likes, /history, /continue: own-account + ACL-filtered. ---
    let bob_like = fx
        .bob
        .post(
            &format!("/api/v1/read/works/{allowed_cbz}/like"),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(
        bob_like.status,
        StatusCode::OK,
        "member like: {}",
        bob_like.text()
    );
    let admin_like = fx
        .admin
        .post(
            &format!("/api/v1/read/works/{denied_pdf}/like"),
            Some(json!({"liked": true})),
        )
        .await;
    assert_eq!(
        admin_like.status,
        StatusCode::OK,
        "admin like on denied work: {}",
        admin_like.text()
    );
    for (label, path) in [
        ("likes", "/api/v1/read/likes"),
        ("history", "/api/v1/read/history"),
        ("continue", "/api/v1/read/continue"),
    ] {
        let bob_list: Value = fx.bob.get(path).await.json();
        let cards = bob_list["works"]
            .as_array()
            .unwrap_or_else(|| panic!("{label} works array: {bob_list}"));
        for card in cards {
            assert_eq!(
                card["library_id"].as_i64(),
                Some(fx.granted_lib),
                "/read/{label} leaked a foreign work: {card}"
            );
            assert!(
                fx.allowed_works
                    .contains(&card["id"].as_i64().expect("card id"))
            );
        }
        if label == "likes" {
            assert!(
                cards.iter().any(|card| card["id"] == allowed_cbz),
                "member likes must include the liked granted work: {bob_list}"
            );
        }
        if label == "continue" {
            assert!(
                cards.iter().any(|card| card["id"] == allowed_cbz),
                "member continue must include the in-progress granted work: {bob_list}"
            );
        }
        // Admin lists are own-account: the denied-library work shows up there.
        let admin_list: Value = fx.admin.get(path).await.json();
        let admin_cards = admin_list["works"]
            .as_array()
            .unwrap_or_else(|| panic!("admin {label} works array"));
        for card in admin_cards {
            let card_id = card["id"].as_i64().expect("card id");
            assert!(
                fx.denied_works.contains(&card_id) || fx.allowed_works.contains(&card_id),
                "admin /read/{label} returned an unknown work: {card}"
            );
        }
        if label == "likes" {
            assert!(
                admin_cards.iter().any(|card| card["id"] == denied_pdf),
                "admin likes must include the denied-library work: {admin_list}"
            );
        }
        if label == "continue" {
            assert!(
                admin_cards.iter().any(|card| card["id"] == denied_pdf),
                "admin continue must include the denied-library work: {admin_list}"
            );
        }
    }
    assert_error_envelope(
        &anon.get("/api/v1/read/likes").await,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous /read/likes",
    );

    // --- Search: no ungranted hits; admin sees both libraries. ---
    let solo: Value = fx
        .bob
        .get("/api/v1/search?space=read&q=Solo&limit=50")
        .await
        .json();
    let solo_hits = solo["results"].as_array().expect("search results");
    assert!(
        !solo_hits.is_empty(),
        "search for 'Solo' must hit the granted 'Solo Comic' work: {solo}"
    );
    for hit in solo_hits {
        assert_eq!(
            hit["library_id"].as_i64(),
            Some(fx.granted_lib),
            "search leaked an ungranted library hit: {hit}"
        );
        let entry_id = hit["entry_id"].as_i64().expect("hit entry id");
        assert!(fx.allowed_works.contains(&entry_id));
        assert!(!fx.denied_works.contains(&entry_id));
    }
    // "Novel" only exists in the ungranted library → no bob hits, admin hits.
    let bob_novel: Value = fx
        .bob
        .get("/api/v1/search?space=read&q=Novel&limit=50")
        .await
        .json();
    assert!(
        bob_novel["results"].as_array().is_some_and(Vec::is_empty),
        "search must not reveal the ungranted 'Test Novel': {bob_novel}"
    );
    let admin_novel: Value = fx
        .admin
        .get("/api/v1/search?space=read&q=Novel&limit=50")
        .await
        .json();
    assert!(
        admin_novel["results"]
            .as_array()
            .is_some_and(|hits| hits.iter().any(|hit| hit["library_id"] == fx.denied_lib)),
        "admin search must include the ungranted library: {admin_novel}"
    );
    let bob_test: Value = fx
        .bob
        .get("/api/v1/search?space=read&q=Test&limit=50")
        .await
        .json();
    for hit in bob_test["results"].as_array().expect("bob Test hits") {
        assert_eq!(
            hit["library_id"].as_i64(),
            Some(fx.granted_lib),
            "search leaked an ungranted library hit: {hit}"
        );
    }

    // --- Collections hide ungranted entries; adding one is forbidden. ---
    let collection_id = create_collection(&fx.bob, "read", "bob-read-list").await;
    let added = fx
        .bob
        .post(
            &format!("/api/v1/collections/{collection_id}/items"),
            Some(json!({"space": "read", "entry_id": allowed_cbz})),
        )
        .await;
    assert_eq!(
        added.status,
        StatusCode::OK,
        "add granted read work: {}",
        added.text()
    );
    let add_denied = fx
        .bob
        .post(
            &format!("/api/v1/collections/{collection_id}/items"),
            Some(json!({"space": "read", "entry_id": denied_epub})),
        )
        .await;
    assert_error_envelope(
        &add_denied,
        StatusCode::FORBIDDEN,
        "forbidden",
        "add ungranted read work to collection",
    );
    let now = vundabar_server::db::now_ms();
    sqlx::query(
        "INSERT OR IGNORE INTO collection_items (collection_id, entry_id, added_at) VALUES (?1, ?2, ?3)",
    )
    .bind(collection_id)
    .bind(denied_epub)
    .bind(now)
    .execute(app.state.db.library())
    .await
    .expect("insert stale read collection entry");
    assert_eq!(
        collection_entry_ids(&fx.bob, collection_id).await,
        vec![allowed_cbz],
        "read collection detail must hide ungranted works"
    );
    assert_error_envelope(
        &fx.admin
            .get(&format!("/api/v1/collections/{collection_id}"))
            .await,
        StatusCode::NOT_FOUND,
        "not_found",
        "another account's read collection",
    );

    // --- Revoking the grant removes everything from the member's view. ---
    sqlx::query("DELETE FROM account_library_access WHERE account_id = ?1 AND library_id = ?2")
        .bind(fx.bob_id)
        .bind(fx.granted_lib)
        .execute(app.state.db.library())
        .await
        .expect("revoke read grant");
    assert!(
        collection_entry_ids(&fx.bob, collection_id)
            .await
            .is_empty(),
        "read collection detail must hide entries once access is revoked"
    );
    let libs_after: Vec<Value> = fx.bob.get("/api/v1/read/libraries").await.json();
    assert!(
        libs_after.is_empty(),
        "revoked library must leave /read/libraries: {libs_after:?}"
    );
    let home_after: Value = fx.bob.get("/api/v1/read/home").await.json();
    assert!(
        home_after["libraries"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    for shelf in ["continue_reading", "recently_added"] {
        assert!(
            home_after[shelf].as_array().is_some_and(Vec::is_empty),
            "read home shelf {shelf} must be empty after grant revocation: {home_after}"
        );
    }
    assert_denied(
        &fx.bob
            .get(&format!("/api/v1/read/works/{allowed_cbz}"))
            .await,
        "read work after grant revocation",
    );
    assert_error_envelope(
        &fx.bob
            .get(&format!("/api/v1/read/libraries/{}/works", fx.granted_lib))
            .await,
        StatusCode::FORBIDDEN,
        "forbidden",
        "works after grant revocation",
    );
    for (label, path) in [
        ("likes", "/api/v1/read/likes"),
        ("history", "/api/v1/read/history"),
        ("continue", "/api/v1/read/continue"),
    ] {
        let after: Value = fx.bob.get(path).await.json();
        assert!(
            after["works"].as_array().is_some_and(Vec::is_empty),
            "/read/{label} must be empty after grant revocation: {after}"
        );
    }
    let search_after: Value = fx
        .bob
        .get("/api/v1/search?space=read&q=Solo&limit=50")
        .await
        .json();
    assert!(
        search_after["results"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "search must return nothing after grant revocation: {search_after}"
    );
    // Admin is unaffected by member grants and still sees everything.
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/read/works/{allowed_cbz}"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        fx.admin
            .get(&format!("/api/v1/read/works/{denied_epub}"))
            .await
            .status,
        StatusCode::OK
    );

    let _ = allowed_solo;
    app.shutdown().await;
}
