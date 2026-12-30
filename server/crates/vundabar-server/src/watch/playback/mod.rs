//! Watch playback pipeline: planner, direct HTTP Range streaming, fMP4 HLS
//! session manager, subtitle/WebVTT extraction and MKV font attachment
//! extraction.
//!
//! Routes (all under `/api/v1`, mounted via `watch::router`):
//! - `POST   /watch/items/{id}/playback-info`
//! - `GET|HEAD /watch/stream/direct/{media_file_id}`
//! - `GET    /watch/stream/hls/{session_id}/master.m3u8`
//! - `GET    /watch/stream/hls/{session_id}/stream.m3u8`
//! - `GET    /watch/stream/hls/{session_id}/{init.mp4|seg_XXXXX.m4s}`
//! - `GET    /watch/playback/sessions`
//! - `POST   /watch/playback/sessions/{session_id}/heartbeat`
//! - `DELETE /watch/playback/sessions/{session_id}`
//! - `GET|PUT /watch/playback/preferences`
//! - `GET    /watch/subtitles/{media_file_id}/{stream_index}`
//! - `GET    /watch/fonts/{media_file_id}/{attachment_index}`

pub mod codec;
pub mod compat_matrix;
pub mod direct;
pub mod download;
pub mod external;
pub mod ffmpeg;
pub mod ffmpeg_caps;
pub mod ffmpeg_compat;
pub mod hls;
pub mod language;
pub mod linux_io;
pub mod media;
pub mod planner;
pub mod playback_trace;
pub mod preferences;
pub mod selection;
pub mod sessions;
pub mod stream_io;
pub mod subtitles;
pub mod ticket;
pub mod vod_runner;

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

pub use sessions::{TranscodeManager, VideoMode};

/// Playback routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(planner::router())
        .merge(direct::router())
        .merge(download::router())
        .merge(hls::router())
        .merge(preferences::router())
        .merge(subtitles::router())
}
