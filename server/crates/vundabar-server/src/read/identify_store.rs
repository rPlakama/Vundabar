//! Persistence for the Read external-metadata flow: the manual review queue,
//! candidate application (work metadata + tags/authors + strict cover caching)
//! and queue listing.
//!
//! Cover art from a candidate is **always** fetched with the strict
//! `SafeHttpClient` (`HttpPolicy::strict`) — never the operator allowlist —
//! so private/loopback/metadata URLs are rejected as SSRF. A blocked or
//! invalid cover is skipped with an activity-log warning; the metadata update
//! still applies. Fetched raster covers are decoded off the async runtime,
//! reduced to an HCT palette (`vundabar-theme`) and written to
//! `media.db:artwork_cache` + `media.db:palette_cache` (files under
//! `cache_dir/read-covers/`).

use serde_json::{Value, json};
use sqlx::Row;
use vundabar_metadata::http_safe::{
    MAX_IMAGE_BYTES, SafeHttpClient, is_raster_image_mime, sniff_image_mime,
};
use vundabar_types::{
    ApplyIdentifyRequest, ApplyIdentifyResponse, MetadataProviderId, MetadataQueueResponse,
    MetadataReviewItemDto, PaletteScheme,
};

use crate::activity::log_activity;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::read::access::{load_series, load_work};
use crate::read::catalog_queries::{
    build_card, normalize_names, replace_work_authors, replace_work_tags, sha256_hex,
};
use crate::read::series_order;
use crate::state::AppState;

const MAX_TAGS: usize = 60;
const MAX_TAG_CHARS: usize = 100;
const MAX_AUTHORS: usize = 20;
const MAX_AUTHOR_CHARS: usize = 200;

/// Candidate payload as persisted in `metadata_review_queue.candidate_json`:
/// the apply request fields (resolved candidate values) plus optional authors
/// when a caller supplied them.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct StoredCandidate {
    #[serde(default)]
    pub provider: Option<MetadataProviderId>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub authors: Option<Vec<String>>,
}

/// Serialize an apply request into the stored candidate JSON.
pub fn candidate_json(req: &ApplyIdentifyRequest) -> AppResult<String> {
    let value = json!({
        "provider": req.provider,
        "provider_id": req.provider_id,
        "title": req.title,
        "overview": req.overview,
        "year": req.year,
        "cover_url": req.cover_url,
        "tags": req.tags,
        "authors": req.authors,
    });
    serde_json::to_string(&value).map_err(|_| AppError::internal("failed to serialize candidate"))
}

/// Enqueue a candidate for admin review (status `pending`). Returns the row id.
pub async fn enqueue_candidate(
    db: &Db,
    work_id: i64,
    req: &ApplyIdentifyRequest,
) -> AppResult<i64> {
    let stored = candidate_json(req)?;
    let result = sqlx::query(
        "INSERT INTO metadata_review_queue (work_id, provider, provider_id, candidate_json, status, created_at) VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
    )
    .bind(work_id)
    .bind(req.provider.as_str())
    .bind(req.provider_id.trim())
    .bind(&stored)
    .bind(now_ms())
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(result.last_insert_rowid())
}

/// One raw review-queue row.
#[derive(Debug, Clone)]
pub struct QueueRow {
    pub id: i64,
    pub work_id: i64,
    pub provider: String,
    pub provider_id: String,
    pub candidate_json: String,
    pub status: String,
    pub created_at: i64,
    pub reviewed_at: Option<i64>,
}

/// Load one review-queue row (404 when absent).
pub async fn load_queue_row(db: &Db, item_id: i64) -> AppResult<QueueRow> {
    let row = sqlx::query(
        "SELECT id, work_id, provider, provider_id, candidate_json, status, created_at, reviewed_at FROM metadata_review_queue WHERE id = ?1",
    )
    .bind(item_id)
    .fetch_optional(db.library())
    .await?
    .ok_or_else(|| AppError::not_found("review item not found"))?;
    Ok(QueueRow {
        id: row.try_get("id")?,
        work_id: row.try_get("work_id")?,
        provider: row.try_get("provider")?,
        provider_id: row.try_get("provider_id")?,
        candidate_json: row.try_get("candidate_json")?,
        status: row.try_get("status")?,
        created_at: row.try_get("created_at")?,
        reviewed_at: row.try_get("reviewed_at")?,
    })
}

