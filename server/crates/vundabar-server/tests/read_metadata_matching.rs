//! Integration tests for Read metadata matching / identify / auto-match:
//! direct `provider:id` + URL + ISBN lookups, title-only provider queries with
//! author/year hints kept for scoring, series-aware default queries,
//! `supported_kinds` filtering, `failed_providers`/`provider_status`
//! diagnostics, `authors` through identify apply → approve, review helpers,
//! `do_not_match` locks and the opt-in auto-match worker.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_ao3_support;
mod read_support;

use axum::http::StatusCode;
use common::{TestApp, TestClient};
use read_ao3_support::{MockRequest, MockResponse, spawn_mock};
use read_support::{Seed, insert_work, login_bob, seed};
use serde_json::{Value, json};
use vundabar_server::settings::{KEY_METADATA_PROVIDERS, default_metadata_providers, set_raw};
use vundabar_types::{
    ApplyIdentifyResponse, IdentifySearchResponse, JobProgressDto, MetadataLocksResponse,
    MetadataMatchAccepted, MetadataProviderId, MetadataQueueResponse, ReadWorkDetail,
};

async fn admin_client(app: &TestApp) -> TestClient {
    app.setup_admin("admin", "password123").await
}

async fn configure(app: &TestApp, overrides: &[(MetadataProviderId, &str)]) {
    let mut providers = default_metadata_providers();
    for provider in &mut providers {
        provider.enabled = false;
        if let Some((_, base)) = overrides.iter().find(|(id, _)| *id == provider.id) {
            provider.enabled = true;
            provider.base_url = (*base).to_owned();
        }
    }
    set_raw(&app.state.db, KEY_METADATA_PROVIDERS, &json!(providers))
        .await
        .unwrap();
}

fn anilist_mock() -> impl Fn(&MockRequest) -> MockResponse + Send + Sync + 'static {
    |request: &MockRequest| {
        if request.method != "POST" || request.path != "/" {
            return MockResponse::status(404);
        }
        let body = request.json();
        let vars = &body["variables"];
        if let Some(id) = vars.get("id").and_then(Value::as_i64) {
            if id == 30642 {
                return MockResponse::json(json!({"data": {"Media": {
                    "id": 30642,
                    "format": "MANGA",
                    "title": {"romaji": "Vagabond", "english": "Vagabond"},
                    "description": "<p>Samurai.</p>",
                    "startDate": {"year": 1998},
                    "coverImage": {"large": "https://img.example/vagabond.jpg"},
                    "staff": {"nodes": [{"name": {"full": "Takehiko Inoue"}}]}
                }}}));
            }
            return MockResponse::json(json!({"data": {"Media": null}}));
        }
        let search = vars["search"].as_str().unwrap_or("");
        let media = match search {
            "Vagabond" => vec![json!({
                "id": 30642, "format": "MANGA",
                "title": {"romaji": "Vagabond"},
                "startDate": {"year": 1998},
                "staff": {"nodes": [{"name": {"full": "Takehiko Inoue"}}]}
            })],
            "Test Manga" => vec![json!({
                "id": 777, "format": "MANGA",
                "title": {"romaji": "Test Manga"},
                "startDate": {"year": 2001},
                "staff": {"nodes": [
                    {"name": {"full": "Alice Author"}},
                    {"name": {"full": "Bob Writer"}}
                ]}
            })],
            "Dune" => vec![json!({
                "id": 4242, "format": "NOVEL",
                "title": {"romaji": "Dune", "english": "Dune"},
                "description": "Desert planet.",
                "startDate": {"year": 1965},
                "coverImage": {"large": "https://img.example/dune.jpg"},
                "staff": {"nodes": [{"name": {"full": "Frank Herbert"}}]}
            })],
            _ => Vec::new(),
        };
        MockResponse::json(json!({"data": {"Page": {"media": media}}}))
    }
}

