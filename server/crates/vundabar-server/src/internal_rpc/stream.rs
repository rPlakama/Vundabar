//! Two-phase binary streaming handlers for `internal.sock`.
//!
//! When `state.config.internal_rpc_allow_subprocesses` is `false` (the default),
//! subtitle extraction, font dumping, CBR extraction, and PDF/DjVu rendering
//! return `503 service_unavailable` on cache miss instead of spawning `ffmpeg`,
//! `unrar`, `mutool`, or `ddjvu`.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use futures_util::StreamExt;
use sqlx::Row;
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    ByteRange, CONTROL_FRAME_TIMEOUT, ExternalError, InternalRpcResponse, MAX_STREAM_CHUNK_BYTES,
    RpcResponse, STREAM_CHUNK_TIMEOUT, StreamHeader, write_control_frame_timeout,
    write_stream_chunk_timeout, write_stream_eof_timeout,
};
use vundabar_types::{ApiKeyScope, ReadFormat, ReaderKind};

use crate::auth::extractors::AuthUser;
use crate::error::AppResult;
use crate::read::access as read_access;
use crate::read::formats::{media as read_media, pdf_djvu, sanitize::sniff_raster_mime};
use crate::state::AppState;
use crate::watch::access::require_item_access;
use crate::watch::playback::codec::direct_content_type;
use crate::watch::playback::direct::weak_etag;
use crate::watch::playback::media as watch_media;
use crate::watch::playback::stream_io::{self, ReadHint};

use super::dispatch::app_error_to_external;

async fn send_error(out: &mut UnixStream, err: ExternalError) {
    let _ = write_control_frame_timeout(
        out,
        &InternalRpcResponse::Call(RpcResponse::Error(err)),
        CONTROL_FRAME_TIMEOUT,
    )
    .await;
}

async fn send_bytes_stream(out: &mut UnixStream, header_info: StreamHeader, bytes: &[u8]) {
    let start = InternalRpcResponse::Call(RpcResponse::StreamStart(header_info));
    if write_control_frame_timeout(out, &start, CONTROL_FRAME_TIMEOUT)
        .await
        .is_err()
    {
        return;
    }
    if write_stream_chunk_timeout(out, bytes, STREAM_CHUNK_TIMEOUT)
        .await
        .is_err()
    {
        return;
    }
    let _ = write_stream_eof_timeout(out, CONTROL_FRAME_TIMEOUT).await;
}

pub(crate) async fn send_app_response_or_error(res: AppResult<Response>, out: &mut UnixStream) {
    let response = match res {
        Ok(r) => r,
        Err(err) => {
            send_error(out, app_error_to_external(err)).await;
            return;
        }
    };
    let status = response.status().as_u16();
    let headers = response.headers();
    let get_hdr = |name: header::HeaderName| -> Option<String> {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let content_type =
        get_hdr(header::CONTENT_TYPE).unwrap_or_else(|| "application/octet-stream".to_owned());
    let content_length = get_hdr(header::CONTENT_LENGTH).and_then(|v| v.parse::<u64>().ok());
    let header_info = StreamHeader {
        status,
        content_type,
        content_length,
        content_range: get_hdr(header::CONTENT_RANGE),
        accept_ranges: get_hdr(header::ACCEPT_RANGES).as_deref() == Some("bytes"),
        etag: get_hdr(header::ETAG),
        cache_control: get_hdr(header::CACHE_CONTROL),
    };
    let start = InternalRpcResponse::Call(RpcResponse::StreamStart(header_info));
    if write_control_frame_timeout(out, &start, CONTROL_FRAME_TIMEOUT)
        .await
        .is_err()
    {
        return;
    }
    let mut body_stream = response.into_body().into_data_stream();
    while let Some(chunk_res) = body_stream.next().await {
        match chunk_res {
            Ok(bytes) => {
                if write_stream_chunk_timeout(out, &bytes, STREAM_CHUNK_TIMEOUT)
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Err(_) => {
                break;
            }
        }
    }
    let _ = write_stream_eof_timeout(out, CONTROL_FRAME_TIMEOUT).await;
}

async fn stream_cached_file(
    out: &mut UnixStream,
    path: &std::path::Path,
    content_type: &str,
    cache_control: &str,
) -> bool {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return false;
    };
    let Ok(meta) = file.metadata().await else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    let hdr = StreamHeader {
        status: 200,
        content_type: content_type.to_owned(),
        content_length: Some(meta.len()),
        content_range: None,
        accept_ranges: false,
        etag: None,
        cache_control: Some(cache_control.to_owned()),
    };
    let start = InternalRpcResponse::Call(RpcResponse::StreamStart(hdr));
    if write_control_frame_timeout(out, &start, CONTROL_FRAME_TIMEOUT)
        .await
        .is_err()
    {
        return true;
    }
    let mut buf = vec![0u8; MAX_STREAM_CHUNK_BYTES];
    loop {
        match file.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if write_stream_chunk_timeout(out, &buf[..n], STREAM_CHUNK_TIMEOUT)
                    .await
                    .is_err()
                {
                    return true;
                }
            }
            Err(_) => break,
        }
    }
    let _ = write_stream_eof_timeout(out, CONTROL_FRAME_TIMEOUT).await;
    true
}

