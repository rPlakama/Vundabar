//! Airlock policy enforcement: write gate, scope check, per-account token
//! buckets, concurrent stream limits, and request normalization.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use vundabar_bridge_proto::{
    ExternalError, ExternalRequest, KeyedRateLimiter, VerifiedCaller, validate_request,
};
use vundabar_types::{AccountRole, ApiKeyScope, MAX_SEARCH_LIMIT};

use crate::config::InternalConfig;

const MAX_BUCKET_ACCOUNTS: usize = 2048;

/// Active concurrency guard releasing both per-account and global stream slots on drop.
pub struct StreamPermit {
    _account: OwnedSemaphorePermit,
    _global: OwnedSemaphorePermit,
}

/// Stateful policy engine held by `vundabar-internal`.
pub struct PolicyEngine {
    allow_writes: bool,
    allow_subprocesses: bool,
    allow_admin: bool,
    max_streams_per_account: usize,
    global_streams: Arc<Semaphore>,
    account_streams: Mutex<HashMap<i64, Arc<Semaphore>>>,
    json_limiter: KeyedRateLimiter<i64>,
    media_limiter: KeyedRateLimiter<i64>,
}

impl PolicyEngine {
    #[must_use]
    pub fn new(config: &InternalConfig) -> Self {
        Self {
            allow_writes: config.allow_writes,
            allow_subprocesses: config.allow_subprocesses,
            allow_admin: config.allow_admin,
            max_streams_per_account: config.max_streams_per_account,
            global_streams: Arc::new(Semaphore::new(config.max_streams_global)),
            account_streams: Mutex::new(HashMap::new()),
            json_limiter: KeyedRateLimiter::new(
                config.json_rpm,
                config.rate_burst,
                MAX_BUCKET_ACCOUNTS,
            ),
            media_limiter: KeyedRateLimiter::new(
                config.media_rpm,
                config.rate_burst,
                MAX_BUCKET_ACCOUNTS,
            ),
        }
    }

    /// Enforce structural validity, write gate, required scope, and rate limit,
    /// then normalize the request before forwarding to `vundabar-server`.
    pub fn check_and_normalize(
        &self,
        caller: &VerifiedCaller,
        req: &mut ExternalRequest,
    ) -> Result<(), ExternalError> {
        validate_request(req)?;

        if req.is_admin() {
            if !self.allow_admin {
                return Err(ExternalError::forbidden(
                    "admin routes are disabled on this external bridge",
                ));
            }
            if caller.role != AccountRole::Admin || !caller.scopes.contains(&ApiKeyScope::Admin) {
                return Err(ExternalError::forbidden("admin role and scope required"));
            }
        }

        if req.is_write() {
            if !self.allow_writes {
                return Err(ExternalError::forbidden(
                    "writes are disabled on this external bridge",
                ));
            }
            if !caller.scopes.contains(&ApiKeyScope::WriteProgress) {
                return Err(ExternalError::forbidden(
                    "API key lacks 'write:progress' scope",
                ));
            }
        }

        if matches!(
            req,
            ExternalRequest::WatchHlsFile { .. }
                | ExternalRequest::WatchSessionHeartbeat { .. }
                | ExternalRequest::WatchSessionDelete { .. }
        ) && !self.allow_subprocesses
        {
            return Err(ExternalError::service_unavailable(
                "transcoding is disabled on this external bridge",
            ));
        }

        if let Some(required) = req.required_scope()
            && !caller.scopes.contains(&required)
        {
            return Err(ExternalError::forbidden(format!(
                "missing required scope '{}'",
                required.as_str()
            )));
        }

        // Per-account rate limiting (shared `KeyedRateLimiter`).
        let allowed = if req.is_media() {
            self.media_limiter.allow(caller.account_id)
        } else {
            self.json_limiter.allow(caller.account_id)
        };
        if !allowed {
            return Err(ExternalError::rate_limited("rate limit exceeded"));
        }

        // Request normalization (defense-in-depth).
        match req {
            ExternalRequest::Search { limit, .. } => {
                let clamped = limit.unwrap_or(20).clamp(1, MAX_SEARCH_LIMIT);
                *limit = Some(clamped);
            }
            ExternalRequest::WatchPlaybackInfo { req: playback, .. }
                if !self.allow_subprocesses =>
            {
                playback.force_transcode = Some(false);
                playback.force_software_transcode = Some(false);
            }
            _ => {}
        }

        Ok(())
    }

    /// Acquire a bounded stream permit for media endpoints.
    pub fn acquire_stream_permit(&self, account_id: i64) -> Result<StreamPermit, ExternalError> {
        let global = Arc::clone(&self.global_streams)
            .try_acquire_owned()
            .map_err(|_| ExternalError::rate_limited("global concurrent stream limit reached"))?;
        let account_sem = {
            let mut map = self.account_streams.lock();
            if map.len() >= MAX_BUCKET_ACCOUNTS && !map.contains_key(&account_id) {
                map.retain(|_, sem| sem.available_permits() < self.max_streams_per_account);
            }
            Arc::clone(
                map.entry(account_id)
                    .or_insert_with(|| Arc::new(Semaphore::new(self.max_streams_per_account))),
            )
        };
        let account = account_sem
            .try_acquire_owned()
            .map_err(|_| ExternalError::rate_limited("account concurrent stream limit reached"))?;
        Ok(StreamPermit {
            _account: account,
            _global: global,
        })
    }
}
