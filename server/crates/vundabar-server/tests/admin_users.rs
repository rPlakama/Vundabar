//! Admin user/role/ACL/session/API-key integration tests (W4-S2): create/update/
//! delete users, password reset (login with new password, old rejected),
//! per-library grants + access matrix, credential revocation, self-protection
//! guards and the last-active-admin lockout guard, admin session revocation and
//! any-key API-key revocation, plus "activity never contains secrets".

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};

fn lib_dir(app: &TestApp, name: &str) -> PathBuf {
    let dir = app.dir.path().join("media").join(name);
    std::fs::create_dir_all(&dir).expect("create library temp dir");
    dir
}

async fn create_library(
    admin: &TestClient,
    name: &str,
    space: &str,
    kind: &str,
    root: &Path,
) -> i64 {
    let response = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": name,
                "space": space,
                "kind": kind,
                "root_path": root.to_string_lossy(),
            })),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.json::<Value>()["id"].as_i64().expect("library id")
}

async fn create_user(
    admin: &TestClient,
    username: &str,
    password: &str,
    role: &str,
    library_ids: Value,
) -> Value {
    let response = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": username,
                "password": password,
                "role": role,
                "library_ids": library_ids,
            })),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "create user '{username}': {} {}",
        response.status,
        response.text()
    );
    response.json()
}

fn details(response: &TestResponse) -> Value {
    let body: Value = response.json();
    body.pointer("/error/details")
        .cloned()
        .unwrap_or(Value::Null)
}

fn user_by_name<'a>(users: &'a [Value], username: &str) -> &'a Value {
    users
        .iter()
        .find(|user| user["username"] == username)
        .expect("user present")
}

