//! Short-TTL bounded cache mapping `SHA-256(bearer_token)` to verified
//! non-admin caller metadata. Plaintext tokens are hashed and dropped immediately.

use std::collections::HashMap;
use std::mem::size_of;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    CONTROL_FRAME_TIMEOUT, ExternalError, InternalAuthCheckRequest, InternalAuthCheckResponse,
    InternalRpcRequest, InternalRpcResponse, VerifiedCaller, read_control_frame_timeout,
    write_control_frame_timeout,
};
use vundabar_types::ApiKeyScope;

/// Default byte budget for cached verified API-key identities (4 MiB).
pub const DEFAULT_MAX_CACHE_BYTES: usize = 4 * 1024 * 1024;

/// Cached verified identity (never holds plaintext tokens).
#[derive(Debug, Clone)]
pub struct CachedAuth {
    pub caller: VerifiedCaller,
    pub watch_library_ids: Vec<i64>,
    pub read_library_ids: Vec<i64>,
}

struct CacheEntry {
    auth: Arc<CachedAuth>,
    expires_at: Instant,
    last_used: Instant,
    estimated_bytes: usize,
}

struct CacheState {
    entries: HashMap<[u8; 32], CacheEntry>,
    used_bytes: usize,
}

/// Bounded TTL and byte-budget cache for external API key lookups.
pub struct AuthCache {
    ttl: Duration,
    max_entries: usize,
    max_bytes: usize,
    allow_admin: bool,
    state: Mutex<CacheState>,
}

impl AuthCache {
    #[must_use]
    pub fn new(ttl_secs: u64, max_entries: usize, allow_admin: bool) -> Self {
        Self {
            ttl: Duration::from_secs(ttl_secs),
            max_entries,
            max_bytes: DEFAULT_MAX_CACHE_BYTES,
            allow_admin,
            state: Mutex::new(CacheState {
                entries: HashMap::new(),
                used_bytes: 0,
            }),
        }
    }

    /// Override the cache byte budget (defaults to [`DEFAULT_MAX_CACHE_BYTES`]).
    #[must_use]
    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Hash a bearer token and resolve it via cache or `internal.sock`.
    /// The plaintext token is never stored or forwarded to `vundabar-server`.
    pub async fn verify(
        &self,
        internal_rpc_socket: &Path,
        token: &str,
    ) -> Result<Arc<CachedAuth>, ExternalError> {
        let digest = sha256_bytes(token);
        let now = Instant::now();

        if let Some(hit) = self.get_fresh(&digest, now) {
            return Ok(hit);
        }

        let resolved = fetch_auth_from_core(internal_rpc_socket, digest).await?;
        let Some(info) = resolved else {
            return Err(ExternalError::forbidden(
                "API key is invalid, revoked, or not permitted on the external bridge",
            ));
        };

        // Redundant hard policy check inside the airlock daemon.
        if !info.allow_external {
            return Err(ExternalError::forbidden(
                "API key is not opted in for external access",
            ));
        }
        if !self.allow_admin && info.scopes.contains(&ApiKeyScope::Admin) {
            return Err(ExternalError::forbidden(
                "admin-scoped API keys are forbidden on the external bridge",
            ));
        }
        if info.account.disabled {
            return Err(ExternalError::forbidden("account is disabled"));
        }

        let cached = Arc::new(CachedAuth {
            caller: VerifiedCaller {
                key_id: info.key_id,
                account_id: info.account.id,
                username: info.account.username,
                role: info.account.role,
                scopes: info.scopes,
            },
            watch_library_ids: info.watch_library_ids,
            read_library_ids: info.read_library_ids,
        });
        let cached_at = Instant::now();
        self.insert(digest, Arc::clone(&cached), cached_at + self.ttl, cached_at);
        Ok(cached)
    }

