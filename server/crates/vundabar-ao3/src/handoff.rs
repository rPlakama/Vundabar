//! Clean-room AO3 session jar, state machine and multi-format handoff parser.
//!
//! Accepts the four standard session handoff formats:
//! 1. Browser DevTools `Copy as cURL` (extracts `Cookie` and bound `User-Agent`,
//!    verifying the target host is an official AO3 domain);
//! 2. JSON (`StoredSession` object or Cookie-Editor JSON cookie array);
//! 3. Netscape `cookies.txt` (including `#HttpOnly_` prefix, 7 tab columns);
//! 4. Raw `Cookie:` header or `name=value` lines.
//!
//! Cookie values and CSRF tokens are never printed by `Debug`.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

pub const COOKIE_SESSION: &str = "_otwarchive_session";
pub const COOKIE_USER_CREDENTIALS: &str = "user_credentials";
pub const COOKIE_REMEMBER_TOKEN: &str = "remember_user_token";
pub const COOKIE_CF_CLEARANCE: &str = "cf_clearance";
pub const COOKIE_CF_BM: &str = "__cf_bm";

const MAX_COOKIES: usize = 48;
const MAX_COOKIE_NAME_CHARS: usize = 128;
const MAX_COOKIE_VALUE_CHARS: usize = 4096;
const MAX_UA_CHARS: usize = 512;

/// Official AO3 hostnames accepted during handoff URL / cookie-domain checks.
pub const OFFICIAL_AO3_HOSTS: &[&str] = &[
    "archiveofourown.org",
    "www.archiveofourown.org",
    "archiveofourown.gay",
    "ao3.org",
    "archiveofourown.com",
    "archiveofourown.net",
    "archive.transformativeworks.org",
];

const COOKIE_ATTR_NAMES: &[&str] = &[
    "path",
    "domain",
    "expires",
    "max-age",
    "samesite",
    "secure",
    "httponly",
    "priority",
    "partitioned",
    "comment",
    "version",
];

/// 5-state AO3 session lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Imported,
    Active,
    LoggedOut,
    SessionIncomplete,
    Blocked,
}

impl SessionState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Imported => "imported",
            Self::Active => "active",
            Self::LoggedOut => "logged_out",
            Self::SessionIncomplete => "session_incomplete",
            Self::Blocked => "blocked",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "active" => Self::Active,
            "logged_out" => Self::LoggedOut,
            "session_incomplete" => Self::SessionIncomplete,
            "blocked" => Self::Blocked,
            _ => Self::Imported,
        }
    }
}

/// Handoff import mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffMode {
    /// Full browser handoff: preserves `cf_clearance` and bound `User-Agent`.
    Handoff,
    /// Cookie-file import: strips volatile edge cookies (`cf_clearance`, `__cf_bm`).
    CookieFile,
}

/// One persisted AO3 cookie (value redacted in `Debug`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
}

impl fmt::Debug for StoredCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredCookie")
            .field("name", &self.name)
            .field("value", &"[redacted]")
            .field("domain", &self.domain)
            .field("expires", &self.expires)
            .finish()
    }
}

/// Encrypted AO3 session payload stored in `ao3_sessions`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSession {
    pub cookies: Vec<StoredCookie>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csrf_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.cookies.iter().map(|c| c.name.as_str()).collect();
        f.debug_struct("StoredSession")
            .field("cookie_names", &names)
            .field("has_user_agent", &self.user_agent.is_some())
            .field("has_csrf_token", &self.csrf_token.is_some())
            .field("source", &self.source)
            .finish()
    }
}

impl StoredSession {
    /// True when both `_otwarchive_session` and `user_credentials` are present
    /// and not expired relative to `now_secs` (Unix seconds).
    #[must_use]
    pub fn is_complete(&self, now_secs: i64) -> bool {
        self.has_active_cookie(COOKIE_SESSION, now_secs)
            && self.has_active_cookie(COOKIE_USER_CREDENTIALS, now_secs)
    }

