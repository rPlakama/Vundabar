//! Playback preferences API tests (`GET|PUT
//! /api/v1/watch/playback/preferences`): defaults, PUT round-trip and
//! persistence in the unified `account_settings` preferences document,
//! per-account isolation, auth/scope/CSRF enforcement, validation and
//! corrupt-row fallback.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use vundabar_server::preferences::USER_PREFERENCES_KEY;

const PATH: &str = "/api/v1/watch/playback/preferences";

fn defaults() -> Value {
    json!({
        "audio_language": null,
        "subtitle_language": null,
        "subtitle_mode": "auto",
        "auto_play_next": true
    })
}

fn error_envelope(response: &TestResponse) -> Value {
    response.json::<Value>()["error"].clone()
}

async fn account_id(app: &TestApp, username: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM accounts WHERE username = ?1")
        .bind(username)
        .fetch_one(app.state.db.library())
        .await
        .unwrap()
}

async fn stored_row(app: &TestApp, account_id: i64) -> Option<(String, i64)> {
    sqlx::query_as(
        "SELECT value, updated_at FROM account_settings WHERE account_id = ?1 AND key = ?2",
    )
    .bind(account_id)
    .bind(USER_PREFERENCES_KEY)
    .fetch_optional(app.state.db.library())
    .await
    .unwrap()
}

async fn set_stored_raw(app: &TestApp, account_id: i64, value: &str) {
    sqlx::query(
        "INSERT INTO account_settings (account_id, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(account_id, key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(account_id)
    .bind(USER_PREFERENCES_KEY)
    .bind(value)
    .bind(1_i64)
    .execute(app.state.db.library())
    .await
    .unwrap();
}

async fn preference_rows(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM account_settings WHERE key = ?1")
        .bind(USER_PREFERENCES_KEY)
        .fetch_one(app.state.db.library())
        .await
        .unwrap()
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
async fn preferences_defaults_round_trip_persistence_and_normalization() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let account_id = account_id(&app, "admin").await;

    // GET before any write: defaults, nothing stored.
    let response = admin.get(PATH).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json::<Value>(), defaults());
    assert!(stored_row(&app, account_id).await.is_none());
    assert_eq!(preference_rows(&app).await, 0);

    // PUT trims/lowercases language tags and returns the normalized DTO.
    let put = admin
        .put(
            PATH,
            Some(json!({
                "audio_language": " JA ",
                "subtitle_language": "pt-BR",
                "subtitle_mode": "forced",
                "auto_play_next": false
            })),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text());
    let expected = json!({
        "audio_language": "ja",
        "subtitle_language": "pt-br",
        "subtitle_mode": "forced",
        "auto_play_next": false
    });
    assert_eq!(put.json::<Value>(), expected);
    assert_eq!(admin.get(PATH).await.json::<Value>(), expected);

    // Persisted as one JSON row under the stable key in account_settings.
    let (raw, updated_at) = stored_row(&app, account_id).await.unwrap();
    assert!(updated_at > 0);
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap()["playback"],
        expected
    );
    assert_eq!(preference_rows(&app).await, 1);

    // ISO 639-2 tags are kept lowercase; whitespace-only tags become null.
    let normalized = admin
        .put(
            PATH,
            Some(json!({
                "audio_language": " ENG ",
                "subtitle_language": "   ",
                "subtitle_mode": "off",
                "auto_play_next": true
            })),
        )
        .await;
    assert_eq!(normalized.status, StatusCode::OK, "{}", normalized.text());
    let expected_second = json!({
        "audio_language": "eng",
        "subtitle_language": null,
        "subtitle_mode": "off",
        "auto_play_next": true
    });
    assert_eq!(normalized.json::<Value>(), expected_second);
    assert_eq!(admin.get(PATH).await.json::<Value>(), expected_second);
    // Updating keeps a single row (upsert, not insert).
    assert_eq!(preference_rows(&app).await, 1);

    // Omitted fields fall back to serde defaults; empty body => defaults.
    let partial = admin
        .put(PATH, Some(json!({ "subtitle_mode": "always" })))
        .await;
    assert_eq!(partial.status, StatusCode::OK);
    assert_eq!(
        partial.json::<Value>(),
        json!({
            "audio_language": null,
            "subtitle_language": null,
            "subtitle_mode": "always",
            "auto_play_next": true
        })
    );
    let empty = admin.put(PATH, None).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.json::<Value>(), defaults());
}

