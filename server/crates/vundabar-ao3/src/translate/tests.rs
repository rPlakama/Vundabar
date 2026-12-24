//! Unit tests for the translation engine (prompts, chunking, provider calls,
//! retries, cancellation and SSRF policy) against loopback mock servers.

use super::providers::extract_chat_content;
use super::*;
use crate::test_http::{MockResponse, spawn};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn no_cancel() -> impl Fn() -> bool + Send + Sync {
    || false
}

#[test]
fn system_prompts_carry_language_and_html_rules() {
    let settings = TranslationSettings::new(TranslationProvider::Openai, "http://x", "de")
        .with_source_language("ja");
    let html_prompt = build_system_prompt(&settings, true);
    assert!(html_prompt.contains("ja"));
    assert!(html_prompt.contains("de"));
    assert!(html_prompt.contains("HTML tag"));
    let text_prompt = build_system_prompt(&settings, false);
    assert!(text_prompt.contains("ja"));
    assert!(!text_prompt.contains("HTML tag"));
    let auto = TranslationSettings::new(TranslationProvider::Openai, "http://x", "fr");
    assert!(build_system_prompt(&auto, false).contains("the source language"));
    assert!(build_system_prompt(&auto, false).contains("fr"));
}

#[test]
fn user_prompt_is_the_chunk_verbatim() {
    let settings = TranslationSettings::new(TranslationProvider::Openai, "http://x", "en");
    let chunk = "<p>Hello <em>world</em>.</p>";
    assert_eq!(build_user_prompt(chunk, true), chunk);
    let messages = build_chat_messages(&settings, chunk, true);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role, "system");
    assert_eq!(messages[1].role, "user");
    assert_eq!(messages[1].content, chunk);
}

#[test]
fn model_output_cleaning_strips_fences_only() {
    assert_eq!(clean_model_output("  hello  "), "hello");
    assert_eq!(clean_model_output("```html\n<p>hi</p>\n```"), "<p>hi</p>");
    assert_eq!(clean_model_output("```\nplain text\n```"), "plain text");
    assert_eq!(
        clean_model_output("[translated] <p>hi</p>"),
        "[translated] <p>hi</p>"
    );
}

#[test]
fn chat_response_extraction_handles_string_and_parts() {
    let value = json!({"choices":[{"message":{"content":"hello"}}]});
    assert_eq!(extract_chat_content(&value).as_deref(), Some("hello"));
    let parts = json!({"choices":[{"message":{"content":[{"type":"text","text":"a"},{"type":"text","text":"b"}]}}]});
    assert_eq!(extract_chat_content(&parts).as_deref(), Some("ab"));
    let legacy = json!({"choices":[{"text":"legacy"}]});
    assert_eq!(extract_chat_content(&legacy).as_deref(), Some("legacy"));
    assert!(extract_chat_content(&json!({"nope": true})).is_none());
}

#[test]
fn model_defaults_and_chunk_clamping() {
    let settings = TranslationSettings::new(TranslationProvider::Openai, "http://x", "en");
    assert_eq!(effective_model(&settings), "gpt-4o-mini");
    let with_model = settings.clone().with_model("custom-model");
    assert_eq!(effective_model(&with_model), "custom-model");
    assert_eq!(settings.effective_chunk_chars(), DEFAULT_CHUNK_CHARS);
    assert_eq!(
        settings.clone().with_chunk_chars(5).effective_chunk_chars(),
        MIN_CHUNK_CHARS
    );
    assert_eq!(
        settings
            .clone()
            .with_chunk_chars(999_999)
            .effective_chunk_chars(),
        MAX_CHUNK_CHARS
    );
    let claude = TranslationSettings::new(TranslationProvider::Claude, "http://x", "en");
    assert_eq!(effective_model(&claude), "claude-3-5-haiku-latest");
}

