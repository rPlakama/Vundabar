//! Short-lived HMAC-SHA256 Direct Play tickets with a bounded media metadata
//! cache so HTTP byte-range streaming can bypass per-chunk SQLite auth/ACL
//! queries while remaining fail-closed on revocation or ACL changes.
//!
//! Token format:
//! `<base64url(payload)>.<base64url(hmac_sha256(key, base64url(payload)))>`
//!
//! Binary payload (49 bytes, little-endian):
//! - byte 0: `v = 1`
//! - bytes 1..9: `media_file_id` (`i64`)
//! - bytes 9..17: `account_id` (`i64`)
//! - bytes 17..25: `credential_id` (`i64`)
//! - bytes 25..33: `library_id` (`i64`)
//! - bytes 33..41: `exp_ms` (`i64`)
//! - bytes 41..49: `acl_epoch` (`u64`)

use std::collections::{HashMap, VecDeque};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::sign::Signer;
use parking_lot::Mutex;
use zeroize::Zeroizing;

use crate::db::{Db, now_ms};

const TICKET_VERSION: u8 = 1;
const TICKET_TTL_MS: i64 = 300_000;
const PAYLOAD_LEN: usize = 49;
const MAC_LEN: usize = 32;
const MAX_CACHE_ENTRIES: usize = 4096;
const MAX_CACHE_BYTES: usize = 4 * 1024 * 1024;

/// Cached file metadata needed to open and serve a direct-play stream without
/// hitting SQLite.
#[derive(Debug, Clone)]
pub struct CachedMediaMeta {
    pub media_file_id: i64,
    pub item_id: i64,
    pub library_id: i64,
    pub fs_path: String,
    pub container: String,
    pub fs_size: i64,
}

/// Verified ticket identity plus optional cached file metadata.
#[derive(Debug, Clone)]
pub struct VerifiedTicket {
    pub media_file_id: i64,
    pub account_id: i64,
    pub library_id: i64,
    pub meta: Option<CachedMediaMeta>,
}

struct CacheEntry {
    meta: CachedMediaMeta,
    bytes: usize,
    seq: u64,
}

struct MediaMetaCache {
    entries: HashMap<i64, CacheEntry>,
    order: VecDeque<(i64, u64)>,
    total_bytes: usize,
    next_seq: u64,
    max_entries: usize,
    max_bytes: usize,
}

impl MediaMetaCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            next_seq: 1,
            max_entries,
            max_bytes,
        }
    }

    fn estimate_bytes(meta: &CachedMediaMeta) -> usize {
        std::mem::size_of::<CachedMediaMeta>()
            .saturating_add(meta.fs_path.len())
            .saturating_add(meta.container.len())
            .saturating_add(64)
    }

    fn next_sequence(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        seq
    }

    fn maybe_compact_order(&mut self) {
        let threshold = self.entries.len().saturating_mul(2).saturating_add(64);
        if self.order.len() > threshold {
            self.order
                .retain(|(id, seq)| self.entries.get(id).is_some_and(|e| e.seq == *seq));
        }
    }

    fn remove(&mut self, media_file_id: i64) {
        if let Some(removed) = self.entries.remove(&media_file_id) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
    }

    fn evict(&mut self) {
        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            let Some((id, seq)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&id).is_some_and(|e| e.seq == seq) {
                self.remove(id);
            }
        }
    }

    fn put(&mut self, meta: CachedMediaMeta) {
        let id = meta.media_file_id;
        let bytes = Self::estimate_bytes(&meta);
        self.remove(id);
        if self.max_entries == 0 || bytes > self.max_bytes {
            return;
        }
        let seq = self.next_sequence();
        self.entries.insert(id, CacheEntry { meta, bytes, seq });
        self.order.push_back((id, seq));
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.evict();
        self.maybe_compact_order();
    }

    fn get(&mut self, media_file_id: i64) -> Option<CachedMediaMeta> {
        let seq = self.next_sequence();
        let meta = {
            let entry = self.entries.get_mut(&media_file_id)?;
            entry.seq = seq;
            entry.meta.clone()
        };
        self.order.push_back((media_file_id, seq));
        self.maybe_compact_order();
        Some(meta)
    }
}

/// Process-local HMAC-SHA256 Direct Play ticket issuer/verifier and bounded
/// media metadata cache.
pub struct DirectPlayTickets {
    key: Option<Zeroizing<[u8; 32]>>,
    cache: Mutex<MediaMetaCache>,
}

