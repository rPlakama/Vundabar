//! Read library scanner (`read::scanner::run_scan`).
//!
//! The scan coordinator (`crate::scanners::spawn_library_scan`) owns the task
//! lifecycle and terminal phase; this module performs one scan and returns
//! `AppResult<()>`:
//!
//! 1. **Discovering** — [`discover::discover`] walks the library root (hidden
//!    dirs/files, `__MACOSX`, cache dirs skipped; symlink escapes rejected),
//!    classifies files by extension + magic bytes and stats them.
//! 2. **Persisting** — stat-gates files against `read_works(fs_size,
//!    fs_mtime_ns)` (unchanged works are skipped; missing `media.db` caches
//!    trigger a re-extract), upserts `read_series` (series = first directory
//!    component under the root; standalone root files have no series), then
//!    per file extracts pages/chapters/resources/metadata and writes
//!    `read_works`, `read_authors`/`read_work_authors`, `read_tags`/
//!    `read_work_tags`, `read_chapters`, `media.db:chapter_cache`,
//!    `epub_resources`, `archive_entries`, `artwork_cache`, `palette_cache`.
//! 3. **Pruning** — works whose `fs_path` disappeared are deleted (cascade
//!    cleanup of media caches); empty series are removed; series covers are
//!    reconciled. An empty discovery (0 supported files) never prunes.
//!
//! Every file operation runs in `spawn_blocking` / the blocking discovery
//! phase; the scanner never writes inside a library root. `ScanProgressDto`
//! snapshots are emitted through `state.jobs.upsert_scan` and cancellation is
//! polled via `state.jobs.is_scan_cancelled(scan_id)`.
//!
//! Library kinds map to work kinds: fixed-page formats → `manga` (manga
//! libraries) or `comic`; reflowable formats → `novel` (novels/manga
//! libraries) or `book` (books libraries).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::FutureExt as _;
use sqlx::Row;
use vundabar_types::ReadFormat;
use vundabar_types::admin::ScanProgressDto;
use vundabar_types::events::ScanPhase;

use super::formats::artwork_extract;
use super::formats::discover::{self, DiscoveredFile};
use super::formats::media;
use super::formats::scan_extract::{self, ScanExtract};
use super::series_order::natural_key;
use crate::activity::log_activity;
use crate::auth::acl::LibraryRow;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// Work kind for a library kind + format pair.
#[must_use]
pub fn work_kind_for(library_kind: &str, format: ReadFormat) -> &'static str {
    match format {
        ReadFormat::Cbz
        | ReadFormat::Cbr
        | ReadFormat::Cb7
        | ReadFormat::Pdf
        | ReadFormat::Djvu => {
            if library_kind == "manga" {
                "manga"
            } else {
                "comic"
            }
        }
        _ => {
            if library_kind == "books" {
                "book"
            } else {
                "novel"
            }
        }
    }
}

fn emit(state: &Arc<AppState>, snapshot: &mut ScanProgressDto) {
    snapshot.done = false;
    state.jobs.upsert_scan(&state.events, snapshot.clone());
}

#[derive(Clone)]
struct ExistingWork {
    id: i64,
    fs_size: i64,
    fs_mtime_ns: i64,
    format: String,
    page_count: i64,
    chapter_count: i64,
    palette_seed: Option<i64>,
}

struct CacheState {
    artwork_works: HashSet<i64>,
    artwork_series: HashSet<i64>,
    chapter_counts: HashMap<i64, i64>,
    archive_counts: HashMap<i64, i64>,
}

struct SeriesRef {
    id: i64,
    title: String,
}

enum Action {
    Skip,
    Create,
    Update(i64),
}