#[tokio::test]
async fn preferences_are_isolated_per_account() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let member_id = app.insert_account("viewer", "memberpass1", "member").await;
    let member = app.login("viewer", "memberpass1").await;
    let admin_id = account_id(&app, "admin").await;

    // Member without any library grant still has personal preferences.
    assert_eq!(member.get(PATH).await.json::<Value>(), defaults());

    let admin_prefs = json!({
        "audio_language": "ja",
        "subtitle_language": "eng",
        "subtitle_mode": "forced",
        "auto_play_next": false
    });
    let admin_put = admin.put(PATH, Some(admin_prefs.clone())).await;
    assert_eq!(admin_put.status, StatusCode::OK, "{}", admin_put.text());
    // The member does not see the admin's preferences.
    assert_eq!(member.get(PATH).await.json::<Value>(), defaults());

    let member_prefs = json!({
        "audio_language": "fr",
        "subtitle_language": "de",
        "subtitle_mode": "always",
        "auto_play_next": true
    });
    let member_put = member.put(PATH, Some(member_prefs.clone())).await;
    assert_eq!(member_put.status, StatusCode::OK, "{}", member_put.text());

    assert_eq!(admin.get(PATH).await.json::<Value>(), admin_prefs);
    assert_eq!(member.get(PATH).await.json::<Value>(), member_prefs);
    assert_eq!(preference_rows(&app).await, 2);
    assert!(stored_row(&app, admin_id).await.is_some());
    assert!(stored_row(&app, member_id).await.is_some());
}

