//! W5-C1 security & privacy regression suite — API-key scope enforcement.
//!
//! Keys are minted through the session+CSRF API exactly like a real client and
//! then used as `Authorization: Bearer vnd_...` (no CSRF header, no cookie).
//! The matrix below proves every scope is enforced on the stable core routes
//! (space-scoped search, shared collections, auth self-service) and that
//! read-only keys cannot mutate state or mint/revoke keys. Watch/Read catalog
//! GET scopes and the Admin route matrix are asserted in
//! `security_watch_read.rs` / `security_admin.rs` with the same key helpers.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestResponse};
use security_support::*;
use serde_json::{Value, json};

async fn search_as(app: &TestApp, token: &str, space: &str) -> TestResponse {
    app.client()
        .with_bearer(token)
        .get(&format!("/api/v1/search?space={space}&q=security"))
        .await
}

async fn create_collection_as(app: &TestApp, token: &str, name: &str) -> TestResponse {
    app.client()
        .with_bearer(token)
        .post(
            "/api/v1/collections",
            Some(json!({"space": "watch", "name": name})),
        )
        .await
}

fn assert_scope_denied(response: &TestResponse, required_scope: &str, label: &str) -> Value {
    let value = assert_error_envelope(response, StatusCode::FORBIDDEN, "forbidden", label);
    assert_eq!(
        value
            .pointer("/error/details/required_scope")
            .and_then(Value::as_str),
        Some(required_scope),
        "{label}: forbidden envelope must name the missing scope"
    );
    value
}

