//! Provider request/response encoding and prompt construction for the
//! translation engine.
//!
//! * LibreTranslate: `POST {endpoint}/translate` with
//!   `{q, source, target, format, api_key?}` → `{translatedText}`.
//! * Chat providers (`openai`, `ollama`, `ctranslate2`, `gemini`, `claude`):
//!   `POST {endpoint}/chat/completions` with
//!   `{model, messages: [{role, content}], temperature, stream: false}` →
//!   `{choices: [{message: {content}}]}`. Only the configured endpoint is
//!   contacted; the write-only API key is sent as a Bearer header, zeroized
//!   afterwards and never logged.
//!
//! The user message carries the chunk verbatim so HTML survives byte-for-byte
//! and deterministic test/audit mocks can translate it directly; language
//! direction and HTML-preservation rules live in the system prompt.

use serde_json::{Value, json};
use vundabar_metadata::http_safe::SafeHttpClient;
use vundabar_types::TranslationProvider;
use zeroize::Zeroize;

use super::{TranslateError, TranslationSettings};

/// One chat-completions message.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// Build the system prompt: language direction + HTML preservation rules.
#[must_use]
pub fn build_system_prompt(settings: &TranslationSettings, is_html: bool) -> String {
    let source = if settings.source_language.trim().is_empty()
        || settings.source_language.eq_ignore_ascii_case("auto")
    {
        "the source language".to_owned()
    } else {
        settings.source_language.trim().to_owned()
    };
    let target = if settings.target_language.trim().is_empty() {
        "English".to_owned()
    } else {
        settings.target_language.trim().to_owned()
    };
    if is_html {
        format!(
            "You are a professional literary translator. Translate the user's XHTML fragment from {source} into {target}. Preserve every HTML tag, attribute and nesting exactly; translate only human-readable text. Do not add commentary, notes or markdown fences. Output only the translated XHTML fragment."
        )
    } else {
        format!(
            "You are a professional literary translator. Translate the user's text from {source} into {target}. Preserve paragraph breaks and tone. Do not add commentary or markdown fences. Output only the translation."
        )
    }
}

/// Build the user prompt: the chunk verbatim so HTML/formatting round-trips
/// byte-for-byte and deterministic mocks can transform it directly.
#[must_use]
pub fn build_user_prompt(chunk: &str, _is_html: bool) -> String {
    chunk.to_owned()
}

/// Build the two-message chat prompt for a chunk.
#[must_use]
pub fn build_chat_messages(
    settings: &TranslationSettings,
    chunk: &str,
    is_html: bool,
) -> Vec<ChatMessage> {
    vec![
        ChatMessage {
            role: "system".to_owned(),
            content: build_system_prompt(settings, is_html),
        },
        ChatMessage {
            role: "user".to_owned(),
            content: build_user_prompt(chunk, is_html),
        },
    ]
}

/// Model name sent to chat providers (configured value or provider default).
#[must_use]
pub fn effective_model(settings: &TranslationSettings) -> &str {
    let configured = settings.model.trim();
    if !configured.is_empty() {
        return configured;
    }
    match settings.provider {
        TranslationProvider::Openai => "gpt-4o-mini",
        TranslationProvider::Claude => "claude-3-5-haiku-latest",
        TranslationProvider::Gemini => "gemini-2.0-flash",
        TranslationProvider::Ollama => "llama3.1",
        TranslationProvider::Ctranslate2 => "ctranslate2",
        TranslationProvider::LibreTranslate => "",
    }
}

/// Strip markdown code fences and surrounding whitespace from model output.
#[must_use]
pub fn clean_model_output(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let body = match rest.find('\n') {
            Some(position) => &rest[position + 1..],
            None => rest,
        };
        let body = body.trim_end();
        let without_fence = body.strip_suffix("```").unwrap_or(body);
        return without_fence.trim().to_owned();
    }
    trimmed.to_owned()
}

/// Extract assistant text from an OpenAI-compatible chat-completions response.
pub(super) fn extract_chat_content(value: &Value) -> Option<String> {
    let content = value
        .pointer("/choices/0/message/content")
        .or_else(|| value.pointer("/choices/0/text"))?;
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let mut out = String::new();
            for part in parts {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    out.push_str(text);
                } else if let Some(text) = part.as_str() {
                    out.push_str(text);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn endpoint_base(settings: &TranslationSettings) -> Result<String, TranslateError> {
    let trimmed = settings.endpoint.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(TranslateError::MissingEndpoint);
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(TranslateError::MissingEndpoint);
    }
    Ok(trimmed.to_owned())
}

/// Call LibreTranslate `POST {endpoint}/translate`.
pub(super) async fn call_libretranslate(
    http: &SafeHttpClient,
    settings: &TranslationSettings,
    chunk: &str,
    is_html: bool,
) -> Result<String, TranslateError> {
    let base = endpoint_base(settings)?;
    let url = format!("{base}/translate");
    let source = {
        let trimmed = settings.source_language.trim();
        if trimmed.is_empty() { "auto" } else { trimmed }
    };
    let target = settings.target_language.trim();
    let mut body = json!({
        "q": chunk,
        "source": source,
        "target": target,
        "format": if is_html { "html" } else { "text" },
    });
    if let Some(key) = settings.api_key.as_ref().filter(|key| !key.is_empty()) {
        body["api_key"] = json!(key.expose());
    }
    let response = http
        .post_json(&url, &[("accept", "application/json")], &body)
        .await
        .map_err(|source| TranslateError::Http { source })?;
    if !response.is_success() {
        return Err(TranslateError::Upstream {
            status: response.status,
        });
    }
    let value: Value = response.json().map_err(|_| TranslateError::Parse)?;
    let text = value
        .get("translatedText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or(TranslateError::EmptyResponse)?;
    Ok(text.to_owned())
}

/// Call an OpenAI-compatible `POST {endpoint}/chat/completions` endpoint.
pub(super) async fn call_chat(
    http: &SafeHttpClient,
    settings: &TranslationSettings,
    chunk: &str,
    is_html: bool,
) -> Result<String, TranslateError> {
    let base = endpoint_base(settings)?;
    let url = format!("{base}/chat/completions");
    let messages = build_chat_messages(settings, chunk, is_html);
    let body = json!({
        "model": effective_model(settings),
        "messages": messages,
        "temperature": 0.2,
        "stream": false,
    });
    let mut auth_header: Option<String> = settings
        .api_key
        .as_ref()
        .filter(|key| !key.is_empty())
        .map(|key| format!("Bearer {}", key.expose()));
    let result = {
        let mut headers: Vec<(&str, &str)> = vec![("accept", "application/json")];
        if let Some(auth) = auth_header.as_deref() {
            headers.push(("authorization", auth));
        }
        http.post_json(&url, &headers, &body).await
    };
    if let Some(auth) = auth_header.as_mut() {
        auth.zeroize();
    }
    let response = result.map_err(|source| TranslateError::Http { source })?;
    if !response.is_success() {
        return Err(TranslateError::Upstream {
            status: response.status,
        });
    }
    let value: Value = response.json().map_err(|_| TranslateError::Parse)?;
    let raw = extract_chat_content(&value).ok_or(TranslateError::Parse)?;
    let cleaned = clean_model_output(&raw);
    if cleaned.is_empty() {
        return Err(TranslateError::EmptyResponse);
    }
    Ok(cleaned)
}
