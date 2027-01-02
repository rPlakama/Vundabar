//! Bounded, random-access streaming sources for local files and HTTP Range.
//!
//! Nothing in this module ever reads a whole media file into memory:
//! - [`LocalFileSource`] uses positional `pread` (`FileExt::read_at`) capped at
//!   [`MAX_SINGLE_READ_BYTES`] per call.
//! - [`HttpRangeSource`] issues `Range: bytes=start-end` requests with auth
//!   headers, `If-Range` validators (`ETag`), bounded retries and a hard cap on
//!   bytes buffered from any response. A `200 OK` answer to a non-zero range is
//!   rejected instead of downloading (and buffering) the whole object.
//! - [`StreamReader`] layers a small sliding window over either source so
//!   container parsers make sequential progress with bounded range traffic.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use reqwest::header::{CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE};

use crate::player::http::{HttpAuth, HttpConfig, backoff_delay, build_client, is_retryable_status};

/// Largest single `read_at` request accepted (4 MiB).
pub const MAX_SINGLE_READ_BYTES: usize = 4 * 1024 * 1024;
/// Default sliding window used by [`StreamReader`] (128 KiB).
pub const DEFAULT_STREAM_WINDOW: usize = 128 * 1024;
/// Largest window / peek buffer (4 MiB).
pub const MAX_STREAM_WINDOW: usize = 4 * 1024 * 1024;

/// Typed source failures. Messages never contain auth header values.
#[derive(Debug, Clone, thiserror::Error)]
pub enum SourceError {
    #[error("local media I/O error: {0}")]
    LocalIo(String),
    #[error("http transport error: {0}")]
    Transport(String),
    #[error("http status {status}")]
    HttpStatus { status: u16 },
    #[error("range not satisfiable")]
    RangeNotSatisfiable,
    #[error("remote resource changed (validator mismatch)")]
    ResourceChanged,
    #[error("server ignored byte-range request")]
    RangeNotSupported,
    #[error("read request too large: {requested} > {limit}")]
    ReadTooLarge { requested: usize, limit: usize },
    #[error("short read: expected {expected} bytes, got {actual}")]
    ShortRead { expected: usize, actual: usize },
    #[error("invalid range response: {0}")]
    InvalidRangeResponse(String),
    #[error("unsupported media source: {0}")]
    Unsupported(String),
}

/// Parsed `Content-Range` header, e.g. `bytes 0-99/1000`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: Option<u64>,
}

/// Parse `Content-Range: bytes start-end/total` or `bytes */total`.
#[must_use]
pub fn parse_content_range(raw: &str) -> Option<ContentRange> {
    let rest = raw.trim().strip_prefix("bytes ")?;
    let (range_part, total_part) = rest.split_once('/')?;
    let total = match total_part.trim() {
        "*" => None,
        value => Some(value.parse::<u64>().ok()?),
    };
    if let Some(range) = range_part.trim().strip_prefix('*') {
        return range.trim().is_empty().then_some(ContentRange {
            start: 0,
            end: 0,
            total,
        });
    }
    let (start_raw, end_raw) = range_part.trim().split_once('-')?;
    let start = start_raw.trim().parse::<u64>().ok()?;
    let end = end_raw.trim().parse::<u64>().ok()?;
    (end >= start).then_some(ContentRange { start, end, total })
}

// ---------------------------------------------------------------------------
// Local file source (bounded pread)
// ---------------------------------------------------------------------------

/// Bounded positional reader over a local read-only file descriptor.
pub struct LocalFileSource {
    file: Arc<File>,
    len: u64,
}