fn needs_cache_refresh(work: &ExistingWork, format: ReadFormat, cache: &CacheState) -> bool {
    // A cover was extracted before but the artwork row is gone (media.db reset
    // or cache cleanup): re-extract so catalog cover_urls recover.
    if work.palette_seed.is_some() && !cache.artwork_works.contains(&work.id) {
        return true;
    }
    match format {
        ReadFormat::Cbz | ReadFormat::Cbr | ReadFormat::Cb7 => {
            work.page_count > 0 && cache.archive_counts.get(&work.id).copied().unwrap_or(0) == 0
        }
        ReadFormat::Epub
        | ReadFormat::Fb2
        | ReadFormat::Mobi
        | ReadFormat::Html
        | ReadFormat::Txt
        | ReadFormat::Docx
        | ReadFormat::Rtf => {
            work.chapter_count > 0 && cache.chapter_counts.get(&work.id).copied().unwrap_or(0) == 0
        }
        _ => false,
    }
}

async fn load_existing(
    state: &Arc<AppState>,
    library_id: i64,
) -> AppResult<HashMap<String, ExistingWork>> {
    let rows = sqlx::query(
        "SELECT id, fs_path, fs_size, fs_mtime_ns, format, page_count, chapter_count, palette_seed
         FROM read_works
         WHERE library_id = ?1 AND source = 'local' AND fs_path IS NOT NULL",
    )
    .bind(library_id)
    .fetch_all(state.db.library())
    .await?;
    let mut map = HashMap::new();
    for row in rows {
        let fs_path: String = row.try_get("fs_path")?;
        map.insert(
            fs_path,
            ExistingWork {
                id: row.try_get("id")?,
                fs_size: row.try_get("fs_size")?,
                fs_mtime_ns: row.try_get("fs_mtime_ns")?,
                format: row.try_get("format")?,
                page_count: row.try_get("page_count")?,
                chapter_count: row.try_get("chapter_count")?,
                palette_seed: row.try_get("palette_seed")?,
            },
        );
    }
    Ok(map)
}

async fn load_cache_state(state: &Arc<AppState>) -> AppResult<CacheState> {
    Ok(CacheState {
        artwork_works: media::artwork_entry_ids(&state.db, "read_work", "cover").await?,
        artwork_series: media::artwork_entry_ids(&state.db, "read_series", "cover").await?,
        chapter_counts: media::chapter_cache_counts(&state.db).await?,
        archive_counts: media::archive_entry_counts(&state.db).await?,
    })
}

async fn upsert_series(
    state: &Arc<AppState>,
    library_id: i64,
    titles: &BTreeSet<String>,
    now: i64,
) -> AppResult<HashMap<String, SeriesRef>> {
    let mut map = HashMap::new();
    for title in titles {
        let sort_title = natural_key(title);
        sqlx::query(
            "INSERT INTO read_series (library_id, title, sort_title, added_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(library_id, sort_title) DO UPDATE SET
                title = excluded.title,
                updated_at = excluded.updated_at
             WHERE read_series.title <> excluded.title",
        )
        .bind(library_id)
        .bind(title)
        .bind(&sort_title)
        .bind(now)
        .execute(state.db.library())
        .await?;
        let id: i64 = sqlx::query_scalar(
            "SELECT id FROM read_series WHERE library_id = ?1 AND sort_title = ?2",
        )
        .bind(library_id)
        .bind(&sort_title)
        .fetch_one(state.db.library())
        .await?;
        map.insert(
            sort_title,
            SeriesRef {
                id,
                title: title.clone(),
            },
        );
    }
    Ok(map)
}

async fn create_placeholder(
    state: &Arc<AppState>,
    library: &LibraryRow,
    file: &DiscoveredFile,
    series_id: Option<i64>,
    kind: &str,
    now: i64,
) -> AppResult<i64> {
    let sort_title = natural_key(&file.stem);
    let fs_path = file.path.to_string_lossy().into_owned();
    let result = sqlx::query(
        "INSERT INTO read_works
            (library_id, series_id, kind, format, title, sort_title, fs_path, fs_size, fs_mtime_ns, source, added_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'local', ?10, ?10)",
    )
    .bind(library.id)
    .bind(series_id)
    .bind(kind)
    .bind(file.format.as_str())
    .bind(&file.stem)
    .bind(&sort_title)
    .bind(&fs_path)
    .bind(file.size)
    .bind(file.mtime_ns)
    .bind(now)
    .execute(state.db.library())
    .await?;
    Ok(result.last_insert_rowid())
}

