//! Listen cover artwork: embedded FLAC/MP3 cover extraction + sibling
//! `cover.*`/`folder.*` fallback, M3 palette extraction, the rebuildable
//! `media.db:artwork_cache` / `palette_cache` rows and the ACL-gated
//! `GET /api/v1/listen/artwork/albums/{id}/cover` route.
//!
//! Cache files live strictly under `<cache_dir>/artwork/listen/` (never inside
//! a library root). Cover bytes are sniffed as raster images only (SVG/HTML or
//! unknown payloads are never cached or served). The scanner never writes to
//! media files: it only opens them read-only to pull the cover payload.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use sqlx::Row;
use vundabar_metadata::{is_raster_image_mime, sniff_image_mime};

use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::response::{
    ARTWORK_CACHE, ARTWORK_VERSIONED_CACHE, binary_response, etag_for, etag_from_hash,
    etag_matches, read_confined_artwork_bytes,
};
use crate::state::AppState;

use super::access::require_album_access;

/// Maximum embedded/sibling cover payload accepted (matches the Read cap).
const MAX_COVER_BYTES: u64 = 32 * 1024 * 1024;
/// Sibling cover file stems checked inside an album directory.
const SIBLING_COVER_STEMS: &[&str] = &["cover", "folder", "front", "album", "artwork"];
/// Raster extensions accepted for sibling cover files.
const COVER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

// ---------------------------------------------------------------------------
// Route
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
pub(crate) struct CoverQuery {
    #[serde(default)]
    v: Option<String>,
}

/// Artwork route (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/listen/artwork/albums/{id}/cover",
        get(get_album_cover),
    )
}

/// `GET /api/v1/listen/artwork/albums/{id}/cover` — ACL-checked cover bytes
/// with a strong ETag (`If-None-Match` → 304) and cache headers.
async fn get_album_cover(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    AxumPath(raw_id): AxumPath<String>,
    Query(query): Query<CoverQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let album_id = crate::http::extract::parse_id_i64(&raw_id, "album")?;
    let (album, _library) = require_album_access(&state.db, &auth, album_id).await?;
    let versioned = query.v.as_deref().is_some_and(|v| !v.trim().is_empty());
    cover_response(&state, album.id, &headers, versioned)
        .await?
        .ok_or_else(|| AppError::not_found("cover art not found"))
}

/// Build the cover response for one album without any ACL check (callers must
/// have authorized the album). Returns `None` when no cached cover row exists.
/// Used by both the JSON artwork route and Subsonic `getCoverArt`.
pub(crate) async fn cover_response(
    state: &Arc<AppState>,
    album_id: i64,
    headers: &HeaderMap,
    versioned: bool,
) -> AppResult<Option<Response>> {
    let row = sqlx::query(
        "SELECT content_hash, mime_type, cache_path, source_path FROM artwork_cache
         WHERE space = 'listen' AND entry_kind = 'listen_album' AND kind = 'cover' AND entry_id = ?1",
    )
    .bind(album_id)
    .fetch_optional(state.db.media())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let content_hash: String = row.try_get("content_hash")?;
    let mime_type: String = row.try_get("mime_type")?;
    let cache_path: String = row.try_get("cache_path")?;
    let source_path: String = row.try_get("source_path")?;
    if !is_raster_image_mime(&mime_type) {
        return Ok(None);
    }
    let cache_control = if versioned {
        ARTWORK_VERSIONED_CACHE
    } else {
        ARTWORK_CACHE
    };
    let etag = if content_hash.len() == 64 {
        etag_from_hash(&content_hash)
    } else {
        etag_for(content_hash.as_bytes())
    };
    if etag_matches(headers, &etag) {
        return Ok(Some(binary_response(
            headers,
            Vec::new(),
            &mime_type,
            cache_control,
            Some(&etag),
        )));
    }
    let library_root = library_root_for_album(state, album_id).await?;
    let Some(bytes) = read_confined_artwork_bytes(
        &state.config.cache_dir,
        &cache_path,
        &source_path,
        library_root.as_deref(),
        MAX_COVER_BYTES,
    )
    .await
    else {
        return Ok(None);
    };
    Ok(Some(binary_response(
        headers,
        bytes,
        &mime_type,
        cache_control,
        Some(&etag),
    )))
}

