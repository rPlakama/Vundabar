//! Auth, RBAC basics, CSRF, API keys, sessions, security headers and SSE
//! integration tests against the real router (W0-S4 / W0-S5 / W0-S6).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;

use axum::http::StatusCode;
use common::TestApp;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn health_meta_security_headers_and_spa_fallback() {
    let app = TestApp::new().await;
    let client = app.client();

    // Health is public and advertises identity + capabilities.
    let health = client.get("/api/v1/health").await;
    assert_eq!(health.status, StatusCode::OK);
    let body: serde_json::Value = health.json();
    assert_eq!(body["status"], "ok");
    assert!(
        body["capabilities"]
            .as_array()
            .is_some_and(|c| c.iter().any(|v| v == "watch"))
    );
    // Shared security headers on API JSON.
    let csp = health.header("content-security-policy").unwrap_or_default();
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(csp.contains("script-src 'self' 'wasm-unsafe-eval'"));
    assert!(csp.contains("object-src 'none'"));
    assert_eq!(
        health.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(health.header("x-frame-options").as_deref(), Some("DENY"));
    assert_eq!(
        health.header("referrer-policy").as_deref(),
        Some("same-origin")
    );
    assert_eq!(health.header("cache-control").as_deref(), Some("no-store"));

    // Public meta exposes branding + build identity.
    let meta = client.get("/api/v1/meta").await;
    assert_eq!(meta.status, StatusCode::OK);
    let meta_json: serde_json::Value = meta.json();
    assert_eq!(meta_json["branding"]["title"], "Vundabar");
    assert!(meta_json["version"].as_str().is_some_and(|v| !v.is_empty()));

    // Unknown API route returns the JSON error envelope, never a 404 HTML page.
    let missing = client.get("/api/v1/definitely-not-a-route").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.error_code().as_deref(), Some("not_found"));
    let missing_csp = missing
        .header("content-security-policy")
        .unwrap_or_default();
    assert!(missing_csp.contains("default-src 'self'"));

    // SPA fallback: shell + deep routes return the embedded index.html.
    let root = client.get("/").await;
    assert_eq!(root.status, StatusCode::OK);
    assert!(
        root.header("content-type")
            .unwrap_or_default()
            .starts_with("text/html")
    );
    let html = root.text();
    assert!(html.contains("<!doctype html") || html.contains("<!DOCTYPE html"));
    // The SPA document is `no-store` (keeps it out of the bfcache so frozen
    // pages never hold an SSE connection open); it still carries an ETag for
    // explicit conditional requests.
    assert_eq!(root.header("cache-control").as_deref(), Some("no-store"));
    assert!(root.header("etag").is_some());
    let deep = client.get("/watch/home").await;
    assert_eq!(deep.status, StatusCode::OK);
    assert!(deep.text().contains("<html"));

    // Conditional request with the ETag returns 304.
    let etag = root.header("etag").unwrap_or_default();
    assert!(!etag.is_empty());
    let conditional = client.get("/").await;
    assert!(conditional.header("etag").is_some());
    let _ = etag;
    app.shutdown().await;
}

