//! Translation engine: chunked HTML/text translation across LibreTranslate and
//! OpenAI-compatible chat endpoints (`openai`, `ollama`, `ctranslate2`,
//! `gemini`, `claude`).
//!
//! Network boundary:
//! * every request goes through `SafeHttpClient`; the endpoint is the
//!   operator/user-configured translation endpoint and is allowlisted **only**
//!   when `allow_private_endpoint` is enabled (local LibreTranslate / Ollama /
//!   mock servers in tests and audit); otherwise the strict client applies
//!   (public endpoints only, loopback/private blocked);
//! * only the configured endpoint `host:port` is ever allowlisted — never
//!   arbitrary URLs;
//! * `401`/`403`/`404` and parse failures are not retried; `429`/`5xx` are
//!   retried with exponential backoff (`RetryPolicy`);
//! * cancellation is checked before and after every request, and between
//!   chunks, so background jobs stop promptly with [`TranslateError::Cancelled`].
//!
//! Prompt/response encoding lives in [`providers`], block-aware chunking in
//! [`chunk`]. Persistent caching (`translation_cache`), the audit table and job
//! bookkeeping live in the server crate; this module is pure network +
//! chunking + prompt/response handling and is unit-tested against loopback
//! mocks.

pub mod chunk;
mod providers;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

use vundabar_metadata::http_safe::{HttpError, HttpPolicy, MAX_TEXT_BYTES, SafeHttpClient};
use vundabar_metadata::read_providers::authority_of;
use vundabar_types::TranslationProvider;

use crate::governor::{RetryPolicy, backoff_delay, is_retryable_status};
use crate::session_crypto::SecretString;

pub use chunk::{split_html_chunks, split_text_chunks};
pub use providers::{
    ChatMessage, build_chat_messages, build_system_prompt, build_user_prompt, clean_model_output,
    effective_model,
};

/// Default maximum characters sent to a provider in one request.
pub const DEFAULT_CHUNK_CHARS: usize = 3000;
/// Lower bound accepted for a custom chunk size.
pub const MIN_CHUNK_CHARS: usize = 64;
/// Upper bound accepted for a custom chunk size.
pub const MAX_CHUNK_CHARS: usize = 8000;

/// Per-request translation settings (resolved from account preferences +
/// admin defaults + write-only API key).
#[derive(Clone)]
pub struct TranslationSettings {
    pub provider: TranslationProvider,
    /// Base endpoint, e.g. `http://127.0.0.1:5000` (LibreTranslate) or
    /// `https://api.openai.com/v1` (OpenAI-compatible `/chat/completions`).
    pub endpoint: String,
    /// Model name for chat providers (empty = provider default).
    pub model: String,
    /// Source language code (`auto` lets the provider detect it).
    pub source_language: String,
    /// Target language code.
    pub target_language: String,
    /// Write-only provider API key.
    pub api_key: Option<SecretString>,
    /// Characters per provider request (clamped `MIN_CHUNK_CHARS..=MAX_CHUNK_CHARS`).
    pub chunk_chars: usize,
}

impl TranslationSettings {
    /// Minimal settings for a provider + endpoint targeting `target_language`.
    #[must_use]
    pub fn new(
        provider: TranslationProvider,
        endpoint: impl Into<String>,
        target_language: impl Into<String>,
    ) -> Self {
        Self {
            provider,
            endpoint: endpoint.into(),
            model: String::new(),
            source_language: "auto".to_owned(),
            target_language: target_language.into(),
            api_key: None,
            chunk_chars: DEFAULT_CHUNK_CHARS,
        }
    }

    /// Set the model name.
    #[must_use]
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    /// Set the source language.
    #[must_use]
    pub fn with_source_language(mut self, source_language: impl Into<String>) -> Self {
        self.source_language = source_language.into();
        self
    }

    /// Set the write-only API key.
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(SecretString::new(api_key));
        self
    }

    /// Override the chunk size (clamped when used).
    #[must_use]
    pub fn with_chunk_chars(mut self, chunk_chars: usize) -> Self {
        self.chunk_chars = chunk_chars;
        self
    }

    /// Effective chunk size after clamping.
    #[must_use]
    pub fn effective_chunk_chars(&self) -> usize {
        self.chunk_chars.clamp(MIN_CHUNK_CHARS, MAX_CHUNK_CHARS)
    }
}

impl std::fmt::Debug for TranslationSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationSettings")
            .field("provider", &self.provider)
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("source_language", &self.source_language)
            .field("target_language", &self.target_language)
            .field("api_key", &self.api_key)
            .field("chunk_chars", &self.chunk_chars)
            .finish()
    }
}

/// Successful translation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedText {
    /// Translated content (HTML for `translate_html`, plain text otherwise).
    pub text: String,
    /// Provider identifier (`openai`, `libre_translate`, ...).
    pub provider: String,
    /// Number of provider requests made.
    pub chunks: usize,
    /// Source characters translated.
    pub source_chars: i64,
}

/// Translation failures. Messages never contain API keys, prompts or bodies.
#[derive(Debug, thiserror::Error)]
pub enum TranslateError {
    #[error("translation endpoint is not configured")]
    MissingEndpoint,
    #[error("translation request failed: {source}")]
    Http {
        #[source]
        source: HttpError,
    },
    #[error("translation provider returned HTTP {status}")]
    Upstream { status: u16 },
    #[error("translation provider response could not be parsed")]
    Parse,
    #[error("translation provider returned an empty response")]
    EmptyResponse,
    #[error("translation cancelled")]
    Cancelled,
}

