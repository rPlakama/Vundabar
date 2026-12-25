//! Passive, rate-governed AO3 HTTP client.
//!
//! All traffic goes through `vundabar_metadata::http_safe::SafeHttpClient`:
//! * strict SSRF policy by default (`base_url` must resolve to public IPs);
//! * when `allow_private_endpoints` is enabled (tests/audit mock servers) the
//!   operator policy allowlists **only** the configured AO3 `base_url`
//!   `host:port` (and the FlareSolverr URL's authority when configured);
//! * every request (including retries and FlareSolverr calls) acquires a slot
//!   from the shared [`RateGovernor`], so a single client never bursts;
//! * `429` and `5xx` responses are retried with exponential backoff from the
//!   configured [`RetryPolicy`];
//! * Cloudflare-style challenge pages (`403`/`503` with challenge markers) are
//!   handed to FlareSolverr when configured, otherwise surface as
//!   [`Ao3Error::Challenge`].
//!
//! Cookies come from the caller as an already-decrypted `Cookie` header value
//! (`Option<&str>`); they are only placed in the request header and are never
//! logged or included in errors.

use serde_json::{Value, json};
use vundabar_metadata::http_safe::{HttpError, HttpPolicy, MAX_TEXT_BYTES, SafeHttpClient};
use vundabar_metadata::read_providers::authority_of;
use vundabar_types::Ao3WorkCard;

use crate::governor::{
    RateGovernor, RetryPolicy, SharedGovernor, backoff_delay, is_retryable_status,
};
use crate::parser::{
    ParseError, ParsedChapter, ParsedWorkPage, parse_chapter_page, parse_search_results,
    parse_work_page,
};

/// Query parameters for an AO3 works search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ao3Query {
    pub q: Option<String>,
    pub fandom: Option<String>,
    pub tag: Option<String>,
    pub rating: Option<String>,
    pub sort: Option<String>,
    pub page: u32,
}

impl Ao3Query {
    /// 1-based page number (`0`/unset becomes `1`).
    #[must_use]
    pub fn page_or_first(&self) -> u32 {
        self.page.max(1)
    }

    /// Build the `/works/search?...` path (AO3 `work_search[...]` parameters).
    #[must_use]
    pub fn search_path(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(q) = self.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(format!("work_search[query]={}", encode_query(q)));
        }
        if let Some(fandom) = self
            .fandom
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(format!(
                "work_search[fandom_names]={}",
                encode_query(fandom)
            ));
        }
        if let Some(tag) = self.tag.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(format!(
                "work_search[other_tag_names]={}",
                encode_query(tag)
            ));
        }
        if let Some(rating) = self
            .rating
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let rating_val = ao3_rating_id(rating);
            parts.push(format!(
                "work_search[rating_ids]={}",
                encode_query(rating_val)
            ));
        }
        if let Some(sort) = self
            .sort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(format!(
                "work_search[sort_column]={}",
                encode_query(ao3_sort_column(sort))
            ));
        }
        parts.push(format!("page={}", self.page_or_first()));
        format!("/works/search?{}", parts.join("&"))
    }
}

fn ao3_rating_id(rating: &str) -> &str {
    match rating.to_ascii_lowercase().as_str() {
        "not_rated" | "not rated" | "none" | "9" => "9",
        "general" | "g" | "general audiences" | "10" => "10",
        "teen" | "t" | "teen and up audiences" | "11" => "11",
        "mature" | "m" | "12" => "12",
        "explicit" | "e" | "13" => "13",
        _ => rating,
    }
}

fn ao3_sort_column(sort: &str) -> &str {
    match sort {
        "kudos" => "kudos_count",
        "updated" | "revised" => "revised_at",
        "words" => "word_count",
        "title" => "title",
        "hits" => "hits",
        "bookmarks" => "bookmarks_count",
        "comments" => "comments_count",
        "relevance" | "score" => "_score",
        other => other,
    }
}

