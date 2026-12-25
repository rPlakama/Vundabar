//! Scan-time artwork + palette refresh pass for Watch.
//!
//! Runs after persistence for **every** discovered file (including
//! stat-gate-skipped ones), so a wiped `media.db` / cache directory heals on
//! the next scan and removed artwork disappears. Series artwork is cached from
//! the series folder; film artwork from the film folder; season artwork from a
//! `Season NN` folder when present. Episodes without their own palette inherit
//! the series palette (poster first). Nothing is written into the library root.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vundabar_probe::{ParsedKind, parse_watch_path};

use crate::error::AppResult;
use crate::state::AppState;
use crate::watch::artwork_store::{self, EntryPalette, ITEM_KIND, SERIES_KIND};
use crate::watch::scanner_fs::DiscoveredFile;

struct ItemPlan {
    item_id: i64,
    series_id: Option<i64>,
    /// Directory (relative to the root) to look for item-level artwork; `None`
    /// for episodes that only inherit series artwork.
    own_dir: Option<String>,
}

fn join_rel(root: &Path, rel: &str) -> PathBuf {
    if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    }
}

/// Update `palette_seed` only when it actually changed (keeps re-scans write
/// free for unchanged entries).
async fn set_palette_seed(
    state: &AppState,
    table: &'static str,
    id: i64,
    seed: Option<i64>,
) -> AppResult<()> {
    let sql =
        format!("UPDATE {table} SET palette_seed = ?1 WHERE id = ?2 AND palette_seed IS NOT ?1");
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(seed)
        .bind(id)
        .execute(state.db.library())
        .await?;
    Ok(())
}

/// Refresh artwork caches + palettes for all files of a scan.
pub async fn refresh_artwork(
    state: &Arc<AppState>,
    root: &Path,
    files: &[DiscoveredFile],
    file_items: &HashMap<String, i64>,
    item_series: &HashMap<i64, Option<i64>>,
) -> AppResult<()> {
    let mut series_dirs: BTreeMap<i64, String> = BTreeMap::new();
    let mut plans: Vec<ItemPlan> = Vec::new();
    let mut seen_items: HashSet<i64> = HashSet::new();

    for file in files {
        let Some(&item_id) = file_items.get(&file.abs_key) else {
            continue;
        };
        if !seen_items.insert(item_id) {
            continue;
        }
        let parsed = parse_watch_path(Path::new(&file.rel_key));
        let series_id = item_series.get(&item_id).copied().flatten();
        match parsed.kind {
            ParsedKind::Film => plans.push(ItemPlan {
                item_id,
                series_id: None,
                own_dir: Some(parsed.media_dir),
            }),
            ParsedKind::Episode => {
                if let Some(series_id) = series_id
                    && let Some(rel) = parsed.series_dir.as_deref().filter(|d| !d.is_empty())
                {
                    series_dirs
                        .entry(series_id)
                        .or_insert_with(|| rel.to_owned());
                }
                // Season-specific artwork (e.g. a poster inside `Season 01`);
                // otherwise the series artwork + palette are inherited.
                let own_dir = parsed
                    .season_dir
                    .as_ref()
                    .filter(|_| parsed.media_dir != parsed.series_dir.clone().unwrap_or_default())
                    .map(|_| parsed.media_dir.clone());
                plans.push(ItemPlan {
                    item_id,
                    series_id,
                    own_dir,
                });
            }
        }
    }

    // 1. Series artwork + palette.
    let mut series_palettes: HashMap<i64, EntryPalette> = HashMap::new();
    for (series_id, rel) in &series_dirs {
        let dir = join_rel(root, rel);
        let palette =
            artwork_store::ensure_entry_artwork(state, root, SERIES_KIND, *series_id, &dir).await?;
        let seed = palette.as_ref().map(|p| i64::from(p.seed));
        set_palette_seed(state, "watch_series", *series_id, seed).await?;
        if let Some(palette) = palette {
            series_palettes.insert(*series_id, palette);
        }
    }

    // 2. Item artwork (films / season folders) + palette inheritance.
    for plan in &plans {
        let own_palette = match &plan.own_dir {
            Some(rel) => {
                let dir = join_rel(root, rel);
                artwork_store::ensure_entry_artwork(state, root, ITEM_KIND, plan.item_id, &dir)
                    .await?
            }
            None => {
                artwork_store::clear_entry_artwork(state, ITEM_KIND, plan.item_id).await?;
                artwork_store::existing_entry_palette(state, ITEM_KIND, plan.item_id).await?
            }
        };
        if let Some(palette) = own_palette {
            set_palette_seed(
                state,
                "watch_items",
                plan.item_id,
                Some(i64::from(palette.seed)),
            )
            .await?;
        } else if let Some(series_id) = plan.series_id
            && let Some(palette) = series_palettes.get(&series_id)
        {
            artwork_store::copy_palette_to_item(state, plan.item_id, palette).await?;
            set_palette_seed(
                state,
                "watch_items",
                plan.item_id,
                Some(i64::from(palette.seed)),
            )
            .await?;
        } else {
            set_palette_seed(state, "watch_items", plan.item_id, None).await?;
        }
    }
    Ok(())
}