/// Library root for an album (confined fallback read of a sibling cover).
async fn library_root_for_album(
    state: &AppState,
    album_id: i64,
) -> AppResult<Option<std::path::PathBuf>> {
    let root: Option<String> = sqlx::query_scalar(
        "SELECT l.root_path FROM listen_albums a JOIN libraries l ON l.id = a.library_id WHERE a.id = ?1",
    )
    .bind(album_id)
    .fetch_optional(state.db.library_ro())
    .await?;
    Ok(root.map(std::path::PathBuf::from))
}

// ---------------------------------------------------------------------------
// Scanner-side extraction and persistence
// ---------------------------------------------------------------------------

/// One album candidate for cover extraction, built by the scanner from the
/// first audio file (embedded cover offsets or sibling image fallback).
#[derive(Debug, Clone)]
pub(crate) struct AlbumCoverSource {
    pub album_id: i64,
    pub audio_path: PathBuf,
    pub container: String,
    pub cover_offset: Option<u64>,
    pub cover_len: Option<u64>,
    pub album_dir: PathBuf,
}

/// Prepared cover ready to persist (cache file already written, palette
/// computed).
#[derive(Debug, Clone)]
pub(crate) struct PreparedAlbumCover {
    pub album_id: i64,
    pub content_hash: String,
    pub mime_type: String,
    pub width: i64,
    pub height: i64,
    pub palette_seed: Option<i64>,
    pub seed_argb: Option<i64>,
    pub source_hex: Option<String>,
    pub scheme_json: Option<String>,
    pub cache_path: String,
    pub source_path: String,
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Extract the image payload from a FLAC `PICTURE` block payload.
fn parse_flac_picture(payload: &[u8]) -> Option<Vec<u8>> {
    let mime_len = usize::try_from(be_u32(payload, 4)?).ok()?;
    let mime_end = 8usize.checked_add(mime_len)?;
    // Layout: type(4), mime_len(4), mime, desc_len(4), desc, width/height/depth/colors(16), data_len(4), data.
    let desc_len = usize::try_from(be_u32(payload, mime_end)?).ok()?;
    let desc_end = mime_end.checked_add(4)?.checked_add(desc_len)?;
    // width(4) + height(4) + depth(4) + colors(4) + data_len(4)
    let data_len_pos = desc_end.checked_add(16)?;
    let data_len = usize::try_from(be_u32(payload, data_len_pos)?).ok()?;
    let data_start = data_len_pos.checked_add(4)?;
    let data_end = data_start.checked_add(data_len)?;
    let data = payload.get(data_start..data_end)?;
    (data.len() <= usize::try_from(MAX_COVER_BYTES).unwrap_or(usize::MAX)).then(|| data.to_vec())
}

/// Extract the image payload from an ID3v2 `APIC` frame payload.
fn parse_id3_apic(payload: &[u8]) -> Option<Vec<u8>> {
    let encoding = *payload.first()?;
    let mime_start = 1usize;
    let mime_end = mime_start + payload.get(mime_start..)?.iter().position(|&b| b == 0)?;
    // Skip MIME, NUL terminator, picture type byte.
    let mut pos = mime_end.checked_add(1)?.checked_add(1)?;
    if encoding == 1 || encoding == 2 {
        // UTF-16 description terminated by two NUL bytes (2-byte aligned).
        loop {
            let window = payload.get(pos..pos.checked_add(2)?)?;
            pos = pos.checked_add(2)?;
            if window == [0, 0] {
                break;
            }
        }
    } else {
        let rest = payload.get(pos..)?;
        pos = pos.checked_add(rest.iter().position(|&b| b == 0)? + 1)?;
    }
    let data = payload.get(pos..)?;
    (!data.is_empty() && data.len() <= usize::try_from(MAX_COVER_BYTES).unwrap_or(usize::MAX))
        .then(|| data.to_vec())
}

/// Read the embedded cover payload described by `(cover_offset, cover_len)`.
fn read_embedded_cover(
    audio_path: &Path,
    container: &str,
    cover_offset: Option<u64>,
    cover_len: Option<u64>,
) -> Option<Vec<u8>> {
    let offset = cover_offset?;
    let len = cover_len.filter(|len| *len > 0)?;
    let file = std::fs::File::open(audio_path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if offset >= file_len {
        return None;
    }
    let take = len
        .min(file_len - offset)
        .min(MAX_COVER_BYTES.saturating_add(1024 * 1024));
    let take = usize::try_from(take).ok()?;
    if take == 0 {
        return None;
    }
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = file;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut payload = vec![0u8; take];
    file.read_exact(&mut payload).ok()?;
    match container {
        "flac" => parse_flac_picture(&payload),
        "mp3" => parse_id3_apic(&payload),
        _ => None,
    }
}

/// Find the preferred sibling cover image in an album directory.
fn find_sibling_cover(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut matches: Vec<(usize, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !COVER_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let Some(priority) = SIBLING_COVER_STEMS.iter().position(|s| *s == stem) else {
            continue;
        };
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        matches.push((priority, name, path));
    }
    matches.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    matches.into_iter().next().map(|(_, _, path)| path)
}

fn extension_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        "image/avif" => "avif",
        _ => "img",
    }
}

