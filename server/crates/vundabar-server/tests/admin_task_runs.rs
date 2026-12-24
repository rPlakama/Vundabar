//! Admin scheduled-task execution integration tests (W4-S3): real manual
//! triggers of `library_scan` (zero libraries + fixture library) and
//! `cache_cleanup` (stale transcode dirs, old backups, stale trickplay caches),
//! persisted `task_runs` history ordering, `JobProgress` terminal snapshots and
//! `task.started` / `task.finished` activity entries.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use axum::http::StatusCode;
use common::{TestApp, TestClient};
use serde_json::{Value, json};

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
) -> i64 {
    let response = admin
        .post(
            "/api/v1/admin/libraries",
            Some(json!({
                "name": name,
                "space": space,
                "kind": kind,
                "root_path": root.to_string_lossy(),
            })),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    response.json::<Value>()["id"].as_i64().expect("library id")
}

async fn tasks(admin: &TestClient) -> Vec<Value> {
    admin.get("/api/v1/admin/tasks").await.json()
}

async fn task_by_kind(admin: &TestClient, kind: &str) -> Value {
    tasks(admin)
        .await
        .into_iter()
        .find(|task| task["kind"] == kind)
        .expect("task kind present")
}

async fn wait_for_run(admin: &TestClient, task_id: i64, run_id: i64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let response = admin
            .get(&format!(
                "/api/v1/admin/tasks/runs?task_id={task_id}&limit=100"
            ))
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let runs: Vec<Value> = response.json();
        if let Some(run) = runs.iter().find(|run| run["id"] == run_id)
            && matches!(
                run["status"].as_str(),
                Some("completed" | "failed" | "cancelled")
            )
        {
            return run.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run {run_id} did not finish in time"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn old_mtime(path: &Path, age: Duration) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open for mtime");
    file.set_modified(SystemTime::now() - age)
        .expect("set mtime");
}

#[tokio::test]
async fn task_runs_execute_library_scan_and_cache_cleanup() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let scan_task = task_by_kind(&admin, "library_scan").await;
    let cleanup_task = task_by_kind(&admin, "cache_cleanup").await;
    let scan_id = scan_task["id"].as_i64().expect("id");
    let cleanup_id = cleanup_task["id"].as_i64().expect("id");

    // A manual trigger records last_run_at/last_status and a `task.started` log.
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{scan_id}/run"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: Value = r.json();
    let run_id = accepted["run_id"].as_i64().expect("run_id");
    let job_id = accepted["job_id"].as_str().expect("job_id").to_owned();
    assert_eq!(job_id, format!("task-{run_id}"));
    let run = wait_for_run(&admin, scan_id, run_id).await;
    assert_eq!(
        run["status"], "completed",
        "zero-library scan completes: {run}"
    );
    assert_eq!(run["kind"], "library_scan");
    assert_eq!(run["task_name"], "Library scan");
    assert_eq!(run["triggered_by"], "admin");
    assert!(
        run["message"]
            .as_str()
            .unwrap_or("")
            .contains("no libraries")
    );
    assert!(run["finished_at"].as_i64().is_some());
    let job = app.state.jobs.job(&job_id).expect("scan task job");
    assert!(job.done);
    assert_eq!(job.status, vundabar_types::events::JobStatus::Completed);
    assert_eq!(job.pct, Some(100));
    let task = task_by_kind(&admin, "library_scan").await;
    assert_eq!(task["last_status"], "completed");
    assert_eq!(task["last_run_at"], run["started_at"]);
    assert_eq!(
        task["next_run_at"],
        Value::Null,
        "disabled task is not rescheduled"
    );

    // A bodyless run trigger works for tasks too (no JSON body required).
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/run"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    // Cancel the just-started cleanup run (it may already have completed).
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/cancel"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Real cache_cleanup run: stale transcode dir, stale backup + stale
    // trickplay cache are removed; fresh artifacts survive.
    let config = &app.state.config;
    let orphan = config.transcode_dir.join("orphan-session");
    std::fs::create_dir_all(&orphan).expect("orphan dir");
    let orphan_seg = orphan.join("seg-0001.m4s");
    std::fs::write(&orphan_seg, b"old").expect("write orphan segment");
    old_mtime(&orphan_seg, Duration::from_secs(2 * 3600));
    let active = config.transcode_dir.join("active-session");
    std::fs::create_dir_all(&active).expect("active dir");
    std::fs::write(active.join("seg-0001.m4s"), b"fresh").expect("write active segment");

    let backups_dir = config.data_dir.join("backups");
    std::fs::create_dir_all(&backups_dir).expect("backups dir");
    let stale_backup = backups_dir.join("library-20200101-000000.db");
    std::fs::write(&stale_backup, b"old backup").expect("write stale backup");
    old_mtime(&stale_backup, Duration::from_secs(30 * 86_400));
    let fresh_backup = backups_dir.join("library-20261224-000000.db");
    std::fs::write(&fresh_backup, b"fresh backup").expect("write fresh backup");

    let stale_sprite = config.cache_dir.join("trickplay").join("99999");
    std::fs::create_dir_all(&stale_sprite).expect("stale trickplay dir");
    std::fs::write(stale_sprite.join("tile-0.jpg"), b"tile").expect("write fake tile");
    let now = app.state.now_ms();
    sqlx::query(
        "INSERT INTO trickplay_cache (media_file_id, interval_secs, tile_width, tile_height, cols, rows, count, duration_ms, sprite_dir, updated_at)
         VALUES (99999, 10, 160, 90, 5, 5, 25, 1500, ?1, ?2)",
    )
    .bind(stale_sprite.to_string_lossy().to_string())
    .bind(now)
    .execute(app.state.db.media())
    .await
    .expect("insert stale trickplay cache row");

    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/run"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: Value = r.json();
    let cleanup_run = accepted["run_id"].as_i64().expect("cleanup run_id");
    let cleanup_job_id = accepted["job_id"].as_str().expect("job_id").to_owned();
    let run = wait_for_run(&admin, cleanup_id, cleanup_run).await;
    assert_eq!(run["status"], "completed", "cache cleanup run: {run}");
    let message = run["message"].as_str().unwrap_or("");
    assert!(
        message.contains("1 stale transcode dir"),
        "message: {message}"
    );
    assert!(message.contains("1 old backup"), "message: {message}");
    assert!(
        message.contains("1 stale trickplay dir"),
        "message: {message}"
    );
    assert!(!orphan.exists(), "stale transcode dir removed");
    assert!(active.exists(), "fresh transcode dir kept");
    assert!(!stale_backup.exists(), "stale backup pruned");
    assert!(fresh_backup.exists(), "fresh backup kept");
    assert!(!stale_sprite.exists(), "stale trickplay sprite dir removed");
    let remaining_trickplay: i64 = sqlx::query_scalar("SELECT count(*) FROM trickplay_cache")
        .fetch_one(app.state.db.media())
        .await
        .expect("count trickplay cache");
    assert_eq!(remaining_trickplay, 0);
    let job = app
        .state
        .jobs
        .job(&cleanup_job_id)
        .expect("cleanup task job");
    assert!(job.done);
    assert_eq!(job.status, vundabar_types::events::JobStatus::Completed);
    assert_eq!(job.pct, Some(100));
    let task = task_by_kind(&admin, "cache_cleanup").await;
    assert_eq!(task["last_status"], "completed");
    assert_eq!(task["last_message"], run["message"]);

    // library_scan with a real library: spawns + polls the scan to a terminal
    // phase, then records the aggregated outcome.
    let watch_id =
        create_library(&admin, "Films", "watch", "films", &fixture("watch-library")).await;
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{scan_id}/run"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let accepted: Value = r.json();
    let run_id = accepted["run_id"].as_i64().expect("run_id");
    let run = wait_for_run(&admin, scan_id, run_id).await;
    assert!(
        matches!(run["status"].as_str(), Some("completed" | "failed")),
        "scan run terminal status: {run}"
    );
    let message = run["message"].as_str().unwrap_or("");
    assert!(message.contains("scan(s) finished"), "message: {message}");
    let job = app
        .state
        .jobs
        .job(&format!("task-{run_id}"))
        .expect("scan run job");
    assert!(job.done);
    assert_eq!(
        job.status,
        if run["status"] == "completed" {
            vundabar_types::events::JobStatus::Completed
        } else {
            vundabar_types::events::JobStatus::Failed
        }
    );
    let task = task_by_kind(&admin, "library_scan").await;
    assert_eq!(task["last_status"], run["status"]);
    let overview: Value = admin.get("/api/v1/admin/overview").await.json();
    assert_eq!(overview["watch_libraries"], 1);
    let _ = watch_id;
    if run["status"] == "completed" {
        assert!(overview["watch_items"].as_i64().unwrap_or(0) >= 1);
    }

    // Run history: newest first, task filter works, limit clamps to 1..=100.
    let all: Vec<Value> = admin.get("/api/v1/admin/tasks/runs").await.json();
    assert!(all.len() >= 4, "expected >= 4 runs, got {}", all.len());
    let ids: Vec<i64> = all
        .iter()
        .map(|run| run["id"].as_i64().expect("run id"))
        .collect();
    let sorted = {
        let mut copy = ids.clone();
        copy.sort_unstable_by(|a, b| b.cmp(a));
        copy
    };
    assert_eq!(ids, sorted, "runs newest first");
    let only_cleanup: Vec<Value> = admin
        .get(&format!(
            "/api/v1/admin/tasks/runs?task_id={cleanup_id}&limit=100"
        ))
        .await
        .json();
    assert!(!only_cleanup.is_empty());
    assert!(only_cleanup.iter().all(|run| run["task_id"] == cleanup_id));
    assert!(
        only_cleanup
            .iter()
            .all(|run| run["task_name"] == "Cache cleanup" && run["kind"] == "cache_cleanup")
    );
    let one: Vec<Value> = admin.get("/api/v1/admin/tasks/runs?limit=1").await.json();
    assert_eq!(one.len(), 1);
    let clamped: Vec<Value> = admin
        .get("/api/v1/admin/tasks/runs?limit=1000")
        .await
        .json();
    assert!(clamped.len() <= 100);
    let zero: Vec<Value> = admin.get("/api/v1/admin/tasks/runs?limit=0").await.json();
    assert_eq!(zero.len(), 1, "limit 0 clamps to 1");
    let none: Vec<Value> = admin
        .get("/api/v1/admin/tasks/runs?task_id=999999")
        .await
        .json();
    assert!(none.is_empty());

    // Trigger + finish are persisted as activity entries.
    let started: Value = admin
        .get("/api/v1/admin/activity?kind=task.started&limit=50")
        .await
        .json();
    let started_entries = started["entries"].as_array().expect("entries");
    assert!(
        started_entries.len() >= 4,
        "started entries: {started_entries:?}"
    );
    assert!(
        started_entries
            .iter()
            .any(|entry| entry["username"] == "admin"
                && entry["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Library scan")),
        "manual trigger attributed to admin"
    );
    assert!(started_entries.iter().any(|entry| {
        entry["message"]
            .as_str()
            .unwrap_or("")
            .contains("manual trigger by admin")
    }));
    let finished: Value = admin
        .get("/api/v1/admin/activity?kind=task.finished&limit=50")
        .await
        .json();
    let finished_entries = finished["entries"].as_array().expect("entries");
    assert!(
        finished_entries.iter().any(|entry| entry["level"] == "info"
            && entry["message"]
                .as_str()
                .unwrap_or("")
                .contains("Cache cleanup")),
        "finished entries: {finished_entries:?}"
    );
    app.shutdown().await;
}
