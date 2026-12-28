//! Admin Dashboard HTTP endpoints (all 6 tabs + metadata review/locks + backups).

use vundabar_types::{
    AccessMatrixDto, ActivityPageDto, AdminApiKeyDto, AdminOverview, AdminSessionsResponse,
    AdminUserDto, BackupExportResponse, BackupInfoDto, BackupRestoreRequest, BackupRestoreResponse,
    CreateUserRequest, LibraryDto, LibraryUpsertRequest, MetadataLocksResponse,
    MetadataLocksUpdate, MetadataMatchAccepted, MetadataMatchRequest, MetadataQueueResponse,
    OkResponse, PathValidationRequest, PathValidationResponse, ScanAccepted, ScanProgressDto,
    ScheduledTaskDto, ServerSettingsDto, ServerSettingsUpdate, TaskRunDto, TaskTriggerResponse,
    UpdateTaskRequest, UpdateUserRequest,
};

use crate::client::{ApiClientError, VundabarClient, encode_query_component};

impl VundabarClient {
    // -----------------------------------------------------------------------
    // Overview & Libraries / Scans
    // -----------------------------------------------------------------------

    /// `GET /api/v1/admin/overview`
    pub async fn admin_overview(&self) -> Result<AdminOverview, ApiClientError> {
        self.get_json("/api/v1/admin/overview", true).await
    }

    /// `GET /api/v1/admin/libraries`
    pub async fn admin_libraries(&self) -> Result<Vec<LibraryDto>, ApiClientError> {
        self.get_json("/api/v1/admin/libraries", true).await
    }

    /// `POST /api/v1/admin/libraries`
    pub async fn admin_create_library(
        &self,
        req: &LibraryUpsertRequest,
    ) -> Result<LibraryDto, ApiClientError> {
        self.post_json("/api/v1/admin/libraries", req).await
    }

    /// `POST /api/v1/admin/libraries/validate`
    pub async fn admin_validate_library(
        &self,
        req: &PathValidationRequest,
    ) -> Result<PathValidationResponse, ApiClientError> {
        self.post_json("/api/v1/admin/libraries/validate", req)
            .await
    }

    /// `PATCH /api/v1/admin/libraries/{id}`
    pub async fn admin_update_library(
        &self,
        library_id: i64,
        req: &LibraryUpsertRequest,
    ) -> Result<LibraryDto, ApiClientError> {
        self.patch_json(&format!("/api/v1/admin/libraries/{library_id}"), req)
            .await
    }

    /// `DELETE /api/v1/admin/libraries/{id}`
    pub async fn admin_delete_library(
        &self,
        library_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/admin/libraries/{library_id}"))
            .await
    }

    /// `PATCH /api/v1/admin/libraries/{id}/options`
    pub async fn admin_patch_library_options(
        &self,
        library_id: i64,
        options: &serde_json::Value,
    ) -> Result<LibraryDto, ApiClientError> {
        self.patch_json(
            &format!("/api/v1/admin/libraries/{library_id}/options"),
            options,
        )
        .await
    }

    /// `POST /api/v1/admin/libraries/{id}/scan`
    pub async fn admin_trigger_scan(
        &self,
        library_id: i64,
    ) -> Result<ScanAccepted, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/libraries/{library_id}/scan"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/v1/admin/scan`
    pub async fn admin_scan_all(&self) -> Result<ScanAccepted, ApiClientError> {
        self.post_json("/api/v1/admin/scan", &serde_json::json!({}))
            .await
    }

