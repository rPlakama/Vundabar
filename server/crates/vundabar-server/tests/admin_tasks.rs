//! Admin scheduled-task + overview integration tests (W4-S3): overview counts,
//! storage/DB stats and in-flight scan/job snapshots; task listing/patching/
//! validation (next_run_at scheduling); cancel of task runs + related
//! scan/trickplay jobs; manual triggers with persisted `task_runs` history,
//! `JobProgress` snapshots and cache-cleanup side effects.
//!
//! Activity listing/filtering/pagination/prune lives in `admin_activity.rs`;
//! real task-run execution (library_scan/cache_cleanup) lives in
//! `admin_task_runs.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use common::{TestApp, TestClient, TestResponse};
use serde_json::{Value, json};
use vundabar_server::jobs::new_job;
use vundabar_types::MediaSpace;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

fn lib_dir(app: &TestApp, name: &str) -> PathBuf {
    let dir = app.dir.path().join("media").join(name);
    std::fs::create_dir_all(&dir).expect("create library temp dir");
    dir
}

fn details(response: &TestResponse) -> Value {
    let body: Value = response.json();
    body.pointer("/error/details")
        .cloned()
        .unwrap_or(Value::Null)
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

/// Insert a synthetic running task_runs row plus its in-memory job, so cancel /
/// conflict handling can be exercised deterministically.
async fn insert_running_run(app: &TestApp, task: &Value) -> i64 {
    let task_id = task["id"].as_i64().expect("task id");
    let now = app.state.now_ms();
    let done = sqlx::query(
        "INSERT INTO task_runs (task_id, task_name, kind, status, started_at, triggered_by)
         VALUES (?1, ?2, ?3, 'running', ?4, 'admin')",
    )
    .bind(task_id)
    .bind(task["name"].as_str().expect("name"))
    .bind(task["kind"].as_str().expect("kind"))
    .bind(now)
    .execute(app.state.db.library())
    .await
    .expect("insert synthetic run");
    let run_id = done.last_insert_rowid();
    let job = new_job(
        &format!("task-{run_id}"),
        task["kind"].as_str().expect("kind"),
        task["name"].as_str().expect("name"),
    );
    app.state.jobs.upsert_job(&app.state.events, job);
    run_id
}

fn fake_scan(scan_id: &str, library_id: i64) -> ScanProgressDto {
    ScanProgressDto {
        scan_id: scan_id.to_owned(),
        library_id,
        library_name: "Fake".to_owned(),
        space: MediaSpace::Watch,
        phase: ScanPhase::Discovering,
        files_total: 0,
        files_done: 0,
        items_created: 0,
        items_updated: 0,
        items_skipped: 0,
        errors: 0,
        done: false,
        started_at: vundabar_server::db::now_ms(),
        finished_at: None,
        cancelled: false,
        error: None,
    }
}

#[tokio::test]
async fn overview_reports_counts_storage_db_and_jobs() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let bob = admin
        .post(
            "/api/v1/admin/users",
            Some(json!({"username": "bob", "password": "memberpass1", "role": "member"})),
        )
        .await;
    assert_eq!(bob.status, StatusCode::OK);
    let _bob_client = app.login("bob", "memberpass1").await;
    let watch_id = create_library(
        &admin,
        "Films",
        "watch",
        "films",
        &lib_dir(&app, "overview-w"),
    )
    .await;
    let _read_id = create_library(
        &admin,
        "Manga",
        "read",
        "manga",
        &lib_dir(&app, "overview-r"),
    )
    .await;
    // One API key (scope: admin).
    let key = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({"name": "ops", "scopes": ["admin"]})),
        )
        .await;
    assert_eq!(key.status, StatusCode::OK);

    let response = admin.get("/api/v1/admin/overview").await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text());
    let overview: Value = response.json();
    let now = vundabar_server::db::now_ms();
    assert_eq!(overview["version"], env!("CARGO_PKG_VERSION"));
    assert!(!overview["git_rev"].as_str().unwrap_or("").is_empty());
    let server_time = overview["server_time_ms"].as_i64().expect("server_time_ms");
    assert!(
        (server_time - now).abs() < 60_000,
        "server_time_ms near now"
    );
    let uptime = overview["uptime_secs"].as_i64().expect("uptime_secs");
    assert!((0..=120).contains(&uptime), "uptime: {uptime}");
    assert_eq!(
        overview["bind_addr"].as_str().expect("bind_addr"),
        app.state.config.bind_addr.to_string()
    );
    assert_eq!(overview["accounts"], 2);
    assert_eq!(overview["admins"], 1);
    assert_eq!(overview["watch_libraries"], 1);
    assert_eq!(overview["read_libraries"], 1);
    assert_eq!(overview["watch_items"], 0);
    assert_eq!(overview["read_works"], 0);
    assert_eq!(overview["active_sessions"], 2, "admin + bob sessions");
    assert_eq!(overview["active_api_keys"], 1);

    let storage = &overview["storage"];
    let config_dirs = (
        app.state.config.data_dir.to_string_lossy().into_owned(),
        app.state.config.cache_dir.to_string_lossy().into_owned(),
        app.state
            .config
            .transcode_dir
            .to_string_lossy()
            .into_owned(),
    );
    assert_eq!(storage["data_dir"], config_dirs.0);
    assert_eq!(storage["cache_dir"], config_dirs.1);
    assert_eq!(storage["transcode_dir"], config_dirs.2);
    assert!(storage["data_dir_bytes"].as_u64().expect("data_dir_bytes") > 0);
    assert!(storage["cache_dir_bytes"].is_u64());
    assert!(storage["transcode_dir_bytes"].is_u64());

    let database = &overview["database"];
    assert!(
        database["library_db_bytes"]
            .as_u64()
            .expect("library bytes")
            > 0
    );
    assert!(database["media_db_bytes"].as_u64().expect("media bytes") > 0);
    assert!(database["library_wal_bytes"].is_u64());
    assert!(database["media_wal_bytes"].is_u64());
    assert!(
        database["write_epoch"].as_u64().expect("write_epoch") > 0,
        "mutations bump the write epoch"
    );
    assert_eq!(overview["scans"], json!([]));
    assert_eq!(overview["jobs"], json!([]));

    // In-flight scans/jobs are included in the overview snapshot.
    app.state
        .jobs
        .upsert_scan(&app.state.events, fake_scan("scan-overview", watch_id));
    let mut job = new_job("task-overview", "library_scan", "Library scan");
    job.message = Some("scanning".to_owned());
    app.state.jobs.upsert_job(&app.state.events, job);
    let overview: Value = admin.get("/api/v1/admin/overview").await.json();
    let scans = overview["scans"].as_array().expect("scans");
    assert_eq!(scans.len(), 1);
    assert_eq!(scans[0]["scan_id"], "scan-overview");
    assert_eq!(scans[0]["library_id"], watch_id);
    assert_eq!(scans[0]["done"], false);
    let jobs = overview["jobs"].as_array().expect("jobs");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["job_id"], "task-overview");
    assert_eq!(jobs[0]["kind"], "library_scan");
    assert_eq!(jobs[0]["label"], "Library scan");
    assert_eq!(jobs[0]["status"], "running");
    app.shutdown().await;
}

