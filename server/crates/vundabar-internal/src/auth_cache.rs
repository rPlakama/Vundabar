//! Short-TTL bounded cache mapping `SHA-256(bearer_token)` to verified
//! non-admin caller metadata. Plaintext tokens are hashed and dropped immediately.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    ExternalError, InternalAuthCheckRequest, InternalAuthCheckResponse, InternalRpcRequest,
    InternalRpcResponse, VerifiedCaller, read_control_frame, write_control_frame,
};
use vundabar_types::{AccountRole, ApiKeyScope};

/// Cached verified identity (never holds plaintext tokens).
#[derive(Debug, Clone)]
pub struct CachedAuth {
    pub caller: VerifiedCaller,
    pub watch_library_ids: Vec<i64>,
    pub read_library_ids: Vec<i64>,
    expires_at: Instant,
    last_used: Instant,
}

/// Bounded TTL cache for external API key lookups.
pub struct AuthCache {
    ttl: Duration,
    max_entries: usize,
    allow_admin: bool,
    entries: Mutex<HashMap<[u8; 32], CachedAuth>>,
}

impl AuthCache {
    #[must_use]
    pub fn new(ttl_secs: u64, max_entries: usize, allow_admin: bool) -> Self {
        Self {
            ttl: Duration::from_secs(ttl_secs),
            max_entries,
            allow_admin,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Hash a bearer token and resolve it via cache or `internal.sock`.
    /// The plaintext token is never stored or forwarded to `vundabar-server`.
    pub async fn verify(
        &self,
        internal_rpc_socket: &Path,
        token: &str,
    ) -> Result<CachedAuth, ExternalError> {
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
        if !self.allow_admin {
            if info.account.role != AccountRole::Member {
                return Err(ExternalError::forbidden(
                    "admin accounts are forbidden on the external bridge",
                ));
            }
            if info.scopes.contains(&ApiKeyScope::Admin) {
                return Err(ExternalError::forbidden(
                    "admin-scoped API keys are forbidden on the external bridge",
                ));
            }
        }
        if info.account.disabled {
            return Err(ExternalError::forbidden("account is disabled"));
        }

        let cached = CachedAuth {
            caller: VerifiedCaller {
                key_id: info.key_id,
                account_id: info.account.id,
                username: info.account.username,
                role: info.account.role,
                scopes: info.scopes,
            },
            watch_library_ids: info.watch_library_ids,
            read_library_ids: info.read_library_ids,
            expires_at: Instant::now() + self.ttl,
            last_used: Instant::now(),
        };
        self.insert(digest, cached.clone());
        Ok(cached)
    }

    fn get_fresh(&self, digest: &[u8; 32], now: Instant) -> Option<CachedAuth> {
        let mut map = self.entries.lock();
        if let Some(entry) = map.get_mut(digest) {
            if entry.expires_at > now {
                entry.last_used = now;
                return Some(entry.clone());
            }
            let _ = map.remove(digest);
        }
        None
    }

    fn insert(&self, digest: [u8; 32], entry: CachedAuth) {
        let mut map = self.entries.lock();
        if map.len() >= self.max_entries && !map.contains_key(&digest) {
            let now = Instant::now();
            map.retain(|_, v| v.expires_at > now);
            if map.len() >= self.max_entries
                && let Some(oldest_key) =
                    map.iter().min_by_key(|(_, v)| v.last_used).map(|(k, _)| *k)
            {
                let _ = map.remove(&oldest_key);
            }
        }
        let _ = map.insert(digest, entry);
    }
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
    write_control_frame(&mut stream, &req)
        .await
        .map_err(|_| ExternalError::service_unavailable("core RPC write failed"))?;
    let resp: InternalRpcResponse = read_control_frame(&mut stream)
        .await
        .map_err(|_| ExternalError::service_unavailable("core RPC read failed"))?;
    match resp {
        InternalRpcResponse::AuthCheck(result) => Ok(result),
        InternalRpcResponse::Call(_) => Err(ExternalError::internal("unexpected RPC response")),
    }
}