#[tokio::test]
async fn api_key_scope_matrix_is_enforced_on_search_collections_and_auth() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    // --- Mint scoped keys (session + CSRF) for both accounts. ---
    let (_, admin_rw) = create_api_key(&admin, "admin-read-watch", &["read:watch"]).await;
    let (_, admin_rr) = create_api_key(&admin, "admin-read-read", &["read:read"]).await;
    let (_, admin_both) =
        create_api_key(&admin, "admin-both-read", &["read:watch", "read:read"]).await;
    let (_, admin_wp) = create_api_key(&admin, "admin-write-progress", &["write:progress"]).await;
    let (_, admin_only) = create_api_key(&admin, "admin-scope-only", &["admin"]).await;
    let (_, bob_rw) = create_api_key(&bob, "bob-read-watch", &["read:watch"]).await;
    let (_, bob_rr) = create_api_key(&bob, "bob-read-read", &["read:read"]).await;
    let (_, bob_wp) = create_api_key(&bob, "bob-write-progress", &["write:progress"]).await;
    let (_, bob_admin_scope) = create_api_key(&bob, "bob-admin-scope", &["admin"]).await;

    // ------------------------------------------------------------------
    // read:watch — watch reads only.
    // ------------------------------------------------------------------
    assert_eq!(
        search_as(&app, &admin_rw, "watch").await.status,
        StatusCode::OK,
        "read:watch key must read the watch search space"
    );
    assert_scope_denied(
        &search_as(&app, &admin_rw, "read").await,
        "read:read",
        "read:watch key -> read search",
    );
    assert_scope_denied(
        &create_collection_as(&app, &admin_rw, "rw-mutation").await,
        "write:progress",
        "read:watch key -> collection create",
    );
    // Read-only key cannot mint keys (browser session required, even for admin).
    let mint = app
        .client()
        .with_bearer(&admin_rw)
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "escalate", "scopes": ["admin"]})),
        )
        .await;
    assert_error_envelope(
        &mint,
        StatusCode::FORBIDDEN,
        "forbidden",
        "read:watch key -> create API key",
    );
    assert!(
        mint.text().to_ascii_lowercase().contains("browser session"),
        "key management must explain that a browser session is required: {}",
        mint.text()
    );
    // ... and cannot revoke keys either.
    let listed = admin.get("/api/v1/auth/api-keys").await.json_value();
    let some_key_id = listed
        .as_array()
        .and_then(|keys| keys.first())
        .and_then(|key| key["id"].as_i64())
        .expect("at least one key exists");
    let revoke = app
        .client()
        .with_bearer(&admin_rw)
        .delete(&format!("/api/v1/auth/api-keys/{some_key_id}"))
        .await;
    assert_error_envelope(
        &revoke,
        StatusCode::FORBIDDEN,
        "forbidden",
        "read:watch key -> revoke API key",
    );

    // ------------------------------------------------------------------
    // read:read — read reads only.
    // ------------------------------------------------------------------
    assert_eq!(
        search_as(&app, &admin_rr, "read").await.status,
        StatusCode::OK,
        "read:read key must read the read search space"
    );
    assert_scope_denied(
        &search_as(&app, &admin_rr, "watch").await,
        "read:watch",
        "read:read key -> watch search",
    );
    assert_scope_denied(
        &create_collection_as(&app, &admin_rr, "rr-mutation").await,
        "write:progress",
        "read:read key -> collection create",
    );

    // ------------------------------------------------------------------
    // read:watch + read:read — both spaces, still no mutations.
    // ------------------------------------------------------------------
    assert_eq!(
        search_as(&app, &admin_both, "watch").await.status,
        StatusCode::OK
    );
    assert_eq!(
        search_as(&app, &admin_both, "read").await.status,
        StatusCode::OK
    );
    assert_scope_denied(
        &create_collection_as(&app, &admin_both, "both-mutation").await,
        "write:progress",
        "read:watch+read:read key -> collection create",
    );

    // ------------------------------------------------------------------
    // write:progress — mutations only; no catalog reads at all.
    // ------------------------------------------------------------------
    assert_scope_denied(
        &search_as(&app, &admin_wp, "watch").await,
        "read:watch",
        "write:progress key -> watch search",
    );
    assert_scope_denied(
        &search_as(&app, &admin_wp, "read").await,
        "read:read",
        "write:progress key -> read search",
    );
    let created = create_collection_as(&app, &admin_wp, "wp-collection").await;
    assert_eq!(
        created.status,
        StatusCode::OK,
        "write:progress key may mutate user state: {} {}",
        created.status,
        created.text()
    );
    let collection_id = created.json_value()["id"].as_i64().expect("collection id");
    let deleted = app
        .client()
        .with_bearer(&admin_wp)
        .delete(&format!("/api/v1/collections/{collection_id}"))
        .await;
    assert_eq!(
        deleted.status,
        StatusCode::OK,
        "write:progress key may delete its own collection: {}",
        deleted.text()
    );

    // ------------------------------------------------------------------
    // admin (scope only) — does NOT imply catalog/write scopes or role.
    // ------------------------------------------------------------------
    let me = app
        .client()
        .with_bearer(&admin_only)
        .get("/api/v1/auth/me")
        .await;
    assert_eq!(me.status, StatusCode::OK);
    let me_json: Value = me.json();
    assert_eq!(me_json["account"]["role"], "admin");
    let scopes = me_json["scopes"].as_array().expect("scopes array");
    assert_eq!(
        scopes.len(),
        1,
        "admin key must expose exactly its scopes: {me_json}"
    );
    assert_eq!(scopes[0], "admin");
    assert_scope_denied(
        &search_as(&app, &admin_only, "watch").await,
        "read:watch",
        "admin-scope-only key -> watch search",
    );
    assert_scope_denied(
        &search_as(&app, &admin_only, "read").await,
        "read:read",
        "admin-scope-only key -> read search",
    );
    assert_scope_denied(
        &create_collection_as(&app, &admin_only, "admin-scope-mutation").await,
        "write:progress",
        "admin-scope-only key -> collection create",
    );

    // ------------------------------------------------------------------
    // Member keys: scopes are enforced identically; `admin` scope alone
    // grants nothing until the Admin route matrix (role check) is asserted in
    // `security_admin.rs`.
    // ------------------------------------------------------------------
    assert_eq!(
        search_as(&app, &bob_rr, "read").await.status,
        StatusCode::OK,
        "member read:read key reads the read space"
    );
    assert_scope_denied(
        &search_as(&app, &bob_rr, "watch").await,
        "read:watch",
        "member read:read key -> watch search",
    );
    assert_scope_denied(
        &search_as(&app, &bob_rw, "read").await,
        "read:read",
        "member read:watch key -> read search",
    );
    let bob_created = create_collection_as(&app, &bob_wp, "bob-wp-collection").await;
    assert_eq!(
        bob_created.status,
        StatusCode::OK,
        "member write:progress key may mutate own state: {} {}",
        bob_created.status,
        bob_created.text()
    );
    let bob_admin_me = app
        .client()
        .with_bearer(&bob_admin_scope)
        .get("/api/v1/auth/me")
        .await;
    assert_eq!(bob_admin_me.status, StatusCode::OK);
    let bob_admin_json: Value = bob_admin_me.json();
    assert_eq!(bob_admin_json["account"]["role"], "member");
    assert_eq!(
        bob_admin_json["scopes"],
        json!(["admin"]),
        "member-minted admin-scope key reports only its explicit scopes"
    );
    assert_scope_denied(
        &search_as(&app, &bob_admin_scope, "watch").await,
        "read:watch",
        "member admin-scope key -> watch search",
    );
    assert_scope_denied(
        &create_collection_as(&app, &bob_admin_scope, "bob-admin-mutation").await,
        "write:progress",
        "member admin-scope key -> collection create",
    );

    app.shutdown().await;
}

