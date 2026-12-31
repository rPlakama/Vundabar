//! Cover-art extraction + palette computation for the Read scanner.
//!
//! Covers are resolved in this order:
//! 1. embedded cover (EPUB `cover-image`/`<meta name="cover">`, FB2
//!    `coverpage` binary — handled by the reflowable extractors);
//! 2. a sibling `cover.*` / `folder.*` raster image in the work's directory;
//! 3. format fallback: first page for CBZ/CBR/CB7, rendered page 0 for PDF and
//!    DjVu.
//!
//! Prepared covers are written under `<cache_dir>/artwork/read/` (never inside
//! a library root), hashed, decoded with `image`, reduced to a dominant ARGB
//! seed via `vundabar_theme::dominant_seed_rgba` and expanded to a full M3
//! scheme JSON via `vundabar_theme::palette_for_seed`. The scanner records the
//! rows in `media.db:artwork_cache` + `media.db:palette_cache` and updates
//! `read_works.palette_seed` / `read_series.palette_seed`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use sqlx::Row;
use vundabar_metadata::sniff_image_mime;

use super::media::{artwork_cache_root, sha256_bytes_hex};
use super::reflowable::ExtractedCover;
use crate::auth::acl::LibraryRow;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};

const MAX_COVER_BYTES: u64 = 32 * 1024 * 1024;
const SIBLING_COVER_STEMS: &[&str] = &["cover", "folder"];
const COVER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "avif"];

