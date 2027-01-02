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
use vundabar_metadata::http_safe::{HttpError, SafeHttpClient, client_for_provider};
use vundabar_types::Ao3WorkCard;

use crate::governor::{
    RateGovernor, RetryPolicy, SharedGovernor, backoff_delay, is_retryable_status,
};
use crate::parser::{
    ParseError, ParsedChapter, ParsedWorkPage, parse_chapter_page, parse_chapter_page_doc,
    parse_search_results, parse_work_page, parse_work_page_doc,
};

/// Query parameters for an AO3 works search (full Work Search parity).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ao3Query {
    pub q: Option<String>,
    pub title: Option<String>,
    pub creator: Option<String>,
    pub date: Option<String>,
    pub complete: Option<String>,
    pub crossover: Option<String>,
    pub single_chapter: Option<bool>,
    pub words: Option<String>,
    pub language: Option<String>,
    pub fandom: Option<String>,
    pub rating: Option<String>,
    pub warnings: Option<String>,
    pub categories: Option<String>,
    pub characters: Option<String>,
    pub relationships: Option<String>,
    pub tag: Option<String>,
    pub hits: Option<String>,
    pub kudos: Option<String>,
    pub comments: Option<String>,
    pub bookmarks: Option<String>,
    pub sort: Option<String>,
    pub sort_direction: Option<String>,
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
        let push_opt = |parts: &mut Vec<String>, key: &str, value: &Option<String>| {
            if let Some(v) = value.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(format!("{key}={}", encode_query(v)));
            }
        };
        push_opt(&mut parts, "work_search[query]", &self.q);
        push_opt(&mut parts, "work_search[title]", &self.title);
        push_opt(&mut parts, "work_search[creators]", &self.creator);
        push_opt(&mut parts, "work_search[revised_at]", &self.date);
        if let Some(complete) = self.complete.as_deref().and_then(ao3_complete_param) {
            parts.push(format!("work_search[complete]={complete}"));
        }
        if let Some(crossover) = self.crossover.as_deref().and_then(ao3_crossover_param) {
            parts.push(format!("work_search[crossover]={crossover}"));
        }
        if self.single_chapter.unwrap_or(false) {
            parts.push("work_search[single_chapter]=1".to_owned());
        }
        push_opt(&mut parts, "work_search[word_count]", &self.words);
        push_opt(&mut parts, "work_search[language_id]", &self.language);
        push_opt(&mut parts, "work_search[fandom_names]", &self.fandom);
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
        if let Some(warnings) = self.warnings.as_deref() {
            for token in split_csv(warnings) {
                parts.push(format!(
                    "work_search[archive_warning_ids][]={}",
                    encode_query(ao3_warning_id(token))
                ));
            }
        }
        if let Some(categories) = self.categories.as_deref() {
            for token in split_csv(categories) {
                parts.push(format!(
                    "work_search[category_ids][]={}",
                    encode_query(ao3_category_id(token))
                ));
            }
        }
        push_opt(&mut parts, "work_search[character_names]", &self.characters);
        push_opt(
            &mut parts,
            "work_search[relationship_names]",
            &self.relationships,
        );
        push_opt(&mut parts, "work_search[other_tag_names]", &self.tag);
        push_opt(&mut parts, "work_search[hits]", &self.hits);
        push_opt(&mut parts, "work_search[kudos_count]", &self.kudos);
        push_opt(&mut parts, "work_search[comments_count]", &self.comments);
        push_opt(&mut parts, "work_search[bookmarks_count]", &self.bookmarks);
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
        if let Some(dir) = self.sort_direction.as_deref().and_then(ao3_sort_direction) {
            parts.push(format!("work_search[sort_direction]={dir}"));
        }
        parts.push(format!("page={}", self.page_or_first()));
        format!("/works/search?{}", parts.join("&"))
    }
}

fn split_csv(raw: &str) -> Vec<&str> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

