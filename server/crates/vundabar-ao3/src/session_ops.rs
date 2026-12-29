//! AO3 session HTTP operations: live verification (`ping`), CSRF token
//! refresh (`/token_dispenser.json`), and username/password login
//! (`/users/login`).
//!
//! All network calls go through `SafeHttpClient::request_once` (SSRF-safe,
//! no automatic redirect following so `Set-Cookie` and `Location` are
//! inspected accurately) and acquire a slot from the shared `RateGovernor`.

use std::sync::LazyLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use scraper::{Html, Selector};
use serde::Deserialize;

static LOGIN_USER_SELECTORS: [LazyLock<Option<Selector>>; 3] = [
    LazyLock::new(|| Selector::parse("#greeting a[href^='/users/']").ok()),
    LazyLock::new(|| Selector::parse("nav a[href^='/users/']").ok()),
    LazyLock::new(|| Selector::parse("a[href^='/users/']").ok()),
];
static CSRF_META_SELECTOR: LazyLock<Option<Selector>> =
    LazyLock::new(|| Selector::parse("meta[name='csrf-token']").ok());
static PSEUD_LINK_SELECTOR: LazyLock<Option<Selector>> =
    LazyLock::new(|| Selector::parse("ul.pseud.index li h4 a, .pseud.index h4 a").ok());

use crate::client::{Ao3Client, Ao3Error};
use crate::handoff::{SessionState, StoredSession};

/// Outcome of `ping` / live session verification.
#[derive(Debug, Clone)]
pub struct SessionVerifyOutcome {
    pub state: SessionState,
    pub username: Option<String>,
    pub pseuds: Vec<String>,
    pub latency_ms: u64,
    pub message: String,
    pub updated_session: StoredSession,
}

/// Outcome of `POST /users/login`.
#[derive(Debug, Clone)]
pub struct SessionLoginOutcome {
    pub state: SessionState,
    pub username: Option<String>,
    pub pseuds: Vec<String>,
    pub session: StoredSession,
}

/// Outcome of CSRF token refresh (`/token_dispenser.json`).
#[derive(Debug, Clone)]
pub struct TokenRefreshOutcome {
    pub refreshed: bool,
    pub updated_session: StoredSession,
}

