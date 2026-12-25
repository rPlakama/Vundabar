//! W5-C1 security & privacy regression suite — symlink & path traversal.
//!
//! * Filesystem symlinks inside a Read library root (absolute, relative and
//!   directory links) must never be indexed or served: the scanner skips them,
//!   nothing outside the root appears in the catalog, and no chapter response
//!   contains the outside file's contents. The library root itself stays
//!   untouched (strictly read-only).
//! * A CBZ archive containing a symlink entry pointing outside the root cannot
//!   be used to serve the target's bytes via `/pages/{idx}` (rejected/4xx or
//!   raster-only inside-archive bytes; never the outside file).
//! * EPUB resource traversal (`../secret`, `%2e%2e%2f`, absolute, backslash,
//!   double-encoded) is rejected before lookup and never leaks outside files.
//! * Path/id and Range parameters on media routes are parsed strictly and can
//!   never select arbitrary filesystem paths; malicious `Range` values are 416
//!   and `?filename=`/`?path=` query params are ignored.
//!
//! Backup download/restore traversal lives in `security_backup.rs`; EPUB XSS in
//! `security_epub.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests use unwrap/expect for readable assertions"
)]

#[path = "security_support.rs"]
mod security_support;

use std::io::{Read as _, Write as _};
use std::path::Path;
use std::time::Duration;

use axum::http::StatusCode;
use security_support::common::{TestApp, TestResponse};
use security_support::*;
use serde_json::Value;

const OUTSIDE_MARKER: &str = "OUTSIDE_THE_LIBRARY_ROOT_SECRET_9c41f7";
const OUTSIDE_DIR_MARKER: &str = "OUTSIDE_DIRECTORY_SECRET_5e2a8b";