fn openlibrary_mock() -> impl Fn(&MockRequest) -> MockResponse + Send + Sync + 'static {
    |request: &MockRequest| match request.path.as_str() {
        path if path.starts_with("/works/OL893414W.json") => MockResponse::json(json!({
            "key": "/works/OL893414W",
            "title": "Dune",
            "authors": [{"author": {"key": "/authors/OL1A"}}],
            "first_publish_date": "1965",
            "description": {"value": "<p>Desert planet.</p>"},
            "covers": [12345]
        })),
        path if path.starts_with("/authors/OL1A.json") => {
            MockResponse::json(json!({"name": "Frank Herbert"}))
        }
        path if path.starts_with("/search.json") => {
            if path.contains("isbn") {
                MockResponse::json(json!({"docs": [{
                    "key": "/works/OL45804W",
                    "title": "Dune",
                    "author_name": ["Frank Herbert"],
                    "first_publish_year": 1965,
                    "cover_i": 12345,
                    "first_sentence": ["A beginning."]
                }]}))
            } else if path.contains("Vagabond") {
                MockResponse::json(json!({"docs": [{
                    "key": "/works/OL777W",
                    "title": "Vagabond",
                    "author_name": ["Takehiko Inoue"],
                    "first_publish_year": 1998
                }]}))
            } else {
                MockResponse::json(json!({"docs": []}))
            }
        }
        _ => MockResponse::status(404),
    }
}

struct Fixture {
    seed: Seed,
    dune: i64,
}

