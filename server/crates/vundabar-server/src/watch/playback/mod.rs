//! Watch playback pipeline: planner, direct HTTP Range streaming, fMP4 HLS
//! session manager, subtitle/font extraction and trickplay integration.
//!
//! The lead created this placeholder with the stable `TranscodeManager`
//! constructor signature consumed by `AppState`; the Watch agent extends it.

use std::sync::Arc;

use axum::Router;

use crate::config::Config;
use crate::db::Db;
use crate::events::EventBus;
use crate::jobs::JobRegistry;
use crate::state::AppState;

/// Manages bounded concurrent HLS transcode/remux sessions and their temp
/// segment directories (strictly under `transcode_dir`, never in a library).
pub struct TranscodeManager {
    #[allow(dead_code, reason = "extended by the Watch playback agent")]
    config: Arc<Config>,
    #[allow(dead_code, reason = "extended by the Watch playback agent")]
    db: Arc<Db>,
    #[allow(dead_code, reason = "extended by the Watch playback agent")]
    events: Arc<EventBus>,
    #[allow(dead_code, reason = "extended by the Watch playback agent")]
    jobs: Arc<JobRegistry>,
}

impl TranscodeManager {
    /// Construct the manager; sessions start lazily when a playlist is fetched.
    #[must_use]
    pub fn new(
        config: &Config,
        db: Arc<Db>,
        events: Arc<EventBus>,
        jobs: Arc<JobRegistry>,
    ) -> Self {
        Self {
            config: Arc::new(config.clone()),
            db,
            events,
            jobs,
        }
    }
}

/// Playback routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
}
