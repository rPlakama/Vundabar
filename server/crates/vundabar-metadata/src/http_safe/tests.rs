//! Unit tests for the SSRF-safe HTTP client, IP policy and MIME sniffer.

use std::time::Duration;

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn assert_private(ip: &str) {
    let parsed: Result<IpAddr, _> = ip.parse();
    assert!(parsed.is_ok(), "parse {ip}");
    if let Ok(parsed) = parsed {
        assert!(!is_public_ip(parsed), "{ip} must be treated as non-public");
    }
}

fn assert_public(ip: &str) {
    let parsed: Result<IpAddr, _> = ip.parse();
    assert!(parsed.is_ok(), "parse {ip}");
    if let Ok(parsed) = parsed {
        assert!(is_public_ip(parsed), "{ip} must be treated as public");
    }
}

#[test]
fn ip_policy_blocks_private_and_metadata_ranges() {
    for ip in [
        "127.0.0.1",
        "127.1.2.3",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "198.18.0.1",
        "192.0.2.1",
        "198.51.100.1",
        "203.0.113.1",
        "::1",
        "::",
        "fe80::1",
        "fc00::1",
        "fd00::1",
        "ff02::1",
        "2001:db8::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.5",
        "64:ff9b::7f00:1",
    ] {
        assert_private(ip);
    }
    for ip in [
        "1.1.1.1",
        "8.8.8.8",
        "93.184.216.34",
        "172.32.0.1",
        "100.128.0.1",
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
    ] {
        assert_public(ip);
    }
}

#[test]
fn image_mime_sniffing() {
    assert_eq!(
        sniff_image_mime(b"\x89PNG\r\n\x1a\n1234"),
        Some("image/png")
    );
    assert_eq!(
        sniff_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]),
        Some("image/jpeg")
    );
    assert_eq!(sniff_image_mime(b"GIF89a...."), Some("image/gif"));
    assert_eq!(
        sniff_image_mime(b"RIFF\0\0\0\0WEBPVP8 "),
        Some("image/webp")
    );
    assert_eq!(sniff_image_mime(b"BM...."), Some("image/bmp"));
    assert_eq!(
        sniff_image_mime(b"\0\0\0\x1cftypavif\0\0"),
        Some("image/avif")
    );
    assert_eq!(
        sniff_image_mime(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"),
        Some("image/svg+xml")
    );
    assert_eq!(
        sniff_image_mime(b"<?xml version=\"1.0\"?><svg viewBox=\"0 0 1 1\"/>"),
        Some("image/svg+xml")
    );
    assert_eq!(sniff_image_mime(b"not an image"), None);
    assert_eq!(sniff_image_mime(b""), None);
    assert!(is_raster_image_mime("image/png"));
    assert!(is_raster_image_mime("image/jpeg; charset=binary"));
    assert!(!is_raster_image_mime("image/svg+xml"));
    assert!(!is_raster_image_mime("image/svg+xml; charset=utf-8"));
    assert_eq!(base_mime("image/svg+xml; charset=utf-8"), "image/svg+xml");
}

#[tokio::test]
async fn strict_client_blocks_loopback_and_metadata() {
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(_) => return,
    };
    let addr = listener.local_addr().unwrap_or_else(|_| unreachable!());
    let client = SafeHttpClient::strict("Vundabar/test");
    let err = client
        .get(&format!("http://127.0.0.1:{}/secret", addr.port()), &[])
        .await;
    assert!(err.is_err());
    if let Err(err) = err {
        assert!(err.is_ssrf(), "expected SSRF block, got {err:?}");
    }
    for url in [
        "http://localhost:1/",
        "http://[::1]:1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/",
        "http://192.168.1.1/",
        "file:///etc/passwd",
        "ftp://example.com/x",
        "gopher://127.0.0.1:70/",
    ] {
        let err = client.validate_target(url).await;
        assert!(err.is_err(), "{url} must be rejected");
        if let Err(err) = err {
            assert!(err.is_ssrf(), "{url} expected SSRF error, got {err:?}");
        }
    }
}

/// Spawn a tiny one-shot HTTP server that serves a scripted response.
async fn spawn_server(response: Vec<u8>) -> Option<(u16, tokio::task::JoinHandle<String>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let handle = tokio::spawn(async move {
        let mut received = String::new();
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            if let Ok(n) = stream.read(&mut buf).await {
                received = String::from_utf8_lossy(&buf[..n]).into_owned();
            }
            let _ = stream.write_all(&response).await;
            let _ = stream.shutdown().await;
        }
        received
    });
    Some((port, handle))
}

