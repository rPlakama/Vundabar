//! Shared read-only media file opening and bounded streaming helpers.
//!
//! Eliminates double `metadata` + `open` path lookups on hot streaming paths,
//! applies Linux `posix_fadvise(2)` hints matching the range access pattern,
//! and routes large sequential reads through `RWF_DONTCACHE` when supported so
//! movie playback does not evict SQLite or container-index page cache.

use std::io::Seek as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use bytes::Bytes;
use futures_util::StreamExt as _;
use tokio::io::AsyncReadExt as _;
use tokio_util::io::ReaderStream;

use super::linux_io;

/// Default bounded stream chunk size (64 KiB, aligned with IPC framing).
pub const DEFAULT_STREAM_CHUNK_BYTES: usize = vundabar_bridge_proto::MAX_STREAM_CHUNK_BYTES;

/// Larger chunk size (256 KiB) for direct sequential media streaming.
pub const DIRECT_STREAM_CHUNK_BYTES: usize = 256 * 1024;

/// Minimum stream buffer capacity enforced by [`stream_file_body`].
const MIN_STREAM_CHUNK_BYTES: usize = 4096;

/// Access-pattern hint passed to `posix_fadvise` and page-cache policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadHint {
    Sequential { start: u64, len: u64 },
    Probe { start: u64, len: u64 },
    BulkDownload,
}

/// A read-only media file opened once with `fstat` metadata already captured.
#[derive(Debug)]
pub struct OpenedMedia {
    pub file: std::fs::File,
    pub len: u64,
    pub mtime_ms: Option<i64>,
    pub dev_t: u64,
}

/// Abstraction over read-only media open + response body construction.
pub trait MediaReaderBackend: Send + Sync + 'static {
    fn open_readonly(
        &self,
        path: &Path,
        start: u64,
        len: u64,
        hint: ReadHint,
    ) -> std::io::Result<OpenedMedia>;

    fn build_body(&self, opened: OpenedMedia, start: u64, len: u64, hint: ReadHint) -> Body;
}

/// Default buffered / `RWF_DONTCACHE`-aware media streaming backend.
#[derive(Debug, Default, Clone, Copy)]
pub struct BufferedStreamBackend;

impl MediaReaderBackend for BufferedStreamBackend {
    fn open_readonly(
        &self,
        path: &Path,
        start: u64,
        len: u64,
        hint: ReadHint,
    ) -> std::io::Result<OpenedMedia> {
        open_media_readonly_sync(path, start, len, hint)
    }

    fn build_body(&self, opened: OpenedMedia, start: u64, len: u64, hint: ReadHint) -> Body {
        stream_opened_range(opened, start, len, hint)
    }
}

/// Classify a byte range into a small random probe vs sequential stream.
#[must_use]
pub fn classify_range_hint(start: u64, len: u64, total: u64) -> ReadHint {
    if len <= DIRECT_STREAM_CHUNK_BYTES as u64 && len < total {
        ReadHint::Probe { start, len }
    } else {
        ReadHint::Sequential { start, len }
    }
}

fn open_media_readonly_sync(
    path: &Path,
    start: u64,
    len: u64,
    hint: ReadHint,
) -> std::io::Result<OpenedMedia> {
    let mut file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "media file is not a regular file",
        ));
    }
    if start > 0 {
        let _ = file.seek(std::io::SeekFrom::Start(start))?;
    }
    if len > 0 {
        linux_io::advise_range(&file, start, len, hint);
    }
    Ok(OpenedMedia {
        file,
        len: meta.len(),
        mtime_ms: crate::db::file_mtime_ms(&meta),
        dev_t: meta.dev(),
    })
}

/// Open a media file strictly read-only, `fstat` it, optionally seek, and
/// issue `posix_fadvise` in a single `spawn_blocking` hop.
pub async fn open_media_readonly(
    path: PathBuf,
    start: u64,
    len: u64,
    hint: ReadHint,
) -> std::io::Result<OpenedMedia> {
    tokio::task::spawn_blocking(move || open_media_readonly_sync(&path, start, len, hint))
        .await
        .map_err(std::io::Error::other)?
}

/// Stream up to `limit` bytes from `file` with bounded chunk capacity.
pub fn stream_file_body(file: tokio::fs::File, limit: u64, chunk_bytes: usize) -> Body {
    let capacity = chunk_bytes.clamp(MIN_STREAM_CHUNK_BYTES, DIRECT_STREAM_CHUNK_BYTES);
    Body::from_stream(ReaderStream::with_capacity(file.take(limit), capacity))
}

struct UncachedState {
    file: Arc<std::fs::File>,
    dev_t: u64,
    offset: u64,
    remaining: u64,
    buf: Vec<u8>,
    advised: bool,
}

