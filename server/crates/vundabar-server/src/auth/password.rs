//! Argon2id password hashing and credential input validation.
//!
//! Hashing is CPU-bound (~20–60 ms): async request handlers must call these
//! through `tokio::task::spawn_blocking` (see `auth/handlers.rs`).

use argon2::password_hash::PasswordHash;
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::error::{AppError, AppResult};

/// Minimum password length.
pub const MIN_PASSWORD_LEN: usize = 8;
/// Maximum password length accepted for hashing.
pub const MAX_PASSWORD_LEN: usize = 256;

/// Validate a username (1..=32 chars, ASCII alphanumeric plus `_ - .`).
pub fn validate_username(username: &str) -> AppResult<String> {
    let trimmed = username.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(AppError::validation(
            "username must be 1–32 characters long",
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(AppError::validation(
            "username may only contain letters, digits, '.', '_' and '-'",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate a new password (length + non-blank).
pub fn validate_password(password: &str) -> AppResult<()> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return Err(AppError::validation(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    if len > MAX_PASSWORD_LEN {
        return Err(AppError::validation(format!(
            "password must be at most {MAX_PASSWORD_LEN} characters"
        )));
    }
    if password.trim().is_empty() {
        return Err(AppError::validation("password must not be blank"));
    }
    Ok(())
}

/// Hash a password with Argon2id (default parameters) and a random salt.
pub fn hash_password(password: &str) -> AppResult<String> {
    validate_password(password)?;
    let mut salt_bytes = [0u8; 16];
    getrandom::fill(&mut salt_bytes)
        .map_err(|_| AppError::internal("random source unavailable"))?;
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|_| AppError::internal("salt encoding failed"))?;
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| AppError::internal("password hashing failed"))?;
    Ok(hash.to_string())
}

/// Verify a password against a stored Argon2id PHC string. Never panics and
/// never logs the password or hash.
#[must_use]
pub fn verify_password(password: &str, stored_hash: &str) -> bool {
    let parsed = match PasswordHash::new(stored_hash) {
        Ok(parsed) => parsed,
        Err(_) => return false,
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Generate a random URL-safe token of `n` bytes entropy (base64, no padding).
pub fn random_token(n: usize) -> AppResult<String> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|_| AppError::internal("random source unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// Hex-encoded SHA-256 of an arbitrary string (session/key token hashing).
#[must_use]
pub fn sha256_hex(input: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_verify_round_trip() {
        let hash = hash_password("correct horse battery");
        assert!(hash.is_ok(), "hash failed: {:?}", hash.err());
        if let Ok(hash) = hash {
            assert!(hash.starts_with("$argon2id$"));
            assert!(verify_password("correct horse battery", &hash));
            assert!(!verify_password("wrong password", &hash));
            assert!(!verify_password(
                "correct horse battery",
                "not-a-phc-string"
            ));
            // Hash string must not contain the plaintext.
            assert!(!hash.contains("correct horse"));
        }
    }

    #[test]
    fn password_policy_rejects_short_or_blank() {
        assert!(validate_password("short").is_err());
        assert!(validate_password("        ").is_err());
        assert!(validate_password("longenough").is_ok());
        assert!(hash_password("short").is_err());
    }

    #[test]
    fn username_policy() {
        assert_eq!(
            validate_username("  admin  ").ok().as_deref(),
            Some("admin")
        );
        assert!(validate_username("bad name").is_err());
        assert!(validate_username("").is_err());
        assert!(validate_username(&"a".repeat(33)).is_err());
        assert!(validate_username("user.name-1_x").is_ok());
    }

    #[test]
    fn tokens_are_unique_and_url_safe() {
        let a = random_token(32);
        let b = random_token(32);
        assert!(a.is_ok() && b.is_ok());
        if let (Ok(a), Ok(b)) = (a, b) {
            assert_ne!(a, b);
            assert!(
                a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            );
            assert_eq!(sha256_hex(&a).len(), 64);
        }
    }
}
