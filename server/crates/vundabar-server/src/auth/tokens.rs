//! Cookie + CSRF token helpers shared by session auth and the Web Shell.

use axum::http::{HeaderMap, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// Name of the HTTP-only session cookie.
pub const SESSION_COOKIE: &str = "vundabar_session";
/// Name of the readable CSRF cookie (double-submit companion).
pub const CSRF_COOKIE: &str = "vundabar_csrf";
/// Header carrying the CSRF token on mutations.
pub const CSRF_HEADER: &str = "x-csrf-token";
/// Session lifetime (30 days) in seconds.
pub const SESSION_TTL_SECS: i64 = 30 * 24 * 3600;

/// Read one cookie value from a `Cookie` header (`name=value; ...`).
#[must_use]
pub fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let pair = pair.trim();
        if let Some((key, value)) = pair.split_once('=')
            && key.trim() == name
        {
            return Some(value.trim());
        }
    }
    None
}

/// Read the Bearer token from `Authorization` or the session cookie.
#[must_use]
pub fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let rest = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))?;
    let token = rest.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_owned())
    }
}

/// Build a session cookie header value.
#[must_use]
pub fn session_cookie(token: &str, secure: bool, max_age_secs: i64) -> String {
    let mut cookie =
        format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}");
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

/// Build the readable CSRF companion cookie value.
#[must_use]
pub fn csrf_cookie(csrf: &str, secure: bool, max_age_secs: i64) -> String {
    let mut cookie = format!("{CSRF_COOKIE}={csrf}; Path=/; SameSite=Lax; Max-Age={max_age_secs}");
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

/// Build cookie values that clear both auth cookies.
#[must_use]
pub fn clear_cookies(secure: bool) -> Vec<String> {
    vec![session_cookie("", secure, 0), csrf_cookie("", secure, 0)]
}

/// Generate a CSRF token (24 random bytes, URL-safe base64).
pub fn generate_csrf_token() -> crate::error::AppResult<String> {
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf)
        .map_err(|_| crate::error::AppError::internal("random source unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// Double-submit + header CSRF check.
///
/// Cookie-authenticated mutations must present the session's CSRF token in the
/// `X-CSRF-Token` header (which a cross-site form/script cannot read or set).
/// If the readable `vundabar_csrf` companion cookie is present it must match
/// too. A matching cookie alone is **never** sufficient: browsers attach
/// cookies to cross-site requests automatically, so accepting cookie-only
/// would defeat CSRF protection.
#[must_use]
pub fn csrf_matches(headers: &HeaderMap, expected: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let Some(header_token) = headers
        .get(CSRF_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    else {
        return false;
    };
    if header_token != expected {
        return false;
    }
    match cookie_value(headers, CSRF_COOKIE) {
        Some(cookie) => cookie == expected,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn cookie_parsing_and_bearer() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; vundabar_session=tok123; vundabar_csrf=csrf456"),
        );
        assert_eq!(cookie_value(&headers, SESSION_COOKIE), Some("tok123"));
        assert_eq!(cookie_value(&headers, CSRF_COOKIE), Some("csrf456"));
        assert_eq!(cookie_value(&headers, "missing"), None);
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer vnd_abc"),
        );
        assert_eq!(bearer_token(&headers).as_deref(), Some("vnd_abc"));
    }

    #[test]
    fn csrf_double_submit_rules() {
        // Header-only (no companion cookie) is accepted for API/script clients.
        let mut headers = HeaderMap::new();
        headers.insert(CSRF_HEADER, HeaderValue::from_static("abc"));
        assert!(csrf_matches(&headers, "abc"));
        assert!(!csrf_matches(&headers, "xyz"));

        // Cookie alone is NOT sufficient: browsers send cookies cross-site.
        let mut cookie_only = HeaderMap::new();
        cookie_only.insert(
            header::COOKIE,
            HeaderValue::from_static("vundabar_csrf=abc"),
        );
        assert!(!csrf_matches(&cookie_only, "abc"));

        // Matching header + matching cookie is accepted.
        let mut both_ok = HeaderMap::new();
        both_ok.insert(
            header::COOKIE,
            HeaderValue::from_static("vundabar_csrf=abc"),
        );
        both_ok.insert(CSRF_HEADER, HeaderValue::from_static("abc"));
        assert!(csrf_matches(&both_ok, "abc"));

        // Wrong header must not be rescued by a matching cookie.
        let mut both = HeaderMap::new();
        both.insert(
            header::COOKIE,
            HeaderValue::from_static("vundabar_csrf=abc"),
        );
        both.insert(CSRF_HEADER, HeaderValue::from_static("wrong"));
        assert!(!csrf_matches(&both, "abc"));

        // Matching header + mismatched companion cookie is rejected.
        let mut mismatch_cookie = HeaderMap::new();
        mismatch_cookie.insert(
            header::COOKIE,
            HeaderValue::from_static("vundabar_csrf=other"),
        );
        mismatch_cookie.insert(CSRF_HEADER, HeaderValue::from_static("abc"));
        assert!(!csrf_matches(&mismatch_cookie, "abc"));

        assert!(!csrf_matches(&HeaderMap::new(), "abc"));
        assert!(!csrf_matches(&headers, ""));
    }

    #[test]
    fn cookie_attributes() {
        let c = session_cookie("tok", true, 100);
        assert!(c.contains("HttpOnly"));
        assert!(c.contains("SameSite=Lax"));
        assert!(c.contains("Secure"));
        assert!(c.contains("Max-Age=100"));
        let csrf = csrf_cookie("c", false, 5);
        assert!(!csrf.contains("HttpOnly"));
        assert!(csrf.contains("SameSite=Lax"));
        assert_eq!(clear_cookies(false).len(), 2);
    }
}
