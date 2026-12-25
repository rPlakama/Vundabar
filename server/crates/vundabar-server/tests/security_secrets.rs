//! W5-C1 security & privacy regression suite — secret-free errors, activity
//! log and storage.
//!
//! Distinctive sentinel secrets are pushed through failed logins, password
//! changes, CSRF rejections, API-key creation/revocation and forged Bearer
//! requests. No error envelope, activity-log row or non-creation response may
//! contain a password, session cookie value, CSRF token or API-key token; the
//! DB stores only hashes. `SecretString` Debug/Display redaction is asserted
//! through the public server API. AO3 handoff ciphertext + translation API key
//! checks live in `security_admin.rs` (route-dependent).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::TestApp;
use security_support::*;
use serde_json::{Value, json};
use vundabar_server::auth::password::sha256_hex;
use vundabar_server::auth::secret::SecretString;

// ===========================================================================
// 4. Secret-free errors, activity log and storage
// ===========================================================================

#[tokio::test]
async fn secrets_never_leak_into_errors_activity_or_storage() {
    // Distinctive sentinel values so a leak cannot be a coincidence.
    const ADMIN_PW: &str = "Admin-Passw0rd-Gamma-3";
    const OLD_PW: &str = "Old-Passw0rd-Alpha-1";
    const NEW_PW: &str = "New-Passw0rd-Beta-2";
    const WRONG_PW: &str = "Zx9-Wrong-Login-Secret-Passw0rd";
    const WRONG_CURRENT: &str = "Zx9-Wrong-Current-Secret-Value";
    const UNKNOWN_USER_PW: &str = "Zx9-Unknown-User-Secret-Passw0rd";

    let app = TestApp::new().await;
    let anon = app.client();
    let admin = app.setup_admin("admin", ADMIN_PW).await;
    let (admin_session, admin_csrf) = cookie_values(&admin.cookies);

    let bob_id = app.insert_account("bob", OLD_PW, "member").await;
    let bob = app.login("bob", OLD_PW).await;
    let (bob_session, bob_csrf) = cookie_values(&bob.cookies);

    let mut error_bodies: Vec<(String, String)> = Vec::new();

    // --- Failed login (known account + unknown account): generic envelope. ---
    let failed = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "admin", "password": WRONG_PW})),
        )
        .await;
    assert_error_envelope(
        &failed,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "failed login",
    );
    error_bodies.push(("failed login".to_owned(), failed.text()));
    let unknown = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "ghost-account", "password": UNKNOWN_USER_PW})),
        )
        .await;
    assert_error_envelope(
        &unknown,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "unknown account login",
    );
    error_bodies.push(("unknown account login".to_owned(), unknown.text()));

    // --- Wrong current password on change: generic envelope, no echo. ---
    let wrong_current = bob
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": WRONG_CURRENT, "new_password": NEW_PW})),
        )
        .await;
    assert_error_envelope(
        &wrong_current,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "wrong current password",
    );
    error_bodies.push(("wrong current password".to_owned(), wrong_current.text()));

    // --- Invalid CSRF on a password change: error body carries no secret. ---
    let csrf_denied = bob
        .clone()
        .without_csrf()
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": OLD_PW, "new_password": NEW_PW})),
        )
        .await;
    let csrf_body = assert_error_envelope(
        &csrf_denied,
        StatusCode::UNAUTHORIZED,
        "invalid_csrf",
        "password change without CSRF",
    );
    error_bodies.push(("invalid CSRF".to_owned(), csrf_denied.text()));
    assert!(
        !csrf_body.to_string().contains(OLD_PW),
        "invalid_csrf envelope must not echo request credentials"
    );

    // Valid password change: success body carries nothing sensitive.
    let changed = bob
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": OLD_PW, "new_password": NEW_PW})),
        )
        .await;
    assert_eq!(
        changed.status,
        StatusCode::OK,
        "password change: {}",
        changed.text()
    );
    error_bodies.push(("password change success".to_owned(), changed.text()));

    // --- API key creation: token returned once; metadata/list never contain it. ---
    let created = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "log-check-key", "scopes": ["read:watch"]})),
        )
        .await;
    assert_eq!(
        created.status,
        StatusCode::OK,
        "create API key: {}",
        created.text()
    );
    let created_json = created.json_value();
    let api_token = created_json["token"].as_str().expect("token").to_owned();
    let api_key_id = created_json["key"]["id"].as_i64().expect("key id");
    let api_prefix = created_json["key"]["prefix"]
        .as_str()
        .expect("prefix")
        .to_owned();
    assert!(api_token.starts_with("vnd_"));
    assert_eq!(
        api_prefix,
        &api_token[..12],
        "prefix is the public first 12 chars"
    );
    assert!(created_json["key"].get("token").is_none());
    assert!(created_json["key"].get("token_hash").is_none());
    // The creation response is the one place the plaintext token is allowed
    // (shown exactly once), and it must still not include any other secret.
    let creation_text = created.text();
    assert_eq!(
        creation_text.matches(&api_token).count(),
        1,
        "token must be returned exactly once in the creation response"
    );
    assert_no_secrets(
        &creation_text,
        &[
            ("admin password", ADMIN_PW),
            ("old user password", OLD_PW),
            ("new user password", NEW_PW),
            ("admin session token", &admin_session),
            ("admin CSRF token", &admin_csrf),
            ("API key hash", &sha256_hex(&api_token)),
        ],
        "API key creation response",
    );

    let listed = admin.get("/api/v1/auth/api-keys").await;
    assert_eq!(listed.status, StatusCode::OK);
    let listed_text = listed.text();
    assert!(
        !listed_text.contains(&api_token),
        "API-key listing must never expose the token"
    );
    assert!(
        !listed_text.to_ascii_lowercase().contains("token_hash"),
        "API-key listing must never expose the hash"
    );
    error_bodies.push(("API key list".to_owned(), listed_text));

    // --- Invalid bearer error: forged token is never echoed. ---
    let forged = "vnd_forged-token-should-never-be-logged";
    let forged_resp = raw_request(
        &app,
        "GET",
        "/api/v1/auth/me",
        &[("authorization", &format!("Bearer {forged}"))],
        None,
    )
    .await;
    assert_error_envelope(
        &forged_resp,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "forged bearer",
    );
    error_bodies.push(("forged bearer".to_owned(), forged_resp.text()));

    // Capture the stored key row before revocation removes it.
    let key_row =
        sqlx::query("SELECT name, prefix, token_hash, scopes FROM api_keys WHERE id = ?1")
            .bind(api_key_id)
            .fetch_optional(app.state.db.library())
            .await
            .expect("query api key row")
            .expect("api key row exists");
    let stored_hash: String = sqlx::Row::try_get(&key_row, "token_hash").expect("token_hash");
    let stored_prefix: String = sqlx::Row::try_get(&key_row, "prefix").expect("prefix");

    // --- Revoke the key; response carries no token. ---
    let revoked = admin
        .delete(&format!("/api/v1/auth/api-keys/{api_key_id}"))
        .await;
    assert_eq!(revoked.status, StatusCode::OK);
    error_bodies.push(("API key revoke".to_owned(), revoked.text()));

    // --- Every error/success body is free of every secret for that operation. ---
    let secrets: Vec<(&str, &str)> = vec![
        ("admin password", ADMIN_PW),
        ("old user password", OLD_PW),
        ("new user password", NEW_PW),
        ("failed login password", WRONG_PW),
        ("wrong current password", WRONG_CURRENT),
        ("unknown-user login password", UNKNOWN_USER_PW),
        ("admin session token", &admin_session),
        ("bob session token", &bob_session),
        ("admin CSRF token", &admin_csrf),
        ("bob CSRF token", &bob_csrf),
        ("API key token", &api_token),
        ("forged API key token", forged),
    ];
    for (label, body) in &error_bodies {
        assert_no_secrets(body, &secrets, &format!("response body ({label})"));
    }

    // --- Activity log: required audit entries exist AND contain no secrets. ---
    let activity = activity_text(&app).await;
    let rows = activity_rows(&app).await;
    for required in [
        "auth.setup",
        "auth.login",
        "auth.login_failed",
        "auth.password_changed",
        "auth.api_key_created",
        "auth.api_key_revoked",
    ] {
        assert!(
            rows.iter().any(|(kind, _, _)| kind == required),
            "activity log missing required audit entry `{required}`:\n{activity}"
        );
    }
    assert_no_secrets(&activity, &secrets, "activity log");
    assert!(
        !activity.to_ascii_lowercase().contains("bearer "),
        "activity log must never record Authorization headers:\n{activity}"
    );
    assert!(
        !activity.to_ascii_lowercase().contains("password="),
        "activity log must never record password fields:\n{activity}"
    );
    // The public key prefix is allowed (it is displayed in the UI), the full
    // token / hash are not.
    assert!(
        !activity.contains(&sha256_hex(&api_token)),
        "activity log must never contain API-key hashes"
    );

    // --- Storage: sessions store token hashes, API keys store hashes only. ---
    assert_eq!(
        sha256_hex(&admin_session),
        {
            let row = sqlx::query("SELECT token_hash FROM sessions WHERE token_hash = ?1")
                .bind(sha256_hex(&admin_session))
                .fetch_optional(app.state.db.library())
                .await
                .expect("query session by hash");
            assert!(row.is_some(), "session must be stored under sha256(token)");
            sha256_hex(&admin_session)
        },
        "session hash sanity"
    );
    let raw_session_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sessions WHERE token_hash = ?1 OR csrf_token = ?1",
    )
    .bind(&admin_session)
    .fetch_one(app.state.db.library())
    .await
    .expect("count raw session token rows");
    assert_eq!(
        raw_session_rows, 0,
        "raw session token must never be stored"
    );

    assert_eq!(
        stored_hash,
        sha256_hex(&api_token),
        "API keys must be stored as sha256(token)"
    );
    assert_ne!(
        stored_hash, api_token,
        "raw API key token must never be stored"
    );
    assert_eq!(stored_prefix, api_prefix);
    let raw_key_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM api_keys WHERE token_hash = ?1 OR name = ?1 OR prefix = ?1",
    )
    .bind(&api_token)
    .fetch_one(app.state.db.library())
    .await
    .expect("count raw api token rows");
    assert_eq!(raw_key_rows, 0, "raw API key token must never be stored");

    // --- `SecretString` unit-level redaction (public API). ---
    let secret = SecretString::new("vnd_super-secret-token-value");
    assert_eq!(format!("{secret:?}"), "[redacted]");
    assert_eq!(format!("{secret}"), "[redacted]");
    let debug = format!("{secret:?}");
    assert!(
        !debug.contains("super-secret"),
        "Debug must not expose the value"
    );
    assert_eq!(secret.expose(), "vnd_super-secret-token-value");
    assert_eq!(secret.len(), "vnd_super-secret-token-value".len());
    assert!(!secret.is_empty());
    let cloned = secret.clone();
    assert_eq!(format!("{cloned:?}"), "[redacted]");
    let owned = SecretString::from(String::from("another-secret-value"));
    assert_eq!(format!("{owned:?}"), "[redacted]");
    assert_eq!(owned.into_inner(), "another-secret-value");
    // Redaction survives nesting in common containers (no leaked inner Debug).
    let nested = format!(
        "{:?} {:?}",
        vec![SecretString::new("nested-secret-one")],
        Some(SecretString::from("nested-secret-two"))
    );
    assert!(
        !nested.contains("nested-secret"),
        "nested Debug leaked: {nested}"
    );
    assert!(nested.contains("[redacted]"));

    let _ = bob_id;
    app.shutdown().await;
}

