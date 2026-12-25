//! Offline Watch media download endpoint: serves the original file with
//! resumable HTTP Range + `ETag` + `If-Range`, or streams a bounded
//! quality-capped fragmented MP4 (`?max_height=720|1080`) for mobile storage
//! savings without ever writing inside library roots.

use std::path::Path as FsPath;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use bytes::Bytes;
use futures_util::Stream;
use serde::Deserialize;
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::io::ReaderStream;
use vundabar_types::{ApiKeyScope, ErrorCode};

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::codec::{self, HwKind, direct_content_type};
use super::direct::serve_media_file;
use super::media::{self, load_streams, parse_id_i64};
use super::selection;

#[derive(Debug, Default, Deserialize)]
struct DownloadQuery {
    #[serde(default)]
    max_height: Option<i32>,
    #[serde(default)]
    audio_stream_index: Option<i32>,
}

/// Download routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/download/{media_file_id}",
        get(download_media),
    )
}

fn safe_download_name(path: &FsPath, transcoded: bool) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_owned();
    let base = if stem.is_empty() {
        "video".to_owned()
    } else {
        stem.chars().take(96).collect()
    };
    if transcoded {
        format!("{base}.mp4")
    } else {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("mkv");
        format!("{base}.{ext}")
    }
}

struct TranscodeDownloadStream {
    reader: ReaderStream<ChildStdout>,
    _child: Child,
    _permit: OwnedSemaphorePermit,
}

impl Stream for TranscodeDownloadStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.reader).poll_next(cx)
    }
}

/// GET|HEAD `/api/v1/watch/download/{media_file_id}` — original resumable file
/// download, or quality-capped fragmented MP4 when `max_height` is smaller than
/// the source height.
async fn download_media(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    method: Method,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> AppResult<Response> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let media_file_id = parse_id_i64(&raw_id, "media file")?;
    let media = media::load_media_file(&state.db, media_file_id).await?;
    require_item_access(&state.db, &auth, media.item_id).await?;
    let path = FsPath::new(&media.fs_path);

    let streams = load_streams(&state.db, media.id).await?;
    let video_height = streams
        .iter()
        .find(|s| s.kind == "video")
        .and_then(|s| s.height);
    let requested_height = query
        .max_height
        .filter(|h| *h > 0)
        .map(|h| h.clamp(240, 2160));
    let needs_transcode = requested_height.is_some_and(|cap| video_height.is_none_or(|h| h > cap));

    if !needs_transcode || method == Method::HEAD {
        let name = safe_download_name(path, false);
        let disp = HeaderValue::from_str(&format!("attachment; filename=\"{name}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
        let content_type = direct_content_type(&media.container);
        return serve_media_file(path, content_type, disp, method, &headers).await;
    }

    let Some(permit) = state.transcode.try_acquire_encode_permit() else {
        return Err(AppError::new(
            ErrorCode::ServiceUnavailable,
            "transcode capacity reached; retry shortly",
        )
        .with_details(serde_json::json!({ "retry_after_ms": 1500, "state": "at_capacity" })));
    };
    let target_height = requested_height.unwrap_or(720);
    let audio_rows: Vec<&_> = streams.iter().filter(|s| s.kind == "audio").collect();
    let audio_pos = selection::select_audio(&audio_rows, query.audio_stream_index, None);
    let hw_kind = codec::resolve_hw_kind(&state.config.hw_transcode).await;

    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"]
        .map(str::to_owned)
        .into();
    if matches!(hw_kind, Some(HwKind::Vaapi)) {
        args.extend(["-vaapi_device", "/dev/dri/renderD128"].map(str::to_owned));
    }
    args.extend([
        "-i".to_owned(),
        media.fs_path.clone(),
        "-map".to_owned(),
        "0:V:0".to_owned(),
    ]);
    if let Some(pos) = audio_pos {
        args.extend(["-map".to_owned(), format!("0:a:{pos}")]);
    }
    args.extend(["-sn", "-dn"].map(str::to_owned));
    match hw_kind {
        Some(HwKind::Vaapi) => args.extend([
            "-vf".to_owned(),
            format!("scale=-2:{target_height},format=nv12,hwupload"),
            "-c:v".to_owned(),
            "h264_vaapi".to_owned(),
            "-qp".to_owned(),
            "23".to_owned(),
        ]),
        Some(HwKind::Qsv) => args.extend([
            "-vf".to_owned(),
            format!("scale=-2:{target_height}"),
            "-c:v".to_owned(),
            "h264_qsv".to_owned(),
            "-pix_fmt".to_owned(),
            "nv12".to_owned(),
            "-preset".to_owned(),
            "veryfast".to_owned(),
            "-global_quality".to_owned(),
            "23".to_owned(),
        ]),
        Some(HwKind::Nvenc) => args.extend([
            "-vf".to_owned(),
            format!("scale=-2:{target_height}"),
            "-c:v".to_owned(),
            "h264_nvenc".to_owned(),
            "-pix_fmt".to_owned(),
            "yuv420p".to_owned(),
            "-preset".to_owned(),
            "p4".to_owned(),
            "-cq".to_owned(),
            "23".to_owned(),
        ]),
        None => args.extend([
            "-vf".to_owned(),
            format!("scale=-2:{target_height}"),
            "-c:v".to_owned(),
            "libx264".to_owned(),
            "-preset".to_owned(),
            "veryfast".to_owned(),
            "-crf".to_owned(),
            "23".to_owned(),
            "-pix_fmt".to_owned(),
            "yuv420p".to_owned(),
        ]),
    }
    if audio_pos.is_some() {
        args.extend(["-c:a", "aac", "-b:a", "192k", "-ac", "2"].map(str::to_owned));
    } else {
        args.push("-an".to_owned());
    }
    args.extend(
        [
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "-f",
            "mp4",
            "pipe:1",
        ]
        .map(str::to_owned),
    );

    let mut command = Command::new("ffmpeg");
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|err| {
        tracing::error!(error = %err, media_file_id, "spawn download transcode ffmpeg");
        AppError::new(
            ErrorCode::ServiceUnavailable,
            "failed to start download transcode",
        )
    })?;
    let Some(stdout) = child.stdout.take() else {
        return Err(AppError::internal("ffmpeg stdout unavailable"));
    };
    let stream = TranscodeDownloadStream {
        reader: ReaderStream::new(stdout),
        _child: child,
        _permit: permit,
    };
    let name = safe_download_name(path, true);
    let disp = HeaderValue::from_str(&format!("attachment; filename=\"{name}\""))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::OK;
    let resp_headers = response.headers_mut();
    resp_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    resp_headers.insert(header::CONTENT_DISPOSITION, disp);
    resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}
