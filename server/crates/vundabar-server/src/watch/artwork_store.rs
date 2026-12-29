//! Scan-time artwork pipeline for the Watch space.
//!
//! Discovers conventional local artwork (`vundabar_metadata::artwork`), decodes
//! it and computes the HCT palette, copies the bytes into
//! `config.cache_dir/artwork/watch/<entry_kind>/<entry_id>/<kind>.<ext>` (never
//! into a library root; if the cache dir ever resolves inside the root the
//! bytes are served from the source path instead), and upserts
//! `media.db:artwork_cache` + `media.db:palette_cache`.
//!
//! The palette row for an entry comes from its poster when present, else the
//! next available artwork slot. Episodes without their own artwork inherit the
//! series palette through [`copy_palette_to_item`].

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use sqlx::Row;
pub use vundabar_metadata::artwork::ArtworkKind;
use vundabar_metadata::artwork::{decode_artwork, discover_artwork, extension_for_mime};
use vundabar_theme::source_hex;
use vundabar_types::PaletteScheme;

use crate::db::now_ms;
use crate::error::AppResult;
use crate::state::AppState;

/// `artwork_cache.space` for Watch entries.
pub const SPACE: &str = "watch";
/// `artwork_cache.entry_kind` for items (films + episodes).
pub const ITEM_KIND: &str = "watch_item";
/// `artwork_cache.entry_kind` for series.
pub const SERIES_KIND: &str = "watch_series";

/// Palette data stored for one entry (`palette_cache` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryPalette {
    pub seed: u32,
    pub source_hex: String,
    pub source_hash: String,
    pub scheme_json: String,
}

/// Public artwork URL for an item + slot (`/artwork/{item_id}/{kind}`; the
/// endpoint resolves the item first and falls back to its series artwork).
#[must_use]
pub fn watch_artwork_url(id: i64, kind: ArtworkKind) -> String {
    format!("/api/v1/watch/artwork/{id}/{}", kind.as_str())
}

/// Versioned Watch item artwork URL (`?v=<hash12>`) for instant cache-busting.
#[must_use]
pub fn watch_artwork_url_versioned(id: i64, kind: ArtworkKind, content_hash: &str) -> String {
    crate::read::catalog_queries::versioned_artwork_url(watch_artwork_url(id, kind), content_hash)
}

/// Unambiguous artwork URL for a series slot
/// (`/artwork/series/{series_id}/{kind}`), never shadowed by an item id.
#[must_use]
pub fn watch_series_artwork_url(series_id: i64, kind: ArtworkKind) -> String {
    format!("/api/v1/watch/artwork/series/{series_id}/{}", kind.as_str())
}

/// Versioned Watch series artwork URL (`?v=<hash12>`) for instant cache-busting.
#[must_use]
pub fn watch_series_artwork_url_versioned(
    series_id: i64,
    kind: ArtworkKind,
    content_hash: &str,
) -> String {
    crate::read::catalog_queries::versioned_artwork_url(
        watch_series_artwork_url(series_id, kind),
        content_hash,
    )
}

/// Stored palette row for an entry.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPalette {
    pub seed: u32,
    pub scheme: PaletteScheme,
}

