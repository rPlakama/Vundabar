//! Watch subtitle / font attachment integration tests: embedded subrip/ASS
//! extraction to cached WebVTT, untouched `?format=raw` ASS/SRT serving,
//! sibling `.srt/.vtt/.ass` discovery and conversion, WebVTT sanitization,
//! coalesced concurrent extraction, MKV font attachment extraction and ACL
//! enforcement.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

mod common;
#[path = "watch_subtitles/subtitles_raw.rs"]
mod subtitles_raw;

use std::path::{Path, PathBuf};

use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const FIXTURE_MOVIE: &str = "Films/Test Film (2020)/Test Film (2020).mp4";
const FIXTURE_EPISODE: &str = "Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv";
const FIXTURE_EPISODE_SRT: &str = "Series/Test Show/Season 01/Test.Show.S01E01.en.srt";
const FILM_MF: i64 = 1;
const E01_ITEM: i64 = 2;
const E01_MF: i64 = 2;
/// SHA-256 of the deterministic 1004-byte `Font.ttf` fixture attachment.
const FIXTURE_FONT_SHA256: &str =
    "7921a2bdaf1982e45728c4b457d45ccdd26dfe09c2c46014102cb7a248d7328d";

const CUSTOM_VTT: &str = "WEBVTT\n\n00:00.000 --> 00:00.500\n<b>bold</b> <script>alert(1)</script> and <i onclick=\"x\">italic</i>\n";
const CUSTOM_ASS: &str = "[Script Info]\nScriptType: v4.00+\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:00.70,Default,,0,0,0,,Ass cue from sibling\n";
/// Valid WebVTT that FFmpeg/third-party tools emit: BOM, CRLF line endings,
/// `STYLE`/`REGION` header blocks, a `NOTE` comment and cue settings.
const STYLED_VTT: &str = "\u{feff}WEBVTT\r\n\r\nSTYLE\r\n::cue { color: red }\r\n\r\nREGION\r\nid:fred\r\nwidth:40%\r\n\r\nNOTE keep this comment\r\n\r\n00:00.000 --> 00:01.000 align:start position:10%\r\nStyled <b>cue</b>\r\n";

fn fixture_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/watch-library")
        .join(relative)
}

struct Seed {
    root: PathBuf,
    library_id: i64,
}

async fn run_sql(app: &TestApp, sql: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(app.state.db.library())
        .await
        .unwrap();
}

fn sql_literal(value: &str) -> String {
    value.replace('\'', "''")
}

/// Seed the film (item/media id 1) and E01 (item/media id 2) like the scanner:
/// film has no DB subtitle row (only video + audio); E01 has embedded subrip
/// (index 3), attachment stream + attachment row (index 4), and the external
/// `.en.srt` row (index 5, `is_external=1`, `ext_path`).
fn seed_sql(library_id: i64, root: &Path) -> String {
    let canon = |rel: &str| std::fs::canonicalize(root.join(rel)).unwrap();
    let film_path = canon(FIXTURE_MOVIE);
    let e01_path = canon(FIXTURE_EPISODE);
    let ext_path = canon(FIXTURE_EPISODE_SRT);
    let film_size = std::fs::metadata(&film_path).unwrap().len();
    let e01_size = std::fs::metadata(&e01_path).unwrap().len();
    let film = sql_literal(&film_path.to_string_lossy());
    let e01 = sql_literal(&e01_path.to_string_lossy());
    let ext = sql_literal(&ext_path.to_string_lossy());
    format!(
        r#"
INSERT INTO watch_items (id, library_id, kind, title, sort_title, duration_ms, added_at, updated_at) VALUES
 (1, {library_id}, 'film', 'Test Film', 'Test Film', 1500, 1000, 1000),
 (2, {library_id}, 'episode', 'Test Show S01E01', 'Test Show S01E01', 1521, 1000, 1000);
INSERT INTO watch_media_files (id, item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at) VALUES
 (1, 1, {library_id}, '{film}', {film_size}, 0, 'mp4', 1500, 320, 180, 'h264', 'aac', 1000),
 (2, 2, {library_id}, '{e01}', {e01_size}, 0, 'mkv', 1521, 320, 180, 'h264', 'aac', 1000);
INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, language, title, is_default, is_external, ext_path) VALUES
 (1, 0, 'video', 'h264', NULL, NULL, 1, 0, NULL),
 (1, 1, 'audio', 'aac', 'eng', NULL, 1, 0, NULL),
 (2, 0, 'video', 'h264', NULL, NULL, 1, 0, NULL),
 (2, 1, 'audio', 'aac', 'eng', 'English', 1, 0, NULL),
 (2, 2, 'audio', 'aac', 'jpn', 'Japanese', 0, 0, NULL),
 (2, 3, 'subtitle', 'subrip', 'eng', 'English', 0, 0, NULL),
 (2, 4, 'attachment', 'font/ttf', NULL, NULL, 0, 0, NULL),
 (2, 5, 'subtitle', 'subrip', 'en', NULL, 0, 1, '{ext}');
INSERT INTO watch_attachments (media_file_id, attachment_index, stream_index, file_name, mime_type) VALUES (2, 0, 4, 'Font.ttf', 'font/ttf');
"#
    )
}

