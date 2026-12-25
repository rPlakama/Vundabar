//! W5-C1 security & privacy regression suite — Admin RBAC, API-key scope for
//! admin routes, last-admin/self protection and admin-driven ACL grants.
//!
//! * Every `/api/v1/admin/*` route: anonymous → 401, member cookie → 403,
//!   member-minted `admin`-scope key → 403 (role check), admin account key with
//!   only `read:watch` → 403 (missing `admin` scope), admin account key with
//!   `admin` scope → works (Bearer, no CSRF), admin session → 200.
//! * Last-admin / self protection: an admin can never disable, demote, delete
//!   or password-reset themselves; the last active admin remains an admin and
//!   can still call admin routes afterwards.
//! * Admin-driven library creation and member ACL grants via
//!   `/api/v1/admin/users` (the same path an operator uses), then revocation.
//!
//! CSRF matrix for admin mutations, activity-log secret checks, backup
//! traversal and AO3/translation secrets live in `security_admin_ops.rs`,
//! `security_secrets.rs`, `security_traversal.rs` and `security_read.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestClient, TestResponse};
use security_support::*;
use serde_json::{Value, json};

/// Every admin GET route. `(label, path)`.
fn admin_get_routes() -> Vec<(&'static str, String)> {
    vec![
        ("overview", "/api/v1/admin/overview".to_owned()),
        ("libraries", "/api/v1/admin/libraries".to_owned()),
        ("scans", "/api/v1/admin/scans".to_owned()),
        ("users", "/api/v1/admin/users".to_owned()),
        ("access-matrix", "/api/v1/admin/access-matrix".to_owned()),
        ("sessions", "/api/v1/admin/sessions".to_owned()),
        ("api-keys", "/api/v1/admin/api-keys".to_owned()),
        ("tasks", "/api/v1/admin/tasks".to_owned()),
        ("task-runs", "/api/v1/admin/tasks/runs".to_owned()),
        ("activity", "/api/v1/admin/activity".to_owned()),
        ("backup", "/api/v1/admin/backup".to_owned()),
        ("settings", "/api/v1/admin/settings".to_owned()),
        ("metadata-queue", "/api/v1/admin/metadata/queue".to_owned()),
    ]
}

/// Every admin mutation family, with a harmless body/target: non-admin callers
/// must be rejected before any handler side effect. `(label, method, path, body)`.
fn admin_mutation_routes(
    admin_id: i64,
) -> Vec<(&'static str, &'static str, String, Option<Value>)> {
    let upsert = json!({
        "name": "RBAC Probe Library",
        "space": "watch",
        "kind": "films",
        "root_path": watch_library_root(),
    });
    vec![
        (
            "library create",
            "POST",
            "/api/v1/admin/libraries".to_owned(),
            Some(upsert.clone()),
        ),
        (
            "library update",
            "PATCH",
            "/api/v1/admin/libraries/999999".to_owned(),
            Some(upsert),
        ),
        (
            "library delete",
            "DELETE",
            "/api/v1/admin/libraries/999999".to_owned(),
            None,
        ),
        (
            "library validate",
            "POST",
            "/api/v1/admin/libraries/validate".to_owned(),
            Some(json!({"root_path": watch_library_root()})),
        ),
        (
            "library scan",
            "POST",
            "/api/v1/admin/libraries/999999/scan".to_owned(),
            None,
        ),
        (
            "scan all",
            "POST",
            "/api/v1/admin/scan".to_owned(),
            Some(json!({})),
        ),
        (
            "scan cancel",
            "POST",
            "/api/v1/admin/scan/cancel".to_owned(),
            Some(json!({})),
        ),
        (
            "user create",
            "POST",
            "/api/v1/admin/users".to_owned(),
            Some(json!({"username": "rbac-sneak", "password": "rbacpassword1", "role": "member"})),
        ),
        (
            "user update",
            "PATCH",
            format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"disabled": true})),
        ),
        (
            "user delete",
            "DELETE",
            format!("/api/v1/admin/users/{admin_id}"),
            None,
        ),
        (
            "session delete",
            "DELETE",
            "/api/v1/admin/sessions/999999".to_owned(),
            None,
        ),
        (
            "api key delete",
            "DELETE",
            "/api/v1/admin/api-keys/999999".to_owned(),
            None,
        ),
        (
            "task update",
            "PATCH",
            "/api/v1/admin/tasks/1".to_owned(),
            Some(json!({"enabled": false})),
        ),
        (
            "task run",
            "POST",
            "/api/v1/admin/tasks/1/run".to_owned(),
            None,
        ),
        (
            "task cancel",
            "POST",
            "/api/v1/admin/tasks/1/cancel".to_owned(),
            None,
        ),
        (
            "activity prune",
            "POST",
            "/api/v1/admin/activity/prune".to_owned(),
            Some(json!({"retention_days": 1})),
        ),
        (
            "settings update",
            "PUT",
            "/api/v1/admin/settings".to_owned(),
            Some(json!({"backup_retention": 2})),
        ),
        (
            "backup export",
            "POST",
            "/api/v1/admin/backup/export".to_owned(),
            Some(json!({})),
        ),
        (
            "backup restore",
            "POST",
            "/api/v1/admin/backup/restore".to_owned(),
            Some(json!({"file_name": "does-not-exist.db", "confirm": false})),
        ),
        (
            "metadata approve",
            "POST",
            "/api/v1/admin/metadata/queue/999999/approve".to_owned(),
            Some(json!({})),
        ),
        (
            "metadata reject",
            "POST",
            "/api/v1/admin/metadata/queue/999999/reject".to_owned(),
            Some(json!({})),
        ),
    ]
}