impl std::fmt::Debug for DirectPlayTickets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectPlayTickets")
            .field("key", &"[redacted]")
            .field("key_ready", &self.key.is_some())
            .field("cached_entries", &self.cache.lock().entries.len())
            .finish()
    }
}

impl Default for DirectPlayTickets {
    fn default() -> Self {
        Self::new()
    }
}

impl DirectPlayTickets {
    /// Construct a ticket store with a fresh CSPRNG HMAC key.
    ///
    /// If the OS random source fails, ticketing is disabled (fail-closed:
    /// `issue` and `verify` both return `None`) without panicking.
    #[must_use]
    pub fn new() -> Self {
        let mut raw = [0u8; 32];
        let key = if getrandom::fill(&mut raw).is_ok() {
            Some(Zeroizing::new(raw))
        } else {
            tracing::error!("getrandom failed; direct-play tickets disabled (fail-closed)");
            None
        };
        Self {
            key,
            cache: Mutex::new(MediaMetaCache::new(MAX_CACHE_ENTRIES, MAX_CACHE_BYTES)),
        }
    }

    /// Issue a short-lived ticket bound to `(media_file_id, account_id,
    /// credential_id, library_id, acl_epoch)` and populate the metadata cache.
    #[must_use]
    pub fn issue(
        &self,
        db: &Db,
        account_id: i64,
        credential_id: i64,
        meta: CachedMediaMeta,
    ) -> Option<String> {
        let exp_ms = now_ms().saturating_add(TICKET_TTL_MS);
        self.issue_with_exp(db.acl_epoch(), account_id, credential_id, meta, exp_ms)
    }

    fn issue_with_exp(
        &self,
        acl_epoch: u64,
        account_id: i64,
        credential_id: i64,
        meta: CachedMediaMeta,
        exp_ms: i64,
    ) -> Option<String> {
        let key = self.key.as_deref()?;
        let media_file_id = meta.media_file_id;
        let library_id = meta.library_id;
        let payload = encode_payload(
            media_file_id,
            account_id,
            credential_id,
            library_id,
            exp_ms,
            acl_epoch,
        );
        let payload_b64 = URL_SAFE_NO_PAD.encode(payload);
        let mac = hmac_sha256(key, payload_b64.as_bytes())?;
        let mac_b64 = URL_SAFE_NO_PAD.encode(mac);
        self.put_meta(meta);
        let mut token = String::with_capacity(payload_b64.len() + 1 + mac_b64.len());
        token.push_str(&payload_b64);
        token.push('.');
        token.push_str(&mac_b64);
        Some(token)
    }

    /// Verify a ticket in constant time against the current `acl_epoch`,
    /// expiry timestamp, and expected `media_file_id`.
    #[must_use]
    pub fn verify(
        &self,
        db: &Db,
        token: &str,
        expected_media_file_id: i64,
    ) -> Option<VerifiedTicket> {
        self.verify_at(db.acl_epoch(), now_ms(), token, expected_media_file_id)
    }

    fn verify_at(
        &self,
        current_acl_epoch: u64,
        now: i64,
        token: &str,
        expected_media_file_id: i64,
    ) -> Option<VerifiedTicket> {
        let key = self.key.as_deref()?;
        let (payload_b64, mac_b64) = token.split_once('.')?;
        if mac_b64.contains('.') {
            return None;
        }
        let mut provided_mac = [0u8; MAC_LEN];
        let mac_len = URL_SAFE_NO_PAD
            .decode_slice(mac_b64, &mut provided_mac)
            .ok()?;
        if mac_len != MAC_LEN {
            return None;
        }
        let expected_mac = hmac_sha256(key, payload_b64.as_bytes())?;
        if !openssl::memcmp::eq(&expected_mac, &provided_mac) {
            return None;
        }
        let mut payload = [0u8; PAYLOAD_LEN];
        let payload_len = URL_SAFE_NO_PAD
            .decode_slice(payload_b64, &mut payload)
            .ok()?;
        if payload_len != PAYLOAD_LEN {
            return None;
        }
        let decoded = decode_payload(&payload)?;
        if decoded.media_file_id != expected_media_file_id
            || decoded.exp_ms <= now
            || decoded.acl_epoch != current_acl_epoch
        {
            return None;
        }
        let meta = self.get_meta(decoded.media_file_id);
        Some(VerifiedTicket {
            media_file_id: decoded.media_file_id,
            account_id: decoded.account_id,
            library_id: decoded.library_id,
            meta,
        })
    }