impl LocalFileSource {
    /// Open a local media file read-only. Directories are rejected.
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let file = File::open(path)
            .map_err(|err| SourceError::LocalIo(format!("open {}: {err}", path.display())))?;
        let metadata = file
            .metadata()
            .map_err(|err| SourceError::LocalIo(format!("stat {}: {err}", path.display())))?;
        if !metadata.is_file() {
            return Err(SourceError::LocalIo(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        Ok(Self {
            file: Arc::new(file),
            len: metadata.len(),
        })
    }

    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub fn known_len(&self) -> Option<u64> {
        Some(self.len)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub async fn read_at(&self, offset: u64, len: usize) -> Result<Vec<u8>, SourceError> {
        if len == 0 || offset >= self.len {
            return Ok(Vec::new());
        }
        if len > MAX_SINGLE_READ_BYTES {
            return Err(SourceError::ReadTooLarge {
                requested: len,
                limit: MAX_SINGLE_READ_BYTES,
            });
        }
        let take = usize::try_from((self.len - offset).min(len as u64)).unwrap_or(len);
        let file = Arc::clone(&self.file);
        let read = move || -> Result<Vec<u8>, SourceError> {
            let mut buf = vec![0u8; take];
            let mut done = 0usize;
            while done < take {
                match pread_once(&file, offset + done as u64, &mut buf[done..]) {
                    Ok(0) => break,
                    Ok(read) => done += read,
                    Err(err) => {
                        return Err(SourceError::LocalIo(format!("pread failed: {err}")));
                    }
                }
            }
            buf.truncate(done);
            Ok(buf)
        };
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::spawn_blocking(read)
                .await
                .map_err(|err| SourceError::LocalIo(format!("pread task failed: {err}")))?
        } else {
            read()
        }
    }
}

#[cfg(unix)]
fn pread_once(file: &File, offset: u64, out: &mut [u8]) -> std::io::Result<usize> {
    use std::os::unix::fs::FileExt;
    let mut done = 0usize;
    while done < out.len() {
        match file.read_at(&mut out[done..], offset.saturating_add(done as u64)) {
            Ok(0) => break,
            Ok(read) => done += read,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(done)
}

#[cfg(not(unix))]
fn pread_once(_file: &File, _offset: u64, _out: &mut [u8]) -> std::io::Result<usize> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "positional pread unavailable on this platform",
    ))
}

// ---------------------------------------------------------------------------
// HTTP Range source
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct RangeState {
    total: Option<u64>,
    etag: Option<String>,
    last_modified: Option<String>,
    requests: u64,
    bytes_fetched: u64,
}

/// Diagnostics exposed for host tests and Stats-for-Nerds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RangeStats {
    pub requests: u64,
    pub bytes_fetched: u64,
    pub total: Option<u64>,
    pub etag: Option<String>,
}

/// Random-access HTTP Range reader with auth headers, `If-Range` validators and
/// bounded retry/backoff. Each call buffers at most the requested range.
pub struct HttpRangeSource {
    url: String,
    client: reqwest::Client,
    config: HttpConfig,
    state: Mutex<RangeState>,
}

