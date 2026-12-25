//! W5-C1 security & privacy regression suite — core hardening.
//!
//! Coverage in this file:
//! * strict security headers on every route class (HTML shell, deep SPA route,
//!   static asset, WASM, API JSON, error envelope, 304) — W0-S4;
//! * auth hardening: setup lock, password policy, disabled accounts, malformed
//!   or invalid `Authorization` never falling back to a cookie, API 404/405
//!   envelopes, SPA fallback never serving `/api/*`, wrong content types.
//!
//! Related security files:
//! * `security_csrf.rs` — CSRF rejection for every cookie-session mutation
//!   family (auth, collections, Watch/Read, Admin);
//! * `security_secrets.rs` — secret-free errors/activity/storage, AO3
//!   ciphertext-at-rest, translation API key handling;
//! * `security_api_keys.rs` — API-key scope enforcement matrices;
//! * `security_watch_read.rs` / `security_admin.rs` — RBAC/ACL isolation,
//!   last-admin protection, media headers;
//! * `security_ssrf.rs` — SSRF-safe HTTP (client + route level);
//! * `security_epub.rs` — EPUB SVG XSS sanitization and traversal tests.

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

// ===========================================================================
// 1. Security headers on every route class (W0-S4)
// ===========================================================================

/// Assert headers for an asset that may not be staged yet (Web Shell / WASM
/// package absent from this checkout): when present, enforce every header and
/// caching rule; when absent, 404 is allowed and reported as a skip.
async fn check_optional_asset(
    app: &TestApp,
    path: &str,
    content_type_predicate: fn(&str) -> bool,
    expected_cache: Option<&str>,
    label: &str,
) -> bool {
    let response = app.client().get(path).await;
    if response.status == StatusCode::NOT_FOUND {
        eprintln!("security_suite: skipping optional asset {label} ({path}: not staged)");
        return false;
    }
    assert_eq!(
        response.status,
        StatusCode::OK,
        "{label} ({path}): unexpected status {}",
        response.status
    );
    assert_security_headers(&response, label);
    let content_type = response.header("content-type").unwrap_or_default();
    assert!(
        content_type_predicate(&content_type),
        "{label}: unexpected content-type `{content_type}`"
    );
    if let Some(expected) = expected_cache {
        let cache = response.header("cache-control").unwrap_or_default();
        assert!(
            cache.contains(expected),
            "{label}: expected Cache-Control containing `{expected}`, got `{cache}`"
        );
    }
    assert!(
        !response.body.is_empty(),
        "{label}: staged asset must not be empty"
    );
    true
}

