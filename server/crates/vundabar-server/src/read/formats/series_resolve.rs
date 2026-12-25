//! Folder-majority series resolution and declared-series probing for the Read
//! scanner (Luthesca `expected-metadata.md` §5.1).
//!
//! A work inside a series folder is grouped by that folder. If at least 60% of
//! the folder's works declare the same container series (case/punctuation-
//! insensitive), the most frequent declared spelling becomes the series title
//! (the folder's works stay grouped even when one work declares a divergent
//! series); otherwise the cleaned folder name is used. Root-level works and
//! `books`/articles libraries never build folder series — only a declared
//! container series applies there.
//!
//! Declared series are probed cheaply before extraction (ComicInfo for
//! archives, OPF metadata for EPUB). Unchanged works reuse the stored
//! `metadata_json.declared_series`, so incremental scans do no extra file I/O.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use vundabar_types::ReadFormat;

use super::comic_info;
use super::discover::DiscoveredFile;
use super::epub;
use super::fallback;
use super::work_meta::SeriesOrigin;
use crate::error::{AppError, AppResult};

/// A previously scanned local work (stat-gate + preserved metadata).
#[derive(Clone)]
pub(crate) struct ExistingWork {
    pub(crate) id: i64,
    pub(crate) fs_size: i64,
    pub(crate) fs_mtime_ns: i64,
    pub(crate) format: String,
    pub(crate) page_count: i64,
    pub(crate) chapter_count: i64,
    pub(crate) palette_seed: Option<i64>,
    pub(crate) metadata_json: Option<String>,
}

