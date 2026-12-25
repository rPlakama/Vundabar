//! Admin API authorization + server-settings integration tests:
//! RBAC/CSRF/API-key-scope enforcement across `/api/v1/admin/*`, and
//! `GET/PUT /api/v1/admin/settings` (branding reflected in `/api/v1/meta`,
//! validation errors, partial updates, activity logging without secrets).
//!
//! Library CRUD/validation/scans live in `admin_libraries.rs`, users/ACL/
//! sessions/API keys in `admin_users.rs`, scheduled tasks in `admin_tasks.rs`,
//! activity in `admin_activity.rs` and backup/restore in `admin_backup.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use axum::http::StatusCode;
use common::{TestApp, TestResponse};
use serde_json::{Value, json};
use vundabar_types::ScanRequest;
use vundabar_types::admin::UpdateUserRequest;

/// All admin GET routes: anonymous → 401, member → 403, admin → 200.
#[tokio::test]
async fn admin_routes_enforce_rbac_csrf_and_api_key_scopes() {
    let app = TestApp::new().await;
    let anon = app.client();
    let admin = app.setup_admin("admin", "password123").await;
    let (_, bob) = app.create_member(&admin, "bob", "memberpass1").await;

    let admin_gets = [
        "/api/v1/admin/overview",
        "/api/v1/admin/libraries",
        "/api/v1/admin/users",
        "/api/v1/admin/access-matrix",
        "/api/v1/admin/sessions",
        "/api/v1/admin/api-keys",
        "/api/v1/admin/tasks",
        "/api/v1/admin/tasks/runs",
        "/api/v1/admin/activity",
        "/api/v1/admin/backup",
        "/api/v1/admin/settings",
        "/api/v1/admin/scans",
    ];
    for path in admin_gets {
        let r = anon.get(path).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "anon GET {path}");
        assert_eq!(
            r.error_code().as_deref(),
            Some("unauthorized"),
            "anon GET {path}"
        );
        let r = bob.get(path).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "member GET {path}");
        assert_eq!(
            r.error_code().as_deref(),
            Some("forbidden"),
            "member GET {path}"
        );
        let r = admin.get(path).await;
        assert_eq!(r.status, StatusCode::OK, "admin GET {path}: {}", r.text());
    }

    // Member mutations are forbidden on every admin mutation class.
    let r = bob
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "X", "space": "watch", "kind": "films", "root_path": "/tmp"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob.post("/api/v1/admin/scan", None).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob
        .post("/api/v1/admin/activity/prune", Some(json!({})))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = bob.delete("/api/v1/admin/users/1").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Cookie-session mutations require CSRF; bearer keys are exempt.
    let r = admin
        .without_csrf()
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "X", "space": "watch", "kind": "films", "root_path": "/tmp"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let r = admin.without_csrf().delete("/api/v1/admin/users/1").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));

    // Admin API key with the `admin` scope works for reads and CSRF-exempt writes.
    let created: Value = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "ops-admin", "scopes": ["admin"]})),
        )
        .await
        .json();
    let admin_token = created["token"].as_str().expect("token").to_owned();
    let bearer_admin = app.client().with_bearer(&admin_token);
    assert_eq!(
        bearer_admin.get("/api/v1/admin/overview").await.status,
        StatusCode::OK
    );
    let r = bearer_admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({"backup_retention": 4})),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "bearer admin PUT settings: {}",
        r.text()
    );
    assert_eq!(r.json::<Value>()["backup_retention"], 4);

    // Admin API key WITHOUT the admin scope → 403 (missing scope).
    let ro: Value = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "read-only", "scopes": ["read:watch"]})),
        )
        .await
        .json();
    let bearer_ro = app
        .client()
        .with_bearer(ro["token"].as_str().expect("ro token"));
    let r = bearer_ro.get("/api/v1/admin/overview").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(details(&r)["required_scope"], "admin");

    // Member API key that carries the `admin` scope still fails the role check.
    let mkey: Value = bob
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "bob-admin", "scopes": ["admin"]})),
        )
        .await
        .json();
    let bearer_member = app
        .client()
        .with_bearer(mkey["token"].as_str().expect("member token"));
    let r = bearer_member.get("/api/v1/admin/overview").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.error_code().as_deref(), Some("forbidden"));

    // Garbage bearer token → 401.
    let r = app
        .client()
        .with_bearer("vnd_not-a-real-token")
        .get("/api/v1/admin/overview")
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    app.shutdown().await;
}