#[tokio::test]
async fn security_headers_on_every_route_class() {
    let app = TestApp::new().await;
    let anon = app.client();

    // --- HTML shell: root + deep SPA routes (public and protected alike). ---
    for path in [
        "/",
        "/index.html",
        "/watch/home",
        "/read/library/1",
        "/admin/users",
        "/login",
    ] {
        let response = anon.get(path).await;
        assert_eq!(response.status, StatusCode::OK, "SPA route {path}");
        let label = format!("HTML shell {path}");
        assert_security_headers(&response, &label);
        let content_type = response.header("content-type").unwrap_or_default();
        assert!(
            content_type.starts_with("text/html"),
            "{label}: expected text/html, got `{content_type}`"
        );
        // The shell must never be cached stale: `no-store` (current) or a
        // revalidating `no-cache`/short `max-age` are acceptable; a long-lived
        // immutable cache on HTML would serve old CSP/asset references.
        let cache = response.header("cache-control").unwrap_or_default();
        assert!(
            cache == "no-store" || cache == "no-cache" || cache.contains("max-age"),
            "{label}: unexpected Cache-Control `{cache}`"
        );
        let body = response.text();
        assert!(
            body.to_ascii_lowercase().contains("<html"),
            "{label}: shell must be an HTML document"
        );
    }

    // --- Conditional asset request (304) still carries the hard headers. ---
    let index = anon.get("/index.html").await;
    assert_eq!(index.status, StatusCode::OK);
    let etag = index
        .header("etag")
        .expect("/index.html must expose an ETag");
    let not_modified = raw_request(
        &app,
        "GET",
        "/index.html",
        &[("if-none-match", &etag)],
        None,
    )
    .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    assert_security_headers(&not_modified, "304 /index.html");
    assert!(not_modified.body.is_empty(), "304 must have an empty body");

    // --- Static asset classes (asserted when the Web Shell is staged). ---
    let mut staged_assets = 0usize;
    type AssetCheck = (&'static str, fn(&str) -> bool, &'static str);
    let checks: [AssetCheck; 3] = [
        (
            "/favicon.svg",
            |ct| ct.starts_with("image/svg+xml"),
            "max-age=3600",
        ),
        (
            "/css/tokens.css",
            |ct| ct.starts_with("text/css"),
            "max-age=3600",
        ),
        (
            "/js/app.js",
            |ct| ct.starts_with("text/javascript") || ct.starts_with("application/javascript"),
            "max-age=3600",
        ),
    ];
    for (path, predicate, cache) in checks {
        if check_optional_asset(
            &app,
            path,
            predicate,
            Some(cache),
            &format!("static {path}"),
        )
        .await
        {
            staged_assets += 1;
        }
    }

    // --- WASM package (staged by `scripts/build-wasm.sh`; skipped if absent). ---
    let wasm_js = check_optional_asset(
        &app,
        "/wasm/vundabar_wasm.js",
        |ct| ct.starts_with("text/javascript") || ct.starts_with("application/javascript"),
        Some("max-age=86400"),
        "wasm glue /wasm/vundabar_wasm.js",
    )
    .await;
    let wasm_bg = check_optional_asset(
        &app,
        "/wasm/vundabar_wasm_bg.wasm",
        |ct| ct.starts_with("application/wasm"),
        Some("max-age=86400"),
        "wasm binary /wasm/vundabar_wasm_bg.wasm",
    )
    .await;
    if wasm_js || wasm_bg {
        staged_assets += 1;
    }
    if staged_assets == 0 {
        eprintln!(
            "security_suite: no Web Shell/WASM assets were staged in this build; static-asset header assertions were skipped"
        );
    }

    // --- API JSON success responses. ---
    for path in ["/api/v1/health", "/api/v1/meta"] {
        let response = anon.get(path).await;
        assert_eq!(response.status, StatusCode::OK, "API {path}");
        assert_api_json_headers(&response, &format!("API {path}"));
        assert_eq!(
            response.header("content-security-policy").as_deref(),
            Some(CSP),
            "API {path}: CSP must be the exact contract string"
        );
        let csp = response
            .header("content-security-policy")
            .unwrap_or_default();
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("object-src 'none'"));
        assert!(!csp.contains("unsafe-inline"));
        assert!(!csp.contains("'unsafe-eval'"));
        // `blob:` is approved for media playback only (MSE fallback for
        // browsers without native HLS); no other directive may relax to blob:.
        let directives: Vec<&str> = csp.split(';').map(str::trim).collect();
        assert!(
            directives.contains(&"media-src 'self' blob:"),
            "CSP must allow blob: for media only: {csp}"
        );
        for directive in &directives {
            if !directive.starts_with("media-src") {
                assert!(
                    !directive.contains("blob:"),
                    "blob: is only allowed in media-src, found in `{directive}`"
                );
            }
        }
        assert!(
            csp.contains("script-src 'self' 'wasm-unsafe-eval'")
                && csp.contains("connect-src 'self'"),
            "script/connect directives must stay strict: {csp}"
        );
    }
    let health = anon.get("/api/v1/health").await;
    let health_body: Value = health.json();
    assert!(
        !health_body.to_string().contains("unsafe-inline"),
        "health payload must not advertise an unsafe CSP"
    );

    // --- Error envelopes: 404, 401, 403, 422 all carry the hard headers. ---
    let missing = anon.get("/api/v1/definitely-not-a-route").await;
    assert_error_envelope(
        &missing,
        StatusCode::NOT_FOUND,
        "not_found",
        "unknown API route",
    );
    assert_not_html(&missing, "unknown API route");

    let unauthorized = anon.get("/api/v1/auth/me").await;
    assert_error_envelope(
        &unauthorized,
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "anonymous /auth/me",
    );

    app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let session = app.login("bob", "bobpassword1").await;
    let (_, read_only) = create_api_key(&session, "headers-read-watch", &["read:watch"]).await;
    let denied = app
        .client()
        .with_bearer(&read_only)
        .get("/api/v1/search?space=read&q=x")
        .await;
    assert_error_envelope(
        &denied,
        StatusCode::FORBIDDEN,
        "forbidden",
        "scope-denied search",
    );

    let malformed = bob
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": 42, "password": true})),
        )
        .await;
    assert_error_envelope(
        &malformed,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        "malformed login body",
    );

    // --- Method handling: unknown API paths and non-API mutations are JSON. ---
    let post_unknown_api = raw_request(
        &app,
        "POST",
        "/api/v1/definitely-not-a-route",
        &[("content-type", "application/json")],
        Some("{}"),
    )
    .await;
    assert!(
        post_unknown_api.status == StatusCode::NOT_FOUND
            || post_unknown_api.status == StatusCode::METHOD_NOT_ALLOWED,
        "non-GET unknown API route: {}",
        post_unknown_api.status
    );
    assert_api_json_headers(&post_unknown_api, "non-GET unknown API route");
    assert_not_html(&post_unknown_api, "non-GET unknown API route");
    assert!(post_unknown_api.error_code().is_some());

    let post_shell = raw_request(&app, "POST", "/watch/home", &[], None).await;
    assert_eq!(post_shell.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_security_headers(&post_shell, "POST /watch/home");
    assert_not_html(&post_shell, "POST /watch/home");
    assert_eq!(
        post_shell.error_code().as_deref(),
        Some("method_not_allowed"),
        "POST on an unknown shell path must be a typed 405 envelope"
    );

    let delete_shell = raw_request(&app, "DELETE", "/watch/home", &[], None).await;
    assert_eq!(delete_shell.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_not_html(&delete_shell, "DELETE /watch/home");

    // SPA fallback must never answer an `/api*` path with HTML; every API
    // 404 (including the bare `/api` alias and unknown nested routes) is the
    // typed JSON envelope with `Cache-Control: no-store`.
    for path in [
        "/api",
        "/api/",
        "/api/v1",
        "/api/v1/",
        "/api/v1/unknown/deep/path",
        "/api/v1/watch/unknown",
        "/api/v1/read/unknown",
        "/api/v2/whatever",
    ] {
        let response = anon.get(path).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "path {path}");
        assert_not_html(&response, &format!("API fallback {path}"));
        assert_error_envelope(
            &response,
            StatusCode::NOT_FOUND,
            "not_found",
            &format!("API fallback {path}"),
        );
    }

    app.shutdown().await;
}