/// Parse `metadata_json` into an object map (malformed/absent → empty map).
pub(crate) fn metadata_map(raw: Option<&str>) -> serde_json::Map<String, Value> {
    raw.and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// Trimmed non-empty string value from a metadata map.
pub(crate) fn meta_str(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// True when admin review already applied external metadata to this work
/// (`metadata_json.metadata_source` is set by `identify_store`/auto-match).
pub(crate) fn is_external_meta(raw: Option<&str>) -> bool {
    metadata_map(raw)
        .get("metadata_source")
        .is_some_and(|value| value.as_str().is_some_and(|text| !text.trim().is_empty()))
}

/// Container-declared series for one file (used by the folder-majority vote).
#[derive(Debug, Clone)]
pub(crate) struct DeclaredSeries {
    pub(crate) title: String,
    pub(crate) source: String,
}

/// Resolved series assignment for one file + provenance for `metadata_json`.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedFileSeries {
    pub(crate) title: Option<String>,
    pub(crate) origin: SeriesOrigin,
    pub(crate) origin_source: Option<String>,
}

/// Cheap metadata probe for the folder-majority vote before extraction:
/// reads `ComicInfo.xml` (CBZ/CBR/CB7) or the EPUB OPF metadata only.
fn probe_declared_series(format: ReadFormat, path: &Path) -> Option<DeclaredSeries> {
    let (title, source) = match format {
        ReadFormat::Cbz | ReadFormat::Cbr | ReadFormat::Cb7 => {
            let info = comic_info::read_comic_info(path, format)?;
            if info.is_doujinshi() {
                return None;
            }
            let series = info.series?;
            if super::work_meta::is_generic_series(&series) {
                return None;
            }
            (series, "comicinfo")
        }
        ReadFormat::Epub => {
            let (series, _index) = epub::probe_series(path)?;
            (series, "opf")
        }
        _ => return None,
    };
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(DeclaredSeries {
        title: trimmed.to_owned(),
        source: source.to_owned(),
    })
}

/// Load each file's declared series: unchanged works reuse the stored
/// `metadata_json.declared_series`, everything else is probed off the async
/// runtime (bounded metadata-only reads).
async fn load_declared_series(
    files: &[DiscoveredFile],
    existing: &HashMap<String, ExistingWork>,
) -> AppResult<HashMap<String, Option<DeclaredSeries>>> {
    let mut declared: HashMap<String, Option<DeclaredSeries>> = HashMap::new();
    let mut to_probe: Vec<(String, ReadFormat, PathBuf)> = Vec::new();
    for file in files {
        let key = file.path.to_string_lossy().into_owned();
        let unchanged = existing
            .get(&key)
            .is_some_and(|work| work.fs_size == file.size && work.fs_mtime_ns == file.mtime_ns);
        if unchanged
            && let Some(raw) = existing
                .get(&key)
                .and_then(|work| work.metadata_json.as_deref())
        {
            let map = metadata_map(Some(raw));
            if map.contains_key("declared_series") {
                let value = meta_str(&map, "declared_series").map(|title| DeclaredSeries {
                    source: meta_str(&map, "declared_series_source")
                        .unwrap_or_else(|| "comicinfo".to_owned()),
                    title,
                });
                declared.insert(key, value);
                continue;
            }
        }
        to_probe.push((key, file.format, file.path.clone()));
    }
    if !to_probe.is_empty() {
        let probed = tokio::task::spawn_blocking(move || {
            to_probe
                .into_iter()
                .map(|(key, format, path)| (key, probe_declared_series(format, &path)))
                .collect::<HashMap<_, _>>()
        })
        .await
        .map_err(|err| AppError::internal(format!("metadata probe task failed: {err}")))?;
        declared.extend(probed);
    }
    Ok(declared)
}

/// Resolve series for every discovered file. See the module docs for the
/// folder-majority rule and the books/articles exception.
pub(crate) async fn resolve_file_series(
    library_kind: &str,
    files: &[DiscoveredFile],
    existing: &HashMap<String, ExistingWork>,
) -> AppResult<HashMap<String, ResolvedFileSeries>> {
    let folder_enabled = library_kind != "books";
    let declared = load_declared_series(files, existing).await?;
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    if folder_enabled {
        for (index, file) in files.iter().enumerate() {
            if let Some(folder) = &file.series_folder {
                groups.entry(folder.clone()).or_default().push(index);
            }
        }
    }
    let mut out: HashMap<String, ResolvedFileSeries> = HashMap::new();
    for (folder, indices) in &groups {
        let total = indices.len();
        let mut votes: HashMap<String, Vec<&DeclaredSeries>> = HashMap::new();
        for index in indices {
            let key = files[*index].path.to_string_lossy().into_owned();
            if let Some(series) = declared.get(&key).and_then(|value| value.as_ref()) {
                let normalized = vundabar_metadata::matcher::normalize_title(&series.title);
                if !normalized.is_empty() {
                    votes.entry(normalized).or_default().push(series);
                }
            }
        }
        // (agreeing count, normalized title, canonical raw spelling, source)
        let mut best: Option<(usize, String, String, String)> = None;
        for (normalized, entries) in votes {
            let mut spellings: HashMap<&str, usize> = HashMap::new();
            for entry in &entries {
                *spellings.entry(entry.title.as_str()).or_insert(0) += 1;
            }
            let raw = spellings
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(raw, _)| raw.to_owned())
                .unwrap_or_default();
            let source = entries
                .first()
                .map(|entry| entry.source.clone())
                .unwrap_or_default();
            let candidate = (entries.len(), normalized, raw, source);
            let better = match &best {
                None => true,
                Some((count, norm, _, _)) => {
                    candidate.0 > *count || (candidate.0 == *count && candidate.1 < *norm)
                }
            };
            if better {
                best = Some(candidate);
            }
        }
        let (title, origin, origin_source) = match best {
            Some((count, _, raw, source)) if count * 100 >= 60 * total => {
                (raw, SeriesOrigin::FolderMajority, Some(source))
            }
            _ => {
                let cleaned = files[indices[0]]
                    .series_title
                    .clone()
                    .unwrap_or_else(|| fallback::clean_folder_series(folder));
                (cleaned, SeriesOrigin::Folder, None)
            }
        };
        for index in indices {
            let key = files[*index].path.to_string_lossy().into_owned();
            out.insert(
                key.clone(),
                ResolvedFileSeries {
                    title: Some(title.clone()),
                    origin,
                    origin_source: origin_source.clone(),
                },
            );
        }
    }
    for file in files {
        let key = file.path.to_string_lossy().into_owned();
        if out.contains_key(&key) {
            continue;
        }
        let own = declared.get(&key).cloned().flatten();
        let (title, origin, origin_source) = match &own {
            Some(series) => (
                Some(series.title.clone()),
                SeriesOrigin::Metadata,
                Some(series.source.clone()),
            ),
            None => (None, SeriesOrigin::None, None),
        };
        out.insert(
            key,
            ResolvedFileSeries {
                title,
                origin,
                origin_source,
            },
        );
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    #[test]
    fn votes_pick_declared_majority_and_keep_divergent_works_grouped() {
        // Pure vote helper mirror is exercised through resolve in the scanner
        // integration tests; here we cover the normalization used for voting.
        assert_eq!(
            vundabar_metadata::matcher::normalize_title("The Apothecary Diaries"),
            vundabar_metadata::matcher::normalize_title("the apothecary diaries!")
        );
        assert_eq!(
            vundabar_metadata::matcher::normalize_title(
                "Konosuba: God's Blessing on This Wonderful World!"
            ),
            vundabar_metadata::matcher::normalize_title(
                "Konosuba - God's Blessing on This Wonderful World"
            )
        );
    }
}
