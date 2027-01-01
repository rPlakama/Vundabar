//! MKV font attachment serving for ASS/SSA styling (`jassub`).
//!
//! Attachments are dumped by FFmpeg into `cache_dir/fonts` (never inside the
//! library root) and served with a normalized font MIME type, `nosniff` and a
//! private cache header.

use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use sqlx::Row;
use tokio_util::io::ReaderStream;
use vundabar_types::ApiKeyScope;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::extract::{
    attachment_extract_args, batch_attachment_extract_args, remove_tmp, run_ffmpeg,
};
use super::media::{self, MediaFileRow, parse_id_i64, parse_index_i32};
use super::singleflight::SingleFlight;

/// Upper bound on an embedded font attachment we are willing to serve.
const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;
const FONT_CACHE_CONTROL: &str = "private, max-age=3600";

/// Coalesces parallel cold-cache font requests (e.g. JASSUB fetching 20+
/// embedded MKV fonts at once) onto one single-pass `-t 0` FFmpeg dump.
static FONT_BATCH_FLIGHT: OnceLock<SingleFlight<i64, ()>> = OnceLock::new();

fn font_batch_flight() -> &'static SingleFlight<i64, ()> {
    FONT_BATCH_FLIGHT.get_or_init(SingleFlight::new)
}

/// Font attachment routes (mounted under `/api/v1`).
pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/fonts/{media_file_id}/{attachment_index}",
        get(get_font),
    )
}

pub(crate) fn sanitize_file_name(raw: &str) -> String {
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

pub(crate) fn normalize_font_mime(raw: &str) -> &'static str {
    match vundabar_metadata::base_mime(raw).as_str() {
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

async fn try_open_font(path: &FsPath) -> AppResult<Option<(tokio::fs::File, u64, Option<i64>)>> {
    let Some((file, len, mtime_ms)) = super::open_streamable_file(path).await.ok().flatten() else {
        return Ok(None);
    };
    if len > MAX_FONT_BYTES {
        return Err(AppError::validation("font attachment is too large"));
    }
    Ok(Some((file, len, mtime_ms)))
}

/// GET `/api/v1/watch/fonts/{media_file_id}/{attachment_index}` — raw MKV
/// attachment bytes (cached under `cache_dir/fonts`).
pub(crate) async fn get_font(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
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

    let (file, len, mtime_ms) = match try_open_font(&cache_path).await? {
        Some(triple) => triple,
        None => {
            // Batch-dump every missing attachment for this MKV in one `-t 0`
            // FFmpeg pass so parallel JASSUB font fetches share a single dump.
            if let Err(err) = ensure_fonts_extracted(&state, &media).await {
                tracing::debug!(
                    error = %err.message,
                    media_file_id,
                    attachment_index,
                    "batch font extraction fell back to single attachment"
                );
            }
            match try_open_font(&cache_path).await? {
                Some(triple) => triple,
                None => extract_attachment(&media, attachment_index, &dir, &cache_path).await?,
            }
        }
    };

    let content_type = normalize_font_mime(&mime_type);
    let etag = super::super::direct::weak_etag(len, mtime_ms);
    if let Some(response) =
        super::not_modified_if_match(&headers, etag.as_ref(), content_type, FONT_CACHE_CONTROL)
    {
        return Ok(response);
    }
    let content_length = HeaderValue::from_str(&len.to_string())
        .map_err(|_| AppError::internal("invalid content length"))?;
    let disposition = HeaderValue::from_str(&format!("inline; filename=\"{safe_name}\""))
        .unwrap_or_else(|_| HeaderValue::from_static("inline"));
    let mut response = Response::new(Body::from_stream(ReaderStream::with_capacity(
        file,
        super::super::stream_io::DEFAULT_STREAM_CHUNK_BYTES,
    )));
    *response.status_mut() = StatusCode::OK;
    let resp_headers = response.headers_mut();
    resp_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp_headers.insert(header::CONTENT_LENGTH, content_length);
    resp_headers.insert(header::CONTENT_DISPOSITION, disposition);
    if let Some(tag) = etag {
        resp_headers.insert(header::ETAG, tag);
    }
    resp_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(FONT_CACHE_CONTROL),
    );
    Ok(response)
}

/// Extract every uncached MKV font attachment for `media` in a single `-t 0`
/// FFmpeg pass, coalesced per `media_file_id` so concurrent font requests and
/// playback pre-warming share one subprocess.
pub(super) async fn ensure_fonts_extracted(
    state: &AppState,
    media: &MediaFileRow,
) -> AppResult<()> {
    let dir = state.config.cache_dir.join("fonts");
    let rows = sqlx::query(
        "SELECT attachment_index, file_name FROM watch_attachments WHERE media_file_id = ?1 ORDER BY attachment_index",
    )
    .bind(media.id)
    .fetch_all(state.db.library())
    .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut specs: Vec<(i32, PathBuf)> = Vec::with_capacity(rows.len());
    for row in rows {
        let attachment_index: i32 = row.try_get("attachment_index")?;
        let file_name: String = row.try_get("file_name")?;
        let safe_name = sanitize_file_name(&file_name);
        specs.push((
            attachment_index,
            dir.join(format!("{}-{attachment_index}-{safe_name}", media.id)),
        ));
    }
    if all_cached(&specs).await {
        return Ok(());
    }
    font_batch_flight()
        .run(media.id, || async {
            extract_missing_attachments_batch(media, &dir, &specs).await
        })
        .await
}

async fn all_cached(specs: &[(i32, PathBuf)]) -> bool {
    for (_, path) in specs {
        match tokio::fs::metadata(path).await {
            Ok(meta) if meta.is_file() && meta.len() > 0 => {}
            _ => return false,
        }
    }
    true
}

async fn extract_missing_attachments_batch(
    media: &MediaFileRow,
    dir: &FsPath,
    specs: &[(i32, PathBuf)],
) -> AppResult<()> {
    let mut missing: Vec<(i32, PathBuf, PathBuf)> = Vec::new();
    for (attachment_index, cache_path) in specs {
        let cached = tokio::fs::metadata(cache_path)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if cached {
            continue;
        }
        let tmp_path = super::temp_extract_path(dir, media.id, *attachment_index, "")?;
        missing.push((*attachment_index, tmp_path, cache_path.clone()));
    }
    if missing.is_empty() {
        return Ok(());
    }
    tokio::fs::create_dir_all(dir).await?;
    let tmp_strings: Vec<(i32, String)> = missing
        .iter()
        .map(|(idx, tmp, _)| (*idx, tmp.to_string_lossy().into_owned()))
        .collect();
    let arg_refs: Vec<(i32, &str)> = tmp_strings
        .iter()
        .map(|(idx, tmp)| (*idx, tmp.as_str()))
        .collect();
    let args = batch_attachment_extract_args(&arg_refs, &media.fs_path);
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            for (_, tmp, _) in &missing {
                remove_tmp(tmp).await;
            }
            return Err(err);
        }
    };
    if !outcome.success {
        for (_, tmp, _) in &missing {
            remove_tmp(tmp).await;
        }
        tracing::warn!(
            media_file_id = media.id,
            count = missing.len(),
            log = %outcome.stderr,
            "batch font attachment extraction failed"
        );
        return Err(AppError::internal("failed to extract font attachments"));
    }
    for (_, tmp, cache_path) in &missing {
        let non_empty = tokio::fs::metadata(tmp)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if !non_empty {
            remove_tmp(tmp).await;
            continue;
        }
        if let Err(err) = tokio::fs::rename(tmp, cache_path).await {
            remove_tmp(tmp).await;
            tracing::warn!(
                error = %err,
                media_file_id = media.id,
                path = %cache_path.display(),
                "cache batch-extracted font attachment"
            );
        }
    }
    Ok(())
}