#[tokio::test]
async fn user_management_guards_acl_matrix_and_credentials() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let watch_id = create_library(&admin, "Films", "watch", "films", &lib_dir(&app, "w")).await;
    let read_id = create_library(&admin, "Manga", "read", "manga", &lib_dir(&app, "r")).await;
    let sorted_grants = {
        let mut ids = vec![watch_id, read_id];
        ids.sort_unstable();
        ids
    };

    // Create member with explicit grants.
    let bob = create_user(
        &admin,
        "bob",
        "memberpass1",
        "member",
        json!([watch_id, read_id]),
    )
    .await;
    let bob_id = bob["id"].as_i64().expect("bob id");
    assert_eq!(bob["username"], "bob");
    assert_eq!(bob["role"], "member");
    assert_eq!(bob["disabled"], false);
    assert_eq!(bob["library_ids"], json!(sorted_grants));
    assert_eq!(bob["active_sessions"], 0);
    assert_eq!(bob["api_keys"], 0);

    // Create validation.
    let r = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "BOB", "password": "memberpass1", "role": "member"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "bad name", "password": "memberpass1"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "shorty", "password": "short"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "ghost", "password": "memberpass1", "library_ids": [999999]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["missing_library_ids"], json!([999999]));
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    assert_eq!(users.len(), 2, "rejected creates must not persist accounts");

    // Member cannot call admin user routes.
    let bob_client = app.login("bob", "memberpass1").await;
    let r = bob_client.get("/api/v1/admin/users").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Access matrix: libraries + role=member rows only, with grants.
    let matrix: Value = admin.get("/api/v1/admin/access-matrix").await.json();
    assert_eq!(matrix["libraries"].as_array().expect("libs").len(), 2);
    let members = matrix["members"].as_array().expect("members");
    assert_eq!(members.len(), 1, "admins are not matrix rows: {members:?}");
    assert_eq!(members[0]["username"], "bob");
    assert_eq!(members[0]["library_ids"], json!(sorted_grants));

    // PATCH: replace grants, validate unknown ids, promote/demote.
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"library_ids": [read_id]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.json::<Value>()["library_ids"], json!([read_id]));
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"library_ids": [read_id, 999999]})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["missing_library_ids"], json!([999999]));
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    assert_eq!(user_by_name(&users, "bob")["library_ids"], json!([read_id]));
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"role": "admin"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["role"], "admin");
    let matrix: Value = admin.get("/api/v1/admin/access-matrix").await.json();
    assert!(
        matrix["members"].as_array().expect("members").is_empty(),
        "promoted admin leaves the member matrix"
    );
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"role": "member"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["role"], "member");

    // Password reset: old password rejected, new one works.
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"password": "brandnewpass1"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let old_login = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "memberpass1"})),
        )
        .await;
    assert_eq!(old_login.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        old_login.error_code().as_deref(),
        Some("invalid_credentials")
    );
    let bob_client = app.login("bob", "brandnewpass1").await;

    // Credentials revocation: sessions + API keys for that user.
    let key: Value = bob_client
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "bob-key", "scopes": ["read:watch"]})),
        )
        .await
        .json();
    let bob_token = key["token"].as_str().expect("bob token").to_owned();
    let bob_key_id = key["key"]["id"].as_i64().expect("bob key id");
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    assert!(
        user_by_name(&users, "bob")["active_sessions"]
            .as_i64()
            .unwrap_or(0)
            >= 1
    );
    assert_eq!(user_by_name(&users, "bob")["api_keys"], 1);
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"revoke_credentials": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let after: Value = r.json();
    assert_eq!(after["active_sessions"], 0);
    assert_eq!(after["api_keys"], 0);
    let r = bob_client.get("/api/v1/auth/me").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "revoked session cookie");
    let r = app
        .client()
        .with_bearer(&bob_token)
        .get("/api/v1/auth/me")
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "revoked API key");
    let sessions: Value = admin.get("/api/v1/admin/sessions").await.json();
    assert!(
        sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|session| session["account_id"] != bob_id)
    );
    let keys: Value = admin.get("/api/v1/admin/api-keys").await.json();
    assert!(
        keys.as_array()
            .expect("keys")
            .iter()
            .all(|key| key["id"] != bob_key_id)
    );

    // Disable → session invalidated + login blocked; re-enable restores access.
    let bob_client = app.login("bob", "brandnewpass1").await;
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["disabled"], true);
    assert_eq!(
        bob_client.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    let blocked = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "brandnewpass1"})),
        )
        .await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(blocked.error_code().as_deref(), Some("account_disabled"));
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{bob_id}"),
            Some(json!({"disabled": false})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let bob_client = app.login("bob", "brandnewpass1").await;

    // Bodyless PATCH is a no-op (optional-body extractor), not a 422.
    let r = admin
        .patch(&format!("/api/v1/admin/users/{bob_id}"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "bodyless PATCH: {}", r.text());
    assert_eq!(r.json::<Value>()["username"], "bob");

    // Self-protection guards for the acting admin.
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    let admin_id = user_by_name(&users, "admin")["id"]
        .as_i64()
        .expect("admin id");
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_disable_forbidden");
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"role": "member"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_demote_forbidden");
    let r = admin
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"password": "selfchange1"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_password_forbidden");
    let r = admin
        .delete(&format!("/api/v1/admin/users/{admin_id}"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_delete_forbidden");
    let r = admin
        .patch(
            "/api/v1/admin/users/999999",
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin.delete("/api/v1/admin/users/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Second admin: two active admins allow disabling the other; the survivor
    // still cannot disable/demote/delete themselves (last-admin lockout guard).
    let admin2 = create_user(&admin, "admin2", "adminpass22", "admin", json!([])).await;
    let admin2_id = admin2["id"].as_i64().expect("admin2 id");
    let admin2_client = app.login("admin2", "adminpass22").await;
    let r = admin2_client
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "second admin may disable the first: {}",
        r.text()
    );
    assert_eq!(r.json::<Value>()["disabled"], true);
    assert_eq!(
        admin.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "disabled admin's session is invalidated"
    );
    let r = admin2_client
        .patch(
            &format!("/api/v1/admin/users/{admin2_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_disable_forbidden");
    let r = admin2_client
        .patch(
            &format!("/api/v1/admin/users/{admin2_id}"),
            Some(json!({"role": "member"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_demote_forbidden");
    let r = admin2_client
        .delete(&format!("/api/v1/admin/users/{admin2_id}"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["reason"], "self_delete_forbidden");
    // Re-enable + demote the first admin, then delete the former admin.
    let r = admin2_client
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"disabled": false, "role": "member"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let demoted: Value = r.json();
    assert_eq!(demoted["role"], "member");
    assert_eq!(demoted["disabled"], false);
    let r = admin2_client
        .delete(&format!("/api/v1/admin/users/{admin_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = admin2_client
        .delete(&format!("/api/v1/admin/users/{admin_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Delete member: cascade + login stops working + activity recorded.
    let r = admin2_client
        .delete(&format!("/api/v1/admin/users/{bob_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let r = admin2_client
        .delete(&format!("/api/v1/admin/users/{bob_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let gone = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "bob", "password": "brandnewpass1"})),
        )
        .await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);
    let _ = bob_client;
    let users: Vec<Value> = admin2_client.get("/api/v1/admin/users").await.json();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0]["username"], "admin2");
    let matrix: Value = admin2_client
        .get("/api/v1/admin/access-matrix")
        .await
        .json();
    assert!(matrix["members"].as_array().expect("members").is_empty());

    // Activity: user lifecycle logged, no secrets ever stored.
    let activity: Value = admin2_client
        .get("/api/v1/admin/activity?kind=admin.user&limit=100")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(entries.iter().any(|e| e["kind"] == "admin.user_created"));
    assert!(
        entries
            .iter()
            .any(|e| e["kind"] == "admin.user_password_reset")
    );
    assert!(entries.iter().any(|e| e["kind"] == "admin.user_deleted"));
    let creds: Value = admin2_client
        .get("/api/v1/admin/activity?kind=credentials&limit=50")
        .await
        .json();
    let cred_entries = creds["entries"].as_array().expect("entries");
    assert!(
        cred_entries
            .iter()
            .any(|e| e["kind"] == "admin.credentials_revoked"
                && e["message"].as_str().unwrap_or("").contains("revoked"))
    );
    for entry in entries.iter().chain(cred_entries.iter()) {
        let message = entry["message"].as_str().unwrap_or("");
        for secret in ["memberpass1", "brandnewpass1", "adminpass22", "vnd_"] {
            assert!(
                !message.contains(secret),
                "activity leaked {secret}: {message}"
            );
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn session_and_api_key_admin_revocation() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let bob = create_user(&admin, "bob", "memberpass1", "member", json!([])).await;
    let bob_id = bob["id"].as_i64().expect("bob id");
    let bob_client = app.login("bob", "memberpass1").await;
    let key: Value = bob_client
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "bob-key", "scopes": ["read:watch"]})),
        )
        .await
        .json();
    let bob_token = key["token"].as_str().expect("token").to_owned();
    let bob_key_id = key["key"]["id"].as_i64().expect("key id");

    // Sessions listing includes the admin's and bob's active sessions.
    let sessions: Value = admin.get("/api/v1/admin/sessions").await.json();
    let list = sessions["sessions"].as_array().expect("sessions");
    let bob_session_id = list
        .iter()
        .find(|session| session["account_id"] == bob_id)
        .and_then(|session| session["id"].as_i64())
        .expect("bob session listed");
    assert!(
        list.iter().any(|session| session["username"] == "admin"),
        "admin session listed"
    );
    assert!(list.iter().all(|session| session["current"] == false));

    // Revoke bob's session by id (admin action).
    let r = admin
        .delete(&format!("/api/v1/admin/sessions/{bob_session_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["ok"], true);
    assert_eq!(
        bob_client.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED
    );
    let sessions: Value = admin.get("/api/v1/admin/sessions").await.json();
    assert!(
        sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|session| session["id"] != bob_session_id)
    );
    let r = admin
        .delete(&format!("/api/v1/admin/sessions/{bob_session_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin.delete("/api/v1/admin/sessions/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Admin API-key listing + revocation of any key.
    let keys: Value = admin.get("/api/v1/admin/api-keys").await.json();
    let listed = keys
        .as_array()
        .expect("keys")
        .iter()
        .find(|key| key["id"] == bob_key_id)
        .expect("bob key listed");
    assert_eq!(listed["username"], "bob");
    assert_eq!(listed["scopes"], json!(["read:watch"]));
    assert!(listed.get("token").is_none() && listed.get("token_hash").is_none());
    assert_eq!(
        app.client()
            .with_bearer(&bob_token)
            .get("/api/v1/auth/me")
            .await
            .status,
        StatusCode::OK
    );
    let r = admin
        .delete(&format!("/api/v1/admin/api-keys/{bob_key_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["ok"], true);
    assert_eq!(
        app.client()
            .with_bearer(&bob_token)
            .get("/api/v1/auth/me")
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let r = admin
        .delete(&format!("/api/v1/admin/api-keys/{bob_key_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin.delete("/api/v1/admin/api-keys/999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=revoked&limit=50")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(entries.iter().any(|e| e["kind"] == "admin.session_revoked"));
    assert!(entries.iter().any(|e| e["kind"] == "admin.api_key_revoked"));
    app.shutdown().await;
}
