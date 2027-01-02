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
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;
use axum::routing::get;

use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::state::AppState;
use crate::watch::playback::codec::direct_audio_content_type;
use crate::watch::playback::direct::serve_media_file;

use super::access::load_authorized_audio_file;

/// Direct stream route (mounted under `/api/v1`). Axum routes `HEAD` to this
/// `GET` handler; the shared streamer omits the body when the method is `HEAD`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/listen/stream/direct/{audio_file_id}",
        get(stream_direct),
    )
}

/// `GET|HEAD /api/v1/listen/stream/direct/{audio_file_id}`
pub async fn stream_direct(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    method: Method,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> AppResult<Response> {
    let audio_file_id = crate::http::extract::parse_id_i64(&raw_id, "audio file")?;
    let file = load_authorized_audio_file(&state.db, &auth, audio_file_id).await?;
    let content_type = direct_audio_content_type(&file.container);
    serve_media_file(
        FsPath::new(&file.fs_path),
        content_type,
        HeaderValue::from_static("inline"),
        method,
        &headers,
    )
    .await
}