    fn get_fresh(&self, digest: &[u8; 32], now: Instant) -> Option<Arc<CachedAuth>> {
        let state = &mut *self.state.lock();
        if let Some(entry) = state.entries.get_mut(digest) {
            if entry.expires_at > now {
                entry.last_used = now;
                return Some(Arc::clone(&entry.auth));
            }
            if let Some(removed) = state.entries.remove(digest) {
                state.used_bytes = state.used_bytes.saturating_sub(removed.estimated_bytes);
            }
        }
        None
    }

    fn insert(&self, digest: [u8; 32], auth: Arc<CachedAuth>, expires_at: Instant, now: Instant) {
        let entry_bytes = estimate_cached_auth_bytes(&auth);
        if self.max_entries == 0 || self.max_bytes == 0 || entry_bytes > self.max_bytes {
            return;
        }
        let state = &mut *self.state.lock();
        if let Some(prev) = state.entries.remove(&digest) {
            state.used_bytes = state.used_bytes.saturating_sub(prev.estimated_bytes);
        }
        if state.entries.len() >= self.max_entries
            || state.used_bytes.saturating_add(entry_bytes) > self.max_bytes
        {
            let used_bytes = &mut state.used_bytes;
            state.entries.retain(|_, v| {
                if v.expires_at > now {
                    true
                } else {
                    *used_bytes = used_bytes.saturating_sub(v.estimated_bytes);
                    false
                }
            });
            while state.entries.len() >= self.max_entries
                || state.used_bytes.saturating_add(entry_bytes) > self.max_bytes
            {
                let Some(oldest_key) = state
                    .entries
                    .iter()
                    .min_by_key(|(_, v)| v.last_used)
                    .map(|(k, _)| *k)
                else {
                    break;
                };
                if let Some(removed) = state.entries.remove(&oldest_key) {
                    state.used_bytes = state.used_bytes.saturating_sub(removed.estimated_bytes);
                }
            }
        }
        state.used_bytes = state.used_bytes.saturating_add(entry_bytes);
        let _ = state.entries.insert(
            digest,
            CacheEntry {
                auth,
                expires_at,
                last_used: now,
                estimated_bytes: entry_bytes,
            },
        );
    }
}

fn estimate_cached_auth_bytes(auth: &CachedAuth) -> usize {
    const BASE_OVERHEAD: usize = 32 + size_of::<CacheEntry>() + size_of::<CachedAuth>() + 64;
    BASE_OVERHEAD
        .saturating_add(auth.caller.username.capacity())
        .saturating_add(
            auth.caller
                .scopes
                .capacity()
                .saturating_mul(size_of::<ApiKeyScope>()),
        )
        .saturating_add(
            auth.watch_library_ids
                .capacity()
                .saturating_mul(size_of::<i64>()),
        )
        .saturating_add(
            auth.read_library_ids
                .capacity()
                .saturating_mul(size_of::<i64>()),
        )
}

fn sha256_bytes(input: &str) -> [u8; 32] {
    let hash = Sha256::digest(input.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&hash);
    out
}

async fn fetch_auth_from_core(
    socket_path: &Path,
    token_sha256: [u8; 32],
) -> Result<Option<InternalAuthCheckResponse>, ExternalError> {
    let mut stream = UnixStream::connect(socket_path)
        .await
        .map_err(|_| ExternalError::service_unavailable("core server unavailable"))?;
    let req = InternalRpcRequest::AuthCheck(InternalAuthCheckRequest { token_sha256 });
    write_control_frame_timeout(&mut stream, &req, CONTROL_FRAME_TIMEOUT)
        .await
        .map_err(|_| ExternalError::service_unavailable("core RPC write failed"))?;
    let resp: InternalRpcResponse = read_control_frame_timeout(&mut stream, CONTROL_FRAME_TIMEOUT)
        .await
        .map_err(|_| ExternalError::service_unavailable("core RPC read failed"))?;
    match resp {
        InternalRpcResponse::AuthCheck(result) => Ok(result),
        InternalRpcResponse::Call(_) => Err(ExternalError::internal("unexpected RPC response")),
    }
}
