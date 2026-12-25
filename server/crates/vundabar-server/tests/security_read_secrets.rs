//! W5-C1 security & privacy regression suite — AO3 + translation secrets at
//! rest and in errors.
//!
//! * AO3 browser-cookie handoff: valid cookies are stored as AES-256-GCM
//!   ciphertext + nonce (never plaintext in `ao3_sessions`), the key file is
//!   `<data_dir>/ao3.key` with mode `0600`, and no cookie value is echoed by
//!   the handoff/status responses, error envelopes, activity log or admin
//!   activity feed. Logout removes the row.
//! * Translation API key: write-only (`api_key_configured` flag only), stored
//!   as ciphertext, never echoed by prefs/jobs/audit/activity responses or by
//!   validation errors. A translation job against a loopback endpoint under the
//!   strict default configuration fails closed with a safe error string (no
//!   API key, no provider body, no endpoint internals); clearing the key wipes
//!   the ciphertext.
//!
//! Route-level AO3/translation SSRF allowlist + redirect tests live in
//! `security_ssrf.rs`; core secret-free log tests in `security_secrets.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use axum::http::StatusCode;
use security_support::common::TestApp;
use security_support::*;
use serde_json::{Value, json};

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn assert_key_file_locked_down(app: &TestApp) {
    let key_path = app.state.config.data_dir.join("ao3.key");
    assert!(
        key_path.is_file(),
        "AO3/translation key material must be created under data_dir: {}",
        key_path.display()
    );
    let metadata = std::fs::metadata(&key_path).expect("stat ao3.key");
    let mode = metadata.permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "ao3.key must be mode 0600, got {mode:o}");
    assert_eq!(metadata.len(), 32, "ao3.key must hold a 256-bit key");
}

fn assert_ciphertext_hides(ciphertext: &[u8], secret: &str, label: &str) {
    assert!(
        !ciphertext.is_empty(),
        "{label}: ciphertext must not be empty"
    );
    assert!(
        !contains_bytes(ciphertext, secret.as_bytes()),
        "{label}: plaintext secret appears verbatim in ciphertext bytes"
    );
    let lossy = String::from_utf8_lossy(ciphertext);
    assert!(
        !lossy.contains(secret),
        "{label}: plaintext secret appears in lossy ciphertext view"
    );
    let hex = hex_encode(ciphertext);
    assert!(
        !hex.contains(&hex_encode(secret.as_bytes())),
        "{label}: hex-encoded plaintext secret appears in ciphertext hex"
    );
}

