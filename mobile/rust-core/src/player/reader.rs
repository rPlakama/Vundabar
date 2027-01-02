//! Unified [`MediaSource`] facade and the bounded sliding-window
//! [`StreamReader`] used by all streaming demuxers.

use std::path::Path;
use std::sync::Arc;

use crate::player::http::{HttpAuth, HttpConfig};
use crate::player::source::{
    DEFAULT_STREAM_WINDOW, HttpRangeSource, LocalFileSource, MAX_SINGLE_READ_BYTES,
    MAX_STREAM_WINDOW, RangeStats, SourceError,
};

/// Random-access source used by all streaming demuxers.
pub enum MediaSource {
    Local(LocalFileSource),
    Http(HttpRangeSource),
}

impl MediaSource {
    /// Open a queue item's URL as either a local file or HTTP Range source.
    pub async fn open(
        url: &str,
        is_local_file: bool,
        auth: HttpAuth,
        config: HttpConfig,
    ) -> Result<Arc<Self>, SourceError> {
        if is_local_file {
            Ok(Arc::new(Self::Local(LocalFileSource::open(Path::new(
                url,
            ))?)))
        } else {
            Ok(Arc::new(Self::Http(HttpRangeSource::new(
                url.to_owned(),
                auth,
                config,
            )?)))
        }
    }

    #[must_use]
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    #[must_use]
    pub fn known_len(&self) -> Option<u64> {
        match self {
            Self::Local(local) => Some(local.len()),
            Self::Http(http) => http.known_len(),
        }
    }

    #[must_use]
    pub fn range_stats(&self) -> Option<RangeStats> {
        match self {
            Self::Local(_) => None,
            Self::Http(http) => Some(http.stats()),
        }
    }

    pub async fn total_len(&self) -> Result<u64, SourceError> {
        match self {
            Self::Local(local) => Ok(local.len()),
            Self::Http(http) => http.total_len().await,
        }
    }

    pub async fn read_at(&self, offset: u64, len: usize) -> Result<Vec<u8>, SourceError> {
        match self {
            Self::Local(local) => local.read_at(offset, len).await,
            Self::Http(http) => http.read_at(offset, len).await,
        }
    }
}

/// Sliding-window cursor over a [`MediaSource`]. All reads are bounded:
/// sequential parser traffic uses one window (`DEFAULT_STREAM_WINDOW`) per
/// refill; large payloads (media samples) bypass the window with at most
/// [`MAX_SINGLE_READ_BYTES`] per request.
pub struct StreamReader {
    source: Arc<MediaSource>,
    pos: u64,
    window: usize,
    buf_start: u64,
    buf: Vec<u8>,
    cursor: usize,
}

impl StreamReader {
    #[must_use]
    pub fn new(source: Arc<MediaSource>, pos: u64) -> Self {
        Self::with_window(source, pos, DEFAULT_STREAM_WINDOW)
    }

    #[must_use]
    pub fn with_window(source: Arc<MediaSource>, pos: u64, window: usize) -> Self {
        let window = window.clamp(1, MAX_STREAM_WINDOW);
        Self {
            source,
            pos,
            window,
            buf_start: pos,
            buf: Vec::new(),
            cursor: 0,
        }
    }

    #[must_use]
    pub fn source(&self) -> &Arc<MediaSource> {
        &self.source
    }

    #[must_use]
    pub fn position(&self) -> u64 {
        self.pos
    }

    #[must_use]
    pub fn window(&self) -> usize {
        self.window
    }

    #[must_use]
    pub fn buffered_ahead(&self) -> usize {
        self.buf.len().saturating_sub(self.cursor)
    }

    pub async fn total_len(&mut self) -> Result<u64, SourceError> {
        self.source.total_len().await
    }

    /// Known total length without issuing a network probe.
    #[must_use]
    pub fn known_total_len(&self) -> Option<u64> {
        self.source.known_len()
    }

    /// Reposition the cursor. Reuses the current window when the target lies
    /// inside it, otherwise drops the window so the next read fetches there.
    pub fn seek(&mut self, pos: u64) {
        let buf_end = self.buf_start.saturating_add(self.buf.len() as u64);
        if pos >= self.buf_start && pos <= buf_end {
            self.cursor = (pos - self.buf_start) as usize;
        } else {
            self.buf.clear();
            self.buf_start = pos;
            self.cursor = 0;
        }
        self.pos = pos;
    }

    /// Advance without reading (the source supports random access, so skipping
    /// is O(1) and never downloads skipped bytes).
    pub fn skip(&mut self, n: u64) {
        self.seek(self.pos.saturating_add(n));
    }

    fn compact(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let remaining = self.buf.len().saturating_sub(self.cursor);
        if remaining == 0 {
            self.buf.clear();
        } else {
            self.buf.copy_within(self.cursor.., 0);
            self.buf.truncate(remaining);
        }
        self.buf_start = self.pos;
        self.cursor = 0;
    }

    /// Ensure at least `need` bytes starting at the current position are
    /// buffered. `need` is capped at [`MAX_STREAM_WINDOW`].
    pub async fn ensure_buffered(&mut self, need: usize) -> Result<usize, SourceError> {
        if self.buffered_ahead() >= need {
            return Ok(self.buffered_ahead());
        }
        let need = need.min(MAX_STREAM_WINDOW);
        self.compact();
        let target = need.max(self.window).min(MAX_STREAM_WINDOW);
        while self.buf.len() < need {
            let want = (target - self.buf.len()).min(MAX_SINGLE_READ_BYTES);
            if want == 0 {
                break;
            }
            let chunk = self
                .source
                .read_at(self.buf_start + self.buf.len() as u64, want)
                .await?;
            if chunk.is_empty() {
                break;
            }
            let short = chunk.len() < want;
            self.buf.extend_from_slice(&chunk);
            if short {
                break;
            }
        }
        self.pos = self.buf_start + self.cursor as u64;
        Ok(self.buffered_ahead())
    }

