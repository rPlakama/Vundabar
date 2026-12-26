//! MKV font attachment serving for ASS/SSA styling (`jassub`).
//!
//! Attachments are dumped by FFmpeg into `cache_dir/fonts` (never inside the
//! library root) and served with a normalized font MIME type, `nosniff` and a
//! private cache header.

use std::path::Path as FsPath;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use sqlx::Row;
use vundabar_types::ApiKeyScope;

use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::extract::{attachment_extract_args, remove_tmp, run_ffmpeg};
use super::media::{self, MediaFileRow, parse_id_i64, parse_index_i32};

/// Font attachment routes (mounted under `/api/v1`).
pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/fonts/{media_file_id}/{attachment_index}",
        get(get_font),
    )
}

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
