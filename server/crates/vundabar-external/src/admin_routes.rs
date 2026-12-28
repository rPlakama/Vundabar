//! Opt-in `/api/v1/admin/*` routes mounted only when `ExternalConfig::allow_admin`
//! is `true`. When `false` (the default), these paths are not mounted at all and
//! return `404 not_found` locally without touching `vundabar-internal`.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Map, Value};
use vundabar_bridge_proto::ExternalRequest;
use vundabar_types::{
    BackupRestoreRequest, CreateUserRequest, LibraryUpsertRequest, PathValidationRequest,
    ScanRequest, ServerSettingsUpdate, UpdateTaskRequest, UpdateUserRequest,
};

use crate::EdgeState;
use crate::http::{forward_json as forward, forward_stream};

#[derive(Debug, Default, Deserialize)]
struct TaskRunsParams {
    #[serde(default)]
    task_id: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct ActivityParams {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct PruneParams {
    #[serde(default)]
    retention_days: Option<i64>,
}

async fn download_backup(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(file_name): Path<String>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::AdminDownloadBackup { file_name },
    )
    .await
}

/// Admin routes merged into the edge router only when `allow_admin == true`.
pub fn router() -> Router<Arc<EdgeState>> {
    Router::new()
        .route(
            "/api/v1/admin/overview",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminOverview).await
            }),
        )
        .route(
            "/api/v1/admin/libraries",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListLibraries).await
            })
            .post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Json(req): Json<LibraryUpsertRequest>| async move {
                    forward(s.0, h, ExternalRequest::AdminCreateLibrary { req }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/libraries/validate",
            post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Json(req): Json<PathValidationRequest>| async move {
                    forward(s.0, h, ExternalRequest::AdminValidateLibraryPath { req }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/libraries/{id}",
            patch(
                |s: State<Arc<EdgeState>>,
                 h: HeaderMap,
                 Path(id): Path<i64>,
                 Json(req): Json<LibraryUpsertRequest>| async move {
                    forward(s.0, h, ExternalRequest::AdminUpdateLibrary { id, req }).await
                },
            )
            .delete(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    forward(s.0, h, ExternalRequest::AdminDeleteLibrary { id }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/libraries/{id}/options",
            patch(
                |s: State<Arc<EdgeState>>,
                 h: HeaderMap,
                 Path(id): Path<i64>,
                 Json(patch): Json<Map<String, Value>>| async move {
                    forward(s.0, h, ExternalRequest::AdminPatchLibraryOptions { id, patch }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/libraries/{id}/scan",
            post(|s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                forward(s.0, h, ExternalRequest::AdminScanLibrary { id }).await
            }),
        )
        .route(
            "/api/v1/admin/scan",
            post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, body: Option<Json<ScanRequest>>| async move {
                    let library_id = body.and_then(|j| j.0.library_id);
                    forward(s.0, h, ExternalRequest::AdminScanAll { library_id }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/scan/cancel",
            post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, body: Option<Json<ScanRequest>>| async move {
                    let library_id = body.and_then(|j| j.0.library_id);
                    forward(s.0, h, ExternalRequest::AdminCancelScan { library_id }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/scans",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListScans).await
            }),
        )
        .route(
            "/api/v1/admin/users",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListUsers).await
            })
            .post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Json(req): Json<CreateUserRequest>| async move {
                    forward(s.0, h, ExternalRequest::AdminCreateUser { req }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/users/{id}",
            patch(
                |s: State<Arc<EdgeState>>,
                 h: HeaderMap,
                 Path(id): Path<i64>,
                 body: Option<Json<UpdateUserRequest>>| async move {
                    let req = body.map(|j| j.0).unwrap_or_default();
                    forward(s.0, h, ExternalRequest::AdminUpdateUser { id, req }).await
                },
            )
            .delete(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    forward(s.0, h, ExternalRequest::AdminDeleteUser { id }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/access-matrix",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminAccessMatrix).await
            }),
        )
        .route(
            "/api/v1/admin/sessions",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListSessions).await
            }),
        )
        .route(
            "/api/v1/admin/sessions/{id}",
            delete(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    forward(s.0, h, ExternalRequest::AdminDeleteSession { id }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/api-keys",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListApiKeys).await
            }),
        )
        .route(
            "/api/v1/admin/api-keys/external",
            delete(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminDeleteExternalApiKeys).await
            }),
        )
        .route(
            "/api/v1/admin/api-keys/{id}",
            delete(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    forward(s.0, h, ExternalRequest::AdminDeleteApiKey { id }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/settings",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminGetSettings).await
            })
            .put(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Json(update): Json<ServerSettingsUpdate>| async move {
                    forward(s.0, h, ExternalRequest::AdminPutSettings { update }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/tasks",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListTasks).await
            }),
        )
        .route(
            "/api/v1/admin/tasks/runs",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Query(q): Query<TaskRunsParams>| async move {
                    forward(
                        s.0,
                        h,
                        ExternalRequest::AdminListTaskRuns {
                            task_id: q.task_id,
                            limit: q.limit,
                        },
                    )
                    .await
                },
            ),
        )
        .route(
            "/api/v1/admin/tasks/{id}",
            patch(
                |s: State<Arc<EdgeState>>,
                 h: HeaderMap,
                 Path(id): Path<i64>,
                 body: Option<Json<UpdateTaskRequest>>| async move {
                    let req = body.map(|j| j.0).unwrap_or_default();
                    forward(s.0, h, ExternalRequest::AdminPatchTask { id, req }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/tasks/{id}/run",
            post(|s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                forward(s.0, h, ExternalRequest::AdminRunTask { id }).await
            }),
        )
        .route(
            "/api/v1/admin/tasks/{id}/cancel",
            post(|s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                forward(s.0, h, ExternalRequest::AdminCancelTask { id }).await
            }),
        )
        .route(
            "/api/v1/admin/activity",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Query(q): Query<ActivityParams>| async move {
                    forward(
                        s.0,
                        h,
                        ExternalRequest::AdminListActivity {
                            kind: q.kind,
                            level: q.level,
                            cursor: q.cursor,
                            limit: q.limit,
                        },
                    )
                    .await
                },
            ),
        )
        .route(
            "/api/v1/admin/activity/prune",
            post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, body: Option<Json<PruneParams>>| async move {
                    let retention_days = body.and_then(|j| j.0.retention_days);
                    forward(s.0, h, ExternalRequest::AdminPruneActivity { retention_days }).await
                },
            ),
        )
        .route(
            "/api/v1/admin/backup",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminListBackups).await
            }),
        )
        .route(
            "/api/v1/admin/backup/export",
            post(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                forward(s.0, h, ExternalRequest::AdminExportBackup).await
            }),
        )
        .route(
            "/api/v1/admin/backup/download/{file_name}",
            get(download_backup),
        )
        .route(
            "/api/v1/admin/backup/restore",
            post(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Json(req): Json<BackupRestoreRequest>| async move {
                    forward(s.0, h, ExternalRequest::AdminRestoreBackup { req }).await
                },
            ),
        )
}
