//! Shared host-test helpers: a tiny blocking HTTP/1.1 mock server with Range,
//! ETag and `If-Range` support plus local temp-file helpers. Test-only.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;

#[derive(Debug, Clone)]
pub struct MockRequest {
    pub method: String,
    pub target: String,
    pub headers: HashMap<String, String>,
}

impl MockRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct MockResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl MockResponse {
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }
}

type Handler = Arc<dyn Fn(&MockRequest) -> MockResponse + Send + Sync>;

pub struct MockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    requests: Arc<Mutex<Vec<MockRequest>>>,
}

impl MockServer {
    pub fn start(handler: impl Fn(&MockRequest) -> MockResponse + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|err| panic!("bind: {err}"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|err| panic!("nonblocking: {err}"));
        let addr = listener
            .local_addr()
            .unwrap_or_else(|err| panic!("addr: {err}"));
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_thread = Arc::clone(&requests);
        let handler: Handler = Arc::new(handler);
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        handle_connection(stream, &handler, &requests_thread);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
            requests,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    pub fn requests(&self) -> Vec<MockRequest> {
        self.requests.lock().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    handler: &Handler,
    requests: &Arc<Mutex<Vec<MockRequest>>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => return,
            Ok(read) => {
                raw.extend_from_slice(&buf[..read]);
                if raw.windows(4).any(|window| window == b"\r\n\r\n") || raw.len() > 64 * 1024 {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return;
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_owned();
    let target = parts.next().unwrap_or("/").to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let request = MockRequest {
        method,
        target,
        headers,
    };
    requests.lock().push(request.clone());
    let response = handler(&request);
    let reason = match response.status {
        200 => "OK",
        206 => "Partial Content",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, reason);
    let mut has_length = false;
    for (name, value) in &response.headers {
        if name.eq_ignore_ascii_case("content-length") {
            has_length = true;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !has_length {
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    head.push_str("Connection: close\r\n\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
}

/// Build a canonical `Range` / `If-Range` / `ETag` media response from a full
/// in-memory blob. Used by source and HLS/engine tests.
pub fn range_response(request: &MockRequest, blob: &[u8], etag: Option<&str>) -> MockResponse {
    let total = blob.len() as u64;
    let mut base_headers = vec![
        ("Accept-Ranges".to_owned(), "bytes".to_owned()),
        (
            "Content-Type".to_owned(),
            "application/octet-stream".to_owned(),
        ),
    ];
    if let Some(tag) = etag {
        base_headers.push(("ETag".to_owned(), tag.to_owned()));
    }
    if let Some(if_range) = request.header("if-range") {
        let matches = etag.is_some_and(|tag| {
            if_range == tag || if_range.trim_start_matches("W/") == tag.trim_start_matches("W/")
        });
        if !matches {
            let mut response = MockResponse::new(200).with_body(blob.to_vec());
            response.headers = base_headers;
            return response;
        }
    }
    let Some(range) = request.header("range") else {
        let mut response = MockResponse::new(200).with_body(blob.to_vec());
        response.headers = base_headers;
        return response;
    };
    let Some(spec) = range.strip_prefix("bytes=") else {
        return unsat_response(total, base_headers);
    };
    let Some((start_raw, end_raw)) = spec.split_once('-') else {
        return unsat_response(total, base_headers);
    };
    let parsed = if start_raw.is_empty() {
        end_raw
            .parse::<u64>()
            .ok()
            .map(|suffix| (total.saturating_sub(suffix), total.saturating_sub(1)))
    } else {
        let start = start_raw.parse::<u64>().ok();
        let end = if end_raw.is_empty() {
            total.checked_sub(1)
        } else {
            end_raw.parse::<u64>().ok()
        };
        start.zip(end)
    };
    let Some((start, end)) = parsed else {
        return unsat_response(total, base_headers);
    };
    if total == 0 || start >= total || start > end {
        return unsat_response(total, base_headers);
    }
    let end = end.min(total - 1);
    let body = blob[start as usize..=end as usize].to_vec();
    let mut response = MockResponse::new(206).with_body(body);
    response.headers = base_headers;
    response.headers.push((
        "Content-Range".to_owned(),
        format!("bytes {start}-{end}/{total}"),
    ));
    response
}

fn unsat_response(total: u64, mut headers: Vec<(String, String)>) -> MockResponse {
    headers.push(("Content-Range".to_owned(), format!("bytes */{total}")));
    let mut response = MockResponse::new(416);
    response.headers = headers;
    response
}

/// Create a unique temp path for host tests (no external tempfile crate).
pub fn temp_path(tag: &str) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!(
        "vundabar-core-test-{}-{tag}-{nanos}-{seq}",
        std::process::id()
    ))
}