#[tokio::test]
async fn admin_activity_endpoint_is_admin_only_filterable_and_secret_free() {
    // Distinctive secrets that must never reach the activity feed.
    const ADMIN_PW: &str = "Admin-Activity-Secret-77";
    const ADMIN_NEW_PW: &str = "Admin-Activity-New-44";
    const LOGIN_WRONG: &str = "Login-Wrong-Activity-88";
    const EVE_PW: &str = "Eve-Initial-Activity-99";
    const EVE_NEW_PW: &str = "Eve-New-Activity-55";
    const EVE_WRONG_PW: &str = "Eve-Wrong-Activity-66";
    const FORGED: &str = "vnd_forged-activity-token-should-never-appear";

    let app = TestApp::new().await;
    let anon = app.client();
    let admin = app.setup_admin("admin", ADMIN_PW).await;
    let (admin_session, admin_csrf) = cookie_values(&admin.cookies);
    let mut error_bodies: Vec<(String, String)> = Vec::new();

    // Failed login: generic envelope, no password echo.
    let failed = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "admin", "password": LOGIN_WRONG})),
        )
        .await;
    assert_error_envelope(
        &failed,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "activity: failed login",
    );
    error_bodies.push(("failed login".to_owned(), failed.text()));

    // Admin creates a member with a secret password; the password must not be
    // echoed or logged.
    let created_user = admin
        .post(
            "/api/v1/admin/users",
            Some(
                json!({"username": "eve", "password": EVE_PW, "role": "member", "library_ids": []}),
            ),
        )
        .await;
    assert_eq!(
        created_user.status,
        StatusCode::OK,
        "create eve: {}",
        created_user.text()
    );
    assert!(
        !created_user.text().contains(EVE_PW),
        "admin user-creation response must never echo the password"
    );
    let eve = app.login("eve", EVE_PW).await;
    let (eve_session, eve_csrf) = cookie_values(&eve.cookies);

    // Eve changes her password (old + new are secrets), then fails a login.
    let changed = eve
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": EVE_PW, "new_password": EVE_NEW_PW})),
        )
        .await;
    assert_eq!(
        changed.status,
        StatusCode::OK,
        "eve password change: {}",
        changed.text()
    );
    error_bodies.push(("eve password change".to_owned(), changed.text()));
    let eve_failed = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "eve", "password": EVE_WRONG_PW})),
        )
        .await;
    assert_error_envelope(
        &eve_failed,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "activity: eve failed login",
    );
    error_bodies.push(("eve failed login".to_owned(), eve_failed.text()));

    // Admin password change + API key creation + forged bearer.
    let admin_changed = admin
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": ADMIN_PW, "new_password": ADMIN_NEW_PW})),
        )
        .await;
    assert_eq!(
        admin_changed.status,
        StatusCode::OK,
        "admin password change: {}",
        admin_changed.text()
    );
    error_bodies.push(("admin password change".to_owned(), admin_changed.text()));
    let (_, api_token) = create_api_key(&admin, "activity-key", &["read:watch"]).await;
    let forged_resp = raw_request(
        &app,
        "GET",
        "/api/v1/auth/me",
        &[("authorization", &format!("Bearer {FORGED}"))],
        None,
    )
    .await;
    assert_error_envelope(
        &forged_resp,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "activity: forged bearer",
    );
    error_bodies.push(("forged bearer".to_owned(), forged_resp.text()));

    // --- Admin-only access. ---
    for (label, response) in [
        ("anonymous", anon.get("/api/v1/admin/activity").await),
        ("member", eve.get("/api/v1/admin/activity").await),
        (
            "member filter",
            eve.get("/api/v1/admin/activity?kind=auth.login_failed")
                .await,
        ),
    ] {
        if label == "anonymous" {
            assert_error_envelope(
                &response,
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "activity anonymous",
            );
        } else {
            assert_error_envelope(
                &response,
                StatusCode::FORBIDDEN,
                "forbidden",
                &format!("activity {label}"),
            );
        }
    }

    // --- Full feed: required audit entries, zero secrets. ---
    let page = admin.get("/api/v1/admin/activity?limit=100").await;
    assert_eq!(
        page.status,
        StatusCode::OK,
        "activity list: {}",
        page.text()
    );
    assert_api_json_headers(&page, "admin activity");
    let page_text = page.text();
    let page_json: Value = page.json();
    let entries = page_json["entries"].as_array().expect("activity entries");
    let kinds: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry["kind"].as_str())
        .collect();
    for required in [
        "auth.login_failed",
        "auth.api_key_created",
        "auth.password_changed",
        "admin.user_created",
    ] {
        assert!(
            kinds.contains(&required),
            "activity feed missing required entry `{required}`: {kinds:?}"
        );
    }
    // Every entry carries a non-empty message and a level.
    for entry in entries {
        assert!(
            entry["message"].as_str().is_some_and(|m| !m.is_empty()),
            "activity entry without message: {entry}"
        );
        assert!(
            entry["level"].is_string(),
            "activity entry without level: {entry}"
        );
        assert!(
            entry["created_at"].as_i64().is_some(),
            "activity entry without timestamp: {entry}"
        );
    }
    let secrets: Vec<(&str, &str)> = vec![
        ("admin password", ADMIN_PW),
        ("admin new password", ADMIN_NEW_PW),
        ("failed login password", LOGIN_WRONG),
        ("eve initial password", EVE_PW),
        ("eve new password", EVE_NEW_PW),
        ("eve failed-login password", EVE_WRONG_PW),
        ("admin session token", &admin_session),
        ("eve session token", &eve_session),
        ("admin CSRF token", &admin_csrf),
        ("eve CSRF token", &eve_csrf),
        ("API key token", &api_token),
        ("forged token", FORGED),
    ];
    for (label, body) in &error_bodies {
        assert_no_secrets(body, &secrets, &format!("error body ({label})"));
    }
    assert_no_secrets(&page_text, &secrets, "admin activity endpoint");
    assert!(
        page_text.to_ascii_lowercase().contains("login_failed"),
        "activity feed must include auth.login_failed entries"
    );
    assert!(
        !page_text.contains("$argon2"),
        "activity must never expose password hashes"
    );
    assert!(
        !page_text.to_ascii_lowercase().contains("token_hash"),
        "activity must never expose API-key hashes"
    );
    assert!(
        !page_text.to_ascii_lowercase().contains("bearer "),
        "activity must never record Authorization headers"
    );

    // --- Filtering + pagination. ---
    let filtered = admin
        .get("/api/v1/admin/activity?kind=auth.login_failed&limit=50")
        .await;
    assert_eq!(filtered.status, StatusCode::OK);
    let filtered_json: Value = filtered.json();
    let filtered_entries = filtered_json["entries"]
        .as_array()
        .expect("filtered entries");
    assert!(
        !filtered_entries.is_empty(),
        "expected auth.login_failed entries"
    );
    assert!(
        filtered_entries
            .iter()
            .all(|entry| entry["kind"] == "auth.login_failed"),
        "kind filter must be exact: {filtered_entries:?}"
    );
    let warned = admin
        .get("/api/v1/admin/activity?level=warn&limit=50")
        .await;
    assert_eq!(warned.status, StatusCode::OK);
    let warned_json: Value = warned.json();
    assert!(
        warned_json["entries"].as_array().is_some_and(
            |entries| !entries.is_empty() && entries.iter().all(|e| e["level"] == "warn")
        ),
        "level filter must be exact: {warned_json}"
    );

    let first_page = admin
        .get("/api/v1/admin/activity?limit=2")
        .await
        .json_value();
    let first_entries = first_page["entries"]
        .as_array()
        .expect("first page entries");
    assert_eq!(first_entries.len(), 2, "limit=2 must return two entries");
    let cursor = first_page["next_cursor"]
        .as_str()
        .expect("next_cursor for a partial page")
        .to_owned();
    let second_page = admin
        .get(&format!("/api/v1/admin/activity?limit=2&cursor={cursor}"))
        .await
        .json_value();
    let second_entries = second_page["entries"]
        .as_array()
        .expect("second page entries");
    assert!(
        !second_entries.is_empty(),
        "cursor page must return older entries"
    );
    let first_min = first_entries
        .iter()
        .filter_map(|e| e["id"].as_i64())
        .min()
        .expect("first page id");
    for entry in second_entries {
        let id = entry["id"].as_i64().expect("second page id");
        assert!(
            id < first_min,
            "cursor page must only return older entries: {id} >= {first_min}"
        );
    }
    // Oversized limits clamp rather than fail; bad cursors are typed 400s.
    let clamped = admin.get("/api/v1/admin/activity?limit=100000").await;
    assert_eq!(clamped.status, StatusCode::OK, "oversized limit must clamp");
    assert!(
        clamped.json_value()["entries"]
            .as_array()
            .is_some_and(|e| e.len() <= 100),
        "limit must clamp to the server maximum"
    );
    let bad_cursor = admin
        .get("/api/v1/admin/activity?cursor=not-a-number")
        .await;
    assert_error_envelope(
        &bad_cursor,
        StatusCode::BAD_REQUEST,
        "bad_request",
        "non-numeric activity cursor",
    );

    // Valid prune with a huge retention keeps recent entries; response is safe.
    let prune = admin
        .post(
            "/api/v1/admin/activity/prune",
            Some(json!({"retention_days": 3650})),
        )
        .await;
    assert_eq!(prune.status, StatusCode::OK, "prune: {}", prune.text());
    assert_no_secrets(&prune.text(), &secrets, "activity prune response");

    app.shutdown().await;
}
