use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::player::http::{HttpAuth, HttpConfig};
use crate::player::reader::{MediaSource, StreamReader};
use crate::player::test_support::{MockResponse, MockServer, range_response, temp_path};

fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|idx| ((idx.wrapping_mul(31) ^ (idx >> 8)) & 0xFF) as u8)
        .collect()
}

fn auth() -> HttpAuth {
    HttpAuth::new(
        Some("Authorization".to_owned()),
        Some("Bearer test-token".to_owned()),
        Some("csrf-1".to_owned()),
    )
}

fn fast_config() -> HttpConfig {
    fast_retry_config().with_max_attempts(3)
}

#[test]
fn parses_content_range_variants() {
    assert_eq!(
        parse_content_range("bytes 0-99/1000"),
        Some(ContentRange {
            start: 0,
            end: 99,
            total: Some(1000)
        })
    );
    assert_eq!(
        parse_content_range("bytes 500-999/*"),
        Some(ContentRange {
            start: 500,
            end: 999,
            total: None
        })
    );
    assert_eq!(
        parse_content_range("bytes */1234"),
        Some(ContentRange {
            start: 0,
            end: 0,
            total: Some(1234)
        })
    );
    assert!(parse_content_range("bytes 10-5/100").is_none());
    assert!(parse_content_range("items 0-1/2").is_none());
    assert!(parse_content_range("garbage").is_none());
}

