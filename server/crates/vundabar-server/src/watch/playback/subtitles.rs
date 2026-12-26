//! Embedded/external subtitle extraction (WebVTT) and MKV font attachment
//! extraction, both cached outside library roots and ACL-checked through the
//! owning Watch item.

use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use sqlx::Row;
use vundabar_types::{ApiKeyScope, ErrorCode};

use crate::auth::acl::LibraryRow;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::external::{SubtitleTrack, collect_subtitle_tracks};
use super::media::{self, MediaFileRow, load_streams, parse_id_i64, parse_index_i32};

/// Upper bound on a subtitle file we are willing to read/convert.
const MAX_SUBTITLE_BYTES: u64 = 8 * 1024 * 1024;
/// Bound on one ffmpeg extraction/conversion invocation.
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(20);

/// Subtitle + font attachment routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/watch/subtitles/{media_file_id}/{stream_index}",
            get(get_subtitle),
        )
        .route(
            "/api/v1/watch/fonts/{media_file_id}/{attachment_index}",
            get(get_font),
        )
}

struct FfmpegOutcome {
    success: bool,
    stderr: String,
}

async fn remove_tmp(path: &FsPath) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::debug!(error = %err, "remove temporary extraction file"),
    }
}

/// Run ffmpeg with bounded time and no stdin; maps a missing binary to a typed
/// 503 and never leaks stderr to clients.
async fn run_ffmpeg(args: &[String]) -> AppResult<FfmpegOutcome> {
    let mut command = tokio::process::Command::new(super::ffmpeg::ffmpeg_bin());
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::new(
                ErrorCode::ServiceUnavailable,
                "ffmpeg is not available on this server",
            )
            .with_details(serde_json::json!({ "missing": "ffmpeg", "state": "unavailable" })));
        }
        Err(err) => {
            tracing::error!(error = %err, "spawn ffmpeg");
            return Err(AppError::internal("failed to run media extraction"));
        }
    };
    match tokio::time::timeout(FFMPEG_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => Ok(FfmpegOutcome {
            success: output.status.success(),
            stderr: String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(400)
                .collect(),
        }),
        Ok(Err(err)) => {
            tracing::error!(error = %err, "wait for ffmpeg");
            Err(AppError::internal("failed to run media extraction"))
        }
        Err(_) => Err(AppError::new(
            ErrorCode::ServiceUnavailable,
            "media extraction timed out; retry shortly",
        )
        .with_details(serde_json::json!({ "retry_after_ms": 1000, "state": "timeout" }))),
    }
}

// ---------------------------------------------------------------------------
// Subtitles
// ---------------------------------------------------------------------------

fn vtt_response(text: String) -> Response {
    let mut response = Response::new(Body::from(text));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/vtt; charset=utf-8"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    response
}

fn subtitle_cache_path(state: &AppState, media_file_id: i64, stream_index: i32) -> PathBuf {
    state
        .config
        .cache_dir
        .join("subtitles")
        .join(format!("{media_file_id}-{stream_index}.vtt"))
}

#[derive(Debug, Default, Deserialize)]
struct SubtitleQuery {
    #[serde(default)]
    format: Option<String>,
}

fn raw_subtitle_spec(codec: &str) -> (&'static str, &'static str, &'static str) {
    match codec.trim().to_ascii_lowercase().as_str() {
        "ass" | "ssa" => ("ass", "ass", "text/x-ssa; charset=utf-8"),
        "subrip" | "srt" => ("srt", "srt", "application/x-subrip; charset=utf-8"),
        "webvtt" | "vtt" => ("vtt", "webvtt", "text/vtt; charset=utf-8"),
        "hdmv_pgs_subtitle" | "pgs" | "pgssub" | "hdmv_pgs" => {
            ("sup", "sup", "application/octet-stream")
        }
        _ => ("srt", "srt", "text/plain; charset=utf-8"),
    }
}

