//! W5-C1 security & privacy regression suite — CSRF rejection.
//!
//! Every cookie-session mutation family must reject a missing, mismatched or
//! forged `X-CSRF-Token` with `401 invalid_csrf` **and** leave state unchanged;
//! a matching companion cookie alone never passes; Bearer API keys are exempt.
//!
//! Auth + shared collections live here; Watch/Read/Admin mutation families are
//! appended (or covered in `security_watch_read.rs` / `security_admin.rs`) once
//! those handlers are mounted.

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
use serde_json::json;

// ===========================================================================
// 2. CSRF rejection for cookie-session mutations
// ===========================================================================

#[tokio::test]
async fn csrf_rejects_auth_mutations_and_preserves_state() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // --- logout: rejected variants keep the session alive; valid one revokes. ---
    let admin_alt = app.login("admin", "password123").await;
    assert_csrf_rejected(
        &app,
        &admin_alt,
        "POST",
        "/api/v1/auth/logout",
        None,
        "logout",
    )
    .await;
    assert_eq!(
        admin_alt.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "rejected logout must not revoke the session"
    );
    let logged_out = admin_alt.post("/api/v1/auth/logout", None).await;
    assert_eq!(logged_out.status, StatusCode::OK);
    assert_eq!(
        app.client()
            .with_cookies(&admin_alt.cookies)
            .get("/api/v1/auth/me")
            .await
            .status,
        StatusCode::UNAUTHORIZED,
        "valid logout must revoke the session"
    );

    // --- password change: rejected variants leave the old password valid. ---
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let change_body = json!({
        "current_password": "bobpassword1",
        "new_password": "newbobpassword2",
    });
    assert_csrf_rejected(
        &app,
        &bob,
        "POST",
        "/api/v1/auth/password",
        Some(change_body.clone()),
        "password change",
    )
    .await;
    let old_still_works = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "bobpassword1"})),
        )
        .await;
    assert_eq!(
        old_still_works.status,
        StatusCode::OK,
        "rejected CSRF password change must not change the password"
    );
    // Valid change: old password stops working, new one logs in.
    let changed = bob.post("/api/v1/auth/password", Some(change_body)).await;
    assert_eq!(
        changed.status,
        StatusCode::OK,
        "valid password change: {} {}",
        changed.status,
        changed.text()
    );
    let old_login = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "bobpassword1"})),
        )
        .await;
    assert_eq!(old_login.status, StatusCode::UNAUTHORIZED);
    let bob_new = app.login("bob", "newbobpassword2").await;

    // --- sign-out-all: rejected variants keep both sessions alive. ---
    let bob_second = app.login("bob", "newbobpassword2").await;
    assert_csrf_rejected(
        &app,
        &bob_new,
        "POST",
        "/api/v1/auth/sign-out-all",
        None,
        "sign-out-all",
    )
    .await;
    assert_eq!(
        bob_new.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "rejected sign-out-all must keep the caller session"
    );
    assert_eq!(
        bob_second.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "rejected sign-out-all must keep other sessions"
    );
    let signed_out = bob_new.post("/api/v1/auth/sign-out-all", None).await;
    assert_eq!(signed_out.status, StatusCode::OK);
    let revoked = signed_out.json_value()["revoked"].as_u64().unwrap_or(0);
    assert!(
        revoked >= 2,
        "sign-out-all should revoke both bob sessions, got {revoked}"
    );
    for client in [&bob_new, &bob_second] {
        assert_eq!(
            client.get("/api/v1/auth/me").await.status,
            StatusCode::UNAUTHORIZED,
            "valid sign-out-all must revoke every session"
        );
    }

    // --- API-key create/delete: rejected variants never mint or revoke. ---
    let admin_id = admin.get("/api/v1/auth/me").await.json_value()["account"]["id"]
        .as_i64()
        .expect("admin id");
    let _ = admin_id;
    let key_body = json!({"name": "csrf-evil-key", "scopes": ["admin"]});
    assert_csrf_rejected(
        &app,
        &admin,
        "POST",
        "/api/v1/auth/api-keys",
        Some(key_body),
        "API key create",
    )
    .await;
    let listed = admin.get("/api/v1/auth/api-keys").await;
    assert_eq!(listed.status, StatusCode::OK);
    assert!(
        listed.json_value().as_array().is_some_and(Vec::is_empty),
        "rejected API-key creation must not mint a key: {}",
        listed.text()
    );
    let (key_id, token) = create_api_key(&admin, "csrf-ok-key", &["read:watch"]).await;
    assert_csrf_rejected(
        &app,
        &admin,
        "DELETE",
        &format!("/api/v1/auth/api-keys/{key_id}"),
        None,
        "API key delete",
    )
    .await;
    let listed = admin.get("/api/v1/auth/api-keys").await;
    assert_eq!(
        listed.json_value().as_array().map(Vec::len),
        Some(1),
        "rejected API-key deletion must keep the key: {}",
        listed.text()
    );
    let deleted = admin
        .delete(&format!("/api/v1/auth/api-keys/{key_id}"))
        .await;
    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(
        admin
            .get("/api/v1/auth/api-keys")
            .await
            .json_value()
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        app.client()
            .with_bearer(&token)
            .get("/api/v1/auth/me")
            .await
            .status,
        StatusCode::UNAUTHORIZED,
        "valid key deletion must revoke the token"
    );

    // --- session revoke: rejected variant keeps the other session alive. ---
    let admin_second = app.login("admin", "password123").await;
    let sessions = admin.get("/api/v1/auth/sessions").await.json_value();
    let other_id = sessions
        .as_array()
        .expect("sessions array")
        .iter()
        .find(|s| s["current"] == false)
        .and_then(|s| s["id"].as_i64())
        .expect("second admin session id");
    assert_csrf_rejected(
        &app,
        &admin,
        "DELETE",
        &format!("/api/v1/auth/sessions/{other_id}"),
        None,
        "session revoke",
    )
    .await;
    assert_eq!(
        admin_second.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "rejected session revoke must keep the target session"
    );
    let removed = admin
        .delete(&format!("/api/v1/auth/sessions/{other_id}"))
        .await;
    assert_eq!(removed.status, StatusCode::OK);
    assert_eq!(
        admin_second.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "valid session revoke must invalidate the target session"
    );
    assert_eq!(
        admin.get("/api/v1/auth/me").await.status,
        StatusCode::OK,
        "revoking another session must not affect the caller"
    );

    let _ = bob_id;
    app.shutdown().await;
}