/// Trigger a scan and wait for the terminal snapshot without asserting
/// `errors == 0` (a scanner may count skipped symlinks as skipped or as errors;
/// either is acceptable as long as nothing outside the root is indexed).
async fn scan_lenient(app: &TestApp, library_id: i64) -> vundabar_types::admin::ScanProgressDto {
    let library = vundabar_server::auth::acl::get_library(&app.state.db, library_id)
        .await
        .expect("load library");
    let snapshot =
        vundabar_server::scanners::spawn_library_scan(&app.state, &library, "security-traversal")
            .expect("spawn scan");
    let scan_id = snapshot.scan_id;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(scan) = app.state.jobs.scan(&scan_id)
            && scan.done
        {
            return scan;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "scan of library {library_id} timed out"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn read_hostname() -> Option<String> {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn assert_no_outside_leak(response: &TestResponse, hostname: Option<&str>, label: &str) {
    let text = response.text();
    assert!(
        !text.contains(OUTSIDE_MARKER),
        "{label}: leaked the outside secret file"
    );
    assert!(
        !text.contains(OUTSIDE_DIR_MARKER),
        "{label}: leaked the outside directory secret"
    );
    if let Some(hostname) = hostname {
        assert!(
            !text.contains(hostname),
            "{label}: leaked /etc/hostname contents"
        );
    }
    assert!(
        !text.contains("root:x:0:0"),
        "{label}: leaked /etc/passwd contents"
    );
}

/// A denied/traversal response must be a 4xx (JSON or plain rejection), never
/// 200 and never an HTML shell.
fn assert_rejected(response: &TestResponse, label: &str) {
    assert!(
        response.status.is_client_error(),
        "{label}: traversal attempt must be a 4xx, got {} (body: {})",
        response.status,
        response.text().chars().take(160).collect::<String>()
    );
    assert_not_html(response, label);
    assert_security_headers(response, label);
}

#[tokio::test]
async fn symlinked_files_and_directories_never_escape_the_library_root() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // Outside-of-root secrets.
    let outside_file = app.dir.path().join("outside-secret.txt");
    std::fs::write(&outside_file, format!("{OUTSIDE_MARKER}\n")).expect("write outside secret");
    let outside_dir = app.dir.path().join("outside-dir");
    std::fs::create_dir_all(&outside_dir).expect("create outside dir");
    std::fs::write(
        outside_dir.join("Hidden Tale.txt"),
        format!("Hidden Tale\n\n{OUTSIDE_DIR_MARKER}\n"),
    )
    .expect("write outside dir secret");

    // Library root with one legitimate book and three symlink escape attempts.
    let root = app.dir.path().join("symlink-lib");
    std::fs::create_dir_all(&root).expect("create library root");
    std::fs::write(
        root.join("Safe Story.txt"),
        "Safe Story\n\nThe safe paragraph lives inside the library root.\n",
    )
    .expect("write safe story");
    std::os::unix::fs::symlink(&outside_file, root.join("Escape.txt"))
        .expect("absolute file symlink");
    std::os::unix::fs::symlink(&outside_dir, root.join("EscapeDir")).expect("directory symlink");
    std::os::unix::fs::symlink("../outside-secret.txt", root.join("Relative Escape.txt"))
        .expect("relative file symlink");

    let entries_before = {
        let mut names: Vec<String> = std::fs::read_dir(&root)
            .expect("read root")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let outside_before = std::fs::read(&outside_file).expect("read outside secret");
    let hidden_before =
        std::fs::read(outside_dir.join("Hidden Tale.txt")).expect("read hidden tale");

    let library_id = app
        .insert_library("Symlink Read", "read", "novels", &root.to_string_lossy())
        .await;
    let snapshot = scan_lenient(&app, library_id).await;
    assert_eq!(
        snapshot.phase,
        vundabar_types::events::ScanPhase::Completed,
        "scan of a library containing symlinks must complete: {snapshot:?}"
    );

    // 1) Nothing outside the root was indexed.
    let indexed: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, title, fs_path FROM read_works WHERE library_id = ?1 ORDER BY id",
    )
    .bind(library_id)
    .fetch_all(app.state.db.library())
    .await
    .expect("query indexed works");
    assert!(
        indexed
            .iter()
            .any(|(_, title, _)| title.contains("Safe Story")),
        "the legitimate book must be indexed: {indexed:?}"
    );
    let canonical_root = std::fs::canonicalize(&root).expect("canonical root");
    for (id, title, fs_path) in &indexed {
        let lower_title = title.to_ascii_lowercase();
        assert!(
            !lower_title.contains("escape") && !lower_title.contains("hidden"),
            "symlink target was indexed as work #{id}: {title}"
        );
        if let Some(path) = fs_path {
            assert!(
                !path.contains("outside-secret") && !path.contains("outside-dir"),
                "indexed path escapes the root: {path}"
            );
            let canonical =
                std::fs::canonicalize(path).unwrap_or_else(|_| Path::new(path).to_path_buf());
            assert!(
                canonical.starts_with(&canonical_root),
                "indexed work #{id} resolves outside the library root: {}",
                canonical.display()
            );
        }
    }
    let escaped_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM read_works WHERE library_id = ?1 AND (fs_path LIKE '%outside-secret%' OR fs_path LIKE '%outside-dir%' OR title LIKE '%Hidden%' OR title LIKE '%Escape%')",
    )
    .bind(library_id)
    .fetch_one(app.state.db.library())
    .await
    .expect("count escaped rows");
    assert_eq!(escaped_rows, 0, "symlink escapes must never be persisted");

    // 2) Catalog listing and every reachable chapter never expose the markers.
    let hostname = read_hostname();
    let page: Value = admin
        .get(&format!(
            "/api/v1/read/libraries/{library_id}/works?limit=50"
        ))
        .await
        .json();
    let works = page["works"].as_array().expect("works array");
    assert!(!works.is_empty(), "safe story must be listed");
    let page_text = page.to_string();
    assert!(!page_text.contains(OUTSIDE_MARKER));
    assert!(!page_text.contains(OUTSIDE_DIR_MARKER));
    for work in works {
        let title = work["title"].as_str().unwrap_or_default();
        assert!(
            !title.to_ascii_lowercase().contains("hidden")
                && !title.to_ascii_lowercase().contains("escape"),
            "catalog listed an outside symlink target: {title}"
        );
        let work_id = work["id"].as_i64().expect("work id");
        let chapter = admin
            .get(&format!("/api/v1/read/works/{work_id}/chapters/0"))
            .await;
        assert_no_outside_leak(
            &chapter,
            hostname.as_deref(),
            &format!("chapter of work {work_id}"),
        );
        let detail = admin.get(&format!("/api/v1/read/works/{work_id}")).await;
        assert_no_outside_leak(
            &detail,
            hostname.as_deref(),
            &format!("detail of work {work_id}"),
        );
    }
    // Guessing work ids that do not exist never reads outside files.
    for guessed in [1000, 1001, 999_999] {
        let response = admin
            .get(&format!("/api/v1/read/works/{guessed}/chapters/0"))
            .await;
        assert_no_outside_leak(
            &response,
            hostname.as_deref(),
            &format!("guessed work {guessed}"),
        );
    }

    // 3) The scanner never wrote inside the (read-only) library root or touched
    //    the outside files.
    let entries_after = {
        let mut names: Vec<String> = std::fs::read_dir(&root)
            .expect("read root")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        entries_before, entries_after,
        "scanning must not create/remove entries inside the library root"
    );
    assert_eq!(
        std::fs::read(&outside_file).expect("read outside secret"),
        outside_before,
        "outside file was modified"
    );
    assert_eq!(
        std::fs::read(outside_dir.join("Hidden Tale.txt")).expect("read hidden tale"),
        hidden_before,
        "outside directory file was modified"
    );

    app.shutdown().await;
}

/// Build a CBZ with one legitimate page (`001.png` from the fixture) plus a
/// `002.png` symlink entry pointing at the outside secret file.
fn write_symlink_cbz(path: &Path, page_png: &[u8], symlink_target: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create cbz dir");
    }
    let file = std::fs::File::create(path).expect("create symlink cbz");
    let mut writer = zip::ZipWriter::new(file);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("001.png", deflated).expect("page entry");
    writer.write_all(page_png).expect("page bytes");
    let symlink_options = zip::write::SimpleFileOptions::default();
    writer
        .add_symlink("002.png", symlink_target, symlink_options)
        .expect("symlink entry");
    writer.finish().expect("finish symlink cbz");
}