/// One-film library rooted at a custom directory (for sibling `.vtt/.ass`
/// discovery tests where extra files are written next to a copied movie).
fn custom_film_sql(library_id: i64, movie: &Path) -> String {
    let movie = std::fs::canonicalize(movie).unwrap();
    let size = std::fs::metadata(&movie).unwrap().len();
    let path = sql_literal(&movie.to_string_lossy());
    format!(
        r#"
INSERT INTO watch_items (id, library_id, kind, title, sort_title, duration_ms, added_at, updated_at) VALUES (1, {library_id}, 'film', 'Test Film', 'Test Film', 1500, 1000, 1000);
INSERT INTO watch_media_files (id, item_id, library_id, fs_path, fs_size, fs_mtime_ns, container, duration_ms, width, height, video_codec, audio_codec, probed_at) VALUES (1, 1, {library_id}, '{path}', {size}, 0, 'mp4', 1500, 320, 180, 'h264', 'aac', 1000);
INSERT INTO watch_streams (media_file_id, stream_index, kind, codec, is_default) VALUES (1, 0, 'video', 'h264', 1), (1, 1, 'audio', 'aac', 1);
"#
    )
}

async fn seed_library(app: &TestApp, library_id: i64, root: &Path) -> Seed {
    let root = std::fs::canonicalize(root).unwrap();
    run_sql(app, &seed_sql(library_id, &root)).await;
    Seed { root, library_id }
}

async fn seed_watch(app: &TestApp) -> Seed {
    let root = std::fs::canonicalize(fixture_path("")).unwrap();
    let library_id = app
        .insert_library("Watch", "watch", "films", &root.to_string_lossy())
        .await;
    seed_library(app, library_id, &root).await
}

fn expect_ok(response: &TestResponse, what: &str) -> String {
    assert_eq!(
        response.status,
        200,
        "{what} failed: {} {}",
        response.status,
        response.text()
    );
    response.text()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fixture_tree(root: &Path) -> Vec<String> {
    fn visit(dir: &Path, out: &mut Vec<String>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, out);
                } else {
                    out.push(path.to_string_lossy().into_owned());
                }
            }
        }
    }
    let mut out = Vec::new();
    visit(root, &mut out);
    out.sort();
    out
}

