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
pub mod parser;
pub mod session_crypto;
pub mod translate;

#[cfg(test)]
#[path = "test_http.rs"]
mod test_http;

pub use client::{Ao3Client, Ao3ClientConfig, Ao3Error, Ao3Query, FetchedChapter, FetchedWork};
pub use governor::{RateGovernor, RetryPolicy, SharedGovernor};
pub use parser::{
    ChapterLink, ParseError, ParsedChapter, ParsedWorkPage, count_words, html_to_text,
    parse_chapter_page, parse_search_results, parse_work_page, sanitize_html,
};
pub use session_crypto::{
    EncryptedSecret, KEY_FILE_NAME, SecretError, SecretString, SessionKey, decrypt_text,
    encrypt_text,
};
pub use translate::{
    ChatMessage, TranslateError, TranslatedText, TranslationEngine, TranslationSettings,
    build_chat_messages, build_system_prompt, build_user_prompt, clean_model_output,
    split_html_chunks, split_text_chunks,
};
