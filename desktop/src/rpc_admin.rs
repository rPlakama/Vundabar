//! RPC handlers for all 6 Admin Dashboard tabs (Overview, Libraries, Users, Tasks, Activity, Settings/Backups).

use std::sync::Arc;

use crate::daemon::CoreInner;
use crate::daemon_rpc::RpcReply;
use crate::protocol::UiRequest;

pub(crate) async fn handle_admin(core: &Arc<CoreInner>, req: &UiRequest) -> Option<RpcReply> {
    let client = match core.client().await {
        Ok(c) => c,
        Err(e) => return Some(RpcReply::err(e)),
    };
    let reply = match req {
        UiRequest::GetAdminOverview => RpcReply::from_res(client.admin_overview().await),
        UiRequest::GetAdminLibraries => RpcReply::from_res(client.admin_libraries().await),
        UiRequest::CreateAdminLibrary { req } => {
            RpcReply::from_res(client.admin_create_library(req).await)
        }
        UiRequest::ValidateAdminLibrary { req } => {
            RpcReply::from_res(client.admin_validate_library(req).await)
        }
        UiRequest::UpdateAdminLibrary { library_id, req } => {
            RpcReply::from_res(client.admin_update_library(*library_id, req).await)
        }
        UiRequest::DeleteAdminLibrary { library_id } => {
            RpcReply::from_res(client.admin_delete_library(*library_id).await)
        }
        UiRequest::PatchAdminLibraryOptions {
            library_id,
            options,
        } => RpcReply::from_res(
            client
                .admin_patch_library_options(*library_id, options)
                .await,
        ),
        UiRequest::TriggerLibraryScan { library_id } => {
            RpcReply::from_res(client.admin_trigger_scan(*library_id).await)
        }
        UiRequest::TriggerScanAll => RpcReply::from_res(client.admin_scan_all().await),
        UiRequest::CancelScan { library_id } => {
            RpcReply::from_res(client.admin_cancel_scan(*library_id).await)
        }
        UiRequest::GetAdminScans => RpcReply::from_res(client.admin_list_scans().await),
        UiRequest::GetAdminMetadataQueue => RpcReply::from_res(client.admin_metadata_queue().await),
        UiRequest::ApproveAdminMetadata { id } => {
            RpcReply::from_res(client.admin_metadata_approve(*id).await)
        }
        UiRequest::RejectAdminMetadata { id } => {
            RpcReply::from_res(client.admin_metadata_reject(*id).await)
        }
        UiRequest::GetAdminMetadataReview => {
            RpcReply::from_res(client.admin_metadata_review().await)
        }
        UiRequest::DismissAdminMetadataReview { work_id } => {
            RpcReply::from_res(client.admin_metadata_review_dismiss(*work_id).await)
        }
        UiRequest::GetAdminMetadataLocks => RpcReply::from_res(client.admin_metadata_locks().await),
        UiRequest::UpdateAdminMetadataLocks { req } => {
            RpcReply::from_res(client.admin_metadata_locks_update(req).await)
        }
        UiRequest::StartAdminMetadataMatch { req } => {
            RpcReply::from_res(client.admin_metadata_match(req).await)
        }
        UiRequest::GetAdminUsers => RpcReply::from_res(client.admin_users().await),
        UiRequest::CreateAdminUser { req } => {
            RpcReply::from_res(client.admin_create_user(req).await)
        }
        UiRequest::UpdateAdminUser { user_id, req } => {
            RpcReply::from_res(client.admin_update_user(*user_id, req).await)
        }
        UiRequest::DeleteAdminUser { user_id } => {
            RpcReply::from_res(client.admin_delete_user(*user_id).await)
        }
        UiRequest::GetAdminAccessMatrix => RpcReply::from_res(client.admin_access_matrix().await),
        UiRequest::GetAdminSessions => RpcReply::from_res(client.admin_sessions().await),
        UiRequest::RevokeAdminSession { session_id } => {
            RpcReply::from_res(client.admin_revoke_session(*session_id).await)
        }
        UiRequest::GetAdminApiKeys => RpcReply::from_res(client.admin_api_keys().await),
        UiRequest::RevokeAdminApiKey { key_id } => {
            RpcReply::from_res(client.admin_revoke_api_key(*key_id).await)
        }
        UiRequest::RevokeAllExternalApiKeys => {
            RpcReply::from_res(client.admin_revoke_all_external_keys().await)
        }
        UiRequest::GetAdminTasks => RpcReply::from_res(client.admin_tasks().await),
        UiRequest::UpdateAdminTask { task_id, req } => {
            RpcReply::from_res(client.admin_update_task(*task_id, req).await)
        }
        UiRequest::RunAdminTask { task_id } => {
            RpcReply::from_res(client.admin_run_task(*task_id).await)
        }
        UiRequest::CancelAdminTask { task_id } => {
            RpcReply::from_res(client.admin_cancel_task(*task_id).await)
        }
        UiRequest::GetAdminTaskRuns => RpcReply::from_res(client.admin_task_runs().await),
        UiRequest::GetAdminActivity {
            kind,
            level,
            cursor,
        } => RpcReply::from_res(
            client
                .admin_activity(kind.as_deref(), level.as_deref(), cursor.as_deref())
                .await,
        ),
        UiRequest::PruneAdminActivity { keep_days } => {
            RpcReply::from_res(client.admin_prune_activity(*keep_days).await)
        }
        UiRequest::GetAdminSettings => RpcReply::from_res(client.admin_get_settings().await),
        UiRequest::SaveAdminSettings { update } => {
            RpcReply::from_res(client.admin_put_settings(update).await)
        }
        UiRequest::ListAdminBackups => RpcReply::from_res(client.admin_list_backups().await),
        UiRequest::ExportAdminBackup => RpcReply::from_res(client.admin_export_backup().await),
        UiRequest::DownloadAdminBackup { file_name } => {
            match client.admin_download_backup(file_name).await {
                Ok((bytes, _)) => {
                    let target_dir = core.paths.config_dir.join("backups");
                    let _ = tokio::fs::create_dir_all(&target_dir).await;
                    let safe_name = std::path::Path::new(file_name)
                        .file_name()
                        .unwrap_or_default();
                    let dest = target_dir.join(safe_name);
                    match tokio::fs::write(&dest, &bytes).await {
                        Ok(()) => RpcReply::ok_json(&serde_json::json!({
                            "path": dest.to_string_lossy(),
                            "bytes": bytes.len()
                        })),
                        Err(e) => RpcReply::err(format!("save backup: {e}")),
                    }
                }
                Err(e) => RpcReply::err(e.to_string()),
            }
        }
        UiRequest::RestoreAdminBackup { file_name, confirm } => {
            RpcReply::from_res(client.admin_restore_backup(file_name, *confirm).await)
        }
        _ => return None,
    };
    Some(reply)
}