fn raw_response(bytes: Vec<u8>, content_type: &'static str) -> Response {
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    response
}

/// GET `/api/v1/watch/subtitles/{media_file_id}/{stream_index}` — WebVTT by
/// default, or unmodified raw subtitle bytes when `?format=raw` is passed.
async fn get_subtitle(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    AxumPath((raw_media, raw_index)): AxumPath<(String, String)>,
    Query(query): Query<SubtitleQuery>,
) -> AppResult<Response> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let media_file_id = parse_id_i64(&raw_media, "media file")?;
    let stream_index = parse_index_i32(&raw_index, "subtitle stream")?;
    let media = media::load_media_file(&state.db, media_file_id).await?;
    let (_item, library) = require_item_access(&state.db, &auth, media.item_id).await?;

    let media_path = PathBuf::from(&media.fs_path);
    let streams = load_streams(&state.db, media.id).await?;
    let tracks = collect_subtitle_tracks(&streams, &media_path).await;
    let Some(track) = tracks.into_iter().find(|track| track.index == stream_index) else {
        return Err(AppError::not_found("subtitle track not found"));
    };
    if query
        .format
        .as_deref()
        .is_some_and(|fmt| fmt.eq_ignore_ascii_case("raw"))
    {
        let (bytes, mime) = resolve_subtitle_raw(&state, &media, &library, &track).await?;
        return Ok(raw_response(bytes, mime));
    }
    let vtt = resolve_subtitle_vtt(&state, &media, &library, &track).await?;
    Ok(vtt_response(vtt))
}

async fn resolve_subtitle_raw(
    state: &AppState,
    media: &MediaFileRow,
    library: &LibraryRow,
    track: &SubtitleTrack,
) -> AppResult<(Vec<u8>, &'static str)> {
    let (ext, fmt, mime) = raw_subtitle_spec(&track.codec);
    if track.is_external {
        let Some(raw_path) = track.path.as_deref() else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        let path = verify_within_library(raw_path, library).await?;
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|_| AppError::not_found("subtitle file is not available"))?;
        if !metadata.is_file() {
            return Err(AppError::not_found("subtitle file is not available"));
        }
        if metadata.len() > MAX_SUBTITLE_BYTES {
            return Err(AppError::validation("subtitle file is too large"));
        }
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|_| AppError::internal("failed to read subtitle file"))?;
        return Ok((bytes, mime));
    }
    let dir = state.config.cache_dir.join("subtitles");
    let cache_path = dir.join(format!("{}-{}.raw.{ext}", media.id, track.index));
    if let Ok(bytes) = tokio::fs::read(&cache_path).await
        && !bytes.is_empty()
    {
        return Ok((bytes, mime));
    }
    tokio::fs::create_dir_all(&dir).await?;
    let tmp_path = dir.join(format!(
        ".{}-{}.raw.{}.tmp",
        media.id,
        track.index,
        crate::auth::password::random_token(4)?
    ));
    let args = vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-nostdin".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        media.fs_path.clone(),
        "-map".to_owned(),
        format!("0:{}", track.index),
        "-c:s".to_owned(),
        "copy".to_owned(),
        "-f".to_owned(),
        fmt.to_owned(),
        tmp_path.to_string_lossy().into_owned(),
    ];
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            return Err(err);
        }
    };
    if !outcome.success {
        remove_tmp(&tmp_path).await;
        return Err(AppError::internal("failed to extract raw subtitle track"));
    }
    let bytes = tokio::fs::read(&tmp_path)
        .await
        .map_err(|_| AppError::internal("failed to read extracted subtitle track"))?;
    let _ = tokio::fs::rename(&tmp_path, &cache_path).await;
    Ok((bytes, mime))
}

