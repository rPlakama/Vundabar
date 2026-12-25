//! AniList novel→manga format fallback: a novel-kind work whose provider
//! entry is only catalogued as MANGA (webtoon / image web-novel, e.g. GED)
//! must still be found through one fallback request, keep the real
//! `format_hint="manga"`, and score the exact title 1.0 without a kind
//! mismatch penalty.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod common;
mod read_ao3_support;
mod read_support;

use axum::http::StatusCode;
use common::TestApp;
use read_ao3_support::{MockRequest, MockResponse, spawn_mock};
use read_support::{insert_work, login_bob, seed};
use serde_json::{Value, json};
use vundabar_server::settings::{KEY_METADATA_PROVIDERS, default_metadata_providers, set_raw};
use vundabar_types::{IdentifySearchResponse, MetadataProviderId};

#[tokio::test]
async fn anilist_novel_query_with_zero_hits_falls_back_to_manga_formats() {
    let app = TestApp::new_with_private_endpoints().await;
    let _admin = app.setup_admin("admin", "password123").await;
    let seeded = seed(&app).await;
    let work = insert_work(
        &app,
        Some(seeded.lib_a),
        None,
        "novel",
        "Mushoku Tensei",
        "mushoku tensei",
        Some("Rifujin na Magonote"),
        Some(2014),
        None,
        6000,
    )
    .await;
    let anilist = spawn_mock(|request: &MockRequest| {
        if request.method != "POST" || request.path != "/" {
            return MockResponse::status(404);
        }
        let body = request.json();
        let search = body["variables"]["search"].as_str().unwrap_or("");
        let formats: Vec<String> = body["variables"]["formats"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let novel_only = formats == ["NOVEL"];
        // The NOVEL query finds nothing for this title; only the manga-format
        // fallback contains the entry (format MANGA).
        if search == "Mushoku Tensei" && !novel_only && formats.iter().any(|f| f == "MANGA") {
            return MockResponse::json(json!({"data": {"Page": {"media": [{
                "id": 85470,
                "format": "MANGA",
                "title": {"romaji": "Mushoku Tensei", "english": "Mushoku Tensei"},
                "startDate": {"year": 2014},
                "staff": {"nodes": [{"name": {"full": "Rifujin na Magonote"}}]}
            }]}}}));
        }
        MockResponse::json(json!({"data": {"Page": {"media": []}}}))
    })
    .await;
    let mut providers = default_metadata_providers();
    for provider in &mut providers {
        provider.enabled = provider.id == MetadataProviderId::Anilist;
        if provider.id == MetadataProviderId::Anilist {
            provider.base_url = anilist.base_url.clone();
        }
    }
    set_raw(&app.state.db, KEY_METADATA_PROVIDERS, &json!(providers))
        .await
        .unwrap();
    let bob = login_bob(&app).await;

    let r = bob
        .get(&format!("/api/v1/read/works/{work}/identify"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let response: IdentifySearchResponse = r.json();
    assert_eq!(response.query, "Mushoku Tensei");
    assert_eq!(response.candidates.len(), 1, "{:?}", response.candidates);
    let candidate = &response.candidates[0];
    assert_eq!(candidate.provider, MetadataProviderId::Anilist);
    assert_eq!(candidate.provider_id, "85470");
    assert_eq!(candidate.title, "Mushoku Tensei");
    assert_eq!(candidate.format_hint.as_deref(), Some("manga"));
    assert!(
        candidate.media_fallback,
        "candidate came from the manga fallback"
    );
    assert_eq!(
        candidate.score, 1.0,
        "exact title + author/year match: {candidate:?}"
    );
    assert!(response.provider_status[0].ok);
    assert_eq!(response.provider_status[0].candidates, 1);
    assert!(response.failed_providers.is_empty());

    let requests = anilist.requests.lock().unwrap();
    assert_eq!(
        requests.len(),
        2,
        "novel query + one manga fallback request"
    );
    let first = requests[0].json();
    assert_eq!(first["variables"]["formats"], json!(["NOVEL"]));
    assert_eq!(first["variables"]["search"], "Mushoku Tensei");
    let second = requests[1].json();
    assert_eq!(second["variables"]["formats"], json!(["MANGA", "ONE_SHOT"]));
    assert_eq!(second["variables"]["search"], "Mushoku Tensei");
}