#[tokio::test]
async fn preferences_enforce_auth_scope_and_csrf() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let anonymous = app.client();
    let valid = json!({
        "audio_language": "ja",
        "subtitle_language": "en",
        "subtitle_mode": "always",
        "auto_play_next": false
    });

    // Anonymous GET/PUT are rejected at authentication.
    for response in [
        anonymous.get(PATH).await,
        anonymous.put(PATH, Some(valid.clone())).await,
    ] {
        assert_eq!(
            (response.status, response.error_code().as_deref()),
            (StatusCode::UNAUTHORIZED, Some("unauthorized"))
        );
    }

    // Cookie-session PUT without CSRF is rejected before persisting anything.
    let no_csrf = admin.without_csrf().put(PATH, Some(valid.clone())).await;
    assert_eq!(
        (no_csrf.status, no_csrf.error_code().as_deref()),
        (StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    assert_eq!(admin.get(PATH).await.json::<Value>(), defaults());

    // Member cookie session: read + write allowed (read:watch/write:progress),
    // CSRF enforced on PUT.
    let _member_id = app.insert_account("viewer", "memberpass1", "member").await;
    let member = app.login("viewer", "memberpass1").await;
    assert_eq!(member.get(PATH).await.status, StatusCode::OK);
    let member_no_csrf = member.without_csrf().put(PATH, Some(valid.clone())).await;
    assert_eq!(
        (
            member_no_csrf.status,
            member_no_csrf.error_code().as_deref()
        ),
        (StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    let member_put = member.put(PATH, Some(valid.clone())).await;
    assert_eq!(member_put.status, StatusCode::OK, "{}", member_put.text());

    // Bearer `read:watch` key: GET allowed, PUT needs write:progress.
    let read_key = create_key(&admin, "read watch", &["read:watch"]).await;
    let read_bearer = anonymous.with_bearer(&read_key);
    assert_eq!(read_bearer.get(PATH).await.status, StatusCode::OK);
    let forbidden = read_bearer.put(PATH, Some(valid.clone())).await;
    assert_eq!(
        (forbidden.status, forbidden.error_code().as_deref()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert_eq!(
        error_envelope(&forbidden)["details"]["required_scope"],
        "write:progress"
    );

    // Bearer `write:progress` key: PUT allowed without CSRF; GET needs read:watch.
    let write_key = create_key(&admin, "write progress", &["write:progress"]).await;
    let write_bearer = anonymous.with_bearer(&write_key);
    let put_by_key = write_bearer
        .put(
            PATH,
            Some(json!({
                "audio_language": "de",
                "subtitle_mode": "forced",
                "auto_play_next": true
            })),
        )
        .await;
    assert_eq!(put_by_key.status, StatusCode::OK, "{}", put_by_key.text());
    let get_forbidden = write_bearer.get(PATH).await;
    assert_eq!(
        (get_forbidden.status, get_forbidden.error_code().as_deref()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    assert_eq!(
        error_envelope(&get_forbidden)["details"]["required_scope"],
        "read:watch"
    );

    // Bearer key carrying both scopes round-trips without CSRF.
    let both_key = create_key(&admin, "both", &["read:watch", "write:progress"]).await;
    let both = anonymous.with_bearer(&both_key);
    assert_eq!(both.get(PATH).await.status, StatusCode::OK);
    let put = both.put(PATH, Some(valid.clone())).await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text());
    let value = both.get(PATH).await.json::<Value>();
    assert_eq!(value["audio_language"], "ja");
    assert_eq!(value["subtitle_language"], "en");
    assert_eq!(value["subtitle_mode"], "always");
    assert_eq!(value["auto_play_next"], false);
}

#[tokio::test]
async fn preferences_reject_invalid_payloads_and_corrupt_rows_fall_back_to_defaults() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let account_id = account_id(&app, "admin").await;
    let good = json!({
        "audio_language": "ja",
        "subtitle_language": "en",
        "subtitle_mode": "forced",
        "auto_play_next": false
    });
    assert_eq!(
        admin.put(PATH, Some(good.clone())).await.status,
        StatusCode::OK
    );

    // Invalid language tags are rejected per field with a typed 422 envelope.
    let long_tag = format!("en-{}", "a".repeat(40));
    for (body, field) in [
        (json!({ "audio_language": "en_US" }), "audio_language"),
        (
            json!({ "audio_language": "notalanguage" }),
            "audio_language",
        ),
        (json!({ "audio_language": "e" }), "audio_language"),
        (json!({ "audio_language": "<script>" }), "audio_language"),
        (
            json!({ "subtitle_language": "this is not a tag" }),
            "subtitle_language",
        ),
        (
            json!({ "subtitle_language": long_tag }),
            "subtitle_language",
        ),
    ] {
        let response = admin.put(PATH, Some(body)).await;
        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            response.text()
        );
        assert_eq!(response.error_code().as_deref(), Some("validation_failed"));
        let envelope = error_envelope(&response);
        assert_eq!(envelope["details"]["field"], field);
        assert!(envelope["details"]["reason"].is_string());
    }

    // Unknown enum values and wrong JSON shapes map to the same typed envelope.
    for body in [
        json!({ "subtitle_mode": "sometimes" }),
        json!({ "auto_play_next": "yes" }),
        json!([1, 2]),
    ] {
        let response = admin.put(PATH, Some(body)).await;
        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            response.text()
        );
        assert_eq!(response.error_code().as_deref(), Some("validation_failed"));
    }
    // Failed writes did not change the stored preferences.
    assert_eq!(admin.get(PATH).await.json::<Value>(), good);

    // Corrupt/invalid stored JSON or tags fall back to defaults on GET.
    set_stored_raw(&app, account_id, "not json").await;
    assert_eq!(admin.get(PATH).await.json::<Value>(), defaults());
    set_stored_raw(
        &app,
        account_id,
        r#"{"playback":{"audio_language":"bad tag!","subtitle_mode":"auto","auto_play_next":true}}"#,
    )
    .await;
    assert_eq!(admin.get(PATH).await.json::<Value>(), defaults());
    set_stored_raw(
        &app,
        account_id,
        r#"{"playback":{"subtitle_mode":"sometimes","auto_play_next":true}}"#,
    )
    .await;
    assert_eq!(admin.get(PATH).await.json::<Value>(), defaults());

    // A valid partial stored object uses defaults for omitted fields and is
    // normalized on read (`FR` -> `fr`).
    set_stored_raw(
        &app,
        account_id,
        r#"{"playback":{"audio_language":"FR","subtitle_mode":"always"}}"#,
    )
    .await;
    assert_eq!(
        admin.get(PATH).await.json::<Value>(),
        json!({
            "audio_language": "fr",
            "subtitle_language": null,
            "subtitle_mode": "always",
            "auto_play_next": true
        })
    );
}
