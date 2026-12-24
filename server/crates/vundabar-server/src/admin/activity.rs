//! Activity log admin API: `GET /api/v1/admin/activity` (keyset-paginated,
//! filterable by `kind`/`level`, LEFT JOIN accounts for the username) and
//! `POST /api/v1/admin/activity/prune` (retention pruning of `activity_log` and
//! `translation_audit`).

use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use vundabar_types::PageInfo;
use vundabar_types::admin::{ActivityEntryDto, ActivityPageDto};

use crate::activity::{entry_from_row, log_admin};
use crate::auth::extractors::AdminUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiQuery;
use crate::state::AppState;

use super::OptionalApiJson;

/// Default page size for the activity feed.
const DEFAULT_LIMIT: i64 = 20;
/// Maximum page size for the activity feed.
const MAX_LIMIT: i64 = 100;
/// Upper bound for retention (10 years) — mirrors settings validation.
const MAX_RETENTION_DAYS: i64 = 3650;
const DAY_MS: i64 = 86_400_000;

/// Query parameters for `GET /api/v1/admin/activity`.
#[derive(Debug, Default, Deserialize)]
pub struct ActivityQuery {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    /// Keyset cursor: the numeric `id` of the last entry of the previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Body for `POST /api/v1/admin/activity/prune` (all fields optional).
#[derive(Debug, Default, Deserialize)]
pub struct ActivityPruneRequest {
    #[serde(default)]
    pub retention_days: Option<i64>,
}

/// Typed prune result (`ok` keeps it compatible with `OkResponse` clients).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityPruneResponse {
    pub ok: bool,
    /// Number of `activity_log` rows removed.
    pub pruned: u64,
    /// Number of `translation_audit` rows removed.
    pub translation_audit_pruned: u64,
    /// Effective activity retention in days.
    pub retention_days: i64,
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

/// Escape SQL `LIKE` wildcards (`\`, `%`, `_`) so the kind prefix match treats
/// the filter as a literal prefix. Used with `ESCAPE '\'`.
fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// `kind` filter: substring match on the dotted kind, so the Admin UI's
/// category select works directly (`admin` → every `admin.*` entry, `backup` →
/// `admin.backup_*`, `library` → `admin.library_*`, `task` → `task.*` +
/// `admin.task_*`, `scan` → `scan.*` + `admin.scan_*`, `auth` → `auth.*`), and
/// a full dotted kind (`admin.user_created`) matches exactly (and only) itself.
fn kind_like_pattern(kind: Option<&str>) -> Option<String> {
    kind.map(|kind| format!("%{}%", escape_like(kind)))
}

/// GET /api/v1/admin/activity
pub async fn list_activity(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
    ApiQuery(q): ApiQuery<ActivityQuery>,
) -> AppResult<Json<ActivityPageDto>> {
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let kind = non_empty(q.kind.as_deref());
    let kind_like = kind_like_pattern(kind);
    let level = non_empty(q.level.as_deref());
    let cursor: Option<i64> = match non_empty(q.cursor.as_deref()) {
        Some(raw) => Some(raw.parse::<i64>().map_err(|_| {
            AppError::bad_request("cursor must be a numeric activity id")
                .with_details(json!({ "field": "cursor" }))
        })?),
        None => None,
    };

    let rows = sqlx::query(
        "SELECT a.id, a.kind, a.level, a.message, a.account_id, acc.username, a.library_id, a.created_at
         FROM activity_log a
         LEFT JOIN accounts acc ON acc.id = a.account_id
         WHERE (?1 IS NULL OR a.kind LIKE ?1 ESCAPE '\\')
           AND (?2 IS NULL OR a.level = ?2)
           AND (?3 IS NULL OR a.id < ?3)
         ORDER BY a.id DESC
         LIMIT ?4",
    )
    .bind(kind_like.as_deref())
    .bind(level)
    .bind(cursor)
    .bind(limit.saturating_add(1))
    .fetch_all(state.db.library())
    .await?;
    let mut entries: Vec<ActivityEntryDto> = rows
        .iter()
        .map(entry_from_row)
        .collect::<AppResult<Vec<_>>>()?;
    let limit_usize = usize::try_from(limit).unwrap_or(0);
    let has_more = entries.len() > limit_usize;
    if has_more {
        entries.truncate(limit_usize);
    }
    let next_cursor = if has_more {
        entries.last().map(|entry| entry.id.to_string())
    } else {
        None
    };
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM activity_log
         WHERE (?1 IS NULL OR kind LIKE ?1 ESCAPE '\\')
           AND (?2 IS NULL OR level = ?2)",
    )
    .bind(kind_like.as_deref())
    .bind(level)
    .fetch_one(state.db.library())
    .await?;

    Ok(Json(ActivityPageDto {
        entries,
        page: PageInfo {
            limit: u32::try_from(limit).unwrap_or(20),
            next_cursor: next_cursor.clone(),
            total: Some(total),
        },
        next_cursor,
    }))
}

/// POST /api/v1/admin/activity/prune
pub async fn prune_activity(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    OptionalApiJson(req): OptionalApiJson<ActivityPruneRequest>,
) -> AppResult<Json<ActivityPruneResponse>> {
    auth.require_csrf(&headers)?;
    let settings = crate::settings::load_settings(&state.db, &state.config).await?;
    let audit_retention = settings
        .translation
        .audit_retention_days
        .clamp(1, MAX_RETENTION_DAYS);
    let retention_days = req.retention_days.unwrap_or(audit_retention);
    if !(1..=MAX_RETENTION_DAYS).contains(&retention_days) {
        return Err(AppError::validation(format!(
            "retention_days must be between 1 and {MAX_RETENTION_DAYS}"
        ))
        .with_details(json!({ "field": "retention_days" })));
    }
    let now = now_ms();
    let activity_cutoff = now.saturating_sub(retention_days.saturating_mul(DAY_MS));
    let audit_cutoff = now.saturating_sub(audit_retention.saturating_mul(DAY_MS));

    let pruned = sqlx::query("DELETE FROM activity_log WHERE created_at < ?1")
        .bind(activity_cutoff)
        .execute(state.db.library())
        .await?
        .rows_affected();
    let audit_pruned = sqlx::query("DELETE FROM translation_audit WHERE created_at < ?1")
        .bind(audit_cutoff)
        .execute(state.db.library())
        .await?
        .rows_affected();
    if pruned > 0 || audit_pruned > 0 {
        state.db.bump_write_epoch();
    }
    log_admin(
        &state.db,
        "admin.activity_pruned",
        &format!(
            "pruned {pruned} activity entry(ies) older than {retention_days} day(s) and {audit_pruned} translation audit row(s) older than {audit_retention} day(s)"
        ),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(ActivityPruneResponse {
        ok: true,
        pruned,
        translation_audit_pruned: audit_pruned,
        retention_days,
    }))
}

/// Admin activity routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/admin/activity", get(list_activity))
        .route("/api/v1/admin/activity/prune", post(prune_activity))
}
