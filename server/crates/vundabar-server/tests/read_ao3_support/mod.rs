//! Support helpers for the AO3 + translation integration tests: a loopback
//! mock HTTP server (one request per connection, optional response delay for
//! cancellation tests), AO3 HTML fixtures matching the mock contract in
//! `docs/impl-contract.md` §3, and OpenAI-compatible translation mocks.

#![allow(
    dead_code,
    reason = "shared AO3/translation support used by two Read test targets"
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::{TestApp, TestClient};
use crate::read_support::{Seed, login_bob, login_carol, seed};
use axum::http::StatusCode;
use serde_json::{Value, json};
use vundabar_server::settings::{KEY_AO3, default_ao3, set_raw};
use vundabar_types::{TranslationJobDto, TranslationJobStatus};

// ---------------------------------------------------------------------------
// Minimal loopback mock HTTP server (one request per connection; optional
// artificial delay so cancellation/retry can be exercised deterministically).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct MockRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl MockRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

pub struct MockResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
    pub delay_ms: u64,
}

impl MockResponse {
    pub fn html(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: body.into(),
            delay_ms: 0,
        }
    }

    pub fn json(value: Value) -> Self {
        Self {
            status: 200,
            content_type: "application/json",
            body: value.to_string(),
            delay_ms: 0,
        }
    }

    pub fn status(status: u16) -> Self {
        Self {
            status,
            content_type: "text/plain",
            body: "error".to_owned(),
            delay_ms: 0,
        }
    }

    pub fn delayed(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }
}

pub struct MockServer {
    pub base_url: String,
    pub requests: Arc<Mutex<Vec<MockRequest>>>,
    pub shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    pub handle: tokio::task::JoinHandle<()>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        self.handle.abort();
    }
}

pub async fn spawn_mock<F>(handler: F) -> MockServer
where
    F: Fn(&MockRequest) -> MockResponse + Send + Sync + 'static,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
    let handler = Arc::new(handler);
    let reqs = Arc::clone(&requests);
    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut socket, _)) = accepted else { break };
                    let handler = Arc::clone(&handler);
                    let reqs = Arc::clone(&reqs);
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 2048];
                        let mut header_end = None;
                        while header_end.is_none() {
                            let n = match socket.read(&mut chunk).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => n,
                            };
                            buf.extend_from_slice(&chunk[..n]);
                            header_end = buf.windows(4).position(|w| w == b"\r\n\r\n");
                            if buf.len() > 128 * 1024 {
                                return;
                            }
                        }
                        let pos = header_end.unwrap_or(0);
                        let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                        let mut lines = head.split("\r\n");
                        let mut first = lines.next().unwrap_or("").split_whitespace();
                        let method = first.next().unwrap_or("").to_owned();
                        let path = first.next().unwrap_or("").to_owned();
                        let headers: Vec<(String, String)> = lines
                            .filter_map(|line| {
                                line.split_once(':').map(|(k, v)| {
                                    (k.trim().to_ascii_lowercase(), v.trim().to_owned())
                                })
                            })
                            .collect();
                        let content_length = headers
                            .iter()
                            .find(|(k, _)| k == "content-length")
                            .and_then(|(_, v)| v.parse::<usize>().ok())
                            .unwrap_or(0);
                        while buf.len() < pos + 4 + content_length {
                            let n = match socket.read(&mut chunk).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => n,
                            };
                            buf.extend_from_slice(&chunk[..n]);
                        }
                        let end = buf.len().min(pos + 4 + content_length);
                        let body = String::from_utf8_lossy(&buf[pos + 4..end]).into_owned();
                        let request = MockRequest { method, path, headers, body };
                        reqs.lock().unwrap().push(request.clone());
                        let response = handler(&request);
                        if response.delay_ms > 0 {
                            tokio::time::sleep(Duration::from_millis(response.delay_ms)).await;
                        }
                        let head = format!(
                            "HTTP/1.1 {} OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            response.status,
                            response.content_type,
                            response.body.len()
                        );
                        let _ = socket.write_all(head.as_bytes()).await;
                        let _ = socket.write_all(response.body.as_bytes()).await;
                        let _ = socket.flush().await;
                    });
                }
            }
        }
    });
    MockServer {
        base_url: format!("http://127.0.0.1:{}", addr.port()),
        requests,
        shutdown: Some(tx),
        handle,
    }
}