/// List queue items (pending first, newest first) plus the pending count.
pub async fn list_queue(
    db: &Db,
    status: Option<&str>,
    limit: u32,
) -> AppResult<MetadataQueueResponse> {
    let status = status.map(str::trim).filter(|value| !value.is_empty());
    let rows = sqlx::query(
        "SELECT q.id, q.work_id, q.provider, q.provider_id, q.candidate_json, q.status, q.created_at, q.reviewed_at, COALESCE(w.title, '') AS work_title
         FROM metadata_review_queue q
         LEFT JOIN read_works w ON w.id = q.work_id
         WHERE (?1 IS NULL OR q.status = ?1)
         ORDER BY (q.status = 'pending') DESC, q.created_at DESC, q.id DESC
         LIMIT ?2",
    )
    .bind(status)
    .bind(i64::from(limit))
    .fetch_all(db.library())
    .await?;
    let pending: i64 =
        sqlx::query_scalar("SELECT count(*) FROM metadata_review_queue WHERE status = 'pending'")
            .fetch_one(db.library())
            .await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let raw: String = row.try_get("candidate_json")?;
        let candidate: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
        items.push(MetadataReviewItemDto {
            id: row.try_get("id")?,
            work_id: row.try_get("work_id")?,
            work_title: row.try_get("work_title")?,
            provider: row.try_get("provider")?,
            provider_id: row.try_get("provider_id")?,
            candidate,
            status: row.try_get("status")?,
            created_at: row.try_get("created_at")?,
            reviewed_at: row.try_get("reviewed_at")?,
        });
    }
    Ok(MetadataQueueResponse { items, pending })
}

/// Reject a pending review item. Afterwards `GET .../queue` reports `rejected`
/// and `pending` no longer counts it.
pub async fn reject_review_item(db: &Db, actor_account_id: i64, item_id: i64) -> AppResult<()> {
    let item = load_queue_row(db, item_id).await?;
    if item.status != "pending" {
        return Err(AppError::conflict(format!(
            "review item is already {}",
            item.status
        )));
    }
    let now = now_ms();
    let updated = sqlx::query(
        "UPDATE metadata_review_queue SET status = 'rejected', reviewed_at = ?1 WHERE id = ?2 AND status = 'pending'",
    )
    .bind(now)
    .bind(item_id)
    .execute(db.library())
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::conflict("review item is no longer pending"));
    }
    db.bump_write_epoch();
    let library_id: Option<i64> =
        sqlx::query_scalar("SELECT library_id FROM read_works WHERE id = ?1")
            .bind(item.work_id)
            .fetch_optional(db.library())
            .await
            .ok()
            .flatten();
    if let Err(err) = log_activity(
        db,
        "metadata.reject",
        "info",
        &format!("rejected metadata candidate for work #{}", item.work_id),
        Some(actor_account_id),
        library_id,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    Ok(())
}

/// Decoded cover metadata produced off the async runtime.
struct DecodedCover {
    width: u32,
    height: u32,
    seed: Option<u32>,
    scheme: Option<PaletteScheme>,
}

enum CoverOutcome {
    Cached { seed: Option<u32> },
    Skipped { warning: String },
}

fn decode_cover(bytes: &[u8]) -> Option<DecodedCover> {
    let image = image::load_from_memory(bytes).ok()?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let seed = vundabar_theme::dominant_seed_rgba(width, height, rgba.as_raw());
    let scheme = seed.map(vundabar_theme::palette_for_seed);
    Some(DecodedCover {
        width,
        height,
        seed,
        scheme,
    })
}

fn cover_extension(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        "image/avif" => "avif",
        _ => "jpg",
    }
}

