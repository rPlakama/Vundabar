//! Full-timeline VOD fMP4 HLS routes: static master playlist, pre-computed VOD
//! media playlist, init segment and on-demand media segments, plus active
//! session listing, idle-lease heartbeat and explicit session stop.
//!
//! Playlists (`master.m3u8`, `stream.m3u8`) never start FFmpeg and never wait
//! for a segment: `stream.m3u8` declares every `seg_NNNNN.m4s` from
//! [`super::ffmpeg::hls_segment_plan`] plus `#EXT-X-ENDLIST` immediately.
//! `init.mp4` and `seg_NNNNN.m4s` are produced lazily by
//! [`super::vod_runner::VodRunner`].

use std::path::Path as FsPath;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use tokio_util::io::ReaderStream;
use vundabar_types::{ApiKeyScope, OkResponse, PlaybackSessionDto, PlaybackSessionHeartbeatDto};

use crate::auth::acl::AuthContext;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_watch_library_access;

use super::ffmpeg::{HLS_SEGMENT_SECONDS, hls_segment_plan};
use super::sessions::Session;

const HLS_CONTENT_TYPE: &str = "application/vnd.apple.mpegurl";
/// Completed init/segment responses are immutable within a session and cached
/// privately by the browser/hls.js for an hour.
const MEDIA_CACHE_CONTROL: &str = "private, max-age=3600";
const INIT_CONTENT_TYPE: &str = "video/mp4";
const SEGMENT_CONTENT_TYPE: &str = "video/iso.segment";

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
    Segment(u32),
}

async fn find_session(state: &AppState, session_id: &str) -> AppResult<Arc<Session>> {
    match state.transcode.get_session(session_id).await {
        Some(session) => Ok(session),
        None => Err(session_expired_error()),
    }
}

async fn find_session_owned(
    state: &AppState,
    session_id: &str,
    owner_account_id: i64,
) -> AppResult<Arc<Session>> {
    let session = find_session(state, session_id).await?;
    if session.owner_account_id != owner_account_id {
        return Err(session_expired_error());
    }
    Ok(session)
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

/// Parse the trailing `seg_NNNNN.m4s` token of a playlist line or path segment.
/// Returns `None` for anything else (`init.mp4`, `ffmpeg.m3u8`, ...).
#[must_use]
pub(crate) fn parse_segment_token(token: &str) -> Option<u32> {
    let token = token.trim();
    let name = token.rsplit('/').next().unwrap_or(token);
    let rest = name.strip_prefix("seg_")?;
    let digits = rest.strip_suffix(".m4s")?;
    if digits.len() != 5 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
}

fn classify_hls_file(name: &str) -> AppResult<HlsFileKind> {
    if name == "init.mp4" {
        return Ok(HlsFileKind::Init);
    }
    match parse_segment_token(name) {
        Some(index) => Ok(HlsFileKind::Segment(index)),
        None => Err(AppError::not_found("HLS resource not found")),
    }
}

/// Playlist responses are always computed fresh: `no-store` (never stale after
/// the 30 min session lease expires).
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
    if let Some(range) = &session.plan.video_range {
        attrs.push(format!("VIDEO-RANGE={range}"));
    }
    format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-STREAM-INF:{}\nstream.m3u8\n",
        attrs.join(",")
    )
}

/// Format milliseconds as an HLS `EXTINF` duration without floating-point
/// rounding (`6000` -> `6.000000`, `521` -> `0.521000`).
fn extinf_seconds(ms: i64) -> String {
    let ms = ms.max(0);
    format!("{}.{:06}", ms / 1000, (ms % 1000) * 1000)
}

