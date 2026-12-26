//! fMP4 HLS session routes: master/stream playlists, init segment, media
//! segments, active-session listing, idle-lease heartbeat and explicit session
//! stop.
//!
//! `ffmpeg` is started lazily by the first playlist request. Playlist and
//! segment responses are gated on the files existing (polled briefly) and
//! return typed 503 envelopes with retry hints while the transcode is warming
//! up or when capacity is exhausted.

use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use tokio_util::io::ReaderStream;
use vundabar_types::{
    ApiKeyScope, ErrorCode, OkResponse, PlaybackSessionDto, PlaybackSessionHeartbeatDto,
};

use crate::auth::acl::AuthContext;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_watch_library_access;

use super::sessions::{ProcessState, Session, log_transcode_failure, transcode_failed};

/// How long a playlist/segment request waits for ffmpeg to produce its first
/// output before returning a retryable 503.
const START_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const HLS_CONTENT_TYPE: &str = "application/vnd.apple.mpegurl";

/// HLS + session routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/watch/stream/hls/{session_id}/master.m3u8",
            get(master_playlist),
        )
        .route(
            "/api/v1/watch/stream/hls/{session_id}/stream.m3u8",
            get(stream_playlist),
        )
        .route(
            "/api/v1/watch/stream/hls/{session_id}/{file}",
            get(hls_file),
        )
        .route("/api/v1/watch/playback/sessions", get(list_sessions))
        .route(
            "/api/v1/watch/playback/sessions/{session_id}",
            delete(delete_session),
        )
        .route(
            "/api/v1/watch/playback/sessions/{session_id}/heartbeat",
            post(heartbeat_session),
        )
}

enum HlsFileKind {
    Init,
    Segment,
}

async fn find_session(state: &AppState, session_id: &str) -> AppResult<Arc<Session>> {
    match state.transcode.get_session(session_id).await {
        Some(session) => Ok(session),
        None => Err(session_expired_error()),
    }
}

/// Unknown/invalid/expired sessions keep the existing `404 not_found` envelope
/// and add `details.state = "expired"` so clients can distinguish a lost idle
/// lease from an authentication/ACL failure.
fn session_expired_error() -> AppError {
    AppError::not_found("playback session not found")
        .with_details(serde_json::json!({ "state": "expired" }))
}

/// Scope + library ACL for any access to a session's streams.
async fn authorize(state: &AppState, auth: &AuthContext, session: &Session) -> AppResult<()> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    require_watch_library_access(&state.db, auth, session.library_id).await?;
    Ok(())
}

fn classify_hls_file(name: &str) -> AppResult<HlsFileKind> {
    if name == "init.mp4" {
        return Ok(HlsFileKind::Init);
    }
    let Some(rest) = name.strip_prefix("seg_") else {
        return Err(AppError::not_found("HLS resource not found"));
    };
    let Some(digits) = rest.strip_suffix(".m4s") else {
        return Err(AppError::not_found("HLS resource not found"));
    };
    if digits.len() != 5 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AppError::not_found("HLS resource not found"));
    }
    Ok(HlsFileKind::Segment)
}

fn playlist_response(text: String) -> Response {
    let mut response = Response::new(Body::from(text));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(HLS_CONTENT_TYPE),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn starting_error(session_id: &str, retry_after_ms: u32) -> AppError {
    AppError::new(
        ErrorCode::ServiceUnavailable,
        "transcode is still starting; retry shortly",
    )
    .with_details(serde_json::json!({
        "session_id": session_id,
        "retry_after_ms": retry_after_ms,
        "state": "starting",
    }))
}

fn master_text(session: &Session) -> String {
    let mut attrs: Vec<String> = vec![format!(
        "BANDWIDTH={}",
        session.plan.bandwidth_bps.max(64_000)
    )];
    if let (Some(width), Some(height)) = (session.plan.width, session.plan.height)
        && width > 0
        && height > 0
    {
        attrs.push(format!("RESOLUTION={width}x{height}"));
    }
    if let Some(codecs) = &session.plan.codecs {
        attrs.push(format!("CODECS=\"{codecs}\""));
    }
    format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-STREAM-INF:{}\nstream.m3u8\n",
        attrs.join(",")
    )
}

/// A playlist snapshot is usable once it is a complete file: header, at least
/// one segment, and a final line that is either the last segment URI or the
/// VOD end marker.
fn playlist_complete(text: &str) -> bool {
    if !text.starts_with("#EXTM3U") || !text.contains("#EXTINF:") {
        return false;
    }
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|line| {
            let line = line.trim();
            line == "#EXT-X-ENDLIST" || line.ends_with(".m4s")
        })
        .unwrap_or(false)
}

