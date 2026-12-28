//! Local disk artwork & manga-page cache owned by the headless desktop core.
//!
//! Two-tier Musika architecture:
//! - `cache` tier: bounded by `cache_limit_bytes` with LRU eviction.
//! - `permanent` tier: explicit offline downloads (never evicted by LRU or Purge Cache).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::fs;
use tokio::sync::Mutex;

use crate::client::VundabarClient;
use crate::protocol::DesktopSpace;
use crate::store::{ArtifactTier, DesktopStore};

/// Disk cache for covers, posters, backdrops, EPUB illustrations, and manga pages.
#[derive(Clone)]
pub struct CoverCache {
    dir: PathBuf,
    in_flight: Arc<Mutex<HashSet<String>>>,
}

impl CoverCache {
    /// Create a cover cache rooted at `cache_dir/covers`.
    #[must_use]
    pub fn new(cache_dir: &Path) -> Self {
        Self {
            dir: cache_dir.join("covers"),
            in_flight: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Resolve a server-relative asset URL into a cached local file path.
    pub async fn fetch(
        &self,
        client: &VundabarClient,
        asset_path: &str,
    ) -> Result<PathBuf, String> {
        self.fetch_with_ledger(
            client,
            asset_path,
            None,
            DesktopSpace::Read,
            ArtifactTier::Cache,
            None,
        )
        .await
    }

    /// Fetch an asset and optionally record it in the SQLite two-tier artifact ledger.
    pub async fn fetch_with_ledger(
        &self,
        client: &VundabarClient,
        asset_path: &str,
        store: Option<&DesktopStore>,
        space: DesktopSpace,
        tier: ArtifactTier,
        ledger_key_override: Option<&str>,
    ) -> Result<PathBuf, String> {
        let trimmed = asset_path.trim();
        if trimmed.is_empty() {
            return Err("empty asset path".to_owned());
        }
        let key = format!("{}{}", client.origin(), trimmed);
        let hash = fnv1a_128_hex(&key);
        let ledger_key = ledger_key_override.unwrap_or(&key);

        if let Some(existing) = self.find_existing(&hash).await {
            if let Some(st) = store {
                let _ = st.touch_artifact(ledger_key).await;
            }
            return Ok(existing);
        }

        let acquired = {
            let mut set = self.in_flight.lock().await;
            set.insert(hash.clone())
        };
        if !acquired {
            for _ in 0..30 {
                tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                if let Some(existing) = self.find_existing(&hash).await {
                    return Ok(existing);
                }
            }
            return Err("timed out waiting for concurrent cover fetch".to_owned());
        }

        let res = self.download_and_store(client, trimmed, &hash).await;
        {
            let mut set = self.in_flight.lock().await;
            set.remove(&hash);
        }
        let (path, byte_size) = res?;
        if let Some(st) = store {
            let _ = st
                .upsert_artifact(
                    ledger_key,
                    space,
                    tier,
                    &path.to_string_lossy(),
                    i64::try_from(byte_size).unwrap_or(i64::MAX),
                )
                .await;
            if tier == ArtifactTier::Cache
                && let Ok(prefs) = st.load_prefs().await
            {
                let _ = self.evict_lru(st, prefs.cache_limit_bytes).await;
            }
        }
        Ok(path)
    }

    /// Enforce `limit_bytes` strictly against `tier = 'cache'` entries.
    pub async fn evict_lru(&self, store: &DesktopStore, limit_bytes: i64) -> Result<u64, String> {
        let summary = store.ledger_summary().await.map_err(|e| e.to_string())?;
        if summary.cache_bytes <= limit_bytes {
            return Ok(0);
        }
        let mut excess = summary.cache_bytes - limit_bytes;
        let mut freed = 0u64;
        let candidates = store
            .list_lru_cache_artifacts(128)
            .await
            .map_err(|e| e.to_string())?;
        for row in candidates {
            if excess <= 0 {
                break;
            }
            let _ = fs::remove_file(&row.local_path).await;
            let _ = store.delete_artifact(&row.artifact_key).await;
            excess -= row.byte_size;
            freed = freed.saturating_add(u64::try_from(row.byte_size.max(0)).unwrap_or(0));
        }
        Ok(freed)
    }

    /// Delete all purgeable `cache` tier artifacts (never touches `permanent`).
    pub async fn purge_cache(&self, store: &DesktopStore) -> Result<u64, String> {
        let summary = store.ledger_summary().await.map_err(|e| e.to_string())?;
        let paths = store
            .clear_cache_artifacts()
            .await
            .map_err(|e| e.to_string())?;
        for p in paths {
            let _ = fs::remove_file(&p).await;
        }
        Ok(u64::try_from(summary.cache_bytes.max(0)).unwrap_or(0))
    }

    async fn find_existing(&self, hash: &str) -> Option<PathBuf> {
        for ext in ["jpg", "png", "webp", "gif", "img"] {
            let candidate = self.dir.join(format!("{hash}.{ext}"));
            if fs::metadata(&candidate).await.is_ok() {
                return Some(candidate);
            }
        }
        None
    }

    async fn download_and_store(
        &self,
        client: &VundabarClient,
        asset_path: &str,
        hash: &str,
    ) -> Result<(PathBuf, usize), String> {
        fs::create_dir_all(&self.dir)
            .await
            .map_err(|e| format!("create covers cache dir: {e}"))?;
        let (bytes, content_type) = client
            .get_bytes(asset_path)
            .await
            .map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Err("empty image response".to_owned());
        }
        let len = bytes.len();
        let ext = sniff_extension(&bytes, content_type.as_deref());
        let final_path = self.dir.join(format!("{hash}.{ext}"));
        let tmp_path = self.dir.join(format!(".{hash}.{}.tmp", std::process::id()));
        fs::write(&tmp_path, &bytes)
            .await
            .map_err(|e| format!("write cover cache: {e}"))?;
        fs::rename(&tmp_path, &final_path)
            .await
            .map_err(|e| format!("rename cover cache: {e}"))?;
        Ok((final_path, len))
    }
}

fn sniff_extension(bytes: &[u8], content_type: Option<&str>) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return "png";
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "jpg";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "webp";
    }
    if bytes.starts_with(b"GIF8") {
        return "gif";
    }
    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("png") {
            return "png";
        }
        if lower.contains("webp") {
            return "webp";
        }
        if lower.contains("jpeg") || lower.contains("jpg") {
            return "jpg";
        }
    }
    "jpg"
}