async fn run_extract(
    cache_dir: &Path,
    root: &Path,
    file: &DiscoveredFile,
    work_id: i64,
) -> Result<ScanExtract, String> {
    let format = file.format;
    let path = file.path.clone();
    let root = root.to_path_buf();
    let cache = cache_dir.to_path_buf();
    let joined = tokio::task::spawn_blocking(move || {
        scan_extract::extract_for_scan(format, &path, &root, work_id, &cache)
    })
    .await;
    match joined {
        Ok(result) => result,
        Err(err) => Err(format!("extraction task failed: {err}")),
    }
}

async fn apply_extract(
    state: &Arc<AppState>,
    file: &DiscoveredFile,
    work_id: i64,
    extract: &ScanExtract,
    kind: &str,
    now: i64,
) -> AppResult<()> {
    let format = file.format;
    let (title, authors, year, language, overview, tags, chapter_count, word_count) =
        match &extract.book {
            Some(book) => {
                let title = if file.series_title.is_some() {
                    file.stem.clone()
                } else {
                    book.title
                        .clone()
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or_else(|| file.stem.clone())
                };
                (
                    title,
                    book.authors.clone(),
                    book.year,
                    book.language.clone(),
                    book.overview.clone(),
                    book.tags.clone(),
                    i64::try_from(book.chapters.len()).unwrap_or(i64::MAX),
                    book.word_count(),
                )
            }
            None => (
                file.stem.clone(),
                Vec::new(),
                None,
                None,
                None,
                Vec::new(),
                0,
                0,
            ),
        };
    let author = if authors.is_empty() {
        None
    } else {
        Some(authors.join(", "))
    };
    let page_count = extract.page_count;
    let palette_seed = extract.artwork.as_ref().and_then(|art| art.palette_seed);
    let metadata_json = serde_json::json!({
        "authors": authors,
        "tags": tags,
        "has_cover": extract.artwork.is_some(),
    })
    .to_string();

    if let Some(book) = &extract.book {
        media::replace_chapters(&state.db, work_id, &book.chapters).await?;
        media::replace_resources(&state.db, work_id, &book.resources).await?;
    }
    if super::formats::archive_format(format) {
        media::replace_archive_entries(&state.db, work_id, &extract.pages).await?;
    }
    if let Some(artwork) = &extract.artwork {
        artwork_extract::save_artwork(&state.db, "read_work", work_id, "cover", artwork).await?;
    }
    let sort_title = natural_key(&title);
    let cover_rel = extract.cover_rel.clone();
    sqlx::query(
        "UPDATE read_works SET
            kind = ?1, title = ?2, sort_title = ?3, author = ?4, year = ?5, language = ?6,
            overview = ?7, page_count = ?8, chapter_count = ?9, word_count = ?10,
            palette_seed = ?11, cover_rel = ?12, fs_size = ?13, fs_mtime_ns = ?14,
            metadata_json = ?15, updated_at = ?16
         WHERE id = ?17",
    )
    .bind(kind)
    .bind(&title)
    .bind(&sort_title)
    .bind(&author)
    .bind(year)
    .bind(&language)
    .bind(&overview)
    .bind(page_count)
    .bind(chapter_count)
    .bind(word_count)
    .bind(palette_seed)
    .bind(&cover_rel)
    .bind(file.size)
    .bind(file.mtime_ns)
    .bind(&metadata_json)
    .bind(now)
    .bind(work_id)
    .execute(state.db.library())
    .await?;
    Ok(())
}

