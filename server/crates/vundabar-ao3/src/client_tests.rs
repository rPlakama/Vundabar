use super::*;
use crate::test_http::{MockResponse, spawn};
use std::sync::Arc;
use std::time::Duration;

const SEARCH_HTML: &str = r#"<ol class="work index group">
  <li class="work-100 work blurb group">
    <h4 class="heading"><a href="/works/100">Mock Work</a></h4>
    <a rel="author" href="/users/tester">tester</a>
    <ul class="tags"><li><a class="tag">Fluff</a></li></ul>
    <dl class="stats"><dt class="words">Words:</dt><dd class="words">321</dd>
    <dt class="chapters">Chapters:</dt><dd class="chapters">1/1</dd></dl>
  </li>
</ol>"#;

const WORK_HTML: &str = r#"<html><body>
  <h2 class="title heading">Mock Work</h2>
  <h3 class="byline heading"><a rel="author" href="/users/tester">tester</a></h3>
  <dl class="work meta group">
    <dt class="words">Words:</dt><dd class="words">321</dd>
    <dt class="chapters">Chapters:</dt><dd class="chapters">2/2</dd>
  </dl>
  <div id="chapter_index"><ul>
    <li><a href="/works/555/chapters/1">1. First</a></li>
    <li><a href="/works/555/chapters/2">2. Second</a></li>
  </ul></div>
</body></html>"#;

const CHAPTER_1_HTML: &str = r#"<html><body><h2 class="title heading">Mock Work</h2>
  <div id="chapters"><div class="chapter"><div class="chapter-header"><h3 class="title">First</h3></div>
  <div class="userstuff"><p>First chapter body.</p></div></div></div></body></html>"#;

const CHAPTER_2_HTML: &str = r#"<html><body><h2 class="title heading">Mock Work</h2>
  <div id="chapters"><div class="chapter"><div class="chapter-header"><h3 class="title">Second</h3></div>
  <div class="userstuff"><p>Second chapter body.</p><script>alert(1)</script></div></div></div></body></html>"#;

fn test_client(base_url: &str) -> Ao3Client {
    // 120 rpm = 500 ms spacing; tests issue a handful of requests.
    Ao3Client::new(
        Ao3ClientConfig::new(base_url, 120, "VundabarTests/1.0").with_allow_private(true),
    )
}

#[tokio::test]
async fn search_sends_query_and_cookie_and_parses_results() {
    let server = spawn(|request| {
        assert_eq!(request.method, "GET");
        if request.path.starts_with("/works/search?") {
            MockResponse::html(SEARCH_HTML)
        } else {
            MockResponse::status(404, "text/plain", "not found")
        }
    })
    .await;
    let client = test_client(&server.base_url);
    let results = client
        .search(
            &Ao3Query {
                q: Some("mock work".to_owned()),
                tag: Some("Fluff".to_owned()),
                page: 1,
                ..Ao3Query::default()
            },
            Some("_otwarchive_session=abc123"),
        )
        .await
        .expect("search");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].ao3_id, "100");
    assert_eq!(results[0].title, "Mock Work");
    let requests = server.requests.lock();
    assert_eq!(requests.len(), 1);
    let path = &requests[0].path;
    assert!(
        path.contains("work_search[query]=mock+work"),
        "path: {path}"
    );
    assert!(
        path.contains("work_search[other_tag_names]=Fluff"),
        "path: {path}"
    );
    assert!(path.contains("page=1"), "path: {path}");
    assert_eq!(
        requests[0].header("cookie"),
        Some("_otwarchive_session=abc123")
    );
}

#[tokio::test]
async fn fetch_work_with_chapters_collects_and_sanitizes_all_chapters() {
    let server = spawn(|request| match request.path.as_str() {
        "/works/555" => MockResponse::html(WORK_HTML),
        "/works/555/chapters/1" => MockResponse::html(CHAPTER_1_HTML),
        "/works/555/chapters/2" => MockResponse::html(CHAPTER_2_HTML),
        _ => MockResponse::status(404, "text/plain", "not found"),
    })
    .await;
    let client = test_client(&server.base_url);
    let fetched = client
        .fetch_work_with_chapters("555", None)
        .await
        .expect("fetch work");
    assert_eq!(fetched.work.ao3_id, "555");
    assert_eq!(fetched.work.title, "Mock Work");
    assert_eq!(fetched.work.chapters, 2);
    assert_eq!(fetched.chapters.len(), 2);
    assert_eq!(fetched.chapters[0].index, 0);
    assert_eq!(fetched.chapters[0].title, "First");
    assert!(fetched.chapters[0].html.contains("First chapter body."));
    assert_eq!(fetched.chapters[1].title, "Second");
    assert!(fetched.chapters[1].html.contains("Second chapter body."));
    assert!(!fetched.chapters[1].html.contains("alert(1)"));
    assert_eq!(server.requests.lock().len(), 3);
}

