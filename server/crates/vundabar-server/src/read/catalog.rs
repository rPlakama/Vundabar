//! Placeholder module (owned by the Read agents; see docs/impl-contract.md).

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

/// Routes for this module.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
}
