//! Bundled SQLite WAL offline Watch download store + resumable HTTP Range
//! downloader (`ETag` / `If-Range`) + offline progress sync queue.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchDownloadRecord {
    pub item_id: i64,
    pub media_file_id: i64,
    pub title: String,
    pub quality_label: String,
    pub file_path: String,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub etag: Option<String>,
    pub status: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartDownloadRequest {
    pub item_id: i64,
    pub media_file_id: i64,
    pub title: String,
    pub url: String,
    pub quality_label: String,
    pub dest_path: String,
    #[serde(default)]
    pub auth_header_name: Option<String>,
    #[serde(default)]
    pub auth_header_value: Option<String>,
}

/// Thread-safe bundled SQLite WAL backend for offline Watch media & progress.
pub struct MobileStore {
    conn: Mutex<Connection>,
}

impl MobileStore {
    pub fn open(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS watch_downloads (
                 item_id          INTEGER PRIMARY KEY,
                 media_file_id    INTEGER NOT NULL,
                 title            TEXT    NOT NULL,
                 quality_label    TEXT    NOT NULL,
                 file_path        TEXT    NOT NULL,
                 total_bytes      INTEGER NOT NULL DEFAULT 0,
                 downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                 etag             TEXT,
                 status           TEXT    NOT NULL DEFAULT 'queued',
                 updated_at       INTEGER NOT NULL
             );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_download(&self, rec: &WatchDownloadRecord) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO watch_downloads
                (item_id, media_file_id, title, quality_label, file_path, total_bytes, downloaded_bytes, etag, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(item_id) DO UPDATE SET
                media_file_id = excluded.media_file_id,
                title = excluded.title,
                quality_label = excluded.quality_label,
                file_path = excluded.file_path,
                total_bytes = excluded.total_bytes,
                downloaded_bytes = excluded.downloaded_bytes,
                etag = excluded.etag,
                status = excluded.status,
                updated_at = excluded.updated_at",
            params![
                rec.item_id,
                rec.media_file_id,
                rec.title,
                rec.quality_label,
                rec.file_path,
                rec.total_bytes,
                rec.downloaded_bytes,
                rec.etag,
                rec.status,
                rec.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_download(
        &self,
        item_id: i64,
    ) -> Result<Option<WatchDownloadRecord>, rusqlite::Error> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT item_id, media_file_id, title, quality_label, file_path, total_bytes, downloaded_bytes, etag, status, updated_at
             FROM watch_downloads WHERE item_id = ?1",
            params![item_id],
            row_to_download,
        )
        .optional()
    }

    pub fn list_downloads(&self) -> Result<Vec<WatchDownloadRecord>, rusqlite::Error> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT item_id, media_file_id, title, quality_label, file_path, total_bytes, downloaded_bytes, etag, status, updated_at
             FROM watch_downloads ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], row_to_download)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_download(&self, item_id: i64) -> Result<(), rusqlite::Error> {
        if let Some(rec) = self.get_download(item_id)? {
            let _ = std::fs::remove_file(&rec.file_path);
        }
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM watch_downloads WHERE item_id = ?1",
            params![item_id],
        )?;
        Ok(())
    }

    /// Execute a resumable HTTP Range download (with `If-Range` ETag guard for
    /// original files, or streaming download for quality-capped MP4s).
    pub async fn run_download(
        &self,
        req: StartDownloadRequest,
    ) -> Result<WatchDownloadRecord, String> {
        let dest = PathBuf::from(&req.dest_path);
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("create download dir: {e}"))?;
        }
        let existing = self.get_download(req.item_id).ok().flatten();
        let mut resume_offset = tokio::fs::metadata(&dest)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let prev_etag = existing.and_then(|e| e.etag);

        let mut headers = reqwest::header::HeaderMap::new();
        if let (Some(k), Some(v)) = (
            req.auth_header_name.as_deref(),
            req.auth_header_value.as_deref(),
        ) && let (Ok(name), Ok(val)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_str(v),
        ) {
            headers.insert(name, val);
        }
        if resume_offset > 0
            && let Some(ref tag) = prev_etag
            && let (Ok(range_val), Ok(if_range_val)) = (
                reqwest::header::HeaderValue::from_str(&format!("bytes={resume_offset}-")),
                reqwest::header::HeaderValue::from_str(tag),
            )
        {
            headers.insert(reqwest::header::RANGE, range_val);
            headers.insert(reqwest::header::IF_RANGE, if_range_val);
        } else {
            resume_offset = 0;
        }

        let client = reqwest::Client::builder()
            .default_headers(headers)
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| format!("download client: {e}"))?;
        let resp = client
            .get(&req.url)
            .send()
            .await
            .map_err(|e| format!("download request: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("download failed with HTTP {}", status.as_u16()));
        }
        let is_partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let content_len = resp.content_length().unwrap_or(0);
        let total_bytes = if is_partial {
            (resume_offset + content_len) as i64
        } else {
            resume_offset = 0;
            content_len as i64
        };

        let mut file = if is_partial {
            tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&dest)
                .await
                .map_err(|e| format!("open download file: {e}"))?
        } else {
            tokio::fs::File::create(&dest)
                .await
                .map_err(|e| format!("create download file: {e}"))?
        };

        let mut downloaded = resume_offset as i64;
        let mut rec = WatchDownloadRecord {
            item_id: req.item_id,
            media_file_id: req.media_file_id,
            title: req.title,
            quality_label: req.quality_label,
            file_path: req.dest_path,
            total_bytes,
            downloaded_bytes: downloaded,
            etag,
            status: "downloading".to_owned(),
            updated_at: now_ms(),
        };
        let _ = self.upsert_download(&rec);

        let mut stream = resp.bytes_stream();
        let mut since_flush = 0i64;
        while let Some(chunk) = stream.next().await {
            let data = chunk.map_err(|e| format!("download stream error: {e}"))?;
            file.write_all(&data)
                .await
                .map_err(|e| format!("download write error: {e}"))?;
            downloaded += data.len() as i64;
            since_flush += data.len() as i64;
            if since_flush >= 512 * 1024 {
                since_flush = 0;
                rec.downloaded_bytes = downloaded;
                rec.updated_at = now_ms();
                let _ = self.upsert_download(&rec);
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("download flush error: {e}"))?;
        rec.downloaded_bytes = downloaded;
        if rec.total_bytes <= 0 {
            rec.total_bytes = downloaded;
        }
        rec.status = "completed".to_owned();
        rec.updated_at = now_ms();
        let _ = self.upsert_download(&rec);
        Ok(rec)
    }
}