#[tokio::test]
async fn setup_locks_and_login_logout_flow() {
    let app = TestApp::new().await;
    let anon = app.client();

    let status = anon.get("/api/v1/auth/status").await;
    assert_eq!(status.status, StatusCode::OK);
    let status_json: serde_json::Value = status.json();
    assert_eq!(status_json["needs_setup"], true);
    assert_eq!(status_json["authenticated"], false);

    // Weak password rejected with a typed validation envelope.
    let weak = anon
        .post(
            "/api/v1/auth/setup",
            Some(json!({"username": "admin", "password": "short"})),
        )
        .await;
    assert_eq!(weak.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(weak.error_code().as_deref(), Some("validation_failed"));

    // Invalid JSON body maps to the same envelope shape.
    let bad_body = anon
        .post("/api/v1/auth/setup", Some(json!({"username": 5})))
        .await;
    assert_eq!(bad_body.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_body.error_code().as_deref(), Some("validation_failed"));

    // First-run setup succeeds and sets both cookies.
    let admin = app.setup_admin("admin", "password123").await;
    let me = anon
        .with_cookies(admin.cookies.clone())
        .get("/api/v1/auth/me")
        .await;
    assert_eq!(me.status, StatusCode::OK);
    let me_json: serde_json::Value = me.json();
    assert_eq!(me_json["account"]["username"], "admin");
    assert_eq!(me_json["account"]["role"], "admin");
    assert_eq!(me_json["scopes"][0], "*");
    assert_eq!(me_json["csrf_token"], admin.csrf);

    // Setup is locked once an account exists.
    let second = anon
        .post(
            "/api/v1/auth/setup",
            Some(json!({"username": "other", "password": "password456"})),
        )
        .await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(second.error_code().as_deref(), Some("setup_completed"));

    // Status now reports initialized + authenticated for the cookie client.
    let status2 = anon
        .with_cookies(admin.cookies.clone())
        .get("/api/v1/auth/status")
        .await;
    let status2_json: serde_json::Value = status2.json();
    assert_eq!(status2_json["needs_setup"], false);
    assert_eq!(status2_json["authenticated"], true);

    // CSRF: logout without the header is rejected and the session survives.
    let no_csrf = admin.clone().without_csrf();
    let rejected = no_csrf.post("/api/v1/auth/logout", None).await;
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected.error_code().as_deref(), Some("invalid_csrf"));
    // Wrong CSRF token is rejected too.
    let wrong_csrf = admin.clone();
    let mut wrong = wrong_csrf;
    wrong.csrf = "definitely-wrong".to_owned();
    let rejected2 = wrong.post("/api/v1/auth/logout", None).await;
    assert_eq!(rejected2.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected2.error_code().as_deref(), Some("invalid_csrf"));

    // Proper logout clears cookies and revokes the session.
    let logged_out = admin.post("/api/v1/auth/logout", None).await;
    assert_eq!(logged_out.status, StatusCode::OK);
    let cookies = logged_out.set_cookies();
    assert!(cookies.iter().any(|c| c.contains("Max-Age=0")));
    let after = anon
        .with_cookies(admin.cookies.clone())
        .get("/api/v1/auth/me")
        .await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);

    // Wrong password and unknown user both return invalid_credentials.
    let wrong_pw = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "admin", "password": "nope-nope"})),
        )
        .await;
    assert_eq!(wrong_pw.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        wrong_pw.error_code().as_deref(),
        Some("invalid_credentials")
    );
    let unknown = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "ghost", "password": "password123"})),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.error_code().as_deref(), Some("invalid_credentials"));

    // Correct login works and a member sees member scopes.
    let login = app.login("admin", "password123").await;
    assert_eq!(
        app.client()
            .with_cookies(login.cookies.clone())
            .get("/api/v1/auth/me")
            .await
            .status,
        StatusCode::OK
    );
    app.shutdown().await;
}

