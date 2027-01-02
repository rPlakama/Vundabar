//! Listen ACL isolation, cover artwork and Range/HEAD direct streaming tests.

use axum::http::StatusCode;
use vundabar_types::ApiKeyScope;

use super::support::*;

#[tokio::test]
async fn acl_isolation_blocks_cross_library_access() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);

    // Ungranted library listings / details => 403.
    for path in [
        format!("/api/v1/listen/libraries/{}/albums", seeded.hidden_lib),
        format!("/api/v1/listen/libraries/{}/tracks", seeded.hidden_lib),
        format!("/api/v1/listen/albums/{}", seeded.hidden_album_id),
        format!("/api/v1/listen/artists/{}", seeded.gamma_id),
        format!("/api/v1/listen/tracks/{}", seeded.secret_id),
        format!(
            "/api/v1/listen/artwork/albums/{}/cover",
            seeded.hidden_album_id
        ),
        format!("/api/v1/listen/stream/direct/{}", seeded.secret_audio_id),
    ] {
        let response = member.get(&path).await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "member must not access {path}: {}",
            response.text()
        );
    }

    // Admin can access the hidden library (ACL bypass by admin role).
    for path in [
        format!("/api/v1/listen/albums/{}", seeded.hidden_album_id),
        format!("/api/v1/listen/artists/{}", seeded.gamma_id),
        format!("/api/v1/listen/tracks/{}", seeded.secret_id),
        format!("/api/v1/listen/stream/direct/{}", seeded.secret_audio_id),
    ] {
        let response = admin.get(&path).await;
        assert_eq!(response.status, StatusCode::OK, "admin {path}");
    }

    // Granted library ids for a member still require `read:listen` scope.
    let watch_only_key = seeded
        .app
        .create_key(seeded.member_id, &[ApiKeyScope::ReadWatch])
        .await;
    let watch_only = seeded.app.client(&watch_only_key);
    for path in [
        "/api/v1/listen/home".to_owned(),
        format!("/api/v1/listen/libraries/{}/albums", seeded.music_lib),
        format!("/api/v1/listen/tracks/{}", seeded.morning_id),
        format!("/api/v1/listen/stream/direct/{}", seeded.morning_audio_id),
    ] {
        let response = watch_only.get(&path).await;
        assert_eq!(
            response.status,
            StatusCode::FORBIDDEN,
            "read:watch key must not read Listen {path}"
        );
    }

    // Unknown ids => 404 (no existence leak through 403).
    for path in [
        "/api/v1/listen/albums/999999",
        "/api/v1/listen/artists/999999",
        "/api/v1/listen/tracks/999999",
        "/api/v1/listen/libraries/999999/albums",
        "/api/v1/listen/stream/direct/999999",
    ] {
        assert_eq!(
            admin.get(path).await.status,
            StatusCode::NOT_FOUND,
            "path {path}"
        );
    }

    // Cross-space library ids are reported as 404, never as a Listen library.
    let watch_root = seeded.app.library_root("watch-space");
    let now = crate::db::now_ms();
    let watch_lib = sqlx::query(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES ('Films', 'watch', 'films', ?1, '{}', 0, ?2)",
    )
    .bind(watch_root.to_string_lossy().into_owned())
    .bind(now)
    .execute(seeded.app.state.db.library())
    .await
    .expect("insert watch library")
    .last_insert_rowid();
    let cross = admin
        .get(&format!("/api/v1/listen/libraries/{watch_lib}/albums"))
        .await;
    assert_eq!(cross.status, StatusCode::NOT_FOUND);
    assert_eq!(
        cross
            .json_value()
            .pointer("/error/message")
            .and_then(|v| v.as_str()),
        Some("listen library not found")
    );
}