async fn extract_attachment(
    media: &MediaFileRow,
    attachment_index: i32,
    dir: &FsPath,
    cache_path: &FsPath,
) -> AppResult<(tokio::fs::File, u64, Option<i64>)> {
    tokio::fs::create_dir_all(dir).await?;
    let tmp_path = super::temp_extract_path(dir, media.id, attachment_index, "")?;
    let tmp_string = tmp_path.to_string_lossy();
    let args = attachment_extract_args(attachment_index, &tmp_string, &media.fs_path);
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
    let file = match tokio::fs::File::open(&tmp_path).await {
        Ok(file) => file,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(error = %err, media_file_id = media.id, attachment_index, "open extracted font attachment");
            return Err(AppError::internal("failed to extract font attachment"));
        }
    };
    let meta = match file.metadata().await {
        Ok(meta) if meta.is_file() && meta.len() > 0 && meta.len() <= MAX_FONT_BYTES => meta,
        Ok(meta) if meta.len() > MAX_FONT_BYTES => {
            remove_tmp(&tmp_path).await;
            return Err(AppError::validation("font attachment is too large"));
        }
        _ => {
            remove_tmp(&tmp_path).await;
            tracing::error!(
                media_file_id = media.id,
                attachment_index,
                "font attachment extraction produced no data"
            );
            return Err(AppError::internal("failed to extract font attachment"));
        }
    };
    if let Err(err) = tokio::fs::rename(&tmp_path, cache_path).await {
        remove_tmp(&tmp_path).await;
        tracing::error!(error = %err, media_file_id = media.id, attachment_index, "cache extracted font attachment");
        return Err(AppError::internal("failed to cache font attachment"));
    }
    Ok((file, meta.len(), crate::db::file_mtime_ms(&meta)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_file_names_are_stripped_to_safe_basenames() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\Font.ttf"), "Font.ttf");
        assert_eq!(
            sanitize_file_name("My Font (Bold).ttf"),
            "My_Font__Bold_.ttf"
        );
        assert_eq!(sanitize_file_name(".."), "attachment.bin");
        assert_eq!(sanitize_file_name(""), "attachment.bin");
        let long = "a".repeat(100);
        assert_eq!(sanitize_file_name(&long).len(), 64);
    }

    #[test]
    fn font_mime_types_are_normalized() {
        assert_eq!(normalize_font_mime("font/ttf"), "font/ttf");
        assert_eq!(
            normalize_font_mime("Application/X-Truetype-Font; charset=binary"),
            "font/ttf"
        );
        assert_eq!(normalize_font_mime("font/otf"), "font/otf");
        assert_eq!(
            normalize_font_mime("application/vnd.ms-opentype"),
            "font/otf"
        );
        assert_eq!(normalize_font_mime("font/woff2"), "font/woff2");
        assert_eq!(
            normalize_font_mime("text/plain"),
            "application/octet-stream"
        );
    }
}
