//! Integration tests for the AO3 hub against a loopback mock AO3 server:
//! encrypted session handoff/status/logout, cookie headers on AO3 requests,
//! remote search → import into `read_works`/`read_chapters`/`chapter_cache` →
//! detail, dedupe on re-import, cached fallback when AO3 is unreachable and
//! strict-client blocking when private endpoints are not enabled.
//!
//! Translation pipeline tests live in `tests/read_translation.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_ao3_support;
mod read_support;

use axum::http::StatusCode;
use common::TestApp;
use read_ao3_support::*;
use serde_json::json;
use vundabar_types::{
    Ao3AutocompleteResponse, Ao3ImportResponse, Ao3KnownTagsResponse, Ao3SearchResponse,
    Ao3SessionStatus, Ao3TagSearchResponse, Ao3TagWorksResponse, Ao3WorkDetail, ReadChapterContent,
    ReadWorkDetail,
};

#[tokio::test]
async fn ao3_session_handoff_encrypts_cookies_and_uses_them_for_requests() {
    use std::os::unix::fs::PermissionsExt;
    let (app, bob, carol) = ao3_app().await;
    let mock = spawn_ao3_mock().await;
    configure_ao3(&app, &mock.base_url, true).await;

    // Fresh status.
    let r = bob.get("/api/v1/read/ao3/session").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let status: Ao3SessionStatus = r.json();
    assert!(status.configured);
    assert!(!status.authenticated);
    assert_eq!(status.username, None);
    assert_eq!(status.updated_at, None);

    // Handoff requires CSRF; invalid payloads are typed validation errors.
    let handoff = "/api/v1/read/ao3/session/handoff";
    let r = bob
        .without_csrf()
        .post(
            handoff,
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": "x"}]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = bob.post(handoff, Some(json!({"cookies": []}))).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = bob
        .post(
            handoff,
            Some(json!({"cookies": [{"name": "bad\r\nname", "value": "x"}]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Handoff stores the cookies encrypted (empty names skipped).
    let cookie_value = "cookie-value-123";
    let r = bob
        .post(
            handoff,
            Some(json!({"cookies": [
                {"name": "_otwarchive_session", "value": cookie_value},
                {"name": "", "value": "skip-me"},
                {"name": "user_credentials", "value": "cred-abc"}
            ]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(
        !r.text().contains(cookie_value),
        "cookie value leaked in response"
    );
    let status: Ao3SessionStatus = r.json();
    assert!(status.authenticated);
    assert_eq!(status.username, None);
    assert!(status.updated_at.is_some());

    // DB holds ciphertext + nonce only; plaintext never appears in the row.
    let (ciphertext, nonce): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT ciphertext, nonce FROM ao3_sessions LIMIT 1")
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    assert!(!ciphertext.is_empty());
    assert_eq!(nonce.len(), 12);
    assert!(
        !ciphertext
            .windows(cookie_value.len())
            .any(|window| window == cookie_value.as_bytes()),
        "plaintext cookie value must not be stored"
    );
    // Key material lives in data_dir/ao3.key with mode 0600.
    let key_path = app.state.config.data_dir.join("ao3.key");
    assert!(key_path.exists(), "key file must be created");
    let mode = std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "key file mode must be 0600, got {mode:o}");
    assert_eq!(std::fs::read(&key_path).unwrap().len(), 32);

    // Account scoping: carol has no session.
    let r = carol.get("/api/v1/read/ao3/session").await;
    let carol_status: Ao3SessionStatus = r.json();
    assert!(!carol_status.authenticated);
    let r = bob.get("/api/v1/read/ao3/session").await;
    let status: Ao3SessionStatus = r.json();
    assert!(status.authenticated);

    // Search sends the decrypted Cookie header to AO3.
    let r = bob.get("/api/v1/read/ao3/search?q=long").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.source, "remote");
    {
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let cookie = requests[0].header("cookie").unwrap_or("");
        assert_eq!(
            cookie,
            "_otwarchive_session=cookie-value-123; user_credentials=cred-abc"
        );
        assert!(
            requests[0].path.starts_with("/works/search?"),
            "path: {}",
            requests[0].path
        );
        assert!(requests[0].path.contains("work_search[query]=long"));
    }

    // Logout clears the row (requires CSRF); subsequent requests are anonymous.
    let r = bob.without_csrf().delete("/api/v1/read/ao3/session").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = bob.delete("/api/v1/read/ao3/session").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let status: Ao3SessionStatus = r.json();
    assert!(!status.authenticated);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ao3_sessions")
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(count, 0);
    let r = bob.get("/api/v1/read/ao3/search?q=long").await;
    assert_eq!(r.status, StatusCode::OK);
    {
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[1].header("cookie"),
            None,
            "logout must drop the session cookie"
        );
    }
    // Key material is kept after logout so other encrypted secrets survive.
    assert!(key_path.exists());

    // Disabled AO3: search/work/import/handoff are typed 503; status says not configured.
    configure_ao3(&app, &mock.base_url, false).await;
    let r = bob.get("/api/v1/read/ao3/search").await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.error_code().as_deref(), Some("service_unavailable"));
    let r = bob.get("/api/v1/read/ao3/works/100").await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    let r = bob
        .post(
            handoff,
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": "x"}]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    let r = bob.get("/api/v1/read/ao3/session").await;
    let status: Ao3SessionStatus = r.json();
    assert!(!status.configured);
}

// ---------------------------------------------------------------------------
// AO3 search / import / detail
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ao3_import_persists_work_chapters_and_cached_metadata() {
    let (app, bob, carol) = ao3_app().await;
    let mock = spawn_ao3_mock().await;
    configure_ao3(&app, &mock.base_url, true).await;

    // Remote search before import: no local ids yet.
    let r = bob.get("/api/v1/read/ao3/search?q=long").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.source, "remote");
    assert_eq!(search.results.len(), 2);
    let first = &search.results[0];
    assert_eq!(first.ao3_id, "100");
    assert_eq!(first.title, "The Long Way Home");
    assert_eq!(first.authors, vec!["alice"]);
    assert_eq!(first.fandoms, vec!["Original Work"]);
    assert_eq!(first.tags, vec!["Fluff", "Angst"]);
    assert_eq!(first.rating.as_deref(), Some("Teen And Up Audiences"));
    assert_eq!(first.warnings, vec!["No Archive Warnings Apply"]);
    assert_eq!(first.category.as_deref(), Some("M/M"));
    assert_eq!(first.words, 500);
    assert_eq!(first.chapters, 2);
    assert_eq!(first.kudos, 42);
    assert_eq!(first.updated_at.as_deref(), Some("2024-05-01"));
    assert_eq!(first.local_work_id, None);
    assert_eq!(search.results[1].ao3_id, "200");
    assert_eq!(search.results[1].local_work_id, None);

    // Import 100 (work + 2 chapters) — requires CSRF.
    let import_url = "/api/v1/read/ao3/works/100/import";
    let r = bob.without_csrf().post(import_url, Some(json!({}))).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = bob.post(import_url, Some(json!({}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let imported: Ao3ImportResponse = r.json();
    assert!(imported.local_work_id > 0);
    assert_eq!(imported.title, "The Long Way Home");
    assert_eq!(imported.chapter_count, 2);
    let local_work_id = imported.local_work_id;

    // library.db: read_works row metadata + read_chapters listing.
    let row: (Option<i64>, String, String, String, String, String, Option<String>, i64, i64) =
        sqlx::query_as(
            "SELECT library_id, kind, format, source, title, author, external_id, chapter_count, word_count FROM read_works WHERE id = ?1",
        )
        .bind(local_work_id)
        .fetch_one(app.state.db.library())
        .await
        .unwrap();
    assert_eq!(row.0, None, "AO3 works have library_id NULL");
    assert_eq!(row.1, "ao3");
    assert_eq!(row.2, "ao3");
    assert_eq!(row.3, "ao3");
    assert_eq!(row.4, "The Long Way Home");
    assert_eq!(row.5, "alice");
    assert_eq!(row.6.as_deref(), Some("100"));
    assert_eq!(row.7, 2);
    assert_eq!(row.8, 500);
    let chapters: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT chapter_idx, title, word_count FROM read_chapters WHERE work_id = ?1 ORDER BY chapter_idx",
    )
    .bind(local_work_id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].0, 0);
    assert_eq!(chapters[0].1, "The Beginning");
    assert_eq!(chapters[1].0, 1);
    assert_eq!(chapters[1].1, "The Return");
    assert!(chapters[0].2 > 0 && chapters[1].2 > 0);

    // media.db: sanitized chapter_cache rows with SHA-256 of the stored HTML.
    let cached: Vec<(i64, String, String, String, i64)> = sqlx::query_as(
        "SELECT chapter_idx, title, content_html, content_hash, word_count FROM chapter_cache WHERE work_id = ?1 ORDER BY chapter_idx",
    )
    .bind(local_work_id)
    .fetch_all(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(cached.len(), 2);
    assert_eq!(cached[0].1, "The Beginning");
    assert!(
        cached[0].2.contains("<p>First chapter text.</p>"),
        "html: {}",
        cached[0].2
    );
    assert!(cached[0].2.contains("Second paragraph."));
    assert!(
        !cached[0].2.contains("<script"),
        "script tag survived: {}",
        cached[0].2
    );
    assert!(
        !cached[0].2.contains("alert('xss')"),
        "script body survived"
    );
    assert!(!cached[0].2.contains("onclick"), "event handler survived");
    assert_eq!(
        cached[0].3,
        vundabar_server::read::catalog_queries::sha256_hex(cached[0].2.as_bytes()),
        "content_hash must be sha256 of content_html"
    );
    assert!(cached[0].4 > 0);
    assert_eq!(cached[1].1, "The Return");
    assert!(cached[1].2.contains("<p>Second chapter text.</p>"));
    // Tags/authors were synced into read_work_tags/read_authors.
    let tag_names: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id WHERE wt.work_id = ?1 ORDER BY t.name",
    )
    .bind(local_work_id)
    .fetch_all(app.state.db.library())
    .await
    .unwrap();
    for expected in ["Fluff", "Original Work", "Teen And Up Audiences", "M/M"] {
        assert!(
            tag_names.iter().any(|tag| tag == expected),
            "missing tag {expected}: {tag_names:?}"
        );
    }

    // The shared reader endpoint (read-formats) serves the imported chapter
    // from media.db:chapter_cache for the AO3 work.
    let r = bob
        .get(&format!("/api/v1/read/works/{local_work_id}/chapters/0"))
        .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "reader chapter failed: {}",
        r.text()
    );
    let content: ReadChapterContent = r.json();
    assert_eq!(content.work_id, local_work_id);
    assert_eq!(content.index, 0);
    assert_eq!(content.title, "The Beginning");
    assert!(
        content.html.contains("First chapter text."),
        "reader html: {}",
        content.html
    );
    assert!(!content.translated);
    assert_eq!(content.total_chapters, 2);

    // Catalog detail for the imported AO3 work: global read access, tags, no neighbors.
    let r = carol
        .get(&format!("/api/v1/read/works/{local_work_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let detail: ReadWorkDetail = r.json();
    assert_eq!(detail.work.title, "The Long Way Home");
    assert_eq!(detail.work.library_id, 0);
    assert_eq!(
        detail.work.tags,
        vec![
            "Angst",
            "Fluff",
            "M/M",
            "No Archive Warnings Apply",
            "Original Work",
            "Teen And Up Audiences"
        ]
    );
    assert_eq!(detail.metadata_source.as_deref(), Some("ao3"));
    assert_eq!(detail.neighbors.index, 0);
    assert_eq!(detail.neighbors.total, 1);
    assert_eq!(detail.chapters.len(), 2);

    // Search after import fills local_work_id for the imported work only.
    let r = bob.get("/api/v1/read/ao3/search?q=long&limit=10").await;
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.results[0].local_work_id, Some(local_work_id));
    assert_eq!(search.results[1].local_work_id, None);

    // Remote detail with chapter titles + local id.
    let r = bob.get("/api/v1/read/ao3/works/100").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let detail: Ao3WorkDetail = r.json();
    assert_eq!(detail.work.ao3_id, "100");
    assert_eq!(detail.work.title, "The Long Way Home");
    assert_eq!(detail.chapter_titles, vec!["The Beginning", "The Return"]);
    assert_eq!(detail.local_work_id, Some(local_work_id));

    // Re-import dedupes by external_id and replaces rows (same local id).
    let r = bob.post(import_url, Some(json!({}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let again: Ao3ImportResponse = r.json();
    assert_eq!(again.local_work_id, local_work_id);
    assert_eq!(again.chapter_count, 2);
    let work_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM read_works WHERE source = 'ao3' AND external_id = '100'",
    )
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(work_count, 1, "re-import must update the existing row");
    let chapter_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM read_chapters WHERE work_id = ?1")
            .bind(local_work_id)
            .fetch_one(app.state.db.library())
            .await
            .unwrap();
    assert_eq!(chapter_count, 2);
    let cache_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_cache WHERE work_id = ?1")
            .bind(local_work_id)
            .fetch_one(app.state.db.media())
            .await
            .unwrap();
    assert_eq!(cache_count, 2);

    // Single-chapter work: content comes from the work page itself.
    let r = bob.post("/api/v1/read/ao3/works/200/import", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let single: Ao3ImportResponse = r.json();
    assert_eq!(single.title, "Cached Only");
    assert_eq!(single.chapter_count, 1);
    let single_cache: (String, String) = sqlx::query_as(
        "SELECT title, content_html FROM chapter_cache WHERE work_id = ?1 AND chapter_idx = 0",
    )
    .bind(single.local_work_id)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(single_cache.0, "Cached Only");
    assert!(single_cache.1.contains("Single chapter body."));
    let r = bob.get("/api/v1/read/ao3/works/200").await;
    let detail: Ao3WorkDetail = r.json();
    assert_eq!(detail.chapter_titles, vec!["Cached Only"]);
    assert_eq!(detail.local_work_id, Some(single.local_work_id));

    // Upstream failures are typed: 404 work -> 502 upstream_error, bad id -> 400.
    let r = bob.get("/api/v1/read/ao3/works/404").await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    assert_eq!(r.error_code().as_deref(), Some("upstream_error"));
    let r = bob.post("/api/v1/read/ao3/works/404/import", None).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    assert_eq!(r.error_code().as_deref(), Some("upstream_error"));
    let r = bob.get("/api/v1/read/ao3/works/not-a-number").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = app.client().get("/api/v1/read/ao3/search").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ao3_falls_back_to_cache_when_unreachable_and_blocks_loopback_without_flag() {
    let (app, bob, _carol) = ao3_app().await;
    let mock = spawn_ao3_mock().await;
    configure_ao3(&app, &mock.base_url, true).await;

    // Import both works while the mock is up.
    let r = bob.post("/api/v1/read/ao3/works/100/import", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let first: Ao3ImportResponse = r.json();
    let r = bob.post("/api/v1/read/ao3/works/200/import", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let second: Ao3ImportResponse = r.json();

    // Point AO3 at a dead loopback port: searches/detail fall back to cache.
    let dead = dead_base_url().await;
    configure_ao3(&app, &dead, true).await;

    let r = bob.get("/api/v1/read/ao3/search?q=long").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.source, "cache");
    assert!(search.warning.as_deref().unwrap_or("").contains("cached"));
    assert_eq!(search.results.len(), 1, "only cached works matching q=long");
    assert_eq!(search.results[0].ao3_id, "100");
    assert_eq!(search.results[0].local_work_id, Some(first.local_work_id));
    assert_eq!(search.total, Some(1));

    // Filters apply to the cache too.
    let r = bob.get("/api/v1/read/ao3/search?tag=fluff").await;
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.source, "cache");
    assert_eq!(
        search
            .results
            .iter()
            .map(|w| w.ao3_id.as_str())
            .collect::<Vec<_>>(),
        vec!["100"]
    );
    let r = bob
        .get("/api/v1/read/ao3/search?fandom=original&rating=teen")
        .await;
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.results.len(), 1);
    let r = bob.get("/api/v1/read/ao3/search").await;
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.results.len(), 2, "no query returns all cached works");
    assert!(
        search
            .results
            .iter()
            .any(|w| w.ao3_id == "200" && w.local_work_id == Some(second.local_work_id))
    );

    // Tag-browse fallback keeps the base tag and ANDs the extra include tags.
    let r = bob
        .get("/api/v1/read/ao3/tags/Original%20Work/works?tag=Fluff%2C%20Angst")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let by_tag: Ao3TagWorksResponse = r.json();
    assert_eq!(by_tag.source, "cache");
    assert_eq!(
        by_tag
            .results
            .iter()
            .map(|w| w.ao3_id.as_str())
            .collect::<Vec<_>>(),
        vec!["100"]
    );
    let r = bob
        .get("/api/v1/read/ao3/tags/Original%20Work/works?tag=Found%20Family")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let by_tag: Ao3TagWorksResponse = r.json();
    assert_eq!(by_tag.source, "cache");
    assert!(
        by_tag.results.is_empty(),
        "extra include tag must filter cached works"
    );

    // Work detail falls back to the cached local work + chapter titles.
    let r = bob.get("/api/v1/read/ao3/works/100").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let detail: Ao3WorkDetail = r.json();
    assert_eq!(detail.work.title, "The Long Way Home");
    assert_eq!(detail.work.authors, vec!["alice"]);
    assert_eq!(detail.chapter_titles, vec!["The Beginning", "The Return"]);
    assert_eq!(detail.local_work_id, Some(first.local_work_id));
    // Unknown work with AO3 unreachable and nothing cached -> 502.
    let r = bob.get("/api/v1/read/ao3/works/999").await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    assert_eq!(r.error_code().as_deref(), Some("upstream_error"));
    // Import still requires AO3 -> 502.
    let r = bob.post("/api/v1/read/ao3/works/100/import", None).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);

    // Disabled AO3 returns typed 503 instead of cache.
    configure_ao3(&app, &dead, false).await;
    let r = bob.get("/api/v1/read/ao3/search").await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);

    // Without `allow_private_provider_endpoints`, the loopback mock is blocked
    // by the strict SSRF client: no request reaches the mock and search falls
    // back to (empty) cache with a warning; detail/import are 502.
    let strict_app = TestApp::new().await;
    let _admin = strict_app.setup_admin("admin", "password123").await;
    strict_app
        .insert_account("bob", "memberpass1", "member")
        .await;
    let strict_bob = strict_app.login("bob", "memberpass1").await;
    let live_mock = spawn_ao3_mock().await;
    configure_ao3(&strict_app, &live_mock.base_url, true).await;
    let r = strict_bob.get("/api/v1/read/ao3/search?q=long").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let search: Ao3SearchResponse = r.json();
    assert_eq!(search.source, "cache");
    assert!(search.warning.is_some());
    assert!(search.results.is_empty());
    assert!(
        live_mock.requests.lock().unwrap().is_empty(),
        "strict client must not reach loopback AO3"
    );
    let r = strict_bob
        .post("/api/v1/read/ao3/works/100/import", None)
        .await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    let r = strict_bob.get("/api/v1/read/ao3/works/100").await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    assert!(live_mock.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ao3_live_tag_search_autocomplete_caching_and_clickable_tag_works() {
    let (app, bob, _carol) = ao3_app().await;
    let mock = spawn_ao3_mock().await;
    configure_ao3(&app, &mock.base_url, true).await;

    // 1. First autocomplete misses local cache, calls AO3 /autocomplete/freeform.json,
    //    and harvests the returned tags into media.db:ao3_known_tags.
    let r = bob
        .get("/api/v1/read/ao3/autocomplete?kind=freeform&term=slow")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ac1: Ao3AutocompleteResponse = r.json();
    assert_eq!(ac1.source, "remote");
    assert_eq!(ac1.hits.len(), 2);
    assert_eq!(ac1.hits[0].name, "Slow Burn");
    assert_eq!(mock.requests.lock().unwrap().len(), 1);
    assert!(
        mock.requests.lock().unwrap()[0]
            .path
            .starts_with("/autocomplete/freeform.json?term=slow")
    );

    // 2. Subsequent autocomplete (same term OR prefix) serves directly from
    //    the local known-tags cache with ZERO upstream AO3 requests.
    let r = bob
        .get("/api/v1/read/ao3/autocomplete?kind=freeform&term=slo")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ac2: Ao3AutocompleteResponse = r.json();
    assert_eq!(ac2.source, "cache");
    assert_eq!(ac2.hits.len(), 2);
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        1,
        "cached autocomplete must not re-fetch AO3"
    );

    // 3. Live tag search fetches /tags/search, captures canonical flag + work counts,
    //    and harvests into ao3_known_tags; subsequent non-live query uses cache.
    let r = bob
        .get("/api/v1/read/ao3/tags/search?q=slow&live=true")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ts1: Ao3TagSearchResponse = r.json();
    assert_eq!(ts1.source, "remote");
    assert_eq!(ts1.tags.len(), 3);
    let slow = ts1.tags.iter().find(|t| t.name == "Slow Burn").unwrap();
    assert_eq!(slow.work_count, Some(12_345));
    assert!(slow.canonical);
    let reqs_after_live = mock.requests.lock().unwrap().len();
    assert_eq!(reqs_after_live, 2);

    let r = bob.get("/api/v1/read/ao3/tags/search?q=slow").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let ts2: Ao3TagSearchResponse = r.json();
    assert_eq!(ts2.source, "cache");
    assert!(
        ts2.tags
            .iter()
            .any(|t| t.name == "Slow Burn" && t.work_count == Some(12_345))
    );
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        reqs_after_live,
        "repeat tag search must hit local cache"
    );

    // 4. Clickable tag works (`Alice/Bob` -> AO3 `/tags/Alice*s*Bob/works`):
    //    first call hits AO3 and harvests `Found Family` into known-tags;
    //    second call hits short-TTL cache; `refresh=true` bypasses cache.
    let r = bob
        .get("/api/v1/read/ao3/tags/Alice%2FBob/works?sort=kudos")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let tw1: Ao3TagWorksResponse = r.json();
    assert_eq!(tw1.source, "remote");
    assert_eq!(tw1.canonical_tag.as_deref(), Some("Alice/Bob"));
    assert_eq!(tw1.total, Some(420));
    assert_eq!(tw1.results.len(), 1);
    let last_path = mock.requests.lock().unwrap().last().unwrap().path.clone();
    assert!(
        last_path.starts_with("/tags/Alice*s*Bob/works"),
        "expected AO3 *s*-encoded tag path, got {last_path}"
    );
    let reqs_after_tw1 = mock.requests.lock().unwrap().len();

    let r = bob
        .get("/api/v1/read/ao3/tags/Alice%2FBob/works?sort=kudos")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let tw2: Ao3TagWorksResponse = r.json();
    assert_eq!(tw2.source, "cache");
    assert_eq!(tw2.results.len(), 1);
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        reqs_after_tw1,
        "cached tag works must not re-fetch AO3"
    );

    let r = bob
        .get("/api/v1/read/ao3/tags/Alice%2FBob/works?sort=kudos&refresh=true")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let tw3: Ao3TagWorksResponse = r.json();
    assert_eq!(tw3.source, "remote");
    assert_eq!(mock.requests.lock().unwrap().len(), reqs_after_tw1 + 1);

    // 4b. Proxy/slash-safe query-parameter endpoint (`/tags/works?name=...`)
    //     handles `/`, `&`, `.`, `?`, `#`, and spaces without path decoding issues.
    let r = bob
        .get("/api/v1/read/ao3/tags/works?name=Alice%2FBob&sort=kudos")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let tw_q_cached: Ao3TagWorksResponse = r.json();
    assert_eq!(tw_q_cached.tag, "Alice/Bob");
    assert_eq!(tw_q_cached.source, "cache");
    assert_eq!(mock.requests.lock().unwrap().len(), reqs_after_tw1 + 1);

    let r = bob
        .get("/api/v1/read/ao3/tags/works?name=Dr.%20Who%20%26%20Friends%20%3F%231")
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let tw_q_special: Ao3TagWorksResponse = r.json();
    assert_eq!(tw_q_special.tag, "Dr. Who & Friends ?#1");
    let special_path = mock.requests.lock().unwrap().last().unwrap().path.clone();
    assert_eq!(
        special_path,
        "/tags/Dr*d*%20Who%20*a*%20Friends%20*q**h*1/works"
    );

    // 5. Known tags browser returns harvested tags (including `Found Family` from
    //    tag_works) with per-kind counts and ZERO upstream calls.
    let before_known = mock.requests.lock().unwrap().len();
    let r = bob.get("/api/v1/read/ao3/known-tags?q=found").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let known: Ao3KnownTagsResponse = r.json();
    assert!(known.tags.iter().any(|t| t.name == "Found Family"));
    assert!(!known.counts.is_empty());
    assert_eq!(mock.requests.lock().unwrap().len(), before_known);
}