async fn setup(app: &TestApp) -> Fixture {
    let seeded = seed(app).await;
    let dune = insert_work(
        app,
        Some(seeded.lib_a),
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
    Fixture { seed: seeded, dune }
}

#[tokio::test]
async fn identify_by_id_url_isbn_title_hints_and_series_default() {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let anilist = spawn_mock(anilist_mock()).await;
    let openlibrary = spawn_mock(openlibrary_mock()).await;
    configure(
        &app,
        &[
            (MetadataProviderId::Anilist, &anilist.base_url),
            (MetadataProviderId::Openlibrary, &openlibrary.base_url),
        ],
    )
    .await;
    let bob = login_bob(&app).await;
    async fn identify(bob: &TestClient, work: i64, q: Option<&str>) -> IdentifySearchResponse {
        let path = match q {
            Some(q) => format!(
                "/api/v1/read/works/{work}/identify?q={}",
                q.replace(' ', "%20")
                    .replace(':', "%3A")
                    .replace('/', "%2F")
            ),
            None => format!("/api/v1/read/works/{work}/identify"),
        };
        let response = bob.get(&path).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        response.json()
    }

    // 1) `provider:id` → by-id GraphQL lookup; matching id scores 1.0.
    let r = identify(&bob, fx.seed.w2, Some("anilist:30642")).await;
    assert_eq!(r.query, "anilist:30642");
    assert_eq!(r.candidates.len(), 1, "{:?}", r.candidates);
    assert_eq!(r.candidates[0].provider, MetadataProviderId::Anilist);
    assert_eq!(r.candidates[0].provider_id, "30642");
    assert_eq!(r.candidates[0].score, 1.0);
    assert_eq!(r.candidates[0].title, "Vagabond");
    assert_eq!(r.candidates[0].authors, vec!["Takehiko Inoue"]);
    assert_eq!(
        r.candidates[0].format_hint.as_deref(),
        Some("manga"),
        "AniList format hint is exposed for kind alignment"
    );
    assert!(r.failed_providers.is_empty());
    assert_eq!(r.provider_status.len(), 1);
    assert!(r.provider_status[0].ok);
    {
        let requests = anilist.requests.lock().unwrap();
        let last = requests.last().unwrap();
        assert_eq!(last.json()["variables"]["id"], 30642);
        assert!(last.json()["variables"].get("search").is_none());
    }
    // 2) Provider URL → same by-id lookup.
    let r = identify(&bob, fx.seed.w2, Some("https://anilist.co/manga/30642")).await;
    assert_eq!(r.candidates.len(), 1);
    assert_eq!(r.candidates[0].provider_id, "30642");
    assert_eq!(r.candidates[0].score, 1.0);

    // 3) OpenLibrary work URL / `openlibrary:` prefix → by-id fetch + author
    // name resolution; explicit provider hint bypasses kind filtering.
    let r = identify(&bob, fx.seed.w2, Some("openlibrary:OL893414W")).await;
    assert_eq!(r.candidates.len(), 1, "{:?}", r.candidates);
    let candidate = &r.candidates[0];
    assert_eq!(candidate.provider, MetadataProviderId::Openlibrary);
    assert_eq!(candidate.provider_id, "OL893414W");
    assert_eq!(candidate.title, "Dune");
    assert_eq!(candidate.authors, vec!["Frank Herbert"]);
    assert_eq!(candidate.year, Some(1965));
    assert_eq!(
        candidate.cover_url.as_deref(),
        Some("https://covers.openlibrary.org/b/id/12345-M.jpg")
    );
    assert_eq!(candidate.score, 1.0);
    let r = identify(
        &bob,
        fx.seed.w2,
        Some("https://openlibrary.org/works/OL893414W"),
    )
    .await;
    assert_eq!(r.candidates[0].provider_id, "OL893414W");
    assert_eq!(r.candidates[0].score, 1.0);

    // 4) ISBN lookup on a novel work: OpenLibrary search gets the ISBN and the
    // exact hit scores 1.0 (not 0.0 computed against "isbn:...").
    let r = identify(&bob, fx.dune, Some("isbn:978-0-441-17271-9")).await;
    let hit = r
        .candidates
        .iter()
        .find(|c| c.provider == MetadataProviderId::Openlibrary)
        .expect("OpenLibrary ISBN candidate");
    assert_eq!(hit.title, "Dune");
    assert_eq!(hit.score, 1.0);
    assert!(
        r.provider_status
            .iter()
            .any(|s| s.provider == MetadataProviderId::Anilist && s.ok && s.candidates == 0),
        "AniList has no ISBN lookup and reports 0 candidates without failing: {:?}",
        r.provider_status
    );
    {
        let requests = openlibrary.requests.lock().unwrap();
        let last = requests.last().unwrap();
        assert!(
            last.path.contains("isbn%3A9780441172719") || last.path.contains("isbn:9780441172719"),
            "ISBN query: {}",
            last.path
        );
    }
    let openlibrary_before_default = openlibrary.requests.lock().unwrap().len();

    // 5) `Title - Author` and `(year)` hints are stripped before reaching
    // providers but still score the candidates; no drop in recall.
    let r = identify(&bob, fx.seed.w2, Some("Vagabond - Takehiko Inoue")).await;
    assert_eq!(r.candidates[0].provider_id, "30642");
    assert_eq!(r.candidates[0].score, 1.0, "{:?}", r.candidates[0]);
    {
        let requests = anilist.requests.lock().unwrap();
        let last = requests.last().unwrap();
        assert_eq!(
            last.json()["variables"]["search"],
            "Vagabond",
            "author hint must not be sent to providers"
        );
    }
    let r = identify(&bob, fx.seed.w2, Some("Vagabond (1998)")).await;
    assert_eq!(r.candidates[0].provider_id, "30642");
    assert!(r.candidates[0].score > 0.99);

    // 6) Omitted q → series-aware default ("Test Manga"), not the noisy work
    // title; providers are filtered by supported_kinds (OpenLibrary is not a
    // manga provider and must not be queried).
    let r = identify(&bob, fx.seed.w1, None).await;
    assert_eq!(r.query, "Test Manga");
    assert_eq!(r.candidates[0].provider_id, "777");
    assert_eq!(r.candidates[0].score, 1.0, "{:?}", r.candidates[0]);
    assert_eq!(r.provider_status.len(), 1);
    assert_eq!(r.provider_status[0].provider, MetadataProviderId::Anilist);
    {
        let requests = anilist.requests.lock().unwrap();
        let last = requests.last().unwrap();
        let search = last.json()["variables"]["search"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        assert_eq!(search, "Test Manga");
    }
    assert_eq!(
        openlibrary.requests.lock().unwrap().len(),
        openlibrary_before_default,
        "OpenLibrary must be filtered out for a manga work"
    );
    assert!(
        openlibrary_before_default >= 4,
        "explicit by-id lookups hit OpenLibrary before the default query"
    );

    // 7) An explicit q that only a filtered-out provider supports still works
    // when the provider is named explicitly.
    let r = identify(&bob, fx.seed.w2, Some("openlibrary:OL893414W")).await;
    assert_eq!(r.candidates[0].provider, MetadataProviderId::Openlibrary);
}

#[tokio::test]
async fn identify_reports_failed_and_missing_key_providers() {
    if std::env::var("VUNDABAR_HARDCOVER_API_KEY").is_ok() {
        return;
    }
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let anilist = spawn_mock(anilist_mock()).await;
    let failing = spawn_mock(|_request: &MockRequest| MockResponse::status(500)).await;
    let hardcover = spawn_mock(|_request: &MockRequest| {
        MockResponse::json(json!({"data": {"search": {"results": {"hits": []}}}}))
    })
    .await;
    configure(
        &app,
        &[
            (MetadataProviderId::Anilist, &anilist.base_url),
            (MetadataProviderId::Openlibrary, &failing.base_url),
            (MetadataProviderId::Hardcover, &hardcover.base_url),
        ],
    )
    .await;
    let bob = login_bob(&app).await;

    let r = bob
        .get(&format!("/api/v1/read/works/{}/identify?q=Dune", fx.dune))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let response: IdentifySearchResponse = r.json();
    assert!(response.providers_enabled);
    let top = &response.candidates[0];
    assert_eq!(top.provider, MetadataProviderId::Anilist);
    assert_eq!(top.score, 1.0, "{:?}", response.candidates);
    assert_eq!(
        response.failed_providers,
        vec![MetadataProviderId::Openlibrary],
        "upstream 500 is a failure"
    );
    let status = |id: MetadataProviderId| {
        response
            .provider_status
            .iter()
            .find(|status| status.provider == id)
            .unwrap_or_else(|| panic!("missing provider status for {}", id.as_str()))
    };
    assert!(status(MetadataProviderId::Anilist).ok);
    assert_eq!(status(MetadataProviderId::Anilist).candidates, 1);
    let failed = status(MetadataProviderId::Openlibrary);
    assert!(!failed.ok);
    assert_eq!(failed.error.as_deref(), Some("http_status_500"));
    let missing = status(MetadataProviderId::Hardcover);
    assert!(!missing.ok);
    assert_eq!(missing.error.as_deref(), Some("missing_api_key"));
    assert!(
        !response
            .failed_providers
            .contains(&MetadataProviderId::Hardcover),
        "missing optional key is reported in provider_status, not failed_providers"
    );
    assert!(
        hardcover.requests.lock().unwrap().is_empty(),
        "no request is made without the Hardcover token"
    );

    // With only book/novel providers enabled, a comic work has no applicable
    // provider: empty result, zero HTTP.
    configure(
        &app,
        &[
            (MetadataProviderId::Openlibrary, &failing.base_url),
            (MetadataProviderId::Hardcover, &hardcover.base_url),
        ],
    )
    .await;
    let failing_before = failing.requests.lock().unwrap().len();
    let r = bob
        .get(&format!("/api/v1/read/works/{}/identify", fx.seed.w4))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let response: IdentifySearchResponse = r.json();
    assert!(!response.providers_enabled);
    assert!(response.candidates.is_empty());
    assert!(response.provider_status.is_empty());
    assert!(response.failed_providers.is_empty());
    assert_eq!(
        failing.requests.lock().unwrap().len(),
        failing_before,
        "no provider request for an unsupported work kind"
    );
}

#[tokio::test]
async fn approve_applies_candidate_authors_tags_and_provenance() {
    let app = TestApp::new().await;
    let admin = admin_client(&app).await;
    let fx = setup(&app).await;
    let bob = login_bob(&app).await;
    let work_id = fx.seed.w4;

    let before: ReadWorkDetail = {
        let r = bob.get(&format!("/api/v1/read/works/{work_id}")).await;
        assert_eq!(r.status, StatusCode::OK);
        r.json()
    };
    assert_eq!(before.work.author.as_deref(), Some("Alice Author"));

    // Apply with authors (previously dropped) + tags + title/overview/year.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{work_id}/identify/apply"),
            Some(json!({
                "provider": "openlibrary",
                "provider_id": "OL777W",
                "title": "Solo Comic (Applied)",
                "overview": "Applied overview",
                "year": 1999,
                "tags": ["Classic", "Comedy"],
                "authors": ["Frank Herbert", "Brian Herbert"]
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let queued: ApplyIdentifyResponse = r.json();
    assert!(!queued.applied);
    assert_eq!(
        queued.work.author.as_deref(),
        Some("Alice Author"),
        "apply only queues; nothing is written before approval"
    );

    let r = admin
        .get("/api/v1/admin/metadata/queue?status=pending")
        .await;
    let queue: MetadataQueueResponse = r.json();
    let item = queue
        .items
        .iter()
        .find(|item| item.work_id == work_id)
        .expect("pending queue item");
    assert_eq!(
        item.candidate["authors"],
        json!(["Frank Herbert", "Brian Herbert"]),
        "candidate_json stores authors"
    );
    let item_id = item.id;

    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/queue/{item_id}/approve"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let approved: ApplyIdentifyResponse = r.json();
    assert!(approved.applied);
    assert_eq!(approved.work.title, "Solo Comic (Applied)");
    assert_eq!(
        approved.work.author.as_deref(),
        Some("Frank Herbert, Brian Herbert")
    );
    assert_eq!(approved.work.year, Some(1999));
    assert_eq!(approved.work.overview.as_deref(), Some("Applied overview"));
    let mut tags = approved.work.tags.clone();
    tags.sort();
    assert_eq!(tags, vec!["Classic", "Comedy"]);

    // DB-level authors relation replaced (no leftover Alice Author link).
    let authors: Vec<String> = sqlx::query_scalar(
        "SELECT a.name FROM read_authors a JOIN read_work_authors wa ON wa.author_id = a.id WHERE wa.work_id = ?1 ORDER BY a.name",
    )
    .bind(work_id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(authors, vec!["Brian Herbert", "Frank Herbert"]);
    let tag_names: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM read_tags t JOIN read_work_tags wt ON wt.tag_id = t.id WHERE wt.work_id = ?1 ORDER BY t.name",
    )
    .bind(work_id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(tag_names, vec!["Classic", "Comedy"]);

    let detail: ReadWorkDetail = {
        let r = bob.get(&format!("/api/v1/read/works/{work_id}")).await;
        assert_eq!(r.status, StatusCode::OK);
        r.json()
    };
    assert_eq!(
        detail.work.author.as_deref(),
        Some("Frank Herbert, Brian Herbert")
    );
    assert_eq!(detail.metadata_source.as_deref(), Some("openlibrary"));
    let raw: String = sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE id = ?1")
        .bind(work_id)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    let meta: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(meta["metadata_source"], "openlibrary");
    assert_eq!(meta["provider_id"], "OL777W");
    assert!(meta["identified_at"].is_i64());
}

#[tokio::test]
async fn review_locks_and_auto_match_worker() {
    let app = TestApp::new_with_private_endpoints().await;
    let admin = admin_client(&app).await;
    let seeded = seed(&app).await;
    let anilist = spawn_mock(anilist_mock()).await;
    configure(&app, &[(MetadataProviderId::Anilist, &anilist.base_url)]).await;
    let bob = login_bob(&app).await;

    // Lock w4 (Solo Comic) as "Do Not Match"; manual identify still works.
    let r = admin
        .patch(
            "/api/v1/admin/metadata/locks",
            Some(json!({"work_ids": [seeded.w4], "locked": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let locks: MetadataLocksResponse = admin.get("/api/v1/admin/metadata/locks").await.json();
    assert_eq!(locks.work_ids, vec![seeded.w4]);
    let r = bob
        .get(&format!("/api/v1/read/works/{}/identify", seeded.w4))
        .await;
    assert_eq!(r.status, StatusCode::OK, "manual identify ignores locks");
    // Lock mutation requires CSRF.
    let r = admin
        .without_csrf()
        .patch(
            "/api/v1/admin/metadata/locks",
            Some(json!({"work_ids": [seeded.w4], "locked": false})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));

    // Auto-match sweep: w1/w2/w3 share the series "Test Manga" → AniList
    // returns an exact match with the matching author → auto-applied; w4 is
    // locked and w5 has no candidate → skipped.
    let r = admin
        .post("/api/v1/admin/metadata/match", Some(json!({"limit": 20})))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: MetadataMatchAccepted = r.json();
    assert!(
        accepted.job_id.starts_with("metadata-match-"),
        "{}",
        accepted.job_id
    );
    assert_eq!(accepted.works, 4, "w4 locked out; w1,w2,w3,w5 selected");

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let job: JobProgressDto = loop {
        let r = admin
            .get(&format!("/api/v1/admin/metadata/match/{}", accepted.job_id))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        let job: JobProgressDto = r.json();
        if job.done {
            break job;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "auto-match job did not finish: {job:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    };
    assert_eq!(job.status, vundabar_types::JobStatus::Completed, "{job:?}");
    assert_eq!(
        job.message.as_deref(),
        Some("matched 3, skipped 1, failed 0"),
        "{job:?}"
    );

    // Applied works keep their title; provenance + auto-match keys are set.
    for work_id in [seeded.w1, seeded.w2, seeded.w3] {
        let raw: String = sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE id = ?1")
            .bind(work_id)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
        let meta: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(meta["auto_matched"], true, "w{work_id}: {meta}");
        assert_eq!(meta["metadata_source"], "anilist");
        assert_eq!(meta["auto_matched_provider"], "anilist");
        assert_eq!(meta["auto_matched_title"], "Test Manga");
        assert_eq!(meta["auto_matched_provider_id"], "777");
        assert!(
            meta["auto_matched_score"].as_f64().unwrap() >= 0.90,
            "auto-match gate score: {meta}"
        );
        assert_eq!(meta["auto_matched_query"], "Test Manga");
    }
    let title: String = sqlx::query_scalar("SELECT title FROM read_works WHERE id = ?1")
        .bind(seeded.w1)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(
        title, "Vol. 1 Ch. 1",
        "auto-match must not overwrite titles"
    );
    let author: Option<String> = sqlx::query_scalar("SELECT author FROM read_works WHERE id = ?1")
        .bind(seeded.w1)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(author.as_deref(), Some("Alice Author"));
    let w4_meta: Option<String> =
        sqlx::query_scalar("SELECT metadata_json FROM read_works WHERE id = ?1")
            .bind(seeded.w4)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    let w4_meta: Value = serde_json::from_str(&w4_meta.unwrap()).unwrap();
    assert!(
        w4_meta.get("metadata_source").is_none(),
        "locked work untouched"
    );

    // A locked work cannot be swept explicitly → 409.
    let r = admin
        .post(
            "/api/v1/admin/metadata/match",
            Some(json!({"work_id": seeded.w4})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());

    // Unlock w4; an explicit sweep skips it (no candidates) without error.
    let r = admin
        .patch(
            "/api/v1/admin/metadata/locks",
            Some(json!({"work_ids": [seeded.w4], "locked": false})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let locks: MetadataLocksResponse = admin.get("/api/v1/admin/metadata/locks").await.json();
    assert!(locks.work_ids.is_empty());
    let r = admin
        .post(
            "/api/v1/admin/metadata/match",
            Some(json!({"work_id": seeded.w4})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: MetadataMatchAccepted = r.json();
    assert_eq!(accepted.works, 1);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let job: JobProgressDto = admin
            .get(&format!("/api/v1/admin/metadata/match/{}", accepted.job_id))
            .await
            .json();
        if job.done {
            assert_eq!(
                job.message.as_deref(),
                Some("matched 0, skipped 1, failed 0")
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "second job timed out"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // Review helpers: enqueue for w4 (no candidate was found), list/detail/dismiss.
    let r = bob
        .post(
            &format!("/api/v1/read/works/{}/identify/apply", seeded.w4),
            Some(json!({
                "provider": "openlibrary",
                "provider_id": "OL555W",
                "title": "Other Manga (Candidate)",
                "authors": ["Some Author"]
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let review: MetadataQueueResponse = admin.get("/api/v1/admin/metadata/review").await.json();
    assert!(review.pending >= 1);
    assert!(
        review.items.iter().any(|item| item.work_id == seeded.w4),
        "{:?}",
        review.items
    );
    let detail: MetadataQueueResponse = admin
        .get(&format!("/api/v1/admin/metadata/review/{}", seeded.w4))
        .await
        .json();
    assert!(!detail.items.is_empty());
    assert!(detail.items.iter().all(|item| item.work_id == seeded.w4));
    assert_eq!(detail.pending, i64::try_from(detail.items.len()).unwrap());
    assert_eq!(detail.items[0].candidate["authors"], json!(["Some Author"]));
    let r = admin
        .post(
            &format!("/api/v1/admin/metadata/review/{}/dismiss", seeded.w4),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let detail: MetadataQueueResponse = admin
        .get(&format!("/api/v1/admin/metadata/review/{}", seeded.w4))
        .await
        .json();
    assert!(detail.items.is_empty());
    assert_eq!(detail.pending, 0);
    let queue: MetadataQueueResponse = admin
        .get("/api/v1/admin/metadata/queue?status=pending")
        .await
        .json();
    assert_eq!(queue.pending, 0);
    let r = admin.get("/api/v1/admin/metadata/match/no-such-job").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
