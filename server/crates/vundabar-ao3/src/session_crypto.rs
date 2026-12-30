//! AES-256-GCM encryption for AO3 session cookies and provider API keys.
//!
//! Key material is a random 32-byte key stored in `<data_dir>/ao3.key` with
//! mode `0600`. The file is created atomically (write a `0600` temp file,
//! `fsync`, then `hard_link` it into place; a concurrent creator simply reads
//! the winning file) so two processes never disagree about the key and a
//! crash never leaves a half-written key visible at the final path.
//!
//! Plaintext never appears in `Debug`/`Display`: [`SecretString`] redacts as
//! `[redacted]` and zeroizes its buffer on drop. Decrypted values are returned
//! as [`SecretString`]; the server wraps them once more and never logs them.
//!
//! Ciphertext format: `AES-256-GCM(plaintext) || tag(16 bytes)`; the 12-byte
//! random nonce is stored separately (`ao3_sessions.nonce` /
//! `translation_prefs.api_key_nonce`). Any tamper (ciphertext, tag or nonce)
//! fails authentication and maps to [`SecretError::Decrypt`].

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use openssl::symm::{Cipher, Crypter, Mode};
use zeroize::Zeroize;

/// File name of the encryption key inside `data_dir`.
pub const KEY_FILE_NAME: &str = "ao3.key";
/// AES-256 key length in bytes.
pub const KEY_LEN: usize = 32;
/// GCM nonce length in bytes.
pub const NONCE_LEN: usize = 12;
/// GCM authentication tag length in bytes.
pub const TAG_LEN: usize = 16;

/// Secret wrapper whose `Debug`/`Display` emit `[redacted]` and whose buffer
/// is zeroized on drop. Never derives `Debug` and never exposes content via
/// formatting. Re-exported by `vundabar_server::auth::secret::SecretString`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    /// Wrap a secret value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Borrow the plaintext. Callers must never log the returned value.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Consume the wrapper and return the plaintext.
    #[must_use]
    pub fn into_inner(mut self) -> String {
        std::mem::take(&mut self.0)
    }

    /// Length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the secret is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

impl std::fmt::Display for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// Symmetric key material. Zeroized on drop and never formatted.
pub struct SessionKey([u8; KEY_LEN]);

impl SessionKey {
    /// Wrap raw key bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Borrow the raw key bytes (used by [`encrypt_text`]/[`decrypt_text`]).
    #[must_use]
    pub fn expose(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// Key file path for a data directory.
    #[must_use]
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(KEY_FILE_NAME)
    }

    /// Load `<data_dir>/ao3.key`, creating it atomically with mode `0600` when
    /// absent. Existing key files with group/other permission bits are
    /// tightened back to `0600` best-effort.
    pub fn load_or_create(data_dir: &Path) -> Result<Self, SecretError> {
        fs::create_dir_all(data_dir).map_err(|err| SecretError::Io(err.to_string()))?;
        let path = data_dir.join(KEY_FILE_NAME);
        match fs::read(&path) {
            Ok(bytes) => return Self::from_key_bytes(&bytes, Some(&path)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(SecretError::Io(err.to_string())),
        }

        let mut key = [0u8; KEY_LEN];
        if getrandom::fill(&mut key).is_err() {
            key.zeroize();
            return Err(SecretError::Random);
        }
        let mut nonce = [0u8; 8];
        if getrandom::fill(&mut nonce).is_err() {
            key.zeroize();
            return Err(SecretError::Random);
        }
        let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let tmp_path = data_dir.join(format!(
            ".{KEY_FILE_NAME}.tmp-{}-{suffix}",
            std::process::id()
        ));

        let write_result = write_key_file(&tmp_path, &key);
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            key.zeroize();
            return Err(SecretError::Io(err.to_string()));
        }

        match fs::hard_link(&tmp_path, &path) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_path);
                Ok(Self(key))
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                // Another process won the race; drop our temp key and load theirs.
                let _ = fs::remove_file(&tmp_path);
                key.zeroize();
                let bytes = fs::read(&path).map_err(|err| SecretError::Io(err.to_string()))?;
                Self::from_key_bytes(&bytes, Some(&path))
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                key.zeroize();
                Err(SecretError::Io(err.to_string()))
            }
        }
    }

    fn from_key_bytes(bytes: &[u8], path: Option<&Path>) -> Result<Self, SecretError> {
        let Ok(mut key) = <[u8; KEY_LEN]>::try_from(bytes) else {
            return Err(SecretError::InvalidKey);
        };
        if let Some(path) = path {
            // Best-effort permission tightening for pre-existing keys.
            if let Ok(metadata) = fs::metadata(path)
                && metadata.permissions().mode() & 0o077 != 0
            {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            }
        }
        let copy = key;
        key.zeroize();
        Ok(Self(copy))
    }
}