#[tokio::test]
async fn local_file_bounded_pread_handles_offsets_and_eof() {
    let path = temp_path("local-source");
    let blob = pattern(3 * 1024 * 1024 + 123);
    std::fs::write(&path, &blob).unwrap_or_else(|err| panic!("write: {err}"));
    let source = LocalFileSource::open(&path).unwrap_or_else(|err| panic!("open: {err}"));
    assert_eq!(source.len(), blob.len() as u64);
    assert!(source.known_len().is_some());

    let head = source.read_at(0, 16).await.unwrap_or_default();
    assert_eq!(head, blob[..16]);
    let tail = source
        .read_at(blob.len() as u64 - 10, 100)
        .await
        .unwrap_or_default();
    assert_eq!(tail, blob[blob.len() - 10..]);
    let past = source
        .read_at(blob.len() as u64 + 10, 10)
        .await
        .unwrap_or_default();
    assert!(past.is_empty());

    // > 2 MiB single read must not be truncated.
    let big = source.read_at(2_500_000, 500_000).await.unwrap_or_default();
    assert_eq!(big.len(), 500_000);
    assert_eq!(big, blob[2_500_000..3_000_000]);

    // A request above the hard per-call cap is rejected, never silently huge.
    let too_big = source.read_at(0, MAX_SINGLE_READ_BYTES + 1).await;
    assert!(matches!(too_big, Err(SourceError::ReadTooLarge { .. })));

    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn local_source_rejects_directories_and_missing_files() {
    let missing = temp_path("missing-source");
    assert!(LocalFileSource::open(&missing).is_err());
    let dir = std::env::temp_dir();
    assert!(LocalFileSource::open(&dir).is_err());
}

#[tokio::test]
async fn stream_reader_crosses_windows_and_supports_peek_seek_skip() {
    let path = temp_path("stream-reader");
    let blob = pattern(10_000);
    std::fs::write(&path, &blob).unwrap_or_else(|err| panic!("write: {err}"));
    let source = Arc::new(MediaSource::Local(
        LocalFileSource::open(&path).unwrap_or_else(|err| panic!("open: {err}")),
    ));
    let mut reader = StreamReader::with_window(Arc::clone(&source), 0, 32);
    assert_eq!(reader.position(), 0);
    assert_eq!(reader.window(), 32);

    let peeked = reader.peek(8).await.unwrap_or_default().to_vec();
    assert_eq!(peeked, blob[..8]);
    assert_eq!(reader.position(), 0);
    reader.consume(4);
    assert_eq!(reader.position(), 4);

    let chunk = reader.read_exact(70).await.unwrap_or_default();
    assert_eq!(chunk, blob[4..74]);
    assert_eq!(reader.position(), 74);

    reader.skip(100);
    assert_eq!(reader.position(), 174);
    let after_skip = reader.read_exact(40).await.unwrap_or_default();
    assert_eq!(after_skip, blob[174..214]);

    reader.seek(5_000);
    let mid = reader.read_exact(64).await.unwrap_or_default();
    assert_eq!(mid, blob[5_000..5_064]);

    // Large read bypassing the tiny window.
    reader.seek(0);
    let whole = reader.read_exact(10_000).await.unwrap_or_default();
    assert_eq!(whole, blob);

    reader.seek(9_990);
    let short = reader.read_exact(32).await;
    assert!(matches!(
        short,
        Err(SourceError::ShortRead {
            expected: 32,
            actual: 10
        })
    ));

    reader.seek(0);
    let prefix = reader.read_exact(100).await.unwrap_or_default();
    assert_eq!(prefix, blob[..100]);
    reader.seek(blob.len() as u64);
    assert!(reader.peek_up_to(16).await.unwrap_or_default().is_empty());
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn http_range_source_sends_auth_range_and_if_range_headers() {
    let blob = pattern(200_000);
    let server_blob = blob.clone();
    let server =
        MockServer::start(move |request| range_response(request, &server_blob, Some("\"etag-1\"")));
    let source = HttpRangeSource::new(server.url("/media"), auth(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));

    let head = source.read_at(0, 100).await.unwrap_or_default();
    assert_eq!(head, blob[..100]);
    let stats1 = source.stats();
    assert_eq!(stats1.requests, 1);
    assert_eq!(stats1.bytes_fetched, 100);
    assert_eq!(stats1.total, Some(200_000));
    assert_eq!(stats1.etag.as_deref(), Some("\"etag-1\""));

    let tail = source.read_at(150_000, 1000).await.unwrap_or_default();
    assert_eq!(tail, blob[150_000..151_000]);
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let first = &requests[0];
    assert_eq!(first.header("range"), Some("bytes=0-99"));
    assert_eq!(first.header("authorization"), Some("Bearer test-token"));
    assert_eq!(first.header("x-csrf-token"), Some("csrf-1"));
    assert_eq!(first.header("accept-encoding"), Some("identity"));
    assert_eq!(first.header("if-range"), None);
    let second = &requests[1];
    assert_eq!(second.header("range"), Some("bytes=150000-150999"));
    assert_eq!(second.header("if-range"), Some("\"etag-1\""));
}

#[tokio::test]
async fn http_range_source_streams_over_two_megabytes_and_uses_bounded_windows() {
    let blob = pattern(3_200_000);
    let server_blob = blob.clone();
    let server =
        MockServer::start(move |request| range_response(request, &server_blob, Some("\"big\"")));
    let config = fast_config();
    let source = Arc::new(MediaSource::Http(
        HttpRangeSource::new(server.url("/big"), HttpAuth::default(), config)
            .unwrap_or_else(|err| panic!("source: {err}")),
    ));

    // Random-access read past 2 MiB.
    let slice = source.read_at(2_500_000, 500_000).await.unwrap_or_default();
    assert_eq!(slice.len(), 500_000);
    assert_eq!(slice, blob[2_500_000..3_000_000]);

    // Sequential parse via a 64 KiB window: requests stay bounded.
    let before = server.requests().len();
    let mut reader = StreamReader::with_window(Arc::clone(&source), 0, 64 * 1024);
    let mut collected = Vec::new();
    while collected.len() < 300_000 {
        let chunk = reader.read_exact(50_000).await.unwrap_or_default();
        collected.extend_from_slice(&chunk);
    }
    assert_eq!(collected, blob[..300_000]);
    let requests = server.requests();
    let new_requests = &requests[before..];
    assert!(
        new_requests.len() <= 8,
        "too many range requests: {}",
        new_requests.len()
    );
    for request in new_requests {
        let range = request.header("range").unwrap_or_default();
        assert!(
            range.starts_with("bytes="),
            "expected Range header, got {range}"
        );
        let (start, end) = range
            .trim_start_matches("bytes=")
            .split_once('-')
            .unwrap_or(("0", "0"));
        let start = start.parse::<u64>().unwrap_or(0);
        let end = end.parse::<u64>().unwrap_or(0);
        assert!(end - start + 1 <= 128 * 1024, "oversized range {range}");
    }
}

#[tokio::test]
async fn http_range_source_retries_transient_503() {
    let blob = pattern(4_000);
    let server_blob = blob.clone();
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_handler = Arc::clone(&attempts);
    let server = MockServer::start(move |request| {
        let count = attempts_handler.fetch_add(1, Ordering::SeqCst);
        if count < 2 {
            MockResponse::new(503).with_body(b"busy".to_vec())
        } else {
            range_response(request, &server_blob, Some("\"etag-r\""))
        }
    });
    let source = HttpRangeSource::new(server.url("/retry"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));
    let body = source.read_at(10, 20).await.unwrap_or_default();
    assert_eq!(body, blob[10..30]);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(source.stats().requests, 3);
}

#[tokio::test]
async fn http_range_source_retries_when_body_is_truncated() {
    let server = MockServer::start(|_request| {
        // Advertise a 10-byte range but close with only 4 bytes.
        MockResponse::new(206)
            .with_header("Content-Range", "bytes 0-9/100")
            .with_header("ETag", "\"x\"")
            .with_body(b"abcd".to_vec())
    });
    let source = HttpRangeSource::new(
        server.url("/truncated"),
        HttpAuth::default(),
        fast_config().with_max_attempts(2),
    )
    .unwrap_or_else(|err| panic!("source: {err}"));
    let result = source.read_at(0, 10).await;
    assert!(matches!(result, Err(SourceError::ShortRead { .. })));
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn http_range_source_detects_validator_change() {
    let blob1 = pattern(1_000);
    let blob2 = pattern(1_000);
    let server_blob1 = blob1.clone();
    let server_blob2 = blob2.clone();
    let version = Arc::new(AtomicUsize::new(1));
    let version_handler = Arc::clone(&version);
    let server = MockServer::start(move |request| {
        if version_handler.load(Ordering::SeqCst) == 1 {
            range_response(request, &server_blob1, Some("\"v1\""))
        } else {
            range_response(request, &server_blob2, Some("\"v2\""))
        }
    });
    let source = HttpRangeSource::new(server.url("/changing"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));
    let first = source.read_at(0, 64).await.unwrap_or_default();
    assert_eq!(first, blob1[..64]);
    // Server changes ETag; the next If-Range(v1) request receives a full 200.
    version.store(2, Ordering::SeqCst);
    let result = source.read_at(128, 64).await;
    assert!(matches!(result, Err(SourceError::ResourceChanged)));
    // Re-reading from offset 0 accepts the new entity and refreshes metadata.
    let restarted = source.read_at(0, 64).await.unwrap_or_default();
    assert_eq!(restarted, blob2[..64]);
    assert_eq!(source.etag().as_deref(), Some("\"v2\""));
}

#[tokio::test]
async fn http_range_source_rejects_range_ignoring_servers() {
    let blob = pattern(5_000);
    let server_blob = blob.clone();
    let server = MockServer::start(move |_request| {
        MockResponse::new(200)
            .with_header("Content-Type", "application/octet-stream")
            .with_body(server_blob.clone())
    });
    let source = HttpRangeSource::new(server.url("/norange"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));

    // Offset 0: bounded prefix from a 200 response is accepted, never whole file.
    let prefix = source.read_at(0, 128).await.unwrap_or_default();
    assert_eq!(prefix, blob[..128]);
    assert_eq!(source.stats().bytes_fetched, 128);

    // Offset > 0 without a validator: explicitly unsupported, no full download.
    let result = source.read_at(1_000, 64).await;
    assert!(matches!(result, Err(SourceError::RangeNotSupported)));
    assert_eq!(source.stats().bytes_fetched, 128);
}

#[tokio::test]
async fn http_range_source_handles_416_and_total_len_probe() {
    let blob = pattern(10_000);
    let server_blob = blob.clone();
    let server =
        MockServer::start(move |request| range_response(request, &server_blob, Some("\"t\"")));
    let source = HttpRangeSource::new(server.url("/probe"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));
    assert_eq!(source.total_len().await.unwrap_or_default(), 10_000);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(server.requests()[0].header("range"), Some("bytes=0-0"));

    // Known total: reading at EOF returns empty without hitting the network.
    let requests_before = server.requests().len();
    let empty = source.read_at(10_000, 10).await.unwrap_or_default();
    assert!(empty.is_empty());
    assert_eq!(server.requests().len(), requests_before);

    // Unknown-total source asked directly for an out-of-range offset returns 416.
    let server_blob2 = blob.clone();
    let server2 = MockServer::start(move |request| range_response(request, &server_blob2, None));
    let source2 = HttpRangeSource::new(server2.url("/oob"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));
    let result = source2.read_at(20_000, 10).await;
    assert!(matches!(result, Err(SourceError::RangeNotSatisfiable)));
    assert_eq!(source2.known_len(), Some(10_000));
}

#[tokio::test]
async fn http_range_source_does_not_retry_terminal_status() {
    let server = MockServer::start(|_request| MockResponse::new(403));
    let source = HttpRangeSource::new(server.url("/denied"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));
    let result = source.read_at(0, 16).await;
    assert!(matches!(
        result,
        Err(SourceError::HttpStatus { status: 403 })
    ));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn invalid_auth_headers_fail_before_any_request() {
    let server = MockServer::start(|_request| MockResponse::new(500));
    let bad_auth = HttpAuth::new(
        Some("Bad Name".to_owned()),
        Some("secret-value".to_owned()),
        None,
    );
    let result = HttpRangeSource::new(server.url("/x"), bad_auth, fast_config());
    assert!(result.is_err());
    assert!(server.requests().is_empty());
    let non_http = HttpRangeSource::new(
        "file:///tmp/x".to_owned(),
        HttpAuth::default(),
        fast_config(),
    );
    assert!(matches!(non_http, Err(SourceError::Unsupported(_))));
}

#[tokio::test]
async fn total_len_can_be_probed_after_initial_reads() {
    let blob = pattern(1_234);
    let server_blob = blob.clone();
    let server =
        MockServer::start(move |request| range_response(request, &server_blob, Some("\"e\"")));
    let source = HttpRangeSource::new(server.url("/len"), HttpAuth::default(), fast_config())
        .unwrap_or_else(|err| panic!("source: {err}"));
    let piece = source.read_at(0, 10).await.unwrap_or_default();
    assert_eq!(piece.len(), 10);
    assert_eq!(source.known_len(), Some(1_234));
    assert_eq!(source.total_len().await.unwrap_or_default(), 1_234);
    assert_eq!(
        fast_retry_config().retry_base_delay,
        Duration::from_millis(1)
    );
}