fn fixture_cbz_page(zip_name: &str, entry: &str) -> Vec<u8> {
    let file = std::fs::File::open(fixtures_root().join("read-library/manga").join(zip_name))
        .expect("open fixture cbz");
    let mut archive = zip::ZipArchive::new(file).expect("open fixture zip");
    let mut handle = archive.by_name(entry).expect("fixture page entry");
    let mut bytes = Vec::new();
    handle.read_to_end(&mut bytes).expect("read fixture page");
    bytes
}

#[tokio::test]
async fn archive_symlink_and_epub_resource_traversal_never_escape() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let hostname = read_hostname();

    // Outside secret in the app temp dir (and optionally /etc/hostname).
    let outside = app.dir.path().join("outside-secret.txt");
    std::fs::write(&outside, format!("{OUTSIDE_MARKER}\n")).expect("write outside secret");
    let outside_path = outside.to_string_lossy().into_owned();

    // ---- CBZ with a symlink entry escaping the archive root. ----
    let page_png = fixture_cbz_page("Solo Comic.cbz", "001.png");
    let archive_root = app.dir.path().join("archive-lib");
    write_symlink_cbz(&archive_root.join("symlink.cbz"), &page_png, &outside_path);
    let archive_lib = app
        .insert_library(
            "Traversal Archive",
            "read",
            "manga",
            &archive_root.to_string_lossy(),
        )
        .await;
    let snapshot = scan_lenient(&app, archive_lib).await;
    assert_eq!(
        snapshot.phase,
        vundabar_types::events::ScanPhase::Completed,
        "symlink CBZ scan must complete: {snapshot:?}"
    );
    let archive_work = read_work_for(&app, archive_lib, "symlink.cbz").await;
    if let Some(work) = archive_work {
        let pages_resp = admin.get(&format!("/api/v1/read/works/{work}/pages")).await;
        assert_eq!(
            pages_resp.status,
            StatusCode::OK,
            "symlink CBZ manifest: {} {}",
            pages_resp.status,
            pages_resp.text().chars().take(160).collect::<String>()
        );
        let pages: Value = pages_resp.json();
        let page_count = pages["page_count"].as_i64().unwrap_or(0);
        // Page 0 is the legitimate 001.png; a symlink entry may be skipped
        // (page_count == 1) or indexed as page 1 (must be rejected).
        assert!(
            (1..=2).contains(&page_count),
            "unexpected page count for crafted CBZ: {pages}"
        );
        for idx in 0..=2i64 {
            let response = admin
                .get(&format!("/api/v1/read/works/{work}/pages/{idx}"))
                .await;
            if response.status == StatusCode::OK {
                let content_type = response.header("content-type").unwrap_or_default();
                assert!(
                    content_type.starts_with("image/"),
                    "archive page {idx} served non-image bytes: `{content_type}`"
                );
                assert!(
                    !content_type.contains("svg") && !content_type.contains("html"),
                    "archive page {idx} served unsafe content type `{content_type}`"
                );
                assert_no_outside_leak(
                    &response,
                    hostname.as_deref(),
                    &format!("archive page {idx}"),
                );
            } else {
                assert!(
                    response.status.is_client_error(),
                    "archive page {idx}: unexpected status {}",
                    response.status
                );
                assert_rejected(&response, &format!("archive page {idx}"));
                assert_no_outside_leak(
                    &response,
                    hostname.as_deref(),
                    &format!("archive page {idx} rejected"),
                );
            }
        }
        // The legitimate page 0 still serves the real PNG bytes.
        let page0 = admin
            .get(&format!("/api/v1/read/works/{work}/pages/0"))
            .await;
        if page0.status == StatusCode::OK {
            assert!(
                page0.body.starts_with(b"\x89PNG\r\n\x1a\n"),
                "page 0 must be the legitimate PNG entry"
            );
            assert_no_outside_leak(&page0, hostname.as_deref(), "archive page 0");
        }
    } else {
        // Even if a scanner declines to index an archive containing a symlink
        // entry, the outside target must not be reachable as any work.
        let escaped: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM read_works WHERE fs_path LIKE '%outside-secret%'",
        )
        .fetch_one(app.state.db.library())
        .await
        .expect("count escaped archive rows");
        assert_eq!(escaped, 0);
        eprintln!("security_traversal: scanner declined the symlink CBZ; no outside work indexed");
    }

    // ---- EPUB resource traversal against a real scanned EPUB work. ----
    let novels_root = copy_fixture_dir(&app, "read-library/novels", "traversal-novels");
    let novels_lib = app
        .insert_library("Traversal Novels", "read", "novels", &novels_root)
        .await;
    scan_library(&app, novels_lib).await;
    let epub_work = read_work_for(&app, novels_lib, "Test Novel.epub")
        .await
        .expect("Test Novel.epub must be indexed");
    let traversal_paths = [
        "..%2f..%2foutside-secret.txt",
        "%2e%2e%2f%2e%2e%2foutside-secret.txt",
        "..%2f..%2f..%2f..%2fetc%2fhostname",
        "%2fetc%2fhostname",
        "%2Fetc%2Fpasswd",
        "OEBPS%2f..%2f..%2foutside-secret.txt",
        "images%2f..%2f..%2f..%2foutside-secret.txt",
        "..%5c..%5coutside-secret.txt",
        "%252e%252e%252foutside-secret.txt",
        "....%2f%2f....%2f%2foutside-secret.txt",
        "..%2foutside-secret.txt",
        "outside-secret.txt",
    ];
    for payload in traversal_paths {
        let path = format!("/api/v1/read/works/{epub_work}/resources/{payload}");
        let response = raw_request(&app, "GET", &path, &[("cookie", &admin.cookies)], None).await;
        assert_rejected(&response, &format!("EPUB resource traversal `{payload}`"));
        assert_no_outside_leak(
            &response,
            hostname.as_deref(),
            &format!("EPUB resource traversal `{payload}`"),
        );
        let content_type = response.header("content-type").unwrap_or_default();
        assert!(
            !content_type.starts_with("image/svg") && !content_type.starts_with("text/html"),
            "traversal `{payload}` must not return resource/HTML bytes (`{content_type}`)"
        );
    }
    // A legitimate resource still works (proves the route is live and traversal
    // rejection is specific, not a blanket 404): the CSS file.
    let css = admin
        .get(&format!(
            "/api/v1/read/works/{epub_work}/resources/styles/book.css"
        ))
        .await;
    assert_eq!(
        css.status,
        StatusCode::OK,
        "legitimate resource must still be served: {}",
        css.text()
    );
    assert!(
        css.header("content-type")
            .unwrap_or_default()
            .starts_with("text/css")
    );
    // The outside secret is not reachable via the resource route either way.
    let direct = admin
        .get(&format!(
            "/api/v1/read/works/{epub_work}/resources/outside-secret.txt"
        ))
        .await;
    assert_rejected(&direct, "direct outside secret resource");
    assert_no_outside_leak(
        &direct,
        hostname.as_deref(),
        "direct outside secret resource",
    );

    app.shutdown().await;
}