fn fnv1a_128_hex(input: &str) -> String {
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for byte in input.as_bytes() {
        hash ^= u128::from(*byte);
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    format!("{hash:032x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_and_hash_are_deterministic() {
        assert_eq!(sniff_extension(&[0x89, b'P', b'N', b'G'], None), "png");
        assert_eq!(sniff_extension(&[0xFF, 0xD8, 0xFF, 0xE0], None), "jpg");
        assert_eq!(sniff_extension(b"RIFF1234WEBP", None), "webp");
        let a = fnv1a_128_hex("http://127.0.0.1:8097/api/v1/watch/items/1/poster");
        let b = fnv1a_128_hex("http://127.0.0.1:8097/api/v1/watch/items/1/poster");
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
    }

    #[tokio::test]
    async fn evict_lru_and_purge_skip_permanent_tier() {
        let dir =
            std::env::temp_dir().join(format!("vundabar-desktop-cover-lru-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let Ok(store) = DesktopStore::open(&dir.join("state.db")).await else {
            panic!("open test store");
        };
        let perm_file = dir.join("perm.webp");
        let cache_a = dir.join("a.webp");
        let cache_b = dir.join("b.webp");
        assert!(std::fs::write(&perm_file, vec![1u8; 4096]).is_ok());
        assert!(std::fs::write(&cache_a, vec![2u8; 2048]).is_ok());
        assert!(std::fs::write(&cache_b, vec![3u8; 2048]).is_ok());

        assert!(
            store
                .upsert_artifact(
                    "perm:1",
                    DesktopSpace::Read,
                    ArtifactTier::Permanent,
                    &perm_file.to_string_lossy(),
                    4096,
                )
                .await
                .is_ok()
        );
        assert!(
            store
                .upsert_artifact(
                    "cache:a",
                    DesktopSpace::Watch,
                    ArtifactTier::Cache,
                    &cache_a.to_string_lossy(),
                    2048,
                )
                .await
                .is_ok()
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        assert!(
            store
                .upsert_artifact(
                    "cache:b",
                    DesktopSpace::Watch,
                    ArtifactTier::Cache,
                    &cache_b.to_string_lossy(),
                    2048,
                )
                .await
                .is_ok()
        );

        let cache = CoverCache::new(&dir);
        let Ok(freed) = cache.evict_lru(&store, 2048).await else {
            panic!("evict_lru failed");
        };
        assert_eq!(freed, 2048);
        assert!(!cache_a.exists());
        assert!(cache_b.exists());
        assert!(perm_file.exists());

        let Ok(purged) = cache.purge_cache(&store).await else {
            panic!("purge_cache failed");
        };
        assert_eq!(purged, 2048);
        assert!(!cache_b.exists());
        assert!(perm_file.exists());

        store.checkpoint_truncate().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