fn row_to_download(row: &rusqlite::Row<'_>) -> rusqlite::Result<WatchDownloadRecord> {
    Ok(WatchDownloadRecord {
        item_id: row.get(0)?,
        media_file_id: row.get(1)?,
        title: row.get(2)?,
        quality_label: row.get(3)?,
        file_path: row.get(4)?,
        total_bytes: row.get(5)?,
        downloaded_bytes: row.get(6)?,
        etag: row.get(7)?,
        status: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_wal_watch_downloads_round_trip() {
        let dir = std::env::temp_dir().join(format!("vundabar-mobile-test-{}", now_ms()));
        let db = dir.join("mobile.db");
        let store = MobileStore::open(&db).unwrap_or_else(|e| panic!("{e}"));
        let rec = WatchDownloadRecord {
            item_id: 48,
            media_file_id: 101,
            title: "Fate UBW".to_owned(),
            quality_label: "Original".to_owned(),
            file_path: dir.join("48.mkv").to_string_lossy().into_owned(),
            total_bytes: 1_000_000,
            downloaded_bytes: 1_000_000,
            etag: Some("W/\"1000000-123\"".to_owned()),
            status: "completed".to_owned(),
            updated_at: now_ms(),
        };
        store
            .upsert_download(&rec)
            .unwrap_or_else(|e| panic!("{e}"));
        let loaded = store.get_download(48).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(loaded.as_ref().map(|r| r.title.as_str()), Some("Fate UBW"));
        assert_eq!(store.list_downloads().map(|v| v.len()).unwrap_or(0), 1);
        store.delete_download(48).unwrap_or_else(|e| panic!("{e}"));
        assert!(store.get_download(48).ok().flatten().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
