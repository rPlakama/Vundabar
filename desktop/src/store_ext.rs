//! Extension CRUD methods on [`DesktopStore`] for preferences and LRU cache eviction.

use sqlx::Row;

use crate::prefs::{DesktopPrefs, MpvPrefs, ThemeModePref};
use crate::store::{DesktopStore, StoreError, now_ms};

/// Cache artifact row returned for LRU eviction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheArtifactRow {
    pub artifact_key: String,
    pub local_path: String,
    pub byte_size: i64,
}

impl DesktopStore {
    /// Load persisted [`DesktopPrefs`], returning defaults if no row exists yet.
    pub async fn load_prefs(&self) -> Result<DesktopPrefs, StoreError> {
        let row = sqlx::query(
            "SELECT theme_mode, locale, novel_prefs_json, manga_prefs_json, mpv_prefs_json,
                    cache_limit_bytes, last_route_json, window_state_json
             FROM desktop_prefs WHERE id = 1",
        )
        .fetch_optional(self.pool())
        .await?;
        let Some(row) = row else {
            return Ok(DesktopPrefs::default());
        };
        let theme_raw: String = row.try_get("theme_mode")?;
        let mpv_raw: String = row.try_get("mpv_prefs_json")?;
        let mpv_prefs: MpvPrefs = serde_json::from_str(&mpv_raw).unwrap_or_default();
        Ok(DesktopPrefs {
            theme_mode: ThemeModePref::parse(&theme_raw),
            locale: row.try_get("locale")?,
            novel_prefs_json: row.try_get("novel_prefs_json")?,
            manga_prefs_json: row.try_get("manga_prefs_json")?,
            mpv_prefs: mpv_prefs.clamped(),
            cache_limit_bytes: row
                .try_get::<i64, _>("cache_limit_bytes")?
                .max(32 * 1024 * 1024),
            last_route_json: row.try_get("last_route_json")?,
            window_state_json: row.try_get("window_state_json")?,
        })
    }

    /// Persist [`DesktopPrefs`].
    pub async fn save_prefs(&self, prefs: &DesktopPrefs) -> Result<(), StoreError> {
        let mpv_json = serde_json::to_string(&prefs.mpv_prefs.clone().clamped())?;
        sqlx::query(
            "INSERT INTO desktop_prefs (
               id, theme_mode, locale, novel_prefs_json, manga_prefs_json,
               mpv_prefs_json, cache_limit_bytes, last_route_json, window_state_json, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               theme_mode = excluded.theme_mode,
               locale = excluded.locale,
               novel_prefs_json = excluded.novel_prefs_json,
               manga_prefs_json = excluded.manga_prefs_json,
               mpv_prefs_json = excluded.mpv_prefs_json,
               cache_limit_bytes = excluded.cache_limit_bytes,
               last_route_json = excluded.last_route_json,
               window_state_json = excluded.window_state_json,
               updated_at = excluded.updated_at",
        )
        .bind(prefs.theme_mode.as_str())
        .bind(&prefs.locale)
        .bind(&prefs.novel_prefs_json)
        .bind(&prefs.manga_prefs_json)
        .bind(mpv_json)
        .bind(prefs.cache_limit_bytes.max(32 * 1024 * 1024))
        .bind(&prefs.last_route_json)
        .bind(&prefs.window_state_json)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// List oldest purgeable `cache` tier artifacts (never touches `permanent`).
    pub async fn list_lru_cache_artifacts(
        &self,
        limit: i64,
    ) -> Result<Vec<CacheArtifactRow>, StoreError> {
        let rows = sqlx::query(
            "SELECT artifact_key, local_path, byte_size FROM offline_artifacts
             WHERE tier = 'cache' ORDER BY updated_at ASC LIMIT ?1",
        )
        .bind(limit.max(1))
        .fetch_all(self.pool())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(CacheArtifactRow {
                artifact_key: r.try_get("artifact_key")?,
                local_path: r.try_get("local_path")?,
                byte_size: r.try_get("byte_size")?,
            });
        }
        Ok(out)
    }

    /// Remove one artifact row by key.
    pub async fn delete_artifact(&self, key: &str) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM offline_artifacts WHERE artifact_key = ?1")
            .bind(key)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Delete all purgeable `cache` tier artifact rows and return their local paths.
    pub async fn clear_cache_artifacts(&self) -> Result<Vec<String>, StoreError> {
        let rows = sqlx::query("SELECT local_path FROM offline_artifacts WHERE tier = 'cache'")
            .fetch_all(self.pool())
            .await?;
        let mut paths = Vec::with_capacity(rows.len());
        for r in rows {
            paths.push(r.try_get::<String, _>("local_path")?);
        }
        sqlx::query("DELETE FROM offline_artifacts WHERE tier = 'cache'")
            .execute(self.pool())
            .await?;
        Ok(paths)
    }

    /// Touch an artifact's `updated_at` timestamp for LRU accounting.
    pub async fn touch_artifact(&self, key: &str) -> Result<(), StoreError> {
        sqlx::query("UPDATE offline_artifacts SET updated_at = ?2 WHERE artifact_key = ?1")
            .bind(key)
            .bind(now_ms())
            .execute(self.pool())
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::fs;

    #[tokio::test]
    async fn desktop_prefs_roundtrip_and_lru_excludes_permanent() {
        let dir = env::temp_dir().join(format!(
            "vundabar-desktop-prefs-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        assert!(fs::create_dir_all(&dir).is_ok());
        let db = dir.join("state.db");
        let Ok(store) = DesktopStore::open(&db).await else {
            panic!("failed to open test store");
        };

        let mut prefs = DesktopPrefs {
            theme_mode: ThemeModePref::Light,
            locale: "pt-BR".to_owned(),
            cache_limit_bytes: 128 * 1024 * 1024,
            ..DesktopPrefs::default()
        };
        prefs.mpv_prefs.default_speed = 1.5;
        prefs.mpv_prefs.default_volume = 85.0;
        prefs.mpv_prefs.hwdec = false;
        assert!(store.save_prefs(&prefs).await.is_ok());

        let Ok(loaded) = store.load_prefs().await else {
            panic!("failed to load saved prefs");
        };
        assert_eq!(loaded.theme_mode, ThemeModePref::Light);
        assert_eq!(loaded.locale, "pt-BR");
        assert_eq!(loaded.cache_limit_bytes, 128 * 1024 * 1024);
        assert!((loaded.mpv_prefs.default_speed - 1.5).abs() < 0.01);
        assert!((loaded.mpv_prefs.default_volume - 85.0).abs() < 0.01);
        assert!(!loaded.mpv_prefs.hwdec);

        // Verify LRU listing strictly excludes permanent tier rows.
        assert!(
            store
                .upsert_artifact(
                    "perm:1",
                    crate::protocol::DesktopSpace::Read,
                    crate::store::ArtifactTier::Permanent,
                    "/tmp/perm1.cbz",
                    5000,
                )
                .await
                .is_ok()
        );
        assert!(
            store
                .upsert_artifact(
                    "cache:1",
                    crate::protocol::DesktopSpace::Watch,
                    crate::store::ArtifactTier::Cache,
                    "/tmp/cache1.webp",
                    1000,
                )
                .await
                .is_ok()
        );
        let Ok(rows) = store.list_lru_cache_artifacts(10).await else {
            panic!("failed to list lru artifacts");
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact_key, "cache:1");

        store.checkpoint_truncate().await;
        let _ = fs::remove_dir_all(&dir);
    }
}
