//! Listen direct audio streaming: `GET|HEAD /api/v1/listen/stream/direct/{audio_file_id}`.
//!
//! Serves the original library audio file in place (never copied, never
//! written) with the shared `watch::playback::direct` byte-range streamer:
//! `Accept-Ranges: bytes`, single-range `206 Partial Content`, `416` with
//! `Content-Range: bytes */total` for unsatisfiable/invalid ranges, weak
//! `ETag` + `If-Range`, and header-only `HEAD`. The file is streamed through
//! bounded chunk bodies (buffered or `RWF_DONTCACHE`) — it is never read into
//! memory as a whole.
//!
//! Authentication is the standard Vundabar credential (session cookie or
//! Bearer API key) and authorization resolves the `listen_audio_files` row
//! through `listen::access` (`read:listen` scope + library ACL) in one JOIN
//! query. Media URLs are not guessable across libraries: an ungranted library
//! yields `403`, a missing or cross-space id yields `404`.

use std::path::Path as FsPath;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;

use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::state::AppState;
use crate::watch::playback::codec::direct_audio_content_type;
use crate::watch::playback::direct::serve_media_file;

use super::access::load_authorized_audio_file;
use super::transcode::{AudioTargetFormat, stream_transcoded_audio};

#[derive(Debug, Default, Deserialize)]
pub struct AudioDirectQuery {
    #[serde(default)]
    pub download: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AudioTranscodeQuery {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub max_bitrate: Option<u32>,
}

/// Direct and on-demand transcode stream routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/listen/stream/direct/{audio_file_id}",
            get(stream_direct),
        )
        .route(
            "/api/v1/listen/stream/transcode/{audio_file_id}",
            get(stream_transcode),
        )
}

/// `GET /api/v1/listen/stream/transcode/{audio_file_id}?format=flac|opus|mp3|aac|wav&max_bitrate=160`
pub async fn stream_transcode(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(raw_id): Path<String>,
    Query(query): Query<AudioTranscodeQuery>,
) -> AppResult<Response> {
    let audio_file_id = crate::http::extract::parse_id_i64(&raw_id, "audio file")?;
    let file = load_authorized_audio_file(&state.db, &auth, audio_file_id).await?;
    let target = query
        .format
        .as_deref()
        .and_then(AudioTargetFormat::parse)
        .unwrap_or(AudioTargetFormat::Flac);
    stream_transcoded_audio(FsPath::new(&file.fs_path), target, query.max_bitrate).await
}

fn download_disposition(fs_path: &str) -> HeaderValue {
    let raw_name = FsPath::new(fs_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("audio");
    let safe_name: String = raw_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_control() || matches!(ch, '"' | '\\' | ';' | '\r' | '\n') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = safe_name.trim();
    let final_name = if trimmed.is_empty() { "audio" } else { trimmed };
    let header = format!("attachment; filename=\"{final_name}\"");
    HeaderValue::from_str(&header).unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

/// `GET|HEAD /api/v1/listen/stream/direct/{audio_file_id}[?download=1]`
pub async fn stream_direct(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    method: Method,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Query(query): Query<AudioDirectQuery>,
) -> AppResult<Response> {
    let audio_file_id = crate::http::extract::parse_id_i64(&raw_id, "audio file")?;
    let file = load_authorized_audio_file(&state.db, &auth, audio_file_id).await?;
    let content_type = direct_audio_content_type(&file.container);
    let wants_download = matches!(
        query
            .download
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("1" | "true" | "yes")
    );
    let disposition = if wants_download {
        download_disposition(&file.fs_path)
    } else {
        HeaderValue::from_static("inline")
    };
    serve_media_file(
        FsPath::new(&file.fs_path),
        content_type,
        disposition,
        method,
        &headers,
    )
    .await
}