fn compute_palette(bytes: &[u8]) -> Option<(i64, i64, i64, String, String)> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return None;
    }
    let thumb = image.thumbnail(256, 256).into_rgba8();
    let seed = vundabar_theme::dominant_seed_rgba(thumb.width(), thumb.height(), thumb.as_raw())?;
    let scheme = vundabar_theme::palette_for_seed(seed);
    let scheme_json = serde_json::to_string(&scheme).ok()?;
    Some((
        i64::from(width),
        i64::from(height),
        i64::from(seed),
        scheme_json,
        scheme.source_hex.clone(),
    ))
}

/// Hash, validate, cache and palette one cover image (blocking; never fails a
/// scan). Returns `None` for non-raster or unreadable payloads.
pub(crate) fn prepare_cover_bytes(
    cache_dir: &Path,
    album_id: i64,
    bytes: &[u8],
    source_path: String,
) -> Option<PreparedAlbumCover> {
    if bytes.is_empty() || u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_COVER_BYTES {
        return None;
    }
    let mime = sniff_image_mime(bytes)?;
    if !is_raster_image_mime(mime) {
        return None;
    }
    let content_hash = crate::read::formats::media::sha256_bytes_hex(bytes);
    let root = cache_dir.join("artwork").join("listen");
    std::fs::create_dir_all(&root).ok()?;
    let file_name = format!(
        "listen_album-{album_id}-{}.{}",
        &content_hash[..content_hash.len().min(16)],
        extension_for_mime(mime)
    );
    let cache_path = root.join(&file_name);
    std::fs::write(&cache_path, bytes).ok()?;
    let palette = compute_palette(bytes);
    let (width, height, palette_seed, seed_argb, source_hex, scheme_json) = match palette {
        Some((width, height, seed, scheme_json, source_hex)) => (
            width,
            height,
            Some(seed),
            Some(seed),
            Some(source_hex),
            Some(scheme_json),
        ),
        None => (0, 0, None, None, None, None),
    };
    Some(PreparedAlbumCover {
        album_id,
        content_hash,
        mime_type: mime.to_owned(),
        width,
        height,
        palette_seed,
        seed_argb,
        source_hex,
        scheme_json,
        cache_path: cache_path.to_string_lossy().into_owned(),
        source_path,
    })
}