/// Artwork prepared in a blocking task, ready to be persisted.
#[derive(Debug, Clone)]
pub struct PreparedArtwork {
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

fn extension_for_mime(mime: &str, fallback_name: &str) -> String {
    match mime {
        "image/jpeg" => "jpg".to_owned(),
        "image/png" => "png".to_owned(),
        "image/webp" => "webp".to_owned(),
        "image/gif" => "gif".to_owned(),
        "image/bmp" => "bmp".to_owned(),
        "image/avif" => "avif".to_owned(),
        _ => {
            let lower = fallback_name.to_ascii_lowercase();
            match lower.rsplit_once('.') {
                Some((_, ext)) if COVER_EXTENSIONS.contains(&ext) => ext.to_owned(),
                _ => "img".to_owned(),
            }
        }
    }
}

/// Decode cover bytes and compute the M3 palette. Returns `(width, height,
/// seed, scheme_json, source_hex)`; `None` when the image cannot be decoded or
/// has no dominant colour (a cover row is still stored without a palette).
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

/// Prepare a cover for storage: validate raster magic, hash, write the cache
/// file under `<cache_dir>/artwork/read/`, compute the palette. Synchronous —
/// call from `spawn_blocking` / the scanner's blocking section. Returns `None`
/// when the bytes are not a raster image (SVG/HTML/unknown are never cached as
/// cover art).
pub fn prepare_artwork(
    cache_dir: &Path,
    entry_kind: &str,
    entry_id: i64,
    cover: &ExtractedCover,
    source_path: &Path,
) -> Option<PreparedArtwork> {
    if u64::try_from(cover.bytes.len()).unwrap_or(u64::MAX) > MAX_COVER_BYTES {
        return None;
    }
    let sniffed = sniff_image_mime(&cover.bytes)?;
    if !vundabar_metadata::is_raster_image_mime(sniffed) {
        return None;
    }
    let content_hash = sha256_bytes_hex(&cover.bytes);
    let extension = extension_for_mime(sniffed, &cover.source);
    let root = artwork_cache_root(cache_dir);
    if std::fs::create_dir_all(&root).is_err() {
        return None;
    }
    let prefix = format!("{entry_kind}-{entry_id}-");
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let file_name = format!(
        "{prefix}{}.{extension}",
        &content_hash[..content_hash.len().min(16)]
    );
    let cache_path = root.join(&file_name);
    if std::fs::write(&cache_path, &cover.bytes).is_err() {
        return None;
    }
    let palette = compute_palette(&cover.bytes);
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
    Some(PreparedArtwork {
        content_hash,
        mime_type: sniffed.to_owned(),
        width,
        height,
        palette_seed,
        seed_argb,
        source_hex,
        scheme_json,
        cache_path: cache_path.to_string_lossy().into_owned(),
        source_path: source_path.to_string_lossy().into_owned(),
    })
}

/// Persist a prepared cover into `media.db:artwork_cache` + `palette_cache`.
/// `entry_kind` is `read_work` or `read_series`, `kind` is `cover`/`backdrop`.
pub async fn save_artwork(
    db: &Db,
    entry_kind: &str,
    entry_id: i64,
    kind: &str,
    prepared: &PreparedArtwork,
) -> AppResult<()> {
    let now = now_ms();
    let mut tx = db.media().begin().await?;
    sqlx::query(
        "INSERT INTO artwork_cache
            (space, entry_kind, entry_id, kind, content_hash, mime_type, width, height, palette_seed, source_path, cache_path, updated_at)
         VALUES ('read', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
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
    .bind(entry_kind)
    .bind(entry_id)
    .bind(kind)
    .bind(&prepared.content_hash)
    .bind(&prepared.mime_type)
    .bind(prepared.width)
    .bind(prepared.height)
    .bind(prepared.palette_seed)
    .bind(&prepared.source_path)
    .bind(&prepared.cache_path)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    match (
        prepared.seed_argb,
        prepared.source_hex.as_deref(),
        prepared.scheme_json.as_deref(),
    ) {
        (Some(seed_argb), Some(source_hex), Some(scheme_json)) => {
            sqlx::query(
                "INSERT INTO palette_cache
                    (space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at)
                 VALUES ('read', ?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(space, entry_kind, entry_id) DO UPDATE SET
                    seed_argb = excluded.seed_argb,
                    source_hex = excluded.source_hex,
                    source_hash = excluded.source_hash,
                    scheme_json = excluded.scheme_json,
                    updated_at = excluded.updated_at",
            )
            .bind(entry_kind)
            .bind(entry_id)
            .bind(seed_argb)
            .bind(source_hex)
            .bind(&prepared.content_hash)
            .bind(scheme_json)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        _ => {
            sqlx::query(
                "DELETE FROM palette_cache WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2",
            )
            .bind(entry_kind)
            .bind(entry_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Copy the artwork + palette rows from one entry to another (series fallback
/// when a series directory has no sibling cover: reuse the first work's cover).
/// Gives the target its own cache file (hard link with copy fallback) so
/// replacing or purging the source work's cover never deletes the target's file.
/// Returns `true` when a source row existed.
pub async fn copy_artwork(
    db: &Db,
    cache_dir: &Path,
    from_kind: &str,
    from_id: i64,
    to_kind: &str,
    to_id: i64,
    kind: &str,
) -> AppResult<bool> {
    let Some(row) = sqlx::query(
        "SELECT content_hash, mime_type, width, height, palette_seed, source_path, cache_path, updated_at
         FROM artwork_cache WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2 AND kind = ?3",
    )
    .bind(from_kind)
    .bind(from_id)
    .bind(kind)
    .fetch_optional(db.media())
    .await?
    else {
        return Ok(false);
    };
    let content_hash: String = row.try_get("content_hash")?;
    let mime_type: String = row.try_get("mime_type")?;
    let width: i64 = row.try_get("width")?;
    let height: i64 = row.try_get("height")?;
    let palette_seed: Option<i64> = row.try_get("palette_seed")?;
    let source_path: String = row.try_get("source_path")?;
    let mut cache_path: String = row.try_get("cache_path")?;
    let updated_at: i64 = row.try_get("updated_at")?;

    if !cache_path.is_empty() {
        let root = artwork_cache_root(cache_dir);
        let src = PathBuf::from(&cache_path);
        let ext = extension_for_mime(&mime_type, &cache_path);
        let dst = root.join(format!(
            "{to_kind}-{to_id}-{}.{ext}",
            &content_hash[..content_hash.len().min(16)]
        ));
        let linked = tokio::task::spawn_blocking(move || {
            if src == dst || !src.is_file() {
                return None;
            }
            if std::fs::create_dir_all(&root).is_err() {
                return None;
            }
            let _ = std::fs::remove_file(&dst);
            if std::fs::hard_link(&src, &dst).is_ok() || std::fs::copy(&src, &dst).is_ok() {
                Some(dst.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .await
        .ok()
        .flatten();
        if let Some(owned_path) = linked {
            cache_path = owned_path;
        }
    }

    let mut tx = db.media().begin().await?;
    sqlx::query(
        "INSERT INTO artwork_cache
            (space, entry_kind, entry_id, kind, content_hash, mime_type, width, height, palette_seed, source_path, cache_path, updated_at)
         VALUES ('read', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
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
    .bind(to_kind)
    .bind(to_id)
    .bind(kind)
    .bind(&content_hash)
    .bind(&mime_type)
    .bind(width)
    .bind(height)
    .bind(palette_seed)
    .bind(&source_path)
    .bind(&cache_path)
    .bind(updated_at)
    .execute(&mut *tx)
    .await?;
    let palette = sqlx::query(
        "SELECT seed_argb, source_hex, source_hash, scheme_json, updated_at FROM palette_cache
         WHERE space = 'read' AND entry_kind = ?1 AND entry_id = ?2",
    )
    .bind(from_kind)
    .bind(from_id)
    .fetch_optional(db.media())
    .await?;
    if let Some(palette) = palette {
        let seed_argb: i64 = palette.try_get("seed_argb")?;
        let source_hex: String = palette.try_get("source_hex")?;
        let source_hash: String = palette.try_get("source_hash")?;
        let scheme_json: String = palette.try_get("scheme_json")?;
        let palette_updated: i64 = palette.try_get("updated_at")?;
        sqlx::query(
            "INSERT INTO palette_cache
                (space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at)
             VALUES ('read', ?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(space, entry_kind, entry_id) DO UPDATE SET
                seed_argb = excluded.seed_argb,
                source_hex = excluded.source_hex,
                source_hash = excluded.source_hash,
                scheme_json = excluded.scheme_json,
                updated_at = excluded.updated_at",
        )
        .bind(to_kind)
        .bind(to_id)
        .bind(seed_argb)
        .bind(&source_hex)
        .bind(&source_hash)
        .bind(&scheme_json)
        .bind(palette_updated)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Relative path of `path` from `root` using `/` separators; falls back to the
/// full path when it is outside the root.
#[must_use]
pub fn relative_source(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(relative) => relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// Find a sibling `cover.*` / `folder.*` raster image in `dir`. Returns the
/// cover bytes + its absolute path; deterministic order (`cover` before
/// `folder`, then filename).
#[must_use]
pub fn find_sibling_cover(dir: &Path) -> Option<(ExtractedCover, PathBuf)> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<(u8, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let file_type = entry.file_type().ok()?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        let Some((stem, extension)) = lower.rsplit_once('.') else {
            continue;
        };
        if !COVER_EXTENSIONS.contains(&extension) {
            continue;
        }
        let Some(rank) = SIBLING_COVER_STEMS
            .iter()
            .position(|wanted| *wanted == stem)
        else {
            continue;
        };
        candidates.push((u8::try_from(rank).unwrap_or(u8::MAX), name, path));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, name, path) in candidates {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_COVER_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Some(mime) = sniff_image_mime(&bytes) else {
            continue;
        };
        if !vundabar_metadata::is_raster_image_mime(mime) {
            continue;
        }
        return Some((
            ExtractedCover {
                bytes,
                mime: mime.to_owned(),
                source: name,
            },
            path,
        ));
    }
    None
}

/// Reconcile series covers for one scan: prefer a sibling `cover.*` /
/// `folder.*` in the series directory, else reuse the first work's cover (same
/// cache file); fill `read_series.year`/`overview` from the first work that has
/// them and mirror the palette seed onto the series row.
pub async fn reconcile_series(
    db: &Db,
    library: &LibraryRow,
    series: &[(i64, String)],
    existing_artwork: &HashSet<i64>,
    cache_dir: &Path,
) -> AppResult<()> {
    let root = Path::new(&library.root_path);
    for (series_id, series_title) in series {
        let series_id = *series_id;
        // Series year/overview fall back to the first work that has them.
        let row = sqlx::query(
            "SELECT year, overview FROM read_works
             WHERE series_id = ?1 AND (year IS NOT NULL OR overview IS NOT NULL)
             ORDER BY sort_title ASC, id ASC LIMIT 1",
        )
        .bind(series_id)
        .fetch_optional(db.library())
        .await?;
        if let Some(row) = row {
            let year: Option<i32> = row.try_get("year")?;
            let overview: Option<String> = row.try_get("overview")?;
            sqlx::query(
                "UPDATE read_series SET year = COALESCE(year, ?1), overview = COALESCE(overview, ?2) WHERE id = ?3",
            )
            .bind(year)
            .bind(overview)
            .bind(series_id)
            .execute(db.library())
            .await?;
        }

        if existing_artwork.contains(&series_id) {
            if let Some(artwork) =
                super::media::load_artwork(db, "read_series", series_id, "cover").await?
                && let Some(seed) = artwork.palette_seed
            {
                sqlx::query("UPDATE read_series SET palette_seed = COALESCE(palette_seed, ?1) WHERE id = ?2")
                    .bind(seed)
                    .bind(series_id)
                    .execute(db.library())
                    .await?;
            }
            continue;
        }

        // Prefer a sibling cover in the series directory (root/<series title>).
        let series_dir = root.join(series_title);
        let sibling = tokio::task::spawn_blocking(move || find_sibling_cover(&series_dir))
            .await
            .map_err(|err| AppError::internal(format!("series cover task failed: {err}")))?;
        let mut palette_seed: Option<i64> = None;
        if let Some((cover, cover_path)) = sibling {
            let entry_id = series_id;
            let cache_owned = cache_dir.to_path_buf();
            let prepared = tokio::task::spawn_blocking(move || {
                prepare_artwork(&cache_owned, "read_series", entry_id, &cover, &cover_path)
            })
            .await
            .map_err(|err| AppError::internal(format!("series artwork task failed: {err}")))?;
            if let Some(prepared) = prepared {
                save_artwork(db, "read_series", series_id, "cover", &prepared).await?;
                palette_seed = prepared.palette_seed;
            }
        } else {
            // Fall back to the first work cover in the series (copies the
            // artwork row, sharing the cache file).
            let rows = sqlx::query(
                "SELECT id FROM read_works WHERE series_id = ?1 ORDER BY sort_title ASC, id ASC",
            )
            .bind(series_id)
            .fetch_all(db.library())
            .await?;
            for row in rows {
                let work_id: i64 = row.try_get("id")?;
                if copy_artwork(
                    db,
                    cache_dir,
                    "read_work",
                    work_id,
                    "read_series",
                    series_id,
                    "cover",
                )
                .await?
                {
                    if let Some(artwork) =
                        super::media::load_artwork(db, "read_series", series_id, "cover").await?
                    {
                        palette_seed = artwork.palette_seed;
                    }
                    break;
                }
            }
        }
        if let Some(seed) = palette_seed {
            sqlx::query("UPDATE read_series SET palette_seed = ?1 WHERE id = ?2")
                .bind(seed)
                .bind(series_id)
                .execute(db.library())
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn sibling_cover_prefers_cover_over_folder_and_ignores_svg() {
        let dir = std::env::temp_dir().join(format!(
            "vb-cover-{}-{}",
            std::process::id(),
            crate::db::now_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let png = b"\x89PNG\r\n\x1a\nfake";
        std::fs::write(dir.join("folder.png"), png).unwrap();
        std::fs::write(
            dir.join("cover.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        let found = find_sibling_cover(&dir).unwrap();
        assert_eq!(found.0.source, "folder.png");
        std::fs::write(dir.join("cover.jpg"), b"\xff\xd8\xff\xe0fakejpeg").unwrap();
        let found = find_sibling_cover(&dir).unwrap();
        assert_eq!(found.0.source, "cover.jpg");
        assert_eq!(found.0.mime, "image/jpeg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_source_uses_forward_slashes() {
        assert_eq!(
            relative_source(Path::new("/lib"), Path::new("/lib/Test Manga/cover.jpg")),
            "Test Manga/cover.jpg"
        );
        assert_eq!(
            relative_source(Path::new("/lib"), Path::new("/elsewhere/x.jpg")),
            "/elsewhere/x.jpg"
        );
    }
}