#[tokio::test]
async fn retry_backs_off_on_503_then_succeeds() {
    // First request is 503, subsequent ones 200.
    let fail_then_ok = spawn({
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        move |_request| {
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                MockResponse::status(503, "text/plain", "try later")
            } else {
                MockResponse::html(SEARCH_HTML)
            }
        }
    })
    .await;
    let client = Ao3Client::new(
        Ao3ClientConfig::new(&fail_then_ok.base_url, 120, "VundabarTests/1.0")
            .with_allow_private(true)
            .with_retry(RetryPolicy::new(
                2,
                Duration::from_millis(5),
                Duration::from_millis(10),
            )),
    );
    let results = client
        .search(&Ao3Query::default(), None)
        .await
        .expect("retry search");
    assert_eq!(results.len(), 1);
    assert_eq!(fail_then_ok.requests.lock().len(), 2, "expected one retry");
}

#[tokio::test]
async fn strict_client_refuses_loopback_mock() {
    let server = spawn(|_request| MockResponse::html(SEARCH_HTML)).await;
    let client = Ao3Client::new(Ao3ClientConfig::new(
        &server.base_url,
        120,
        "VundabarTests/1.0",
    ));
    let err = client
        .search(&Ao3Query::default(), None)
        .await
        .expect_err("strict client must block loopback");
    assert!(err.is_ssrf(), "expected SSRF rejection, got {err}");
    assert!(server.requests.lock().is_empty());
}

#[tokio::test]
async fn http_error_status_is_reported_as_upstream() {
    let server = spawn(|_request| MockResponse::status(404, "text/plain", "missing")).await;
    let client = test_client(&server.base_url);
    let err = client
        .search(&Ao3Query::default(), None)
        .await
        .expect_err("404 must fail");
    assert!(
        matches!(err, Ao3Error::Upstream { status: 404 }),
        "got {err:?}"
    );
}

#[tokio::test]
async fn invalid_ids_and_refs_are_rejected_before_any_request() {
    let server = spawn(|_request| MockResponse::html("")).await;
    let client = test_client(&server.base_url);
    assert!(matches!(
        client.fetch_work("../etc", None).await,
        Err(Ao3Error::InvalidWorkId)
    ));
    assert!(matches!(
        client.fetch_chapter("555", "../x", None).await,
        Err(Ao3Error::InvalidChapterRef)
    ));
    assert!(server.requests.lock().is_empty());
}

#[test]
fn query_path_encodes_parameters() {
    let query = Ao3Query {
        q: Some("slow burn & angst".to_owned()),
        fandom: Some("Original Work".to_owned()),
        tag: Some("Fluff".to_owned()),
        rating: Some("Teen And Up Audiences".to_owned()),
        sort: Some("kudos".to_owned()),
        page: 3,
        ..Ao3Query::default()
    };
    let path = query.search_path();
    assert!(path.starts_with("/works/search?"));
    assert!(path.contains("work_search[query]=slow+burn+%26+angst"));
    assert!(path.contains("work_search[fandom_names]=Original+Work"));
    assert!(path.contains("work_search[other_tag_names]=Fluff"));
    assert!(path.contains("work_search[rating_ids]=11"));
    assert!(path.contains("work_search[sort_column]=kudos_count"));
    assert!(path.contains("page=3"));
    assert_eq!(Ao3Query::default().search_path(), "/works/search?page=1");
    assert_eq!(ao3_sort_column("updated"), "revised_at");
    assert_eq!(ao3_sort_column("custom"), "custom");
}

#[test]
fn challenge_detection_matches_cloudflare_markers() {
    assert!(looks_like_challenge(403, "<title>Just a moment...</title>"));
    assert!(looks_like_challenge(503, "<div id=\"cf-challenge\"></div>"));
    assert!(looks_like_challenge(
        403,
        "Checking your browser before accessing"
    ));
    assert!(!looks_like_challenge(
        403,
        "<html><body>Forbidden</body></html>"
    ));
    assert!(!looks_like_challenge(200, "Just a moment"));
    assert!(!looks_like_challenge(500, "Just a moment"));
}