#[tokio::test]
async fn cover_artwork_route_etag_and_304() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let anonymous = seeded.app.anonymous();

    let cover_path = format!("/api/v1/listen/artwork/albums/{}/cover", seeded.dawn_id);
    let response = admin.get(&cover_path).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/png")
    );
    assert_eq!(
        response.header("cache-control").as_deref(),
        Some("private, no-cache")
    );
    let etag = response.header("etag").expect("etag header");
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "strong etag: {etag}"
    );
    let expected = sample_png([200, 40, 40]);
    assert_eq!(response.body.as_ref(), expected.as_slice());
    assert_eq!(
        response.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );

    // Conditional request => 304 with empty body and the same ETag.
    let not_modified = admin
        .get_with(&cover_path, &[("if-none-match", &etag)])
        .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);
    assert!(not_modified.body.is_empty());
    assert_eq!(not_modified.header("etag").as_deref(), Some(etag.as_str()));

    // Versioned URL gets immutable cache headers.
    let versioned = admin.get(&format!("{cover_path}?v=deadbeef")).await;
    assert_eq!(versioned.status, StatusCode::OK);
    assert_eq!(
        versioned.header("cache-control").as_deref(),
        Some("private, max-age=86400, immutable")
    );

    // Sibling cover for Night.
    let night_cover = admin
        .get(&format!(
            "/api/v1/listen/artwork/albums/{}/cover",
            seeded.night_id
        ))
        .await;
    assert_eq!(night_cover.status, StatusCode::OK);
    assert_eq!(
        night_cover.body.as_ref(),
        sample_png([20, 80, 200]).as_slice()
    );

    // Album without artwork => 404 (never fabricated bytes).
    let missing = admin
        .get(&format!(
            "/api/v1/listen/artwork/albums/{}/cover",
            seeded.first_id
        ))
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.error_code().as_deref(), Some("not_found"));

    // ACL + auth on the artwork route.
    assert_eq!(
        anonymous.get(&cover_path).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        member.get(&cover_path).await.status,
        StatusCode::OK,
        "granted library cover"
    );
    assert_eq!(
        member
            .get(&format!(
                "/api/v1/listen/artwork/albums/{}/cover",
                seeded.hidden_album_id
            ))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        admin
            .get("/api/v1/listen/artwork/albums/999999/cover")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn stream_direct_range_head_etag_and_acl() {
    let seeded = seed_app().await;
    let admin = seeded.app.client(&seeded.admin_key);
    let member = seeded.app.client(&seeded.member_key);
    let anonymous = seeded.app.anonymous();
    let file = std::fs::read(&seeded.morning_path).expect("read fixture flac");
    let total = file.len();
    let path = format!("/api/v1/listen/stream/direct/{}", seeded.morning_audio_id);

    // --- plain GET streams the original bytes ------------------------------
    let full = admin.get(&path).await;
    assert_eq!(full.status, StatusCode::OK, "{}", full.text());
    assert_eq!(full.header("content-type").as_deref(), Some("audio/flac"));
    assert_eq!(full.header("accept-ranges").as_deref(), Some("bytes"));
    assert_eq!(
        full.header("content-disposition").as_deref(),
        Some("inline")
    );
    assert_eq!(full.header("content-length"), Some(total.to_string()));
    let etag = full.header("etag").expect("etag");
    assert!(etag.starts_with("W/\""), "weak media etag: {etag}");
    assert_eq!(full.body.as_ref(), file.as_slice(), "full body is the file");

    // --- HEAD: headers only, no body ---------------------------------------
    let head = admin.head(&path).await;
    assert_eq!(head.status, StatusCode::OK);
    assert_eq!(head.header("content-length"), Some(total.to_string()));
    assert_eq!(head.header("content-type").as_deref(), Some("audio/flac"));
    assert_eq!(head.header("accept-ranges").as_deref(), Some("bytes"));
    assert_eq!(head.header("etag"), Some(etag.clone()));
    assert!(head.body.is_empty(), "HEAD must not send a body");

    // --- single byte ranges => 206 -----------------------------------------
    let first = admin.get_with(&path, &[("range", "bytes=0-99")]).await;
    assert_eq!(first.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        first.header("content-range"),
        Some(format!("bytes 0-99/{total}"))
    );
    assert_eq!(first.header("content-length"), Some("100".to_owned()));
    assert_eq!(first.body.as_ref(), &file[..100]);

    let suffix = admin.get_with(&path, &[("range", "bytes=-64")]).await;
    assert_eq!(suffix.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        suffix.header("content-range"),
        Some(format!("bytes {}-{}/{total}", total - 64, total - 1))
    );
    assert_eq!(suffix.body.as_ref(), &file[total - 64..]);

    let open_ended = admin.get_with(&path, &[("range", "bytes=100-")]).await;
    assert_eq!(open_ended.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        open_ended.header("content-range"),
        Some(format!("bytes 100-{}/{total}", total - 1))
    );
    assert_eq!(open_ended.body.as_ref(), &file[100..]);

    // HEAD + Range => 206 header-only.
    let head_range = admin.head_with(&path, &[("range", "bytes=0-99")]).await;
    assert_eq!(head_range.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(head_range.header("content-length"), Some("100".to_owned()));
    assert_eq!(
        head_range.header("content-range"),
        Some(format!("bytes 0-99/{total}"))
    );
    assert!(head_range.body.is_empty());

    // --- If-Range: matching ETag keeps the range, mismatched => full 200 ---
    let if_range_ok = admin
        .get_with(
            &path,
            &[("range", "bytes=0-9"), ("if-range", etag.as_str())],
        )
        .await;
    assert_eq!(if_range_ok.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(if_range_ok.body.as_ref(), &file[..10]);
    let if_range_stale = admin
        .get_with(
            &path,
            &[("range", "bytes=0-9"), ("if-range", "W/\"stale-etag\"")],
        )
        .await;
    assert_eq!(if_range_stale.status, StatusCode::OK);
    assert_eq!(
        if_range_stale.header("content-length"),
        Some(total.to_string())
    );
    assert_eq!(if_range_stale.body.as_ref(), file.as_slice());

    // --- unsatisfiable / invalid ranges => 416 -----------------------------
    for raw in [
        format!("bytes={total}-"),
        "bytes=abc".to_owned(),
        "bytes=0-1,2-3".to_owned(),
        "bytes=500-100".to_owned(),
    ] {
        let response = admin.get_with(&path, &[("range", raw.as_str())]).await;
        assert_eq!(
            response.status,
            StatusCode::RANGE_NOT_SATISFIABLE,
            "range {raw}"
        );
        assert_eq!(
            response.header("content-range"),
            Some(format!("bytes */{total}"))
        );
        assert_eq!(response.header("accept-ranges").as_deref(), Some("bytes"));
        assert!(response.body.is_empty());
    }

    // --- ACL / auth on the stream ------------------------------------------
    assert_eq!(anonymous.get(&path).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        member.get(&path).await.status,
        StatusCode::OK,
        "granted library stream"
    );
    let hidden_stream = format!("/api/v1/listen/stream/direct/{}", seeded.secret_audio_id);
    let forbidden = member.get(&hidden_stream).await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    assert_eq!(forbidden.error_code().as_deref(), Some("forbidden"));
    assert_eq!(
        member.head(&hidden_stream).await.status,
        StatusCode::FORBIDDEN,
        "HEAD is authorized too"
    );
    let watch_only_key = seeded
        .app
        .create_key(seeded.member_id, &[ApiKeyScope::ReadWatch])
        .await;
    assert_eq!(
        seeded.app.client(&watch_only_key).get(&path).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        admin
            .get("/api/v1/listen/stream/direct/999999")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}