/// Client configuration, derived from `server_settings.ao3` + runtime config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ao3ClientConfig {
    /// AO3 base URL (e.g. `https://archiveofourown.org` or a mock server).
    pub base_url: String,
    /// Passive request budget in requests per minute (clamped 1..=120).
    pub rate_limit_rpm: u32,
    /// Optional FlareSolverr endpoint for Cloudflare challenge solving.
    pub flaresolverr_url: Option<String>,
    /// Honest User-Agent sent on every request.
    pub user_agent: String,
    /// Allow the configured AO3/FlareSolverr authorities to be private/loopback
    /// (tests/audit mock servers only; never applies to arbitrary URLs).
    pub allow_private_endpoints: bool,
    /// Retry/backoff policy for 429/5xx responses.
    pub retry: RetryPolicy,
}

impl Ao3ClientConfig {
    /// Base configuration with default retry policy and strict networking.
    #[must_use]
    pub fn new(
        base_url: impl Into<String>,
        rate_limit_rpm: u32,
        user_agent: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            rate_limit_rpm,
            flaresolverr_url: None,
            user_agent: user_agent.into(),
            allow_private_endpoints: false,
            retry: RetryPolicy::default(),
        }
    }

    /// Enable/disable loopback mock endpoints.
    #[must_use]
    pub fn with_allow_private(mut self, allow: bool) -> Self {
        self.allow_private_endpoints = allow;
        self
    }

    /// Configure the FlareSolverr bridge.
    #[must_use]
    pub fn with_flaresolverr(mut self, url: Option<String>) -> Self {
        self.flaresolverr_url = url;
        self
    }

    /// Override the retry policy.
    #[must_use]
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }
}

/// One imported chapter fetched from AO3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedChapter {
    /// Zero-based chapter index.
    pub index: i64,
    pub title: String,
    /// Sanitized chapter HTML (safe for `chapter_cache`).
    pub html: String,
    pub word_count: i64,
}

/// A complete work (metadata + all published chapters).
#[derive(Debug, Clone, PartialEq)]
pub struct FetchedWork {
    pub work: Ao3WorkCard,
    pub chapters: Vec<FetchedChapter>,
    pub language: Option<String>,
}

/// Errors surfaced by the AO3 client. Messages never include cookies or
/// response bodies.
#[derive(Debug, thiserror::Error)]
pub enum Ao3Error {
    #[error("AO3 request failed: {0}")]
    Http(#[from] HttpError),
    #[error("AO3 returned HTTP {status}")]
    Upstream { status: u16 },
    #[error("AO3 returned a challenge page that could not be solved")]
    Challenge,
    #[error("AO3 page could not be parsed: {0}")]
    Parse(#[from] ParseError),
    #[error("invalid AO3 work id")]
    InvalidWorkId,
    #[error("invalid AO3 chapter reference")]
    InvalidChapterRef,
}

impl Ao3Error {
    /// True when the failure was an SSRF/private-address rejection.
    #[must_use]
    pub fn is_ssrf(&self) -> bool {
        matches!(self, Self::Http(err) if err.is_ssrf())
    }
}

#[derive(Clone)]
struct FlareSolverr {
    url: String,
    http: SafeHttpClient,
}

/// Passive, rate-governed AO3 client. Cheap to clone (the governor and HTTP
/// policy are shared).
#[derive(Clone)]
pub struct Ao3Client {
    base_url: String,
    http: SafeHttpClient,
    flare: Option<FlareSolverr>,
    governor: SharedGovernor,
    retry: RetryPolicy,
}

impl std::fmt::Debug for Ao3Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ao3Client")
            .field("base_url", &self.base_url)
            .field("rpm", &self.governor.rpm())
            .field("flaresolverr", &self.flare.is_some())
            .finish_non_exhaustive()
    }
}

impl Ao3Client {
    /// Build a client from configuration.
    #[must_use]
    pub fn new(config: Ao3ClientConfig) -> Self {
        let base_url = config.base_url.trim().trim_end_matches('/').to_owned();
        let http = build_client(
            &config.user_agent,
            &base_url,
            config.allow_private_endpoints,
        );
        let flare = config
            .flaresolverr_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(|url| FlareSolverr {
                url: url.trim_end_matches('/').to_owned(),
                http: build_client(&config.user_agent, url, config.allow_private_endpoints),
            });
        Self {
            base_url,
            http,
            flare,
            governor: std::sync::Arc::new(RateGovernor::new(config.rate_limit_rpm)),
            retry: config.retry,
        }
    }