#[tokio::test]
async fn scheduled_task_listing_patch_and_validation() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    let list = tasks(&admin).await;
    assert_eq!(list.len(), 3, "seeded scheduled tasks: {list:?}");
    assert_eq!(list[0]["name"], "Library scan");
    assert_eq!(list[0]["kind"], "library_scan");
    assert_eq!(list[0]["interval_secs"], 21600);
    assert_eq!(list[0]["enabled"], false);
    assert_eq!(list[0]["next_run_at"], Value::Null);
    assert_eq!(list[0]["last_status"], "idle");
    assert_eq!(list[1]["kind"], "trickplay");
    assert_eq!(list[1]["interval_secs"], 86400);
    assert_eq!(list[2]["kind"], "cache_cleanup");
    assert_eq!(list[2]["interval_secs"], 86400);
    let scan_id = list[0]["id"].as_i64().expect("task id");

    // Enabling a task with a NULL next_run_at schedules now + interval.
    let now = vundabar_server::db::now_ms();
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{scan_id}"),
            Some(json!({"enabled": true, "interval_secs": 3600, "name": "Nightly scan"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let patched: Value = r.json();
    assert_eq!(patched["name"], "Nightly scan");
    assert_eq!(patched["enabled"], true);
    assert_eq!(patched["interval_secs"], 3600);
    let next = patched["next_run_at"].as_i64().expect("next_run_at");
    let delta = next - now;
    assert!(
        (3_590_000..=3_610_000).contains(&delta),
        "next_run_at should be ~now+3600s, delta={delta}"
    );
    assert!(patched["updated_at"].as_i64().expect("updated_at") > 0);

    // Changing the interval while enabled reschedules from now.
    let now = vundabar_server::db::now_ms();
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{scan_id}"),
            Some(json!({"interval_secs": 60})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let delta = r.json::<Value>()["next_run_at"].as_i64().expect("next") - now;
    assert!((59_000..=61_000).contains(&delta), "delta={delta}");

    // Validation: interval bounds, name length/uniqueness, unknown id.
    for body in [
        json!({"interval_secs": 59}),
        json!({"interval_secs": 30 * 24 * 3600 + 1}),
        json!({"name": ""}),
        json!({"name": "x".repeat(65)}),
    ] {
        let r = admin
            .patch(
                &format!("/api/v1/admin/tasks/{scan_id}"),
                Some(body.clone()),
            )
            .await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "body {body}: {}",
            r.text()
        );
        assert_eq!(r.error_code().as_deref(), Some("validation_failed"));
    }
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{scan_id}"),
            Some(json!({"name": "Trickplay generation"})),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(details(&r)["code"], "duplicate_name");
    let r = admin
        .patch("/api/v1/admin/tasks/999999", Some(json!({"enabled": true})))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Disabling clears next_run_at; re-enabling schedules now + interval again.
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{scan_id}"),
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let disabled: Value = r.json();
    assert_eq!(disabled["enabled"], false);
    assert_eq!(disabled["next_run_at"], Value::Null);
    let now = vundabar_server::db::now_ms();
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{scan_id}"),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let delta = r.json::<Value>()["next_run_at"].as_i64().expect("next") - now;
    assert!((59_000..=61_000).contains(&delta), "delta={delta}");

    // Bodyless PATCH (optional-body extractor) is a no-op, not a 422.
    let r = admin
        .patch(&format!("/api/v1/admin/tasks/{scan_id}"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "bodyless PATCH: {}", r.text());
    assert_eq!(r.json::<Value>()["name"], "Nightly scan");

    // Other tasks untouched; activity recorded.
    let fresh = tasks(&admin).await;
    assert_eq!(fresh[1]["enabled"], false);
    assert_eq!(fresh[1]["next_run_at"], Value::Null);
    assert_eq!(fresh[2]["enabled"], false);
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=admin.task&limit=20")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(
        entries
            .iter()
            .any(|entry| entry["kind"] == "admin.task_updated"
                && entry["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Nightly scan")),
        "{entries:?}"
    );
    app.shutdown().await;
}

#[tokio::test]
async fn cancel_task_marks_runs_and_related_jobs_cancelled() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let scan_task = task_by_kind(&admin, "library_scan").await;
    let trickplay_task = task_by_kind(&admin, "trickplay").await;
    let cleanup_task = task_by_kind(&admin, "cache_cleanup").await;
    let scan_id = scan_task["id"].as_i64().expect("id");
    let trickplay_id = trickplay_task["id"].as_i64().expect("id");
    let cleanup_id = cleanup_task["id"].as_i64().expect("id");

    // library_scan: cancels the task run, the task job and active scans.
    let run_id = insert_running_run(&app, &scan_task).await;
    app.state
        .jobs
        .upsert_scan(&app.state.events, fake_scan("scan-cancel-me", 7));
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{scan_id}/cancel"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.json::<Value>()["ok"], true);
    let runs: Vec<Value> = admin
        .get(&format!(
            "/api/v1/admin/tasks/runs?task_id={scan_id}&limit=10"
        ))
        .await
        .json();
    let run = runs
        .iter()
        .find(|run| run["id"] == run_id)
        .expect("run row");
    assert_eq!(run["status"], "cancelled");
    assert_eq!(run["message"], "cancelled by admin");
    assert!(run["finished_at"].as_i64().is_some());
    let task = task_by_kind(&admin, "library_scan").await;
    assert_eq!(task["last_status"], "cancelled");
    assert_eq!(
        task["next_run_at"],
        Value::Null,
        "disabled task stays unscheduled"
    );
    assert!(app.state.jobs.is_scan_cancelled("scan-cancel-me"));
    let scan = app.state.jobs.scan("scan-cancel-me").expect("fake scan");
    assert!(scan.cancelled);
    let job = app
        .state
        .jobs
        .job(&format!("task-{run_id}"))
        .expect("task job");
    assert!(job.done);
    assert_eq!(job.status, vundabar_types::events::JobStatus::Cancelled);
    let mut scan = app.state.jobs.scan("scan-cancel-me").expect("fake scan");
    app.state
        .jobs
        .finish_scan(&app.state.events, &mut scan, ScanPhase::Cancelled);

    // trickplay: cancels task-* job + every `trickplay-*` job.
    let run_id = insert_running_run(&app, &trickplay_task).await;
    let mut tp_job = new_job("trickplay-fake-1", "trickplay", "Trickplay");
    tp_job.message = Some("generating".to_owned());
    app.state.jobs.upsert_job(&app.state.events, tp_job);
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{trickplay_id}/cancel"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(app.state.jobs.is_cancelled("trickplay-fake-1"));
    let tp = app
        .state
        .jobs
        .job("trickplay-fake-1")
        .expect("trickplay job");
    assert!(tp.done);
    assert_eq!(tp.status, vundabar_types::events::JobStatus::Cancelled);
    let runs: Vec<Value> = admin
        .get(&format!(
            "/api/v1/admin/tasks/runs?task_id={trickplay_id}&limit=10"
        ))
        .await
        .json();
    assert_eq!(
        runs.iter().find(|run| run["id"] == run_id).expect("run")["status"],
        "cancelled"
    );
    assert_eq!(
        task_by_kind(&admin, "trickplay").await["last_status"],
        "cancelled"
    );

    // cache_cleanup: cancels the task run + task job only.
    let run_id = insert_running_run(&app, &cleanup_task).await;
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/cancel"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let runs: Vec<Value> = admin
        .get(&format!(
            "/api/v1/admin/tasks/runs?task_id={cleanup_id}&limit=10"
        ))
        .await
        .json();
    let run = runs.iter().find(|run| run["id"] == run_id).expect("run");
    assert_eq!(run["status"], "cancelled");
    assert_eq!(
        task_by_kind(&admin, "cache_cleanup").await["last_status"],
        "cancelled"
    );
    let job = app
        .state
        .jobs
        .job(&format!("task-{run_id}"))
        .expect("task job");
    assert!(job.done);
    assert_eq!(job.status, vundabar_types::events::JobStatus::Cancelled);

    // A running run blocks a new trigger with 409 `task_running`; cancelling
    // clears it and a manual trigger is accepted again.
    let blocked_run = insert_running_run(&app, &cleanup_task).await;
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/run"), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
    assert_eq!(details(&r)["reason"], "task_running");
    assert_eq!(details(&r)["run_id"], blocked_run);
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/cancel"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = admin
        .post(&format!("/api/v1/admin/tasks/{cleanup_id}/run"), None)
        .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "trigger after cancel: {}",
        r.text()
    );
    let accepted: Value = r.json();
    let run_id = accepted["run_id"].as_i64().expect("run_id");
    assert_eq!(accepted["task_id"], cleanup_id);
    assert_eq!(accepted["job_id"], format!("task-{run_id}"));
    let run = wait_for_run(&admin, cleanup_id, run_id).await;
    assert_eq!(run["status"], "completed");
    assert_eq!(run["triggered_by"], "admin");
    let job = app
        .state
        .jobs
        .job(&format!("task-{run_id}"))
        .expect("task job after completion");
    assert!(job.done);
    assert_eq!(job.status, vundabar_types::events::JobStatus::Completed);
    assert_eq!(job.label, "Cache cleanup");
    assert_eq!(job.kind, "cache_cleanup");

    // Unknown task ids → 404.
    let r = admin.post("/api/v1/admin/tasks/999999/run", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = admin.post("/api/v1/admin/tasks/999999/cancel", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Cancels are logged as admin activity (with actor, no secrets).
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=admin.task&limit=50")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(
        entries
            .iter()
            .filter(|entry| entry["kind"] == "admin.task_cancelled")
            .count()
            >= 3,
        "expected >= 3 cancel entries: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .filter(|entry| entry["kind"] == "admin.task_cancelled")
            .all(|entry| entry["username"] == "admin")
    );
    app.shutdown().await;
}

/// The periodic scheduler (wired in `main.rs`, spawned here explicitly) triggers
/// enabled tasks whose `next_run_at` is NULL or in the past, and never triggers
/// disabled tasks.
#[tokio::test]
async fn scheduler_triggers_due_enabled_tasks_only() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;
    let cleanup = task_by_kind(&admin, "cache_cleanup").await;
    let scan = task_by_kind(&admin, "library_scan").await;
    let cleanup_id = cleanup["id"].as_i64().expect("cleanup id");
    let scan_id = scan["id"].as_i64().expect("scan id");

    // Enable cache_cleanup (next_run_at = now + 60s) and force it due.
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{cleanup_id}"),
            Some(json!({"enabled": true, "interval_secs": 60})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    // library_scan stays disabled but is also made "due" — it must be skipped.
    sqlx::query("UPDATE scheduled_tasks SET next_run_at = ?1 WHERE id IN (?2, ?3)")
        .bind(app.state.now_ms() - 5_000)
        .bind(cleanup_id)
        .bind(scan_id)
        .execute(app.state.db.library())
        .await
        .expect("force due tasks");

    vundabar_server::admin::tasks::spawn_scheduler(Arc::clone(&app.state));

    // The scheduler's first tick is immediate: a `scheduler`-triggered run appears.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let run = loop {
        let runs: Vec<Value> = admin
            .get(&format!(
                "/api/v1/admin/tasks/runs?task_id={cleanup_id}&limit=10"
            ))
            .await
            .json();
        if let Some(run) = runs.iter().find(|run| run["triggered_by"] == "scheduler") {
            break run.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "scheduler did not trigger the due task; runs: {runs:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(run["task_id"], cleanup_id);
    assert_eq!(run["kind"], "cache_cleanup");
    assert_eq!(run["task_name"], "Cache cleanup");
    let run_id = run["id"].as_i64().expect("run id");
    let finished = wait_for_run(&admin, cleanup_id, run_id).await;
    assert_eq!(finished["status"], "completed", "scheduled run: {finished}");

    // The task stays enabled and is rescheduled one interval into the future;
    // the disabled task was never triggered.
    let cleanup_after = task_by_kind(&admin, "cache_cleanup").await;
    assert_eq!(cleanup_after["enabled"], true);
    assert_eq!(cleanup_after["last_status"], "completed");
    let next = cleanup_after["next_run_at"].as_i64().expect("next_run_at");
    let now = vundabar_server::db::now_ms();
    assert!(
        (next - now) > 30_000 && (next - now) <= 61_000,
        "rescheduled ~60s ahead: next-now={}",
        next - now
    );
    let scan_runs: Vec<Value> = admin
        .get(&format!(
            "/api/v1/admin/tasks/runs?task_id={scan_id}&limit=10"
        ))
        .await
        .json();
    assert!(
        scan_runs.is_empty(),
        "disabled task must not be triggered: {scan_runs:?}"
    );

    // Scheduled starts are logged with the system origin (no acting account).
    let activity: Value = admin
        .get("/api/v1/admin/activity?kind=task.started&limit=20")
        .await
        .json();
    let entries = activity["entries"].as_array().expect("entries");
    assert!(
        entries.iter().any(|entry| entry["message"]
            .as_str()
            .unwrap_or("")
            .contains("scheduled")
            && entry["username"].is_null()),
        "scheduled start logged: {entries:?}"
    );

    // Stop the scheduler from re-triggering when the test drops its temp state.
    let r = admin
        .patch(
            &format!("/api/v1/admin/tasks/{cleanup_id}"),
            Some(json!({"enabled": false})),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    app.shutdown().await;
}