/// GET `/api/v1/watch/stream/hls/{session_id}/master.m3u8` — starts ffmpeg
/// lazily and returns the static master playlist pointing at `stream.m3u8`.
async fn master_playlist(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(session_id): Path<String>,
) -> AppResult<Response> {
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    state.transcode.ensure_started(&session).await?;
    Ok(playlist_response(master_text(&session)))
}

async fn wait_for_playlist(session: &Session, path: &FsPath) -> AppResult<String> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if let Ok(text) = tokio::fs::read_to_string(path).await
            && playlist_complete(&text)
        {
            return Ok(text);
        }
        match session.process_state().await {
            Some(ProcessState::ExitedFailed) => {
                log_transcode_failure(session).await;
                return Err(transcode_failed(&session.id));
            }
            Some(ProcessState::ExitedOk) => {
                if let Ok(text) = tokio::fs::read_to_string(path).await
                    && playlist_complete(&text)
                {
                    return Ok(text);
                }
                log_transcode_failure(session).await;
                return Err(transcode_failed(&session.id));
            }
            Some(ProcessState::Running) | None => {}
        }
        if Instant::now() >= deadline {
            return Err(starting_error(&session.id, 500));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// GET `/api/v1/watch/stream/hls/{session_id}/stream.m3u8` — starts ffmpeg if
/// needed and serves the fMP4 event playlist once a complete snapshot exists.
async fn stream_playlist(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(session_id): Path<String>,
) -> AppResult<Response> {
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    state.transcode.ensure_started(&session).await?;
    let path = session.dir.join("stream.m3u8");
    let text = wait_for_playlist(&session, &path).await?;
    Ok(playlist_response(text))
}

async fn wait_for_media(session: &Session, path: &FsPath) -> AppResult<()> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if file_ready(path).await {
            return Ok(());
        }
        match session.process_state().await {
            Some(ProcessState::ExitedFailed) => {
                log_transcode_failure(session).await;
                return Err(transcode_failed(&session.id));
            }
            Some(ProcessState::ExitedOk) => {
                if file_ready(path).await {
                    return Ok(());
                }
                return Err(AppError::not_found("HLS resource not found"));
            }
            Some(ProcessState::Running) | None => {}
        }
        if Instant::now() >= deadline {
            return Err(starting_error(&session.id, 250));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

async fn file_ready(path: &FsPath) -> bool {
    match tokio::fs::metadata(path).await {
        Ok(meta) => meta.is_file() && meta.len() > 0,
        Err(_) => false,
    }
}

async fn stream_file(path: &FsPath, content_type: &'static str) -> AppResult<Response> {
    let file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::not_found("HLS resource not found"));
        }
        Err(err) => {
            tracing::error!(error = %err, "open HLS file");
            return Err(AppError::internal("failed to read HLS resource"));
        }
    };
    let metadata = file.metadata().await?;
    let length = metadata.len();
    let content_length = HeaderValue::from_str(&length.to_string())
        .map_err(|_| AppError::internal("invalid content length"))?;
    let body = Body::from_stream(ReaderStream::new(file));
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CONTENT_LENGTH, content_length);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// GET `/api/v1/watch/stream/hls/{session_id}/{file}` — only `init.mp4` and
/// `seg_XXXXX.m4s` are servable; everything else is a typed 404.
async fn hls_file(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((session_id, file)): Path<(String, String)>,
) -> AppResult<Response> {
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    let kind = classify_hls_file(&file)?;
    state.transcode.ensure_started(&session).await?;
    let path = session.dir.join(&file);
    wait_for_media(&session, &path).await?;
    let content_type = match kind {
        HlsFileKind::Init => "video/mp4",
        HlsFileKind::Segment => "video/iso.segment",
    };
    stream_file(&path, content_type).await
}

/// GET `/api/v1/watch/playback/sessions` — live sessions visible to the
/// caller (admins see all; members only libraries they can access).
async fn list_sessions(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> AppResult<Json<Vec<PlaybackSessionDto>>> {
    let sessions = state.transcode.list_sessions(&auth).await?;
    Ok(Json(sessions))
}

/// DELETE `/api/v1/watch/playback/sessions/{session_id}` — stop ffmpeg, wait,
/// remove the temp directory and forget the session.
async fn delete_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> AppResult<Json<OkResponse>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    auth.require_csrf(&headers)?;
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    state.transcode.stop(&session).await;
    Ok(Json(OkResponse { ok: true }))
}

/// POST `/api/v1/watch/playback/sessions/{session_id}/heartbeat` — refresh a
/// session's idle lease and report its new expiry (`read:watch` + CSRF for
/// cookie sessions, same library ACL as every other session access).
async fn heartbeat_session(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> AppResult<Json<PlaybackSessionHeartbeatDto>> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    auth.require_csrf(&headers)?;
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    Ok(Json(PlaybackSessionHeartbeatDto {
        session_id: session.id.clone(),
        expires_at: session.expires_at(),
    }))
}