#[tokio::test]
async fn csrf_rejects_collection_mutations_bearer_is_exempt() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let bob_id = app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;
    let library_id = app
        .insert_library("Security Films", "watch", "films", &watch_library_root())
        .await;
    app.grant_access(bob_id, library_id).await;
    let item_id = insert_watch_item(&app, library_id, "CSRF Test Film").await;

    // Create: rejected variants leave the account with no collections.
    let create_body = json!({"space": "watch", "name": "csrf-favorites"});
    assert_csrf_rejected(
        &app,
        &bob,
        "POST",
        "/api/v1/collections",
        Some(create_body),
        "collection create",
    )
    .await;
    assert_eq!(
        collection_count(&bob, "watch").await,
        0,
        "rejected collection create must not insert a row"
    );
    let collection_id = create_collection(&bob, "watch", "favorites").await;
    assert_eq!(collection_count(&bob, "watch").await, 1);

    // Add item: rejected variants leave the collection empty; valid adds it.
    let add_body = json!({"space": "watch", "entry_id": item_id});
    assert_csrf_rejected(
        &app,
        &bob,
        "POST",
        &format!("/api/v1/collections/{collection_id}/items"),
        Some(add_body),
        "collection add item",
    )
    .await;
    assert!(
        collection_entry_ids(&bob, collection_id).await.is_empty(),
        "rejected collection add must not insert an entry"
    );
    let added = bob
        .post(
            &format!("/api/v1/collections/{collection_id}/items"),
            Some(json!({"space": "watch", "entry_id": item_id})),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK, "valid add: {}", added.text());
    assert_eq!(
        collection_entry_ids(&bob, collection_id).await,
        vec![item_id],
        "valid add must persist the entry"
    );

    // Remove item: rejected variants keep it; valid removes it.
    assert_csrf_rejected(
        &app,
        &bob,
        "DELETE",
        &format!("/api/v1/collections/{collection_id}/items/{item_id}"),
        None,
        "collection remove item",
    )
    .await;
    assert_eq!(
        collection_entry_ids(&bob, collection_id).await,
        vec![item_id],
        "rejected collection remove must keep the entry"
    );
    let removed = bob
        .delete(&format!(
            "/api/v1/collections/{collection_id}/items/{item_id}"
        ))
        .await;
    assert_eq!(
        removed.status,
        StatusCode::OK,
        "valid remove: {}",
        removed.text()
    );
    assert!(
        collection_entry_ids(&bob, collection_id).await.is_empty(),
        "valid remove must delete the entry"
    );

    // Delete collection: rejected variants keep it; valid removes it.
    assert_csrf_rejected(
        &app,
        &bob,
        "DELETE",
        &format!("/api/v1/collections/{collection_id}"),
        None,
        "collection delete",
    )
    .await;
    assert_eq!(
        collection_count(&bob, "watch").await,
        1,
        "rejected collection delete must keep the collection"
    );
    let deleted = bob
        .delete(&format!("/api/v1/collections/{collection_id}"))
        .await;
    assert_eq!(
        deleted.status,
        StatusCode::OK,
        "valid delete: {}",
        deleted.text()
    );
    assert_eq!(collection_count(&bob, "watch").await, 0);

    // Bearer API keys with `write:progress` are exempt from CSRF (no header sent).
    let (_, write_token) = account_bearer(
        &app,
        "bob",
        "bobpassword1",
        "bob-write",
        &["write:progress"],
    )
    .await;
    let bearer = app.client().with_bearer(&write_token);
    assert!(
        bearer.csrf.is_empty(),
        "bearer client must carry no CSRF token"
    );
    let created = bearer
        .post(
            "/api/v1/collections",
            Some(json!({"space": "watch", "name": "bearer-collection"})),
        )
        .await;
    assert_eq!(
        created.status,
        StatusCode::OK,
        "Bearer mutation must not require CSRF: {} {}",
        created.status,
        created.text()
    );
    let bearer_collection = created.json_value()["id"].as_i64().expect("collection id");
    let added = bearer
        .post(
            &format!("/api/v1/collections/{bearer_collection}/items"),
            Some(json!({"space": "watch", "entry_id": item_id})),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK, "Bearer add: {}", added.text());
    assert_eq!(
        collection_entry_ids(&bearer, bearer_collection).await,
        vec![item_id]
    );

    // A wrong CSRF header must not break Bearer auth either (Bearer is exempt,
    // and the session is not consulted when Authorization is present).
    let bearer_with_stale_csrf = raw_request(
        &app,
        "POST",
        "/api/v1/collections",
        &[
            ("authorization", &format!("Bearer {write_token}")),
            ("x-csrf-token", "stale-csrf-token"),
            (
                "cookie",
                &format!(
                    "vundabar_session={}; vundabar_csrf=stale-csrf-token",
                    "deadbeef"
                ),
            ),
            ("content-type", "application/json"),
        ],
        Some(r#"{"space":"watch","name":"bearer-stale-csrf"}"#),
    )
    .await;
    assert_eq!(
        bearer_with_stale_csrf.status,
        StatusCode::OK,
        "Bearer mutation must succeed despite unrelated stale cookie/CSRF: {}",
        bearer_with_stale_csrf.text()
    );

    let _ = admin;
    app.shutdown().await;
}