impl Drop for SessionKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionKey([redacted])")
    }
}

fn write_key_file(tmp_path: &Path, key: &[u8; KEY_LEN]) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmp_path)?;
    file.write_all(key)?;
    file.sync_all()?;
    Ok(())
}

/// AES-256-GCM ciphertext + nonce pair as persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedSecret {
    /// Ciphertext with the 16-byte GCM tag appended.
    pub ciphertext: Vec<u8>,
    /// 12-byte random nonce.
    pub nonce: Vec<u8>,
}

/// Errors from key handling or symmetric crypto. Messages never include key or
/// plaintext material.
#[derive(Debug, Clone, thiserror::Error)]
pub enum SecretError {
    #[error("key material I/O failed: {0}")]
    Io(String),
    #[error("key material is invalid (expected 32 bytes)")]
    InvalidKey,
    #[error("randomness source unavailable")]
    Random,
    #[error("encryption failed")]
    Encrypt,
    #[error("decryption failed")]
    Decrypt,
}

/// Encrypt UTF-8 plaintext with AES-256-GCM using a fresh random nonce.
pub fn encrypt_text(key: &SessionKey, plaintext: &str) -> Result<EncryptedSecret, SecretError> {
    encrypt_text_aad(key, plaintext, b"")
}

/// Encrypt UTF-8 plaintext with AES-256-GCM and optional Associated Authenticated
/// Data (AAD), binding the ciphertext to a specific purpose and account id.
pub fn encrypt_text_aad(
    key: &SessionKey,
    plaintext: &str,
    aad: &[u8],
) -> Result<EncryptedSecret, SecretError> {
    let mut nonce = [0u8; NONCE_LEN];
    if getrandom::fill(&mut nonce).is_err() {
        return Err(SecretError::Random);
    }
    let mut crypter = Crypter::new(Cipher::aes_256_gcm(), Mode::Encrypt, &key.0, Some(&nonce))
        .map_err(|_| SecretError::Encrypt)?;
    crypter.pad(false);
    if !aad.is_empty() && crypter.aad_update(aad).is_err() {
        return Err(SecretError::Encrypt);
    }
    let mut out = vec![0u8; plaintext.len() + TAG_LEN + 16];
    let mut count = crypter
        .update(plaintext.as_bytes(), &mut out)
        .map_err(|_| {
            out.zeroize();
            SecretError::Encrypt
        })?;
    let finalized = crypter.finalize(&mut out[count..]);
    if finalized.is_err() {
        out.zeroize();
        return Err(SecretError::Encrypt);
    }
    count += finalized.unwrap_or(0);
    let mut tag = [0u8; TAG_LEN];
    if crypter.get_tag(&mut tag).is_err() {
        out.zeroize();
        tag.zeroize();
        return Err(SecretError::Encrypt);
    }
    out.truncate(count);
    out.extend_from_slice(&tag);
    tag.zeroize();
    Ok(EncryptedSecret {
        ciphertext: out,
        nonce: nonce.to_vec(),
    })
}