fn stream_uncached(file: std::fs::File, dev_t: u64, start: u64, len: u64, hint: ReadHint) -> Body {
    let state = UncachedState {
        file: Arc::new(file),
        dev_t,
        offset: start,
        remaining: len,
        buf: vec![0u8; DIRECT_STREAM_CHUNK_BYTES],
        advised: false,
    };
    let stream = futures_util::stream::unfold(state, move |mut st| async move {
        if st.remaining == 0 {
            return None;
        }
        let mut buf = std::mem::take(&mut st.buf);
        let want = usize::try_from(st.remaining.min(buf.len() as u64)).unwrap_or(buf.len());
        let file = Arc::clone(&st.file);
        let dev_t = st.dev_t;
        let offset = st.offset;
        let remaining = st.remaining;
        let do_advise = !st.advised;
        st.advised = true;
        let joined = tokio::task::spawn_blocking(move || {
            if do_advise {
                linux_io::advise_range(&file, offset, remaining, hint);
            }
            let res = linux_io::read_at_uncached(&file, dev_t, offset, &mut buf[..want]);
            (buf, res)
        })
        .await;
        match joined {
            Ok((buf, Ok(0))) => {
                let _ = buf;
                None
            }
            Ok((buf, Ok(n))) => {
                let bytes = Bytes::copy_from_slice(&buf[..n]);
                st.buf = buf;
                st.offset = st.offset.saturating_add(n as u64);
                st.remaining = st.remaining.saturating_sub(n as u64);
                Some((Ok::<Bytes, std::io::Error>(bytes), st))
            }
            Ok((buf, Err(err))) => {
                st.buf = buf;
                st.remaining = 0;
                Some((Err(err), st))
            }
            Err(join_err) => {
                st.remaining = 0;
                Some((Err(std::io::Error::other(join_err)), st))
            }
        }
    });
    Body::from_stream(stream)
}

enum BufferedState {
    Start {
        file: Option<std::fs::File>,
        start: u64,
        len: u64,
        chunk_bytes: usize,
        hint: ReadHint,
    },
    Reading(ReaderStream<tokio::io::Take<tokio::fs::File>>),
    Done,
}

fn stream_buffered_from_offset(
    file: std::fs::File,
    start: u64,
    len: u64,
    chunk_bytes: usize,
    hint: ReadHint,
) -> Body {
    let capacity = chunk_bytes.clamp(MIN_STREAM_CHUNK_BYTES, DIRECT_STREAM_CHUNK_BYTES);
    let initial = BufferedState::Start {
        file: Some(file),
        start,
        len,
        chunk_bytes: capacity,
        hint,
    };
    let stream = futures_util::stream::unfold(initial, |state| async move {
        match state {
            BufferedState::Start {
                file: Some(file),
                start,
                len,
                chunk_bytes,
                hint,
            } => {
                let joined = tokio::task::spawn_blocking(move || {
                    let mut file = file;
                    linux_io::advise_range(&file, start, len, hint);
                    if start > 0 {
                        let _ = file.seek(std::io::SeekFrom::Start(start))?;
                    }
                    Ok::<std::fs::File, std::io::Error>(file)
                })
                .await;
                let file = match joined {
                    Ok(Ok(file)) => file,
                    Ok(Err(err)) => return Some((Err(err), BufferedState::Done)),
                    Err(err) => {
                        return Some((Err(std::io::Error::other(err)), BufferedState::Done));
                    }
                };
                let mut reader = ReaderStream::with_capacity(
                    tokio::fs::File::from_std(file).take(len),
                    chunk_bytes,
                );
                reader
                    .next()
                    .await
                    .map(|item| (item, BufferedState::Reading(reader)))
            }
            BufferedState::Start { file: None, .. } | BufferedState::Done => None,
            BufferedState::Reading(mut reader) => reader
                .next()
                .await
                .map(|item| (item, BufferedState::Reading(reader))),
        }
    });
    Body::from_stream(stream)
}

/// Convert an [`OpenedMedia`] handle into an HTTP streaming [`Body`].
///
/// Large sequential reads use `preadv2(..., RWF_DONTCACHE)` when available on
/// the backing filesystem; `Probe` ranges always stay buffered to keep MP4
/// `moov` and MKV Cues warm in the page cache.
pub fn stream_opened_range(opened: OpenedMedia, start: u64, len: u64, hint: ReadHint) -> Body {
    if len == 0 {
        return Body::empty();
    }
    let use_dontcache = matches!(hint, ReadHint::Sequential { .. })
        && len > DIRECT_STREAM_CHUNK_BYTES as u64
        && linux_io::pread_dontcache_available(opened.dev_t);
    if use_dontcache {
        return stream_uncached(opened.file, opened.dev_t, start, len, hint);
    }
    let chunk_bytes = match hint {
        ReadHint::Probe { .. } => usize::try_from(len)
            .unwrap_or(DEFAULT_STREAM_CHUNK_BYTES)
            .clamp(MIN_STREAM_CHUNK_BYTES, DEFAULT_STREAM_CHUNK_BYTES),
        ReadHint::Sequential { .. } | ReadHint::BulkDownload => DIRECT_STREAM_CHUNK_BYTES,
    };
    stream_buffered_from_offset(opened.file, start, len, chunk_bytes, hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_small_partial_ranges_as_probe() {
        assert_eq!(
            classify_range_hint(0, 64 * 1024, 10 * 1024 * 1024),
            ReadHint::Probe {
                start: 0,
                len: 64 * 1024
            }
        );
        assert_eq!(
            classify_range_hint(0, 1024 * 1024, 10 * 1024 * 1024),
            ReadHint::Sequential {
                start: 0,
                len: 1024 * 1024
            }
        );
        assert_eq!(
            classify_range_hint(0, 1024, 1024),
            ReadHint::Sequential {
                start: 0,
                len: 1024
            }
        );
    }
}