async fn replace_work_authors_and_tags(
    state: &Arc<AppState>,
    work_id: i64,
    extract: &ScanExtract,
) -> AppResult<()> {
    let Some(book) = &extract.book else {
        return Ok(());
    };
    let mut library_tx = state.db.library().begin().await?;
    sqlx::query("DELETE FROM read_work_authors WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *library_tx)
        .await?;
    sqlx::query("DELETE FROM read_work_tags WHERE work_id = ?1")
        .bind(work_id)
        .execute(&mut *library_tx)
        .await?;
    for author in &book.authors {
        let name = author.trim();
        if name.is_empty() {
            continue;
        }
        sqlx::query("INSERT INTO read_authors (name) VALUES (?1) ON CONFLICT(name) DO NOTHING")
            .bind(name)
            .execute(&mut *library_tx)
            .await?;
        let author_id: i64 =
            sqlx::query_scalar("SELECT id FROM read_authors WHERE name = ?1 COLLATE NOCASE")
                .bind(name)
                .fetch_one(&mut *library_tx)
                .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO read_work_authors (work_id, author_id, role) VALUES (?1, ?2, 'author')",
        )
        .bind(work_id)
        .bind(author_id)
        .execute(&mut *library_tx)
        .await?;
    }
    for tag in &book.tags {
        let name = tag.trim();
        if name.is_empty() {
            continue;
        }
        sqlx::query("INSERT INTO read_tags (name) VALUES (?1) ON CONFLICT(name) DO NOTHING")
            .bind(name)
            .execute(&mut *library_tx)
            .await?;
        let tag_id: i64 =
            sqlx::query_scalar("SELECT id FROM read_tags WHERE name = ?1 COLLATE NOCASE")
                .bind(name)
                .fetch_one(&mut *library_tx)
                .await?;
        sqlx::query("INSERT OR IGNORE INTO read_work_tags (work_id, tag_id) VALUES (?1, ?2)")
            .bind(work_id)
            .bind(tag_id)
            .execute(&mut *library_tx)
            .await?;
    }
    library_tx.commit().await?;
    Ok(())
}

/// Scan one Read library, emitting `ScanProgressDto` snapshots and updating
/// `state.jobs`. The coordinator (`crate::scanners::spawn_library_scan`) owns
/// the task and terminal phase; this function returns `Ok(())` on completion
/// or cancellation and `Err` on fatal failures (missing root, DB unavailable).
pub async fn run_scan(state: &Arc<AppState>, library: &LibraryRow, scan_id: &str) -> AppResult<()> {
    // The scan coordinator only records a terminal phase after `run_scan`
    // returns. A panic in the async body would otherwise unwind the spawned
    // task and leave the snapshot stuck in `persisting` forever, so catch it
    // and return a typed error (the coordinator then records `failed`).
    let outcome = std::panic::AssertUnwindSafe(run_scan_inner(state, library, scan_id))
        .catch_unwind()
        .await;
    match outcome {
        Ok(result) => result,
        Err(_) => {
            tracing::error!(library = %library.name, "read scanner panicked; marking scan failed");
            let mut snapshot = state.jobs.scan(scan_id).unwrap_or_else(|| ScanProgressDto {
                scan_id: scan_id.to_owned(),
                library_id: library.id,
                library_name: library.name.clone(),
                space: library.space,
                phase: ScanPhase::Persisting,
                files_total: 0,
                files_done: 0,
                items_created: 0,
                items_updated: 0,
                items_skipped: 0,
                errors: 0,
                done: false,
                started_at: now_ms(),
                finished_at: None,
                cancelled: false,
                error: None,
            });
            snapshot.error = Some("read scanner aborted unexpectedly".to_owned());
            snapshot.done = false;
            state.jobs.upsert_scan(&state.events, snapshot);
            Err(AppError::internal("read scanner aborted unexpectedly"))
        }
    }
}