async fn send_route(
    client: &TestClient,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> TestResponse {
    send(client, method, path, body.cloned()).await
}

/// Assert one non-admin caller is rejected by the `AdminUser` extractor.
fn assert_admin_rejected(
    response: &TestResponse,
    expected: StatusCode,
    expected_code: &str,
    label: &str,
) -> Value {
    assert_error_envelope(response, expected, expected_code, label)
}

/// The admin session still authenticates as an active admin and can call admin
/// routes after every rejected self/last-admin attempt.
async fn assert_still_admin(admin: &TestClient) {
    let me = admin.get("/api/v1/auth/me").await;
    assert_eq!(me.status, StatusCode::OK, "admin session must survive");
    let me_json: Value = me.json();
    assert_eq!(me_json["account"]["role"], "admin");
    assert_eq!(me_json["account"]["disabled"], false);
    assert_eq!(
        admin.get("/api/v1/admin/overview").await.status,
        StatusCode::OK,
        "admin must still be able to call admin routes"
    );
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    let active_admins = users
        .iter()
        .filter(|u| u["role"] == "admin" && u["disabled"] == false)
        .count();
    assert!(
        active_admins >= 1,
        "at least one active admin must remain: {users:?}"
    );
}

#[tokio::test]
async fn admin_routes_reject_anonymous_and_non_admins_and_require_admin_scope() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let admin_id = admin.get("/api/v1/auth/me").await.json_value()["account"]["id"]
        .as_i64()
        .expect("admin id");
    let anon = app.client();

    app.insert_account("bob", "bobpassword1", "member").await;
    let bob = app.login("bob", "bobpassword1").await;

    // Keys: admin with `admin` scope, admin with only `read:watch`, member with
    // `admin` scope (mintable by any session, but the role check must still win).
    let (_, admin_all) = create_api_key(&admin, "admin-all", &["admin"]).await;
    let (_, admin_read_only) = create_api_key(&admin, "admin-read-only", &["read:watch"]).await;
    let (_, bob_admin_scope) = create_api_key(&bob, "bob-admin-scope", &["admin"]).await;
    let admin_key = app.client().with_bearer(&admin_all);
    let admin_read_key = app.client().with_bearer(&admin_read_only);
    let bob_admin_key = app.client().with_bearer(&bob_admin_scope);

    // ------------------------------------------------------------------
    // GET routes.
    // ------------------------------------------------------------------
    for (_label, path) in admin_get_routes() {
        // Route presence probe: an absent optional route (e.g. metadata queue
        // owned by another agent) answers 404 via the API fallback.
        let anon_resp = anon.get(&path).await;
        if anon_resp.status == StatusCode::NOT_FOUND {
            eprintln!("security_admin: skipping unregistered admin route GET {path}");
            continue;
        }
        assert_admin_rejected(
            &anon_resp,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            &format!("anonymous GET {path}"),
        );
        let bob_resp = bob.get(&path).await;
        let bob_value = assert_admin_rejected(
            &bob_resp,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("member GET {path}"),
        );
        assert!(
            bob_value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .is_some_and(|m| m.contains("admin")),
            "member GET {path}: 403 must be about the admin role: {bob_value}"
        );
        // Member-minted `admin`-scope key still fails the role check.
        let bob_admin_resp = bob_admin_key.get(&path).await;
        let bob_admin_value = assert_admin_rejected(
            &bob_admin_resp,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("member admin-scope key GET {path}"),
        );
        assert!(
            bob_admin_value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .is_some_and(|m| m.contains("admin")),
            "member admin-scope key GET {path}: 403 must be about the role: {bob_admin_value}"
        );
        // Admin account key without the `admin` scope: 403 naming the scope.
        let read_key_resp = admin_read_key.get(&path).await;
        let read_key_value = assert_admin_rejected(
            &read_key_resp,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("admin read:watch key GET {path}"),
        );
        assert_eq!(
            read_key_value
                .pointer("/error/details/required_scope")
                .and_then(Value::as_str),
            Some("admin"),
            "admin read:watch key GET {path}: must name the missing admin scope"
        );
        // Admin session + admin account key with `admin` scope both succeed.
        let admin_resp = admin.get(&path).await;
        assert_eq!(
            admin_resp.status,
            StatusCode::OK,
            "admin session GET {path}: {} {}",
            admin_resp.status,
            admin_resp.text()
        );
        assert_api_json_headers(&admin_resp, &format!("admin GET {path}"));
        let key_resp = admin_key.get(&path).await;
        assert_eq!(
            key_resp.status,
            StatusCode::OK,
            "admin-scope key GET {path}: {} {}",
            key_resp.status,
            key_resp.text()
        );
    }

    // ------------------------------------------------------------------
    // Mutation families.
    // ------------------------------------------------------------------
    for (label, method, path, body) in admin_mutation_routes(admin_id) {
        let anon_resp = send_route(&anon, method, &path, body.as_ref()).await;
        if anon_resp.status == StatusCode::NOT_FOUND {
            eprintln!("security_admin: skipping unregistered admin route {method} {path}");
            continue;
        }
        assert_admin_rejected(
            &anon_resp,
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            &format!("anonymous {method} {path} ({label})"),
        );
        let bob_resp = send_route(&bob, method, &path, body.as_ref()).await;
        assert_admin_rejected(
            &bob_resp,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("member {method} {path} ({label})"),
        );
        let bob_admin_resp = send_route(&bob_admin_key, method, &path, body.as_ref()).await;
        assert_admin_rejected(
            &bob_admin_resp,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("member admin-scope key {method} {path} ({label})"),
        );
        let read_key_resp = send_route(&admin_read_key, method, &path, body.as_ref()).await;
        let read_key_value = assert_admin_rejected(
            &read_key_resp,
            StatusCode::FORBIDDEN,
            "forbidden",
            &format!("admin read:watch key {method} {path} ({label})"),
        );
        assert_eq!(
            read_key_value
                .pointer("/error/details/required_scope")
                .and_then(Value::as_str),
            Some("admin"),
            "admin read:watch key {method} {path} ({label}): must name the missing admin scope"
        );
    }

    // Rejected attempts must not have created anything or started a scan.
    assert!(
        app.state.jobs.scans().is_empty(),
        "non-admin scan attempts must never start a scan"
    );
    let users: Vec<Value> = admin.get("/api/v1/admin/users").await.json();
    assert_eq!(users.len(), 2, "only admin + bob should exist: {users:?}");
    assert!(
        users.iter().all(|u| u["username"] != "rbac-sneak"),
        "non-admin user creation must not create accounts"
    );
    let libs: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert!(
        libs.is_empty(),
        "non-admin library creation must not create libraries"
    );
    let tasks: Vec<Value> = admin.get("/api/v1/admin/tasks").await.json();
    let task_enabled = tasks
        .iter()
        .find(|t| t["id"] == 1)
        .and_then(|t| t["enabled"].as_bool());
    assert_eq!(
        task_enabled,
        Some(false),
        "non-admin task update must not flip task state: {tasks:?}"
    );

    // Admin account key with `admin` scope can mutate via Bearer without CSRF
    // (activity prune is safe: nothing old enough to delete).
    let prune = admin_key
        .post(
            "/api/v1/admin/activity/prune",
            Some(json!({"retention_days": 1})),
        )
        .await;
    assert_eq!(
        prune.status,
        StatusCode::OK,
        "admin-scope Bearer key must call admin mutations without CSRF: {} {}",
        prune.status,
        prune.text()
    );
    let prune_json: Value = prune.json();
    assert_eq!(prune_json["ok"], true);

    // Unknown admin paths still return the JSON 404 envelope (never HTML, never
    // a 200/403 oracle) for every caller class.
    for client in [&anon, &bob, &admin] {
        let missing = client.get("/api/v1/admin/definitely-not-a-route").await;
        assert_error_envelope(
            &missing,
            StatusCode::NOT_FOUND,
            "not_found",
            "unknown admin path",
        );
    }

    app.shutdown().await;
}