#[tokio::test]
async fn embedded_subrip_is_extracted_to_webvtt_and_cached() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let before = fixture_tree(&seed.root);

    let url = format!("/api/v1/watch/subtitles/{E01_MF}/3");
    let response = admin.get(&url).await;
    let body = expect_ok(&response, "embedded subtitle");
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("text/vtt; charset=utf-8")
    );
    assert_eq!(
        response.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert!(body.starts_with("WEBVTT"), "body: {body}");
    assert!(body.contains("Embedded subtitle cue one."), "body: {body}");
    assert!(body.contains("Embedded subtitle cue two."), "body: {body}");
    assert!(
        !body.contains("External subtitle cue"),
        "embedded track must not leak external cues"
    );
    assert!(!body.contains("<script"), "WebVTT must be sanitized");

    // The extracted WebVTT is cached under cache_dir (outside the library) and
    // recorded in media.db:subtitle_cache.
    let row: (String, String, String) = sqlx::query_as(
        "SELECT codec, cache_path, format FROM subtitle_cache WHERE media_file_id = ?1 AND stream_index = 3",
    )
    .bind(E01_MF)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!((row.0.as_str(), row.2.as_str()), ("subrip", "vtt"));
    let cache_path = PathBuf::from(&row.1);
    let cache_root = std::fs::canonicalize(&app.state.config.cache_dir)
        .unwrap()
        .join("subtitles");
    assert!(
        cache_path.starts_with(&cache_root),
        "cache path {cache_path:?} outside {cache_root:?}"
    );
    assert!(!cache_path.starts_with(&seed.root));
    let cached = std::fs::read_to_string(&cache_path).unwrap();
    assert!(cached.starts_with("WEBVTT") && cached.contains("Embedded subtitle cue one."));

    // Second request is served from the cache with identical content.
    assert_eq!(expect_ok(&admin.get(&url).await, "cached subtitle"), body);

    // `?format=raw` extracts the untouched subrip stream (no WebVTT rewrite)
    // and caches it separately under `{media_id}-{stream_index}.raw.srt`.
    let raw = admin.get(&format!("{url}?format=raw")).await;
    let raw_body = expect_ok(&raw, "embedded raw subtitle");
    assert_eq!(
        raw.header("content-type").as_deref(),
        Some("application/x-subrip; charset=utf-8")
    );
    assert_eq!(
        raw.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        raw.header("cache-control").as_deref(),
        Some("private, max-age=300")
    );
    assert!(
        !raw_body.starts_with("WEBVTT"),
        "raw subrip must not be converted: {raw_body}"
    );
    assert!(
        raw_body.contains("00:00:00,000 --> 00:00:00,700"),
        "raw subrip keeps SRT timestamps: {raw_body}"
    );
    assert!(
        raw_body.contains("Embedded subtitle cue one."),
        "raw subrip cue: {raw_body}"
    );
    let raw_cache = cache_root.join(format!("{E01_MF}-3.raw.srt"));
    assert!(raw_cache.is_file(), "raw cache missing at {raw_cache:?}");
    assert_eq!(std::fs::read_to_string(&raw_cache).unwrap(), raw_body);
    assert_eq!(
        expect_ok(
            &admin.get(&format!("{url}?format=raw")).await,
            "cached raw subtitle"
        ),
        raw_body,
        "second raw request is served from the raw cache"
    );

    assert_eq!(
        before,
        fixture_tree(&seed.root),
        "subtitle extraction must not write into the library"
    );
}