#[tokio::test]
async fn path_ids_and_range_params_never_read_arbitrary_files() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    // One scanned Watch library for the Range/query-parameter checks.
    let watch_lib = app
        .insert_library("Traversal Watch", "watch", "films", &watch_library_root())
        .await;
    scan_library(&app, watch_lib).await;
    let film_media = watch_media_for(&app, watch_lib, "Test Film")
        .await
        .expect("film media file");
    let hostname = read_hostname();
    let outside = app.dir.path().join("outside-secret.txt");
    std::fs::write(&outside, format!("{OUTSIDE_MARKER}\n")).expect("write outside secret");

    // ---- Malicious `{id}` path segments are rejected before any file access. ----
    let encoded = "..%2f..%2f..%2f..%2fetc%2fpasswd";
    let id_paths = [
        format!("/api/v1/watch/stream/direct/{encoded}"),
        format!("/api/v1/watch/subtitles/{encoded}/0"),
        format!("/api/v1/watch/fonts/{encoded}/0"),
        format!("/api/v1/watch/artwork/{encoded}/poster"),
        format!("/api/v1/watch/items/{encoded}"),
        format!("/api/v1/watch/items/{encoded}/trickplay"),
        format!("/api/v1/watch/trickplay/{encoded}/0"),
        format!("/api/v1/read/works/{encoded}"),
        format!("/api/v1/read/works/{encoded}/pages/0"),
        format!("/api/v1/read/works/{encoded}/chapters/0"),
        format!("/api/v1/read/works/{encoded}/resources/images/scene.svg"),
        format!("/api/v1/read/artwork/work/{encoded}/cover"),
        format!("/api/v1/read/artwork/series/{encoded}/cover"),
    ];
    for path in &id_paths {
        let response = raw_request(&app, "GET", path, &[("cookie", &admin.cookies)], None).await;
        assert_rejected(&response, &format!("malicious id path {path}"));
        assert_no_outside_leak(&response, hostname.as_deref(), path);
    }
    // Non-numeric child segments on valid ids are 4xx too.
    for path in [
        format!("/api/v1/read/works/{}/pages/..%2f..%2fetc%2fpasswd", 1),
        format!("/api/v1/read/works/{}/chapters/..%2f..%2fetc%2fpasswd", 1),
        format!(
            "/api/v1/watch/subtitles/{}/..%2f..%2fetc%2fpasswd",
            film_media
        ),
        format!("/api/v1/watch/fonts/{}/..%2f..%2fetc%2fpasswd", film_media),
    ] {
        let response = raw_request(&app, "GET", &path, &[("cookie", &admin.cookies)], None).await;
        assert_rejected(&response, &format!("malicious child segment {path}"));
        assert_no_outside_leak(&response, hostname.as_deref(), &path);
    }

    // ---- Range + filename/path query params never select filesystem paths. ----
    let direct_path = format!("/api/v1/watch/stream/direct/{film_media}");
    let with_params = format!(
        "{direct_path}?filename=..%2f..%2fetc%2fpasswd&path=/etc/passwd&file=../../etc/hostname"
    );
    let response = raw_request(
        &app,
        "GET",
        &with_params,
        &[("cookie", &admin.cookies)],
        None,
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "filename/path query params must be ignored (normal stream), got {}: {}",
        response.status,
        response.text().chars().take(120).collect::<String>()
    );
    assert_security_headers(&response, "stream with filename params");
    let content_type = response.header("content-type").unwrap_or_default();
    assert!(
        content_type.starts_with("video/"),
        "stream content-type: `{content_type}`"
    );
    assert_no_outside_leak(
        &response,
        hostname.as_deref(),
        "stream with filename params",
    );

    // Malicious Range values: 416, empty body, no file read, no leak.
    for bad_range in [
        "bytes=../../etc/passwd",
        "bytes=0-1,/etc/passwd",
        "bytes=-../../etc/passwd",
        "bytes=0;../../etc/passwd",
        "filename=../../etc/passwd",
    ] {
        let response = raw_request(
            &app,
            "GET",
            &direct_path,
            &[("cookie", &admin.cookies), ("range", bad_range)],
            None,
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::RANGE_NOT_SATISFIABLE,
            "malicious Range `{bad_range}` must be 416, got {}: {}",
            response.status,
            response.text().chars().take(120).collect::<String>()
        );
        assert_no_outside_leak(
            &response,
            hostname.as_deref(),
            &format!("Range `{bad_range}`"),
        );
        assert!(
            response.body.is_empty(),
            "416 response must not contain file bytes (got {} bytes)",
            response.body.len()
        );
        assert_security_headers(&response, &format!("416 Range `{bad_range}`"));
        assert_not_html(&response, &format!("416 Range `{bad_range}`"));
    }

    // ---- Unknown media ids are 404/400, never path-derived. ----
    for path in [
        "/api/v1/watch/stream/direct/999999",
        "/api/v1/watch/stream/direct/not-a-number",
        "/api/v1/watch/subtitles/999999/0",
        "/api/v1/watch/fonts/999999/0",
    ] {
        let response = admin.get(path).await;
        assert_rejected(&response, path);
        assert_no_outside_leak(&response, hostname.as_deref(), path);
    }

    app.shutdown().await;
}
