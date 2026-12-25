//! Watch Space server module: scanner, probe integration, artwork pipeline,
//! catalog/home/progress, playback planner/direct/HLS/subtitles, trickplay.
//!
//! The route table is assembled here from the domain submodules; every route
//! enforces authentication, scopes and library ACLs via `watch::access`.

pub mod access;
pub mod artwork_api;
pub mod artwork_store;
pub mod cards;
pub mod catalog;
pub mod catalog_queries;
pub mod detail;
pub mod home;
pub mod metadata_api;
pub mod playback;
pub mod progress;
pub mod scanner;
mod scanner_artwork;
mod scanner_fs;
mod scanner_persist;
mod scanner_resolve;
mod scanner_sidecars;
pub mod scanner_taxonomy;
pub mod trickplay;

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

/// Watch Space routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(artwork_api::router())
        .merge(catalog::router())
        .merge(home::router())
        .merge(metadata_api::router())
        .merge(playback::router())
        .merge(progress::router())
        .merge(trickplay::router())
}
