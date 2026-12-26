//! Integration tests for Auto-Library-Scan: wall-clock schedule persistence &
//! validation, per-library `options.auto_scan` opt-out, and startup
//! reconciliation.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use common::{TestApp, TestClient};
use serde_json::{Value, json};
use vundabar_server::admin::tasks::reconcile_startup_schedules;
use vundabar_server::db::now_ms;

fn lib_dir(app: &TestApp, name: &str) -> PathBuf {
    let dir = app.dir.path().join("media").join(name);
    std::fs::create_dir_all(&dir).expect("create library temp dir");
    dir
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

async fn library_scan_task(admin: &TestClient) -> Value {
    let list: Vec<Value> = admin.get("/api/v1/admin/tasks").await.json();
    list.into_iter()
        .find(|t| t["kind"] == "library_scan")
        .expect("library_scan task seeded")
}

async fn wait_for_run(admin: &TestClient, task_id: i64, run_id: i64) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let resp = admin
            .get(&format!(
                "/api/v1/admin/tasks/runs?task_id={task_id}&limit=50"
            ))
            .await;
        assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());
        let runs: Vec<Value> = resp.json();
        if let Some(run) = runs.iter().find(|r| r["id"] == run_id)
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

#[tokio::test]
async fn wall_clock_schedule_patch_validation_and_persistence() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    let seeded = library_scan_task(&admin).await;
    let task_id = seeded["id"].as_i64().expect("task id");
    assert_eq!(seeded["schedule_mode"], "daily");
    assert_eq!(seeded["enabled"], false);
    assert_eq!(seeded["run_on_startup"], false);
    assert!(
        !seeded["server_timezone"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "server_timezone should be populated"
    );

    // Invalid schedule_mode, day_of_week, hour, minute are rejected.
    for bad in [
        json!({ "schedule_mode": "monthly" }),
        json!({ "day_of_week": 0 }),
        json!({ "day_of_week": 8 }),
        json!({ "hour": 24 }),
        json!({ "minute": 60 }),
    ] {
        let resp = admin
            .patch(&format!("/api/v1/admin/tasks/{task_id}"), Some(bad))
            .await;
        assert_eq!(
            resp.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "expected validation error: {}",
            resp.text()
        );
    }

    // Enable biweekly on Wednesday 04:30 with run_on_startup = true.
    let now = now_ms();
    let resp = admin
        .patch(
            &format!("/api/v1/admin/tasks/{task_id}"),
            Some(json!({
                "enabled": true,
                "schedule_mode": "biweekly",
                "day_of_week": 3,
                "hour": 4,
                "minute": 30,
                "run_on_startup": true,
            })),
        )
        .await;
    assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());
    let updated: Value = resp.json();
    assert_eq!(updated["enabled"], true);
    assert_eq!(updated["schedule_mode"], "biweekly");
    assert_eq!(updated["day_of_week"], 3);
    assert_eq!(updated["hour"], 4);
    assert_eq!(updated["minute"], 30);
    assert_eq!(updated["run_on_startup"], true);
    assert!(
        updated["anchor_date"].as_str().is_some(),
        "biweekly must persist anchor_date"
    );
    let next_run = updated["next_run_at"].as_i64().expect("next_run_at set");
    assert!(next_run > now, "next_run_at must be strictly in the future");

    // Switching back to daily clears anchor_date; disabling clears next_run_at.
    let resp = admin
        .patch(
            &format!("/api/v1/admin/tasks/{task_id}"),
            Some(json!({ "schedule_mode": "daily", "enabled": false })),
        )
        .await;
    assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());
    let disabled: Value = resp.json();
    assert_eq!(disabled["schedule_mode"], "daily");
    assert!(disabled["anchor_date"].is_null());
    assert!(disabled["next_run_at"].is_null());
}