/// Extract and prepare covers for album candidates. Runs on the blocking pool
/// from the scanner; read-only against media files.
pub(crate) fn prepare_covers(
    cache_dir: &Path,
    sources: Vec<AlbumCoverSource>,
) -> Vec<PreparedAlbumCover> {
    let mut prepared = Vec::new();
    for source in sources {
        // Prefer local `cover.*` / `folder.*` / `front.*` / `album.*` / `artwork.*`
        // in the album directory first, then fall back to embedded track art.
        let sibling = find_sibling_cover(&source.album_dir);
        let sibling_bytes = sibling.as_ref().and_then(|path| {
            let meta = std::fs::metadata(path).ok()?;
            if meta.len() > MAX_COVER_BYTES {
                return None;
            }
            std::fs::read(path).ok()
        });
        let (bytes, source_path) = match (sibling_bytes, sibling) {
            (Some(bytes), Some(path)) => (Some(bytes), path.to_string_lossy().into_owned()),
            _ => {
                let embedded = read_embedded_cover(
                    &source.audio_path,
                    &source.container,
                    source.cover_offset,
                    source.cover_len,
                );
                (embedded, String::new())
            }
        };
        if let Some(bytes) = bytes
            && let Some(cover) =
                prepare_cover_bytes(cache_dir, source.album_id, &bytes, source_path)
        {
            prepared.push(cover);
        }
    }
    prepared
}