/// Decrypt ciphertext produced by [`encrypt_text`]; any tamper fails closed.
pub fn decrypt_text(
    key: &SessionKey,
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<SecretString, SecretError> {
    decrypt_text_aad(key, ciphertext, nonce, b"")
}

/// Decrypt ciphertext produced by [`encrypt_text_aad`] with matching AAD.
pub fn decrypt_text_aad(
    key: &SessionKey,
    ciphertext: &[u8],
    nonce: &[u8],
    aad: &[u8],
) -> Result<SecretString, SecretError> {
    if nonce.len() != NONCE_LEN || ciphertext.len() < TAG_LEN {
        return Err(SecretError::Decrypt);
    }
    let (body, tag) = ciphertext.split_at(ciphertext.len() - TAG_LEN);
    let mut crypter = Crypter::new(Cipher::aes_256_gcm(), Mode::Decrypt, &key.0, Some(nonce))
        .map_err(|_| SecretError::Decrypt)?;
    crypter.pad(false);
    if !aad.is_empty() && crypter.aad_update(aad).is_err() {
        return Err(SecretError::Decrypt);
    }
    if crypter.set_tag(tag).is_err() {
        return Err(SecretError::Decrypt);
    }
    let mut out = vec![0u8; body.len() + 16];
    let mut count = match crypter.update(body, &mut out) {
        Ok(count) => count,
        Err(_) => {
            out.zeroize();
            return Err(SecretError::Decrypt);
        }
    };
    match crypter.finalize(&mut out[count..]) {
        Ok(extra) => count += extra,
        Err(_) => {
            out.zeroize();
            return Err(SecretError::Decrypt);
        }
    }
    out.truncate(count);
    match String::from_utf8(out) {
        Ok(text) => Ok(SecretString::new(text)),
        Err(err) => {
            let mut bytes = err.into_bytes();
            bytes.zeroize();
            Err(SecretError::Decrypt)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_encrypts_and_decrypts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key = SessionKey::load_or_create(dir.path()).expect("key");
        let plaintext =
            r#"{"cookies":[{"name":"_otwarchive_session","value":"secret-cookie-value"}]}"#;
        let enc = encrypt_text(&key, plaintext).expect("encrypt");
        assert!(!enc.ciphertext.is_empty());
        assert_eq!(enc.nonce.len(), NONCE_LEN);
        assert_ne!(enc.ciphertext, plaintext.as_bytes());
        // Ciphertext must not contain the plaintext substring.
        assert!(
            !enc.ciphertext
                .windows(b"secret-cookie-value".len())
                .any(|w| w == b"secret-cookie-value")
        );
        let decrypted = decrypt_text(&key, &enc.ciphertext, &enc.nonce).expect("decrypt");
        assert_eq!(decrypted.expose(), plaintext);
        assert_eq!(format!("{decrypted:?}"), "[redacted]");
        assert_eq!(format!("{decrypted}"), "[redacted]");
    }

    #[test]
    fn fresh_nonce_per_encryption() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key = SessionKey::load_or_create(dir.path()).expect("key");
        let a = encrypt_text(&key, "same plaintext").expect("encrypt a");
        let b = encrypt_text(&key, "same plaintext").expect("encrypt b");
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.ciphertext, b.ciphertext);
    }

    #[test]
    fn tampered_ciphertext_tag_or_nonce_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key = SessionKey::load_or_create(dir.path()).expect("key");
        let enc = encrypt_text(&key, "top secret cookie").expect("encrypt");

        let mut bad_cipher = enc.ciphertext.clone();
        bad_cipher[0] ^= 0x01;
        assert!(matches!(
            decrypt_text(&key, &bad_cipher, &enc.nonce),
            Err(SecretError::Decrypt)
        ));

        let mut bad_tag = enc.ciphertext.clone();
        let last = bad_tag.len() - 1;
        bad_tag[last] ^= 0x80;
        assert!(matches!(
            decrypt_text(&key, &bad_tag, &enc.nonce),
            Err(SecretError::Decrypt)
        ));

        let mut bad_nonce = enc.nonce.clone();
        bad_nonce[0] ^= 0x01;
        assert!(matches!(
            decrypt_text(&key, &enc.ciphertext, &bad_nonce),
            Err(SecretError::Decrypt)
        ));

        // Truncated payloads fail closed.
        assert!(matches!(
            decrypt_text(&key, &enc.ciphertext[..4], &enc.nonce),
            Err(SecretError::Decrypt)
        ));
    }

    #[test]
    fn wrong_key_fails() {
        let dir_a = tempfile::tempdir().expect("tempdir a");
        let dir_b = tempfile::tempdir().expect("tempdir b");
        let key_a = SessionKey::load_or_create(dir_a.path()).expect("key a");
        let key_b = SessionKey::load_or_create(dir_b.path()).expect("key b");
        let enc = encrypt_text(&key_a, "hello").expect("encrypt");
        assert!(matches!(
            decrypt_text(&key_b, &enc.ciphertext, &enc.nonce),
            Err(SecretError::Decrypt)
        ));
    }

    #[test]
    fn key_file_is_created_atomically_with_0600_and_reused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = SessionKey::path(dir.path());
        assert!(!path.exists());
        let key = SessionKey::load_or_create(dir.path()).expect("create key");
        assert!(path.exists());
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "key file must be 0600, got {mode:o}");
        // No temp files left behind.
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "temp key files leaked: {leftovers:?}");

        // A second load returns the same key material.
        let again = SessionKey::load_or_create(dir.path()).expect("reload key");
        assert_eq!(key.expose(), again.expose());
        assert_eq!(fs::read(&path).expect("read key").len(), KEY_LEN);
    }

    #[test]
    fn invalid_key_file_is_rejected_without_overwriting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = SessionKey::path(dir.path());
        fs::write(&path, b"too-short").expect("write bad key");
        assert!(matches!(
            SessionKey::load_or_create(dir.path()),
            Err(SecretError::InvalidKey)
        ));
        assert_eq!(fs::read(&path).expect("read key"), b"too-short");
    }

    #[test]
    fn key_debug_is_redacted() {
        let key = SessionKey::from_bytes([7u8; KEY_LEN]);
        let debug = format!("{key:?}");
        assert_eq!(debug, "SessionKey([redacted])");
        assert!(!debug.contains("07"));
    }
}