#[tokio::test]
async fn library_auto_scan_opt_out_skips_scheduled_scan_only() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    let opt_in_id = create_library(&admin, "OptIn", "read", "books", &lib_dir(&app, "optin")).await;
    let opt_out_id =
        create_library(&admin, "OptOut", "read", "books", &lib_dir(&app, "optout")).await;

    // Opt out the second library.
    let resp = admin
        .patch(
            &format!("/api/v1/admin/libraries/{opt_out_id}/options"),
            Some(json!({ "auto_scan": false })),
        )
        .await;
    assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());
    let lib_dto: Value = resp.json();
    assert_eq!(lib_dto["options"]["auto_scan"], false);

    // Run library_scan task -> only OptIn scans, OptOut is reported as opted out.
    let task_id = library_scan_task(&admin).await["id"].as_i64().expect("id");
    let trigger = admin
        .post(&format!("/api/v1/admin/tasks/{task_id}/run"), None)
        .await;
    assert_eq!(trigger.status, StatusCode::OK, "{}", trigger.text());
    let run_id = trigger.json::<Value>()["run_id"].as_i64().expect("run_id");
    let finished = wait_for_run(&admin, task_id, run_id).await;
    assert_eq!(finished["status"], "completed");
    let msg = finished["message"].as_str().unwrap_or_default();
    assert!(
        msg.contains("1 scan(s) finished") && msg.contains("1 opted out"),
        "unexpected run message: {msg}"
    );

    // Manual single-library scan still works on an opted-out library.
    let manual = admin
        .post(&format!("/api/v1/admin/libraries/{opt_out_id}/scan"), None)
        .await;
    assert_eq!(manual.status, StatusCode::OK, "{}", manual.text());

    // Opt out the first library too -> scheduled task reports all opted out.
    let resp = admin
        .patch(
            &format!("/api/v1/admin/libraries/{opt_in_id}/options"),
            Some(json!({ "auto_scan": false })),
        )
        .await;
    assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());
    let trigger2 = admin
        .post(&format!("/api/v1/admin/tasks/{task_id}/run"), None)
        .await;
    assert_eq!(trigger2.status, StatusCode::OK, "{}", trigger2.text());
    let run_id2 = trigger2.json::<Value>()["run_id"].as_i64().expect("run_id");
    let finished2 = wait_for_run(&admin, task_id, run_id2).await;
    assert_eq!(finished2["status"], "completed");
    let msg2 = finished2["message"].as_str().unwrap_or_default();
    assert!(
        msg2.contains("all 2 library(ies) opted out of auto-scan"),
        "unexpected run message: {msg2}"
    );
}

#[tokio::test]
async fn startup_reconciliation_advances_overdue_wall_clock_and_collects_startup_tasks() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "password123").await;

    let task_id = library_scan_task(&admin).await["id"].as_i64().expect("id");
    let resp = admin
        .patch(
            &format!("/api/v1/admin/tasks/{task_id}"),
            Some(json!({
                "enabled": true,
                "schedule_mode": "daily",
                "hour": 3,
                "minute": 0,
                "run_on_startup": false,
            })),
        )
        .await;
    assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());

    // Simulate downtime by rewinding next_run_at 2 hours into the past.
    let stale_ts = now_ms() - 2 * 3600 * 1000;
    sqlx::query("UPDATE scheduled_tasks SET next_run_at = ?1 WHERE id = ?2")
        .bind(stale_ts)
        .bind(task_id)
        .execute(app.state.db.library())
        .await
        .expect("rewind next_run_at");

    let startup = reconcile_startup_schedules(&app.state)
        .await
        .expect("reconcile");
    assert!(
        startup.is_empty(),
        "run_on_startup=false should not queue startup tasks"
    );
    let after = library_scan_task(&admin).await;
    assert!(
        after["next_run_at"].as_i64().expect("next_run_at") > now_ms(),
        "overdue wall-clock next_run_at must advance into the future"
    );

    // Enable run_on_startup and verify reconciliation returns the task.
    let resp = admin
        .patch(
            &format!("/api/v1/admin/tasks/{task_id}"),
            Some(json!({ "run_on_startup": true })),
        )
        .await;
    assert_eq!(resp.status, StatusCode::OK, "{}", resp.text());
    let startup2 = reconcile_startup_schedules(&app.state)
        .await
        .expect("reconcile");
    assert_eq!(startup2.len(), 1);
    assert_eq!(startup2[0].id, task_id);
}