/// Fetch a candidate cover through the **strict** client, validate it as a
/// raster image, decode it off the async runtime and persist artwork/palette
/// cache rows for `entry_kind` (`"read_work"` or `"read_series"`).
async fn cache_cover_for(
    state: &AppState,
    entry_kind: &str,
    entry_id: i64,
    cover_url: &str,
) -> CoverOutcome {
    let client = SafeHttpClient::strict(state.config.user_agent.clone());
    let fetched = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        client.get(cover_url, &[("accept", "image/*")]),
    )
    .await;
    let response = match fetched {
        Err(_) => {
            return CoverOutcome::Skipped {
                warning: "cover fetch timed out".to_owned(),
            };
        }
        Ok(Err(err)) => {
            let warning = if err.is_ssrf() {
                "blocked non-public cover URL"
            } else if err.is_too_large() {
                "cover image exceeds size cap"
            } else {
                "cover fetch failed"
            };
            return CoverOutcome::Skipped {
                warning: warning.to_owned(),
            };
        }
        Ok(Ok(response)) => response,
    };
    if !response.is_success() {
        return CoverOutcome::Skipped {
            warning: format!("cover returned HTTP {}", response.status),
        };
    }
    if response.body.len() > MAX_IMAGE_BYTES {
        return CoverOutcome::Skipped {
            warning: "cover image exceeds size cap".to_owned(),
        };
    }
    let Some(mime) = sniff_image_mime(&response.body).filter(|mime| is_raster_image_mime(mime))
    else {
        return CoverOutcome::Skipped {
            warning: "cover is not a raster image".to_owned(),
        };
    };
    let bytes = response.body;
    let content_hash = sha256_hex(&bytes);
    let now = now_ms();
    let dir = state.config.cache_dir.join("read-covers");
    if let Err(err) = tokio::fs::create_dir_all(&dir).await {
        tracing::warn!(entry_kind, entry_id, error = %err, "cover cache dir creation failed");
        return CoverOutcome::Skipped {
            warning: "cover cache directory unavailable".to_owned(),
        };
    }
    let short_hash: String = content_hash.chars().take(16).collect();
    let prefix = if entry_kind == "read_series" {
        "series"
    } else {
        "work"
    };
    let cache_path = dir.join(format!(
        "{prefix}-{entry_id}-{short_hash}.{}",
        cover_extension(mime)
    ));
    if let Err(err) = tokio::fs::write(&cache_path, &bytes).await {
        tracing::warn!(entry_kind, entry_id, error = %err, "cover cache write failed");
        return CoverOutcome::Skipped {
            warning: "cover cache write failed".to_owned(),
        };
    }
    let bytes_for_decode = bytes.clone();
    let decoded = match tokio::task::spawn_blocking(move || decode_cover(&bytes_for_decode)).await {
        Ok(Some(decoded)) => decoded,
        _ => {
            let _ = tokio::fs::remove_file(&cache_path).await;
            return CoverOutcome::Skipped {
                warning: "cover image could not be decoded".to_owned(),
            };
        }
    };
    let cache_path_string = cache_path.to_string_lossy().into_owned();
    let source_path: String = cover_url.chars().take(1024).collect();
    let palette_seed = decoded.seed.map(i64::from);
    let media_result: Result<(), sqlx::Error> = async {
        sqlx::query(
            "INSERT INTO artwork_cache (space, entry_kind, entry_id, kind, content_hash, mime_type, width, height, palette_seed, source_path, cache_path, updated_at)
             VALUES ('read', ?1, ?2, 'cover', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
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
        .bind(&content_hash)
        .bind(mime)
        .bind(i64::from(decoded.width))
        .bind(i64::from(decoded.height))
        .bind(palette_seed)
        .bind(&source_path)
        .bind(&cache_path_string)
        .bind(now)
        .execute(state.db.media())
        .await?;
        if let (Some(seed), Some(scheme)) = (decoded.seed, decoded.scheme.as_ref()) {
            let scheme_json = serde_json::to_string(scheme)
                .map_err(|_| sqlx::Error::Protocol("palette serialization".into()))?;
            sqlx::query(
                "INSERT INTO palette_cache (space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at)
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
            .bind(i64::from(seed))
            .bind(&scheme.source_hex)
            .bind(&content_hash)
            .bind(&scheme_json)
            .bind(now)
            .execute(state.db.media())
            .await?;
        }
        Ok(())
    }
    .await;
    if let Err(err) = media_result {
        tracing::warn!(entry_kind, entry_id, error = %err, "cover cache persistence failed");
        let _ = tokio::fs::remove_file(&cache_path).await;
        return CoverOutcome::Skipped {
            warning: "cover cache persistence failed".to_owned(),
        };
    }
    CoverOutcome::Cached { seed: decoded.seed }
}

async fn cache_cover(state: &AppState, work_id: i64, cover_url: &str) -> CoverOutcome {
    cache_cover_for(state, "read_work", work_id, cover_url).await
}

/// Approve a pending review item: apply title/overview/year/tags/authors to the
/// work, attempt strict cover caching, mark the item approved and return the
/// updated card.
pub async fn apply_review_item(
    state: &AppState,
    actor_account_id: i64,
    item_id: i64,
) -> AppResult<ApplyIdentifyResponse> {
    let db = &state.db;
    let item = load_queue_row(db, item_id).await?;
    if item.status != "pending" {
        return Err(AppError::conflict(format!(
            "review item is already {}",
            item.status
        )));
    }
    let work = load_work(db, item.work_id).await?;
    let candidate: StoredCandidate = serde_json::from_str(&item.candidate_json).unwrap_or_default();
    let provider = candidate
        .provider
        .or_else(|| MetadataProviderId::parse(&item.provider))
        .ok_or_else(|| AppError::validation("review item has an unknown provider"))?;
    let provider_id = candidate
        .provider_id
        .clone()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| item.provider_id.clone());
    if provider_id.trim().is_empty() {
        return Err(AppError::validation("review item is missing a provider id"));
    }

    let now = now_ms();
    let new_title = candidate
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| work.title.clone());
    let sort_title = if new_title != work.title {
        series_order::natural_key(&new_title)
    } else {
        work.sort_title.clone()
    };
    let overview = candidate
        .overview
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| work.overview.clone());
    let year = candidate.year.or(work.year);

    let existing_authors: Vec<String> = work
        .author
        .as_deref()
        .map(|raw| {
            raw.split(',')
                .map(|part| part.trim().to_owned())
                .filter(|part| !part.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let candidate_authors = candidate
        .authors
        .as_ref()
        .map(|list| normalize_names(list, MAX_AUTHORS, MAX_AUTHOR_CHARS))
        .filter(|list| !list.is_empty());
    let authors = candidate_authors.clone().unwrap_or(existing_authors);
    let author_string = match &candidate_authors {
        Some(_) => {
            if authors.is_empty() {
                None
            } else {
                Some(authors.join(", "))
            }
        }
        None => work.author.clone(),
    };
    let candidate_tags = candidate
        .tags
        .as_ref()
        .map(|list| normalize_names(list, MAX_TAGS, MAX_TAG_CHARS));

    // Only http(s) candidate covers are attempted, and only through the strict
    // SSRF-safe client inside `cache_cover`.
    let cover_url = candidate
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        .map(str::to_owned);
    let (cover_seed, cover_warning) = match &cover_url {
        Some(url) => match cache_cover(state, work.id, url).await {
            CoverOutcome::Cached { seed } => (seed, None),
            CoverOutcome::Skipped { warning } => (None, Some(warning)),
        },
        None => (None, None),
    };

    let mut metadata: serde_json::Map<String, Value> = work
        .metadata_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    metadata.insert(
        "metadata_source".to_owned(),
        Value::String(provider.as_str().to_owned()),
    );
    metadata.insert("provider_id".to_owned(), Value::String(provider_id));
    metadata.insert("identified_at".to_owned(), json!(now));
    if cover_seed.is_some() {
        // Remember that the cached cover came from external metadata so a
        // rescan preserves it instead of overwriting it with the file cover.
        metadata.insert(
            "cover_source".to_owned(),
            Value::String("external".to_owned()),
        );
        metadata.insert("has_cover".to_owned(), Value::Bool(true));
    }
    let metadata_json = serde_json::to_string(&Value::Object(metadata))
        .map_err(|_| AppError::internal("failed to serialize work metadata"))?;

    let mut tx = db.library().begin().await?;
    sqlx::query(
        "UPDATE read_works SET title = ?1, sort_title = ?2, author = ?3, overview = ?4, year = ?5, palette_seed = COALESCE(?6, palette_seed), metadata_json = ?7, updated_at = ?8 WHERE id = ?9",
    )
    .bind(&new_title)
    .bind(&sort_title)
    .bind(&author_string)
    .bind(&overview)
    .bind(year)
    .bind(cover_seed.map(i64::from))
    .bind(&metadata_json)
    .bind(now)
    .bind(work.id)
    .execute(&mut *tx)
    .await?;
    replace_work_authors(&mut tx, work.id, &authors).await?;
    if let Some(tags) = &candidate_tags {
        replace_work_tags(&mut tx, work.id, tags).await?;
    }
    let updated = sqlx::query(
        "UPDATE metadata_review_queue SET status = 'approved', reviewed_at = ?1 WHERE id = ?2 AND status = 'pending'",
    )
    .bind(now)
    .bind(item_id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        let _ = tx.rollback().await;
        return Err(AppError::conflict("review item is no longer pending"));
    }
    tx.commit().await?;
    db.bump_write_epoch();

    if let Err(err) = log_activity(
        db,
        "metadata.apply",
        "info",
        &format!(
            "applied metadata from {} for work #{}",
            provider.as_str(),
            work.id
        ),
        Some(actor_account_id),
        work.library_id,
    )
    .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }
    if let Some(warning) = &cover_warning
        && let Err(err) = log_activity(
            db,
            "metadata.cover",
            "warning",
            &format!("cover skipped for work #{}: {warning}", work.id),
            Some(actor_account_id),
            work.library_id,
        )
        .await
    {
        tracing::warn!(error = %err, "activity log write failed");
    }

    let refreshed = load_work(db, work.id).await?;
    let card = build_card(db, actor_account_id, &refreshed).await?;
    Ok(ApplyIdentifyResponse {
        work: card,
        applied: true,
        queued_for_review: false,
    })
}

/// Immediately apply a manually identified metadata candidate to a Read series
/// (updating `read_series` title/overview/year/palette/cover and propagating
/// author/tags/overview/year to child works without clobbering volume titles).
pub async fn apply_series_candidate(
    state: &AppState,
    actor_account_id: i64,
    series_id: i64,
    req: &ApplyIdentifyRequest,
) -> AppResult<()> {
    let db = &state.db;
    let series = load_series(db, series_id).await?;
    let now = now_ms();
    let new_title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| series.title.clone());
    let overview = req
        .overview
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .or_else(|| series.overview.clone());
    let year = req.year.or(series.year);
    let authors = req
        .authors
        .as_ref()
        .map(|list| normalize_names(list, MAX_AUTHORS, MAX_AUTHOR_CHARS))
        .filter(|list| !list.is_empty());
    let author_string = authors.as_ref().map(|list| list.join(", "));
    let tags = req
        .tags
        .as_ref()
        .map(|list| normalize_names(list, MAX_TAGS, MAX_TAG_CHARS))
        .filter(|list| !list.is_empty());

    let cover_url = req
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
        .map(str::to_owned);
    let cover_seed = match &cover_url {
        Some(url) => match cache_cover_for(state, "read_series", series.id, url).await {
            CoverOutcome::Cached { seed } => seed,
            CoverOutcome::Skipped { warning } => {
                let _ = log_activity(
                    db,
                    "metadata.cover",
                    "warning",
                    &format!("cover skipped for series #{}: {warning}", series.id),
                    Some(actor_account_id),
                    Some(series.library_id),
                )
                .await;
                None
            }
        },
        None => None,
    };

    // Keep `sort_title` anchored to the folder key so subsequent scans never
    // create a duplicate series row on `(library_id, sort_title)`.
    let work_ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM read_works WHERE series_id = ?1 ORDER BY id")
            .bind(series.id)
            .fetch_all(db.library())
            .await?;

    let mut tx = db.library().begin().await?;
    sqlx::query(
        "UPDATE read_series
         SET title = ?1,
             overview = COALESCE(?2, overview),
             year = COALESCE(?3, year),
             palette_seed = COALESCE(?4, palette_seed),
             updated_at = ?5
         WHERE id = ?6",
    )
    .bind(&new_title)
    .bind(&overview)
    .bind(year)
    .bind(cover_seed.map(i64::from))
    .bind(now)
    .bind(series.id)
    .execute(&mut *tx)
    .await?;

    for work_id in &work_ids {
        sqlx::query(
            "UPDATE read_works
             SET author = COALESCE(?1, author),
                 overview = COALESCE(overview, ?2),
                 year = COALESCE(year, ?3),
                 palette_seed = COALESCE(palette_seed, ?4),
                 updated_at = ?5
             WHERE id = ?6",
        )
        .bind(&author_string)
        .bind(&overview)
        .bind(year)
        .bind(cover_seed.map(i64::from))
        .bind(now)
        .bind(work_id)
        .execute(&mut *tx)
        .await?;
        if let Some(list) = &authors {
            replace_work_authors(&mut tx, *work_id, list).await?;
        }
        if let Some(list) = &tags {
            replace_work_tags(&mut tx, *work_id, list).await?;
        }
    }
    tx.commit().await?;
    db.bump_write_epoch();
    let _ = log_activity(
        db,
        "metadata.apply",
        "info",
        &format!(
            "applied metadata from {} for read series #{}",
            req.provider.as_str(),
            series.id
        ),
        Some(actor_account_id),
        Some(series.library_id),
    )
    .await;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn png_pixel(red: u8, green: u8, blue: u8) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([red, green, blue, 255]));
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("encode png");
        bytes
    }

    #[test]
    fn decode_cover_computes_seed_and_palette() {
        let bytes = png_pixel(0x33, 0x66, 0x99);
        let decoded = decode_cover(&bytes).expect("decoded cover");
        assert_eq!((decoded.width, decoded.height), (4, 4));
        assert_eq!(decoded.seed, Some(0xFF33_6699));
        let scheme = decoded.scheme.expect("palette");
        assert_eq!(scheme.source_hex, "#336699");
        assert_eq!(scheme.seed_argb, 0xFF33_6699);
    }

    #[test]
    fn decode_cover_rejects_garbage_and_maps_mimes() {
        assert!(decode_cover(b"definitely not an image").is_none());
        assert_eq!(cover_extension("image/png"), "png");
        assert_eq!(cover_extension("image/jpeg"), "jpg");
        assert_eq!(cover_extension("image/webp"), "webp");
    }

    #[test]
    fn candidate_json_round_trips_fields() {
        let request = ApplyIdentifyRequest {
            provider: MetadataProviderId::Openlibrary,
            provider_id: "OL1W".to_owned(),
            title: Some("Dune".to_owned()),
            overview: Some("Desert".to_owned()),
            year: Some(1965),
            cover_url: Some("https://covers.openlibrary.org/b/id/1-M.jpg".to_owned()),
            tags: Some(vec!["Classic".to_owned()]),
            authors: Some(vec!["Frank Herbert".to_owned()]),
            apply_immediately: false,
        };
        let raw = candidate_json(&request).expect("json");
        let stored: StoredCandidate = serde_json::from_str(&raw).expect("parse");
        assert_eq!(stored.provider, Some(MetadataProviderId::Openlibrary));
        assert_eq!(stored.provider_id.as_deref(), Some("OL1W"));
        assert_eq!(stored.title.as_deref(), Some("Dune"));
        assert_eq!(stored.year, Some(1965));
        assert_eq!(stored.tags, Some(vec!["Classic".to_owned()]));
        assert_eq!(stored.authors, Some(vec!["Frank Herbert".to_owned()]));
    }
}