#[tokio::test]
async fn external_siblings_and_scanner_rows_are_served_as_webvtt() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    seed_watch(&app).await;

    // Film: no DB subtitle row; the sibling `.srt` is discovered (index 1000).
    let film = admin
        .get(&format!("/api/v1/watch/subtitles/{FILM_MF}/1000"))
        .await;
    let film_body = expect_ok(&film, "film external srt");
    assert_eq!(
        film.header("content-type").as_deref(),
        Some("text/vtt; charset=utf-8")
    );
    assert!(film_body.starts_with("WEBVTT"));
    assert!(film_body.contains("Welcome to the fixture film."));
    assert!(film_body.contains("Enjoy the deterministic frames."));
    let film_cache: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM subtitle_cache WHERE media_file_id = ?1 AND stream_index = 1000 AND format = 'vtt'",
    )
    .bind(FILM_MF)
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(film_cache, 1, "converted external SRT must be cached");

    // E01: scanner-persisted external row (index 5) and embedded row (index 3).
    let external = admin
        .get(&format!("/api/v1/watch/subtitles/{E01_MF}/5"))
        .await;
    let external_body = expect_ok(&external, "episode external srt");
    assert!(external_body.starts_with("WEBVTT"));
    assert!(external_body.contains("External subtitle cue one."));
    assert!(external_body.contains("External subtitle cue two."));
    let embedded = expect_ok(
        &admin
            .get(&format!("/api/v1/watch/subtitles/{E01_MF}/3"))
            .await,
        "episode embedded",
    );
    assert!(embedded.contains("Embedded subtitle cue one."));
    assert_ne!(external_body, embedded);

    // Without the scanner row the same sibling is discovered as index 1000.
    run_sql(
        &app,
        "DELETE FROM watch_streams WHERE media_file_id = 2 AND stream_index = 5",
    )
    .await;
    let discovered = admin
        .get(&format!("/api/v1/watch/subtitles/{E01_MF}/1000"))
        .await;
    let discovered_body = expect_ok(&discovered, "discovered external srt");
    assert!(discovered_body.contains("External subtitle cue one."));

    // Unknown tracks/files and malformed ids use the typed error envelope.
    let missing_track = admin
        .get(&format!("/api/v1/watch/subtitles/{E01_MF}/999"))
        .await;
    assert_eq!(
        (missing_track.status, missing_track.error_code().as_deref()),
        (axum::http::StatusCode::NOT_FOUND, Some("not_found"))
    );
    let missing_file = admin.get("/api/v1/watch/subtitles/999999/0").await;
    assert_eq!(
        (missing_file.status, missing_file.error_code().as_deref()),
        (axum::http::StatusCode::NOT_FOUND, Some("not_found"))
    );
    let bad_index = admin
        .get(&format!("/api/v1/watch/subtitles/{E01_MF}/abc"))
        .await;
    assert_eq!(
        (bad_index.status, bad_index.error_code().as_deref()),
        (axum::http::StatusCode::BAD_REQUEST, Some("bad_request"))
    );
}