impl HttpRangeSource {
    pub fn new(url: String, auth: HttpAuth, config: HttpConfig) -> Result<Self, SourceError> {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(SourceError::Unsupported(format!(
                "only http(s) URLs are supported (got {})",
                redact_url_scheme(&url)
            )));
        }
        let mut config = config;
        config.auth = auth;
        config.auth.validate().map_err(SourceError::Unsupported)?;
        let client = build_client().map_err(SourceError::Transport)?;
        Ok(Self {
            url,
            client,
            config,
            state: Mutex::new(RangeState::default()),
        })
    }

    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    #[must_use]
    pub fn known_len(&self) -> Option<u64> {
        self.state.lock().total
    }

    #[must_use]
    pub fn etag(&self) -> Option<String> {
        self.state.lock().etag.clone()
    }

    #[must_use]
    pub fn stats(&self) -> RangeStats {
        let state = self.state.lock();
        RangeStats {
            requests: state.requests,
            bytes_fetched: state.bytes_fetched,
            total: state.total,
            etag: state.etag.clone(),
        }
    }

    /// Determine the entity length without downloading the body. Uses a
    /// one-byte Range probe so servers that do not implement `HEAD` still work.
    pub async fn total_len(&self) -> Result<u64, SourceError> {
        if let Some(total) = self.state.lock().total {
            return Ok(total);
        }
        let attempts = self.config.max_attempts.max(1);
        let mut last_error = SourceError::Transport("range probe failed".to_owned());
        for attempt in 0..attempts {
            let mut request = self
                .client
                .get(&self.url)
                .timeout(self.config.request_timeout)
                .header(RANGE, "bytes=0-0");
            request = self
                .config
                .auth
                .apply(request)
                .map_err(SourceError::Unsupported)?;
            {
                let mut state = self.state.lock();
                state.requests = state.requests.saturating_add(1);
            }
            match request.send().await {
                Ok(response) => {
                    let status = response.status().as_u16();
                    let headers = response.headers().clone();
                    if status == 206 {
                        if let Some(range) = headers
                            .get(CONTENT_RANGE)
                            .and_then(|value| value.to_str().ok())
                            .and_then(parse_content_range)
                        {
                            let total = range.total.unwrap_or(range.end.saturating_add(1));
                            self.observe_validators(&headers, None);
                            self.state.lock().total = Some(total);
                            return Ok(total);
                        }
                        last_error = SourceError::InvalidRangeResponse(
                            "206 without a parsable Content-Range".to_owned(),
                        );
                    } else if status == 200 {
                        if let Some(length) = response.content_length() {
                            self.observe_validators(&headers, None);
                            self.state.lock().total = Some(length);
                            return Ok(length);
                        }
                        return Err(SourceError::InvalidRangeResponse(
                            "200 response has no Content-Length".to_owned(),
                        ));
                    } else if status == 416 {
                        if let Some(range) = headers
                            .get(CONTENT_RANGE)
                            .and_then(|value| value.to_str().ok())
                            .and_then(parse_content_range)
                            && let Some(total) = range.total
                        {
                            self.state.lock().total = Some(total);
                            return Ok(total);
                        }
                        return Err(SourceError::RangeNotSatisfiable);
                    } else if is_retryable_status(status) && attempt + 1 < attempts {
                        last_error = SourceError::HttpStatus { status };
                    } else {
                        return Err(SourceError::HttpStatus { status });
                    }
                }
                Err(err) => {
                    last_error = SourceError::Transport(format!("probe request failed: {err}"));
                    if attempt + 1 >= attempts {
                        return Err(last_error);
                    }
                }
            }
            backoff_delay(&self.config, attempt).await;
        }
        Err(last_error)
    }

    fn observe_validators(
        &self,
        headers: &reqwest::header::HeaderMap,
        expected_etag: Option<&str>,
    ) -> Option<String> {
        let etag = headers
            .get(ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let last_modified = headers
            .get(LAST_MODIFIED)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut state = self.state.lock();
        if let Some(new_etag) = etag {
            if let Some(prev) = state.etag.as_deref()
                && prev != new_etag
                && expected_etag == Some(prev)
            {
                return Some(new_etag);
            }
            state.etag = Some(new_etag);
        }
        if let Some(modified) = last_modified {
            state.last_modified = Some(modified);
        }
        None
    }

    /// Read at most `len` bytes at `offset`. Returns a short buffer only at EOF.
    pub async fn read_at(&self, offset: u64, len: usize) -> Result<Vec<u8>, SourceError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        if len > MAX_SINGLE_READ_BYTES {
            return Err(SourceError::ReadTooLarge {
                requested: len,
                limit: MAX_SINGLE_READ_BYTES,
            });
        }
        let (known_total, etag, last_modified) = {
            let state = self.state.lock();
            (state.total, state.etag.clone(), state.last_modified.clone())
        };
        if let Some(total) = known_total
            && offset >= total
        {
            return Ok(Vec::new());
        }
        let mut requested_end = offset.saturating_add(len as u64 - 1);
        if let Some(total) = known_total {
            requested_end = requested_end.min(total.saturating_sub(1));
        }
        let attempts = self.config.max_attempts.max(1);
        let mut last_error = SourceError::Transport("range request failed".to_owned());
        for attempt in 0..attempts {
            let range_value = format!("bytes={offset}-{requested_end}");
            let mut request = self
                .client
                .get(&self.url)
                .timeout(self.config.request_timeout)
                .header(RANGE, &range_value);
            let had_validator = etag.is_some() || last_modified.is_some();
            if let Some(tag) = etag.as_deref() {
                request = request.header(IF_RANGE, tag);
            } else if let Some(modified) = last_modified.as_deref() {
                request = request.header(IF_RANGE, modified);
            }
            request = self
                .config
                .auth
                .apply(request)
                .map_err(SourceError::Unsupported)?;
            {
                let mut state = self.state.lock();
                state.requests = state.requests.saturating_add(1);
            }

            let response = match request.send().await {
                Ok(response) => response,
                Err(err) => {
                    last_error = SourceError::Transport(format!("range request failed: {err}"));
                    if attempt + 1 >= attempts {
                        return Err(last_error);
                    }
                    backoff_delay(&self.config, attempt).await;
                    continue;
                }
            };
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            match status {
                206 => {
                    let Some(range) = headers
                        .get(CONTENT_RANGE)
                        .and_then(|value| value.to_str().ok())
                        .and_then(parse_content_range)
                    else {
                        return Err(SourceError::InvalidRangeResponse(
                            "206 without a parsable Content-Range".to_owned(),
                        ));
                    };
                    if range.start != offset || range.end < range.start {
                        return Err(SourceError::InvalidRangeResponse(format!(
                            "requested offset {offset}, server returned {}-{}",
                            range.start, range.end
                        )));
                    }
                    let max_end = offset.saturating_add(len as u64 - 1);
                    if range.end > max_end {
                        return Err(SourceError::InvalidRangeResponse(format!(
                            "server returned more bytes than requested ({} > {}); refusing to buffer",
                            range.end - range.start + 1,
                            len
                        )));
                    }
                    let incoming_etag = headers
                        .get(ETAG)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
                    {
                        let mut state = self.state.lock();
                        let previous_etag = state.etag.clone();
                        if let (Some(prev), Some(new)) =
                            (previous_etag.as_deref(), incoming_etag.as_deref())
                        {
                            if prev != new {
                                if offset == 0 {
                                    state.etag = Some(new.to_owned());
                                } else {
                                    return Err(SourceError::ResourceChanged);
                                }
                            } else {
                                state.etag = Some(new.to_owned());
                            }
                        } else if let Some(new) = incoming_etag.as_deref() {
                            state.etag = Some(new.to_owned());
                        }
                        if let Some(new_total) = range.total {
                            if let Some(prev_total) = state.total
                                && prev_total != new_total
                                && offset != 0
                            {
                                return Err(SourceError::ResourceChanged);
                            }
                            state.total = Some(new_total);
                        }
                    }
                    let expected = usize::try_from(range.end - range.start + 1)
                        .unwrap_or(usize::MAX)
                        .min(len);
                    match collect_exact(response, expected).await {
                        Ok(body) => {
                            let mut state = self.state.lock();
                            state.bytes_fetched =
                                state.bytes_fetched.saturating_add(body.len() as u64);
                            return Ok(body);
                        }
                        Err(err @ SourceError::ShortRead { .. }) => {
                            last_error = err;
                            if attempt + 1 >= attempts {
                                return Err(last_error);
                            }
                        }
                        Err(err) => return Err(err),
                    }
                }
                200 => {
                    if offset > 0 {
                        return Err(if had_validator {
                            SourceError::ResourceChanged
                        } else {
                            SourceError::RangeNotSupported
                        });
                    }
                    let new_total = response.content_length().or(known_total);
                    let incoming_etag = headers
                        .get(ETAG)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
                    let target = new_total.map_or(len, |total| {
                        usize::try_from(total.min(len as u64)).unwrap_or(len)
                    });
                    match collect_prefix(response, target).await {
                        Ok((body, _exceeded)) => {
                            {
                                let mut state = self.state.lock();
                                if let Some(total) = new_total {
                                    state.total = Some(total);
                                }
                                if let Some(new_etag) = incoming_etag {
                                    state.etag = Some(new_etag);
                                }
                                state.bytes_fetched =
                                    state.bytes_fetched.saturating_add(body.len() as u64);
                            }
                            return Ok(body);
                        }
                        Err(err) => {
                            last_error = err;
                            if attempt + 1 >= attempts {
                                return Err(last_error);
                            }
                        }
                    }
                }
                416 => {
                    if let Some(range) = headers
                        .get(CONTENT_RANGE)
                        .and_then(|value| value.to_str().ok())
                        .and_then(parse_content_range)
                        && let Some(total) = range.total
                    {
                        self.state.lock().total = Some(total);
                        if total == 0 && offset == 0 {
                            return Ok(Vec::new());
                        }
                    }
                    return Err(SourceError::RangeNotSatisfiable);
                }
                status if is_retryable_status(status) && attempt + 1 < attempts => {
                    last_error = SourceError::HttpStatus { status };
                }
                status => return Err(SourceError::HttpStatus { status }),
            }
            backoff_delay(&self.config, attempt).await;
        }
        Err(last_error)
    }
}

