//! Admin & operations: libraries CRUD + path validation + scans, users/roles/
//! ACL matrix/sessions, scheduled tasks + run history, activity log,
//! backup/restore, overview and settings/branding.

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

/// Admin routes (mounted under `/api/v1`; every handler requires the admin
/// role + `admin` scope via the `AdminUser` extractor).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
}