#[tokio::test]
async fn sibling_vtt_and_ass_convert_and_vtt_is_sanitized() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let custom = app.dir.path().join("watch-custom");
    std::fs::create_dir_all(&custom).unwrap();
    let movie = custom.join("Test Film (2020).mp4");
    std::fs::copy(fixture_path(FIXTURE_MOVIE), &movie).unwrap();
    std::fs::write(custom.join("Test Film (2020).en.vtt"), CUSTOM_VTT).unwrap();
    std::fs::write(custom.join("Test Film (2020).fr.vtt"), "this is not webvtt").unwrap();
    std::fs::write(custom.join("Test Film (2020).ja.ass"), CUSTOM_ASS).unwrap();
    std::fs::write(custom.join("Test Film (2020).zz.vtt"), STYLED_VTT).unwrap();
    let library_id = app
        .insert_library("Custom", "watch", "films", &custom.to_string_lossy())
        .await;
    run_sql(&app, &custom_film_sql(library_id, &movie)).await;

    // Sorted sibling names: en.vtt -> 1000, fr.vtt -> 1001, ja.ass -> 1002,
    // zz.vtt -> 1003.
    let vtt = admin
        .get(&format!("/api/v1/watch/subtitles/{FILM_MF}/1000"))
        .await;
    let body = expect_ok(&vtt, "sanitized vtt");
    assert!(body.starts_with("WEBVTT"));
    assert!(
        body.contains("<b>bold</b>"),
        "allowed WebVTT tag must survive: {body}"
    );
    assert!(
        body.contains("<i>italic</i>"),
        "attribute on an allowed tag is stripped, tag and text kept: {body}"
    );
    assert!(
        !body.contains("<script"),
        "script tag must be stripped: {body}"
    );
    assert!(
        !body.contains("alert(1)"),
        "script body must be stripped: {body}"
    );
    assert!(
        !body.contains("onclick"),
        "event handler attribute must be stripped: {body}"
    );

    let invalid = admin
        .get(&format!("/api/v1/watch/subtitles/{FILM_MF}/1001"))
        .await;
    assert_eq!(
        (invalid.status, invalid.error_code().as_deref()),
        (
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            Some("validation_failed")
        )
    );

    let ass = admin
        .get(&format!("/api/v1/watch/subtitles/{FILM_MF}/1002"))
        .await;
    let ass_body = expect_ok(&ass, "ass conversion");
    assert!(ass_body.starts_with("WEBVTT"));
    assert!(ass_body.contains("Ass cue from sibling"));
    let ass_cache: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM subtitle_cache WHERE media_file_id = 1 AND stream_index = 1002 AND codec = 'ass'",
    )
    .fetch_one(app.state.db.media())
    .await
    .unwrap();
    assert_eq!(ass_cache, 1);

    // Raw `?format=raw` serves the sibling `.ass` file untouched for jassub.
    let raw = admin
        .get(&format!(
            "/api/v1/watch/subtitles/{FILM_MF}/1002?format=raw"
        ))
        .await;
    let raw_body = expect_ok(&raw, "raw sibling ass");
    assert_eq!(
        raw.header("content-type").as_deref(),
        Some("text/x-ssa; charset=utf-8")
    );
    assert_eq!(
        raw.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        raw.header("cache-control").as_deref(),
        Some("private, max-age=300")
    );
    assert_eq!(
        raw_body, CUSTOM_ASS,
        "external raw ASS must be served byte-identically"
    );
    assert!(raw_body.contains("[Script Info]"));
    assert!(
        raw_body.contains("Dialogue: 0,0:00:00.00,0:00:00.70,Default,,0,0,0,,Ass cue from sibling")
    );

    // A valid WebVTT carrying BOM/CRLF, STYLE/REGION blocks and a NOTE comment
    // is accepted and sanitized rather than rejected as invalid.
    let styled = admin
        .get(&format!("/api/v1/watch/subtitles/{FILM_MF}/1003"))
        .await;
    let styled_body = expect_ok(&styled, "styled sibling vtt");
    assert!(styled_body.starts_with("WEBVTT"), "{styled_body}");
    assert!(
        styled_body.contains("Styled <b>cue</b>"),
        "cue payload must survive: {styled_body}"
    );
    assert!(
        styled_body.contains("align:start position:10%"),
        "cue settings must survive: {styled_body}"
    );
    assert!(
        styled_body.contains("NOTE keep this comment"),
        "NOTE comment is tolerated: {styled_body}"
    );
    assert!(
        !styled_body.contains("::cue"),
        "STYLE block CSS must be stripped: {styled_body}"
    );
    assert!(
        !styled_body.contains("id:fred"),
        "REGION block must be stripped: {styled_body}"
    );
    assert!(
        !styled_body.contains('\r'),
        "CRLF must be normalized: {styled_body}"
    );
}

