//! Listen progress / play-history / likes tests: threshold history recording,
//! completion + play-count dedupe, continue shelf, replay, pagination, ACL,
//! CSRF for cookie sessions and request validation.

use axum::http::StatusCode;
use vundabar_types::ApiKeyScope;

use super::support::*;

fn progress_path(track_id: i64) -> String {
    format!("/api/v1/listen/tracks/{track_id}/progress")
}

fn like_path(track_id: i64) -> String {
    format!("/api/v1/listen/tracks/{track_id}/like")
}

#[tokio::test]
async fn progress_records_history_and_play_count() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let path = progress_path(seeded.morning_id);

    // --- below the history threshold: progress only ------------------------
    let first = admin
        .post(
            &path,
            Some(serde_json::json!({
                "position_ms": 10_000,
                "duration_ms": 180_000,
                "completed": false
            })),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    let first = first.json_value();
    assert_eq!(first["progress"]["position_ms"], 10_000);
    assert_eq!(first["progress"]["duration_ms"], 180_000);
    assert_eq!(first["progress"]["completed"], false);
    assert_eq!(first["history_recorded"], false);
    assert_eq!(first["play_count"], 0);
    assert!(
        first["progress"]["updated_at"]
            .as_i64()
            .is_some_and(|v| v > 0)
    );

    // Continue shelf shows the in-progress track for the caller only.
    let admin_home = admin.get("/api/v1/listen/home").await.json_value();
    let continue_titles: Vec<String> = admin_home["continue_tracks"]
        .as_array()
        .expect("continue_tracks")
        .iter()
        .filter_map(|track| track["title"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(continue_titles, vec![TITLE_MORNING]);
    let member_home = member.get("/api/v1/listen/home").await.json_value();
    assert!(
        member_home["continue_tracks"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    let history_empty = admin.get("/api/v1/listen/history").await.json_value();
    assert!(history_empty["items"].as_array().is_some_and(Vec::is_empty));

    // --- >= 30 s: an open history row is created ---------------------------
    let second = admin
        .post(
            &path,
            Some(serde_json::json!({ "position_ms": 40_000, "completed": false })),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.text());
    let second = second.json_value();
    assert_eq!(
        second["progress"]["duration_ms"], 180_000,
        "probed duration fallback"
    );
    assert_eq!(second["history_recorded"], true);
    assert_eq!(second["play_count"], 0);
    let history = admin.get("/api/v1/listen/history").await.json_value();
    let items = history["items"].as_array().expect("history items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["track"]["id"], seeded.morning_id);
    assert_eq!(items[0]["track"]["title"], TITLE_MORNING);
    assert_eq!(items[0]["track"]["artist_name"], ARTIST_ADA);
    assert_eq!(items[0]["position_ms"], 40_000);
    assert_eq!(items[0]["duration_ms"], 180_000);
    assert_eq!(items[0]["completed"], false);
    assert!(items[0]["played_at"].as_i64().is_some_and(|v| v > 0));
    // History is per-account.
    assert!(
        member.get("/api/v1/listen/history").await.json_value()["items"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );

    // --- completion closes the open row and bumps play_count once ----------
    let third = admin
        .post(
            &path,
            Some(serde_json::json!({
                "position_ms": 180_000,
                "duration_ms": 180_000,
                "completed": true
            })),
        )
        .await;
    assert_eq!(third.status, StatusCode::OK, "{}", third.text());
    let third = third.json_value();
    assert_eq!(third["progress"]["completed"], true);
    assert_eq!(third["history_recorded"], true);
    assert_eq!(third["play_count"], 1);

    // Retried completion within the dedupe window does not double count.
    let retry = admin
        .post(
            &path,
            Some(serde_json::json!({
                "position_ms": 180_000,
                "duration_ms": 180_000,
                "completed": true
            })),
        )
        .await
        .json_value();
    assert_eq!(retry["play_count"], 1, "completion retries are idempotent");
    let detail = admin
        .get(&format!("/api/v1/listen/tracks/{}", seeded.morning_id))
        .await
        .json_value();
    assert_eq!(detail["play_count"], 1);
    assert!(detail["last_played_at"].as_i64().is_some_and(|v| v > 0));
    assert_eq!(detail["progress"]["completed"], true);
    assert_eq!(detail["track"]["liked"], false);
    let history = admin.get("/api/v1/listen/history").await.json_value();
    let items = history["items"].as_array().expect("history items");
    assert_eq!(
        items.len(),
        1,
        "completion updates the open row, not inserts"
    );
    assert_eq!(items[0]["completed"], true);
    assert_eq!(items[0]["position_ms"], 180_000);

    // Completed tracks leave the continue shelf.
    let admin_home = admin.get("/api/v1/listen/home").await.json_value();
    assert!(
        admin_home["continue_tracks"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );

    // --- replay: a new open row + second completion => play_count 2 --------
    let replay_start = admin
        .post(
            &path,
            Some(serde_json::json!({ "position_ms": 5_000, "completed": false })),
        )
        .await
        .json_value();
    assert_eq!(
        replay_start["history_recorded"], false,
        "5 s is below threshold"
    );
    assert_eq!(replay_start["play_count"], 1);
    let replay_mid = admin
        .post(
            &path,
            Some(serde_json::json!({ "position_ms": 31_000, "completed": false })),
        )
        .await
        .json_value();
    assert_eq!(replay_mid["history_recorded"], true);
    assert_eq!(replay_mid["play_count"], 1);
    let replay_end = admin
        .post(
            &path,
            Some(serde_json::json!({
                "position_ms": 180_000,
                "duration_ms": 180_000,
                "completed": true
            })),
        )
        .await
        .json_value();
    assert_eq!(replay_end["play_count"], 2, "second completed play");
    let history = admin.get("/api/v1/listen/history").await.json_value();
    let items = history["items"].as_array().expect("history items");
    assert_eq!(items.len(), 2, "replay creates a second history row");
    assert!(items.iter().all(|item| item["completed"] == true));
    assert!(
        items
            .iter()
            .all(|item| item["track"]["id"] == seeded.morning_id)
    );

    // --- history pagination (newest first, keyset cursor) ------------------
    for (track_id, duration) in [
        (seeded.city_id, 150_000i64),
        (seeded.evening_id, 200_000),
        (seeded.first_track_id, 120_000),
    ] {
        let response = admin
            .post(
                &progress_path(track_id),
                Some(serde_json::json!({
                    "position_ms": duration,
                    "completed": true
                })),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    }
    let page1 = admin
        .get("/api/v1/listen/history?limit=2")
        .await
        .json_value();
    let first_titles: Vec<&str> = page1["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["track"]["title"].as_str())
        .collect();
    assert_eq!(first_titles, vec![TITLE_FIRST, TITLE_EVENING]);
    let cursor = page1["page"]["next_cursor"]
        .as_str()
        .expect("history cursor")
        .to_owned();
    let mut seen: Vec<String> = first_titles.iter().map(|s| (*s).to_owned()).collect();
    let mut cursor = Some(cursor);
    while let Some(raw) = cursor.take() {
        let page = admin
            .get(&format!("/api/v1/listen/history?limit=2&cursor={raw}"))
            .await
            .json_value();
        for item in page["items"].as_array().expect("items") {
            seen.push(
                item["track"]["title"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
        cursor = page["page"]["next_cursor"].as_str().map(str::to_owned);
    }
    assert_eq!(
        seen,
        vec![
            TITLE_FIRST.to_owned(),
            TITLE_EVENING.to_owned(),
            TITLE_CITY.to_owned(),
            TITLE_MORNING.to_owned(),
            TITLE_MORNING.to_owned(),
        ],
        "newest play first; replay rows ordered by history id desc"
    );
    let bad_cursor = admin
        .get("/api/v1/listen/history?cursor=not-a-cursor")
        .await;
    assert_eq!(bad_cursor.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Per-track play counts are independent.
    let detail = admin
        .get(&format!("/api/v1/listen/tracks/{}", seeded.city_id))
        .await
        .json_value();
    assert_eq!(detail["play_count"], 1);
    assert_eq!(detail["progress"]["completed"], true);
}

#[tokio::test]
async fn likes_toggle_acl_and_liked_filter() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);

    // Member likes a granted track; admin likes a hidden-library track.
    let liked = member
        .post(
            &like_path(seeded.city_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(liked.status, StatusCode::OK, "{}", liked.text());
    assert_eq!(liked.json_value()["ok"], true);
    // Idempotent toggle.
    let again = member
        .post(
            &like_path(seeded.city_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(again.status, StatusCode::OK);
    let hidden_like = admin
        .post(
            &like_path(seeded.secret_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(hidden_like.status, StatusCode::OK, "{}", hidden_like.text());

    let member_likes = member.get("/api/v1/listen/likes").await;
    assert_eq!(
        member_likes.status,
        StatusCode::OK,
        "{}",
        member_likes.text()
    );
    let member_likes = member_likes.json_value();
    let member_items = member_likes["items"].as_array().expect("items");
    assert_eq!(member_items.len(), 1);
    assert_eq!(member_items[0]["id"], seeded.city_id);
    assert_eq!(member_items[0]["title"], TITLE_CITY);
    assert_eq!(member_items[0]["liked"], true);
    assert!(member_items[0]["cover_url"].is_string());
    assert!(!member_likes.to_string().contains(TITLE_SECRET));

    let admin_likes = admin.get("/api/v1/listen/likes").await.json_value();
    let admin_items = admin_likes["items"].as_array().expect("items");
    assert_eq!(admin_items.len(), 1);
    assert_eq!(admin_items[0]["id"], seeded.secret_id);
    assert_eq!(admin_items[0]["liked"], true);

    // Track detail + library listing reflect the caller's like state.
    let city = member
        .get(&format!("/api/v1/listen/tracks/{}", seeded.city_id))
        .await
        .json_value();
    assert_eq!(city["track"]["liked"], true);
    let morning = member
        .get(&format!("/api/v1/listen/tracks/{}", seeded.morning_id))
        .await
        .json_value();
    assert_eq!(morning["track"]["liked"], false);
    let liked_filter = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?liked=true",
            seeded.music_lib
        ))
        .await
        .json_value();
    let liked_titles: Vec<&str> = liked_filter["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect();
    assert_eq!(liked_titles, vec![TITLE_CITY]);
    let unliked_filter = member
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?liked=false",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(unliked_filter["page"]["total"], 3);
    // Admin's liked-filter on the same library has no likes there.
    let admin_liked_filter = admin
        .get(&format!(
            "/api/v1/listen/libraries/{}/tracks?liked=true",
            seeded.music_lib
        ))
        .await
        .json_value();
    assert_eq!(admin_liked_filter["page"]["total"], 0);

    // Unlike removes it again.
    let unliked = member
        .post(
            &like_path(seeded.city_id),
            Some(serde_json::json!({ "liked": false })),
        )
        .await;
    assert_eq!(unliked.status, StatusCode::OK);
    let member_likes = member.get("/api/v1/listen/likes").await.json_value();
    assert!(member_likes["items"].as_array().is_some_and(Vec::is_empty));

    // Likes on an ungranted track are rejected for the member.
    let forbidden = member
        .post(
            &like_path(seeded.secret_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let forbidden_progress = member
        .post(
            &progress_path(seeded.secret_id),
            Some(serde_json::json!({ "position_ms": 1000, "completed": false })),
        )
        .await;
    assert_eq!(forbidden_progress.status, StatusCode::FORBIDDEN);
    let forbidden_history = member.get("/api/v1/listen/libraries/999999/tracks").await;
    assert_eq!(forbidden_history.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn progress_requires_scope_csrf_and_valid_body() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let anonymous = seeded.app.anonymous();
    let path = progress_path(seeded.morning_id);

    // Anonymous => 401; read-only key => 403 on both mutations.
    assert_eq!(
        anonymous
            .post(&path, Some(serde_json::json!({ "position_ms": 0 })))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let read_only_key = seeded
        .app
        .create_key(seeded.admin_id, &[ApiKeyScope::ReadListen])
        .await;
    let read_only = seeded.app.client(&read_only_key);
    let forbidden = read_only
        .post(
            &path,
            Some(serde_json::json!({ "position_ms": 1000, "completed": false })),
        )
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    assert_eq!(
        forbidden
            .json_value()
            .pointer("/error/details/required_scope")
            .and_then(|v| v.as_str()),
        Some("write:progress")
    );
    assert_eq!(
        read_only
            .post(
                &like_path(seeded.morning_id),
                Some(serde_json::json!({ "liked": true })),
            )
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Validation: negative positions, missing position, bad JSON.
    for body in [
        serde_json::json!({ "position_ms": -1, "completed": false }),
        serde_json::json!({ "position_ms": 1000, "duration_ms": -5, "completed": false }),
        serde_json::json!({ "completed": true }),
    ] {
        let response = admin.post(&path, Some(body.clone())).await;
        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "body {body}: {}",
            response.text()
        );
    }
    let history = admin.get("/api/v1/listen/history").await.json_value();
    assert!(history["items"].as_array().is_some_and(Vec::is_empty));
    let detail = admin
        .get(&format!("/api/v1/listen/tracks/{}", seeded.morning_id))
        .await
        .json_value();
    assert!(
        detail["progress"].is_null(),
        "invalid updates must not persist"
    );

    // Cookie sessions require CSRF for mutations; Bearer keys are exempt.
    let session = seeded.app.login("admin", "admin-pass-123").await;
    let no_csrf = TestClient {
        app: session.app.clone(),
        bearer: None,
        cookies: session.cookies.clone(),
        csrf: String::new(),
    };
    let rejected = no_csrf
        .post(
            &progress_path(seeded.evening_id),
            Some(serde_json::json!({ "position_ms": 1000, "completed": false })),
        )
        .await;
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    assert_eq!(rejected.error_code().as_deref(), Some("invalid_csrf"));
    let accepted = session
        .post(
            &progress_path(seeded.evening_id),
            Some(serde_json::json!({ "position_ms": 1000, "completed": false })),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.text());
    assert_eq!(accepted.json_value()["progress"]["position_ms"], 1000);
    // Session-scoped likes also require CSRF.
    let rejected_like = no_csrf
        .post(
            &like_path(seeded.evening_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(rejected_like.error_code().as_deref(), Some("invalid_csrf"));
    let accepted_like = session
        .post(
            &like_path(seeded.evening_id),
            Some(serde_json::json!({ "liked": true })),
        )
        .await;
    assert_eq!(accepted_like.status, StatusCode::OK);
}
