//! Placeholder Read artwork route (owned by the Read formats agent; see
//! docs/impl-contract.md). Serves `/api/v1/read/artwork/{id}/{kind}`.

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

/// Routes for this module.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
}