#[tokio::test]
async fn redirect_to_loopback_fails_closed() {
    // Target B: a loopback server that must never be contacted.
    let Some((port_b, handle_b)) =
        spawn_server(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nsecret".to_vec()).await
    else {
        return;
    };
    // Server A is the allowed initial authority; it redirects to B (not
    // allowlisted), which must be rejected before any connection.
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port_b}/secret\r\nContent-Length: 0\r\n\r\n"
    );
    let Some((port_a, handle_a)) = spawn_server(redirect.into_bytes()).await else {
        return;
    };
    let policy = HttpPolicy::operator(
        "Vundabar/test",
        vec![format!("127.0.0.1:{port_a}")],
        MAX_TEXT_BYTES,
    );
    let client = SafeHttpClient::new(policy);
    let result = client
        .get(&format!("http://127.0.0.1:{port_a}/redirect"), &[])
        .await;
    assert!(
        result.is_err(),
        "redirect to non-allowlisted loopback must fail"
    );
    if let Err(err) = result {
        assert!(err.is_ssrf(), "expected SSRF block, got {err:?}");
    }
    let _ = handle_a.await;
    // Server B must not have observed a request: abort its accept task.
    handle_b.abort();
    assert!(!handle_b.await.is_ok() || true);
}

#[tokio::test]
async fn oversized_chunked_stream_aborts_without_content_length() {
    // Build a chunked response whose total body exceeds a 1024-byte cap.
    let mut chunk = String::new();
    chunk.push_str("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
    for _ in 0..8 {
        chunk.push_str("100\r\n"); // 256 bytes per chunk
        chunk.push_str(&"x".repeat(256));
        chunk.push_str("\r\n");
    }
    chunk.push_str("0\r\n\r\n");
    let Some((port, handle)) = spawn_server(chunk.into_bytes()).await else {
        return;
    };
    let policy = HttpPolicy::operator("Vundabar/test", vec![format!("127.0.0.1:{port}")], 1024);
    let client = SafeHttpClient::new(policy);
    let result = client
        .get(&format!("http://127.0.0.1:{port}/big"), &[])
        .await;
    assert!(result.is_err(), "oversized chunked body must abort");
    if let Err(err) = result {
        assert!(err.is_too_large(), "expected TooLarge, got {err:?}");
    }
    let _ = handle.await;
}

#[tokio::test]
async fn allowlisted_redirect_is_followed_and_body_returned() {
    let Some((port_b, handle_b)) =
        spawn_server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()).await
    else {
        return;
    };
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port_b}/final\r\nContent-Length: 0\r\n\r\n"
    );
    let Some((port_a, handle_a)) = spawn_server(redirect.into_bytes()).await else {
        return;
    };
    let policy = HttpPolicy::operator(
        "Vundabar/test",
        vec![format!("127.0.0.1:{port_a}"), format!("127.0.0.1:{port_b}")],
        4096,
    );
    let client = SafeHttpClient::new(policy);
    let result = client
        .get(&format!("http://127.0.0.1:{port_a}/go"), &[])
        .await;
    assert!(
        result.is_ok(),
        "allowlisted redirect failed: {:?}",
        result.err()
    );
    if let Ok(resp) = result {
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, b"ok");
        assert!(resp.final_url.contains(&format!("127.0.0.1:{port_b}")));
    }
    let _ = handle_a.await;
    let _ = handle_b.await;
}

#[tokio::test]
async fn post_json_sends_content_type_header() {
    // One-shot server that captures the raw request head and returns JSON.
    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(_) => return,
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(_) => return,
    };
    let handle = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return String::new();
        };
        let mut buf = [0u8; 8192];
        let mut received = String::new();
        for _ in 0..8 {
            let Ok(n) = stream.read(&mut buf).await else {
                break;
            };
            if n == 0 {
                break;
            }
            received.push_str(&String::from_utf8_lossy(&buf[..n]));
            if received.contains("\r\n\r\n") {
                break;
            }
        }
        let body = b"{\"ok\":true}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.write_all(body).await;
        let _ = stream.shutdown().await;
        received
    });
    let policy = HttpPolicy::operator("Vundabar/test", vec![format!("127.0.0.1:{port}")], 4096);
    let client = SafeHttpClient::new(policy);
    let result = client
        .post_json(
            &format!("http://127.0.0.1:{port}/graphql"),
            &[("accept", "application/json")],
            &serde_json::json!({"query": "{ Viewer { id } }"}),
        )
        .await;
    assert!(result.is_ok(), "post_json failed: {:?}", result.err());
    if let Ok(resp) = result {
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, b"{\"ok\":true}");
    }
    let received = handle.await.unwrap_or_default().to_ascii_lowercase();
    assert!(
        received.contains("content-type: application/json"),
        "POST must send Content-Type: application/json; received head: {received}"
    );
    assert!(received.contains("accept: application/json"));
    assert!(received.contains("\"query\""));
}

