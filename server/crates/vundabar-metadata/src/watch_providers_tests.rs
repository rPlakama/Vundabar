//! Unit + loopback-mock tests for the opt-in Watch metadata providers.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ANILIST_BODY: &str = r#"{
  "data": { "Page": { "media": [
    { "id": 21, "title": { "romaji": "One Piece", "english": "One Piece", "native": "ワンピース" },
      "startDate": { "year": 1999 },
      "description": "A pirate &amp; his crew.<br><br>Long journey.",
      "coverImage": { "large": "https://cdn.example/op.jpg", "medium": "https://cdn.example/op-m.jpg" },
      "bannerImage": "https://cdn.example/op-banner.jpg",
      "averageScore": 85, "genres": ["Action", "Adventure"] },
    { "id": 22, "title": { "romaji": "Mob Psycho 100", "english": null, "native": null },
      "startDate": { "year": 2016 }, "averageScore": 84, "genres": ["Comedy"] }
  ] } }
}"#;

const TMDB_BODY: &str = r#"{
  "page": 1,
  "results": [
    { "id": 550, "title": "Fight Club", "original_title": "Fight Club",
      "release_date": "1999-10-15", "overview": "An insomniac office worker.",
      "poster_path": "/pB8BM7pdSp6B6Ih7QZ4DrQ3PmJK.jpg",
      "backdrop_path": "https://cdn.example/fc-backdrop.jpg",
      "vote_average": 8.4, "genres": [{"name": "Drama"}] },
    { "id": 551, "title": "No Date Film", "release_date": "", "vote_average": 0 }
  ]
}"#;

#[test]
fn parses_anilist_candidates() {
    let candidates = parse_anilist_search(ANILIST_BODY).expect("parse anilist");
    assert_eq!(candidates.len(), 2);
    let first = &candidates[0];
    assert_eq!(first.provider, "anilist");
    assert_eq!(first.external_id, "21");
    assert_eq!(first.title, "One Piece");
    assert_eq!(first.original_title, None);
    assert_eq!(first.year, Some(1999));
    assert_eq!(
        first.overview.as_deref(),
        Some("A pirate & his crew. Long journey.")
    );
    assert_eq!(
        first.poster_url.as_deref(),
        Some("https://cdn.example/op.jpg")
    );
    assert_eq!(
        first.backdrop_url.as_deref(),
        Some("https://cdn.example/op-banner.jpg")
    );
    assert_eq!(first.rating, Some(8.5));
    assert_eq!(first.genres, vec!["Action", "Adventure"]);

    let second = &candidates[1];
    assert_eq!(second.title, "Mob Psycho 100");
    assert_eq!(second.original_title, None);
    assert_eq!(second.year, Some(2016));
    assert_eq!(second.poster_url, None);
    assert_eq!(second.rating, Some(8.4));

    assert!(parse_anilist_search("not json").is_err());
    assert!(parse_anilist_search(r#"{"errors":[{"message":"bad"}]}"#).is_err());
    assert_eq!(parse_anilist_search("{}").expect("empty"), Vec::new());
}

#[test]
fn parses_tmdb_candidates() {
    let candidates = parse_tmdb_search(TMDB_BODY).expect("parse tmdb");
    assert_eq!(candidates.len(), 2);
    let first = &candidates[0];
    assert_eq!(first.provider, "tmdb");
    assert_eq!(first.external_id, "550");
    assert_eq!(first.title, "Fight Club");
    assert_eq!(first.original_title, None);
    assert_eq!(first.year, Some(1999));
    assert_eq!(
        first.poster_url.as_deref(),
        Some("https://image.tmdb.org/t/p/w500/pB8BM7pdSp6B6Ih7QZ4DrQ3PmJK.jpg")
    );
    assert_eq!(
        first.backdrop_url.as_deref(),
        Some("https://cdn.example/fc-backdrop.jpg")
    );
    assert_eq!(first.rating, Some(8.4));
    assert_eq!(first.genres, vec!["Drama"]);

    let second = &candidates[1];
    assert_eq!(second.year, None);
    assert_eq!(second.rating, None);
    assert_eq!(second.poster_url, None);
}

#[test]
fn candidate_to_nfo_maps_metadata() {
    let candidate = parse_anilist_search(ANILIST_BODY).expect("parse")[0].clone();
    let nfo = candidate_to_nfo(&candidate);
    assert_eq!(nfo.title.as_deref(), Some("One Piece"));
    assert_eq!(nfo.year, Some(1999));
    assert_eq!(nfo.rating, Some(8.5));
    assert_eq!(nfo.genres, vec!["Action", "Adventure"]);
    assert!(nfo.overview().is_some());
    assert!(!nfo.is_empty());
}

#[test]
fn cover_validation_rejects_svg_and_garbage() {
    assert_eq!(
        validate_cover_image(b"\xFF\xD8\xFF\xE0rest"),
        Ok("image/jpeg")
    );
    assert!(matches!(
        validate_cover_image(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        Err(ProviderError::UnsupportedImage)
    ));
    assert!(matches!(
        validate_cover_image(b"not an image"),
        Err(ProviderError::UnsupportedImage)
    ));
}

#[test]
fn config_validation_and_disabled_state() {
    assert!(WatchProvider::parse("AniList") == Some(WatchProvider::AniList));
    assert!(WatchProvider::parse("tmdb") == Some(WatchProvider::Tmdb));
    assert!(WatchProvider::parse("other").is_none());
    assert!(!WatchProviderConfig::anilist(None).enabled);
    assert!(
        WatchProviderConfig::tmdb(Some("k".into()))
            .enabled(true)
            .enabled
    );

    let bad = WatchProviderConfig {
        provider: WatchProvider::Tmdb,
        base_url: "ftp://example.test".into(),
        api_key: None,
        enabled: true,
    };
    assert!(matches!(
        WatchProviderClient::from_config("ua", &bad, false),
        Err(ProviderError::InvalidConfig(_))
    ));
    let disabled = WatchProviderConfig::anilist(None);
    let client = WatchProviderClient::from_config("ua", &disabled, false).expect("client");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let result = runtime.block_on(client.search("One Piece", None));
    assert!(matches!(result, Err(ProviderError::Disabled)));
}

/// Spawn a one-shot mock HTTP server on loopback; captures the raw request.
async fn mock_server(status: u16, body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock");
    let addr = listener.local_addr().expect("mock addr");
    let handle = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return String::new();
        };
        let mut captured = Vec::new();
        let mut buf = [0u8; 2048];
        let mut header_end = None;
        while header_end.is_none() {
            let Ok(n) = stream.read(&mut buf).await else {
                break;
            };
            if n == 0 {
                break;
            }
            captured.extend_from_slice(&buf[..n]);
            if let Some(pos) = captured.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
            }
        }
        if let Some(start) = header_end {
            let headers = String::from_utf8_lossy(&captured[..start]).to_ascii_lowercase();
            let content_length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while captured.len() < start + content_length {
                let Ok(n) = stream.read(&mut buf).await else {
                    break;
                };
                if n == 0 {
                    break;
                }
                captured.extend_from_slice(&buf[..n]);
            }
        }
        let reason = if status == 200 { "OK" } else { "Error" };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.shutdown().await;
        String::from_utf8_lossy(&captured).into_owned()
    });
    (format!("http://{}", addr), handle)
}

