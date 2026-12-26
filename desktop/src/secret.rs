//! Redacted secret wrapper (`AGENTS.md` §1.4).
//!
//! `SecretString` intentionally does not derive `Debug` and formats as
//! `[redacted]` in both `Debug` and `Display` so API keys, passwords, and
//! session cookies never appear in logs or diagnostics.

use std::fmt;

/// Wrapper for sensitive credential strings that never leaks on formatting.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    /// Wrap a raw secret value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Borrow the underlying secret only at the transport boundary.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// True when the secret is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

#[cfg(test)]
mod tests {
    use super::SecretString;

    #[test]
    fn secret_string_redacts_debug_and_display() {
        let secret = SecretString::new("vnd_live_top_secret_token");
        assert_eq!(format!("{secret}"), "[redacted]");
        assert_eq!(format!("{secret:?}"), "[redacted]");
        assert_eq!(secret.expose(), "vnd_live_top_secret_token");
    }
}