    /// Replace the internal rate governor with a shared server-wide instance.
    #[must_use]
    pub fn with_governor(mut self, governor: SharedGovernor) -> Self {
        self.governor = governor;
        self
    }

    pub(crate) fn http_client(&self) -> &SafeHttpClient {
        &self.http
    }

    /// Normalized base URL (no trailing slash).
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Shared rate governor.
    #[must_use]
    pub fn governor(&self) -> &SharedGovernor {
        &self.governor
    }

    /// Search AO3 works. `cookie_header` is an optional decrypted `Cookie`
    /// header value; it is never logged.
    pub async fn search(
        &self,
        query: &Ao3Query,
        cookie_header: Option<&str>,
    ) -> Result<Vec<Ao3WorkCard>, Ao3Error> {
        let url = format!("{}{}", self.base_url, query.search_path());
        let html = self.get_html(&url, cookie_header).await?;
        Ok(parse_search_results(&html))
    }

    /// Fetch and parse a work page (metadata + chapter links).
    pub async fn fetch_work(
        &self,
        ao3_id: &str,
        cookie_header: Option<&str>,
    ) -> Result<ParsedWorkPage, Ao3Error> {
        validate_work_id(ao3_id)?;
        let url = format!("{}/works/{}", self.base_url, ao3_id);
        let html = self.get_html(&url, cookie_header).await?;
        Ok(parse_work_page(&html, ao3_id)?)
    }

    /// Fetch and parse one chapter page.
    pub async fn fetch_chapter(
        &self,
        ao3_id: &str,
        chapter_ref: &str,
        cookie_header: Option<&str>,
    ) -> Result<ParsedChapter, Ao3Error> {
        validate_work_id(ao3_id)?;
        if !is_safe_ref(chapter_ref) {
            return Err(Ao3Error::InvalidChapterRef);
        }
        let url = format!(
            "{}/works/{}/chapters/{}",
            self.base_url, ao3_id, chapter_ref
        );
        let html = self.get_html(&url, cookie_header).await?;
        Ok(parse_chapter_page(&html, ao3_id, chapter_ref)?)
    }

    /// Fetch a work and every published chapter. Single-chapter works take
    /// their content from the work page itself.
    pub async fn fetch_work_with_chapters(
        &self,
        ao3_id: &str,
        cookie_header: Option<&str>,
    ) -> Result<FetchedWork, Ao3Error> {
        validate_work_id(ao3_id)?;
        let url = format!("{}/works/{}", self.base_url, ao3_id);
        let html = self.get_html(&url, cookie_header).await?;
        let page: ParsedWorkPage = parse_work_page(&html, ao3_id)?;
        if page.chapters.is_empty() {
            let chapter = parse_chapter_page(&html, ao3_id, "0")?;
            let title = if chapter.title.is_empty() || chapter.title == page.work.title {
                page.work.title.clone()
            } else {
                chapter.title.clone()
            };
            let word_count = chapter.word_count;
            let mut work = page.work;
            if work.words == 0 {
                work.words = word_count;
            }
            work.chapters = 1;
            return Ok(FetchedWork {
                work,
                chapters: vec![FetchedChapter {
                    index: 0,
                    title,
                    html: chapter.html,
                    word_count,
                }],
                language: page.language,
            });
        }

        let links = page.chapters.clone();
        let mut chapters = Vec::with_capacity(links.len());
        let mut total_words = 0_i64;
        for (position, link) in links.iter().enumerate() {
            let chapter = self
                .fetch_chapter(ao3_id, &link.chapter_ref, cookie_header)
                .await?;
            let title = if chapter.title.is_empty() || chapter.title == page.work.title {
                link.title.clone()
            } else {
                chapter.title.clone()
            };
            total_words = total_words.saturating_add(chapter.word_count);
            chapters.push(FetchedChapter {
                index: i64::try_from(position).unwrap_or(i64::MAX),
                title,
                html: chapter.html,
                word_count: chapter.word_count,
            });
        }
        let mut work = page.work;
        if work.words == 0 {
            work.words = total_words;
        }
        if work.chapters <= 0 {
            work.chapters = i64::try_from(chapters.len()).unwrap_or(0);
        }
        Ok(FetchedWork {
            work,
            chapters,
            language: page.language,
        })
    }