/// Allocate a loopback port and immediately drop it (connection refused).
pub async fn dead_base_url() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://127.0.0.1:{}", addr.port())
}

// ---------------------------------------------------------------------------
// AO3 fixtures (match docs/impl-contract.md §3 AO3 mock contract)
// ---------------------------------------------------------------------------

const SEARCH_HTML: &str = r#"
<ol class="work index group">
  <li id="work_100" class="work-100 work blurb group">
    <div class="header module">
      <h4 class="heading"><a href="/works/100">The Long Way Home</a></h4>
      <h5 class="fandoms heading"><a class="tag">Original Work</a></h5>
      <a rel="author" href="/users/alice">alice</a>
    </div>
    <blockquote class="userstuff summary"><p>A quiet story about coming back.</p></blockquote>
    <ul class="tags commas">
      <li><a class="tag">Fluff</a></li>
      <li><a class="tag">Angst</a></li>
      <li><a class="tag">Teen And Up Audiences</a></li>
      <li><a class="tag">No Archive Warnings Apply</a></li>
      <li><a class="tag">M/M</a></li>
    </ul>
    <dl class="stats">
      <dt class="words">Words:</dt><dd class="words">500</dd>
      <dt class="chapters">Chapters:</dt><dd class="chapters">2/2</dd>
      <dt class="kudos">Kudos:</dt><dd class="kudos">42</dd>
      <dt class="status">Updated:</dt><dd class="status">2024-05-01</dd>
    </dl>
  </li>
  <li id="work_200" class="work-200 work blurb group">
    <div class="header module">
      <h4 class="heading"><a href="/works/200">Cached Only</a></h4>
      <a rel="author" href="/users/bob">bob</a>
    </div>
    <dl class="stats">
      <dt class="words">Words:</dt><dd class="words">120</dd>
      <dt class="chapters">Chapters:</dt><dd class="chapters">1/1</dd>
      <dt class="kudos">Kudos:</dt><dd class="kudos">3</dd>
    </dl>
  </li>
</ol>
"#;

const WORK_100_HTML: &str = r#"
<html><body>
  <h2 class="title heading">The Long Way Home</h2>
  <h3 class="byline heading"><a rel="author" href="/users/alice">alice</a></h3>
  <dl class="work meta group">
    <dt class="rating">Rating:</dt><dd class="rating"><a class="tag">Teen And Up Audiences</a></dd>
    <dt class="warning">Warnings:</dt><dd class="warning"><a class="tag">No Archive Warnings Apply</a></dd>
    <dt class="category">Category:</dt><dd class="category"><a class="tag">M/M</a></dd>
    <dt class="fandom">Fandoms:</dt><dd class="fandom"><a class="tag">Original Work</a></dd>
    <dt class="freeform">Additional Tags:</dt><dd class="freeform"><a class="tag">Fluff</a> <a class="tag">Angst</a></dd>
    <dt class="language">Language:</dt><dd class="language">English</dd>
    <dt class="words">Words:</dt><dd class="words">500</dd>
    <dt class="chapters">Chapters:</dt><dd class="chapters">2/2</dd>
    <dt class="kudos">Kudos:</dt><dd class="kudos">42</dd>
  </dl>
  <div id="summary" class="summary module">
    <blockquote class="userstuff"><p>A quiet story about coming back.</p></blockquote>
  </div>
  <div id="chapter_index"><ul>
    <li><a href="/works/100/chapters/1">1. The Beginning</a></li>
    <li><a href="/works/100/chapters/2">2. The Return</a></li>
  </ul></div>