fn etag_string(total: u64, mtime_ms: Option<i64>) -> Option<String> {
    weak_etag(total, mtime_ms).and_then(|v| v.to_str().ok().map(str::to_owned))
}

/// Direct byte-range streaming of a verified media file in 64 KiB IPC chunks.
pub(crate) async fn handle_watch_direct_stream(
    state: &AppState,
    auth: AuthUser,
    media_file_id: i64,
    range: Option<ByteRange>,
    head_only: bool,
    out: &mut UnixStream,
) {
    if let Err(err) = auth.require_scope(ApiKeyScope::ReadWatch) {
        send_error(out, app_error_to_external(err)).await;
        return;
    }
    let media = match watch_media::load_media_file(&state.db, media_file_id).await {
        Ok(m) => m,
        Err(err) => {
            send_error(out, app_error_to_external(err)).await;
            return;
        }
    };
    if let Err(err) = require_item_access(&state.db, &auth, media.item_id).await {
        send_error(out, app_error_to_external(err)).await;
        return;
    }
    let path = PathBuf::from(&media.fs_path);
    let content_type = direct_content_type(&media.container).to_owned();

    if head_only {
        let meta = match tokio::fs::metadata(&path).await {
            Ok(m) if m.is_file() => m,
            _ => {
                send_error(out, ExternalError::not_found("media file is not available")).await;
                return;
            }
        };
        let total = meta.len();
        let resolved = match vundabar_bridge_proto::resolve_byte_range(range, total) {
            Ok(resolved) => resolved,
            Err(err) => {
                send_error(out, err).await;
                return;
            }
        };
        let header_info = StreamHeader {
            status: resolved.status,
            content_type,
            content_length: Some(resolved.length),
            content_range: resolved.content_range,
            accept_ranges: true,
            etag: etag_string(total, crate::db::file_mtime_ms(&meta)),
            cache_control: Some("private, max-age=60".to_owned()),
        };
        let start_frame = InternalRpcResponse::Call(RpcResponse::StreamStart(header_info));
        if write_control_frame_timeout(out, &start_frame, CONTROL_FRAME_TIMEOUT)
            .await
            .is_ok()
        {
            let _ = write_stream_eof_timeout(out, CONTROL_FRAME_TIMEOUT).await;
        }
        return;
    }

    let opened =
        match stream_io::open_media_readonly(path, 0, 0, ReadHint::Sequential { start: 0, len: 0 })
            .await
        {
            Ok(opened) => opened,
            Err(_) => {
                send_error(out, ExternalError::not_found("media file is not available")).await;
                return;
            }
        };
    let total = opened.len;
    let resolved = match vundabar_bridge_proto::resolve_byte_range(range, total) {
        Ok(resolved) => resolved,
        Err(err) => {
            send_error(out, err).await;
            return;
        }
    };
    let (status, start_pos, length, content_range) = (
        resolved.status,
        resolved.start,
        resolved.length,
        resolved.content_range,
    );
    let header_info = StreamHeader {
        status,
        content_type,
        content_length: Some(length),
        content_range,
        accept_ranges: true,
        etag: etag_string(total, opened.mtime_ms),
        cache_control: Some("private, max-age=60".to_owned()),
    };
    let start_frame = InternalRpcResponse::Call(RpcResponse::StreamStart(header_info));
    if write_control_frame_timeout(out, &start_frame, CONTROL_FRAME_TIMEOUT)
        .await
        .is_err()
    {
        return;
    }
    if length == 0 {
        let _ = write_stream_eof_timeout(out, CONTROL_FRAME_TIMEOUT).await;
        return;
    }

    let hint = stream_io::classify_range_hint(start_pos, length, total);
    let mut body_stream =
        stream_io::stream_opened_range(opened, start_pos, length, hint).into_data_stream();
    while let Some(chunk_res) = body_stream.next().await {
        match chunk_res {
            Ok(bytes) => {
                if write_stream_chunk_timeout(out, &bytes, STREAM_CHUNK_TIMEOUT)
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Err(_) => break,
        }
    }
    let _ = write_stream_eof_timeout(out, CONTROL_FRAME_TIMEOUT).await;
}

/// Serve cached subtitle bytes; return `503` on miss when subprocesses are disabled.
pub(crate) async fn handle_watch_subtitle(
    state: &Arc<AppState>,
    auth: AuthUser,
    media_file_id: i64,
    stream_index: i32,
    raw: bool,
    out: &mut UnixStream,
) {
    if let Err(err) = auth.require_scope(ApiKeyScope::ReadWatch) {
        send_error(out, app_error_to_external(err)).await;
        return;
    }
    let media = match watch_media::load_media_file(&state.db, media_file_id).await {
        Ok(m) => m,
        Err(err) => {
            send_error(out, app_error_to_external(err)).await;
            return;
        }
    };
    if let Err(err) = require_item_access(&state.db, &auth, media.item_id).await {
        send_error(out, app_error_to_external(err)).await;
        return;
    }

    if state.config.internal_rpc_allow_subprocesses {
        let query = crate::watch::playback::subtitles::SubtitleQuery {
            format: if raw { Some("raw".to_owned()) } else { None },
        };
        let res = crate::watch::playback::subtitles::get_subtitle(
            State(Arc::clone(state)),
            auth,
            Path((media_file_id.to_string(), stream_index.to_string())),
            Query(query),
        )
        .await;
        send_app_response_or_error(res, out).await;
        return;
    }

    // Cache-only mode: never invoke ffmpeg.
    if !raw {
        let path = crate::watch::playback::subtitles::subtitle_cache_path(
            state,
            media_file_id,
            stream_index,
        );
        if stream_cached_file(
            out,
            &path,
            "text/vtt; charset=utf-8",
            "private, max-age=300",
        )
        .await
        {
            return;
        }
    } else {
        for ext in ["ass", "ssa", "srt", "vtt", "sup"] {
            let path = crate::watch::playback::subtitles::raw_subtitle_cache_path(
                state,
                media_file_id,
                stream_index,
                ext,
            );
            let (_, _, mime) = crate::watch::playback::subtitles::raw_subtitle_spec(ext);
            if stream_cached_file(out, &path, mime, "private, max-age=300").await {
                return;
            }
        }
    }

    send_error(
        out,
        ExternalError::service_unavailable("subtitle not cached and subprocesses are disabled"),
    )
    .await;
}

/// Serve an HLS playlist, `init.mp4`, or `seg_NNNNN.m4s` for a session owned by
/// the authenticated caller. Returns `503` when subprocesses are disabled.
pub(crate) async fn handle_watch_hls_file(
    state: &Arc<AppState>,
    auth: AuthUser,
    session_id: &str,
    file: &str,
    out: &mut UnixStream,
) {
    if !state.config.internal_rpc_allow_subprocesses {
        send_error(
            out,
            ExternalError::service_unavailable("transcoding is disabled on the external bridge"),
        )
        .await;
        return;
    }
    let res = crate::watch::playback::hls::serve_hls_file_owned(
        state,
        &auth,
        session_id,
        file,
        auth.account.id,
    )
    .await;
    send_app_response_or_error(res, out).await;
}

/// Serve cached MKV font attachment; return `503` on miss when subprocesses are disabled.
pub(crate) async fn handle_watch_font(
    state: &Arc<AppState>,
    auth: AuthUser,
    media_file_id: i64,
    attachment_index: i32,
    out: &mut UnixStream,
) {
    if let Err(err) = auth.require_scope(ApiKeyScope::ReadWatch) {
        send_error(out, app_error_to_external(err)).await;
        return;
    }
    let media = match watch_media::load_media_file(&state.db, media_file_id).await {
        Ok(m) => m,
        Err(err) => {
            send_error(out, app_error_to_external(err)).await;
            return;
        }
    };
    if let Err(err) = require_item_access(&state.db, &auth, media.item_id).await {
        send_error(out, app_error_to_external(err)).await;
        return;
    }

    if state.config.internal_rpc_allow_subprocesses {
        let res = crate::watch::playback::subtitles::fonts::get_font(
            State(Arc::clone(state)),
            auth,
            Path((media_file_id.to_string(), attachment_index.to_string())),
        )
        .await;
        send_app_response_or_error(res, out).await;
        return;
    }

    // Cache-only mode: never invoke ffmpeg.
    let row = sqlx::query(
        "SELECT file_name, mime_type FROM watch_attachments WHERE media_file_id = ?1 AND attachment_index = ?2",
    )
    .bind(media_file_id)
    .bind(attachment_index)
    .fetch_optional(state.db.library())
    .await;
    let Ok(Some(row)) = row else {
        send_error(out, ExternalError::not_found("font attachment not found")).await;
        return;
    };
    let file_name: String = row.try_get("file_name").unwrap_or_default();
    let mime_type: String = row.try_get("mime_type").unwrap_or_default();
    let safe_name = crate::watch::playback::subtitles::fonts::sanitize_file_name(&file_name);
    let cache_path = state
        .config
        .cache_dir
        .join("fonts")
        .join(format!("{media_file_id}-{attachment_index}-{safe_name}"));
    let mime = crate::watch::playback::subtitles::fonts::normalize_font_mime(&mime_type);
    if !stream_cached_file(out, &cache_path, mime, "private, max-age=86400").await {
        send_error(
            out,
            ExternalError::service_unavailable("font not cached and subprocesses are disabled"),
        )
        .await;
    }
}

/// Serve cached Read page; return `503` on miss when subprocesses are disabled
/// for PDF/DjVu/CBR.
pub(crate) async fn handle_read_page(
    state: &Arc<AppState>,
    auth: AuthUser,
    work_id: i64,
    page_idx: u32,
    out: &mut UnixStream,
) {
    let (work, _library) = match read_access::require_work_access(&state.db, &auth, work_id).await {
        Ok(pair) => pair,
        Err(err) => {
            send_error(out, app_error_to_external(err)).await;
            return;
        }
    };
    if work.reader_kind() == ReaderKind::Reflowable {
        send_error(
            out,
            ExternalError::new(422, "unsupported_media", "work is reflowable"),
        )
        .await;
        return;
    }

    if !state.config.internal_rpc_allow_subprocesses {
        let format = work.read_format();
        if matches!(format, ReadFormat::Pdf | ReadFormat::Djvu) {
            if let Ok(Some((cache_path, _mime))) =
                read_media::load_page_cache(&state.db, work.id, i64::from(page_idx)).await
                && let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || {
                    pdf_djvu::read_cached_page_bytes(std::path::Path::new(&cache_path))
                })
                .await
                && let Some(sniffed) = sniff_raster_mime(&bytes)
            {
                let hdr = StreamHeader {
                    status: 200,
                    content_type: sniffed.to_owned(),
                    content_length: Some(bytes.len() as u64),
                    content_range: None,
                    accept_ranges: false,
                    etag: None,
                    cache_control: Some("private, max-age=86400, immutable".to_owned()),
                };
                send_bytes_stream(out, hdr, &bytes).await;
                return;
            }
            send_error(
                out,
                ExternalError::service_unavailable("page not cached and subprocesses are disabled"),
            )
            .await;
            return;
        }
        if format == ReadFormat::Cbr {
            send_error(
                out,
                ExternalError::service_unavailable("CBR extraction requires disabled subprocesses"),
            )
            .await;
            return;
        }
    }

    let res = crate::read::formats::page_manifest::get_page(
        State(Arc::clone(state)),
        auth,
        Path((work_id, i64::from(page_idx))),
        HeaderMap::new(),
    )
    .await;
    send_app_response_or_error(res, out).await;
}