// ===========================================================================
// 3. Auth hardening: setup lock, password policy, disabled accounts, headers
// ===========================================================================

#[tokio::test]
async fn auth_hardening_passwords_disabled_accounts_and_authorization() {
    let app = TestApp::new().await;
    let anon = app.client();

    // --- Setup lock + password/username policy before any account exists. ---
    for (label, body) in [
        (
            "short password",
            json!({"username": "admin", "password": "short"}),
        ),
        (
            "7-char password",
            json!({"username": "admin", "password": "1234567"}),
        ),
        (
            "blank password",
            json!({"username": "admin", "password": "        "}),
        ),
        (
            "invalid username",
            json!({"username": "bad name!", "password": "password123"}),
        ),
        (
            "oversized username",
            json!({"username": "a".repeat(40), "password": "password123"}),
        ),
    ] {
        let response = anon.post("/api/v1/auth/setup", Some(body)).await;
        assert_error_envelope(
            &response,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation_failed",
            &format!("setup policy: {label}"),
        );
    }
    assert_eq!(
        anon.get("/api/v1/auth/status").await.json_value()["needs_setup"],
        true,
        "rejected setup attempts must not create an account"
    );

    let admin = app.setup_admin("admin", "password123").await;
    let locked = anon
        .post(
            "/api/v1/auth/setup",
            Some(json!({"username": "sneaky", "password": "password456"})),
        )
        .await;
    assert_error_envelope(
        &locked,
        StatusCode::CONFLICT,
        "setup_completed",
        "setup lock after first admin",
    );

    // --- Password change policy: short/blank new password rejected, state kept. ---
    for (label, new_password) in [
        ("short", "short"),
        ("7 chars", "1234567"),
        ("blank", "        "),
    ] {
        let response = admin
            .post(
                "/api/v1/auth/password",
                Some(json!({"current_password": "password123", "new_password": new_password})),
            )
            .await;
        assert_error_envelope(
            &response,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation_failed",
            &format!("password policy ({label})"),
        );
    }
    let still_valid = admin.get("/api/v1/auth/me").await;
    assert_eq!(
        still_valid.status,
        StatusCode::OK,
        "session must survive rejected password changes"
    );
    let old_login = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "admin", "password": "password123"})),
        )
        .await;
    assert_eq!(
        old_login.status,
        StatusCode::OK,
        "rejected password change must not alter the stored password"
    );

    // --- Disabled account: cannot log in, existing sessions + keys invalidated. ---
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let (_, bob_key) = create_api_key(&bob, "bob-key", &["read:watch"]).await;
    let bob_bearer = app.client().with_bearer(&bob_key);
    assert_eq!(
        bob_bearer
            .get("/api/v1/search?space=watch&q=x")
            .await
            .status,
        StatusCode::OK,
        "member key must work before the account is disabled"
    );

    sqlx::query("UPDATE accounts SET disabled = 1 WHERE id = ?1")
        .bind(bob_id)
        .execute(app.state.db.library())
        .await
        .expect("disable bob");
    let login_disabled = anon
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "bobpassword1"})),
        )
        .await;
    assert_error_envelope(
        &login_disabled,
        StatusCode::FORBIDDEN,
        "account_disabled",
        "disabled account login",
    );
    assert_eq!(
        bob.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "existing session must be invalidated when the account is disabled"
    );
    assert_eq!(
        bob_bearer.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "API keys of a disabled account must be rejected"
    );
    assert_eq!(
        bob_bearer
            .get("/api/v1/search?space=watch&q=x")
            .await
            .status,
        StatusCode::UNAUTHORIZED,
        "disabled account keys must not read catalog data"
    );
    // Re-enable: the old session was invalidated, fresh login works again.
    sqlx::query("UPDATE accounts SET disabled = 0 WHERE id = ?1")
        .bind(bob_id)
        .execute(app.state.db.library())
        .await
        .expect("re-enable bob");
    assert_eq!(
        bob.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "the session invalidated while disabled must not come back"
    );
    let relogin = app.login("bob", "bobpassword1").await;
    assert_eq!(relogin.get("/api/v1/auth/me").await.status, StatusCode::OK);

    // --- Invalid/malformed Authorization never falls back to the cookie. ---
    let admin_token = admin.cookies.clone();
    let (session_token, csrf_token) = cookie_values(&admin_token);
    let forged = "vnd_forged-token-that-does-not-exist";
    let invalid_bearer_cases: [(&str, &str); 6] = [
        ("invalid vnd_ bearer", &format!("Bearer {forged}")),
        ("Basic scheme", "Basic YWRtaW46cGFzc3dvcmQxMjM="),
        ("empty Bearer", "Bearer"),
        ("lowercase bearer no token", "bearer"),
        ("Token scheme", "Token some-token"),
        ("empty header", ""),
    ];
    for (label, authorization) in invalid_bearer_cases {
        let response = raw_request(
            &app,
            "GET",
            "/api/v1/auth/me",
            &[("cookie", &admin.cookies), ("authorization", authorization)],
            None,
        )
        .await;
        assert_error_envelope(
            &response,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            &format!("invalid Authorization with valid cookie: {label}"),
        );
        let body = response.text();
        assert_no_secrets(
            &body,
            &[
                ("session token", &session_token),
                ("CSRF token", &csrf_token),
            ],
            &format!("invalid Authorization error body ({label})"),
        );
    }
    // The cookie still authenticates when no Authorization header is present.
    let with_cookie = raw_request(
        &app,
        "GET",
        "/api/v1/auth/me",
        &[("cookie", &admin.cookies)],
        None,
    )
    .await;
    assert_eq!(
        with_cookie.status,
        StatusCode::OK,
        "cookie-only auth must still work"
    );

    // Valid Bearer takes precedence over a valid admin cookie (no cookie
    // elevation of a limited key: scopes stay those of the key).
    let (_, limited_token) = create_api_key(&admin, "limited-admin-key", &["read:watch"]).await;
    let precedence = raw_request(
        &app,
        "GET",
        "/api/v1/auth/me",
        &[
            ("cookie", &admin.cookies),
            ("authorization", &format!("Bearer {limited_token}")),
        ],
        None,
    )
    .await;
    assert_eq!(precedence.status, StatusCode::OK);
    let me: Value = precedence.json();
    let scopes = me["scopes"].as_array().expect("scopes array");
    assert_eq!(
        scopes.len(),
        1,
        "Bearer scopes must not be merged with cookie scopes: {me}"
    );
    assert_eq!(scopes[0], "read:watch");
    assert!(!scopes.iter().any(|s| s == "*" || s == "admin"));

    // --- Wrong content types / malformed bodies → 4xx JSON envelope, no state. ---
    let raw_plain = raw_request(
        &app,
        "POST",
        "/api/v1/auth/login",
        &[("content-type", "text/plain")],
        Some(r#"{"username":"admin","password":"password123"}"#),
    )
    .await;
    assert!(
        raw_plain.status.is_client_error(),
        "text/plain body must be rejected, got {}",
        raw_plain.status
    );
    assert!(
        raw_plain.status == StatusCode::UNPROCESSABLE_ENTITY
            || raw_plain.status == StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "unexpected status for wrong content-type: {}",
        raw_plain.status
    );
    assert_not_html(&raw_plain, "wrong content-type login");
    assert_api_json_headers(&raw_plain, "wrong content-type login");
    assert!(raw_plain.error_code().is_some());

    let missing_ct = raw_request(
        &app,
        "POST",
        "/api/v1/collections",
        &[("cookie", &admin.cookies), ("x-csrf-token", &admin.csrf)],
        Some(r#"{"space":"watch","name":"no-content-type"}"#),
    )
    .await;
    assert!(
        missing_ct.status.is_client_error(),
        "missing content-type must be rejected, got {}",
        missing_ct.status
    );
    assert_not_html(&missing_ct, "missing content-type collection create");
    assert_api_json_headers(&missing_ct, "missing content-type collection create");
    assert_eq!(
        collection_count(&admin, "watch").await,
        0,
        "rejected content-type request must not create a collection"
    );

    // Unsupported methods on an existing API route return the standard JSON
    // `method_not_allowed` envelope (405) with security headers + no-store —
    // never an empty body, plain text or HTML. This covers the router's
    // method-not-allowed fallback as well as body-accepting handlers with a
    // wrong content type.
    for (method, path, body) in [
        ("PATCH", "/api/v1/collections/1", Some("plain text body")),
        ("PUT", "/api/v1/collections/1", Some("plain text body")),
        ("PATCH", "/api/v1/auth/me", Some("plain text body")),
        ("POST", "/api/v1/auth/me", None),
        ("DELETE", "/api/v1/health", None),
        ("PATCH", "/api/v1/health", Some("{}")),
    ] {
        let response = raw_request(
            &app,
            method,
            path,
            &[
                ("cookie", &admin.cookies),
                ("x-csrf-token", &admin.csrf),
                ("content-type", "text/plain"),
            ],
            body,
        )
        .await;
        let value = assert_error_envelope(
            &response,
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            &format!("{method} {path} unsupported method / wrong content-type"),
        );
        assert!(
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .is_some_and(|m| !m.is_empty()),
            "{method} {path}: 405 envelope needs a message"
        );
        assert_not_html(&response, &format!("{method} {path} unsupported method"));
    }
    // DELETE with a wrong content type still reaches the handler envelope.
    let delete_wrong_ct = raw_request(
        &app,
        "DELETE",
        "/api/v1/collections/99999",
        &[
            ("cookie", &admin.cookies),
            ("x-csrf-token", &admin.csrf),
            ("content-type", "text/plain"),
        ],
        Some("plain text body"),
    )
    .await;
    assert_error_envelope(
        &delete_wrong_ct,
        StatusCode::NOT_FOUND,
        "not_found",
        "DELETE nonexistent collection with text/plain",
    );

    app.shutdown().await;
}