    async fn get_html(&self, url: &str, cookie_header: Option<&str>) -> Result<String, Ao3Error> {
        let response = self.fetch_with_retry(url, cookie_header).await?;
        let html = response.text();
        if looks_like_challenge(response.status, &html) {
            if let Some(flare) = &self.flare {
                return self.solve_via_flare(flare, url).await;
            }
            return Err(Ao3Error::Challenge);
        }
        if !response.is_success() {
            return Err(Ao3Error::Upstream {
                status: response.status,
            });
        }
        Ok(html)
    }

    async fn fetch_with_retry(
        &self,
        url: &str,
        cookie_header: Option<&str>,
    ) -> Result<vundabar_metadata::http_safe::FetchedResponse, Ao3Error> {
        let mut attempt = 0_u32;
        loop {
            self.governor.acquire().await;
            let mut headers: Vec<(&str, &str)> = vec![
                ("accept", "text/html,application/xhtml+xml"),
                ("accept-language", "en-US,en;q=0.8"),
            ];
            if let Some(cookie) = cookie_header {
                headers.push(("cookie", cookie));
            }
            let response = self.http.get(url, &headers).await.map_err(Ao3Error::Http)?;
            if is_retryable_status(response.status) && attempt < self.retry.max_retries {
                let delay = backoff_delay(attempt, self.retry);
                tracing::warn!(
                    status = response.status,
                    attempt,
                    delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                    "AO3 retryable status; backing off"
                );
                tokio::time::sleep(delay).await;
                attempt = attempt.saturating_add(1);
                continue;
            }
            return Ok(response);
        }
    }

    async fn solve_via_flare(&self, flare: &FlareSolverr, url: &str) -> Result<String, Ao3Error> {
        self.governor.acquire().await;
        let endpoint = format!("{}/v1", flare.url);
        let body = json!({
            "cmd": "request.get",
            "url": url,
            "maxTimeout": 45_000,
        });
        let response = flare
            .http
            .post_json(&endpoint, &[("accept", "application/json")], &body)
            .await
            .map_err(Ao3Error::Http)?;
        if !response.is_success() {
            return Err(Ao3Error::Challenge);
        }
        let value: Value = response.json().map_err(|_| Ao3Error::Challenge)?;
        let html = value
            .pointer("/solution/response")
            .and_then(Value::as_str)
            .filter(|html| !html.trim().is_empty())
            .ok_or(Ao3Error::Challenge)?;
        Ok(html.to_owned())
    }
}

fn build_client(user_agent: &str, base_url: &str, allow_private: bool) -> SafeHttpClient {
    if allow_private && let Some(authority) = authority_of(base_url) {
        return SafeHttpClient::new(HttpPolicy::operator(
            user_agent,
            vec![authority],
            MAX_TEXT_BYTES,
        ));
    }
    SafeHttpClient::strict(user_agent)
}

fn validate_work_id(ao3_id: &str) -> Result<(), Ao3Error> {
    let trimmed = ao3_id.trim();
    if trimmed.is_empty() || trimmed.len() > 20 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(Ao3Error::InvalidWorkId);
    }
    Ok(())
}