    /// True when `remember_user_token` is present and not expired.
    #[must_use]
    pub fn has_remember_token(&self, now_secs: i64) -> bool {
        self.has_active_cookie(COOKIE_REMEMBER_TOKEN, now_secs)
    }

    #[must_use]
    fn has_active_cookie(&self, name: &str, now_secs: i64) -> bool {
        self.cookies.iter().any(|c| {
            c.name == name
                && !c.value.trim().is_empty()
                && c.expires.is_none_or(|exp| exp <= 0 || exp > now_secs)
        })
    }

    /// Render the `Cookie` request header value (filtering expired entries).
    #[must_use]
    pub fn cookie_header(&self, now_secs: i64) -> String {
        self.cookies
            .iter()
            .filter(|c| c.expires.is_none_or(|exp| exp <= 0 || exp > now_secs))
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Merge `Set-Cookie` response headers into this jar.
    pub fn merge_set_cookies(&mut self, headers: &[(String, String)]) {
        for (k, v) in headers {
            if !k.eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            let Some(pair) = v.split(';').next() else {
                continue;
            };
            let Some((raw_name, raw_value)) = pair.split_once('=') else {
                continue;
            };
            let name = raw_name.trim();
            let value = raw_value.trim();
            if name.is_empty() || !is_valid_cookie_name(name) || !is_valid_cookie_value(value) {
                continue;
            }
            if value.is_empty() {
                self.cookies.retain(|c| c.name != name);
                continue;
            }
            if let Some(existing) = self.cookies.iter_mut().find(|c| c.name == name) {
                existing.value = value.to_owned();
                existing.expires = None;
            } else if self.cookies.len() < MAX_COOKIES {
                self.cookies.push(StoredCookie {
                    name: name.to_owned(),
                    value: value.to_owned(),
                    domain: None,
                    expires: None,
                });
            }
        }
    }

    /// Strip volatile Cloudflare edge cookies (used in `CookieFile` import mode).
    pub fn strip_ephemeral_edge_cookies(&mut self) {
        self.cookies
            .retain(|c| c.name != COOKIE_CF_CLEARANCE && c.name != COOKIE_CF_BM);
    }
}

/// Errors returned while parsing a handoff payload (never contain cookie values).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HandoffError {
    #[error("handoff payload is empty")]
    Empty,
    #[error("no valid AO3 cookies found in payload")]
    NoCookies,
    #[error("invalid AO3 cookie in handoff")]
    InvalidCookie,
    #[error("too many cookies in handoff (max {MAX_COOKIES})")]
    TooManyCookies,
    #[error("cURL target URL is not an official AO3 domain")]
    NonAo3Host,
    #[error("invalid user-agent header in handoff")]
    InvalidUserAgent,
}

/// Check if a hostname or cookie domain belongs to an official AO3 domain.
#[must_use]
pub fn is_ao3_domain(raw: &str) -> bool {
    let host = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    OFFICIAL_AO3_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
}

fn is_valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_COOKIE_NAME_CHARS
        && name
            .chars()
            .all(|ch| ch.is_ascii_graphic() && ch != ';' && ch != '=')
}

fn is_valid_cookie_value(value: &str) -> bool {
    value.chars().count() <= MAX_COOKIE_VALUE_CHARS
        && value.chars().all(|ch| !ch.is_control() && ch != ';')
}

/// Validate a user-agent string (rejects control characters / CR / LF).
pub fn sanitize_user_agent(raw: &str) -> Result<Option<String>, HandoffError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_UA_CHARS || trimmed.chars().any(char::is_control) {
        return Err(HandoffError::InvalidUserAgent);
    }
    Ok(Some(trimmed.to_owned()))
}

