//! Shared pagination query params, limit clamping, and SQL `LIKE` escaping
//! helpers reused across Watch, Read, Search, and Admin list endpoints.

use serde::Deserialize;

pub use crate::http::extract::clamp_limit;

/// Query parameters for cursor-paginated user-list endpoints.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Escape SQL `LIKE` wildcards (`\`, `%`, `_`) for use with `ESCAPE '\'`.
#[must_use]
pub fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Build a `%value%` SQL `LIKE` pattern with wildcards escaped (`ESCAPE '\'`).
#[must_use]
pub fn like_pattern(value: &str) -> String {
    format!("%{}%", escape_like(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_wildcards_and_wraps_pattern() {
        assert_eq!(escape_like(r"50%_a\b"), r"50\%\_a\\b");
        assert_eq!(like_pattern("50%_a"), r"%50\%\_a%");
    }

    #[test]
    fn clamp_limit_enforces_bounds() {
        assert_eq!(clamp_limit(None, 24, 100), 24);
        assert_eq!(clamp_limit(Some(0), 24, 100), 1);
        assert_eq!(clamp_limit(Some(500), 24, 100), 100);
    }
}