</body></html>
"#;

const CHAPTER_1_HTML: &str = r#"
<html><body>
  <h2 class="title heading">The Long Way Home</h2>
  <div id="chapters"><div class="chapter">
    <div class="chapter-header"><h3 class="title">The Beginning</h3></div>
    <div class="userstuff">
      <p>First chapter text.</p>
      <script>alert('xss')</script>
      <p onclick="steal()">Second paragraph.</p>
    </div>
  </div></div>
</body></html>
"#;

const CHAPTER_2_HTML: &str = r#"
<html><body>
  <h2 class="title heading">The Long Way Home</h2>
  <div id="chapters"><div class="chapter">
    <div class="chapter-header"><h3 class="title">The Return</h3></div>
    <div class="userstuff"><p>Second chapter text.</p></div>
  </div></div>
</body></html>
"#;

const WORK_200_HTML: &str = r#"
<html><body>
  <h2 class="title heading">Cached Only</h2>
  <h3 class="byline heading"><a rel="author" href="/users/bob">bob</a></h3>
  <div id="workskin"><div class="userstuff"><p>Single chapter body.</p></div></div>
</body></html>
"#;

const TAG_SEARCH_HTML: &str = r#"
<ol class="tag index group">
  <li><span class="canonical">Freeform: <a class="tag" href="/tags/Slow%20Burn">Slow Burn</a> (12,345)</span></li>
  <li><span class="canonical">Fandom: <a class="tag" href="/tags/Original%20Work">Original Work</a> (98,765)</span></li>
  <li><span>Relationship: <a class="tag" href="/tags/Alice*s*Bob">Alice/Bob</a> (420)</span></li>
</ol>
"#;

const TAG_WORKS_HTML: &str = r#"
<html><body>
  <h2 class="heading">1 - 2 of 420 Works in <a class="tag" href="/tags/Alice*s*Bob">Alice/Bob</a></h2>
  <ol class="work index group">
    <li id="work_100" class="work-100 work blurb group">
      <div class="header module">
        <h4 class="heading"><a href="/works/100">The Long Way Home</a></h4>
        <h5 class="fandoms heading"><a class="tag">Original Work</a></h5>
        <a rel="author" href="/users/alice">alice</a>
      </div>
      <blockquote class="userstuff summary"><p>A quiet story about coming back.</p></blockquote>
      <ul class="tags commas">
        <li><a class="tag">Slow Burn</a></li>
        <li><a class="tag">Found Family</a></li>
      </ul>
      <dl class="stats">
        <dt class="words">Words:</dt><dd class="words">500</dd>
        <dt class="chapters">Chapters:</dt><dd class="chapters">2/2</dd>
        <dt class="kudos">Kudos:</dt><dd class="kudos">42</dd>
      </dl>
    </li>
  </ol>
</body></html>
"#;

pub async fn spawn_ao3_mock() -> MockServer {
    spawn_mock(|request| {
        let path = request.path.split('?').next().unwrap_or("");
        match path {
            "/works/search" => MockResponse::html(SEARCH_HTML),
            "/works/100" => MockResponse::html(WORK_100_HTML),
            "/works/100/chapters/1" => MockResponse::html(CHAPTER_1_HTML),
            "/works/100/chapters/2" => MockResponse::html(CHAPTER_2_HTML),
            "/works/200" => MockResponse::html(WORK_200_HTML),
            "/tags/search" => MockResponse::html(TAG_SEARCH_HTML),
            p if p.starts_with("/autocomplete/") => MockResponse::json(json!([
                {"id": "Slow Burn", "name": "Slow Burn"},
                {"id": "Slow Build", "name": "Slow Build"}
            ])),
            p if p.starts_with("/tags/") && p.ends_with("/works") => {
                MockResponse::html(TAG_WORKS_HTML)
            }
            _ => MockResponse::status(404),
        }
    })
    .await
}