fn is_safe_ref(chapter_ref: &str) -> bool {
    !chapter_ref.is_empty()
        && chapter_ref.len() <= 64
        && chapter_ref
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether a response looks like a Cloudflare-style challenge/interstitial.
fn looks_like_challenge(status: u16, html: &str) -> bool {
    if status != 403 && status != 503 {
        return false;
    }
    let lower = html.to_ascii_lowercase();
    [
        "just a moment",
        "cf-challenge",
        "challenge-platform",
        "checking your browser",
        "attention required",
        "enable javascript and cookies",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

/// Percent-encode a query-string component (`+` for spaces).
fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::{MockResponse, spawn};
    use std::sync::Arc;
    use std::time::Duration;

    const SEARCH_HTML: &str = r#"<ol class="work index group">
      <li class="work-100 work blurb group">
        <h4 class="heading"><a href="/works/100">Mock Work</a></h4>
        <a rel="author" href="/users/tester">tester</a>
        <ul class="tags"><li><a class="tag">Fluff</a></li></ul>
        <dl class="stats"><dt class="words">Words:</dt><dd class="words">321</dd>
        <dt class="chapters">Chapters:</dt><dd class="chapters">1/1</dd></dl>
      </li>
    </ol>"#;

    const WORK_HTML: &str = r#"<html><body>
      <h2 class="title heading">Mock Work</h2>
      <h3 class="byline heading"><a rel="author" href="/users/tester">tester</a></h3>
      <dl class="work meta group">
        <dt class="words">Words:</dt><dd class="words">321</dd>
        <dt class="chapters">Chapters:</dt><dd class="chapters">2/2</dd>
      </dl>
      <div id="chapter_index"><ul>
        <li><a href="/works/555/chapters/1">1. First</a></li>
        <li><a href="/works/555/chapters/2">2. Second</a></li>
      </ul></div>
    </body></html>"#;

    const CHAPTER_1_HTML: &str = r#"<html><body><h2 class="title heading">Mock Work</h2>
      <div id="chapters"><div class="chapter"><div class="chapter-header"><h3 class="title">First</h3></div>
      <div class="userstuff"><p>First chapter body.</p></div></div></div></body></html>"#;

    const CHAPTER_2_HTML: &str = r#"<html><body><h2 class="title heading">Mock Work</h2>
      <div id="chapters"><div class="chapter"><div class="chapter-header"><h3 class="title">Second</h3></div>
      <div class="userstuff"><p>Second chapter body.</p><script>alert(1)</script></div></div></div></body></html>"#;

    fn test_client(base_url: &str) -> Ao3Client {
        // 120 rpm = 500 ms spacing; tests issue a handful of requests.
        Ao3Client::new(
            Ao3ClientConfig::new(base_url, 120, "VundabarTests/1.0").with_allow_private(true),
        )
    }

    #[tokio::test]
    async fn search_sends_query_and_cookie_and_parses_results() {
        let server = spawn(|request| {
            assert_eq!(request.method, "GET");
            if request.path.starts_with("/works/search?") {
                MockResponse::html(SEARCH_HTML)
            } else {
                MockResponse::status(404, "text/plain", "not found")
            }
        })
        .await;
        let client = test_client(&server.base_url);
        let results = client
            .search(
                &Ao3Query {
                    q: Some("mock work".to_owned()),
                    tag: Some("Fluff".to_owned()),
                    page: 1,
                    ..Ao3Query::default()
                },
                Some("_otwarchive_session=abc123"),
            )
            .await
            .expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].ao3_id, "100");
        assert_eq!(results[0].title, "Mock Work");
        let requests = server.requests.lock();
        assert_eq!(requests.len(), 1);
        let path = &requests[0].path;
        assert!(
            path.contains("work_search[query]=mock+work"),
            "path: {path}"
        );
        assert!(
            path.contains("work_search[other_tag_names]=Fluff"),
            "path: {path}"
        );
        assert!(path.contains("page=1"), "path: {path}");
        assert_eq!(
            requests[0].header("cookie"),
            Some("_otwarchive_session=abc123")
        );
    }

    #[tokio::test]
    async fn fetch_work_with_chapters_collects_and_sanitizes_all_chapters() {
        let server = spawn(|request| match request.path.as_str() {
            "/works/555" => MockResponse::html(WORK_HTML),
            "/works/555/chapters/1" => MockResponse::html(CHAPTER_1_HTML),
            "/works/555/chapters/2" => MockResponse::html(CHAPTER_2_HTML),
            _ => MockResponse::status(404, "text/plain", "not found"),
        })
        .await;
        let client = test_client(&server.base_url);
        let fetched = client
            .fetch_work_with_chapters("555", None)
            .await
            .expect("fetch work");
        assert_eq!(fetched.work.ao3_id, "555");
        assert_eq!(fetched.work.title, "Mock Work");
        assert_eq!(fetched.work.chapters, 2);
        assert_eq!(fetched.chapters.len(), 2);
        assert_eq!(fetched.chapters[0].index, 0);
        assert_eq!(fetched.chapters[0].title, "First");
        assert!(fetched.chapters[0].html.contains("First chapter body."));
        assert_eq!(fetched.chapters[1].title, "Second");
        assert!(fetched.chapters[1].html.contains("Second chapter body."));
        assert!(!fetched.chapters[1].html.contains("alert(1)"));
        assert_eq!(server.requests.lock().len(), 3);
    }

    #[tokio::test]
    async fn retry_backs_off_on_503_then_succeeds() {
        // First request is 503, subsequent ones 200.
        let fail_then_ok = spawn({
            let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            move |_request| {
                let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    MockResponse::status(503, "text/plain", "try later")
                } else {
                    MockResponse::html(SEARCH_HTML)
                }
            }
        })
        .await;
        let client = Ao3Client::new(
            Ao3ClientConfig::new(&fail_then_ok.base_url, 120, "VundabarTests/1.0")
                .with_allow_private(true)
                .with_retry(RetryPolicy::new(
                    2,
                    Duration::from_millis(5),
                    Duration::from_millis(10),
                )),
        );
        let results = client
            .search(&Ao3Query::default(), None)
            .await
            .expect("retry search");
        assert_eq!(results.len(), 1);
        assert_eq!(fail_then_ok.requests.lock().len(), 2, "expected one retry");
    }

    #[tokio::test]
    async fn strict_client_refuses_loopback_mock() {
        let server = spawn(|_request| MockResponse::html(SEARCH_HTML)).await;
        let client = Ao3Client::new(Ao3ClientConfig::new(
            &server.base_url,
            120,
            "VundabarTests/1.0",
        ));
        let err = client
            .search(&Ao3Query::default(), None)
            .await
            .expect_err("strict client must block loopback");
        assert!(err.is_ssrf(), "expected SSRF rejection, got {err}");
        assert!(server.requests.lock().is_empty());
    }

    #[tokio::test]
    async fn http_error_status_is_reported_as_upstream() {
        let server = spawn(|_request| MockResponse::status(404, "text/plain", "missing")).await;
        let client = test_client(&server.base_url);
        let err = client
            .search(&Ao3Query::default(), None)
            .await
            .expect_err("404 must fail");
        assert!(
            matches!(err, Ao3Error::Upstream { status: 404 }),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn invalid_ids_and_refs_are_rejected_before_any_request() {
        let server = spawn(|_request| MockResponse::html("")).await;
        let client = test_client(&server.base_url);
        assert!(matches!(
            client.fetch_work("../etc", None).await,
            Err(Ao3Error::InvalidWorkId)
        ));
        assert!(matches!(
            client.fetch_chapter("555", "../x", None).await,
            Err(Ao3Error::InvalidChapterRef)
        ));
        assert!(server.requests.lock().is_empty());
    }

    #[test]
    fn query_path_encodes_parameters() {
        let query = Ao3Query {
            q: Some("slow burn & angst".to_owned()),
            fandom: Some("Original Work".to_owned()),
            tag: Some("Fluff".to_owned()),
            rating: Some("Teen And Up Audiences".to_owned()),
            sort: Some("kudos".to_owned()),
            page: 3,
        };
        let path = query.search_path();
        assert!(path.starts_with("/works/search?"));
        assert!(path.contains("work_search[query]=slow+burn+%26+angst"));
        assert!(path.contains("work_search[fandom_names]=Original+Work"));
        assert!(path.contains("work_search[other_tag_names]=Fluff"));
        assert!(path.contains("work_search[rating_ids]=11"));
        assert!(path.contains("work_search[sort_column]=kudos_count"));
        assert!(path.contains("page=3"));
        assert_eq!(Ao3Query::default().search_path(), "/works/search?page=1");
        assert_eq!(ao3_sort_column("updated"), "revised_at");
        assert_eq!(ao3_sort_column("custom"), "custom");
    }

    #[test]
    fn challenge_detection_matches_cloudflare_markers() {
        assert!(looks_like_challenge(403, "<title>Just a moment...</title>"));
        assert!(looks_like_challenge(503, "<div id=\"cf-challenge\"></div>"));
        assert!(looks_like_challenge(
            403,
            "Checking your browser before accessing"
        ));
        assert!(!looks_like_challenge(
            403,
            "<html><body>Forbidden</body></html>"
        ));
        assert!(!looks_like_challenge(200, "Just a moment"));
        assert!(!looks_like_challenge(500, "Just a moment"));
    }
}