#[tokio::test]
async fn anilist_search_uses_operator_allowlist_when_enabled() {
    let (base_url, server) = mock_server(200, ANILIST_BODY).await;
    let config = WatchProviderConfig {
        provider: WatchProvider::AniList,
        base_url,
        api_key: None,
        enabled: true,
    };
    let client =
        WatchProviderClient::from_config("VundabarTests/1.0", &config, true).expect("client");
    let candidates = client.search("One Piece", None).await.expect("search");
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0].title, "One Piece");
    let request = server.await.expect("mock task");
    let lower = request.to_ascii_lowercase();
    assert!(lower.starts_with("post "), "expected POST, got {lower}");
    assert!(
        lower.contains("accept: application/json"),
        "request: {lower}"
    );
    assert!(
        lower.contains("content-type: application/json"),
        "POST must carry a JSON content-type: {lower}"
    );
    assert!(request.contains("One Piece"), "search query missing");
    assert!(request.contains("Page"), "GraphQL query missing");
}

#[tokio::test]
async fn tmdb_search_uses_operator_allowlist_when_enabled() {
    let (base_url, server) = mock_server(200, TMDB_BODY).await;
    let config = WatchProviderConfig {
        provider: WatchProvider::Tmdb,
        base_url,
        api_key: Some("test-key".into()),
        enabled: true,
    };
    let client =
        WatchProviderClient::from_config("VundabarTests/1.0", &config, true).expect("client");
    let candidates = client
        .search("Fight Club", Some(1999))
        .await
        .expect("search");
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0].external_id, "550");
    let request = server.await.expect("mock task");
    let lower = request.to_ascii_lowercase();
    assert!(
        lower.starts_with("get /search/movie?"),
        "unexpected request: {lower}"
    );
    assert!(lower.contains("query=fight+club") || lower.contains("query=fight%20club"));
    assert!(lower.contains("year=1999"));
    assert!(lower.contains("api_key=test-key"));
}

#[tokio::test]
async fn strict_policy_blocks_loopback_provider_endpoints() {
    // Bind a listener so the URL is real, but never accept: the SSRF guard
    // must reject before any connection is attempted.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let config = WatchProviderConfig {
        provider: WatchProvider::AniList,
        base_url: format!("http://{addr}"),
        api_key: None,
        enabled: true,
    };
    let client =
        WatchProviderClient::from_config("VundabarTests/1.0", &config, false).expect("client");
    let result = client.search("One Piece", None).await;
    assert!(
        matches!(result, Err(ProviderError::Blocked)),
        "got {result:?}"
    );

    // A candidate cover URL is always fetched with the strict client and
    // must be blocked too, even when the provider endpoint itself was an
    // allowlisted loopback mock.
    let strict = SafeHttpClient::strict("VundabarTests/1.0");
    let cover = fetch_cover(&strict, &format!("http://{addr}/cover.jpg")).await;
    assert!(matches!(cover, Err(ProviderError::Blocked)));
    drop(listener);
}

#[tokio::test]
async fn provider_errors_never_leak_api_keys_or_urls() {
    let (base_url, server) = mock_server(500, r#"{"error":"boom"}"#).await;
    let config = WatchProviderConfig {
        provider: WatchProvider::Tmdb,
        base_url,
        api_key: Some("super-secret-key-123".into()),
        enabled: true,
    };
    let client =
        WatchProviderClient::from_config("VundabarTests/1.0", &config, true).expect("client");
    let error = client.search("Show", None).await.expect_err("status error");
    assert_eq!(error, ProviderError::Status(500));
    let text = format!("{error:?} {error}");
    assert!(!text.contains("super-secret-key-123"));
    let request = server.await.expect("mock task");
    // The key is sent only to the configured provider endpoint.
    assert!(request.contains("api_key=super-secret-key-123"));
}