/// Persist prepared covers: `media.db:artwork_cache` + `palette_cache`, then
/// `listen_albums.palette_seed` / `listen_artists.palette_seed` in `library.db`.
pub(crate) async fn save_covers(state: &AppState, covers: &[PreparedAlbumCover]) -> AppResult<()> {
    if covers.is_empty() {
        return Ok(());
    }
    let now = now_ms();
    let mut tx = state.db.media().begin().await?;
    for cover in covers {
        sqlx::query(
            "INSERT INTO artwork_cache
                (space, entry_kind, entry_id, kind, content_hash, mime_type, width, height, palette_seed, source_path, cache_path, updated_at)
             VALUES ('listen', 'listen_album', ?1, 'cover', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(space, entry_kind, entry_id, kind) DO UPDATE SET
                content_hash = excluded.content_hash,
                mime_type = excluded.mime_type,
                width = excluded.width,
                height = excluded.height,
                palette_seed = excluded.palette_seed,
                source_path = excluded.source_path,
                cache_path = excluded.cache_path,
                updated_at = excluded.updated_at",
        )
        .bind(cover.album_id)
        .bind(&cover.content_hash)
        .bind(&cover.mime_type)
        .bind(cover.width)
        .bind(cover.height)
        .bind(cover.palette_seed)
        .bind(&cover.source_path)
        .bind(&cover.cache_path)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        match (
            cover.seed_argb,
            cover.source_hex.as_deref(),
            cover.scheme_json.as_deref(),
        ) {
            (Some(seed_argb), Some(source_hex), Some(scheme_json)) => {
                sqlx::query(
                    "INSERT INTO palette_cache
                        (space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at)
                     VALUES ('listen', 'listen_album', ?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(space, entry_kind, entry_id) DO UPDATE SET
                        seed_argb = excluded.seed_argb,
                        source_hex = excluded.source_hex,
                        source_hash = excluded.source_hash,
                        scheme_json = excluded.scheme_json,
                        updated_at = excluded.updated_at",
                )
                .bind(cover.album_id)
                .bind(seed_argb)
                .bind(source_hex)
                .bind(&cover.content_hash)
                .bind(scheme_json)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
            _ => {
                sqlx::query(
                    "DELETE FROM palette_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id = ?1",
                )
                .bind(cover.album_id)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    tx.commit().await?;

    for cover in covers {
        if let Some(seed) = cover.palette_seed {
            sqlx::query(
                "UPDATE listen_albums SET palette_seed = ?1, updated_at = ?2 WHERE id = ?3",
            )
            .bind(seed)
            .bind(now)
            .bind(cover.album_id)
            .execute(state.db.library())
            .await?;
            sqlx::query(
                "UPDATE listen_artists SET palette_seed = ?1, updated_at = ?2
                 WHERE id = (SELECT album_artist_id FROM listen_albums WHERE id = ?3)
                   AND palette_seed IS NULL",
            )
            .bind(seed)
            .bind(now)
            .bind(cover.album_id)
            .execute(state.db.library())
            .await?;
        }
    }
    state.db.bump_write_epoch();
    Ok(())
}

/// Delete artwork + palette rows and cached files for removed albums.
pub(crate) async fn purge_album_artwork(state: &AppState, album_ids: &[i64]) -> AppResult<u64> {
    if album_ids.is_empty() {
        return Ok(0);
    }
    let listen_root = state.config.cache_dir.join("artwork").join("listen");
    let mut purged = 0u64;
    for &album_id in album_ids {
        let cache_paths: Vec<String> = sqlx::query_scalar(
            "SELECT cache_path FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND kind = 'cover' AND entry_id = ?1",
        )
        .bind(album_id)
        .fetch_all(state.db.media())
        .await?;
        let removed = sqlx::query(
            "DELETE FROM artwork_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id = ?1",
        )
        .bind(album_id)
        .execute(state.db.media())
        .await?;
        if removed.rows_affected() > 0 {
            purged = purged.saturating_add(1);
        }
        sqlx::query(
            "DELETE FROM palette_cache WHERE space = 'listen' AND entry_kind = 'listen_album' AND entry_id = ?1",
        )
        .bind(album_id)
        .execute(state.db.media())
        .await?;
        let non_empty_paths: Vec<PathBuf> = cache_paths
            .into_iter()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .collect();
        if !non_empty_paths.is_empty() {
            let root = listen_root.clone();
            let _ = tokio::task::spawn_blocking(move || {
                for cache_path in non_empty_paths {
                    let _ = crate::paths::remove_file_within(&root, &cache_path);
                }
            })
            .await;
        }
    }
    Ok(purged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flac_picture_payload() {
        let image = b"\xFF\xD8\xFF\xE0fake-jpeg";
        let mut payload = Vec::new();
        payload.extend_from_slice(&3u32.to_be_bytes()); // picture type
        payload.extend_from_slice(&10u32.to_be_bytes()); // mime len
        payload.extend_from_slice(b"image/jpeg");
        payload.extend_from_slice(&0u32.to_be_bytes()); // desc len
        payload.extend_from_slice(&640u32.to_be_bytes()); // width
        payload.extend_from_slice(&480u32.to_be_bytes()); // height
        payload.extend_from_slice(&24u32.to_be_bytes()); // depth
        payload.extend_from_slice(&0u32.to_be_bytes()); // colors
        payload.extend_from_slice(&(image.len() as u32).to_be_bytes());
        payload.extend_from_slice(image);
        assert_eq!(
            parse_flac_picture(&payload).as_deref(),
            Some(image.as_slice())
        );
    }

    #[test]
    fn parses_id3_apic_payload() {
        let image = b"\x89PNG\r\n\x1a\nfake-png";
        let mut payload = vec![0u8]; // latin1
        payload.extend_from_slice(b"image/png\0");
        payload.push(3); // front cover
        payload.push(0); // empty description
        payload.extend_from_slice(image);
        assert_eq!(parse_id3_apic(&payload).as_deref(), Some(image.as_slice()));
        // UTF-16 description with BOM + terminator.
        let mut utf16 = vec![1u8];
        utf16.extend_from_slice(b"image/jpeg\0");
        utf16.push(3);
        utf16.extend_from_slice(&[0xFF, 0xFE, b'a', 0, 0, 0]);
        utf16.extend_from_slice(image);
        assert_eq!(parse_id3_apic(&utf16).as_deref(), Some(image.as_slice()));
    }

    #[test]
    fn malformed_payloads_return_none() {
        assert_eq!(parse_flac_picture(&[]), None);
        assert_eq!(parse_flac_picture(&[0, 0, 0, 3, 0, 0, 0, 99]), None);
        assert_eq!(parse_id3_apic(&[]), None);
        assert_eq!(parse_id3_apic(b"image/png"), None);
    }
}