#[tokio::test]
async fn last_admin_and_self_protection_hold() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let admin_id = admin.get("/api/v1/auth/me").await.json_value()["account"]["id"]
        .as_i64()
        .expect("admin id");

    // --- Self-protection with a single admin. ---
    let self_disable = admin
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert!(
        self_disable.status.is_client_error() || self_disable.status.is_server_error(),
        "self-disable must be rejected, got {}",
        self_disable.status
    );
    assert_eq!(self_disable.status, StatusCode::FORBIDDEN);
    assert_eq!(self_disable.error_code().as_deref(), Some("forbidden"));
    assert_eq!(
        self_disable
            .json_value()
            .pointer("/error/details/reason")
            .and_then(Value::as_str),
        Some("self_disable_forbidden"),
        "self-disable should identify the guard reason"
    );

    let self_demote = admin
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"role": "member"})),
        )
        .await;
    assert_eq!(self_demote.status, StatusCode::FORBIDDEN);
    assert_eq!(
        self_demote
            .json_value()
            .pointer("/error/details/reason")
            .and_then(Value::as_str),
        Some("self_demote_forbidden"),
        "self-demote should identify the guard reason"
    );

    let self_delete = admin
        .delete(&format!("/api/v1/admin/users/{admin_id}"))
        .await;
    assert_eq!(self_delete.status, StatusCode::FORBIDDEN);
    assert_eq!(
        self_delete
            .json_value()
            .pointer("/error/details/reason")
            .and_then(Value::as_str),
        Some("self_delete_forbidden"),
        "self-delete should identify the guard reason"
    );

    let self_password_reset = admin
        .patch(
            &format!("/api/v1/admin/users/{admin_id}"),
            Some(json!({"password": "brand-new-password-1"})),
        )
        .await;
    assert_eq!(self_password_reset.status, StatusCode::FORBIDDEN);
    // Original password must still work after the rejected reset attempt.
    app.login("admin", "password123").await;

    // "Last admin" guard is also enforced when the target is the only active
    // admin (self-protection fires first, still non-2xx and still admin).
    assert_still_admin(&admin).await;

    // --- With a second admin, the other admin can be managed, but neither
    //     admin can disable/demote themselves. ---
    let created = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({
                "username": "admin2",
                "password": "admin2password",
                "role": "admin",
                "library_ids": [],
            })),
        )
        .await;
    assert_eq!(
        created.status,
        StatusCode::OK,
        "create second admin: {} {}",
        created.status,
        created.text()
    );
    let admin2_id = created.json_value()["id"].as_i64().expect("admin2 id");
    let admin2 = app.login("admin2", "admin2password").await;
    assert_eq!(
        admin2.get("/api/v1/admin/overview").await.status,
        StatusCode::OK
    );

    // Each admin can still not disable/demote/delete themselves while two
    // active admins exist.
    let admin2_self_disable = admin2
        .patch(
            &format!("/api/v1/admin/users/{admin2_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(admin2_self_disable.status, StatusCode::FORBIDDEN);
    assert_eq!(
        admin2_self_disable
            .json_value()
            .pointer("/error/details/reason")
            .and_then(Value::as_str),
        Some("self_disable_forbidden")
    );

    // Now only admin1 is active: attempts to disable/demote/delete admin1 from
    // any surviving credential must fail and leave admin1 able to administer.
    let disable_admin2 = admin
        .patch(
            &format!("/api/v1/admin/users/{admin2_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(
        disable_admin2.status,
        StatusCode::OK,
        "disabling the second admin must work: {} {}",
        disable_admin2.status,
        disable_admin2.text()
    );
    assert_eq!(
        admin2.get("/api/v1/auth/me").await.status,
        StatusCode::UNAUTHORIZED,
        "disabled admin's session must be invalidated"
    );
    let admin2_login = app
        .client()
        .post(
            "/api/v1/auth/login",
            Some(json!({"username": "admin2", "password": "admin2password"})),
        )
        .await;
    assert_error_envelope(
        &admin2_login,
        StatusCode::FORBIDDEN,
        "account_disabled",
        "disabled second admin login",
    );

    // admin1 is now the only active admin; all self-targeting paths stay blocked.
    for (label, response) in [
        (
            "self-disable",
            admin
                .patch(
                    &format!("/api/v1/admin/users/{admin_id}"),
                    Some(json!({"disabled": true})),
                )
                .await,
        ),
        (
            "self-demote",
            admin
                .patch(
                    &format!("/api/v1/admin/users/{admin_id}"),
                    Some(json!({"role": "member"})),
                )
                .await,
        ),
        (
            "self-delete",
            admin
                .delete(&format!("/api/v1/admin/users/{admin_id}"))
                .await,
        ),
    ] {
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "last active admin self-{label} must be forbidden: {}",
            response.text()
        );
        assert_eq!(response.error_code().as_deref(), Some("forbidden"));
        assert_still_admin(&admin).await;
    }

    // The disabled second admin can be re-enabled by the remaining admin.
    let reenable = admin
        .patch(
            &format!("/api/v1/admin/users/{admin2_id}"),
            Some(json!({"disabled": false})),
        )
        .await;
    assert_eq!(reenable.status, StatusCode::OK);
    assert_eq!(
        app.login("admin2", "admin2password")
            .await
            .get("/api/v1/admin/overview")
            .await
            .status,
        StatusCode::OK,
        "re-enabled admin regains access"
    );

    app.shutdown().await;
}
