//! Opt-in dispatcher for `/api/v1/admin/*` over `internal.sock`.
//!
//! Only reachable when `internal_rpc_allow_admin = true`, `caller.role == Admin`,
//! AND the key carries `ApiKeyScope::Admin`.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use tokio::net::UnixStream;
use vundabar_bridge_proto::{ExternalJsonResponse, ExternalRequest};

use crate::admin::{
    OptionalApiJson, activity, backup, libraries, overview, settings, tasks, users,
};
use crate::auth::extractors::AdminUser;
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::state::AppState;

use super::{json_ok, stream};

pub(crate) async fn handle_admin_download(
    state: &Arc<AppState>,
    admin: AdminUser,
    file_name: String,
    out: &mut UnixStream,
) {
    let res = backup::download_backup(State(Arc::clone(state)), admin, Path(file_name)).await;
    stream::send_app_response_or_error(res, out).await;
}

pub(crate) async fn dispatch_admin_json(
    state: &Arc<AppState>,
    admin: AdminUser,
    req: ExternalRequest,
) -> AppResult<ExternalJsonResponse> {
    match req {
        ExternalRequest::AdminOverview => {
            let Json(resp) = overview::overview(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListLibraries => {
            let Json(resp) = libraries::list_libraries(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminCreateLibrary { req } => {
            let Json(resp) = libraries::create_library(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                ApiJson(req),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminUpdateLibrary { id, req } => {
            let Json(resp) = libraries::update_library(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
                ApiJson(req),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminDeleteLibrary { id } => {
            let Json(resp) = libraries::delete_library(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminValidateLibraryPath { req } => {
            let Json(resp) =
                libraries::validate_library_path(State(Arc::clone(state)), admin, ApiJson(req))
                    .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminPatchLibraryOptions { id, patch } => {
            let Json(resp) = settings::patch_library_options(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
                ApiJson(patch),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminScanLibrary { id } => {
            let Json(resp) = libraries::scan_library(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminScanAll { library_id } => {
            let Json(resp) = libraries::scan_all(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                OptionalApiJson(vundabar_types::ScanRequest {
                    library_id,
                    force: None,
                }),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminCancelScan { library_id } => {
            let Json(resp) = libraries::cancel_scan(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                OptionalApiJson(vundabar_types::ScanRequest {
                    library_id,
                    force: None,
                }),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListScans => {
            let Json(resp) = libraries::list_scans(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListUsers => {
            let Json(resp) = users::list_users(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminCreateUser { req } => {
            let Json(resp) = users::create_user(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                ApiJson(req),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminUpdateUser { id, req } => {
            let Json(resp) = users::update_user(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
                OptionalApiJson(req),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminDeleteUser { id } => {
            let Json(resp) =
                users::delete_user(State(Arc::clone(state)), admin, HeaderMap::new(), Path(id))
                    .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminAccessMatrix => {
            let Json(resp) = users::access_matrix(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListSessions => {
            let Json(resp) = users::list_sessions_handler(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminDeleteSession { id } => {
            let Json(resp) = users::delete_session_handler(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListApiKeys => {
            let Json(resp) = users::list_api_keys_handler(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminDeleteExternalApiKeys => {
            let Json(resp) = users::delete_external_api_keys_handler(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminDeleteApiKey { id } => {
            let Json(resp) = users::delete_api_key_handler(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminGetSettings => {
            let Json(resp) = settings::get_settings(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminPutSettings { update } => {
            let Json(resp) = settings::put_settings(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                ApiJson(update),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListTasks => {
            let Json(resp) = tasks::list_tasks(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListTaskRuns { task_id, limit } => {
            let Json(resp) = tasks::list_task_runs(
                State(Arc::clone(state)),
                admin,
                ApiQuery(tasks::TaskRunsQuery { task_id, limit }),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminPatchTask { id, req } => {
            let Json(resp) = tasks::patch_task(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                Path(id),
                OptionalApiJson(req),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminRunTask { id } => {
            let Json(resp) =
                tasks::run_task(State(Arc::clone(state)), admin, HeaderMap::new(), Path(id))
                    .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminCancelTask { id } => {
            let Json(resp) =
                tasks::cancel_task(State(Arc::clone(state)), admin, HeaderMap::new(), Path(id))
                    .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListActivity {
            kind,
            level,
            cursor,
            limit,
        } => {
            let Json(resp) = activity::list_activity(
                State(Arc::clone(state)),
                admin,
                ApiQuery(activity::ActivityQuery {
                    kind,
                    level,
                    cursor,
                    limit,
                }),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminPruneActivity { retention_days } => {
            let Json(resp) = activity::prune_activity(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                OptionalApiJson(activity::ActivityPruneRequest { retention_days }),
            )
            .await?;
            json_ok(resp)
        }
        ExternalRequest::AdminListBackups => {
            let Json(resp) = backup::list_backups_handler(State(Arc::clone(state)), admin).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminExportBackup => {
            let Json(resp) =
                backup::export_backup(State(Arc::clone(state)), admin, HeaderMap::new()).await?;
            json_ok(resp)
        }
        ExternalRequest::AdminRestoreBackup { req } => {
            let Json(resp) = backup::restore_backup_handler(
                State(Arc::clone(state)),
                admin,
                HeaderMap::new(),
                ApiJson(req),
            )
            .await?;
            json_ok(resp)
        }
        _ => Err(AppError::internal("unexpected non-admin RPC variant")),
    }
}