/// Pre-computed full-timeline VOD media playlist for a session plan.
///
/// Every segment from `0` to `total_segments - 1` is declared up front with
/// `#EXT-X-PLAYLIST-TYPE:VOD`, `#EXT-X-MAP:URI="init.mp4"` and
/// `#EXT-X-ENDLIST`; the final `EXTINF` carries the exact remainder duration
/// from [`hls_segment_plan`]. The playlist is immediately servable without
/// spawning FFmpeg.
#[must_use]
pub fn stream_playlist_text(plan: &super::sessions::SessionPlan) -> String {
    let layout = hls_segment_plan(plan.duration_ms);
    let segment_ms = i64::from(HLS_SEGMENT_SECONDS) * 1000;
    let mut out = String::from(concat!(
        "#EXTM3U\n",
        "#EXT-X-VERSION:7\n",
        "#EXT-X-TARGETDURATION:6\n",
        "#EXT-X-MEDIA-SEQUENCE:0\n",
        "#EXT-X-PLAYLIST-TYPE:VOD\n",
        "#EXT-X-INDEPENDENT-SEGMENTS\n",
        "#EXT-X-MAP:URI=\"init.mp4\"\n",
    ));
    for index in 0..layout.total_segments {
        let duration_ms = if index + 1 == layout.total_segments {
            layout.last_duration_ms
        } else {
            segment_ms
        };
        out.push_str("#EXTINF:");
        out.push_str(&extinf_seconds(duration_ms));
        out.push_str(",\n");
        out.push_str(&format!("seg_{index:05}.m4s\n"));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// GET `/api/v1/watch/stream/hls/{session_id}/master.m3u8` — static master
/// playlist pointing at `stream.m3u8`; never starts FFmpeg.
async fn master_playlist(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(session_id): Path<String>,
) -> AppResult<Response> {
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    Ok(playlist_response(master_text(&session)))
}

/// GET `/api/v1/watch/stream/hls/{session_id}/stream.m3u8` — pre-computed
/// full-timeline VOD playlist; never starts FFmpeg and never waits.
async fn stream_playlist(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(session_id): Path<String>,
) -> AppResult<Response> {
    let session = find_session(&state, &session_id).await?;
    authorize(&state, &auth, &session).await?;
    Ok(playlist_response(stream_playlist_text(&session.plan)))
}

fn bytes_response(bytes: Vec<u8>, content_type: &'static str) -> AppResult<Response> {
    let content_length = HeaderValue::from_str(&bytes.len().to_string())
        .map_err(|_| AppError::internal("invalid content length"))?;
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CONTENT_LENGTH, content_length);
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(MEDIA_CACHE_CONTROL),
    );
    Ok(response)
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
    let content_length = HeaderValue::from_str(&metadata.len().to_string())
        .map_err(|_| AppError::internal("invalid content length"))?;
    let body = Body::from_stream(ReaderStream::with_capacity(
        file,
        super::stream_io::DEFAULT_STREAM_CHUNK_BYTES,
    ));
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CONTENT_LENGTH, content_length);
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(MEDIA_CACHE_CONTROL),
    );
    Ok(response)
}

async fn serve_hls_file(
    state: &AppState,
    auth: &AuthContext,
    session: &Session,
    file: &str,
) -> AppResult<Response> {
    authorize(state, auth, session).await?;
    if file == "master.m3u8" {
        return Ok(playlist_response(master_text(session)));
    }
    if file == "stream.m3u8" {
        return Ok(playlist_response(stream_playlist_text(&session.plan)));
    }
    match classify_hls_file(file)? {
        HlsFileKind::Init => {
            let bytes = session.runner.prepare_init().await?;
            bytes_response(bytes, INIT_CONTENT_TYPE)
        }
        HlsFileKind::Segment(index) => {
            let total = hls_segment_plan(session.plan.duration_ms).total_segments;
            if index >= total {
                return Err(AppError::not_found("HLS resource not found"));
            }
            session.runner.prepare_segment(index).await?;
            let path = session.dir.join(format!("seg_{index:05}.m4s"));
            stream_file(&path, SEGMENT_CONTENT_TYPE).await
        }
    }
}