impl TranslateError {
    /// True when the failure was an SSRF/private-address rejection.
    #[must_use]
    pub fn is_ssrf(&self) -> bool {
        matches!(self, Self::Http { source } if source.is_ssrf())
    }
}

/// Whether a job cancellation token was signalled.
pub type CancelCheck<'a> = &'a (dyn Fn() -> bool + Send + Sync);

/// Translation engine holding the SSRF-safe client and retry policy.
#[derive(Clone)]
pub struct TranslationEngine {
    http: SafeHttpClient,
    retry: RetryPolicy,
}

impl std::fmt::Debug for TranslationEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationEngine")
            .field(
                "allow_private_hosts",
                &self.http.policy().allow_private_hosts,
            )
            .field("retry", &self.retry)
            .finish_non_exhaustive()
    }
}

impl TranslationEngine {
    /// Build an engine for one configured endpoint.
    ///
    /// When `allow_private_endpoint` is true the client allowlists exactly the
    /// endpoint's `host:port` (local LibreTranslate/Ollama/mock servers);
    /// otherwise the strict SSRF policy applies.
    #[must_use]
    pub fn new(user_agent: &str, endpoint: &str, allow_private_endpoint: bool) -> Self {
        let http = if allow_private_endpoint && let Some(authority) = authority_of(endpoint) {
            SafeHttpClient::new(HttpPolicy::operator(
                user_agent,
                vec![authority],
                MAX_TEXT_BYTES,
            ))
        } else {
            SafeHttpClient::strict(user_agent)
        };
        Self {
            http,
            retry: RetryPolicy::new(
                2,
                std::time::Duration::from_millis(300),
                std::time::Duration::from_secs(4),
            ),
        }
    }

    /// Override the retry/backoff policy (tests use very small delays).
    #[must_use]
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Translate a plain-text chapter, chunked to the provider limit.
    pub async fn translate_text(
        &self,
        settings: &TranslationSettings,
        text: &str,
        cancelled: CancelCheck<'_>,
    ) -> Result<TranslatedText, TranslateError> {
        let chunks = split_text_chunks(text, settings.effective_chunk_chars());
        self.translate_chunks(settings, &chunks, false, cancelled)
            .await
    }

    /// Translate sanitized chapter HTML, chunked on block boundaries.
    pub async fn translate_html(
        &self,
        settings: &TranslationSettings,
        html: &str,
        cancelled: CancelCheck<'_>,
    ) -> Result<TranslatedText, TranslateError> {
        let chunks = split_html_chunks(html, settings.effective_chunk_chars());
        self.translate_chunks(settings, &chunks, true, cancelled)
            .await
    }

    async fn translate_chunks(
        &self,
        settings: &TranslationSettings,
        chunks: &[String],
        is_html: bool,
        cancelled: CancelCheck<'_>,
    ) -> Result<TranslatedText, TranslateError> {
        let source_chars = i64::try_from(
            chunks
                .iter()
                .map(|chunk| chunk.chars().count())
                .sum::<usize>(),
        )
        .unwrap_or(i64::MAX);
        let mut out = String::new();
        let mut calls = 0usize;
        for chunk in chunks {
            if cancelled() {
                return Err(TranslateError::Cancelled);
            }
            if chunk.trim().is_empty() {
                out.push_str(chunk);
                continue;
            }
            let translated = self
                .translate_chunk(settings, chunk, is_html, cancelled)
                .await?;
            if cancelled() {
                return Err(TranslateError::Cancelled);
            }
            out.push_str(&translated);
            calls += 1;
        }
        if cancelled() {
            return Err(TranslateError::Cancelled);
        }
        Ok(TranslatedText {
            text: out,
            provider: settings.provider.as_str().to_owned(),
            chunks: calls,
            source_chars,
        })
    }

    async fn translate_chunk(
        &self,
        settings: &TranslationSettings,
        chunk: &str,
        is_html: bool,
        cancelled: CancelCheck<'_>,
    ) -> Result<String, TranslateError> {
        let mut attempt = 0u32;
        loop {
            if cancelled() {
                return Err(TranslateError::Cancelled);
            }
            let result = match settings.provider {
                TranslationProvider::LibreTranslate => {
                    providers::call_libretranslate(&self.http, settings, chunk, is_html).await
                }
                TranslationProvider::Ctranslate2
                | TranslationProvider::Ollama
                | TranslationProvider::Openai
                | TranslationProvider::Gemini
                | TranslationProvider::Claude => {
                    providers::call_chat(&self.http, settings, chunk, is_html).await
                }
            };
            match result {
                Ok(text) => return Ok(text),
                Err(TranslateError::Upstream { status })
                    if is_retryable_status(status) && attempt < self.retry.max_retries =>
                {
                    let delay = backoff_delay(attempt, self.retry);
                    tracing::warn!(
                        provider = settings.provider.as_str(),
                        status,
                        attempt,
                        delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                        "translation provider retryable status; backing off"
                    );
                    tokio::time::sleep(delay).await;
                    attempt = attempt.saturating_add(1);
                }
                Err(err) => return Err(err),
            }
        }
    }
}
