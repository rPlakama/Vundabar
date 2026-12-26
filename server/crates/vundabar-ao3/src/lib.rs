//! `vundabar-ao3`: passive, rate-governed AO3 client + HTML parser, encrypted
//! session/API-key storage and the NMT/LLM translation engine.
//!
//! Modules:
//! * [`governor`] — serialized token-bucket rate limiter + exponential backoff
//!   policy for `429`/`5xx` responses (passive: no parallel bursts).
//! * [`session_crypto`] — AES-256-GCM via OpenSSL with key material in
//!   `<data_dir>/ao3.key` (mode `0600`, created atomically); `SecretString`
//!   plaintext zeroization; used for AO3 session cookies and provider API keys.
//! * [`parser`] — tolerant `scraper` parsing for search result lists, work
//!   pages, chapter links and sanitized chapter content (`ammonia`).
//! * [`client`] — `SafeHttpClient`-based AO3 client (strict SSRF policy by
//!   default; operator allowlist only for the configured base URL when
//!   explicitly enabled), rate-governed, retrying and optional FlareSolverr
//!   challenge bridge.
//! * [`translate`] — LibreTranslate + OpenAI-compatible chat translation with
//!   block-aware HTML chunking, prompts, response cleaning, retry/backoff and
//!   cancellation checks.
//!
//! Persistent caches/audit/job rows live in `vundabar-server`; this crate is
//! deliberately network + parsing + crypto + chunking only, with no database
//! or filesystem state beyond the key file.
//!
//! Clean-room: original implementation written from the AO3/translation wire
//! and page-shape contracts; no reference-clone code was copied.

pub mod client;
pub mod governor;
pub mod handoff;
pub mod parser;
pub mod session_crypto;
pub mod session_ops;
pub mod tags;
pub mod translate;

#[cfg(test)]
#[path = "test_http.rs"]
mod test_http;

pub use client::{Ao3Client, Ao3ClientConfig, Ao3Error, Ao3Query, FetchedChapter, FetchedWork};
pub use governor::{RateGovernor, RetryPolicy, SharedGovernor};
pub use handoff::{
    COOKIE_CF_BM, COOKIE_CF_CLEARANCE, COOKIE_REMEMBER_TOKEN, COOKIE_SESSION,
    COOKIE_USER_CREDENTIALS, HandoffError, HandoffMode, SessionState, StoredCookie, StoredSession,
    is_ao3_domain, parse_handoff_payload, sanitize_user_agent, session_from_cookies,
};
pub use parser::{
    ChapterLink, ParseError, ParsedChapter, ParsedWorkPage, count_words, html_to_text,
    parse_chapter_page, parse_search_results, parse_work_page, sanitize_html,
};
pub use session_crypto::{
    EncryptedSecret, KEY_FILE_NAME, SecretError, SecretString, SessionKey, decrypt_text,
    decrypt_text_aad, encrypt_text, encrypt_text_aad,
};
pub use session_ops::{
    SessionLoginOutcome, SessionVerifyOutcome, TokenRefreshOutcome, extract_csrf_token,
    extract_logged_in_username, extract_pseuds, login_with_password, refresh_csrf_token,
    verify_session,
};
pub use tags::{
    Ao3TagWorksPage, ao3_encode_tag_segment, normalize_tag_kind, parse_autocomplete_json,
    parse_tag_search_results, parse_tag_works_page, tag_works_path,
};
pub use translate::{
    ChatMessage, TranslateError, TranslatedText, TranslationEngine, TranslationSettings,
    build_chat_messages, build_system_prompt, build_user_prompt, clean_model_output,
    split_html_chunks, split_text_chunks,
};
