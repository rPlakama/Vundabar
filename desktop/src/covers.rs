//! Local disk artwork & manga-page cache owned by the headless desktop core.
//!
//! Fetches authenticated images from `/api/v1/*` via [`VundabarClient`], writes
//! them atomically into `$XDG_CACHE_HOME/vundabar-desktop/covers/`, deduplicates
//! concurrent requests, and returns local [`PathBuf`] paths so the disposable
//! GPUI child renders crisp artwork directly via `gpui::img(path)`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::fs;
use tokio::sync::Mutex;

use crate::client::VundabarClient;

/// Disk cache for covers, posters, backdrops and fixed-page reader images.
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

    /// Resolve a server-relative asset URL (e.g. `/api/v1/watch/items/1/poster`)
    /// into a cached local file path, downloading it if missing.
    pub async fn fetch(
        &self,
        client: &VundabarClient,
        asset_path: &str,
    ) -> Result<PathBuf, String> {
        let trimmed = asset_path.trim();
        if trimmed.is_empty() {
            return Err("empty asset path".to_owned());
        }
        let key = format!("{}{}", client.origin(), trimmed);
        let hash = fnv1a_128_hex(&key);

        if let Some(existing) = self.find_existing(&hash).await {
            return Ok(existing);
        }

        // Deduplicate concurrent fetches for the same URL.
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
        res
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
    ) -> Result<PathBuf, String> {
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
        let ext = sniff_extension(&bytes, content_type.as_deref());
        let final_path = self.dir.join(format!("{hash}.{ext}"));
        let tmp_path = self
            .dir
            .join(format!(".{hash}.{}.tmp", std::process::id()));
        fs::write(&tmp_path, &bytes)
            .await
            .map_err(|e| format!("write cover cache: {e}"))?;
        fs::rename(&tmp_path, &final_path)
            .await
            .map_err(|e| format!("rename cover cache: {e}"))?;
        Ok(final_path)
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
        assert_eq!(
            sniff_extension(b"RIFF1234WEBP", None),
            "webp"
        );
        let a = fnv1a_128_hex("http://127.0.0.1:8097/api/v1/watch/items/1/poster");
        let b = fnv1a_128_hex("http://127.0.0.1:8097/api/v1/watch/items/1/poster");
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
    }
}
