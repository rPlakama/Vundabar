//! Async RPC loaders for all 6 Admin Dashboard tabs.

use gpui::Context;
use vundabar_types::{
    AccessMatrixDto, ActivityPageDto, AdminApiKeyDto, AdminOverview, AdminSessionsResponse,
    AdminUserDto, BackupInfoDto, BackupRestoreResponse, LibraryDto, MetadataLocksResponse,
    MetadataQueueResponse, PathValidationRequest, PathValidationResponse, ScanProgressDto,
    ScheduledTaskDto, ServerSettingsDto, TaskRunDto,
};

use crate::protocol::UiRequest;
use crate::ui::route::AdminTab;
use crate::ui::shell::ShellView;

impl ShellView {
    pub(crate) fn load_admin_tab(&mut self, tab: AdminTab, cx: &mut Context<Self>) {
        self.nav.data.loading = true;
        self.nav.data.error = None;
        let bridge = self.bridge.clone();
        let act_kind = self.nav.data.admin_activity_kind.clone();
        let act_level = self.nav.data.admin_activity_level.clone();
        cx.spawn(async move |this, cx| match tab {
            AdminTab::Overview => {
                let ov = bridge
                    .call::<AdminOverview>(UiRequest::GetAdminOverview)
                    .await;
                let sess = bridge
                    .call::<AdminSessionsResponse>(UiRequest::GetAdminSessions)
                    .await
                    .ok();
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    if let Some(s) = sess {
                        v.nav.data.admin_sessions = s.sessions;
                    }
                    match ov {
                        Ok(o) => v.nav.data.admin_overview = Some(o),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Libraries => {
                let libs = bridge
                    .call::<Vec<LibraryDto>>(UiRequest::GetAdminLibraries)
                    .await;
                let scans = bridge
                    .call::<Vec<ScanProgressDto>>(UiRequest::GetAdminScans)
                    .await
                    .ok();
                let queue = bridge
                    .call::<MetadataQueueResponse>(UiRequest::GetAdminMetadataQueue)
                    .await
                    .ok();
                let review = bridge
                    .call::<serde_json::Value>(UiRequest::GetAdminMetadataReview)
                    .await
                    .ok();
                let locks = bridge
                    .call::<MetadataLocksResponse>(UiRequest::GetAdminMetadataLocks)
                    .await
                    .ok();
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    if let Some(s) = scans {
                        v.nav.data.admin_scans = s;
                    }
                    if let Some(q) = queue {
                        v.nav.data.admin_metadata_queue = Some(q);
                    }
                    if let Some(r) = review {
                        v.nav.data.admin_metadata_review = Some(r);
                    }
                    if let Some(l) = locks {
                        v.nav.data.admin_metadata_locks = Some(l);
                    }
                    match libs {
                        Ok(l) => v.nav.data.admin_libraries = l,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Users => {
                let users = bridge
                    .call::<Vec<AdminUserDto>>(UiRequest::GetAdminUsers)
                    .await;
                let matrix = bridge
                    .call::<AccessMatrixDto>(UiRequest::GetAdminAccessMatrix)
                    .await
                    .ok();
                let sess = bridge
                    .call::<AdminSessionsResponse>(UiRequest::GetAdminSessions)
                    .await
                    .ok();
                let keys = bridge
                    .call::<Vec<AdminApiKeyDto>>(UiRequest::GetAdminApiKeys)
                    .await
                    .ok();
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    if let Some(m) = matrix {
                        v.nav.data.admin_access_matrix = Some(m);
                    }
                    if let Some(s) = sess {
                        v.nav.data.admin_sessions = s.sessions;
                    }
                    if let Some(k) = keys {
                        v.nav.data.admin_api_keys = k;
                    }
                    match users {
                        Ok(u) => v.nav.data.admin_users = u,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Tasks => {
                let tasks = bridge
                    .call::<Vec<ScheduledTaskDto>>(UiRequest::GetAdminTasks)
                    .await;
                let runs = bridge
                    .call::<Vec<TaskRunDto>>(UiRequest::GetAdminTaskRuns)
                    .await
                    .ok();
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    if let Some(r) = runs {
                        v.nav.data.admin_task_runs = r;
                    }
                    match tasks {
                        Ok(t) => v.nav.data.admin_tasks = t,
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Activity => {
                let res = bridge
                    .call::<ActivityPageDto>(UiRequest::GetAdminActivity {
                        kind: act_kind,
                        level: act_level,
                        cursor: None,
                    })
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    match res {
                        Ok(p) => v.nav.data.admin_activity = Some(p),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
            AdminTab::Settings => {
                let settings = bridge
                    .call::<ServerSettingsDto>(UiRequest::GetAdminSettings)
                    .await;
                let backups = bridge
                    .call::<Vec<BackupInfoDto>>(UiRequest::ListAdminBackups)
                    .await
                    .ok();
                let _ = this.update(cx, |v, cx| {
                    v.nav.data.loading = false;
                    if let Some(b) = backups {
                        v.nav.data.admin_backups = b;
                    }
                    match settings {
                        Ok(s) => v.nav.data.admin_settings = Some(s),
                        Err(e) => v.nav.data.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn validate_admin_library_path(
        &mut self,
        req: PathValidationRequest,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<PathValidationResponse>(UiRequest::ValidateAdminLibrary { req })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.nav.data.admin_validation_msg = Some(match res {
                    Ok(r) => format!(
                        "{}: {} (readable={}, files={})",
                        if r.valid { "VALID" } else { "INVALID" },
                        r.message,
                        r.readable,
                        r.detected_files.unwrap_or(0)
                    ),
                    Err(e) => format!("Validation error: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn restore_backup_rpc(
        &mut self,
        file_name: String,
        confirm: bool,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let res = bridge
                .call::<BackupRestoreResponse>(UiRequest::RestoreAdminBackup { file_name, confirm })
                .await;
            let _ = this.update(cx, |v, cx| {
                match res {
                    Ok(r) => {
                        v.bridge.set_toast(r.message.clone());
                        v.nav.data.admin_restore_preview = Some(r);
                    }
                    Err(e) => v.bridge.set_toast(format!("Restore failed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