    /// Peek exactly `len` bytes without consuming them (or fail with a short
    /// read at EOF).
    pub async fn peek(&mut self, len: usize) -> Result<&[u8], SourceError> {
        if len > MAX_STREAM_WINDOW {
            return Err(SourceError::ReadTooLarge {
                requested: len,
                limit: MAX_STREAM_WINDOW,
            });
        }
        let available = self.ensure_buffered(len).await?;
        if available < len {
            return Err(SourceError::ShortRead {
                expected: len,
                actual: available,
            });
        }
        Ok(&self.buf[self.cursor..self.cursor + len])
    }

    /// Peek up to `max` bytes that are currently available (at least attempts
    /// one window refill). Returns an empty slice at EOF.
    pub async fn peek_up_to(&mut self, max: usize) -> Result<&[u8], SourceError> {
        let max = max.min(MAX_STREAM_WINDOW);
        if self.buffered_ahead() == 0 {
            let _ = self.ensure_buffered(1).await?;
        }
        let available = self.buffered_ahead().min(max);
        Ok(&self.buf[self.cursor..self.cursor + available])
    }

    /// Consume `n` bytes that were buffered by a preceding `peek*` call.
    pub fn consume(&mut self, n: usize) {
        self.cursor = (self.cursor + n).min(self.buf.len());
        self.pos = self.buf_start + self.cursor as u64;
    }

    /// Read exactly `out.len()` bytes, updating the cursor.
    pub async fn read_exact_into(&mut self, out: &mut [u8]) -> Result<(), SourceError> {
        let total = out.len();
        let mut done = 0usize;
        let buffered = self.buffered_ahead();
        let from_buf = buffered.min(total);
        if from_buf > 0 {
            out[..from_buf].copy_from_slice(&self.buf[self.cursor..self.cursor + from_buf]);
            self.cursor += from_buf;
            self.pos += from_buf as u64;
            done += from_buf;
        }
        if done == total {
            return Ok(());
        }
        if self.buffered_ahead() == 0 && total - done >= self.window {
            // Large payload: bypass the window, each request <= 4 MiB.
            while done < total {
                let want = (total - done).min(MAX_SINGLE_READ_BYTES);
                let chunk = self.source.read_at(self.pos, want).await?;
                if chunk.is_empty() {
                    return Err(SourceError::ShortRead {
                        expected: total,
                        actual: done,
                    });
                }
                let take = chunk.len().min(total - done);
                out[done..done + take].copy_from_slice(&chunk[..take]);
                done += take;
                self.pos += take as u64;
                if take < want {
                    break;
                }
            }
            self.buf.clear();
            self.buf_start = self.pos;
            self.cursor = 0;
            if done < total {
                return Err(SourceError::ShortRead {
                    expected: total,
                    actual: done,
                });
            }
            return Ok(());
        }
        while done < total {
            let need = total - done;
            let available = self.ensure_buffered(need.min(self.window)).await?;
            if available == 0 {
                return Err(SourceError::ShortRead {
                    expected: total,
                    actual: done,
                });
            }
            let take = available.min(need);
            out[done..done + take].copy_from_slice(&self.buf[self.cursor..self.cursor + take]);
            self.cursor += take;
            self.pos += take as u64;
            done += take;
        }
        Ok(())
    }

    pub async fn read_exact(&mut self, len: usize) -> Result<Vec<u8>, SourceError> {
        let mut out = vec![0u8; len];
        self.read_exact_into(&mut out).await?;
        Ok(out)
    }

    pub async fn read_u8(&mut self) -> Result<u8, SourceError> {
        let mut byte = [0u8; 1];
        self.read_exact_into(&mut byte).await?;
        Ok(byte[0])
    }

    pub async fn read_be_u16(&mut self) -> Result<u16, SourceError> {
        let mut bytes = [0u8; 2];
        self.read_exact_into(&mut bytes).await?;
        Ok(u16::from_be_bytes(bytes))
    }

    pub async fn read_be_u32(&mut self) -> Result<u32, SourceError> {
        let mut bytes = [0u8; 4];
        self.read_exact_into(&mut bytes).await?;
        Ok(u32::from_be_bytes(bytes))
    }

    pub async fn read_be_u64(&mut self) -> Result<u64, SourceError> {
        let mut bytes = [0u8; 8];
        self.read_exact_into(&mut bytes).await?;
        Ok(u64::from_be_bytes(bytes))
    }

    pub async fn read_le_u16(&mut self) -> Result<u16, SourceError> {
        let mut bytes = [0u8; 2];
        self.read_exact_into(&mut bytes).await?;
        Ok(u16::from_le_bytes(bytes))
    }

    pub async fn read_le_u32(&mut self) -> Result<u32, SourceError> {
        let mut bytes = [0u8; 4];
        self.read_exact_into(&mut bytes).await?;
        Ok(u32::from_le_bytes(bytes))
    }

    pub async fn read_le_u64(&mut self) -> Result<u64, SourceError> {
        let mut bytes = [0u8; 8];
        self.read_exact_into(&mut bytes).await?;
        Ok(u64::from_le_bytes(bytes))
    }
}