#[derive(Deserialize)]
struct TokenDispenserBody {
    token: String,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

async fn send_once(
    client: &Ao3Client,
    method: &str,
    path: &str,
    cookie_header: Option<&str>,
    user_agent: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<(&str, Vec<u8>)>,
) -> Result<vundabar_metadata::http_safe::FetchedResponse, Ao3Error> {
    client.governor().acquire().await;
    let url = format!("{}{}", client.base_url(), path);
    let mut headers: Vec<(&str, &str)> = Vec::with_capacity(extra_headers.len() + 3);
    headers.push(("accept", "text/html,application/xhtml+xml,*/*;q=0.8"));
    if let Some(cookie) = cookie_header.filter(|c| !c.is_empty()) {
        headers.push(("cookie", cookie));
    }
    if let Some(ua) = user_agent.filter(|u| !u.is_empty()) {
        headers.push(("user-agent", ua));
    }
    headers.extend_from_slice(extra_headers);
    Ok(client
        .http_client()
        .request_once(method, &url, &headers, body)
        .await?)
}

fn looks_like_edge_block(status: u16, headers: &[(String, String)], body: &str) -> bool {
    if !matches!(status, 403 | 503) {
        return false;
    }
    let has_cf = headers.iter().any(|(k, v)| {
        k == "cf-ray" || (k == "server" && v.to_ascii_lowercase().contains("cloudflare"))
    });
    let lower = body.to_ascii_lowercase();
    has_cf
        || lower.contains("just a moment")
        || lower.contains("cf-browser-verification")
        || lower.contains("challenge-platform")
        || lower.contains("checking your browser")
}

/// Extract the logged-in AO3 username from HTML navigation links.
#[must_use]
pub fn extract_logged_in_username(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    extract_logged_in_username_from_doc(&doc)
}

fn extract_logged_in_username_from_doc(doc: &Html) -> Option<String> {
    for sel_lock in &LOGIN_USER_SELECTORS {
        let Some(sel) = sel_lock.as_ref() else {
            continue;
        };
        for el in doc.select(sel) {
            let Some(href) = el.value().attr("href") else {
                continue;
            };
            let rest = href.trim().strip_prefix("/users/")?;
            let segment = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
            if segment.is_empty()
                || matches!(
                    segment,
                    "login" | "logout" | "password" | "new" | "confirmation"
                )
            {
                continue;
            }
            return Some(segment.to_owned());
        }
    }
    None
}

/// Extract `<meta name="csrf-token" content="...">` from an AO3 HTML page.
#[must_use]
pub fn extract_csrf_token(html: &str) -> Option<String> {
    let doc = Html::parse_document(html);
    extract_csrf_token_from_doc(&doc)
}

fn extract_csrf_token_from_doc(doc: &Html) -> Option<String> {
    let sel = CSRF_META_SELECTOR.as_ref()?;
    doc.select(sel)
        .next()
        .and_then(|el| el.value().attr("content"))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(ToOwned::to_owned)
}

/// Extract pseud names from `/users/{username}/pseuds`.
#[must_use]
pub fn extract_pseuds(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    extract_pseuds_from_doc(&doc)
}

fn extract_pseuds_from_doc(doc: &Html) -> Vec<String> {
    let Some(sel) = PSEUD_LINK_SELECTOR.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for el in doc.select(sel) {
        if let Some(href) = el.value().attr("href") {
            let trimmed = href.trim_end_matches('/');
            if trimmed.ends_with("/works")
                || trimmed.ends_with("/bookmarks")
                || trimmed.ends_with("/series")
                || trimmed.ends_with("/gifts")
                || trimmed.ends_with("/edit")
                || trimmed.ends_with("/delete")
            {
                continue;
            }
        }
        let text = el.text().collect::<String>().trim().to_owned();
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// Verify an existing `StoredSession` against AO3 without erasing cookies on
/// transient network errors.
pub async fn verify_session(
    client: &Ao3Client,
    session: &StoredSession,
    username_hint: Option<&str>,
) -> Result<SessionVerifyOutcome, Ao3Error> {
    let now = now_secs();
    let mut updated = session.clone();
    if !updated.is_complete(now) {
        return Ok(SessionVerifyOutcome {
            state: SessionState::SessionIncomplete,
            username: username_hint.map(ToOwned::to_owned),
            pseuds: Vec::new(),
            latency_ms: 0,
            message: "Missing required _otwarchive_session or user_credentials cookie.".to_owned(),
            updated_session: updated,
        });
    }

    let path = match username_hint.map(str::trim).filter(|u| !u.is_empty()) {
        Some(user) => format!("/users/{user}/subscriptions"),
        None => "/".to_owned(),
    };
    let cookie_header = updated.cookie_header(now);
    let started = Instant::now();
    let resp = send_once(
        client,
        "GET",
        &path,
        Some(&cookie_header),
        updated.user_agent.as_deref(),
        &[],
        None,
    )
    .await?;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    updated.merge_set_cookies(&resp.headers);

    let body = resp.text();
    if resp.status == 429 {
        return Err(Ao3Error::Upstream { status: 429 });
    }
    if looks_like_edge_block(resp.status, &resp.headers, &body) {
        return Ok(SessionVerifyOutcome {
            state: SessionState::Blocked,
            username: username_hint.map(ToOwned::to_owned),
            pseuds: Vec::new(),
            latency_ms,
            message: "AO3 edge returned a Cloudflare challenge.".to_owned(),
            updated_session: updated,
        });
    }
    if (300..400).contains(&resp.status) {
        let loc = resp.header("location").unwrap_or("").to_ascii_lowercase();
        let (state, msg) = if loc.contains("/lost_cookie") {
            (
                SessionState::SessionIncomplete,
                "AO3 redirected to /lost_cookie — session cookies are incomplete.",
            )
        } else {
            (
                SessionState::LoggedOut,
                "AO3 redirected to login — session has expired.",
            )
        };
        return Ok(SessionVerifyOutcome {
            state,
            username: username_hint.map(ToOwned::to_owned),
            pseuds: Vec::new(),
            latency_ms,
            message: msg.to_owned(),
            updated_session: updated,
        });
    }
    if !resp.is_success() {
        return Err(Ao3Error::Upstream {
            status: resp.status,
        });
    }

    let detected = {
        let doc = Html::parse_document(&body);
        if let Some(csrf) = extract_csrf_token_from_doc(&doc) {
            updated.csrf_token = Some(csrf);
        }
        extract_logged_in_username_from_doc(&doc)
    };
    let username = detected.or_else(|| username_hint.map(ToOwned::to_owned));
    let Some(ref user) = username else {
        return Ok(SessionVerifyOutcome {
            state: SessionState::LoggedOut,
            username: None,
            pseuds: Vec::new(),
            latency_ms,
            message: "AO3 did not recognize an authenticated session.".to_owned(),
            updated_session: updated,
        });
    };

    // Best-effort pseud list lookup (non-fatal if skipped or rate-limited).
    let pseuds = fetch_pseuds_best_effort(client, &updated, user).await;
    Ok(SessionVerifyOutcome {
        state: SessionState::Active,
        username,
        pseuds,
        latency_ms,
        message: "AO3 session is active.".to_owned(),
        updated_session: updated,
    })
}

async fn fetch_pseuds_best_effort(
    client: &Ao3Client,
    session: &StoredSession,
    username: &str,
) -> Vec<String> {
    let cookie_header = session.cookie_header(now_secs());
    let path = format!("/users/{username}/pseuds");
    match send_once(
        client,
        "GET",
        &path,
        Some(&cookie_header),
        session.user_agent.as_deref(),
        &[],
        None,
    )
    .await
    {
        Ok(resp) if resp.is_success() => extract_pseuds(&resp.text()),
        _ => Vec::new(),
    }
}

/// Refresh the session's CSRF authenticity token via `/token_dispenser.json`
/// (falling back to `<meta name="csrf-token">` on `GET /`).
pub async fn refresh_csrf_token(
    client: &Ao3Client,
    session: &StoredSession,
) -> Result<TokenRefreshOutcome, Ao3Error> {
    let mut updated = session.clone();
    let cookie_header = updated.cookie_header(now_secs());
    let resp = send_once(
        client,
        "GET",
        "/token_dispenser.json",
        (!cookie_header.is_empty()).then_some(cookie_header.as_str()),
        updated.user_agent.as_deref(),
        &[
            ("accept", "application/json, text/javascript, */*; q=0.01"),
            ("x-requested-with", "XMLHttpRequest"),
        ],
        None,
    )
    .await?;
    updated.merge_set_cookies(&resp.headers);
    if resp.is_success()
        && let Ok(parsed) = resp.json::<TokenDispenserBody>()
        && !parsed.token.trim().is_empty()
    {
        updated.csrf_token = Some(parsed.token.trim().to_owned());
        return Ok(TokenRefreshOutcome {
            refreshed: true,
            updated_session: updated,
        });
    }
    if resp.status == 429 {
        return Err(Ao3Error::Upstream { status: 429 });
    }
    let body = resp.text();
    if looks_like_edge_block(resp.status, &resp.headers, &body) {
        return Err(Ao3Error::Challenge);
    }
    // Fallback to `GET /` meta tag.
    let home = send_once(
        client,
        "GET",
        "/",
        (!cookie_header.is_empty()).then_some(cookie_header.as_str()),
        updated.user_agent.as_deref(),
        &[],
        None,
    )
    .await?;
    updated.merge_set_cookies(&home.headers);
    if home.is_success()
        && let Some(token) = extract_csrf_token(&home.text())
    {
        updated.csrf_token = Some(token);
        return Ok(TokenRefreshOutcome {
            refreshed: true,
            updated_session: updated,
        });
    }
    Ok(TokenRefreshOutcome {
        refreshed: false,
        updated_session: updated,
    })
}

/// Log in to AO3 with username/email + password using the lightweight
/// `/token_dispenser.json` → `POST /users/login` flow.
pub async fn login_with_password(
    client: &Ao3Client,
    login: &str,
    password: &str,
    user_agent: Option<&str>,
) -> Result<SessionLoginOutcome, Ao3Error> {
    let mut session = StoredSession {
        cookies: Vec::new(),
        user_agent: user_agent.map(ToOwned::to_owned),
        csrf_token: None,
        source: Some("login".to_owned()),
    };
    let token_res = refresh_csrf_token(client, &session).await?;
    session = token_res.updated_session;
    let csrf = session
        .csrf_token
        .clone()
        .ok_or(Ao3Error::Upstream { status: 502 })?;

    let form = form_urlencoded_body(&[
        ("authenticity_token", csrf.as_str()),
        ("user[login]", login),
        ("user[password]", password),
        ("user[remember_me]", "1"),
        ("commit", "Log in"),
    ]);
    let cookie_header = session.cookie_header(now_secs());
    let origin = client.base_url().to_owned();
    let referer = format!("{origin}/users/login");
    let resp = send_once(
        client,
        "POST",
        "/users/login",
        (!cookie_header.is_empty()).then_some(cookie_header.as_str()),
        session.user_agent.as_deref(),
        &[
            ("origin", origin.as_str()),
            ("referer", referer.as_str()),
            ("x-csrf-token", csrf.as_str()),
        ],
        Some(("application/x-www-form-urlencoded; charset=UTF-8", form)),
    )
    .await?;
    session.merge_set_cookies(&resp.headers);

    if resp.status == 429 {
        return Err(Ao3Error::Upstream { status: 429 });
    }
    let body = resp.text();
    if looks_like_edge_block(resp.status, &resp.headers, &body) {
        return Err(Ao3Error::Challenge);
    }

    if (300..400).contains(&resp.status) {
        let loc = resp.header("location").unwrap_or("");
        let loc_lower = loc.to_ascii_lowercase();
        if loc_lower.contains("/lost_cookie") {
            return Ok(SessionLoginOutcome {
                state: SessionState::SessionIncomplete,
                username: None,
                pseuds: Vec::new(),
                session,
            });
        }
        if loc_lower.contains("/users/login") || loc_lower.contains("/auth_error") {
            return Ok(SessionLoginOutcome {
                state: SessionState::LoggedOut,
                username: None,
                pseuds: Vec::new(),
                session,
            });
        }
        if let Some(after) = loc.split("/users/").nth(1) {
            let user = after
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .trim()
                .to_owned();
            if !user.is_empty() {
                let pseuds = fetch_pseuds_best_effort(client, &session, &user).await;
                return Ok(SessionLoginOutcome {
                    state: SessionState::Active,
                    username: Some(user),
                    pseuds,
                    session,
                });
            }
        }
    }

    if resp.is_success()
        && let Some(user) = extract_logged_in_username(&body)
    {
        let pseuds = fetch_pseuds_best_effort(client, &session, &user).await;
        return Ok(SessionLoginOutcome {
            state: SessionState::Active,
            username: Some(user),
            pseuds,
            session,
        });
    }

    Ok(SessionLoginOutcome {
        state: SessionState::LoggedOut,
        username: None,
        pseuds: Vec::new(),
        session,
    })
}

fn form_urlencoded_body(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut out = String::new();
    for (idx, (k, v)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        push_form_encoded(&mut out, k);
        out.push('=');
        push_form_encoded(&mut out, v);
    }
    out.into_bytes()
}

fn push_form_encoded(out: &mut String, raw: &str) {
    for &b in raw.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::extract_pseuds;

    #[test]
    fn extract_pseuds_ignores_work_counts_and_edit_links() {
        let html = r#"
        <ul class="pseud index group">
          <li class="user pseud picture blurb group">
            <div class="header module">
              <h4 class="heading">
                <a href="/users/PlaAkaMa/pseuds/PlaAkaMa">PlaAkaMa</a>
              </h4>
              <h5 class="heading">
                <a href="/users/PlaAkaMa/pseuds/PlaAkaMa/works">3 works</a>
              </h5>
            </div>
            <ul class="actions">
              <li><a href="/users/PlaAkaMa/pseuds/PlaAkaMa/edit">Edit PlaAkaMa</a></li>
            </ul>
          </li>
          <li class="user pseud picture blurb group">
            <div class="header module">
              <h4 class="heading">
                <a href="/users/PlaAkaMa/pseuds/AltName">AltName</a>
              </h4>
            </div>
          </li>
        </ul>
        "#;
        assert_eq!(extract_pseuds(html), vec!["PlaAkaMa", "AltName"]);
    }
}