async fn resolve_subtitle_vtt(
    state: &AppState,
    media: &MediaFileRow,
    library: &LibraryRow,
    track: &SubtitleTrack,
) -> AppResult<String> {
    if track.is_external {
        let Some(raw_path) = track.path.as_deref() else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        let path = verify_within_library(raw_path, library).await?;
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|_| AppError::not_found("subtitle file is not available"))?;
        if !metadata.is_file() {
            return Err(AppError::not_found("subtitle file is not available"));
        }
        if metadata.len() > MAX_SUBTITLE_BYTES {
            return Err(AppError::validation("subtitle file is too large"));
        }
        let codec = track.codec.to_ascii_lowercase();
        let is_webvtt = matches!(codec.as_str(), "webvtt" | "vtt")
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vtt"));
        if is_webvtt {
            let raw = tokio::fs::read_to_string(&path).await.map_err(|err| {
                tracing::error!(error = %err, media_file_id = media.id, "read external WebVTT");
                AppError::internal("failed to read subtitle file")
            })?;
            return sanitize_webvtt(&raw)
                .ok_or_else(|| AppError::validation("subtitle file is not valid WebVTT"));
        }
        let cache_path = subtitle_cache_path(state, media.id, track.index);
        return cached_convert_vtt(state, media.id, track, &cache_path, &path, None).await;
    }

    let media_path = FsPath::new(&media.fs_path);
    let cache_path = subtitle_cache_path(state, media.id, track.index);
    cached_convert_vtt(
        state,
        media.id,
        track,
        &cache_path,
        media_path,
        Some(track.index),
    )
    .await
}

/// External subtitle files must resolve inside the owning library root.
async fn verify_within_library(path: &FsPath, library: &LibraryRow) -> AppResult<PathBuf> {
    let canonical = tokio::fs::canonicalize(path)
        .await
        .map_err(|_| AppError::not_found("subtitle file is not available"))?;
    let root = tokio::fs::canonicalize(FsPath::new(&library.root_path))
        .await
        .map_err(|_| AppError::not_found("subtitle file is not available"))?;
    if !canonical.starts_with(&root) {
        return Err(AppError::not_found("subtitle file is not available"));
    }
    Ok(canonical)
}

async fn read_cached_subtitle(
    state: &AppState,
    media_file_id: i64,
    stream_index: i32,
    fallback_path: &FsPath,
) -> AppResult<Option<String>> {
    let row = sqlx::query(
        "SELECT cache_path, format FROM subtitle_cache WHERE media_file_id = ?1 AND stream_index = ?2",
    )
    .bind(media_file_id)
    .bind(stream_index)
    .fetch_optional(state.db.media())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let format: String = row.try_get("format")?;
    if format != "vtt" {
        return Ok(None);
    }
    let stored: String = row.try_get("cache_path")?;
    let path = if stored.is_empty() {
        fallback_path.to_path_buf()
    } else {
        PathBuf::from(stored)
    };
    let Ok(raw) = tokio::fs::read_to_string(&path).await else {
        return Ok(None);
    };
    Ok(sanitize_webvtt(&raw))
}

async fn upsert_subtitle_cache(
    state: &AppState,
    media_file_id: i64,
    stream_index: i32,
    codec: &str,
    cache_path: &FsPath,
) -> AppResult<()> {
    let stored = cache_path.to_string_lossy().into_owned();
    sqlx::query(
        "INSERT INTO subtitle_cache (media_file_id, stream_index, codec, cache_path, format, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'vtt', ?5)
         ON CONFLICT(media_file_id, stream_index) DO UPDATE SET
            codec = excluded.codec,
            cache_path = excluded.cache_path,
            format = 'vtt',
            updated_at = excluded.updated_at",
    )
    .bind(media_file_id)
    .bind(stream_index)
    .bind(codec)
    .bind(stored)
    .bind(crate::db::now_ms())
    .execute(state.db.media())
    .await?;
    Ok(())
}