/// Validate a pre-parsed cookie list into a `StoredSession`.
pub fn session_from_cookies(
    cookies: Vec<StoredCookie>,
    user_agent: Option<String>,
    csrf_token: Option<String>,
    source: &str,
    mode: HandoffMode,
) -> Result<StoredSession, HandoffError> {
    let mut dedup: Vec<StoredCookie> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for cookie in cookies {
        let name = cookie.name.trim();
        let value = strip_quotes(cookie.value.trim());
        if name.is_empty() || value.is_empty() {
            continue;
        }
        if COOKIE_ATTR_NAMES
            .iter()
            .any(|attr| attr.eq_ignore_ascii_case(name))
        {
            continue;
        }
        if !is_valid_cookie_name(name) || !is_valid_cookie_value(&value) {
            return Err(HandoffError::InvalidCookie);
        }
        if let Some(domain) = cookie.domain.as_deref().filter(|d| !d.trim().is_empty())
            && !is_ao3_domain(domain)
        {
            continue;
        }
        let clean = StoredCookie {
            name: name.to_owned(),
            value,
            domain: cookie.domain.filter(|d| !d.trim().is_empty()),
            expires: cookie.expires,
        };
        if let Some(&pos) = index.get(name) {
            dedup[pos] = clean;
        } else {
            if dedup.len() >= MAX_COOKIES {
                return Err(HandoffError::TooManyCookies);
            }
            index.insert(name.to_owned(), dedup.len());
            dedup.push(clean);
        }
    }
    let clean_ua = match user_agent {
        Some(ua) => sanitize_user_agent(&ua)?,
        None => None,
    };
    let mut session = StoredSession {
        cookies: dedup,
        user_agent: clean_ua,
        csrf_token: csrf_token
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty() && !t.chars().any(char::is_control)),
        source: Some(source.to_owned()),
    };
    if mode == HandoffMode::CookieFile {
        session.strip_ephemeral_edge_cookies();
    }
    if session.cookies.is_empty() {
        return Err(HandoffError::NoCookies);
    }
    Ok(session)
}

/// Auto-detect and parse any of the 4 Luthesca handoff formats.
pub fn parse_handoff_payload(raw: &str, mode: HandoffMode) -> Result<StoredSession, HandoffError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HandoffError::Empty);
    }
    // 1. Copy as cURL
    if looks_like_curl(trimmed) {
        return parse_curl_handoff(trimmed, mode);
    }
    // 2. JSON (StoredSession object or Cookie-Editor array)
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Some(session) = try_parse_json_handoff(trimmed, mode)?
    {
        return Ok(session);
    }
    // 3. Netscape cookies.txt or raw Cookie header lines
    parse_text_cookies(trimmed, mode)
}

fn looks_like_curl(raw: &str) -> bool {
    let first = raw.split_whitespace().next().unwrap_or("");
    first.eq_ignore_ascii_case("curl") || first.eq_ignore_ascii_case("curl.exe")
}

fn parse_curl_handoff(raw: &str, mode: HandoffMode) -> Result<StoredSession, HandoffError> {
    let tokens = shell_split(raw);
    let mut cookie_parts: Vec<String> = Vec::new();
    let mut user_agent: Option<String> = None;
    let mut found_url: Option<String> = None;

    let mut i = 1usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        match tok.as_str() {
            "-H" | "--header" => {
                if let Some(val) = tokens.get(i + 1) {
                    if let Some((k, v)) = val.split_once(':') {
                        let key = k.trim();
                        if key.eq_ignore_ascii_case("cookie") {
                            cookie_parts.push(v.trim().to_owned());
                        } else if key.eq_ignore_ascii_case("user-agent") {
                            user_agent = Some(v.trim().to_owned());
                        }
                    }
                    i += 2;
                    continue;
                }
            }
            "-b" | "--cookie" => {
                if let Some(val) = tokens.get(i + 1) {
                    cookie_parts.push(val.trim().to_owned());
                    i += 2;
                    continue;
                }
            }
            "-A" | "--user-agent" => {
                if let Some(val) = tokens.get(i + 1) {
                    user_agent = Some(val.trim().to_owned());
                    i += 2;
                    continue;
                }
            }
            "--url" => {
                if let Some(val) = tokens.get(i + 1) {
                    found_url = Some(val.clone());
                    i += 2;
                    continue;
                }
            }
            other
                if (other.starts_with("http://") || other.starts_with("https://"))
                    && found_url.is_none() =>
            {
                found_url = Some(other.to_owned());
            }
            _ => {}
        }
        i += 1;
    }

    if let Some(url_str) = found_url {
        let host = extract_url_host(&url_str).ok_or(HandoffError::NonAo3Host)?;
        if !is_ao3_domain(host) {
            return Err(HandoffError::NonAo3Host);
        }
    }

    let mut cookies = Vec::new();
    for part in cookie_parts {
        cookies.extend(parse_cookie_header_line(&part));
    }
    session_from_cookies(cookies, user_agent, None, "curl", mode)
}

