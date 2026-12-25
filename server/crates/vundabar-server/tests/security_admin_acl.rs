//! W5-C1 security & privacy regression suite — admin-driven ACL grants.
//!
//! Exercises the operator path end-to-end: `/api/v1/admin/libraries` creates a
//! Watch and a Read library, `/api/v1/admin/users` creates a member granted
//! exactly one library, and `PATCH /api/v1/admin/users/{id}` grants/revokes
//! library access and credentials. The member sees only granted libraries in
//! `/watch/libraries` and `/read/libraries`; direct URL guessing of an
//! ungranted library is denied; revoked sessions/API keys stop working
//! immediately; deleted accounts lose everything. Admin-created user password
//! policy is asserted too.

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

#[tokio::test]
async fn admin_creates_library_and_grants_member_access_then_revokes() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // --- Operator path: create Watch + Read libraries through the Admin API. ---
    let watch_lib = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": "Admin Watch",
                "space": "watch",
                "kind": "films",
                "root_path": watch_library_root(),
            })),
        )
        .await;
    assert_eq!(
        watch_lib.status,
        StatusCode::OK,
        "create watch library: {} {}",
        watch_lib.status,
        watch_lib.text()
    );
    let watch_lib_id = watch_lib.json_value()["id"].as_i64().expect("watch lib id");
    let read_lib = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": "Admin Read",
                "space": "read",
                "kind": "manga",
                "root_path": read_manga_root(),
            })),
        )
        .await;
    assert_eq!(
        read_lib.status,
        StatusCode::OK,
        "create read library: {} {}",
        read_lib.status,
        read_lib.text()
    );
    let read_lib_id = read_lib.json_value()["id"].as_i64().expect("read lib id");

    // --- Create a member granted exactly one Watch library (none Read). ---
    let created = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": "dave",
                "password": "davepassword1",
                "role": "member",
                "library_ids": [watch_lib_id],
            })),
        )
        .await;
    assert_eq!(
        created.status,
        StatusCode::OK,
        "create dave: {} {}",
        created.status,
        created.text()
    );
    let dave_json: Value = created.json();
    let dave_id = dave_json["id"].as_i64().expect("dave id");
    assert_eq!(dave_json["role"], "member");
    assert_eq!(dave_json["library_ids"], json!([watch_lib_id]));

    let dave = app.login("dave", "davepassword1").await;

    // dave sees only the granted Watch library and no Read libraries.
    let dave_watch_libs: Vec<Value> = dave.get("/api/v1/watch/libraries").await.json();
    let dave_watch_ids: Vec<i64> = dave_watch_libs
        .iter()
        .filter_map(|lib| lib["id"].as_i64())
        .collect();
    assert_eq!(
        dave_watch_ids,
        vec![watch_lib_id],
        "member must see only the granted Watch library"
    );
    let dave_read_libs: Vec<Value> = dave.get("/api/v1/read/libraries").await.json();
    assert!(
        dave_read_libs.is_empty(),
        "member with no Read grant must see no Read libraries: {dave_read_libs:?}"
    );
    // Direct URL guessing of the ungranted Read library is denied.
    let guessed_read = dave
        .get(&format!("/api/v1/read/libraries/{read_lib_id}/works"))
        .await;
    assert!(
        matches!(
            guessed_read.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "ungranted Read library must not be readable, got {}",
        guessed_read.status
    );
    // Admin still sees both.
    let admin_libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert_eq!(admin_libs.len(), 2);

    // --- Grant both libraries via PATCH /admin/users/{id}. ---
    let granted = admin
        .patch(
            &format!("/api/v1/admin/users/{dave_id}"),
            Some(json!({"library_ids": [watch_lib_id, read_lib_id]})),
        )
        .await;
    assert_eq!(granted.status, StatusCode::OK, "grant: {}", granted.text());
    let dave_read_libs: Vec<Value> = dave.get("/api/v1/read/libraries").await.json();
    assert_eq!(
        dave_read_libs
            .iter()
            .filter_map(|lib| lib["id"].as_i64())
            .collect::<Vec<_>>(),
        vec![read_lib_id],
        "PATCH library_ids must grant Read access immediately"
    );

    // --- Revoke the Watch grant: the same session loses access immediately. ---
    let revoked = admin
        .patch(
            &format!("/api/v1/admin/users/{dave_id}"),
            Some(json!({"library_ids": [read_lib_id]})),
        )
        .await;
    assert_eq!(revoked.status, StatusCode::OK);
    let dave_watch_libs: Vec<Value> = dave.get("/api/v1/watch/libraries").await.json();
    assert!(
        dave_watch_libs.is_empty(),
        "revoked Watch grant must disappear from /watch/libraries: {dave_watch_libs:?}"
    );
    let guessed_watch = dave
        .get(&format!("/api/v1/watch/libraries/{watch_lib_id}/items"))
        .await;
    assert!(
        matches!(
            guessed_watch.status,
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ),
        "revoked Watch library must not be readable, got {}",
        guessed_watch.status
    );

    // --- revoke_credentials: sessions + API keys are invalidated together. ---
    let dave_session = app.login("dave", "davepassword1").await;
    let (_, dave_key) = create_api_key(&dave_session, "dave-key", &["read:read"]).await;
    let dave_bearer = app.client().with_bearer(&dave_key);
    assert_eq!(
        dave_bearer.get("/api/v1/read/libraries").await.status,
        StatusCode::OK,
        "dave's key works before credential revocation"
    );
    let revoked_creds = admin
        .patch(
            &format!("/api/v1/admin/users/{dave_id}"),
            Some(json!({"revoke_credentials": true})),
        )
        .await;
    assert_eq!(
        revoked_creds.status,
        StatusCode::OK,
        "revoke_credentials: {} {}",
        revoked_creds.status,
        revoked_creds.text()
    );
    assert_eq!(
        dave_session.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "revoke_credentials must revoke sessions"
    );
    assert_eq!(
        dave_bearer.get("/api/v1/read/libraries").await.status,
        StatusCode::UNAUTHORIZED,
        "revoke_credentials must revoke API keys"
    );
    assert_eq!(
        dave_bearer.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );

    // --- Delete the member: sessions, keys and access vanish. ---
    let fresh_dave = app.login("dave", "davepassword1").await;
    let deleted = admin
        .delete(&format!("/api/v1/admin/users/{dave_id}"))
        .await;
    assert_eq!(
        deleted.status,
        StatusCode::OK,
        "delete dave: {}",
        deleted.text()
    );
    assert_eq!(
        fresh_dave.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "deleting an account must invalidate its sessions"
    );
    let login_deleted = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "dave", "password": "davepassword1"})),
        )
        .await;
    assert_error_envelope(
        &login_deleted,
        StatusCode::UNAUTHORIZED,
        "invalid_credentials",
        "deleted account login",
    );
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    assert!(users.iter().all(|u| u["username"] != "dave"));

    // --- Admin-created user password policy: short/blank password rejected. ---
    let too_long = "x".repeat(300);
    for (label, password) in [
        ("short", "short"),
        ("7 chars", "1234567"),
        ("blank", "        "),
        ("too long", too_long.as_str()),
    ] {
        let response = admin
            .post(
                "/api/v1/admin/users",
                Some(json!({"username": "weak-user", "password": password, "role": "member"})),
            )
            .await;
        assert_error_envelope(
            &response,
            StatusCode::UNPROCESSABLE_ENTITY,
            "validation_failed",
            &format!("admin user create password policy ({label})"),
        );
        assert!(
            !response.text().contains(password),
            "password policy error must not echo the submitted password"
        );
    }
    // Duplicate username is a conflict, not a 500/leak.
    let dup = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "admin", "password": "anotherpassword1", "role": "member"})),
        )
        .await;
    assert!(
        dup.status == StatusCode::CONFLICT || dup.status == StatusCode::UNPROCESSABLE_ENTITY,
        "duplicate username must be 409/422, got {}: {}",
        dup.status,
        dup.text()
    );
    assert_not_html(&dup, "duplicate username");
    assert_api_json_headers(&dup, "duplicate username");

    app.shutdown().await;
}