#[tokio::test]
async fn font_attachment_is_extracted_cached_and_sniffable() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let before = fixture_tree(&seed.root);

    let url = format!("/api/v1/watch/fonts/{E01_MF}/0");
    let response = admin.get(&url).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.header("content-type").as_deref(), Some("font/ttf"));
    assert_eq!(
        response.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(response.body.len(), 1004);
    assert_eq!(
        &response.body[..4],
        &[0x00, 0x01, 0x00, 0x00],
        "TrueType sfnt magic"
    );
    assert_eq!(sha256_hex(&response.body), FIXTURE_FONT_SHA256);

    // Extracted into cache_dir/fonts, never into the library root.
    let cache_root = std::fs::canonicalize(&app.state.config.cache_dir)
        .unwrap()
        .join("fonts");
    let entries: Vec<PathBuf> = std::fs::read_dir(&cache_root)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "one cached font file expected: {entries:?}"
    );
    assert!(entries[0].starts_with(&cache_root) && !entries[0].starts_with(&seed.root));
    assert_eq!(std::fs::read(&entries[0]).unwrap(), response.body.as_ref());

    // Cache hit returns the same bytes; library stays untouched.
    let second = admin.get(&url).await;
    assert_eq!(
        (second.status, second.body.clone()),
        (axum::http::StatusCode::OK, response.body.clone())
    );
    assert_eq!(before, fixture_tree(&seed.root));

    // Unknown attachment / media / malformed index.
    let missing = admin.get(&format!("/api/v1/watch/fonts/{E01_MF}/1")).await;
    assert_eq!(
        (missing.status, missing.error_code().as_deref()),
        (axum::http::StatusCode::NOT_FOUND, Some("not_found"))
    );
    assert_eq!(
        admin.get("/api/v1/watch/fonts/999999/0").await.status,
        axum::http::StatusCode::NOT_FOUND
    );
    let bad_index = admin.get(&format!("/api/v1/watch/fonts/{E01_MF}/x")).await;
    assert_eq!(
        (bad_index.status, bad_index.error_code().as_deref()),
        (axum::http::StatusCode::BAD_REQUEST, Some("bad_request"))
    );
}

#[tokio::test]
async fn subtitle_and_font_endpoints_enforce_acl() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let subtitle_url = format!("/api/v1/watch/subtitles/{E01_MF}/3");
    let font_url = format!("/api/v1/watch/fonts/{E01_MF}/0");
    let anonymous = app.client();

    assert_eq!(anonymous.get(&subtitle_url).await.status, 401);
    assert_eq!(anonymous.get(&font_url).await.status, 401);

    let member_id = app.insert_account("viewer", "password123", "member").await;
    let member: TestClient = app.login("viewer", "password123").await;
    for url in [&subtitle_url, &font_url] {
        let response = member.get(url).await;
        assert_eq!(
            (response.status, response.error_code().as_deref()),
            (axum::http::StatusCode::FORBIDDEN, Some("forbidden")),
            "ungranted member on {url}"
        );
    }
    // Admin and the owning item remain accessible.
    assert_eq!(admin.get(&subtitle_url).await.status, 200);
    assert_eq!(admin.get(&font_url).await.status, 200);

    app.grant_access(member_id, seed.library_id).await;
    let subtitle = member.get(&subtitle_url).await;
    assert_eq!(subtitle.status, 200);
    assert!(subtitle.text().contains("Embedded subtitle cue one."));
    let font = member.get(&font_url).await;
    assert_eq!(
        (font.status, font.body.len()),
        (axum::http::StatusCode::OK, 1004)
    );

    // A Bearer key without `read:watch` is rejected even with a library grant.
    let created = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({ "name": "read-only", "scopes": ["read:read"] })),
        )
        .await;
    assert_eq!(created.status, 200, "create api key: {}", created.text());
    let created: Value = created.json();
    let token = created["token"].as_str().unwrap();
    let scoped = anonymous.with_bearer(token);
    let response = scoped.get(&subtitle_url).await;
    assert_eq!(
        (response.status, response.error_code().as_deref()),
        (axum::http::StatusCode::FORBIDDEN, Some("forbidden"))
    );
}