/// Wait for a translation job to reach a terminal status.
async fn wait_for_translation_job(
    client: &security_support::common::TestClient,
    job_id: &str,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let response = client
            .get(&format!("/api/v1/read/translations/jobs/{job_id}"))
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "job poll: {} {}",
            response.status,
            response.text()
        );
        let job: Value = response.json();
        let status = job["status"].as_str().unwrap_or_default();
        if matches!(status, "completed" | "failed" | "cancelled") {
            return job;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "translation job {job_id} did not finish in time (status {status})"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// Insert a read work with one cached chapter so a translation job can run.
async fn seed_translatable_work(app: &TestApp) -> i64 {
    let lib = app
        .insert_library("Secrets Read", "read", "novels", &read_novels_root())
        .await;
    let work = insert_read_work(app, lib, "Translatable Work").await;
    let now = vundabar_server::db::now_ms();
    let html = "<p>The quick brown fox jumps over the lazy dog.</p>";
    sqlx::query(
        "INSERT INTO read_chapters (work_id, chapter_idx, title, word_count) VALUES (?1, 0, 'Chapter One', 9)",
    )
    .bind(work)
    .execute(app.state.db.library())
    .await
    .expect("insert read_chapters row");
    sqlx::query(
        "INSERT INTO chapter_cache (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at)
         VALUES (?1, 0, 'Chapter One', ?2, 'hash-1', 9, ?3, ?3)",
    )
    .bind(work)
    .bind(html)
    .bind(now)
    .execute(app.state.db.media())
    .await
    .expect("insert chapter_cache row");
    work
}

#[tokio::test]
async fn ao3_cookies_are_encrypted_at_rest_and_never_leaked() {
    const COOKIE_A: &str = "ao3-session-COOKIE-SECRET-4f8a2c9e";
    const COOKIE_B: &str = "ao3-cred-COOKIE-SECRET-91b3d7";
    const BAD_VALUE_SECRET: &str = "ao3-bad-cookie-value-SECRET-77aa";

    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let mut error_bodies: Vec<(String, String)> = Vec::new();

    // --- Invalid handoffs are rejected without echoing cookie values or storing a row. ---
    let bad_name = bob
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(json!({"cookies": [{"name": "bad;name", "value": BAD_VALUE_SECRET}]})),
        )
        .await;
    assert_error_envelope(
        &bad_name,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        "AO3 handoff with cookie-header injection name",
    );
    error_bodies.push(("bad cookie name".to_owned(), bad_name.text()));
    let bad_value = bob
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(json!({"cookies": [{"name": "_otwarchive_session", "value": format!("{BAD_VALUE_SECRET}\u{0007}tail")}]})),
        )
        .await;
    assert_error_envelope(
        &bad_value,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        "AO3 handoff with control character in cookie value",
    );
    error_bodies.push(("bad cookie value".to_owned(), bad_value.text()));
    let no_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ao3_sessions WHERE account_id = ?1")
            .bind(bob_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("count ao3 rows");
    assert_eq!(no_rows, 0, "rejected handoffs must not store a session row");

    // --- Valid handoff: encrypted at rest, status only exposes booleans. ---
    let handoff = bob
        .post(
            "/api/v1/read/ao3/session/handoff",
            Some(json!({
                "cookies": [
                    {"name": "_otwarchive_session", "value": COOKIE_A},
                    {"name": "user_credentials", "value": COOKIE_B},
                    {"name": "empty_cookie", "value": ""},
                ]
            })),
        )
        .await;
    assert_eq!(
        handoff.status,
        StatusCode::OK,
        "AO3 handoff: {} {}",
        handoff.status,
        handoff.text()
    );
    assert_api_json_headers(&handoff, "AO3 handoff");
    let status: Value = handoff.json();
    assert_eq!(status["configured"], true);
    assert_eq!(status["authenticated"], true);
    assert!(
        status.get("cookies").is_none() && status.get("cookie").is_none(),
        "handoff response must not expose the cookies: {status}"
    );
    error_bodies.push(("valid handoff".to_owned(), handoff.text()));

    // Ciphertext + nonce in the DB; plaintext never present.
    let (ciphertext, nonce): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT ciphertext, nonce FROM ao3_sessions WHERE account_id = ?1")
            .bind(bob_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("ao3_sessions row");
    assert!(
        nonce.len() >= 12,
        "AES-GCM nonce too short: {}",
        nonce.len()
    );
    assert_ciphertext_hides(&ciphertext, COOKIE_A, "AO3 session cookie");
    assert_ciphertext_hides(&ciphertext, COOKIE_B, "AO3 user_credentials cookie");
    assert_ciphertext_hides(&nonce, COOKIE_A, "AO3 nonce");
    let sql_leak: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ao3_sessions WHERE instr(CAST(ciphertext AS TEXT), ?1) > 0 OR instr(CAST(nonce AS TEXT), ?1) > 0 OR instr(CAST(ciphertext AS TEXT), ?2) > 0",
    )
    .bind(COOKIE_A)
    .bind(COOKIE_B)
    .fetch_one(app.state.db.library())
    .await
    .expect("SQL plaintext scan");
    assert_eq!(
        sql_leak, 0,
        "plaintext cookie values must never be stored in ao3_sessions"
    );

    // Key material: data_dir/ao3.key, mode 0600, 32 bytes, outside library roots.
    assert_key_file_locked_down(&app);

    // --- Status endpoint never returns cookies. ---
    let status_resp = bob.get("/api/v1/read/ao3/session").await;
    assert_eq!(status_resp.status, StatusCode::OK);
    assert_api_json_headers(&status_resp, "AO3 status");
    let status_json: Value = status_resp.json();
    assert_eq!(status_json["authenticated"], true);
    assert_eq!(status_json["configured"], true);
    error_bodies.push(("AO3 status".to_owned(), status_resp.text()));

    // --- Invalid AO3 ids / searches: typed errors, no cookie echo. ---
    let bad_id = bob.get("/api/v1/read/ao3/works/not-a-number").await;
    assert_error_envelope(
        &bad_id,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "AO3 invalid work id",
    );
    error_bodies.push(("AO3 invalid work id".to_owned(), bad_id.text()));
    let bad_import = bob
        .post(
            "/api/v1/read/ao3/works/not-a-number/import",
            Some(json!({})),
        )
        .await;
    assert_error_envelope(
        &bad_import,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "AO3 invalid import id",
    );
    error_bodies.push(("AO3 invalid import id".to_owned(), bad_import.text()));
    let not_configured_handoff = raw_request(
        &app,
        "POST",
        "/api/v1/read/ao3/session/handoff",
        &[
            ("cookie", &bob.cookies),
            ("content-type", "application/json"),
        ],
        Some(r#"{"cookies":[{"name":"_otwarchive_session","value":"csrf-only-SECRET-cookie"}]}"#),
    )
    .await;
    assert_error_envelope(
        &not_configured_handoff,
        StatusCode::UNAUTHORIZED,
        "invalid_csrf",
        "AO3 handoff without CSRF",
    );
    error_bodies.push(("AO3 handoff CSRF".to_owned(), not_configured_handoff.text()));

    // --- Activity log + admin activity feed never contain the cookie values. ---
    let activity_log = activity_text(&app).await;
    let admin_activity = admin.get("/api/v1/admin/activity?limit=100").await;
    assert_eq!(
        admin_activity.status,
        StatusCode::OK,
        "admin activity: {}",
        admin_activity.text()
    );
    let admin_activity_text = admin_activity.text();
    let (bob_session, bob_csrf) = cookie_values(&bob.cookies);
    let (admin_session, _admin_csrf) = cookie_values(&admin.cookies);
    let secrets: Vec<(&str, &str)> = vec![
        ("AO3 session cookie", COOKIE_A),
        ("AO3 credentials cookie", COOKIE_B),
        ("bad cookie value", BAD_VALUE_SECRET),
        ("csrf-only cookie", "csrf-only-SECRET-cookie"),
        ("bob session token", &bob_session),
        ("bob CSRF token", &bob_csrf),
        ("admin session token", &admin_session),
    ];
    for (label, body) in &error_bodies {
        assert_no_secrets(body, &secrets, &format!("AO3 response ({label})"));
    }
    assert_no_secrets(&activity_log, &secrets, "activity log (AO3)");
    assert_no_secrets(&admin_activity_text, &secrets, "admin activity feed (AO3)");
    // Encrypted blob / key bytes never appear in the activity feed either.
    assert!(
        !admin_activity_text.contains(&hex_encode(&ciphertext[..ciphertext.len().min(16)])),
        "activity feed must not contain session ciphertext"
    );
    let key_hex = hex_encode(
        &std::fs::read(app.state.config.data_dir.join("ao3.key")).expect("read ao3.key"),
    );
    assert!(
        !admin_activity_text.contains(&key_hex[..16]),
        "activity feed must never contain key material"
    );

    // --- Logout clears the stored session and never echoes secrets. ---
    let logout = bob.delete("/api/v1/read/ao3/session").await;
    assert_eq!(
        logout.status,
        StatusCode::OK,
        "AO3 logout: {} {}",
        logout.status,
        logout.text()
    );
    let after_logout: Value = bob.get("/api/v1/read/ao3/session").await.json();
    assert_eq!(after_logout["authenticated"], false);
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ao3_sessions WHERE account_id = ?1")
            .bind(bob_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("count rows after logout");
    assert_eq!(remaining, 0, "logout must delete the encrypted session row");
    assert_no_secrets(
        &activity_text(&app).await,
        &secrets,
        "activity log after AO3 logout",
    );
    assert_no_secrets(&logout.text(), &secrets, "AO3 logout response");

    app.shutdown().await;
}

#[tokio::test]
async fn translation_api_key_is_encrypted_write_only_and_errors_are_secret_free() {
    const API_KEY: &str = "sk-TRANSLATION-SECRET-7c2e9a41";
    const BAD_API_KEY: &str = "sk-bad-APIKEY-SECRET-0d5b";

    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let admin_id = admin.get("/api/v1/auth/me").await.json_value()["account"]["id"]
        .as_i64()
        .expect("admin id");
    let work = seed_translatable_work(&app).await;
    let mut error_bodies: Vec<(String, String)> = Vec::new();

    // --- Invalid api_key / endpoint values are rejected without echoing secrets. ---
    let bad_key = admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({"api_key": format!("{BAD_API_KEY}\u{0007}tail")})),
        )
        .await;
    assert_error_envelope(
        &bad_key,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        "invalid translation api_key",
    );
    error_bodies.push(("invalid api_key".to_owned(), bad_key.text()));
    let bad_endpoint = admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({"endpoint": "ftp://127.0.0.1/v1", "api_key": API_KEY})),
        )
        .await;
    assert_error_envelope(
        &bad_endpoint,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        "invalid translation endpoint scheme",
    );
    error_bodies.push(("invalid endpoint".to_owned(), bad_endpoint.text()));
    let rows_after_bad: i64 =
        sqlx::query_scalar("SELECT count(*) FROM translation_prefs WHERE account_id = ?1")
            .bind(admin_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("count translation_prefs");
    assert_eq!(
        rows_after_bad, 0,
        "rejected prefs updates must not store a row"
    );

    // --- Valid prefs: api_key stored encrypted, never returned. ---
    let put = admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "target_language": "fr",
                "endpoint": "http://127.0.0.1:9/v1",
                "api_key": API_KEY,
            })),
        )
        .await;
    assert_eq!(
        put.status,
        StatusCode::OK,
        "translation prefs update: {} {}",
        put.status,
        put.text()
    );
    assert_api_json_headers(&put, "translation prefs");
    let put_json: Value = put.json();
    assert_eq!(put_json["provider"], "openai");
    assert_eq!(put_json["target_language"], "fr");
    assert_eq!(put_json["api_key_configured"], true);
    assert!(
        put_json.get("api_key").is_none() && put_json.get("api_key_ciphertext").is_none(),
        "prefs response must never carry the API key: {put_json}"
    );
    error_bodies.push(("prefs update".to_owned(), put.text()));

    let got = admin.get("/api/v1/read/translations/prefs").await;
    assert_eq!(got.status, StatusCode::OK);
    let got_json: Value = got.json();
    assert_eq!(got_json["api_key_configured"], true);
    assert!(
        got_json.get("api_key").is_none(),
        "GET prefs must never return the key: {got_json}"
    );
    error_bodies.push(("prefs get".to_owned(), got.text()));

    // DB: ciphertext + nonce, no plaintext; key file mode 0600.
    let (ciphertext, nonce): (Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(admin_id)
    .fetch_one(app.state.db.library())
    .await
    .expect("translation_prefs row");
    let ciphertext = ciphertext.expect("api_key_ciphertext must be stored");
    let nonce = nonce.expect("api_key_nonce must be stored");
    assert!(
        nonce.len() >= 12,
        "AES-GCM nonce too short: {}",
        nonce.len()
    );
    assert_ciphertext_hides(&ciphertext, API_KEY, "translation API key");
    assert_ciphertext_hides(&nonce, API_KEY, "translation API key nonce");
    assert_key_file_locked_down(&app);
    let sql_leak: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_prefs WHERE instr(CAST(api_key_ciphertext AS TEXT), ?1) > 0 OR instr(CAST(api_key_nonce AS TEXT), ?1) > 0",
    )
    .bind(API_KEY)
    .fetch_one(app.state.db.library())
    .await
    .expect("SQL plaintext scan");
    assert_eq!(sql_leak, 0, "plaintext API key must never be stored");

    // --- Job against a loopback endpoint in strict default config: fails closed
    //     with a safe error (no API key, no provider body, no endpoint URL). ---
    let job_resp = admin
        .post(
            "/api/v1/read/translations/jobs",
            Some(json!({
                "work_id": work,
                "chapter_idx": 0,
                "target_language": "fr",
                "provider": "openai",
            })),
        )
        .await;
    assert_eq!(
        job_resp.status,
        StatusCode::OK,
        "translation job create: {} {}",
        job_resp.status,
        job_resp.text()
    );
    let job_json: Value = job_resp.json();
    let job_id = job_json["id"].as_str().expect("job id").to_owned();
    assert!(
        job_id.starts_with("translation-"),
        "job ids must be namespaced: {job_id}"
    );
    error_bodies.push(("job create".to_owned(), job_resp.text()));

    let job = wait_for_translation_job(&admin, &job_id).await;
    assert_eq!(
        job["status"], "failed",
        "loopback endpoint under strict config must fail: {job}"
    );
    let job_error = job["error"].as_str().unwrap_or_default().to_owned();
    assert!(
        !job_error.is_empty(),
        "failed job must carry a safe error message: {job}"
    );
    assert!(
        job_error.contains("not allowed by server policy") || job_error.contains("unreachable"),
        "unexpected job error text: {job_error}"
    );
    assert!(
        !job_error.contains(API_KEY) && !job_error.contains("127.0.0.1:9"),
        "job error must not leak the API key or endpoint internals: {job_error}"
    );
    let stored_error: Option<String> =
        sqlx::query_scalar("SELECT error FROM translation_jobs WHERE id = ?1")
            .bind(&job_id)
            .fetch_one(app.state.db.library())
            .await
            .expect("stored job error");
    assert!(
        !stored_error.unwrap_or_default().contains(API_KEY),
        "persisted job error must not contain the API key"
    );

    // Jobs list/detail, audit trail and the activity feed are all secret-free.
    let jobs_list = admin.get("/api/v1/read/translations/jobs").await;
    assert_eq!(
        jobs_list.status,
        StatusCode::OK,
        "jobs list: {}",
        jobs_list.text()
    );
    assert!(!jobs_list.text().contains(API_KEY));
    error_bodies.push(("jobs list".to_owned(), jobs_list.text()));
    let audit = admin.get("/api/v1/read/translations/audit").await;
    assert_eq!(
        audit.status,
        StatusCode::OK,
        "translation audit: {}",
        audit.text()
    );
    assert!(!audit.text().contains(API_KEY));
    error_bodies.push(("translation audit".to_owned(), audit.text()));
    let admin_activity = admin.get("/api/v1/admin/activity?limit=100").await;
    assert_eq!(admin_activity.status, StatusCode::OK);
    error_bodies.push(("admin activity".to_owned(), admin_activity.text()));

    let (admin_session, admin_csrf) = cookie_values(&admin.cookies);
    let secrets: Vec<(&str, &str)> = vec![
        ("translation API key", API_KEY),
        ("rejected API key", BAD_API_KEY),
        ("admin session token", &admin_session),
        ("admin CSRF token", &admin_csrf),
    ];
    for (label, body) in &error_bodies {
        assert_no_secrets(body, &secrets, &format!("translation response ({label})"));
    }
    assert_no_secrets(
        &activity_text(&app).await,
        &secrets,
        "activity log (translation)",
    );
    assert!(
        !admin_activity
            .text()
            .contains(&hex_encode(&ciphertext[..ciphertext.len().min(16)])),
        "activity feed must not contain the API-key ciphertext"
    );

    // The key was never echoed into the SSE job snapshot either.
    if let Some(snapshot) = app.state.jobs.job(&job_id) {
        assert_no_secrets(&format!("{snapshot:?}"), &secrets, "in-memory job snapshot");
    }

    // --- clear_api_key wipes the ciphertext and flips the flag. ---
    let cleared = admin
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({"clear_api_key": true})),
        )
        .await;
    assert_eq!(
        cleared.status,
        StatusCode::OK,
        "clear api key: {} {}",
        cleared.status,
        cleared.text()
    );
    let cleared_json: Value = cleared.json();
    assert_eq!(cleared_json["api_key_configured"], false);
    assert!(!cleared.text().contains(API_KEY));
    let (ct_after, nonce_after): (Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(admin_id)
    .fetch_one(app.state.db.library())
    .await
    .expect("translation_prefs row after clear");
    assert!(ct_after.is_none(), "clear_api_key must wipe the ciphertext");
    assert!(nonce_after.is_none(), "clear_api_key must wipe the nonce");
    assert_no_secrets(
        &activity_text(&app).await,
        &secrets,
        "activity log after clearing key",
    );

    app.shutdown().await;
}