fn redact_url_scheme(url: &str) -> &'static str {
    if url.starts_with("http://") {
        "http://"
    } else if url.starts_with("https://") {
        "https://"
    } else {
        "other"
    }
}

async fn collect_exact(
    response: reqwest::Response,
    expected: usize,
) -> Result<Vec<u8>, SourceError> {
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut out = Vec::with_capacity(expected.min(256 * 1024));
    while out.len() < expected {
        let Some(chunk) = stream.next().await else {
            break;
        };
        let chunk =
            chunk.map_err(|err| SourceError::Transport(format!("body read failed: {err}")))?;
        let remaining = expected - out.len();
        if chunk.len() > remaining {
            return Err(SourceError::InvalidRangeResponse(format!(
                "response body exceeds expected range ({expected} bytes)"
            )));
        }
        out.extend_from_slice(&chunk);
    }
    if out.len() < expected {
        return Err(SourceError::ShortRead {
            expected,
            actual: out.len(),
        });
    }
    Ok(out)
}

async fn collect_prefix(
    response: reqwest::Response,
    limit: usize,
) -> Result<(Vec<u8>, bool), SourceError> {
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut out = Vec::with_capacity(limit.min(256 * 1024));
    let mut exceeded = false;
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|err| SourceError::Transport(format!("body read failed: {err}")))?;
        if chunk.is_empty() {
            continue;
        }
        let remaining = limit.saturating_sub(out.len());
        if chunk.len() > remaining {
            out.extend_from_slice(&chunk[..remaining]);
            exceeded = true;
            break;
        }
        out.extend_from_slice(&chunk);
    }
    Ok((out, exceeded))
}

/// Default retry delay used when tests want fast failures.
#[must_use]
pub fn fast_retry_config() -> HttpConfig {
    HttpConfig::default().with_retry_delay(Duration::from_millis(1))
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