pub async fn configure_ao3(app: &TestApp, base_url: &str, enabled: bool) {
    let mut ao3 = default_ao3(&app.state.config);
    ao3.enabled = enabled;
    ao3.base_url = base_url.to_owned();
    ao3.rate_limit_rpm = 120;
    set_raw(&app.state.db, KEY_AO3, &json!(ao3)).await.unwrap();
}

pub async fn ao3_app() -> (TestApp, TestClient, TestClient) {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = app.setup_admin("admin", "password123").await;
    app.insert_account("bob", "memberpass1", "member").await;
    app.insert_account("carol", "memberpass1", "member").await;
    let bob = app.login("bob", "memberpass1").await;
    let carol = app.login("carol", "memberpass1").await;
    (app, bob, carol)
}

// ---------------------------------------------------------------------------
// Translation fixtures
// ---------------------------------------------------------------------------

pub fn status_is(job: &TranslationJobDto, expected: TranslationJobStatus) -> bool {
    job.status == expected
}

pub async fn wait_for_status(
    client: &TestClient,
    job_id: &str,
    expected: TranslationJobStatus,
    timeout_ms: u64,
) -> TranslationJobDto {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let r = client
            .get(&format!("/api/v1/read/translations/jobs/{job_id}"))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        let job: TranslationJobDto = r.json();
        if status_is(&job, expected) {
            return job;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!(
                "job {job_id} stuck in {:?} (expected {expected:?}): {:?}",
                job.status, job.error
            );
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub fn openai_handler(
    counter: Arc<AtomicUsize>,
    delay_ms: u64,
) -> impl Fn(&MockRequest) -> MockResponse + Send + Sync + 'static {
    move |request| {
        if request.method == "POST" && request.path == "/chat/completions" {
            counter.fetch_add(1, Ordering::SeqCst);
            let body = request.json();
            let user = body["messages"]
                .as_array()
                .and_then(|messages| messages.last())
                .and_then(|message| message["content"].as_str())
                .unwrap_or("")
                .to_owned();
            MockResponse::json(json!({
                "choices": [{"message": {"role": "assistant", "content": format!("[translated] {user}")}}]
            }))
            .delayed(delay_ms)
        } else {
            MockResponse::status(404)
        }
    }
}

pub async fn translation_app() -> (TestApp, Seed, TestClient, TestClient) {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let seed = seed(&app).await;
    let bob = login_bob(&app).await;
    let carol = login_carol(&app).await;
    (app, seed, bob, carol)
}

pub async fn seed_chapter_cache(app: &TestApp, work_id: i64, idx: i64, title: &str, html: &str) {
    let hash = vundabar_server::read::catalog_queries::sha256_hex(html.as_bytes());
    let words = i64::try_from(html.split_whitespace().count()).unwrap_or(0);
    sqlx::query(
        "INSERT INTO chapter_cache (work_id, chapter_idx, title, content_html, content_hash, word_count, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1)
         ON CONFLICT(work_id, chapter_idx) DO UPDATE SET title = excluded.title, content_html = excluded.content_html, content_hash = excluded.content_hash, word_count = excluded.word_count",
    )
    .bind(work_id)
    .bind(idx)
    .bind(title)
    .bind(html)
    .bind(&hash)
    .bind(words)
    .execute(app.state.db.media())
    .await
    .unwrap();
}

pub async fn put_openai_prefs(bob: &TestClient, endpoint: &str, target: &str) {
    let r = bob
        .put(
            "/api/v1/read/translations/prefs",
            Some(json!({
                "provider": "openai",
                "endpoint": endpoint,
                "model": "test-model",
                "source_language": "en",
                "target_language": target,
                "api_key": "sk-test-secret-123"
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
}

pub async fn create_job(bob: &TestClient, body: Value) -> TranslationJobDto {
    let r = bob.post("/api/v1/read/translations/jobs", Some(body)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    r.json()
}

// ---------------------------------------------------------------------------
// Translation: prefs + cache hit/miss + audit + all-chapters job
// ---------------------------------------------------------------------------
