//! Integration tests for the translation pipeline against loopback
//! OpenAI-compatible mock servers: write-only API-key preferences, background
//! jobs (SSE/JobRegistry snapshots), cache hit/miss, audit rows, all-chapters
//! jobs, cancel/retry (same DTO id, cancellation flag cleared), provider
//! failure handling, ACL isolation and strict-client blocking of loopback
//! endpoints without the operator flag.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_ao3_support;
mod read_support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::http::StatusCode;
use common::TestApp;
use read_ao3_support::*;
use read_support::{login_bob, seed};
use serde_json::json;
use vundabar_types::{
    ReadChapterContent, TranslationAuditDto, TranslationJobDto, TranslationJobStatus,
    TranslationPrefsDto,
};

#[tokio::test]
async fn translation_prefs_jobs_cache_hit_miss_and_audit() {
    let (app, s, bob, carol) = translation_app().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let mock = spawn_mock(openai_handler(Arc::clone(&calls), 0)).await;

    seed_chapter_cache(&app, s.w2, 0, "Chapter One", "<p>Chapter one text.</p>").await;
    seed_chapter_cache(&app, s.w2, 1, "Chapter Two", "<p>Chapter two text.</p>").await;

    // Defaults from admin settings: LibreTranslate + default endpoint, no key.
    let r = bob.get("/api/v1/read/translations/prefs").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let prefs: TranslationPrefsDto = r.json();
    assert_eq!(
        prefs.provider,
        vundabar_types::TranslationProvider::LibreTranslate
    );
    assert_eq!(prefs.endpoint, "http://127.0.0.1:5000");
    assert_eq!(prefs.target_language, "en");
    assert!(!prefs.api_key_configured);

    // PUT prefs: write-only key is never echoed; CSRF required; bad input 422.
    let prefs_url = "/api/v1/read/translations/prefs";
    let r = bob
        .without_csrf()
        .put(prefs_url, Some(json!({"provider": "openai"})))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = bob
        .put(
            prefs_url,
            Some(json!({"provider": "openai", "endpoint": "ftp://nope"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = bob
        .put(
            prefs_url,
            Some(json!({"provider": "openai", "target_language": ""})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = bob
        .put(
            prefs_url,
            Some(json!({
                "provider": "openai",
                "endpoint": format!("{}/", mock.base_url),
                "model": "test-model",
                "source_language": "en",
                "target_language": "de",
                "api_key": "sk-test-secret-123"
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(
        !r.text().contains("sk-test-secret-123"),
        "API key leaked in response"
    );
    let prefs: TranslationPrefsDto = r.json();
    assert_eq!(prefs.provider, vundabar_types::TranslationProvider::Openai);
    assert_eq!(prefs.endpoint, mock.base_url);
    assert_eq!(prefs.target_language, "de");
    assert_eq!(prefs.model, "test-model");
    assert!(prefs.api_key_configured);
    // DB stores ciphertext, never the plaintext key.
    let (ciphertext, nonce): (Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(s.bob_id)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert!(!ciphertext.is_empty());
    assert_eq!(nonce.len(), 12);
    assert!(
        !ciphertext
            .windows(17)
            .any(|window| window == b"sk-test-secret-123"),
        "API key plaintext must not be stored"
    );
    // GET returns api_key_configured without the key.
    let r = bob.get(prefs_url).await;
    assert!(!r.text().contains("sk-test-secret-123"));
    let prefs: TranslationPrefsDto = r.json();
    assert!(prefs.api_key_configured);

    // Job for chapter 0: cache miss -> provider call -> cache + audit(cached=0).
    let job = create_job(
        &bob,
        json!({"work_id": s.w2, "chapter_idx": 0, "target_language": "de"}),
    )
    .await;
    assert!(job.id.starts_with("translation-"), "job id: {}", job.id);
    assert_eq!(job.work_id, s.w2);
    assert_eq!(job.work_title, "Vol. 2 Ch. 2");
    assert_eq!(job.chapter_idx, Some(0));
    assert_eq!(job.target_language, "de");
    assert_eq!(job.source_language, "en");
    assert_eq!(job.provider, vundabar_types::TranslationProvider::Openai);
    assert_eq!(job.total, 1);
    let job = wait_for_status(&bob, &job.id, TranslationJobStatus::Completed, 5_000).await;
    assert_eq!(job.progress, 1);
    assert_eq!(job.error, None);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // SSE/JobRegistry snapshot shares the DTO id and carries a work-title label.
    let snapshot = app
        .state
        .jobs
        .job(&job.id)
        .expect("job snapshot registered");
    assert_eq!(snapshot.job_id, job.id);
    assert_eq!(snapshot.kind, "translation");
    assert!(snapshot.label.contains("Vol. 2 Ch. 2"));
    assert!(snapshot.done);

    // Provider request shape: model, system+user messages, Bearer key.
    {
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/chat/completions");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer sk-test-secret-123")
        );
        let body = request.json();
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["stream"], false);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "system");
        assert!(messages[0]["content"].as_str().unwrap().contains("HTML"));
        assert_eq!(messages[1]["role"], "user");
        assert_eq!(messages[1]["content"], "<p>Chapter one text.</p>");
    }

    // translation_cache row holds translated HTML keyed by source hash.
    let source_hash =
        vundabar_server::read::catalog_queries::sha256_hex(b"<p>Chapter one text.</p>");
    let (provider, content_html, content_hash): (String, String, String) = sqlx::query_as(
        "SELECT provider, content_html, content_hash FROM translation_cache WHERE work_id = ?1 AND chapter_idx = 0 AND target_language = 'de'",
    )
    .bind(s.w2)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(provider, "openai");
    assert_eq!(content_hash, source_hash);
    assert!(
        content_html.contains("[translated]"),
        "cached html: {content_html}"
    );
    assert!(content_html.contains("<p>Chapter one text.</p>"));

    // The shared reader endpoint serves the cached translation via `?lang=de`.
    let r = bob
        .get(&format!("/api/v1/read/works/{}/chapters/0?lang=de", s.w2))
        .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "translated chapter failed: {}",
        r.text()
    );
    let content: ReadChapterContent = r.json();
    assert!(content.translated, "expected translated chapter");
    assert_eq!(content.translated_lang.as_deref(), Some("de"));
    assert!(
        content.html.contains("[translated]"),
        "translated reader html: {}",
        content.html
    );
    assert!(content.original_html.is_none());
    assert_eq!(content.title, "Chapter One");

    // Audit: one non-cached provider call.
    let r = bob.get("/api/v1/read/translations/audit").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let audit: Vec<TranslationAuditDto> = r.json();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].work_id, Some(s.w2));
    assert_eq!(audit[0].chapter_idx, Some(0));
    assert_eq!(audit[0].provider, "openai");
    assert_eq!(audit[0].target_language, "de");
    assert!(!audit[0].cached);
    assert_eq!(audit[0].status, "ok");
    assert!(audit[0].chars > 0);

    // Second job for the same chapter: cache hit, provider call count unchanged.
    let job = create_job(
        &bob,
        json!({"work_id": s.w2, "chapter_idx": 0, "target_language": "de"}),
    )
    .await;
    let job = wait_for_status(&bob, &job.id, TranslationJobStatus::Completed, 3_000).await;
    assert_eq!(job.progress, 1);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "cache hit must not call the provider"
    );
    let r = bob.get("/api/v1/read/translations/audit").await;
    let audit: Vec<TranslationAuditDto> = r.json();
    assert_eq!(audit.len(), 2);
    assert!(audit[0].cached, "newest audit row is a cache hit");
    assert!(!audit[1].cached);

    // All-chapters job: chapter 0 hits cache, chapter 1 misses -> 2 audit rows.
    let job = create_job(&bob, json!({"work_id": s.w2})).await;
    assert_eq!(job.chapter_idx, None);
    assert_eq!(job.total, 2);
    let job = wait_for_status(&bob, &job.id, TranslationJobStatus::Completed, 5_000).await;
    assert_eq!(job.progress, 2);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "only chapter 1 calls the provider"
    );
    let cached_ch1: (String, String) = sqlx::query_as(
        "SELECT content_html, content_hash FROM translation_cache WHERE work_id = ?1 AND chapter_idx = 1 AND target_language = 'de'",
    )
    .bind(s.w2)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert!(cached_ch1.0.contains("[translated]"));
    assert!(cached_ch1.0.contains("<p>Chapter two text.</p>"));
    assert_eq!(
        cached_ch1.1,
        vundabar_server::read::catalog_queries::sha256_hex(b"<p>Chapter two text.</p>")
    );
    let r = bob.get("/api/v1/read/translations/audit").await;
    let audit: Vec<TranslationAuditDto> = r.json();
    assert_eq!(audit.len(), 4);
    assert_eq!(audit.iter().filter(|row| row.cached).count(), 2);
    assert_eq!(audit.iter().filter(|row| !row.cached).count(), 2);

    // Job listing is account-scoped; Carol sees nothing and gets 404 for bob's job.
    let r = bob.get("/api/v1/read/translations/jobs").await;
    assert_eq!(r.status, StatusCode::OK);
    let jobs: Vec<TranslationJobDto> = r.json();
    assert_eq!(jobs.len(), 3);
    let r = carol.get("/api/v1/read/translations/jobs").await;
    assert_eq!(r.status, StatusCode::OK);
    let carol_jobs: Vec<TranslationJobDto> = r.json();
    assert!(carol_jobs.is_empty());
    let r = carol
        .get(&format!("/api/v1/read/translations/jobs/{}", job.id))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = carol
        .post(
            &format!("/api/v1/read/translations/jobs/{}/cancel", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = carol
        .post(
            &format!("/api/v1/read/translations/jobs/{}/retry", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = carol.get("/api/v1/read/translations/audit").await;
    let carol_audit: Vec<TranslationAuditDto> = r.json();
    assert!(carol_audit.is_empty());
    // Carol cannot translate a work outside her ACL; validation errors on tax.
    let r = carol
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": s.w2})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": s.w3})),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "work without chapters: {}",
        r.text()
    );
    let r = bob
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": s.w2, "chapter_idx": 9})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = bob
        .without_csrf()
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({"work_id": s.w2})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = app.client().get("/api/v1/read/translations/prefs").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // Clearing the API key is reflected by api_key_configured=false.
    let r = bob
        .put(prefs_url, Some(json!({"clear_api_key": true})))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let prefs: TranslationPrefsDto = r.json();
    assert!(!prefs.api_key_configured);
    assert_eq!(
        prefs.endpoint, mock.base_url,
        "omitted fields keep their value"
    );
}

// ---------------------------------------------------------------------------
// Translation: cancel, retry, failure, strict endpoint policy
// ---------------------------------------------------------------------------

#[tokio::test]
async fn translation_cancel_retry_and_failure_paths() {
    let (app, s, bob, _carol) = translation_app().await;
    seed_chapter_cache(&app, s.w2, 0, "Chapter One", "<p>Chapter one text.</p>").await;
    seed_chapter_cache(&app, s.w2, 1, "Chapter Two", "<p>Chapter two text.</p>").await;

    // Slow provider (400 ms per call) so cancellation happens mid-flight.
    let slow_calls = Arc::new(AtomicUsize::new(0));
    let slow = spawn_mock(openai_handler(Arc::clone(&slow_calls), 400)).await;
    put_openai_prefs(&bob, &slow.base_url, "de").await;

    let job = create_job(&bob, json!({"work_id": s.w2, "chapter_idx": 0})).await;
    tokio::time::sleep(Duration::from_millis(90)).await;
    let r = bob
        .without_csrf()
        .post(
            &format!("/api/v1/read/translations/jobs/{}/cancel", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = bob
        .post(
            &format!("/api/v1/read/translations/jobs/{}/cancel", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let cancelled: TranslationJobDto = r.json();
    assert_eq!(cancelled.status, TranslationJobStatus::Cancelled);
    let final_job = wait_for_status(&bob, &job.id, TranslationJobStatus::Cancelled, 3_000).await;
    assert_eq!(final_job.status, TranslationJobStatus::Cancelled);
    assert_eq!(final_job.error, None);
    assert!(
        app.state.jobs.is_cancelled(&job.id),
        "cancellation flag remains set"
    );
    let snapshot = app.state.jobs.job(&job.id).expect("cancelled snapshot");
    assert!(snapshot.done);
    // No cache row written for the cancelled run.
    let cache_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_cache WHERE work_id = ?1 AND chapter_idx = 0 AND target_language = 'de'",
    )
    .bind(s.w2)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(
        cache_rows, 0,
        "cancelled run must not persist a translation"
    );
    // Cancelling an already cancelled job is idempotent.
    let r = bob
        .post(
            &format!("/api/v1/read/translations/jobs/{}/cancel", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let again: TranslationJobDto = r.json();
    assert_eq!(again.status, TranslationJobStatus::Cancelled);

    // Retry the cancelled job (same id): cancellation flag is cleared and the
    // worker completes the translation against the slow provider.
    let r = bob
        .without_csrf()
        .post(
            &format!("/api/v1/read/translations/jobs/{}/retry", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = bob
        .post(
            &format!("/api/v1/read/translations/jobs/{}/retry", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let retried: TranslationJobDto = r.json();
    assert_eq!(retried.id, job.id, "retry keeps the same DTO/SSE id");
    assert!(matches!(
        retried.status,
        TranslationJobStatus::Queued
            | TranslationJobStatus::Running
            | TranslationJobStatus::Completed
    ));
    assert!(
        !app.state.jobs.is_cancelled(&job.id),
        "retry must clear the cancellation flag"
    );
    let done = wait_for_status(&bob, &job.id, TranslationJobStatus::Completed, 5_000).await;
    assert_eq!(done.progress, 1);
    assert_eq!(done.error, None);
    let cache_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_cache WHERE work_id = ?1 AND chapter_idx = 0 AND target_language = 'de'",
    )
    .bind(s.w2)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(cache_rows, 1, "retried job must persist the translation");
    let slow_count = slow_calls.load(Ordering::SeqCst);
    assert!(
        slow_count >= 2,
        "cancelled attempt + retry both hit the provider, got {slow_count}"
    );
    // Completed job cannot be cancelled or retried.
    let r = bob
        .post(
            &format!("/api/v1/read/translations/jobs/{}/cancel", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code().as_deref(), Some("conflict"));
    let r = bob
        .post(
            &format!("/api/v1/read/translations/jobs/{}/retry", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);

    // Failing provider: retries then fails with a safe error and an error audit row.
    let failing = spawn_mock(|request| {
        if request.path == "/chat/completions" {
            MockResponse::status(500)
        } else {
            MockResponse::status(404)
        }
    })
    .await;
    put_openai_prefs(&bob, &failing.base_url, "fr").await;
    let job = create_job(
        &bob,
        json!({"work_id": s.w2, "chapter_idx": 1, "target_language": "fr"}),
    )
    .await;
    let failed = wait_for_status(&bob, &job.id, TranslationJobStatus::Failed, 8_000).await;
    assert_eq!(failed.status, TranslationJobStatus::Failed);
    let error = failed.error.clone().unwrap_or_default();
    assert!(
        error.contains("HTTP 500") && !error.contains("sk-test-secret"),
        "safe failure message expected, got: {error}"
    );
    assert_eq!(failed.progress, 0);
    let failed_audit: Vec<TranslationAuditDto> = {
        let r = bob.get("/api/v1/read/translations/audit").await;
        r.json()
    };
    let error_row = failed_audit
        .iter()
        .find(|row| row.status == "error")
        .expect("error audit row");
    assert_eq!(error_row.target_language, "fr");
    assert_eq!(error_row.chapter_idx, Some(1));
    assert!(!error_row.cached);
    let failing_requests = failing.requests.lock().unwrap().len();
    assert_eq!(failing_requests, 3, "initial attempt + 2 retries");
    // No cache row for the failed chapter.
    let cache_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_cache WHERE work_id = ?1 AND chapter_idx = 1 AND target_language = 'fr'",
    )
    .bind(s.w2)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(cache_rows, 0);

    // Retry the failed job against the working provider again -> completed.
    put_openai_prefs(&bob, &slow.base_url, "fr").await;
    let r = bob
        .post(
            &format!("/api/v1/read/translations/jobs/{}/retry", job.id),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let done = wait_for_status(&bob, &job.id, TranslationJobStatus::Completed, 5_000).await;
    assert_eq!(done.progress, 1);
    assert_eq!(done.error, None);
    let cache_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_cache WHERE work_id = ?1 AND chapter_idx = 1 AND target_language = 'fr'",
    )
    .bind(s.w2)
    .fetch_one(app.state.db.library())
    .await
    .unwrap();
    assert_eq!(cache_rows, 1);

    // Missing job ids.
    let r = bob
        .get("/api/v1/read/translations/jobs/translation-missing")
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = bob
        .post(
            "/api/v1/read/translations/jobs/translation-missing/cancel",
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn translation_blocks_loopback_endpoint_without_operator_flag() {
    // Default TestApp: allow_private_provider_endpoints = false.
    let app = TestApp::new().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let s = seed(&app).await;
    let bob = login_bob(&app).await;
    seed_chapter_cache(&app, s.w2, 0, "Chapter One", "<p>Chapter one text.</p>").await;

    let calls = Arc::new(AtomicUsize::new(0));
    let mock = spawn_mock(openai_handler(Arc::clone(&calls), 0)).await;
    let r = bob
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "endpoint": mock.base_url,
                "target_language": "de"
            })),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "prefs may be saved; the engine enforces policy"
    );

    let job = create_job(&bob, json!({"work_id": s.w2, "chapter_idx": 0})).await;
    let failed = wait_for_status(&bob, &job.id, TranslationJobStatus::Failed, 5_000).await;
    let error = failed.error.clone().unwrap_or_default();
    assert!(
        error.contains("not allowed by server policy"),
        "expected SSRF policy failure, got: {error}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "strict engine must not reach loopback"
    );
    assert!(mock.requests.lock().unwrap().is_empty());
    let audit: Vec<TranslationAuditDto> = {
        let r = bob.get("/api/v1/read/translations/audit").await;
        r.json()
    };
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].status, "error");
    assert!(!audit[0].cached);
}
