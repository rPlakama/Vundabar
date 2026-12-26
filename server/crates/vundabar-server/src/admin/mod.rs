//! Admin & operations: libraries CRUD + path validation + scans, users/roles/
//! ACL matrix/sessions, scheduled tasks + run history, activity log,
//! backup/restore, overview and settings/branding.
//!
//! Every handler requires the admin role + `admin` scope via the `AdminUser`
//! extractor. Mutations also call `auth.require_csrf(&headers)` (Bearer keys are
//! exempt), and every mutation writes an activity entry via
//! `activity::log_admin` that never includes secrets.
//!
//! The metadata review queue (`/api/v1/admin/metadata/*`) is owned by the Read
//! catalog agent (`read/metadata_api.rs`) and is intentionally NOT registered
//! here.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use serde::de::DeserializeOwned;

use crate::error::AppError;
use crate::state::AppState;

pub mod activity;
pub mod backup;
pub mod backup_restore;
pub mod libraries;
pub mod overview;
pub mod schedule;
pub mod settings;
pub mod task_worker;
pub mod tasks;
pub mod users;

/// JSON body extractor that also accepts an empty body (defaulted via
/// [`Default`]). Used for admin endpoints whose payload consists only of
/// optional fields or of no fields at all, so a bodyless `POST
/// /api/v1/admin/scan` (or `PATCH` with no body) works while typed JSON bodies
/// still get the standard error envelope.
pub struct OptionalApiJson<T>(pub T);

impl<S, T> FromRequest<S> for OptionalApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Default,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(|_| AppError::bad_request("invalid request body"))?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self(T::default()));
        }
        serde_json::from_slice::<T>(&bytes)
            .map(Self)
            .map_err(|err| AppError::validation(format!("invalid request body: {err}")))
    }
}

/// Admin routes (mounted under `/api/v1`; every handler requires the admin
/// role + `admin` scope via the `AdminUser` extractor).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(overview::router())
        .merge(libraries::router())
        .merge(users::router())
        .merge(tasks::router())
        .merge(activity::router())
        .merge(backup::router())
        .merge(settings::router())
}