/// Load the cached palette scheme for an entry (`None` when absent or corrupt).
pub async fn palette_for_entry(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
) -> AppResult<Option<StoredPalette>> {
    let row = sqlx::query(
        "SELECT seed_argb, scheme_json FROM palette_cache
         WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_optional(state.db.media())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let seed: i64 = row.try_get("seed_argb")?;
    let scheme_json: String = row.try_get("scheme_json")?;
    let Ok(scheme) = serde_json::from_str::<PaletteScheme>(&scheme_json) else {
        return Ok(None);
    };
    Ok(Some(StoredPalette {
        seed: seed as u32,
        scheme,
    }))
}

fn is_remote_artwork(source_path: &str, cache_path: &str) -> bool {
    source_path == "remote" || (!cache_path.is_empty() && source_path == cache_path)
}

async fn load_entry_palette(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
) -> AppResult<Option<EntryPalette>> {
    let row = sqlx::query(
        "SELECT seed_argb, source_hex, source_hash, scheme_json FROM palette_cache
         WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_optional(state.db.media())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let seed: i64 = row.try_get("seed_argb")?;
    Ok(Some(EntryPalette {
        seed: seed as u32,
        source_hex: row.try_get("source_hex")?,
        source_hash: row.try_get("source_hash")?,
        scheme_json: row.try_get("scheme_json")?,
    }))
}

/// Load an existing cached palette row (used to preserve remote-identified
/// palettes when a library scan runs).
pub async fn existing_entry_palette(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
) -> AppResult<Option<EntryPalette>> {
    load_entry_palette(state, entry_kind, entry_id).await
}

/// Ensure the artwork rows + cache files for one entry match `dir`.
///
/// * `entry_kind` is [`ITEM_KIND`] or [`SERIES_KIND`].
/// * `root` is the canonical library root (used to assert cache files are
///   never written inside it and source paths stay within it).
/// * Remote-identified artwork (`source_path = 'remote'` or `source_path == cache_path`
///   with an existing cache file) is **never** wiped by a library scan.
/// * Returns the entry palette (poster preferred, then backdrop/logo/thumb) or
///   `None` when neither remote nor local raster artwork exists.
pub async fn ensure_entry_artwork(
    state: &Arc<AppState>,
    root: &Path,
    entry_kind: &'static str,
    entry_id: i64,
    dir: &Path,
) -> AppResult<Option<EntryPalette>> {
    let dir_owned = dir.to_path_buf();
    let discovered: Vec<vundabar_metadata::artwork::DiscoveredArtwork> =
        tokio::task::spawn_blocking(move || discover_artwork(&dir_owned))
            .await
            .unwrap_or_default();

    let existing_rows = sqlx::query(
        "SELECT kind, content_hash, source_path, cache_path FROM artwork_cache
         WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_all(state.db.media())
    .await?;
    let mut existing: HashMap<ArtworkKind, (String, String)> = HashMap::new();
    let mut remote_kinds: HashSet<ArtworkKind> = HashSet::new();
    for row in &existing_rows {
        let kind_raw: String = row.try_get("kind")?;
        let Some(kind) = ArtworkKind::parse(&kind_raw) else {
            continue;
        };
        let hash: String = row.try_get("content_hash")?;
        let source_path: String = row.try_get("source_path")?;
        let cache_path: String = row.try_get("cache_path")?;
        if is_remote_artwork(&source_path, &cache_path)
            && !cache_path.is_empty()
            && tokio::fs::metadata(&cache_path)
                .await
                .is_ok_and(|meta| meta.is_file())
        {
            remote_kinds.insert(kind);
        }
        existing.insert(kind, (hash, cache_path));
    }

    let canonical_root = tokio::fs::canonicalize(root)
        .await
        .unwrap_or_else(|_| root.to_path_buf());
    let cache_root = state.config.cache_dir.join("artwork");
    let cache_allowed = !crate::paths::path_within(&canonical_root, &cache_root);
    let cache_dir = cache_root
        .join(SPACE)
        .join(entry_kind)
        .join(entry_id.to_string());

    let mut prepared = Vec::new();
    let mut present_kinds: Vec<ArtworkKind> = Vec::new();
    for artwork in discovered {
        if remote_kinds.contains(&artwork.kind) {
            // Preserve externally identified artwork across library rescans.
            continue;
        }
        present_kinds.push(artwork.kind);
        let source = artwork.path.clone();
        let kind = artwork.kind;
        let existing_row = existing.get(&kind).cloned();
        let entry_dir = cache_dir.clone();
        let root_probe = canonical_root.clone();
        let prepared_one = tokio::task::spawn_blocking(move || {
            prepare_artwork(
                kind,
                &source,
                &root_probe,
                &entry_dir,
                cache_allowed,
                existing_row,
            )
        })
        .await;
        match prepared_one {
            Ok(Ok(Some(item))) => prepared.push(item),
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                tracing::warn!(
                    entry_kind,
                    entry_id,
                    kind = artwork.kind.as_str(),
                    error = %err,
                    "skipping undecodable artwork"
                );
            }
            Err(_) => {}
        }
    }

    // Remove cache rows for local artwork slots that no longer exist on disk,
    // while preserving any live remote-identified artwork slots.
    for kind in ArtworkKind::ALL {
        if present_kinds.contains(&kind) || remote_kinds.contains(&kind) {
            continue;
        }
        sqlx::query(
            "DELETE FROM artwork_cache WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2 AND kind = ?3",
        )
        .bind(entry_kind)
        .bind(entry_id)
        .bind(kind.as_str())
        .execute(state.db.media())
        .await?;
    }

    let now = now_ms();
    for item in &prepared {
        sqlx::query(
            "INSERT INTO artwork_cache
                (space, entry_kind, entry_id, kind, content_hash, mime_type, width, height,
                 palette_seed, source_path, cache_path, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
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
        .bind(SPACE)
        .bind(entry_kind)
        .bind(entry_id)
        .bind(item.kind.as_str())
        .bind(&item.decoded.content_hash)
        .bind(&item.decoded.mime_type)
        .bind(i64::from(item.decoded.width))
        .bind(i64::from(item.decoded.height))
        .bind(item.decoded.palette_seed.map(i64::from))
        .bind(&item.source_path)
        .bind(item.cache_path.clone().unwrap_or_default())
        .bind(now)
        .execute(state.db.media())
        .await?;
    }

    // Remote-identified poster palette takes precedence if still cached.
    if !remote_kinds.is_empty()
        && let Some(existing_palette) = load_entry_palette(state, entry_kind, entry_id).await?
    {
        return Ok(Some(existing_palette));
    }

    // Poster first, then the remaining slots in preference order.
    let primary = prepared.iter().find_map(|item| {
        let palette = item.decoded.palette.as_ref()?;
        let seed = item.decoded.palette_seed?;
        Some(EntryPalette {
            seed,
            source_hex: palette.source_hex.clone(),
            source_hash: item.decoded.content_hash.clone(),
            scheme_json: serde_json::to_string(palette).unwrap_or_default(),
        })
    });
    if let Some(palette) = &primary {
        upsert_palette(state, entry_kind, entry_id, palette).await?;
        Ok(Some(palette.clone()))
    } else if remote_kinds.is_empty() {
        sqlx::query(
            "DELETE FROM palette_cache WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2",
        )
        .bind(entry_kind)
        .bind(entry_id)
        .execute(state.db.media())
        .await?;
        Ok(None)
    } else {
        Ok(None)
    }
}

/// Copy a series palette onto an episode item (`palette_cache` + caller updates
/// `watch_items.palette_seed`).
pub async fn copy_palette_to_item(
    state: &AppState,
    item_id: i64,
    palette: &EntryPalette,
) -> AppResult<()> {
    upsert_palette(state, ITEM_KIND, item_id, palette).await
}

async fn upsert_palette(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    palette: &EntryPalette,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO palette_cache
            (space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at)
         VALUES ('watch', ?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(space, entry_kind, entry_id) DO UPDATE SET
            seed_argb = excluded.seed_argb,
            source_hex = excluded.source_hex,
            source_hash = excluded.source_hash,
            scheme_json = excluded.scheme_json,
            updated_at = excluded.updated_at",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .bind(i64::from(palette.seed))
    .bind(&palette.source_hex)
    .bind(&palette.source_hash)
    .bind(&palette.scheme_json)
    .bind(now_ms())
    .execute(state.db.media())
    .await?;
    Ok(())
}

struct PreparedArtwork {
    kind: ArtworkKind,
    decoded: vundabar_metadata::artwork::DecodedArtwork,
    source_path: String,
    cache_path: Option<String>,
}

/// Read + decode one artwork file and (re)write its cache copy. Synchronous:
/// runs inside `spawn_blocking`. Returns `Ok(None)` when the source resolves
/// outside the library root.
fn prepare_artwork(
    kind: ArtworkKind,
    source: &Path,
    canonical_root: &Path,
    cache_dir: &Path,
    cache_allowed: bool,
    existing: Option<(String, String)>,
) -> Result<Option<PreparedArtwork>, vundabar_metadata::artwork::ArtworkError> {
    let canonical_source = std::fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
    if !canonical_source.starts_with(canonical_root) {
        return Ok(None);
    }
    let meta = match std::fs::metadata(&canonical_source) {
        Ok(meta) => meta,
        Err(_) => return Ok(None),
    };
    if !meta.is_file()
        || meta.len() == 0
        || meta.len() > vundabar_metadata::artwork::MAX_ARTWORK_BYTES as u64
    {
        return Ok(None);
    }
    let bytes = match std::fs::read(&canonical_source) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(None),
    };
    let decoded = decode_artwork(&bytes)?;
    let source_path = canonical_source.to_string_lossy().into_owned();

    // Reuse an existing cache copy when the content hash is unchanged.
    if let Some((hash, cached)) = &existing
        && *hash == decoded.content_hash
        && !cached.is_empty()
        && Path::new(cached).is_file()
    {
        return Ok(Some(PreparedArtwork {
            kind,
            decoded,
            source_path,
            cache_path: Some(cached.clone()),
        }));
    }

    let mut cache_path = None;
    if cache_allowed {
        let extension = extension_for_mime(&decoded.mime_type);
        let target = cache_dir.join(format!("{}.{extension}", kind.as_str()));
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&target, &bytes).is_ok() {
            cache_path = Some(target.to_string_lossy().into_owned());
        }
    }
    Ok(Some(PreparedArtwork {
        kind,
        decoded,
        source_path,
        cache_path,
    }))
}

/// Store remote-fetched artwork bytes (from manual Watch Identify) into
/// `cache_dir/artwork/watch/<entry_kind>/<entry_id>/<kind>.<ext>`, upsert
/// `media.db:artwork_cache`, and (for posters) extract & upsert the HCT
/// palette into `media.db:palette_cache`. Returns `(palette_seed, content_hash)`.
pub async fn store_remote_artwork(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    kind: ArtworkKind,
    bytes: Vec<u8>,
) -> AppResult<Option<(Option<u32>, String)>> {
    let cache_dir = state
        .config
        .cache_dir
        .join("artwork")
        .join(SPACE)
        .join(entry_kind)
        .join(entry_id.to_string());
    let decoded = tokio::task::spawn_blocking(
        move || -> Result<_, vundabar_metadata::artwork::ArtworkError> {
            let decoded = decode_artwork(&bytes)?;
            let extension = extension_for_mime(&decoded.mime_type);
            let target = cache_dir.join(format!("{}.{extension}", kind.as_str()));
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&target, &bytes).map_err(|_| {
                vundabar_metadata::artwork::ArtworkError::Decode("write failed".to_owned())
            })?;
            Ok((decoded, target.to_string_lossy().into_owned()))
        },
    )
    .await
    .map_err(|_| crate::error::AppError::internal("artwork task failed"))?;
    let Ok((decoded, cache_path)) = decoded else {
        return Ok(None);
    };
    let now = now_ms();
    let content_hash = decoded.content_hash.clone();
    sqlx::query(
        "INSERT INTO artwork_cache
            (space, entry_kind, entry_id, kind, source_path, cache_path, mime_type, width, height, content_hash, updated_at)
         VALUES ('watch', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(space, entry_kind, entry_id, kind) DO UPDATE SET
            source_path = excluded.source_path,
            cache_path = excluded.cache_path,
            mime_type = excluded.mime_type,
            width = excluded.width,
            height = excluded.height,
            content_hash = excluded.content_hash,
            updated_at = excluded.updated_at",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .bind(kind.as_str())
    .bind("remote")
    .bind(&cache_path)
    .bind(&decoded.mime_type)
    .bind(i64::from(decoded.width))
    .bind(i64::from(decoded.height))
    .bind(&content_hash)
    .bind(now)
    .execute(state.db.media())
    .await?;

    let mut seed_out = None;
    if kind == ArtworkKind::Poster
        && let Some(seed) = decoded.palette_seed
        && let Some(palette_scheme) = decoded.palette.as_ref()
        && let Ok(scheme_json) = serde_json::to_string(palette_scheme)
    {
        let palette = EntryPalette {
            seed,
            source_hex: source_hex(seed),
            source_hash: content_hash.clone(),
            scheme_json,
        };
        upsert_palette(state, entry_kind, entry_id, &palette).await?;
        seed_out = Some(seed);
    }
    state.db.bump_write_epoch();
    Ok(Some((seed_out, content_hash)))
}

/// Remove local cached artwork/palette rows for one entry while preserving
/// any externally identified remote artwork.
pub async fn clear_entry_artwork(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM artwork_cache
         WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2
           AND source_path != 'remote' AND source_path != cache_path",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .execute(state.db.media())
    .await?;
    let remaining: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM artwork_cache
         WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2",
    )
    .bind(entry_kind)
    .bind(entry_id)
    .fetch_one(state.db.media())
    .await?;
    if remaining == 0 {
        sqlx::query(
            "DELETE FROM palette_cache WHERE space = 'watch' AND entry_kind = ?1 AND entry_id = ?2",
        )
        .bind(entry_kind)
        .bind(entry_id)
        .execute(state.db.media())
        .await?;
    }
    Ok(())
}

/// Delete stale Watch artwork/palette rows and cache files after a scan prune.
pub async fn cleanup_stale_watch_artwork(
    state: &AppState,
    valid_item_ids: &HashSet<i64>,
    valid_series_ids: &HashSet<i64>,
) -> AppResult<()> {
    const DELETE_CHUNK: usize = 500;
    let cache_root = state.config.cache_dir.join("artwork");
    let canonical_cache_root = tokio::task::spawn_blocking({
        let cache_root = cache_root.clone();
        move || std::fs::canonicalize(&cache_root).ok()
    })
    .await
    .ok()
    .flatten();

    let rows = sqlx::query(
        "SELECT id, entry_kind, entry_id, cache_path FROM artwork_cache WHERE space = 'watch'",
    )
    .fetch_all(state.db.media())
    .await?;
    let mut stale_artwork_ids: Vec<i64> = Vec::new();
    let mut stale_paths: Vec<String> = Vec::new();
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let entry_kind: String = row.try_get("entry_kind")?;
        let entry_id: i64 = row.try_get("entry_id")?;
        let cache_path: String = row.try_get("cache_path")?;
        let valid = match entry_kind.as_str() {
            ITEM_KIND => valid_item_ids.contains(&entry_id),
            SERIES_KIND => valid_series_ids.contains(&entry_id),
            _ => false,
        };
        if valid {
            continue;
        }
        stale_artwork_ids.push(id);
        if !cache_path.is_empty() {
            stale_paths.push(cache_path);
        }
    }
    for chunk in stale_artwork_ids.chunks(DELETE_CHUNK) {
        let in_sql = crate::db::placeholders(1, chunk.len());
        let sql = format!("DELETE FROM artwork_cache WHERE id IN ({in_sql})");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for &id in chunk {
            query = query.bind(id);
        }
        query.execute(state.db.media()).await?;
    }
    if let Some(root) = &canonical_cache_root {
        for cache_path in stale_paths {
            let resolved = tokio::fs::canonicalize(&cache_path).await.ok();
            if let Some(resolved) = resolved
                && resolved.starts_with(root)
            {
                let _ = tokio::fs::remove_file(&resolved).await;
            }
        }
    }

    let palette_rows =
        sqlx::query("SELECT entry_kind, entry_id FROM palette_cache WHERE space = 'watch'")
            .fetch_all(state.db.media())
            .await?;
    let mut stale_palettes: HashMap<String, Vec<i64>> = HashMap::new();
    for row in &palette_rows {
        let entry_kind: String = row.try_get("entry_kind")?;
        let entry_id: i64 = row.try_get("entry_id")?;
        let valid = match entry_kind.as_str() {
            ITEM_KIND => valid_item_ids.contains(&entry_id),
            SERIES_KIND => valid_series_ids.contains(&entry_id),
            _ => false,
        };
        if !valid {
            stale_palettes.entry(entry_kind).or_default().push(entry_id);
        }
    }
    for (entry_kind, ids) in stale_palettes {
        for chunk in ids.chunks(DELETE_CHUNK) {
            let in_sql = crate::db::placeholders(2, chunk.len());
            let sql = format!(
                "DELETE FROM palette_cache WHERE space = 'watch' AND entry_kind = ?1 AND entry_id IN ({in_sql})"
            );
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&entry_kind);
            for &id in chunk {
                query = query.bind(id);
            }
            query.execute(state.db.media()).await?;
        }
    }
    Ok(())
}

/// Seed helper used by tests/scanner: `source_hex` for a seed.
#[must_use]
pub fn hex_for_seed(seed: u32) -> String {
    source_hex(seed)
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_artwork_urls_are_stable() {
        assert_eq!(
            watch_artwork_url(12, ArtworkKind::Poster),
            "/api/v1/watch/artwork/12/poster"
        );
        assert_eq!(
            watch_artwork_url(3, ArtworkKind::Backdrop),
            "/api/v1/watch/artwork/3/backdrop"
        );
        assert_eq!(hex_for_seed(0xFF33_6699), "#336699");
    }
}