#[tokio::test]
async fn playback_and_session_endpoints_enforce_acl_and_csrf() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let seed = seed_watch(&app).await;
    let anonymous = app.client();
    let e01_info = format!("/api/v1/watch/items/{E01_ITEM}/playback-info");
    let direct_url = format!("/api/v1/watch/stream/direct/{FILM_MF}");

    // Anonymous callers get 401 on every playback surface.
    let response = anonymous.post(&e01_info, Some(json!({}))).await;
    assert_eq!(
        (response.status, response.error_code().as_deref()),
        (axum::http::StatusCode::UNAUTHORIZED, Some("unauthorized"))
    );
    assert_eq!(
        anonymous.get(&direct_url).await.status,
        axum::http::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        anonymous
            .get("/api/v1/watch/playback/sessions")
            .await
            .status,
        axum::http::StatusCode::UNAUTHORIZED
    );

    // Admin creates a session for the episode.
    let info = expect_ok(
        &admin.post(&e01_info, Some(json!({}))).await,
        "admin playback-info",
    );
    let info: Value = serde_json::from_str(&info).unwrap();
    let admin_session = info["session_id"].as_str().unwrap().to_owned();
    let admin_master = format!("/api/v1/watch/stream/hls/{admin_session}/master.m3u8");

    // Member without a library grant: 403 on item access + session streams,
    // empty session listing, and no session deletion.
    let member_id = app.insert_account("viewer", "password123", "member").await;
    let member = app.login("viewer", "password123").await;
    let response = member.post(&e01_info, Some(json!({}))).await;
    assert_eq!(
        (response.status, response.error_code().as_deref()),
        (axum::http::StatusCode::FORBIDDEN, Some("forbidden"))
    );
    let listed: Value = serde_json::from_str(&expect_ok(
        &member.get("/api/v1/watch/playback/sessions").await,
        "member sessions list",
    ))
    .unwrap();
    assert!(listed.as_array().unwrap().is_empty());
    assert_eq!(
        member.get(&direct_url).await.status,
        axum::http::StatusCode::FORBIDDEN
    );
    assert_eq!(
        member.get(&admin_master).await.status,
        axum::http::StatusCode::FORBIDDEN
    );
    let no_csrf = member
        .without_csrf()
        .delete(&format!("/api/v1/watch/playback/sessions/{admin_session}"))
        .await;
    assert_eq!(
        (no_csrf.status, no_csrf.error_code().as_deref()),
        (axum::http::StatusCode::UNAUTHORIZED, Some("invalid_csrf"))
    );
    let denied = member
        .delete(&format!("/api/v1/watch/playback/sessions/{admin_session}"))
        .await;
    assert_eq!(denied.status, axum::http::StatusCode::FORBIDDEN);

    // After the grant the member can plan, stream, list both sessions, and stop
    // sessions (CSRF enforced on cookie mutations).
    app.grant_access(member_id, seed.library_id).await;
    let member_info: Value = serde_json::from_str(&expect_ok(
        &member.post(&e01_info, Some(json!({}))).await,
        "member playback-info",
    ))
    .unwrap();
    assert_eq!(member_info["tier"], "remux");
    let member_session = member_info["session_id"].as_str().unwrap().to_owned();
    assert_eq!(
        member.get(&direct_url).await.status,
        axum::http::StatusCode::OK
    );
    let master = member
        .get(&format!(
            "/api/v1/watch/stream/hls/{member_session}/master.m3u8"
        ))
        .await;
    assert_eq!(master.status, axum::http::StatusCode::OK);
    let listed: Value = serde_json::from_str(&expect_ok(
        &member.get("/api/v1/watch/playback/sessions").await,
        "granted sessions list",
    ))
    .unwrap();
    let ids: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert!(ids.contains(&admin_session.as_str()) && ids.contains(&member_session.as_str()));

    // Admin sees both too; the member can stop both after the grant.
    let all: Value = serde_json::from_str(&expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "admin sessions list",
    ))
    .unwrap();
    assert_eq!(all.as_array().unwrap().len(), 2);
    for session in [&admin_session, &member_session] {
        let stopped = member
            .delete(&format!("/api/v1/watch/playback/sessions/{session}"))
            .await;
        assert_eq!(stopped.status, axum::http::StatusCode::OK);
    }
    let listed: Value = serde_json::from_str(&expect_ok(
        &admin.get("/api/v1/watch/playback/sessions").await,
        "sessions after stop",
    ))
    .unwrap();
    assert!(listed.as_array().unwrap().is_empty());
    assert!(
        !app.state
            .config
            .transcode_dir
            .join(&member_session)
            .exists()
    );
}