#[derive(Deserialize)]
struct JsonCookieEntry {
    name: String,
    value: String,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default, alias = "expirationDate")]
    expires: Option<f64>,
}

#[derive(Deserialize)]
struct JsonSessionEnvelope {
    cookies: Vec<JsonCookieEntry>,
    #[serde(default)]
    user_agent: Option<String>,
    #[serde(default)]
    csrf_token: Option<String>,
}

fn try_parse_json_handoff(
    raw: &str,
    mode: HandoffMode,
) -> Result<Option<StoredSession>, HandoffError> {
    if let Ok(env) = serde_json::from_str::<JsonSessionEnvelope>(raw) {
        let cookies = env
            .cookies
            .into_iter()
            .map(|c| StoredCookie {
                name: c.name,
                value: c.value,
                domain: c.domain,
                expires: c.expires.map(|v| v as i64),
            })
            .collect();
        return session_from_cookies(cookies, env.user_agent, env.csrf_token, "json", mode)
            .map(Some);
    }
    if let Ok(list) = serde_json::from_str::<Vec<JsonCookieEntry>>(raw) {
        let cookies = list
            .into_iter()
            .map(|c| StoredCookie {
                name: c.name,
                value: c.value,
                domain: c.domain,
                expires: c.expires.map(|v| v as i64),
            })
            .collect();
        return session_from_cookies(cookies, None, None, "json", mode).map(Some);
    }
    Ok(None)
}

fn parse_text_cookies(raw: &str, mode: HandoffMode) -> Result<StoredSession, HandoffError> {
    let mut cookies = Vec::new();
    let mut is_netscape = false;
    for raw_line in raw.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#HttpOnly_") {
            line = rest;
        } else if line.starts_with('#') {
            continue;
        }
        if line.contains('\t') {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 7 {
                is_netscape = true;
                let domain = parts[0].trim();
                let expires = parts[4].trim().parse::<i64>().ok().filter(|&v| v > 0);
                let name = parts[5].trim();
                let value = parts[6..].join("\t");
                cookies.push(StoredCookie {
                    name: name.to_owned(),
                    value,
                    domain: (!domain.is_empty()).then(|| domain.to_owned()),
                    expires,
                });
                continue;
            }
        }
        let header_body = strip_cookie_prefix(line);
        cookies.extend(parse_cookie_header_line(header_body));
    }
    let source = if is_netscape { "netscape" } else { "header" };
    session_from_cookies(cookies, None, None, source, mode)
}

fn strip_cookie_prefix(line: &str) -> &str {
    if let Some((prefix, rest)) = line.split_once(':')
        && prefix.trim().eq_ignore_ascii_case("cookie")
    {
        return rest.trim();
    }
    line
}

