//! Integration tests for Read external metadata: mock OpenLibrary/AniList
//! providers on loopback, manual Identify search/ranking/ACL, the review queue
//! (apply → pending → approve/reject), strict-client SSRF rejection of
//! malicious cover URLs (metadata still applied, cover skipped + activity
//! warning), tags/authors sync and admin-only queue access.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_ao3_support;
mod read_support;

use axum::http::StatusCode;
use common::{TestApp, TestClient};
use read_ao3_support::*;
use read_support::{Seed, insert_work, login_bob, login_carol, seed};
use serde_json::{Value, json};
use vundabar_server::settings::{KEY_METADATA_PROVIDERS, default_metadata_providers, set_raw};
use vundabar_types::{
    ApplyIdentifyResponse, IdentifySearchResponse, MetadataProviderId, MetadataQueueResponse,
    OkResponse, ReadWorkDetail,
};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

const OPENLIBRARY_JSON: &str = r#"{
  "docs": [
    {
      "key": "/works/OL45804W",
      "title": "Dune",
      "author_name": ["Frank Herbert"],
      "first_publish_year": 1965,
      "cover_i": 12345,
      "first_sentence": ["A beginning is the time for taking the most delicate care."]
    },
    {
      "key": "/works/OL999W",
      "title": "Dune Messiah",
      "author_name": ["Frank Herbert"],
      "first_publish_year": 1969
    }
  ]
}"#;

const ANILIST_JSON: &str = r#"{
  "data": {
    "Page": {
      "media": [
        {
          "id": 30002,
          "title": { "romaji": "Dune: The Manga", "english": "Dune: The Manga" },
          "description": "<p>A <b>manga</b> adaptation.</p>",
          "startDate": { "year": 2005 },
          "coverImage": { "large": "https://img.example/dune.jpg" },
          "staff": { "nodes": [ { "name": { "full": "Frank Herbert" } } ] }
        }
      ]
    }
  }
}"#;