    /// Insert or refresh cached metadata for a media file.
    pub fn put_meta(&self, meta: CachedMediaMeta) {
        self.cache.lock().put(meta);
    }

    /// Fetch cached metadata for a media file.
    #[must_use]
    pub fn get_meta(&self, media_file_id: i64) -> Option<CachedMediaMeta> {
        self.cache.lock().get(media_file_id)
    }

    /// Remove cached metadata for a media file.
    pub fn invalidate_media(&self, media_file_id: i64) {
        self.cache.lock().remove(media_file_id);
    }
}

struct DecodedPayload {
    media_file_id: i64,
    account_id: i64,
    _credential_id: i64,
    library_id: i64,
    exp_ms: i64,
    acl_epoch: u64,
}

fn encode_payload(
    media_file_id: i64,
    account_id: i64,
    credential_id: i64,
    library_id: i64,
    exp_ms: i64,
    acl_epoch: u64,
) -> [u8; PAYLOAD_LEN] {
    let mut buf = [0u8; PAYLOAD_LEN];
    buf[0] = TICKET_VERSION;
    buf[1..9].copy_from_slice(&media_file_id.to_le_bytes());
    buf[9..17].copy_from_slice(&account_id.to_le_bytes());
    buf[17..25].copy_from_slice(&credential_id.to_le_bytes());
    buf[25..33].copy_from_slice(&library_id.to_le_bytes());
    buf[33..41].copy_from_slice(&exp_ms.to_le_bytes());
    buf[41..49].copy_from_slice(&acl_epoch.to_le_bytes());
    buf
}

fn decode_payload(buf: &[u8; PAYLOAD_LEN]) -> Option<DecodedPayload> {
    if buf[0] != TICKET_VERSION {
        return None;
    }
    let read_i64 = |offset: usize| -> Option<i64> {
        let bytes: [u8; 8] = buf.get(offset..offset + 8)?.try_into().ok()?;
        Some(i64::from_le_bytes(bytes))
    };
    let read_u64 = |offset: usize| -> Option<u64> {
        let bytes: [u8; 8] = buf.get(offset..offset + 8)?.try_into().ok()?;
        Some(u64::from_le_bytes(bytes))
    };
    Some(DecodedPayload {
        media_file_id: read_i64(1)?,
        account_id: read_i64(9)?,
        _credential_id: read_i64(17)?,
        library_id: read_i64(25)?,
        exp_ms: read_i64(33)?,
        acl_epoch: read_u64(41)?,
    })
}