#[tokio::test]
async fn openai_compatible_chat_translates_html_chunks_and_sends_bearer() {
    let server = spawn(|request| {
        if request.method == "POST" && request.path == "/chat/completions" {
            let body = request.json();
            let messages = body["messages"].as_array().cloned().unwrap_or_default();
            let user = messages
                .last()
                .and_then(|message| message["content"].as_str())
                .unwrap_or("")
                .to_owned();
            let content = format!("[translated] {user}");
            MockResponse::json(
                json!({"choices":[{"message":{"role":"assistant","content": content}}]})
                    .to_string(),
            )
        } else {
            MockResponse::status(404, "text/plain", "not found")
        }
    })
    .await;
    let settings = TranslationSettings::new(TranslationProvider::Openai, &server.base_url, "de")
        .with_source_language("en")
        .with_api_key("test-key")
        .with_chunk_chars(64);
    let engine = TranslationEngine::new("VundabarTests/1.0", &server.base_url, true);
    let html = format!(
        "<p>{}</p><p>{}</p>",
        "The quick brown fox jumps over the lazy dog. ".repeat(2),
        "Second paragraph with a few more words to translate.".repeat(2)
    );
    let translated = engine
        .translate_html(&settings, &html, &no_cancel())
        .await
        .expect("translate");
    assert!(translated.text.contains("[translated]"));
    assert!(translated.text.contains("<p>"));
    assert!(
        translated.chunks >= 2,
        "expected multiple chunks, got {}",
        translated.chunks
    );
    assert_eq!(translated.provider, "openai");
    assert_eq!(
        translated.source_chars,
        i64::try_from(html.chars().count()).unwrap_or(0)
    );

    let requests = server.requests.lock();
    assert_eq!(requests.len(), translated.chunks);
    for request in requests.iter() {
        assert_eq!(
            request.header("authorization"),
            Some("Bearer test-key"),
            "bearer auth missing"
        );
        let body = request.json();
        assert_eq!(body["model"], "gpt-4o-mini");
        assert_eq!(body["stream"], false);
        let messages = body["messages"].as_array().cloned().unwrap_or_default();
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[1]["role"], "user");
    }
    assert!(
        !format!("{settings:?}").contains("test-key"),
        "secret leaked in Debug"
    );
}

#[tokio::test]
async fn libretranslate_posts_html_format_and_parses_translated_text() {
    let server = spawn(|request| {
        if request.method == "POST" && request.path == "/translate" {
            let body = request.json();
            let q = body["q"].as_str().unwrap_or("").to_owned();
            MockResponse::json(json!({"translatedText": format!("[lt] {q}")}).to_string())
        } else {
            MockResponse::status(404, "text/plain", "not found")
        }
    })
    .await;
    let settings =
        TranslationSettings::new(TranslationProvider::LibreTranslate, &server.base_url, "es")
            .with_source_language("en");
    let engine = TranslationEngine::new("VundabarTests/1.0", &server.base_url, true);
    let translated = engine
        .translate_html(&settings, "<p>Hello world.</p>", &no_cancel())
        .await
        .expect("libre translate");
    assert_eq!(translated.text, "[lt] <p>Hello world.</p>");
    assert_eq!(translated.provider, "libre_translate");
    assert_eq!(translated.chunks, 1);
    let requests = server.requests.lock();
    assert_eq!(requests.len(), 1);
    let body = requests[0].json();
    assert_eq!(body["format"], "html");
    assert_eq!(body["source"], "en");
    assert_eq!(body["target"], "es");
    assert_eq!(body["q"], "<p>Hello world.</p>");
}

