//! Admin library CRUD, path validation and scan-control integration tests
//! (W4-S1): name/kind/path validation, non-overlap + storage isolation
//! (`root_overlap` / `storage_overlap`), read-only validate probe with shallow
//! media detection + overlap warnings, scan-one / scan-all / cancel / list.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use vundabar_types::MediaSpace;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("tests/fixtures")
        .join(rel)
}

async fn create_library(
    admin: &TestClient,
    name: &str,
    space: &str,
    kind: &str,
    root: &Path,
    options: Value,
) -> i64 {
    let response = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": name,
                "space": space,
                "kind": kind,
                "root_path": root.to_string_lossy(),
                "options": options,
            })),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::OK,
        "create library '{name}': {} {}",
        response.status,
        response.text()
    );
    response.json::<Value>()["id"].as_i64().expect("library id")
}

fn details(response: &TestResponse) -> Value {
    let body: Value = response.json();
    body.pointer("/error/details")
        .cloned()
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn library_crud_validation_and_non_overlap() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let base = app.dir.path().join("media");
    let a = base.join("a");
    let a_sub = a.join("sub");
    let b = base.join("b");
    let c = base.join("c");
    for dir in [&a, &a_sub, &b, &c] {
        std::fs::create_dir_all(dir).expect("create test dir");
    }
    let rev_before = app.state.db.meta_counter("library_rev").await.unwrap();
    let search_before = app.state.db.meta_counter("search_rev").await.unwrap();

    // Create (options kept, root canonicalized, declarative=false).
    let response = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": "Alpha",
                "space": "watch",
                "kind": "films",
                "root_path": a.to_string_lossy(),
                "options": {"trickplay_enabled": true},
            })),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let alpha: Value = response.json();
    let alpha_id = alpha["id"].as_i64().expect("id");
    assert_eq!(alpha["name"], "Alpha");
    assert_eq!(alpha["space"], "watch");
    assert_eq!(alpha["kind"], "films");
    assert_eq!(alpha["declarative"], false);
    assert_eq!(alpha["options"]["trickplay_enabled"], true);
    assert_eq!(alpha["entry_count"], 0);
    assert_eq!(
        alpha["root_path"],
        std::fs::canonicalize(&a)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    assert!(
        app.state.db.meta_counter("library_rev").await.unwrap() > rev_before,
        "create bumps library_rev"
    );
    assert!(
        app.state.db.meta_counter("search_rev").await.unwrap() > search_before,
        "create bumps search_rev"
    );

    // Name validation: case-insensitive uniqueness → 409; empty/long → 422.
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "alpha", "space": "watch", "kind": "films", "root_path": b.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(details(&r)["code"], "duplicate_name");
    let long_name = "x".repeat(65);
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": long_name, "space": "watch", "kind": "films", "root_path": b.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "  ", "space": "watch", "kind": "films", "root_path": b.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["field"], "name");

    // Space/kind mismatch → 422.
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Wrong", "space": "read", "kind": "films", "root_path": b.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["field"], "kind");

    // Path validation codes.
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Rel", "space": "watch", "kind": "films", "root_path": "relative/path"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "not_absolute");
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Missing", "space": "watch", "kind": "films", "root_path": base.join("nope").to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "not_found");
    let file = base.join("not-a-dir.txt");
    std::fs::write(&file, b"x").expect("write file");
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "File", "space": "watch", "kind": "films", "root_path": file.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "not_a_directory");

    // Non-overlap: inside, contains and exact-same roots are rejected with 422.
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Inside", "space": "watch", "kind": "films", "root_path": a_sub.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "root_overlap");
    assert_eq!(details(&r)["reason"], "inside_existing");
    assert_eq!(details(&r)["library_name"], "Alpha");
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Parent", "space": "watch", "kind": "films", "root_path": base.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "root_overlap");
    assert_eq!(details(&r)["reason"], "contains_existing");
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Beta", "space": "watch", "kind": "films", "root_path": a.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "root_overlap");
    assert_eq!(details(&r)["reason"], "same_root");

    // Storage isolation: roots inside data_dir and roots containing storage dirs.
    let inside_data = app.state.config.data_dir.join("inside-lib");
    std::fs::create_dir_all(&inside_data).expect("create dir under data_dir");
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "InData", "space": "watch", "kind": "films", "root_path": inside_data.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "storage_overlap");
    assert_eq!(details(&r)["reason"], "root_inside_storage");
    let r = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({"name": "Root", "space": "watch", "kind": "films", "root_path": app.dir.path().to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "storage_overlap");
    assert_eq!(details(&r)["reason"], "storage_inside_root");

    // A second valid library + PATCH rename / root update / conflict checks.
    let beta_id = create_library(&admin, "Beta", "watch", "films", &b, json!({})).await;
    let r = admin
        .patch(
            &format!("/api/v1/admin/libraries/{alpha_id}"),
            Some(json!({"name": "Alpha HD", "space": "watch", "kind": "series", "root_path": a.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let patched: Value = r.json();
    assert_eq!(patched["name"], "Alpha HD");
    assert_eq!(patched["kind"], "series");
    assert_eq!(patched["options"], json!({}));
    // Renaming to an existing name → 409.
    let r = admin
        .patch(
            &format!("/api/v1/admin/libraries/{alpha_id}"),
            Some(json!({"name": "beta", "space": "watch", "kind": "series", "root_path": a.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(details(&r)["code"], "duplicate_name");
    // Moving one library's root onto another → 422 root_overlap.
    let r = admin
        .patch(
            &format!("/api/v1/admin/libraries/{alpha_id}"),
            Some(json!({"name": "Alpha HD", "space": "watch", "kind": "series", "root_path": b.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["code"], "root_overlap");
    assert_eq!(details(&r)["reason"], "same_root");
    // Root containing another library's root → 422.
    let r = admin
        .patch(
            &format!("/api/v1/admin/libraries/{alpha_id}"),
            Some(json!({"name": "Alpha HD", "space": "watch", "kind": "series", "root_path": base.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(details(&r)["reason"], "contains_existing");
    let r = admin
        .patch(
            "/api/v1/admin/libraries/999999",
            Some(json!({"name": "Nope", "space": "watch", "kind": "films", "root_path": c.to_string_lossy()})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // GET list includes both libraries (ordered by space, name).
    let list: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["name"], "Alpha HD");
    assert_eq!(list[1]["name"], "Beta");

    // DELETE (round-trip + 404 on repeat) and activity entries.
    let r = admin
        .delete(&format!("/api/v1/admin/libraries/{beta_id}"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["ok"], true);
    let r = admin
        .delete(&format!("/api/v1/admin/libraries/{beta_id}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let list: Vec<Value> = admin.get("/api/v1/admin/libraries").await.json();
    assert_eq!(list.len(), 1);
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=admin.library&limit=50")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.library_created"
                && entry["message"].as_str().unwrap_or("").contains("Alpha")),
        "creation logged: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.library_deleted"
                && entry["message"].as_str().unwrap_or("").contains("Beta")),
        "deletion logged: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.library_updated")
    );
    app.shutdown().await;
}

#[tokio::test]
async fn path_validation_reports_codes_detected_files_and_warnings() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let watch_root = fixture("watch-library");

    // Valid watch fixture root: readable, 4 videos detected, no warnings.
    let response = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": watch_root.to_string_lossy(), "space": "watch"})),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let valid: Value = response.json();
    assert_eq!(valid["valid"], true);
    assert_eq!(valid["readable"], true);
    assert!(valid["writable"].is_boolean());
    assert_eq!(valid["code"], Value::Null);
    assert_eq!(valid["detected_files"], 4);
    assert_eq!(valid["warnings"], json!([]));
    assert_eq!(
        valid["root_path"],
        std::fs::canonicalize(&watch_root)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    );
    // Read-space probe on the watch fixture counts zero media files.
    let read_view: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": watch_root.to_string_lossy(), "space": "read"})),
        )
        .await
        .json();
    assert_eq!(read_view["valid"], true);
    assert_eq!(read_view["detected_files"], 0);

    // Invalid paths report typed codes (never panic/500).
    let cases = [
        (json!({"root_path": "relative/path"}), "not_absolute"),
        (
            json!({"root_path": "/definitely/not/a/real/vundabar/library"}),
            "not_found",
        ),
        (json!({"root_path": ""}), "empty_path"),
    ];
    for (body, expected_code) in cases {
        let r = admin
            .post("/api/v1/admin/libraries/validate", Some(body))
            .await;
        assert_eq!(r.status, StatusCode::OK);
        let value: Value = r.json();
        assert_eq!(value["valid"], false, "code {expected_code}: {value}");
        assert_eq!(value["code"], expected_code);
        assert_eq!(value["readable"], false);
        assert_eq!(value["detected_files"], Value::Null);
    }
    let file = app.dir.path().join("plain.txt");
    std::fs::write(&file, b"x").expect("write file");
    let value: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": file.to_string_lossy()})),
        )
        .await
        .json();
    assert_eq!(value["valid"], false);
    assert_eq!(value["code"], "not_a_directory");

    // Overlaps with existing libraries are warnings; exclude_library_id removes self.
    let base = app.dir.path().join("media");
    let a = base.join("a");
    let a_sub = a.join("sub");
    std::fs::create_dir_all(&a_sub).expect("create dirs");
    let a_id = create_library(&admin, "Alpha", "watch", "films", &a, json!({})).await;

    let r: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": a.to_string_lossy()})),
        )
        .await
        .json();
    assert_eq!(r["valid"], true);
    assert_eq!(r["code"], Value::Null);
    let warnings = r["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap_or("").contains("Alpha"));
    assert!(r["message"].as_str().unwrap_or("").contains("conflict"));

    let r: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": a.to_string_lossy(), "exclude_library_id": a_id})),
        )
        .await
        .json();
    assert_eq!(r["valid"], true);
    assert_eq!(r["warnings"], json!([]));

    let inside: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": a_sub.to_string_lossy()})),
        )
        .await
        .json();
    assert_eq!(inside["valid"], true);
    assert!(
        inside["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("inside")),
        "{inside}"
    );
    let parent: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": base.to_string_lossy()})),
        )
        .await
        .json();
    assert_eq!(parent["valid"], true);
    assert!(
        parent["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("contains")),
        "{parent}"
    );

    // Storage overlap is a hard (non-fatal-warning) invalidation.
    let inside_data = app.state.config.data_dir.join("inside-lib");
    std::fs::create_dir_all(&inside_data).expect("create dir under data_dir");
    let r: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": inside_data.to_string_lossy()})),
        )
        .await
        .json();
    assert_eq!(r["valid"], false);
    assert_eq!(r["code"], "storage_overlap");
    assert!(!r["warnings"].as_array().expect("warnings").is_empty());
    let r: Value = admin
        .post(
            "/api/v1/admin/libraries/validate",
            Some(json!({"root_path": app.dir.path().to_string_lossy()})),
        )
        .await
        .json();
    assert_eq!(r["valid"], false);
    assert_eq!(r["code"], "storage_overlap");
    app.shutdown().await;
}

fn fake_scan(scan_id: &str, library_id: i64, name: &str, started_at: i64) -> ScanProgressDto {
    ScanProgressDto {
        scan_id: scan_id.to_owned(),
        library_id,
        library_name: name.to_owned(),
        space: MediaSpace::Watch,
        phase: ScanPhase::Queued,
        files_total: 0,
        files_done: 0,
        items_created: 0,
        items_updated: 0,
        items_skipped: 0,
        errors: 0,
        done: false,
        started_at,
        finished_at: None,
        cancelled: false,
        error: None,
    }
}

async fn wait_for_scan(admin: &TestClient, scan_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let response = admin.get("/api/v1/admin/scans").await;
        assert_eq!(response.status, StatusCode::OK);
        let scans: Vec<Value> = response.json();
        if let Some(scan) = scans.iter().find(|scan| scan["scan_id"] == scan_id)
            && scan["done"] == true
        {
            return scan.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "scan {scan_id} did not reach a terminal phase"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn scan_controls_skip_running_libraries_and_cancel() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let watch_id = create_library(
        &admin,
        "Films",
        "watch",
        "films",
        &fixture("watch-library"),
        json!({}),
    )
    .await;
    let read_id = create_library(
        &admin,
        "Manga",
        "read",
        "manga",
        &fixture("read-library/manga"),
        json!({}),
    )
    .await;

    // Scan-one is accepted immediately and the scan shows up in /admin/scans
    // until it reaches a terminal phase (completed once the real scanner lands,
    // failed/cancelled otherwise).
    let r = admin
        .post(&format!("/api/v1/admin/libraries/{watch_id}/scan"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: Value = r.json();
    let watch_scan = accepted["scan_id"].as_str().expect("scan_id").to_owned();
    assert_eq!(accepted["libraries"], json!([watch_id]));
    let terminal = wait_for_scan(&admin, &watch_scan).await;
    assert_eq!(terminal["done"], true);
    assert_eq!(terminal["library_id"], watch_id);
    assert_eq!(
        terminal["phase"], "completed",
        "watch fixture scan should complete: {terminal}"
    );
    let overview: Value = admin.get("/api/v1/admin/overview").await.json();
    assert!(
        overview["watch_items"].as_i64().unwrap_or(0) >= 1,
        "scan indexed watch items: {overview}"
    );
    assert_eq!(
        admin
            .post(&format!("/api/v1/admin/libraries/{watch_id}/scan"), None)
            .await
            .status,
        StatusCode::OK
    );
    // Drain anything the second trigger started before injecting fake scans.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let scans: Vec<Value> = admin.get("/api/v1/admin/scans").await.json();
    for scan in scans {
        if scan["done"] == false
            && let Some(id) = scan["scan_id"].as_str()
        {
            let _ = wait_for_scan(&admin, id).await;
        }
    }

    // Inject fake in-flight scans to make skip/cancel behaviour deterministic.
    let now = app.state.now_ms();
    app.state.jobs.upsert_scan(
        &app.state.events,
        fake_scan("scan-fake-watch", watch_id, "Films", now),
    );
    // Scan-all skips the already-running library and starts only the other.
    let r = admin.post("/api/v1/admin/scan", Some(json!({}))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: Value = r.json();
    assert_eq!(accepted["libraries"], json!([read_id]));
    let read_scan = accepted["scan_id"].as_str().expect("scan_id").to_owned();
    assert_ne!(read_scan, "scan-fake-read");
    let terminal = wait_for_scan(&admin, &read_scan).await;
    assert_eq!(terminal["done"], true);
    assert_eq!(terminal["library_id"], read_id);

    // Now both libraries have an in-flight scan (one real, one injected) again.
    app.state.jobs.upsert_scan(
        &app.state.events,
        fake_scan("scan-fake-read", read_id, "Manga", now + 1),
    );

    // Single-library scan for a running library → 409 conflict.
    let r = admin
        .post(&format!("/api/v1/admin/libraries/{watch_id}/scan"), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.error_code().as_deref(), Some("conflict"));

    // Scan-all while every library is running → 409 with a typed reason; a
    // bodyless POST is accepted by the optional-body extractor (not a 422).
    let r = admin.post("/api/v1/admin/scan", None).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
    assert_eq!(details(&r)["reason"], "all_libraries_scanning");

    // Cancel one library: only its active scan is marked cancelled.
    let r = admin
        .post(
            "/api/v1/admin/scan/cancel",
            Some(json!({"library_id": watch_id})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<Value>()["ok"], true);
    assert!(app.state.jobs.is_scan_cancelled("scan-fake-watch"));
    assert!(
        app.state
            .jobs
            .scan("scan-fake-watch")
            .expect("fake watch scan")
            .cancelled
    );
    assert!(
        !app.state
            .jobs
            .scan("scan-fake-read")
            .expect("fake read scan")
            .cancelled
    );

    // Cancel-all (bodyless) cancels the remaining active scan.
    let r = admin.post("/api/v1/admin/scan/cancel", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(
        app.state
            .jobs
            .scan("scan-fake-read")
            .expect("fake read scan")
            .cancelled
    );
    for scan_id in ["scan-fake-watch", "scan-fake-read"] {
        let mut snapshot = app.state.jobs.scan(scan_id).expect("fake scan snapshot");
        app.state
            .jobs
            .finish_scan(&app.state.events, &mut snapshot, ScanPhase::Cancelled);
    }
    // Cancel with nothing active still returns 200.
    let r = admin
        .post("/api/v1/admin/scan/cancel", Some(json!({})))
        .await;
    assert_eq!(r.status, StatusCode::OK);

    // Unknown library ids → 404 (scan-one, scan request, cancel).
    let r = admin
        .post("/api/v1/admin/libraries/999999/scan", None)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin
        .post("/api/v1/admin/scan", Some(json!({"library_id": 999999})))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin
        .post(
            "/api/v1/admin/scan/cancel",
            Some(json!({"library_id": 999999})),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Scan triggers / cancels are logged as admin activity.
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=admin.scan&limit=50")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.scan_started"
                && entry["username"] == "admin"
                && entry["library_id"] == watch_id),
        "scan start logged: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.scan_cancelled"),
        "scan cancel logged: {entries:?}"
    );
    app.shutdown().await;
}