#[tokio::test]
async fn settings_branding_validation_and_meta_reflection() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // Defaults are seeded.
    let settings: Value = admin.get("/api/v1/admin/settings").await.json();
    assert_eq!(settings["branding"]["title"], "Vundabar");
    assert_eq!(settings["backup_retention"], 7);
    assert_eq!(settings["hw_transcode"], "none");
    assert_eq!(settings["translation"]["audit_retention_days"], 90);
    assert_eq!(settings["ao3"]["enabled"], true);
    assert_eq!(
        settings["metadata_providers"]
            .as_array()
            .expect("providers")
            .len(),
        10
    );

    // Partial update: branding + retention + hw transcode; untouched fields stay.
    let r = admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({
                "branding": {"title": "My Vault", "tagline": "Private library", "accent": "#6750a4"},
                "backup_retention": 5,
                "hw_transcode": "auto",
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let updated: Value = r.json();
    assert_eq!(updated["branding"]["title"], "My Vault");
    assert_eq!(updated["branding"]["tagline"], "Private library");
    assert_eq!(updated["branding"]["accent"], "#6750a4");
    assert_eq!(updated["backup_retention"], 5);
    assert_eq!(updated["hw_transcode"], "auto");
    assert_eq!(updated["translation"]["audit_retention_days"], 90);
    assert_eq!(
        updated["metadata_providers"]
            .as_array()
            .expect("providers")
            .len(),
        10
    );

    // Branding is immediately reflected in the public meta endpoint.
    let meta: Value = app.client().get("/api/v1/meta").await.json();
    assert_eq!(meta["branding"]["title"], "My Vault");
    assert_eq!(meta["branding"]["tagline"], "Private library");
    assert_eq!(meta["branding"]["accent"], "#6750a4");

    // Validation failures leave the stored settings untouched.
    let invalid_bodies = [
        json!({"branding": {"title": "", "tagline": "", "accent": null}}),
        json!({"branding": {"title": "Ok", "tagline": "", "accent": "not-a-color"}}),
        json!({"backup_retention": 0}),
        json!({"backup_retention": 366}),
        json!({"hw_transcode": "bogus"}),
        json!({"search_index_budget_mib": 1}),
        json!({"ao3": {"enabled": true, "base_url": "ftp://example", "rate_limit_rpm": 20, "flaresolverr_url": null}}),
    ];
    for body in invalid_bodies {
        let r = admin
            .put("/api/v1/admin/settings", Some(body.clone()))
            .await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "body {body}: {}",
            r.text()
        );
        assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    }
    let after: Value = admin.get("/api/v1/admin/settings").await.json();
    assert_eq!(after["branding"]["title"], "My Vault");
    assert_eq!(after["backup_retention"], 5);

    // A partial update keeps the previously saved branding; a full
    // ServerSettingsDto-shaped body (what the Admin UI sends) is accepted too.
    let r = admin
        .put(
            "/api/v1/admin/settings",
            Some(json!({"backup_retention": 3})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let partial: Value = r.json();
    assert_eq!(partial["backup_retention"], 3);
    assert_eq!(partial["branding"]["title"], "My Vault");
    let full_body = json!({
        "branding": {"title": "Full Shape", "tagline": "all fields", "accent": "#00aa88"},
        "search_index_budget_mib": 64,
        "hw_transcode": "none",
        "metadata_providers": partial["metadata_providers"],
        "translation": partial["translation"],
        "ao3": partial["ao3"],
        "backup_retention": 3,
    });
    let r = admin.put("/api/v1/admin/settings", Some(full_body)).await;
    assert_eq!(r.status, StatusCode::OK, "full-shape PUT: {}", r.text());
    let full: Value = r.json();
    assert_eq!(full["branding"]["title"], "Full Shape");
    assert_eq!(full["branding"]["accent"], "#00aa88");
    assert_eq!(full["backup_retention"], 3);
    assert_eq!(
        full["metadata_providers"]
            .as_array()
            .expect("providers")
            .len(),
        10
    );

    // CSRF is required for cookie sessions; membership is rejected.
    let r = admin
        .without_csrf()
        .put(
            "/api/v1/admin/settings",
            Some(json!({"backup_retention": 4})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.error_code().as_deref(), Some("invalid_csrf"));
    let (_, bob) = app.create_member(&admin, "bob", "memberpass1").await;
    let r = bob
        .put(
            "/api/v1/admin/settings",
            Some(json!({"backup_retention": 4})),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(
        admin.get("/api/v1/admin/settings").await.json::<Value>()["backup_retention"],
        3
    );

    // Activity records the sections updated, never secret values.
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=admin.settings&limit=20")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    let first = entries.first().expect("settings activity entry");
    assert_eq!(first["kind"], "admin.settings_updated");
    assert_eq!(first["username"], "admin");
    let message = first["message"].as_str().unwrap_or("");
    assert!(message.contains("branding"), "message: {message}");
    assert!(
        !message.contains("6750a4")
            && !message.contains("My Vault")
            && !message.contains("Full Shape"),
        "no branding values in activity: {message}"
    );
    app.shutdown().await;
}

/// Optional-body DTO defaults used by the Web client's bodyless PATCH/POSTs.
#[test]
fn optional_request_defaults_are_empty() {
    let empty: UpdateUserRequest = serde_json::from_value(json!({})).expect("empty update");
    assert_eq!(empty, UpdateUserRequest::default());
    let scan: ScanRequest = serde_json::from_value(json!({})).expect("empty scan");
    assert_eq!(scan.library_id, None);
}

fn details(response: &TestResponse) -> Value {
    let body: Value = response.json();
    body.pointer("/error/details")
        .cloned()
        .unwrap_or(Value::Null)
}