fn parse_cookie_header_line(line: &str) -> Vec<StoredCookie> {
    let mut out = Vec::new();
    for segment in line.split(';') {
        let part = segment.trim();
        if let Some((name, value)) = part.split_once('=') {
            out.push(StoredCookie {
                name: name.trim().to_owned(),
                value: strip_quotes(value.trim()),
                domain: None,
                expires: None,
            });
        }
    }
    out
}

fn strip_quotes(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        raw[1..raw.len() - 1].to_owned()
    } else {
        raw.to_owned()
    }
}

/// Extract the host from an `http://` or `https://` URL string.
fn extract_url_host(raw: &str) -> Option<&str> {
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

/// Minimal POSIX/Windows-tolerant tokenizer for `Copy as cURL` snippets.
fn shell_split(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if in_double {
            if ch == '\\'
                && let Some(&next) = chars.peek()
                && matches!(next, '"' | '\\' | '$' | '`')
            {
                chars.next();
                current.push(next);
                continue;
            }
            if ch == '"' {
                in_double = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '\'' => in_single = true,
            '"' => in_double = true,
            '\\' => {
                if let Some(next) = chars.next()
                    && next != '\n'
                    && next != '\r'
                {
                    current.push(next);
                }
            }
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_copy_as_curl_preserving_ua_and_clearance() {
        let snippet = r#"curl 'https://archiveofourown.org/users/alice' \
            -H 'User-Agent: Mozilla/5.0 TestBrowser/1.0' \
            -H 'Cookie: _otwarchive_session=sess123; user_credentials=1; cf_clearance=cf456'"#;
        let session = parse_handoff_payload(snippet, HandoffMode::Handoff).expect("curl");
        assert_eq!(session.source.as_deref(), Some("curl"));
        assert_eq!(
            session.user_agent.as_deref(),
            Some("Mozilla/5.0 TestBrowser/1.0")
        );
        assert!(session.is_complete(1000));
        assert!(
            session
                .cookies
                .iter()
                .any(|c| c.name == COOKIE_CF_CLEARANCE)
        );
        let dbg = format!("{session:?}");
        assert!(!dbg.contains("sess123"));
        assert!(!dbg.contains("cf456"));
    }

    #[test]
    fn rejects_curl_for_non_ao3_host() {
        let snippet = "curl 'https://evil.example/steal' -H 'Cookie: _otwarchive_session=abc'";
        assert_eq!(
            parse_handoff_payload(snippet, HandoffMode::Handoff),
            Err(HandoffError::NonAo3Host)
        );
    }

    #[test]
    fn parses_netscape_and_strips_cf_in_cookie_file_mode() {
        let txt = "# Netscape HTTP Cookie File\n\
            #HttpOnly_.archiveofourown.org\tTRUE\t/\tTRUE\t0\t_otwarchive_session\tabc\n\
            .archiveofourown.org\tTRUE\t/\tTRUE\t0\tuser_credentials\t1\n\
            .archiveofourown.org\tTRUE\t/\tTRUE\t0\tcf_clearance\tvolatile\n\
            .other.example\tTRUE\t/\tTRUE\t0\tignored\t1\n";
        let session = parse_handoff_payload(txt, HandoffMode::CookieFile).expect("netscape");
        assert_eq!(session.source.as_deref(), Some("netscape"));
        assert!(session.is_complete(1000));
        assert!(
            !session
                .cookies
                .iter()
                .any(|c| c.name == COOKIE_CF_CLEARANCE)
        );
        assert!(!session.cookies.iter().any(|c| c.name == "ignored"));
    }

    #[test]
    fn parses_cookie_editor_json_array() {
        let json = r#"[
            {"name":"_otwarchive_session","value":"tok1","domain":".archiveofourown.org"},
            {"name":"user_credentials","value":"1","domain":".archiveofourown.org"}
        ]"#;
        let session = parse_handoff_payload(json, HandoffMode::Handoff).expect("json");
        assert_eq!(session.source.as_deref(), Some("json"));
        assert!(session.is_complete(1000));
    }
}
