//! Placeholder Watch scanner (owned by the Watch agent; see docs/impl-contract.md).

use std::sync::Arc;

use crate::auth::acl::LibraryRow;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// Scan one Watch library, updating `state.jobs` progress and returning the
/// created/updated/skipped counts in the final snapshot. Implemented by the
/// Watch agent; see docs/impl-contract.md.
pub async fn run_scan(
    _state: &Arc<AppState>,
    _library: &LibraryRow,
    _scan_id: &str,
) -> AppResult<()> {
    Err(AppError::internal("watch scanner not implemented yet"))
}
