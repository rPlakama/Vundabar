//! Placeholder Read scanner (owned by the Read formats agent; see docs/impl-contract.md).

use std::sync::Arc;

use crate::auth::acl::LibraryRow;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// Scan one Read library, updating `state.jobs` progress. Implemented by the
/// Read formats agent; see docs/impl-contract.md.
pub async fn run_scan(
    _state: &Arc<AppState>,
    _library: &LibraryRow,
    _scan_id: &str,
) -> AppResult<()> {
    Err(AppError::internal("read scanner not implemented yet"))
}