async fn spawn_providers() -> (MockServer, MockServer) {
    let openlibrary = spawn_mock(|request| match request.path.as_str() {
        path if path.starts_with("/search.json") => {
            MockResponse::json(serde_json::from_str(OPENLIBRARY_JSON).unwrap())
        }
        path if path.starts_with("/cover") => {
            // Strict SSRF policy must block loopback before any request lands here.
            MockResponse::status(200)
        }
        _ => MockResponse::status(404),
    })
    .await;
    let anilist = spawn_mock(|request| {
        if request.method == "POST" && request.path == "/" {
            MockResponse::json(serde_json::from_str(ANILIST_JSON).unwrap())
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    (openlibrary, anilist)
}

async fn configure_providers(
    app: &TestApp,
    openlibrary_base: &str,
    anilist_base: &str,
    enabled: bool,
) {
    let mut providers = default_metadata_providers();
    for provider in &mut providers {
        match provider.id {
            MetadataProviderId::Openlibrary => {
                provider.enabled = enabled;
                provider.base_url = openlibrary_base.to_owned();
            }
            MetadataProviderId::Anilist => {
                provider.enabled = enabled;
                provider.base_url = anilist_base.to_owned();
            }
            _ => provider.enabled = false,
        }
    }
    set_raw(
        &app.state.db,
        KEY_METADATA_PROVIDERS,
        &serde_json::json!(providers),
    )
    .await
    .unwrap();
}

struct Fixture {
    seed: Seed,
    dune: i64,
}

async fn setup(app: &TestApp) -> Fixture {
    let seed = seed(app).await;
    let dune = insert_work(
        app,
        Some(seed.lib_a),
        None,
        "novel",
        "Dune",
        "dune",
        Some("Frank Herbert"),
        Some(1965),
        Some("A desert planet epic"),
        6000,
    )
    .await;
    Fixture { seed, dune }
}

async fn admin_client(app: &TestApp) -> TestClient {
    app.setup_admin("admin", "password123").await
}

// ---------------------------------------------------------------------------
// Identify search
// ---------------------------------------------------------------------------

#[tokio::test]
async fn identify_search_ranks_mock_provider_candidates() {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let (openlibrary, anilist) = spawn_providers().await;
    configure_providers(&app, &openlibrary.base_url, &anilist.base_url, true).await;
    let bob = login_bob(&app).await;

    // Default query = work title.
    let r = bob
        .get(&format!("/api/v1/read/works/{}/identify", fx.dune))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let response: IdentifySearchResponse = r.json();
    assert_eq!(response.work_id, fx.dune);
    assert_eq!(response.query, "Dune");
    assert!(response.providers_enabled);
    assert_eq!(response.candidates.len(), 3, "2 OpenLibrary + 1 AniList");
    // Scores are sorted descending and computed against the query.
    for pair in response.candidates.windows(2) {
        assert!(
            pair[0].score >= pair[1].score,
            "candidates not sorted: {:?}",
            response.candidates
        );
    }
    let top = &response.candidates[0];
    assert_eq!(top.provider, MetadataProviderId::Openlibrary);
    assert_eq!(top.provider_id, "OL45804W");
    assert_eq!(top.title, "Dune");
    assert_eq!(top.authors, vec!["Frank Herbert"]);
    assert_eq!(top.year, Some(1965));
    assert!(
        top.score > 0.99,
        "exact title should score ~1.0, got {}",
        top.score
    );
    assert_eq!(
        top.cover_url.as_deref(),
        Some("https://covers.openlibrary.org/b/id/12345-M.jpg"),
        "cover URLs are candidates only"
    );
    assert!(
        top.overview
            .as_deref()
            .unwrap_or("")
            .starts_with("A beginning")
    );
    // The AniList candidate ("Dune: The Manga") ranks below the exact match.
    let anilist_card = response
        .candidates
        .iter()
        .find(|c| c.provider == MetadataProviderId::Anilist)
        .expect("anilist candidate");
    assert_eq!(anilist_card.provider_id, "30002");
    assert_eq!(anilist_card.year, Some(2005));
    assert_eq!(anilist_card.authors, vec!["Frank Herbert"]);
    assert!(anilist_card.score < top.score);
    assert!(
        anilist_card.score > 0.8,
        "containment score: {}",
        anilist_card.score
    );
    // OpenLibrary "Dune Messiah" is a partial match.
    let messiah = response
        .candidates
        .iter()
        .find(|c| c.provider_id == "OL999W")
        .expect("messiah candidate");
    assert!(messiah.score > 0.8 && messiah.score < top.score);

    // Both providers were actually queried over loopback.
    {
        let ol_requests = openlibrary.requests.lock().unwrap();
        assert_eq!(ol_requests.len(), 1);
        assert!(
            ol_requests[0].path.contains("/search.json?q=Dune&limit=10"),
            "path: {}",
            ol_requests[0].path
        );
    }
    {
        let al_requests = anilist.requests.lock().unwrap();
        assert_eq!(al_requests.len(), 1);
        assert_eq!(al_requests[0].method, "POST");
        assert_eq!(al_requests[0].json()["variables"]["search"], "Dune");
        assert!(
            al_requests[0].json()["query"]
                .as_str()
                .unwrap()
                .contains("Page")
        );
    }

    // Explicit query: "Dune Messiah" ranks the sequel first.
    let r = bob
        .get(&format!(
            "/api/v1/read/works/{}/identify?q=Dune%20Messiah",
            fx.dune
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let response: IdentifySearchResponse = r.json();
    assert_eq!(response.query, "Dune Messiah");
    assert_eq!(response.candidates[0].provider_id, "OL999W");
    assert!(response.candidates[0].score > 0.97);

    // Magic input `provider:query` restricts the search to that provider only.
    let before_ol = openlibrary.requests.lock().unwrap().len();
    let r = bob
        .get(&format!(
            "/api/v1/read/works/{}/identify?q=anilist:30002%20Dune",
            fx.dune
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let response: IdentifySearchResponse = r.json();
    assert!(
        response
            .candidates
            .iter()
            .all(|c| c.provider == MetadataProviderId::Anilist)
    );
    assert_eq!(
        openlibrary.requests.lock().unwrap().len(),
        before_ol,
        "OpenLibrary must not be queried for an AniList magic input"
    );

    // No providers enabled -> empty candidates, providers_enabled=false, no HTTP.
    configure_providers(&app, &openlibrary.base_url, &anilist.base_url, false).await;
    let before_al = anilist.requests.lock().unwrap().len();
    let r = bob
        .get(&format!("/api/v1/read/works/{}/identify", fx.dune))
        .await;
    let response: IdentifySearchResponse = r.json();
    assert!(!response.providers_enabled);
    assert!(response.candidates.is_empty());
    assert_eq!(anilist.requests.lock().unwrap().len(), before_al);
}

#[tokio::test]
async fn identify_enforces_work_acl_and_auth() {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let (openlibrary, anilist) = spawn_providers().await;
    configure_providers(&app, &openlibrary.base_url, &anilist.base_url, true).await;

    // Carol has no library access -> 403; anonymous -> 401; work in an
    // inaccessible library -> 403; missing work -> 404.
    let carol = login_carol(&app).await;
    let r = carol
        .get(&format!("/api/v1/read/works/{}/identify", fx.dune))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = app
        .client()
        .get(&format!("/api/v1/read/works/{}/identify", fx.dune))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let bob = login_bob(&app).await;
    let r = bob
        .get(&format!("/api/v1/read/works/{}/identify", fx.seed.w5))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob.get("/api/v1/read/works/999999/identify").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // No provider request should have been made for any of the rejected calls.
    assert!(openlibrary.requests.lock().unwrap().is_empty());
    assert!(anilist.requests.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Apply -> review queue -> approve / reject
// ---------------------------------------------------------------------------

#[tokio::test]
async fn identify_apply_queues_and_admin_approve_applies_metadata_and_skips_ssrf_cover() {
    let app = TestApp::new_with_private_endpoints().await;
    let admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let (openlibrary, anilist) = spawn_providers().await;
    configure_providers(&app, &openlibrary.base_url, &anilist.base_url, true).await;
    let bob = login_bob(&app).await;
    let cover_url = format!("{}/cover.jpg", openlibrary.base_url);

    // Apply enqueues only; the work is unchanged until approval.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/identify/apply", fx.dune),
            Some(json!({
                "provider": "openlibrary",
                "provider_id": "OL45804W",
                "title": "Dune (Applied)",
                "overview": "Applied overview",
                "year": 1965,
                "cover_url": cover_url,
                "tags": ["Science Fiction", "Classic", "science fiction"]
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let applied: ApplyIdentifyResponse = r.json();
    assert!(!applied.applied);
    assert!(applied.queued_for_review);
    assert_eq!(applied.work.title, "Dune", "not applied before approval");
    assert_eq!(applied.work.tags, Vec::<String>::new());

    // Bob cannot read the admin queue; anonymous is 401.
    let r = bob.get("/api/v1/admin/metadata/queue").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = app.client().get("/api/v1/admin/metadata/queue").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // Admin sees the pending item with the stored candidate payload.
    let r = admin.get("/api/v1/admin/metadata/queue").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let queue: MetadataQueueResponse = r.json();
    assert_eq!(queue.pending, 1);
    assert_eq!(queue.items.len(), 1);
    let item = &queue.items[0];
    assert_eq!(item.work_id, fx.dune);
    assert_eq!(item.work_title, "Dune");
    assert_eq!(item.provider, "openlibrary");
    assert_eq!(item.provider_id, "OL45804W");
    assert_eq!(item.status, "pending");
    assert_eq!(item.candidate["title"], "Dune (Applied)");
    assert_eq!(item.candidate["year"], 1965);
    assert_eq!(item.candidate["tags"][0], "Science Fiction");
    assert_eq!(item.candidate["provider"], "openlibrary");
    let item_id = item.id;

    // CSRF and admin role are required on approve/reject.
    let r = admin
        .without_csrf()
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/approve"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = bob
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/approve"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = admin
        .post("/api/v1/admin/metadata/queue/999999/approve", None)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Approve: metadata + tags apply even though the loopback cover is blocked
    // by the strict SSRF client.
    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/approve"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let approved: ApplyIdentifyResponse = r.json();
    assert!(approved.applied);
    assert!(!approved.queued_for_review);
    assert_eq!(approved.work.id, fx.dune);
    assert_eq!(approved.work.title, "Dune (Applied)");
    assert_eq!(approved.work.overview.as_deref(), Some("Applied overview"));
    assert_eq!(approved.work.year, Some(1965));
    assert_eq!(
        approved.work.tags,
        vec!["Classic", "Science Fiction"],
        "tags normalized, deduped case-insensitively and sorted by name"
    );
    assert_eq!(
        approved.work.cover_url, None,
        "cover must be skipped when the strict client blocks the URL"
    );

    // The strict client rejected the loopback cover before any HTTP request.
    assert!(
        openlibrary
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|request| !request.path.contains("cover")),
        "strict cover fetch must never reach a loopback URL"
    );

    // Work detail reflects the applied metadata and its provenance.
    let r = bob.get(&format!("/api/v1/read/works/{}", fx.dune)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let detail: ReadWorkDetail = r.json();
    assert_eq!(detail.work.title, "Dune (Applied)");
    assert_eq!(detail.work.overview.as_deref(), Some("Applied overview"));
    assert_eq!(detail.work.tags, vec!["Classic", "Science Fiction"]);
    assert_eq!(detail.metadata_source.as_deref(), Some("openlibrary"));
    assert!(detail.palette.is_none(), "no cover -> no palette");

    // DB-level checks: sort_title re-normalized, tags/authors synced,
    // metadata_json merged, activity log has apply + cover warning.
    let (sort_title, metadata_json): (String, Option<String>) =
        sqlx::query_as("SELECT sort_title, metadata_json FROM read_works WHERE id = ?1")
            .bind(fx.dune)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(
        sort_title,
        vundabar_server::read::series_order::natural_key("Dune (Applied)")
    );
    let metadata: Value = serde_json::from_str(metadata_json.as_deref().unwrap()).unwrap();
    assert_eq!(metadata["metadata_source"], "openlibrary");
    assert_eq!(metadata["provider_id"], "OL45804W");
    let author_links: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM read_work_authors wa JOIN read_authors a ON a.id = wa.author_id WHERE wa.work_id = ?1 AND a.name = 'Frank Herbert'",
    )
    .bind(fx.dune)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(
        author_links, 1,
        "existing author string must be normalized into read_authors"
    );
    let tag_links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM read_work_tags WHERE work_id = ?1")
            .bind(fx.dune)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(tag_links, 2);
    let activity: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, message FROM activity_log ORDER BY id ASC")
            .fetch_all(app.state.db.library())
            .await
            .unwrap();
    assert!(
        activity
            .iter()
            .any(|(kind, message)| kind == "metadata.apply" && message.contains("openlibrary")),
        "missing apply activity: {activity:?}"
    );
    assert!(
        activity
            .iter()
            .any(|(kind, message)| kind == "metadata.cover"
                && message.contains("blocked non-public cover URL")),
        "missing cover-skip warning: {activity:?}"
    );

    // Approved items no longer count as pending; re-reviewing is a 409.
    let r = admin.get("/api/v1/admin/metadata/queue").await;
    let queue: MetadataQueueResponse = r.json();
    assert_eq!(queue.pending, 0);
    assert_eq!(queue.items[0].status, "approved");
    assert!(queue.items[0].reviewed_at.is_some());
    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/approve"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code().as_deref(), Some("conflict"));
    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/reject"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn identify_reject_marks_item_rejected_without_touching_work() {
    let app = TestApp::new_with_private_endpoints().await;
    let admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let bob = login_bob(&app).await;

    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/identify/apply", fx.dune),
            Some(json!({
                "provider": "anilist",
                "provider_id": "30002",
                "title": "Dune: The Manga",
                "year": 2005,
                "tags": ["Manga"]
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let applied: ApplyIdentifyResponse = r.json();
    assert!(applied.queued_for_review);
    let r = admin.get("/api/v1/admin/metadata/queue").await;
    let queue: MetadataQueueResponse = r.json();
    let item_id = queue.items[0].id;

    // Reject requires CSRF.
    let r = admin
        .without_csrf()
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/reject"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/reject"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ok: OkResponse = r.json();
    assert!(ok.ok);

    let r = admin
        .get("/api/v1/admin/metadata/queue?status=rejected")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let queue: MetadataQueueResponse = r.json();
    assert_eq!(queue.pending, 0);
    assert_eq!(queue.items.len(), 1);
    assert_eq!(queue.items[0].id, item_id);
    assert_eq!(queue.items[0].status, "rejected");
    assert!(queue.items[0].reviewed_at.is_some());
    assert_eq!(queue.items[0].candidate["title"], "Dune: The Manga");

    // The work is untouched.
    let title: String = sqlx::query_scalar("SELECT title FROM read_works WHERE id = ?1")
        .bind(fx.dune)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(title, "Dune");
    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/reject"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = admin
        .post("/api/v1/admin/metadata/queue/999999/reject", None)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn identify_apply_validates_input_and_enforces_acl() {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let bob = login_bob(&app).await;

    let base = format!("/api/v1/read/works/{}/identify/apply", fx.dune);
    // Empty provider id.
    let r = bob
        .post(
            &base,
            Some(json!({"provider": "openlibrary", "provider_id": "  ", "title": "X"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    // Empty title when provided.
    let r = bob
        .post(
            &base,
            Some(json!({"provider": "openlibrary", "provider_id": "OL1W", "title": "  "})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Non-http cover URL.
    let r = bob
        .post(
            &base,
            Some(json!({
                "provider": "openlibrary", "provider_id": "OL1W",
                "cover_url": "file:///etc/passwd"
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Out-of-range year.
    let r = bob
        .post(
            &base,
            Some(json!({"provider": "openlibrary", "provider_id": "OL1W", "year": 42})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Unknown provider enum value -> 422 from typed JSON extractor.
    let r = bob
        .post(
            &base,
            Some(json!({"provider": "nope", "provider_id": "OL1W"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);

    // No queue rows were created by rejected payloads.
    let r = _admin.get("/api/v1/admin/metadata/queue").await;
    let queue: MetadataQueueResponse = r.json();
    assert_eq!(queue.pending, 0);

    // CSRF required; inaccessible work -> 403; anonymous -> 401.
    let r = bob
        .without_csrf()
        .post(
            &base,
            Some(json!({"provider": "openlibrary", "provider_id": "OL1W"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/identify/apply", fx.seed.w5),
            Some(json!({"provider": "openlibrary", "provider_id": "OL1W"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = app
        .client()
        .post(
            &base,
            Some(json!({"provider": "openlibrary", "provider_id": "OL1W"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