/// Serve a playlist, `init.mp4`, or `seg_NNNNN.m4s` strictly for the session owner.
pub(crate) async fn serve_hls_file_owned(
    state: &AppState,
    auth: &AuthContext,
    session_id: &str,
    file: &str,
    owner_account_id: i64,
) -> AppResult<Response> {
    let session = find_session_owned(state, session_id, owner_account_id).await?;
    serve_hls_file(state, auth, &session, file).await
}

/// Stop and remove a session strictly owned by `owner_account_id` (used by internal RPC).
pub(crate) async fn delete_session_owned(
    state: &AppState,
    auth: &AuthContext,
    session_id: &str,
    owner_account_id: i64,
) -> AppResult<OkResponse> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let session = find_session_owned(state, session_id, owner_account_id).await?;
    authorize(state, auth, &session).await?;
    state.transcode.stop(&session).await;
    Ok(OkResponse { ok: true })
}

/// Refresh metadata lease for a session strictly owned by `owner_account_id` (used by internal RPC).
pub(crate) async fn heartbeat_session_owned(
    state: &AppState,
    auth: &AuthContext,
    session_id: &str,
    owner_account_id: i64,
) -> AppResult<PlaybackSessionHeartbeatDto> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let session = find_session_owned(state, session_id, owner_account_id).await?;
    authorize(state, auth, &session).await?;
    Ok(PlaybackSessionHeartbeatDto {
        session_id: session.id.clone(),
        expires_at: session.expires_at(),
    })
}

/// GET `/api/v1/watch/stream/hls/{session_id}/{file}` — only `init.mp4` and
/// `seg_NNNNN.m4s` are servable; everything else is a typed 404.
///
/// `init.mp4` is read under the runner lock; segments stream from disk once the
/// runner confirms they are complete (or spawns/restarts FFmpeg on demand).
async fn hls_file(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((session_id, file)): Path<(String, String)>,
) -> AppResult<Response> {
    let session = find_session(&state, &session_id).await?;
    if matches!(file.as_str(), "master.m3u8" | "stream.m3u8") {
        return Err(AppError::not_found("HLS resource not found"));
    }
    serve_hls_file(&state, &auth, &session, &file).await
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
/// session's metadata lease and report its new expiry (`read:watch` + CSRF for
/// cookie sessions, same library ACL as every other session access).
///
/// A heartbeat refreshes metadata only: it never touches the FFmpeg child's
/// 90 s idle timer, so a paused tab still parks its encoder.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_token_parser_accepts_only_five_digit_segments() {
        assert_eq!(parse_segment_token("seg_00000.m4s"), Some(0));
        assert_eq!(parse_segment_token("seg_12345.m4s"), Some(12345));
        assert_eq!(parse_segment_token("/srv/x/seg_00007.m4s"), Some(7));
        assert_eq!(parse_segment_token("init.mp4"), None);
        assert_eq!(parse_segment_token("ffmpeg.m3u8"), None);
        assert_eq!(parse_segment_token("seg_0000.m4s"), None);
        assert_eq!(parse_segment_token("seg_00000.m4s.tmp"), None);
        assert_eq!(parse_segment_token("seg_0000a.m4s"), None);
        assert_eq!(parse_segment_token("stream.m3u8"), None);
    }

    #[test]
    fn extinf_formatting_is_exact() {
        assert_eq!(extinf_seconds(6000), "6.000000");
        assert_eq!(extinf_seconds(1521), "1.521000");
        assert_eq!(extinf_seconds(521), "0.521000");
        assert_eq!(extinf_seconds(1), "0.001000");
    }

    #[test]
    fn classify_rejects_unknown_files() {
        assert!(matches!(
            classify_hls_file("init.mp4"),
            Ok(HlsFileKind::Init)
        ));
        assert!(matches!(
            classify_hls_file("seg_00012.m4s"),
            Ok(HlsFileKind::Segment(12))
        ));
        for bad in [
            "ffmpeg.log",
            "ffmpeg.m3u8",
            "seg_0000.m4s",
            "seg_00000.m4s.tmp",
            "../x",
        ] {
            assert!(classify_hls_file(bad).is_err(), "{bad}");
        }
    }
}