#[tokio::test]
async fn retries_429_then_succeeds_and_does_not_retry_400() {
    let flaky = spawn({
        let calls = Arc::new(AtomicUsize::new(0));
        move |_request| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                MockResponse::status(429, "application/json", "{\"error\":\"slow down\"}")
            } else {
                MockResponse::json(
                    json!({"choices":[{"message":{"content":"[translated] ok"}}]}).to_string(),
                )
            }
        }
    })
    .await;
    let settings = TranslationSettings::new(TranslationProvider::Openai, &flaky.base_url, "de");
    let engine = TranslationEngine::new("VundabarTests/1.0", &flaky.base_url, true)
        .with_retry_policy(RetryPolicy::new(
            2,
            std::time::Duration::from_millis(2),
            std::time::Duration::from_millis(5),
        ));
    let translated = engine
        .translate_text(&settings, "hello", &no_cancel())
        .await
        .expect("retry succeeds");
    assert_eq!(translated.text, "[translated] ok");
    assert_eq!(flaky.requests.lock().len(), 2);

    let bad =
        spawn(|_request| MockResponse::status(400, "application/json", "{\"error\":\"bad\"}"))
            .await;
    let engine = TranslationEngine::new("VundabarTests/1.0", &bad.base_url, true)
        .with_retry_policy(RetryPolicy::new(
            3,
            std::time::Duration::from_millis(1),
            std::time::Duration::from_millis(2),
        ));
    let settings = TranslationSettings::new(TranslationProvider::Openai, &bad.base_url, "de");
    let err = engine
        .translate_text(&settings, "hello", &no_cancel())
        .await
        .expect_err("400 must fail");
    assert!(
        matches!(err, TranslateError::Upstream { status: 400 }),
        "got {err:?}"
    );
    assert_eq!(bad.requests.lock().len(), 1, "400 must not be retried");
}

#[tokio::test]
async fn cancellation_stops_before_next_chunk() {
    let calls = Arc::new(AtomicUsize::new(0));
    let server = spawn({
        let calls = Arc::clone(&calls);
        move |request| {
            calls.fetch_add(1, Ordering::SeqCst);
            let body = request.json();
            let user = body["messages"][1]["content"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            MockResponse::json(
                json!({"choices":[{"message":{"content": format!("[translated] {user}")}}]})
                    .to_string(),
            )
        }
    })
    .await;
    let settings = TranslationSettings::new(TranslationProvider::Openai, &server.base_url, "de")
        .with_chunk_chars(MIN_CHUNK_CHARS);
    let engine = TranslationEngine::new("VundabarTests/1.0", &server.base_url, true);
    // Cancel once the first provider call has happened.
    let calls_for_cancel = Arc::clone(&calls);
    let cancelled = move || calls_for_cancel.load(Ordering::SeqCst) >= 1;
    let html = format!(
        "<p>{}</p><p>{}</p>",
        "alpha ".repeat(40),
        "beta ".repeat(40)
    );
    let err = engine
        .translate_html(&settings, &html, &cancelled)
        .await
        .expect_err("cancel must abort");
    assert!(matches!(err, TranslateError::Cancelled), "got {err:?}");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "only the first chunk should be sent"
    );
}

#[tokio::test]
async fn strict_engine_blocks_loopback_endpoint() {
    let server = spawn(|_request| MockResponse::json("{}")).await;
    let engine = TranslationEngine::new("VundabarTests/1.0", &server.base_url, false);
    let settings = TranslationSettings::new(TranslationProvider::Openai, &server.base_url, "de");
    let err = engine
        .translate_text(&settings, "hello", &no_cancel())
        .await
        .expect_err("strict engine must block loopback");
    assert!(err.is_ssrf(), "expected SSRF rejection, got {err:?}");
    assert!(server.requests.lock().is_empty());
}

#[tokio::test]
async fn missing_endpoint_is_rejected_without_network() {
    let engine = TranslationEngine::new("VundabarTests/1.0", "", true);
    let settings = TranslationSettings::new(TranslationProvider::Openai, "  ", "de");
    assert!(matches!(
        engine
            .translate_text(&settings, "hello", &no_cancel())
            .await,
        Err(TranslateError::MissingEndpoint)
    ));
}
