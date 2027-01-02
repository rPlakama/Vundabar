//! Subsonic Range streaming, scrobble and cover-art tests.

use axum::http::StatusCode;
use vundabar_types::ApiKeyScope;

use super::subsonic::{error_code, failed, ok_status};
use super::support::*;

#[tokio::test]
async fn subsonic_stream_scrobble_and_cover_art() {
    let seeded = seed_app().await;
    let member = seeded.app.client(&seeded.member_key);
    let anonymous = seeded.app.anonymous();
    let mkey = seeded.member_key.as_str();
    let file = std::fs::read(&seeded.morning_path).expect("fixture bytes");
    let total = file.len();
    let stream_path = format!("/rest/stream?id={}&apiKey={mkey}", seeded.morning_id);

    // --- stream: full body identical to the original file ------------------
    let full = member.get(&stream_path).await;
    assert_eq!(full.status, StatusCode::OK, "{}", full.text());
    assert_eq!(full.header("content-type").as_deref(), Some("audio/flac"));
    assert_eq!(full.header("accept-ranges").as_deref(), Some("bytes"));
    assert_eq!(full.header("content-length"), Some(total.to_string()));
    assert_eq!(full.body.as_ref(), file.as_slice());

    // Bearer auth + ignored bitrate/format hints.
    let bearer = member
        .get(&format!(
            "/rest/stream?id={}&maxBitRate=320&format=mp3",
            seeded.morning_id
        ))
        .await;
    assert_eq!(bearer.status, StatusCode::OK);
    assert_eq!(
        bearer.body.as_ref(),
        file.as_slice(),
        "original file is streamed (no transcode); maxBitRate is a hint"
    );

    // HEAD + Range + If-Range + 416.
    let head = member
        .head(&format!(
            "/rest/stream?id={}&apiKey={mkey}",
            seeded.morning_id
        ))
        .await;
    assert_eq!(head.status, StatusCode::OK);
    assert_eq!(head.header("content-length"), Some(total.to_string()));
    assert_eq!(head.header("accept-ranges").as_deref(), Some("bytes"));
    assert!(head.body.is_empty());
    let etag = head.header("etag").expect("stream etag");
    let ranged = member
        .get_with(&stream_path, &[("range", "bytes=0-99")])
        .await;
    assert_eq!(ranged.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        ranged.header("content-range"),
        Some(format!("bytes 0-99/{total}"))
    );
    assert_eq!(ranged.body.as_ref(), &file[..100]);
    let if_range_ok = member
        .get_with(
            &stream_path,
            &[("range", "bytes=10-19"), ("if-range", etag.as_str())],
        )
        .await;
    assert_eq!(if_range_ok.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(if_range_ok.body.as_ref(), &file[10..20]);
    let if_range_stale = member
        .get_with(
            &stream_path,
            &[("range", "bytes=0-9"), ("if-range", "W/\"stale\"")],
        )
        .await;
    assert_eq!(if_range_stale.status, StatusCode::OK);
    assert_eq!(if_range_stale.body.as_ref(), file.as_slice());
    let unsatisfiable = member
        .get_with(
            &stream_path,
            &[("range", format!("bytes={total}-").as_str())],
        )
        .await;
    assert_eq!(unsatisfiable.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        unsatisfiable.header("content-range"),
        Some(format!("bytes */{total}"))
    );
    // `.view` alias.
    let legacy = member
        .get(&format!(
            "/rest/stream.view?id={}&apiKey={mkey}",
            seeded.morning_id
        ))
        .await;
    assert_eq!(legacy.status, StatusCode::OK);
    assert_eq!(legacy.body.as_ref(), file.as_slice());

    // stream authorization failures => failed envelopes.
    let anonymous_stream = failed(
        &anonymous
            .get(&format!("/rest/stream?id={}", seeded.morning_id))
            .await,
    );
    assert_eq!(error_code(&anonymous_stream), 40);
    let hidden_stream = failed(
        &member
            .get(&format!(
                "/rest/stream?id={}&apiKey={mkey}",
                seeded.secret_id
            ))
            .await,
    );
    assert_eq!(error_code(&hidden_stream), 50);
    let unknown_stream = failed(
        &member
            .get(&format!("/rest/stream?id=999999&apiKey={mkey}"))
            .await,
    );
    assert_eq!(error_code(&unknown_stream), 70);
    // A key without `read:listen` cannot stream; a read-only Listen key cannot
    // scrobble (requires `write:progress`).
    let no_listen_key = seeded
        .app
        .create_key(seeded.member_id, &[ApiKeyScope::ReadWatch])
        .await;
    let scope_denied = failed(
        &seeded
            .app
            .client(&no_listen_key)
            .get(&format!(
                "/rest/stream?id={}&apiKey={no_listen_key}",
                seeded.morning_id
            ))
            .await,
    );
    assert_eq!(error_code(&scope_denied), 50);
    let read_only_key = seeded
        .app
        .create_key(seeded.member_id, &[ApiKeyScope::ReadListen])
        .await;
    let read_only = seeded.app.client(&read_only_key);

    // --- scrobble ----------------------------------------------------------
    let now = crate::db::now_ms();
    let played_at = now - 30_000;
    let scrobble = member
        .get(&format!(
            "/rest/scrobble?id={}&time={played_at}&submission=true&apiKey={mkey}",
            seeded.city_id
        ))
        .await;
    assert_eq!(ok_status(&scrobble)["status"], "ok");
    let history: (i64, i64, i64) = sqlx::query_as(
        "SELECT played_at, position_ms, duration_ms FROM listen_play_history WHERE track_id = ?1 AND account_id = ?2 ORDER BY id DESC LIMIT 1",
    )
    .bind(seeded.city_id)
    .bind(seeded.member_id)
    .fetch_one(seeded.app.state.db.library())
    .await
    .expect("history row");
    assert_eq!(history.0, played_at);
    assert_eq!(history.1, 150_000);
    assert_eq!(history.2, 150_000);
    let play_count: i64 = sqlx::query_scalar("SELECT play_count FROM listen_tracks WHERE id = ?1")
        .bind(seeded.city_id)
        .fetch_one(seeded.app.state.db.library())
        .await
        .expect("play count");
    assert_eq!(play_count, 1);
    let progress: (i64, i64, i64) = sqlx::query_as(
        "SELECT position_ms, duration_ms, completed FROM listen_progress WHERE track_id = ?1 AND account_id = ?2",
    )
    .bind(seeded.city_id)
    .bind(seeded.member_id)
    .fetch_one(seeded.app.state.db.library())
    .await
    .expect("progress row");
    assert_eq!(progress, (150_000, 150_000, 1));

    // `submission=false` ("now playing") is validated but writes no state.
    let now_playing = ok_status(
        &member
            .get(&format!(
                "/rest/scrobble?id={}&submission=false&apiKey={mkey}",
                seeded.morning_id
            ))
            .await,
    );
    assert_eq!(now_playing["status"], "ok");
    let morning_history: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM listen_play_history WHERE track_id = ?1 AND account_id = ?2",
    )
    .bind(seeded.morning_id)
    .bind(seeded.member_id)
    .fetch_one(seeded.app.state.db.library())
    .await
    .expect("morning history");
    assert_eq!(morning_history, 0);
    let morning_progress: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM listen_progress WHERE track_id = ?1 AND account_id = ?2",
    )
    .bind(seeded.morning_id)
    .bind(seeded.member_id)
    .fetch_one(seeded.app.state.db.library())
    .await
    .expect("morning progress");
    assert_eq!(morning_progress, 0);

    // A future `time` is clamped to the present; multiple ids are accepted.
    let future = now + 3_600_000;
    let multi = ok_status(
        &member
            .get(&format!(
                "/rest/scrobble?id={},{}&time={future}&submission=true&apiKey={mkey}",
                seeded.first_track_id, seeded.evening_id
            ))
            .await,
    );
    assert_eq!(multi["status"], "ok");
    let future_rows: Vec<i64> = sqlx::query_scalar(
        "SELECT played_at FROM listen_play_history WHERE track_id IN (?1, ?2) AND account_id = ?3",
    )
    .bind(seeded.first_track_id)
    .bind(seeded.evening_id)
    .bind(seeded.member_id)
    .fetch_all(seeded.app.state.db.library())
    .await
    .expect("future rows");
    assert_eq!(future_rows.len(), 2);
    let after = crate::db::now_ms();
    assert!(
        future_rows.iter().all(|played| *played <= after),
        "future timestamps are clamped to now: {future_rows:?} <= {after}"
    );

    // Scrobble authorization: hidden track => 50; read-only key => 50.
    let hidden_scrobble = failed(
        &member
            .get(&format!(
                "/rest/scrobble?id={}&apiKey={mkey}",
                seeded.secret_id
            ))
            .await,
    );
    assert_eq!(error_code(&hidden_scrobble), 50);
    let scope_denied_scrobble = failed(
        &read_only
            .get(&format!(
                "/rest/scrobble?id={}&apiKey={read_only_key}",
                seeded.morning_id
            ))
            .await,
    );
    assert_eq!(error_code(&scope_denied_scrobble), 50);

    // --- getCoverArt -------------------------------------------------------
    let cover = member
        .get(&format!(
            "/rest/getCoverArt?id=al-{}&apiKey={mkey}",
            seeded.dawn_id
        ))
        .await;
    assert_eq!(cover.status, StatusCode::OK, "{}", cover.text());
    assert_eq!(cover.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(cover.body.as_ref(), sample_png([200, 40, 40]).as_slice());
    let cover_etag = cover.header("etag").expect("cover etag");
    let not_modified = member
        .get_with(
            &format!("/rest/getCoverArt?id=al-{}&apiKey={mkey}", seeded.dawn_id),
            &[("if-none-match", cover_etag.as_str())],
        )
        .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    assert!(not_modified.body.is_empty());
    // Bare numeric id resolves to the album too.
    let bare = member
        .get(&format!(
            "/rest/getCoverArt?id={}&apiKey={mkey}",
            seeded.dawn_id
        ))
        .await;
    assert_eq!(bare.status, StatusCode::OK);
    assert_eq!(bare.body.as_ref(), sample_png([200, 40, 40]).as_slice());
    // `ar-{artist}` => first covered album of the artist (Night sibling cover).
    let artist_cover = member
        .get(&format!(
            "/rest/getCoverArt?id=ar-{}&apiKey={mkey}",
            seeded.ada_id
        ))
        .await;
    assert_eq!(artist_cover.status, StatusCode::OK);
    assert_eq!(
        artist_cover.body.as_ref(),
        sample_png([20, 80, 200]).as_slice()
    );
    // Missing artwork is error 70 (no fabricated placeholder bytes).
    let no_cover = failed(
        &member
            .get(&format!(
                "/rest/getCoverArt?id=al-{}&apiKey={mkey}",
                seeded.first_id
            ))
            .await,
    );
    assert_eq!(error_code(&no_cover), 70);
    let hidden_cover = failed(
        &member
            .get(&format!(
                "/rest/getCoverArt?id=al-{}&apiKey={mkey}",
                seeded.hidden_album_id
            ))
            .await,
    );
    assert_eq!(error_code(&hidden_cover), 50);
    let unauth_cover = failed(
        &anonymous
            .get(&format!("/rest/getCoverArt?id=al-{}", seeded.dawn_id))
            .await,
    );
    assert_eq!(error_code(&unauth_cover), 40);
}