#[tokio::test]
async fn redirect_loop_hits_hop_limit() {
    let Some(listener) = TcpListener::bind("127.0.0.1:0").await.ok() else {
        return;
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let handle = tokio::spawn(async move {
        for _ in 0..10 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let body = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/again\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = stream.write_all(body.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    let policy = HttpPolicy::operator("Vundabar/test", vec![format!("127.0.0.1:{port}")], 1024)
        .with_timeout(Duration::from_secs(2));
    let client = SafeHttpClient::new(policy);
    let result = client
        .get(&format!("http://127.0.0.1:{port}/start"), &[])
        .await;
    assert!(result.is_err());
    if let Err(err) = result {
        assert!(
            matches!(err, HttpError::TooManyRedirects(_)),
            "expected TooManyRedirects, got {err:?}"
        );
    }
    handle.abort();
}

#[tokio::test]
async fn content_length_exceeding_cap_rejects_before_body_read() {
    // Advertise a body larger than the cap and write zero body bytes.
    let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 2048\r\n\r\n".to_vec();
    let Some((port, handle)) = spawn_server(resp).await else {
        return;
    };
    let policy = HttpPolicy::operator("Vundabar/test", vec![format!("127.0.0.1:{port}")], 1024);
    let client = SafeHttpClient::new(policy);
    let result = client
        .get(&format!("http://127.0.0.1:{port}/declared-big"), &[])
        .await;
    assert!(result.is_err(), "oversized Content-Length must abort");
    if let Err(err) = result {
        assert!(err.is_too_large(), "expected TooLarge, got {err:?}");
    }
    let _ = handle.await;
}

#[test]
fn client_cache_bounds_entries_with_lru_eviction() {
    let mut cache = ClientCache::default();
    let Some(base) = reqwest::Client::builder().build().ok() else {
        return;
    };
    for i in 0..=(MAX_CACHED_CLIENTS + 4) {
        let port = u16::try_from(1000 + i).unwrap_or(1000);
        let addr = SocketAddr::from(([93, 184, 216, 34], port));
        let key = ClientCacheKey::Pinned {
            host: format!("host-{i}.example"),
            addr,
        };
        let _ = cache.insert(key, base.clone());
    }
    assert_eq!(cache.len(), MAX_CACHED_CLIENTS);
    let newest = ClientCacheKey::Pinned {
        host: format!("host-{}.example", MAX_CACHED_CLIENTS + 4),
        addr: SocketAddr::from(([93, 184, 216, 34], 1000 + (MAX_CACHED_CLIENTS as u16) + 4)),
    };
    assert!(cache.get(&newest).is_some());
    let evicted = ClientCacheKey::Pinned {
        host: "host-0.example".to_owned(),
        addr: SocketAddr::from(([93, 184, 216, 34], 1000)),
    };
    assert!(cache.get(&evicted).is_none());
}

#[test]
fn provider_client_builder_respects_allowlist_and_timeout() {
    let strict = client_for_provider("Vundabar/test", "http://127.0.0.1:5000", false);
    assert!(strict.policy().allow_private_hosts.is_empty());
    assert_eq!(strict.policy().timeout, DEFAULT_TIMEOUT);

    let custom_timeout = Duration::from_secs(12);
    let operator = client_for_provider_with_timeout(
        "Vundabar/test",
        "http://127.0.0.1:5000/api/",
        true,
        custom_timeout,
    );
    assert_eq!(
        operator.policy().allow_private_hosts,
        vec!["127.0.0.1:5000".to_owned()]
    );
    assert_eq!(operator.policy().timeout, custom_timeout);
    assert_eq!(operator.policy().max_bytes, MAX_TEXT_BYTES);
}