#[tokio::test]
async fn revoked_and_forged_keys_are_rejected_and_keys_are_owner_scoped() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    // --- Revocation takes effect immediately on every route class. ---
    let (key_id, token) = create_api_key(&bob, "revoke-me", &["read:read", "write:progress"]).await;
    let bearer = app.client().with_bearer(&token);
    assert_eq!(
        search_as(&app, &token, "read").await.status,
        StatusCode::OK,
        "key works before revocation"
    );
    let revoke = bob.delete(&format!("/api/v1/auth/api-keys/{key_id}")).await;
    assert_eq!(revoke.status, StatusCode::OK, "revoke: {}", revoke.text());
    for (label, response) in [
        ("search read", search_as(&app, &token, "read").await),
        ("auth/me", bearer.get("/api/v1/auth/me").await),
        (
            "collection create",
            bearer
                .post(
                    "/api/v1/collections",
                    Some(json!({"space": "read", "name": "after-revoke"})),
                )
                .await,
        ),
    ] {
        assert_error_envelope(
            &response,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            &format!("revoked key -> {label}"),
        );
    }

    // --- Keys are owner-scoped: bob cannot revoke an admin key by id. ---
    let (admin_key_id, admin_token) = create_api_key(&admin, "admin-key", &["read:watch"]).await;
    let cross_revoke = bob
        .delete(&format!("/api/v1/auth/api-keys/{admin_key_id}"))
        .await;
    assert_error_envelope(
        &cross_revoke,
        StatusCode::NOT_FOUND,
        "not_found",
        "cross-account key revocation must not reveal or delete the key",
    );
    assert_eq!(
        search_as(&app, &admin_token, "watch").await.status,
        StatusCode::OK,
        "another account's failed revocation must not affect the key"
    );

    // --- Forged / malformed Bearer tokens are always 401 with the envelope. ---
    for token in [
        "vnd_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "not-even-a-key",
        "vnd_",
        "vnd_short",
    ] {
        let response = app
            .client()
            .with_bearer(token)
            .get("/api/v1/search?space=watch&q=x")
            .await;
        assert_error_envelope(
            &response,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            &format!("forged bearer `{token}`"),
        );
    }

    // A key whose account is disabled fails closed; covered in
    // `security_suite.rs::auth_hardening_passwords_disabled_accounts_and_authorization`.
    app.shutdown().await;
}