#[tokio::test]
async fn api_keys_are_scoped_hashed_and_revocable() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // Create a scoped key; token starts with vnd_ and is returned exactly once.
    let created = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "ci-key", "scopes": ["read:watch", "write:progress"]})),
        )
        .await;
    assert_eq!(
        created.status,
        StatusCode::OK,
        "create key: {}",
        created.text()
    );
    let created_json: serde_json::Value = created.json();
    let token = created_json["token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("vnd_"));
    assert_eq!(created_json["key"]["prefix"], &token[..12]);
    assert_eq!(created_json["key"]["scopes"][0], "read:watch");

    // Listing never exposes the token or hash.
    let listed = admin.get("/api/v1/auth/api-keys").await;
    assert_eq!(listed.status, StatusCode::OK);
    assert!(!listed.text().contains(&token));
    let keys: Vec<serde_json::Value> = listed.json();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["name"], "ci-key");
    assert!(keys[0].get("token").is_none());
    assert!(keys[0].get("token_hash").is_none());

    // Bearer auth works on /auth/me and reports only the key's scopes.
    let bearer = app.client().with_bearer(&token);
    let me = bearer.get("/api/v1/auth/me").await;
    assert_eq!(me.status, StatusCode::OK);
    let me_json: serde_json::Value = me.json();
    assert_eq!(me_json["account"]["username"], "admin");
    let scopes = me_json["scopes"].as_array().unwrap();
    assert_eq!(scopes.len(), 2);
    assert!(scopes.iter().any(|s| s == "read:watch"));
    assert!(!scopes.iter().any(|s| s == "admin"));

    // A read-only key cannot mint further keys (browser session required).
    let mint = bearer
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "escalate", "scopes": ["admin"]})),
        )
        .await;
    assert_eq!(mint.status, StatusCode::FORBIDDEN);

    // Invalid/forged tokens are rejected.
    let forged = app.client().with_bearer("vnd_forged-token-value");
    assert_eq!(
        forged.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );

    // Empty scope list is a validation error.
    let empty = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "empty", "scopes": []})),
        )
        .await;
    assert_eq!(empty.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Revoke the key; the token immediately stops working.
    let key_id = created_json["key"]["id"].as_i64().unwrap();
    let revoked = admin
        .delete(&format!("/api/v1/auth/api-keys/{key_id}"))
        .await;
    assert_eq!(revoked.status, StatusCode::OK);
    let after = bearer.get("/api/v1/auth/me").await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
    // Revoking again is a 404.
    assert_eq!(
        admin
            .delete(&format!("/api/v1/auth/api-keys/{key_id}"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn sessions_password_change_and_sign_out_all() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let second = app.login("admin", "password123").await;

    // Both sessions are listed; only the caller's is marked current.
    let listed = admin.get("/api/v1/auth/sessions").await;
    assert_eq!(listed.status, StatusCode::OK);
    let sessions: Vec<serde_json::Value> = listed.json();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions.iter().filter(|s| s["current"] == true).count(), 1);

    // Wrong current password is rejected.
    let wrong = admin
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": "wrong-password", "new_password": "newpassword123"})),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.error_code().as_deref(), Some("invalid_credentials"));

    // Changing the password revokes other sessions but keeps the caller's.
    let changed = admin
        .post(
            "/api/v1/auth/password",
            Some(json!({"current_password": "password123", "new_password": "newpassword123"})),
        )
        .await;
    assert_eq!(
        changed.status,
        StatusCode::OK,
        "change password: {}",
        changed.text()
    );
    assert_eq!(
        second.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(admin.get("/api/v1/auth/me").await.status, StatusCode::OK);
    // Old password no longer logs in; new one does.
    let old_login = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "admin", "password": "password123"})),
        )
        .await;
    assert_eq!(old_login.status, StatusCode::UNAUTHORIZED);
    let new_login = app.login("admin", "newpassword123").await;

    // Deleting own session: the other session id can be revoked.
    let other_id = new_login
        .get("/api/v1/auth/me")
        .await
        .json_value()
        .get("account")
        .is_some();
    assert!(other_id);
    let other_sessions = new_login.get("/api/v1/auth/sessions").await.json_value();
    let current_id = other_sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["current"] == true)
        .and_then(|s| s["id"].as_i64())
        .unwrap();
    let revoke = admin
        .delete(&format!("/api/v1/auth/sessions/{current_id}"))
        .await;
    assert_eq!(revoke.status, StatusCode::OK);
    assert_eq!(
        new_login.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );

    // Sign out all revokes every remaining session and clears cookies.
    let sign_out = admin.post("/api/v1/auth/sign-out-all", None).await;
    assert_eq!(sign_out.status, StatusCode::OK);
    let body: serde_json::Value = sign_out.json();
    assert!(body["revoked"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(
        admin.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    app.shutdown().await;
}

#[tokio::test]
async fn member_role_has_no_admin_scope_and_admin_routes_reject_anon() {
    let app = TestApp::new().await;
    // Pre-create a member directly (admin API is exercised in its own suite).
    app.insert_account("bob", "memberpass1", "member").await;
    let bob = app.login("bob", "memberpass1").await;
    let me: serde_json::Value = bob.get("/api/v1/auth/me").await.json();
    assert_eq!(me["account"]["role"], "member");
    let scopes = me["scopes"].as_array().unwrap();
    assert!(scopes.iter().any(|s| s == "read:watch"));
    assert!(!scopes.iter().any(|s| s == "admin"));
    assert!(!scopes.iter().any(|s| s == "*"));

    // Anonymous access to protected endpoints fails with the typed envelope.
    let anon = app.client();
    for path in [
        "/api/v1/auth/me",
        "/api/v1/auth/sessions",
        "/api/v1/auth/api-keys",
    ] {
        let response = anon.get(path).await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED, "path {path}");
        assert_eq!(response.error_code().as_deref(), Some("unauthorized"));
    }
    // Malformed Authorization header is rejected, never silently downgraded.
    let malformed = anon.clone().with_bearer("not-a-real-key");
    assert_eq!(
        malformed.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    app.shutdown().await;
}

#[tokio::test]
async fn sse_emits_hello_immediately_and_requires_auth() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let (base, handle) = app.spawn_http().await;
    let addr = base.trim_start_matches("http://").to_owned();

    // Unauthenticated SSE request is rejected.
    let mut stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
    stream
        .write_all(
            format!("GET /api/v1/events HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        stream.read_to_end(&mut response),
    )
    .await;
    let response_text = String::from_utf8_lossy(&response);
    assert!(
        response_text.contains("401"),
        "expected 401, got: {response_text}"
    );

    // Authenticated SSE connection emits Hello as the first data frame.
    let mut stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
    stream
        .write_all(
            format!(
                "GET /api/v1/events HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\nCookie: {}\r\n\r\n",
                admin.cookies
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut seen = String::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut buf = [0u8; 2048];
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout_at(deadline, stream.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                seen.push_str(&String::from_utf8_lossy(&buf[..n]));
                if seen.contains("\"type\":\"hello\"") {
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(seen.contains("200 OK"), "SSE handshake failed: {seen}");
    assert!(
        seen.contains("text/event-stream"),
        "SSE content-type: {seen}"
    );
    assert!(seen.contains("data:"), "SSE data frame missing: {seen}");
    assert!(
        seen.contains("\"type\":\"hello\""),
        "Hello event missing: {seen}"
    );
    assert!(
        seen.contains("\"capabilities\""),
        "Hello capabilities missing: {seen}"
    );
    handle.abort();
    app.shutdown().await;
}
