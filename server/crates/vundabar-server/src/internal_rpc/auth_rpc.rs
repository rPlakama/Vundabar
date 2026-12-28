//! Internal RPC API-key hash lookup.
//!
//! Plaintext tokens never cross `internal.sock`; `vundabar-internal` sends only
//! SHA-256 digests. Admin accounts, keys carrying `admin`, and keys without
//! `allow_external = 1` are hard-denied here (and again in `vundabar-internal`).

use vundabar_bridge_proto::{InternalAuthCheckRequest, InternalAuthCheckResponse, hex_encode_32};
use vundabar_types::{AccountRole, ApiKeyScope, MediaSpace};

use crate::auth::acl::{AuthContext, accessible_library_ids};
use crate::auth::api_keys::resolve_api_key_by_hash;
use crate::state::AppState;

pub(crate) async fn handle_auth_check(
    state: &AppState,
    req: InternalAuthCheckRequest,
) -> Option<InternalAuthCheckResponse> {
    let hash_hex = hex_encode_32(&req.token_sha256);
    let resolved = match resolve_api_key_by_hash(&state.db, &hash_hex).await {
        Ok(Some(key)) => key,
        Ok(None) => return None,
        Err(err) => {
            tracing::error!(error = %err.message, "internal RPC auth lookup failed");
            return None;
        }
    };

    // Hard server-side defense-in-depth: always require allow_external.
    if !resolved.allow_external {
        return None;
    }
    if !state.config.internal_rpc_allow_admin {
        if resolved.account.role != AccountRole::Member {
            return None;
        }
        if resolved.scopes.contains(&ApiKeyScope::Admin) {
            return None;
        }
    }

    let key_id = resolved.key_id;
    let allow_external = resolved.allow_external;
    let account = resolved.account.clone();
    let scopes = resolved.scopes.clone();
    let ctx = AuthContext::from_api_key(resolved);

    let watch_library_ids = accessible_library_ids(&state.db, &ctx, MediaSpace::Watch)
        .await
        .unwrap_or_default();
    let read_library_ids = accessible_library_ids(&state.db, &ctx, MediaSpace::Read)
        .await
        .unwrap_or_default();

    Some(InternalAuthCheckResponse {
        key_id,
        account,
        allow_external,
        scopes,
        watch_library_ids,
        read_library_ids,
    })
}
