//! HLS playback session lifecycle tests: the `POST .../heartbeat` idle-lease
//! refresh, `details.state = "expired"` on missing/invalid/expired sessions for
//! heartbeat and HLS playlist/segment lookups, and auth/scope/ACL/CSRF
//! enforcement.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;
mod watch_playback_support;

use std::time::Duration;

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use vundabar_server::db::now_ms;
use watch_playback_support::{
    E01_ITEM, error_envelope, expect_ok, playback_json, seed_watch, stop_session,
};

fn assert_missing_expired(response: &TestResponse, what: &str) {
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{what}: {}",
        response.text()
    );
    assert_eq!(
        response.error_code().as_deref(),
        Some("not_found"),
        "{what}"
    );
    let envelope = error_envelope(response);
    assert_eq!(envelope["details"]["state"], "expired", "{what}");
}

async fn create_key(admin: &TestClient, name: &str, scopes: &[&str]) -> String {
    let response = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({ "name": name, "scopes": scopes })),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "create api key failed: {} {}",
        response.status,
        response.text()
    );
    response.json::<Value>()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn heartbeat_refreshes_lease_and_missing_sessions_report_expired_state() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let first_expiry = info["hls"]["expires_at"].as_i64().unwrap();
    let heartbeat_url = format!("/api/v1/watch/playback/sessions/{session_id}/heartbeat");

    // Heartbeat refreshes the 45 s idle lease and returns the new expiry.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let beat = admin.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(beat.status, StatusCode::OK, "{}", beat.text());
    let beat_json: Value = beat.json();
    assert_eq!(
        beat_json.as_object().unwrap().len(),
        2,
        "heartbeat DTO shape: {beat_json}"
    );
    assert_eq!(beat_json["session_id"], session_id.as_str());
    let refreshed_expiry = beat_json["expires_at"].as_i64().unwrap();
    assert!(
        refreshed_expiry > first_expiry,
        "heartbeat must extend the lease: {first_expiry} -> {refreshed_expiry}"
    );
    let remaining = refreshed_expiry - now_ms();
    assert!(
        (44_000..=45_500).contains(&remaining),
        "heartbeat expiry should be ~45 s from now, got {remaining} ms"
    );

    // Session listing reflects the refreshed lease (listing does not touch it).
    let listed = expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions list",
    );
    let rows = listed.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], session_id.as_str());
    assert_eq!(rows[0]["expires_at"], refreshed_expiry);
    assert_eq!(
        rows[0]["last_seen_at"].as_i64().unwrap() + 45_000,
        refreshed_expiry
    );

    // A second heartbeat on the live session does not regress the expiry.
    let again = admin.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text());
    let again_expiry = again.json::<Value>()["expires_at"].as_i64().unwrap();
    assert!(again_expiry >= refreshed_expiry);

    // Explicit stop: heartbeat + HLS lookups now carry state=expired.
    stop_session(&admin, &session_id).await;
    let missing = admin.post(&heartbeat_url, Some(json!({}))).await;
    assert_missing_expired(&missing, "heartbeat after stop");
    for url in [
        format!("/api/v1/watch/stream/hls/{session_id}/master.m3u8"),
        format!("/api/v1/watch/stream/hls/{session_id}/stream.m3u8"),
        format!("/api/v1/watch/stream/hls/{session_id}/init.mp4"),
        format!("/api/v1/watch/stream/hls/{session_id}/seg_00000.m4s"),
    ] {
        assert_missing_expired(&admin.get(&url).await, &url);
    }

    // Unknown and invalid-shaped ids are indistinguishable from an expired
    // session: same 404 not_found + state=expired details.
    let long_id = "x".repeat(80);
    for id in ["does-not-exist", long_id.as_str()] {
        let heartbeat = format!("/api/v1/watch/playback/sessions/{id}/heartbeat");
        assert_missing_expired(&admin.post(&heartbeat, Some(json!({}))).await, &heartbeat);
        let hls = format!("/api/v1/watch/stream/hls/{id}/master.m3u8");
        assert_missing_expired(&admin.get(&hls).await, &hls);
    }
}

#[tokio::test]
async fn heartbeat_and_hls_sessions_enforce_auth_acl_and_csrf() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let anonymous = app.client();

    let info = playback_json(&admin, E01_ITEM, Some(json!({}))).await;
    let session_id = info["session_id"].as_str().unwrap().to_owned();
    let heartbeat_url = format!("/api/v1/watch/playback/sessions/{session_id}/heartbeat");

    // Unauthenticated heartbeat is 401.
    let anon = anonymous.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(
        (anon.status, anon.error_code().as_deref()),
        (StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );

    // Member without a library grant: CSRF is checked before the ACL (401),
    // then the session ACL denies with 403.
    let member_id = app.insert_account("viewer", "memberpass1", "member").await;
    let member = app.login("viewer", "memberpass1").await;
    let denied_no_csrf = member
        .without_csrf()
        .post(&heartbeat_url, Some(json!({})))
        .await;
    assert_eq!(
        (
            denied_no_csrf.status,
            denied_no_csrf.error_code().as_deref()
        ),
        (StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    let denied = member.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(
        (denied.status, denied.error_code().as_deref()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );

    // After a library grant the member can heartbeat, but cookie sessions
    // still require CSRF on the POST.
    app.grant_access(member_id, seed.library_id).await;
    let granted_no_csrf = member
        .without_csrf()
        .post(&heartbeat_url, Some(json!({})))
        .await;
    assert_eq!(
        (
            granted_no_csrf.status,
            granted_no_csrf.error_code().as_deref()
        ),
        (StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    let granted = member.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(granted.status, StatusCode::OK, "{}", granted.text());
    assert_eq!(granted.json::<Value>()["session_id"], session_id.as_str());

    // Grant does not turn a missing session into a 403/500: still 404 expired
    // (distinguishable from ACL and auth failures).
    let missing_hls = member
        .get("/api/v1/watch/stream/hls/does-not-exist/master.m3u8")
        .await;
    assert_missing_expired(&missing_hls, "granted member missing HLS session");

    // Bearer key without read:watch is rejected on heartbeat with 403.
    let read_read_key = create_key(&admin, "read-read", &["read:read"]).await;
    let read_read = anonymous.with_bearer(&read_read_key);
    let no_scope = read_read.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(
        (no_scope.status, no_scope.error_code().as_deref()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert_eq!(
        error_envelope(&no_scope)["details"]["required_scope"],
        "read:watch"
    );

    // Bearer key carrying admin + read:watch can heartbeat without CSRF.
    let admin_key = create_key(&admin, "admin-watch", &["admin", "read:watch"]).await;
    let admin_bearer = anonymous.with_bearer(&admin_key);
    let bearer_beat = admin_bearer.post(&heartbeat_url, Some(json!({}))).await;
    assert_eq!(bearer_beat.status, StatusCode::OK, "{}", bearer_beat.text());

    // Unauthenticated HLS playlist/segment lookups stay 401 (not 404 expired).
    let anon_master = anonymous
        .get(&format!(
            "/api/v1/watch/stream/hls/{session_id}/master.m3u8"
        ))
        .await;
    assert_eq!(
        (anon_master.status, anon_master.error_code().as_deref()),
        (StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );
}