async fn cached_convert_vtt(
    state: &AppState,
    media_file_id: i64,
    track: &SubtitleTrack,
    cache_path: &FsPath,
    input: &FsPath,
    embedded_stream: Option<i32>,
) -> AppResult<String> {
    if let Some(vtt) = read_cached_subtitle(state, media_file_id, track.index, cache_path).await? {
        return Ok(vtt);
    }
    let cache_dir = cache_path
        .parent()
        .ok_or_else(|| AppError::internal("invalid subtitle cache path"))?;
    tokio::fs::create_dir_all(cache_dir).await?;

    let tmp_path = cache_dir.join(format!(
        ".{media_file_id}-{}.{}.tmp",
        track.index,
        crate::auth::password::random_token(4)?
    ));
    let input_string = input.to_string_lossy().into_owned();
    let mut args: Vec<String> =
        Vec::from(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].map(str::to_owned));
    if let Some(stream_index) = embedded_stream {
        args.extend([
            "-i".to_owned(),
            input_string,
            "-map".to_owned(),
            format!("0:{stream_index}"),
        ]);
    } else {
        args.extend(["-i".to_owned(), input_string]);
    }
    args.extend(["-c:s", "webvtt", "-f", "webvtt"].map(str::to_owned));
    args.push(tmp_path.to_string_lossy().into_owned());

    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            return Err(err);
        }
    };
    if !outcome.success {
        remove_tmp(&tmp_path).await;
        tracing::error!(media_file_id, stream_index = track.index, log = %outcome.stderr, "subtitle extraction failed");
        return Err(AppError::internal("failed to extract subtitle track"));
    }
    let raw = match tokio::fs::read_to_string(&tmp_path).await {
        Ok(raw) => raw,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(error = %err, media_file_id, stream_index = track.index, "read extracted subtitle");
            return Err(AppError::internal("failed to extract subtitle track"));
        }
    };
    let Some(sanitized) = sanitize_webvtt(&raw) else {
        remove_tmp(&tmp_path).await;
        tracing::error!(
            media_file_id,
            stream_index = track.index,
            "extracted subtitle was not WebVTT"
        );
        return Err(AppError::internal(
            "subtitle extraction produced invalid WebVTT",
        ));
    };
    if let Err(err) = tokio::fs::write(&tmp_path, sanitized.as_bytes()).await {
        remove_tmp(&tmp_path).await;
        tracing::error!(error = %err, "write extracted subtitle");
        return Err(AppError::internal("failed to extract subtitle track"));
    }
    if let Err(err) = tokio::fs::rename(&tmp_path, cache_path).await {
        remove_tmp(&tmp_path).await;
        tracing::error!(error = %err, "cache extracted subtitle");
        return Err(AppError::internal("failed to cache subtitle track"));
    }
    if let Err(err) =
        upsert_subtitle_cache(state, media_file_id, track.index, &track.codec, cache_path).await
    {
        tracing::warn!(error = %err, media_file_id, stream_index = track.index, "record subtitle cache row");
    }
    Ok(sanitized)
}