    /// `POST /api/v1/admin/scan/cancel`
    pub async fn admin_cancel_scan(
        &self,
        library_id: Option<i64>,
    ) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            "/api/v1/admin/scan/cancel",
            &serde_json::json!({ "library_id": library_id }),
        )
        .await
    }

    /// `GET /api/v1/admin/scans`
    pub async fn admin_list_scans(&self) -> Result<Vec<ScanProgressDto>, ApiClientError> {
        self.get_json("/api/v1/admin/scans", true).await
    }

    // -----------------------------------------------------------------------
    // Metadata Queue, Review & Locks
    // -----------------------------------------------------------------------

    /// `GET /api/v1/admin/metadata/queue`
    pub async fn admin_metadata_queue(&self) -> Result<MetadataQueueResponse, ApiClientError> {
        self.get_json("/api/v1/admin/metadata/queue", true).await
    }

    /// `POST /api/v1/admin/metadata/queue/{id}/approve`
    pub async fn admin_metadata_approve(&self, id: i64) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/metadata/queue/{id}/approve"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/v1/admin/metadata/queue/{id}/reject`
    pub async fn admin_metadata_reject(&self, id: i64) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/metadata/queue/{id}/reject"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `GET /api/v1/admin/metadata/review`
    pub async fn admin_metadata_review(&self) -> Result<serde_json::Value, ApiClientError> {
        self.get_json("/api/v1/admin/metadata/review", true).await
    }

    /// `POST /api/v1/admin/metadata/review/{work_id}/dismiss`
    pub async fn admin_metadata_review_dismiss(
        &self,
        work_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/metadata/review/{work_id}/dismiss"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `GET /api/v1/admin/metadata/locks`
    pub async fn admin_metadata_locks(&self) -> Result<MetadataLocksResponse, ApiClientError> {
        self.get_json("/api/v1/admin/metadata/locks", true).await
    }

    /// `PATCH /api/v1/admin/metadata/locks`
    pub async fn admin_metadata_locks_update(
        &self,
        req: &MetadataLocksUpdate,
    ) -> Result<MetadataLocksResponse, ApiClientError> {
        self.patch_json("/api/v1/admin/metadata/locks", req).await
    }

    /// `POST /api/v1/admin/metadata/match`
    pub async fn admin_metadata_match(
        &self,
        req: &MetadataMatchRequest,
    ) -> Result<MetadataMatchAccepted, ApiClientError> {
        self.post_json("/api/v1/admin/metadata/match", req).await
    }

    // -----------------------------------------------------------------------
    // Users, ACL Matrix, Sessions & API Keys
    // -----------------------------------------------------------------------

    /// `GET /api/v1/admin/users`
    pub async fn admin_users(&self) -> Result<Vec<AdminUserDto>, ApiClientError> {
        self.get_json("/api/v1/admin/users", true).await
    }

    /// `POST /api/v1/admin/users`
    pub async fn admin_create_user(
        &self,
        req: &CreateUserRequest,
    ) -> Result<AdminUserDto, ApiClientError> {
        self.post_json("/api/v1/admin/users", req).await
    }

    /// `PATCH /api/v1/admin/users/{id}`
    pub async fn admin_update_user(
        &self,
        user_id: i64,
        req: &UpdateUserRequest,
    ) -> Result<AdminUserDto, ApiClientError> {
        self.patch_json(&format!("/api/v1/admin/users/{user_id}"), req)
            .await
    }

    /// `DELETE /api/v1/admin/users/{id}`
    pub async fn admin_delete_user(&self, user_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/admin/users/{user_id}"))
            .await
    }

    /// `GET /api/v1/admin/access-matrix`
    pub async fn admin_access_matrix(&self) -> Result<AccessMatrixDto, ApiClientError> {
        self.get_json("/api/v1/admin/access-matrix", true).await
    }

    /// `GET /api/v1/admin/sessions`
    pub async fn admin_sessions(&self) -> Result<AdminSessionsResponse, ApiClientError> {
        self.get_json("/api/v1/admin/sessions", true).await
    }

    /// `DELETE /api/v1/admin/sessions/{id}`
    pub async fn admin_revoke_session(
        &self,
        session_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/admin/sessions/{session_id}"))
            .await
    }

    /// `GET /api/v1/admin/api-keys`
    pub async fn admin_api_keys(&self) -> Result<Vec<AdminApiKeyDto>, ApiClientError> {
        self.get_json("/api/v1/admin/api-keys", true).await
    }

    /// `DELETE /api/v1/admin/api-keys/{id}`
    pub async fn admin_revoke_api_key(&self, key_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/admin/api-keys/{key_id}"))
            .await
    }

    /// `DELETE /api/v1/admin/api-keys/external` (emergency kill-switch).
    pub async fn admin_revoke_all_external_keys(
        &self,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.delete_json("/api/v1/admin/api-keys/external").await
    }

    // -----------------------------------------------------------------------
    // Scheduled Tasks & History
    // -----------------------------------------------------------------------

    /// `GET /api/v1/admin/tasks`
    pub async fn admin_tasks(&self) -> Result<Vec<ScheduledTaskDto>, ApiClientError> {
        self.get_json("/api/v1/admin/tasks", true).await
    }

    /// `PATCH /api/v1/admin/tasks/{id}`
    pub async fn admin_update_task(
        &self,
        task_id: i64,
        req: &UpdateTaskRequest,
    ) -> Result<ScheduledTaskDto, ApiClientError> {
        self.patch_json(&format!("/api/v1/admin/tasks/{task_id}"), req)
            .await
    }

    /// `POST /api/v1/admin/tasks/{id}/run`
    pub async fn admin_run_task(
        &self,
        task_id: i64,
    ) -> Result<TaskTriggerResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/tasks/{task_id}/run"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/v1/admin/tasks/{id}/cancel`
    pub async fn admin_cancel_task(&self, task_id: i64) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/tasks/{task_id}/cancel"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `GET /api/v1/admin/tasks/runs`
    pub async fn admin_task_runs(&self) -> Result<Vec<TaskRunDto>, ApiClientError> {
        self.get_json("/api/v1/admin/tasks/runs?limit=50", true)
            .await
    }

    // -----------------------------------------------------------------------
    // Activity Log
    // -----------------------------------------------------------------------

    /// `GET /api/v1/admin/activity`
    pub async fn admin_activity(
        &self,
        kind: Option<&str>,
        level: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<ActivityPageDto, ApiClientError> {
        let mut params = vec!["limit=50".to_owned()];
        if let Some(k) = kind.filter(|v| !v.is_empty()) {
            params.push(format!("kind={}", encode_query_component(k)));
        }
        if let Some(l) = level.filter(|v| !v.is_empty()) {
            params.push(format!("level={}", encode_query_component(l)));
        }
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            params.push(format!("cursor={}", encode_query_component(c)));
        }
        self.get_json(
            &format!("/api/v1/admin/activity?{}", params.join("&")),
            true,
        )
        .await
    }

    /// `POST /api/v1/admin/activity/prune`
    pub async fn admin_prune_activity(
        &self,
        keep_days: i64,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(
            "/api/v1/admin/activity/prune",
            &serde_json::json!({ "keep_days": keep_days }),
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Settings & Backups
    // -----------------------------------------------------------------------

    /// `GET /api/v1/admin/settings`
    pub async fn admin_get_settings(&self) -> Result<ServerSettingsDto, ApiClientError> {
        self.get_json("/api/v1/admin/settings", true).await
    }

    /// `PUT /api/v1/admin/settings`
    pub async fn admin_put_settings(
        &self,
        req: &ServerSettingsUpdate,
    ) -> Result<ServerSettingsDto, ApiClientError> {
        self.put_json("/api/v1/admin/settings", req).await
    }

    /// `GET /api/v1/admin/backup`
    pub async fn admin_list_backups(&self) -> Result<Vec<BackupInfoDto>, ApiClientError> {
        self.get_json("/api/v1/admin/backup", true).await
    }

    /// `POST /api/v1/admin/backup/export`
    pub async fn admin_export_backup(&self) -> Result<BackupExportResponse, ApiClientError> {
        self.post_json("/api/v1/admin/backup/export", &serde_json::json!({}))
            .await
    }

    /// `GET /api/v1/admin/backup/download/{file_name}`
    pub async fn admin_download_backup(
        &self,
        file_name: &str,
    ) -> Result<(Vec<u8>, Option<String>), ApiClientError> {
        let name = encode_query_component(file_name);
        self.get_bytes(&format!("/api/v1/admin/backup/download/{name}"))
            .await
    }

    /// `POST /api/v1/admin/backup/restore`
    pub async fn admin_restore_backup(
        &self,
        file_name: &str,
        confirm: bool,
    ) -> Result<BackupRestoreResponse, ApiClientError> {
        self.post_json(
            "/api/v1/admin/backup/restore",
            &BackupRestoreRequest {
                file_name: file_name.to_owned(),
                confirm,
            },
        )
        .await
    }
}