fn hmac_sha256(key: &[u8; 32], message: &[u8]) -> Option<[u8; MAC_LEN]> {
    let pkey = PKey::hmac(key).ok()?;
    let mut signer = Signer::new(MessageDigest::sha256(), &pkey).ok()?;
    signer.update(message).ok()?;
    let mut mac = [0u8; MAC_LEN];
    let written = signer.sign(&mut mac).ok()?;
    if written != MAC_LEN {
        return None;
    }
    Some(mac)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(id: i64, path_len: usize) -> CachedMediaMeta {
        CachedMediaMeta {
            media_file_id: id,
            item_id: id + 100,
            library_id: 7,
            fs_path: "/m/".to_owned() + &"x".repeat(path_len),
            container: "mkv".to_owned(),
            fs_size: 1024,
        }
    }

    #[test]
    fn issue_verify_and_redacted_debug() {
        let store = DirectPlayTickets::new();
        let debug = format!("{store:?}");
        assert!(debug.contains("[redacted]"));

        let now = now_ms();
        let token = store.issue_with_exp(1, 42, 99, sample_meta(5, 8), now + TICKET_TTL_MS);
        assert!(token.is_some());
        let Some(token) = token else { return };

        let verified = store.verify_at(1, now, &token, 5);
        assert!(verified.is_some());
        let Some(verified) = verified else { return };
        assert_eq!(verified.media_file_id, 5);
        assert_eq!(verified.account_id, 42);
        assert_eq!(verified.library_id, 7);
        assert_eq!(
            verified.meta.as_ref().map(|m| m.container.as_str()),
            Some("mkv")
        );

        // Wrong media_file_id rejected.
        assert!(store.verify_at(1, now, &token, 6).is_none());
        // Expired ticket rejected.
        assert!(store.verify_at(1, now + TICKET_TTL_MS, &token, 5).is_none());
        // Bumped acl_epoch immediately invalidates ticket.
        assert!(store.verify_at(2, now, &token, 5).is_none());
        // Cache invalidation keeps ticket valid with meta=None.
        store.invalidate_media(5);
        let after = store.verify_at(1, now, &token, 5);
        assert!(after.as_ref().is_some_and(|v| v.meta.is_none()));
    }

    #[test]
    fn tampered_and_malformed_tickets_fail_closed() {
        let store = DirectPlayTickets::new();
        let now = now_ms();
        let Some(token) = store.issue_with_exp(3, 10, 20, sample_meta(11, 4), now + 60_000) else {
            return;
        };
        let Some((payload, sig)) = token.split_once('.') else {
            return;
        };
        // Flip one character in signature.
        let mut bad_sig = sig.to_owned();
        let replacement = if bad_sig.ends_with('A') { 'B' } else { 'A' };
        let _ = bad_sig.pop();
        bad_sig.push(replacement);
        assert!(
            store
                .verify_at(3, now, &format!("{payload}.{bad_sig}"), 11)
                .is_none()
        );

        // Flip one character in payload.
        let mut bad_payload = payload.to_owned();
        let p_repl = if bad_payload.ends_with('A') { 'B' } else { 'A' };
        let _ = bad_payload.pop();
        bad_payload.push(p_repl);
        assert!(
            store
                .verify_at(3, now, &format!("{bad_payload}.{sig}"), 11)
                .is_none()
        );

        // Malformed extra dot / empty / garbage.
        assert!(
            store
                .verify_at(3, now, &format!("{token}.extra"), 11)
                .is_none()
        );
        assert!(store.verify_at(3, now, "", 11).is_none());
        assert!(store.verify_at(3, now, "not-a-ticket", 11).is_none());
    }

    #[test]
    fn disabled_key_store_fails_closed() {
        let store = DirectPlayTickets {
            key: None,
            cache: Mutex::new(MediaMetaCache::new(MAX_CACHE_ENTRIES, MAX_CACHE_BYTES)),
        };
        assert!(
            store
                .issue_with_exp(1, 1, 1, sample_meta(1, 4), now_ms() + 1000)
                .is_none()
        );
        assert!(store.verify_at(1, now_ms(), "aaa.bbb", 1).is_none());
    }

    #[test]
    fn cache_enforces_entry_and_byte_limits() {
        let mut by_count = MediaMetaCache::new(3, 1024 * 1024);
        for id in 1..=5 {
            by_count.put(sample_meta(id, 4));
        }
        assert!(by_count.entries.len() <= 3);
        assert!(by_count.get(1).is_none());
        assert!(by_count.get(2).is_none());
        assert!(by_count.get(5).is_some());

        // Touch id=3 so id=4 becomes oldest before inserting id=6.
        assert!(by_count.get(3).is_some());
        by_count.put(sample_meta(6, 4));
        assert!(by_count.get(4).is_none());
        assert!(by_count.get(3).is_some());
        assert!(by_count.get(6).is_some());

        let one_size = MediaMetaCache::estimate_bytes(&sample_meta(1, 200));
        let mut by_bytes = MediaMetaCache::new(100, one_size.saturating_mul(2));
        by_bytes.put(sample_meta(1, 200));
        by_bytes.put(sample_meta(2, 200));
        by_bytes.put(sample_meta(3, 200));
        assert!(by_bytes.total_bytes <= one_size.saturating_mul(2));
        assert!(by_bytes.get(1).is_none());
        assert!(by_bytes.get(3).is_some());

        // Single entry larger than max_bytes is not retained.
        by_bytes.put(sample_meta(99, 4096));
        assert!(by_bytes.get(99).is_none());
        assert!(by_bytes.total_bytes <= one_size.saturating_mul(2));
    }

    #[tokio::test]
    async fn db_acl_epoch_bump_invalidates_ticket() {
        let root = std::env::temp_dir().join(format!(
            "vundabar-ticket-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&root);
        let Ok(db) = Db::open_paths(&root.join("library.db"), &root.join("media.db"), 0).await
        else {
            let _ = std::fs::remove_dir_all(&root);
            return;
        };
        let store = DirectPlayTickets::new();
        let Some(token) = store.issue(&db, 7, 13, sample_meta(21, 8)) else {
            db.shutdown().await;
            let _ = std::fs::remove_dir_all(&root);
            return;
        };
        assert!(store.verify(&db, &token, 21).is_some());
        db.bump_acl_epoch();
        assert!(store.verify(&db, &token, 21).is_none());
        db.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