pub(crate) fn ao3_complete_param(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "t" | "1" | "complete" | "completed" => Some("T"),
        "false" | "f" | "0" | "wip" | "incomplete" => Some("F"),
        _ => None,
    }
}

pub(crate) fn ao3_crossover_param(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "false" | "f" | "0" | "exclude" => Some("F"),
        "true" | "t" | "1" | "only" => Some("T"),
        _ => None,
    }
}

pub(crate) fn ao3_warning_id(raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cntw" | "creator chose not to use archive warnings" | "choose_not_to_warn" | "14" => "14",
        "violence" | "graphic depictions of violence" | "17" => "17",
        "death" | "major character death" | "18" => "18",
        "none" | "no archive warnings apply" | "no_warnings" | "16" => "16",
        "noncon" | "rape/non-con" | "rape_noncon" | "19" => "19",
        "underage" | "underage sex" | "20" => "20",
        _ => raw.trim(),
    }
}

pub(crate) fn ao3_category_id(raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "f/f" | "ff" | "116" => "116",
        "f/m" | "fm" | "22" => "22",
        "gen" | "21" => "21",
        "m/m" | "mm" | "23" => "23",
        "multi" | "2246" => "2246",
        "other" | "24" => "24",
        _ => raw.trim(),
    }
}

pub(crate) fn ao3_sort_direction(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "asc" | "ascending" => Some("asc"),
        "desc" | "descending" => Some("desc"),
        _ => None,
    }
}

pub(crate) fn ao3_rating_id(rating: &str) -> &str {
    match rating.to_ascii_lowercase().as_str() {
        "not_rated" | "not rated" | "none" | "9" => "9",
        "general" | "g" | "general audiences" | "10" => "10",
        "teen" | "t" | "teen and up audiences" | "11" => "11",
        "mature" | "m" | "12" => "12",
        "explicit" | "e" | "13" => "13",
        _ => rating,
    }
}

pub(crate) fn ao3_sort_column(sort: &str) -> &str {
    match sort {
        "kudos" => "kudos_count",
        "updated" | "revised" => "revised_at",
        "created" | "posted" => "created_at",
        "author" | "creator" => "authors_to_sort_on",
        "words" => "word_count",
        "title" => "title_to_sort_on",
        "hits" => "hits",
        "bookmarks" => "bookmarks_count",
        "comments" => "comments_count",
        "best_match" | "relevance" | "score" => "_score",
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
        let http = client_for_provider(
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
                http: client_for_provider(&config.user_agent, url, config.allow_private_endpoints),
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
        let page: ParsedWorkPage = {
            let doc = scraper::Html::parse_document(&html);
            let page = parse_work_page_doc(&doc, ao3_id)?;
            if page.chapters.is_empty() {
                let chapter = parse_chapter_page_doc(&doc, ao3_id, "0")?;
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
            page
        };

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

    pub(crate) async fn get_html(
        &self,
        url: &str,
        cookie_header: Option<&str>,
    ) -> Result<String, Ao3Error> {
        self.get_with_accept(url, cookie_header, "text/html,application/xhtml+xml")
            .await
    }

    pub(crate) async fn get_with_accept(
        &self,
        url: &str,
        cookie_header: Option<&str>,
        accept: &str,
    ) -> Result<String, Ao3Error> {
        let response = self.fetch_with_retry(url, cookie_header, accept).await?;
        let text = response.text();
        if looks_like_challenge(response.status, &text) {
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
        Ok(text)
    }

    async fn fetch_with_retry(
        &self,
        url: &str,
        cookie_header: Option<&str>,
        accept: &str,
    ) -> Result<vundabar_metadata::http_safe::FetchedResponse, Ao3Error> {
        let mut attempt = 0_u32;
        loop {
            self.governor.acquire().await;
            let mut headers: Vec<(&str, &str)> =
                vec![("accept", accept), ("accept-language", "en-US,en;q=0.8")];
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

pub(crate) use vundabar_metadata::encode_query;

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