async fn run_scan_inner(
    state: &Arc<AppState>,
    library: &LibraryRow,
    scan_id: &str,
) -> AppResult<()> {
    let started = now_ms();
    let mut snapshot = state.jobs.scan(scan_id).unwrap_or_else(|| ScanProgressDto {
        scan_id: scan_id.to_owned(),
        library_id: library.id,
        library_name: library.name.clone(),
        space: library.space,
        phase: ScanPhase::Queued,
        files_total: 0,
        files_done: 0,
        items_created: 0,
        items_updated: 0,
        items_skipped: 0,
        errors: 0,
        done: false,
        started_at: started,
        finished_at: None,
        cancelled: false,
        error: None,
    });
    snapshot.started_at = started;
    snapshot.phase = ScanPhase::Discovering;
    emit(state, &mut snapshot);

    let root = PathBuf::from(&library.root_path);
    let root_for_discovery = root.clone();
    let discovery = tokio::task::spawn_blocking(move || discover::discover(&root_for_discovery))
        .await
        .map_err(|err| AppError::internal(format!("discovery task failed: {err}")))??;

    let rejected = discovery.rejected.len();
    snapshot.files_total =
        u64::try_from(discovery.files.len().saturating_add(rejected)).unwrap_or(u64::MAX);
    snapshot.files_done = u64::try_from(rejected).unwrap_or(u64::MAX);
    snapshot.errors = u64::try_from(rejected).unwrap_or(u64::MAX);
    emit(state, &mut snapshot);
    for rejected_file in &discovery.rejected {
        tracing::warn!(library = %library.name, file = %rejected_file, "read scan: unsupported or corrupt file skipped");
    }

    // Empty-root guard: never prune existing works when nothing supported was
    // discovered (e.g. an unmounted drive or a temporarily empty root).
    if discovery.files.is_empty() {
        let _ = log_activity(
            &state.db,
            "scan.read.empty",
            "warn",
            &format!(
                "scan of '{}' found no supported files; existing works were kept",
                library.name
            ),
            None,
            Some(library.id),
        )
        .await;
        tracing::warn!(library = %library.name, "read scan found no supported files; existing works kept");
        snapshot.phase = ScanPhase::Pruning;
        emit(state, &mut snapshot);
        return Ok(());
    }

    let existing = load_existing(state, library.id).await?;
    let cache_state = load_cache_state(state).await?;
    let series_titles: BTreeSet<String> = discovery
        .files
        .iter()
        .filter_map(|file| file.series_title.clone())
        .collect();
    let now = now_ms();
    let series_map = upsert_series(state, library.id, &series_titles, now).await?;

    snapshot.phase = ScanPhase::Persisting;
    emit(state, &mut snapshot);

    let cache_dir = state.config.cache_dir.clone();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut cancelled = false;

    for file in &discovery.files {
        if state.jobs.is_scan_cancelled(scan_id) {
            cancelled = true;
            break;
        }
        let path_key = file.path.to_string_lossy().into_owned();
        seen_paths.insert(path_key.clone());
        let format = file.format;
        let kind = work_kind_for(library.kind.as_str(), format);
        let series_id = file
            .series_title
            .as_ref()
            .and_then(|title| series_map.get(&natural_key(title)).map(|series| series.id));
        let action = match existing.get(&path_key) {
            Some(work) if work.fs_size == file.size && work.fs_mtime_ns == file.mtime_ns => {
                if needs_cache_refresh(
                    work,
                    ReadFormat::parse(&work.format).unwrap_or(format),
                    &cache_state,
                ) {
                    Action::Update(work.id)
                } else {
                    Action::Skip
                }
            }
            Some(work) => Action::Update(work.id),
            None => Action::Create,
        };

        match action {
            Action::Skip => {
                snapshot.items_skipped += 1;
            }
            Action::Create => {
                let work_id =
                    create_placeholder(state, library, file, series_id, kind, now).await?;
                match run_extract(&cache_dir, &root, file, work_id).await {
                    Ok(extract) => {
                        if let Err(err) =
                            apply_extract(state, file, work_id, &extract, kind, now).await
                        {
                            let _ = sqlx::query("DELETE FROM read_works WHERE id = ?1")
                                .bind(work_id)
                                .execute(state.db.library())
                                .await;
                            let _ = media::purge_work_media(&state.db, &cache_dir, work_id).await;
                            return Err(err);
                        }
                        replace_work_authors_and_tags(state, work_id, &extract).await?;
                        snapshot.items_created += 1;
                    }
                    Err(message) => {
                        let _ = sqlx::query("DELETE FROM read_works WHERE id = ?1")
                            .bind(work_id)
                            .execute(state.db.library())
                            .await;
                        let _ = media::purge_work_media(&state.db, &cache_dir, work_id).await;
                        tracing::warn!(library = %library.name, path = %file.relative, error = %message, "read scan: unreadable file skipped");
                        snapshot.errors += 1;
                    }
                }
            }
            Action::Update(work_id) => match run_extract(&cache_dir, &root, file, work_id).await {
                Ok(extract) => {
                    media::purge_work_media(&state.db, &cache_dir, work_id).await?;
                    apply_extract(state, file, work_id, &extract, kind, now).await?;
                    replace_work_authors_and_tags(state, work_id, &extract).await?;
                    snapshot.items_updated += 1;
                }
                Err(message) => {
                    tracing::warn!(library = %library.name, path = %file.relative, error = %message, "read scan: keeping previous version of unreadable file");
                    snapshot.errors += 1;
                }
            },
        }
        snapshot.files_done += 1;
        emit(state, &mut snapshot);
    }

    if cancelled {
        emit(state, &mut snapshot);
        return Ok(());
    }

    snapshot.phase = ScanPhase::Pruning;
    emit(state, &mut snapshot);

    let existing_list: Vec<(i64, String)> = existing
        .iter()
        .map(|(fs_path, work)| (work.id, fs_path.clone()))
        .collect();
    let pruned = media::prune_works(
        &state.db,
        library.id,
        &existing_list,
        &seen_paths,
        &cache_dir,
    )
    .await?;
    if pruned > 0 {
        tracing::info!(library = %library.name, pruned, "read scan pruned works whose files disappeared");
    }
    media::prune_empty_series(&state.db, library.id, &cache_dir).await?;
    let series_list: Vec<(i64, String)> = series_map
        .values()
        .map(|series| (series.id, series.title.clone()))
        .collect();
    artwork_extract::reconcile_series(
        &state.db,
        library,
        &series_list,
        &cache_state.artwork_series,
        &cache_dir,
    )
    .await?;
    state.db.bump_write_epoch();
    emit(state, &mut snapshot);
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn library_kind_and_format_map_to_work_kind() {
        assert_eq!(work_kind_for("manga", ReadFormat::Cbz), "manga");
        assert_eq!(work_kind_for("manga", ReadFormat::Cbr), "manga");
        assert_eq!(work_kind_for("books", ReadFormat::Pdf), "comic");
        assert_eq!(work_kind_for("novels", ReadFormat::Pdf), "comic");
        assert_eq!(work_kind_for("novels", ReadFormat::Epub), "novel");
        assert_eq!(work_kind_for("novels", ReadFormat::Txt), "novel");
        assert_eq!(work_kind_for("books", ReadFormat::Epub), "book");
        assert_eq!(work_kind_for("manga", ReadFormat::Txt), "novel");
    }

    #[test]
    fn cache_refresh_detection() {
        let base = ExistingWork {
            id: 7,
            fs_size: 10,
            fs_mtime_ns: 20,
            format: "epub".into(),
            page_count: 0,
            chapter_count: 2,
            palette_seed: Some(0xFF00_0000),
        };
        let mut cache = CacheState {
            artwork_works: HashSet::from([7]),
            artwork_series: HashSet::new(),
            chapter_counts: HashMap::from([(7, 2)]),
            archive_counts: HashMap::new(),
        };
        assert!(!needs_cache_refresh(&base, ReadFormat::Epub, &cache));
        cache.chapter_counts.clear();
        assert!(needs_cache_refresh(&base, ReadFormat::Epub, &cache));
        cache.chapter_counts.insert(7, 2);
        cache.artwork_works.clear();
        assert!(needs_cache_refresh(&base, ReadFormat::Epub, &cache));
        let mut no_cover = ExistingWork {
            palette_seed: None,
            ..base.clone()
        };
        assert!(!needs_cache_refresh(&no_cover, ReadFormat::Epub, &cache));
        no_cover.palette_seed = Some(1);
        let archive = ExistingWork {
            id: 7,
            fs_size: 1,
            fs_mtime_ns: 1,
            format: "cbz".into(),
            page_count: 3,
            chapter_count: 0,
            palette_seed: None,
        };
        assert!(needs_cache_refresh(&archive, ReadFormat::Cbz, &cache));
        cache.archive_counts.insert(7, 3);
        assert!(!needs_cache_refresh(&archive, ReadFormat::Cbz, &cache));
    }
}