/// Validate a WebVTT document and strip unsafe markup from cue text. Only the
/// WebVTT subset browsers understand (`b`, `i`, `u`, `ruby`, `rt`, `c`, `v`,
/// `lang`, timestamp tags) survives; `<script>` blocks and any tag carrying
/// `on*`-style attributes are removed.
fn sanitize_webvtt(raw: &str) -> Option<String> {
    let text = raw
        .strip_prefix('\u{feff}')
        .unwrap_or(raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let first_line = text.lines().next().unwrap_or_default().trim_end();
    if !(first_line == "WEBVTT"
        || first_line.starts_with("WEBVTT ")
        || first_line.starts_with("WEBVTT\t"))
    {
        return None;
    }
    let stripped = strip_script_blocks(&text);
    let mut out = String::with_capacity(stripped.len());
    let mut cursor = 0usize;
    while cursor < stripped.len() {
        let Some(relative) = stripped[cursor..].find('<') else {
            out.push_str(&stripped[cursor..]);
            break;
        };
        let start = cursor + relative;
        out.push_str(&stripped[cursor..start]);
        let rest = &stripped[start + 1..];
        let Some(close) = rest.find('>') else {
            out.push_str("&lt;");
            cursor = start + 1;
            continue;
        };
        let inner = &rest[..close];
        // Tags never span lines in WebVTT; a '<' whose next '>' is on another
        // line is literal text.
        if inner.contains('\n') {
            out.push_str("&lt;");
            cursor = start + 1;
            continue;
        }
        if let Some(tag) = normalize_vtt_tag(inner) {
            out.push_str(&tag);
        }
        cursor = start + 1 + close + 1;
    }
    Some(out)
}

/// Remove `<script ...>...</script>` blocks (case-insensitive).
fn strip_script_blocks(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while let Some(relative) = lower[cursor..].find("<script") {
        let start = cursor + relative;
        out.push_str(&text[cursor..start]);
        let after_open = start + "<script".len();
        if let Some(end_relative) = lower[after_open..].find("</script>") {
            cursor = after_open + end_relative + "</script>".len();
        } else {
            cursor = text.len();
            break;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Normalize one WebVTT cue tag. Only the safe subset survives, and attributes
/// are dropped: `b`/`i`/`u`/`ruby`/`rt` keep their name only, `c` keeps valid
/// `.class` selectors, `v`/`lang` keep `.class` or plain annotation text
/// (never `on*=` style attributes), and timestamp tags pass through.
fn normalize_vtt_tag(inner: &str) -> Option<String> {
    let inner = inner.trim();
    if inner.is_empty() {
        return None;
    }
    if inner.contains(':')
        && inner
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b':' || byte == b'.')
    {
        return Some(format!("<{inner}>"));
    }
    let closing = inner.starts_with('/');
    let body = inner.strip_prefix('/').unwrap_or(inner).trim_start();
    let name_end = body
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(body.len());
    let name = body[..name_end].to_ascii_lowercase();
    let suffix = &body[name_end..];
    match name.as_str() {
        "b" | "i" | "u" | "ruby" | "rt" => {
            if closing {
                Some(format!("</{name}>"))
            } else {
                Some(format!("<{name}>"))
            }
        }
        "c" => {
            if closing {
                Some("</c>".to_owned())
            } else {
                valid_class_suffix(suffix).map(|classes| format!("<c{classes}>"))
            }
        }
        "v" | "lang" => {
            if closing {
                Some(format!("</{name}>"))
            } else if suffix.is_empty() {
                Some(format!("<{name}>"))
            } else if let Some(classes) = valid_class_suffix(suffix) {
                Some(format!("<{name}{classes}>"))
            } else if suffix.starts_with(' ') || suffix.starts_with('\t') {
                let annotation: String = suffix
                    .chars()
                    .filter(|ch| !matches!(ch, '=' | '<' | '>' | '`'))
                    .collect();
                Some(format!("<{name}{annotation}>"))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// `.class.class` suffix accepted on `c`/`v`/`lang` tags.
fn valid_class_suffix(suffix: &str) -> Option<String> {
    let classes = suffix.strip_prefix('.')?;
    if classes.is_empty() {
        return None;
    }
    if classes
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        Some(suffix.to_owned())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Font attachments
// ---------------------------------------------------------------------------

fn sanitize_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mapped: String = base
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed: String = mapped.trim_matches('.').chars().take(64).collect();
    if trimmed.is_empty() {
        "attachment.bin".to_owned()
    } else {
        trimmed
    }
}

fn normalize_font_mime(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    let base = lower.split(';').next().unwrap_or_default().trim();
    match base {
        "font/ttf" | "application/x-font-ttf" | "application/x-truetype-font" => "font/ttf",
        "font/otf"
        | "application/x-font-otf"
        | "application/font-sfnt"
        | "application/vnd.ms-opentype" => "font/otf",
        "font/woff" => "font/woff",
        "font/woff2" => "font/woff2",
        "font/collection" => "font/collection",
        _ => "application/octet-stream",
    }
}

/// GET `/api/v1/watch/fonts/{media_file_id}/{attachment_index}` — raw MKV
/// attachment bytes (cached under `cache_dir/fonts`).
async fn get_font(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    AxumPath((raw_media, raw_attachment)): AxumPath<(String, String)>,
) -> AppResult<Response> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let media_file_id = parse_id_i64(&raw_media, "media file")?;
    let attachment_index = parse_index_i32(&raw_attachment, "font attachment")?;
    let media = media::load_media_file(&state.db, media_file_id).await?;
    let (_item, _library) = require_item_access(&state.db, &auth, media.item_id).await?;

    let row = sqlx::query(
        "SELECT file_name, mime_type FROM watch_attachments WHERE media_file_id = ?1 AND attachment_index = ?2",
    )
    .bind(media_file_id)
    .bind(attachment_index)
    .fetch_optional(state.db.library())
    .await?;
    let Some(row) = row else {
        return Err(AppError::not_found("font attachment not found"));
    };
    let file_name: String = row.try_get("file_name")?;
    let mime_type: String = row.try_get("mime_type")?;
    let safe_name = sanitize_file_name(&file_name);
    let dir = state.config.cache_dir.join("fonts");
    let cache_path = dir.join(format!("{media_file_id}-{attachment_index}-{safe_name}"));

    let bytes = match tokio::fs::read(&cache_path).await {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => extract_attachment(&media, attachment_index, &dir, &cache_path).await?,
    };

    let content_type = normalize_font_mime(&mime_type);
    let content_length = HeaderValue::from_str(&bytes.len().to_string())
        .map_err(|_| AppError::internal("invalid content length"))?;
    let disposition = HeaderValue::from_str(&format!("inline; filename=\"{safe_name}\""))
        .unwrap_or_else(|_| HeaderValue::from_static("inline"));
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CONTENT_LENGTH, content_length);
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

async fn extract_attachment(
    media: &MediaFileRow,
    attachment_index: i32,
    dir: &FsPath,
    cache_path: &FsPath,
) -> AppResult<Vec<u8>> {
    tokio::fs::create_dir_all(dir).await?;
    let tmp_path = dir.join(format!(
        ".{}-{}.{}.tmp",
        media.id,
        attachment_index,
        crate::auth::password::random_token(4)?
    ));
    let tmp_string = tmp_path.to_string_lossy().into_owned();
    let args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-nostdin".to_owned(),
        "-y".to_owned(),
        format!("-dump_attachment:t:{attachment_index}"),
        tmp_string,
        "-i".to_owned(),
        media.fs_path.clone(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            return Err(err);
        }
    };
    if !outcome.success {
        remove_tmp(&tmp_path).await;
        tracing::error!(media_file_id = media.id, attachment_index, log = %outcome.stderr, "font attachment extraction failed");
        return Err(AppError::internal("failed to extract font attachment"));
    }
    let bytes = match tokio::fs::read(&tmp_path).await {
        Ok(bytes) if !bytes.is_empty() => bytes,
        Ok(_) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(
                media_file_id = media.id,
                attachment_index,
                "font attachment extraction produced no data"
            );
            return Err(AppError::internal("failed to extract font attachment"));
        }
        Err(err) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(error = %err, media_file_id = media.id, attachment_index, "read extracted font attachment");
            return Err(AppError::internal("failed to extract font attachment"));
        }
    };
    if let Err(err) = tokio::fs::rename(&tmp_path, cache_path).await {
        remove_tmp(&tmp_path).await;
        tracing::error!(error = %err, media_file_id = media.id, attachment_index, "cache extracted font attachment");
        return Err(AppError::internal("failed to cache font attachment"));
    }
    Ok(bytes)
}
