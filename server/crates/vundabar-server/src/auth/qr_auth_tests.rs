use super::*;

#[test]
fn user_code_normalization_and_alphabet() {
    assert_eq!(normalize_user_code(" ab-23 cd "), "AB23CD");
    assert_eq!(USER_CODE_ALPHABET.len(), 32);
    let map = HashMap::new();
    let code = generate_unique_code(&map);
    assert!(code.is_ok());
    if let Ok(code) = code {
        assert_eq!(code.len(), USER_CODE_LEN);
        assert!(code.bytes().all(|b| USER_CODE_ALPHABET.contains(&b)));
    }
}

#[test]
fn device_label_sanitization() {
    assert_eq!(sanitize_device_label("   "), DEFAULT_DEVICE_LABEL);
    assert_eq!(sanitize_device_label("\n\t"), DEFAULT_DEVICE_LABEL);
    assert_eq!(sanitize_device_label("  Pixel\x00 9  "), "Pixel 9");
    assert_eq!(
        sanitize_device_label("Tab\u{202E}let\u{200E}\u{200F}\u{2066}\u{2069} Pro"),
        "Tablet Pro"
    );
    assert_eq!(
        sanitize_device_label("\u{202A}\u{202B}\u{202C}\u{202D}\u{2067}\u{2068}"),
        DEFAULT_DEVICE_LABEL
    );
    let long = "a".repeat(100);
    assert_eq!(sanitize_device_label(&long).chars().count(), 64);
}

#[test]
fn source_key_uses_connect_info_only() {
    assert_eq!(source_key_from_connect_info(None), "direct");
    let addr: SocketAddr = "198.51.100.7:4242"
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
    let ci = ConnectInfo(addr);
    assert_eq!(source_key_from_connect_info(Some(&ci)), "198.51.100.7");
}

#[test]
fn origin_url_validation() {
    assert_eq!(
        validate_origin_url("main_url", Some("https://media.example.com/"))
            .ok()
            .flatten()
            .as_deref(),
        Some("https://media.example.com")
    );
    assert_eq!(
        validate_origin_url("secondary_url", Some("HTTP://192.168.1.20:8080/"))
            .ok()
            .flatten()
            .as_deref(),
        Some("http://192.168.1.20:8080")
    );
    assert_eq!(
        validate_origin_url("main_url", Some("http://[::1]:8080"))
            .ok()
            .flatten()
            .as_deref(),
        Some("http://[::1]:8080")
    );
    assert_eq!(
        validate_origin_url("main_url", Some("https://media.example.com/vundabar"))
            .ok()
            .flatten()
            .as_deref(),
        Some("https://media.example.com/vundabar")
    );
    assert_eq!(
        validate_origin_url("main_url", Some("https://media.example.com/apps/vundabar/"))
            .ok()
            .flatten()
            .as_deref(),
        Some("https://media.example.com/apps/vundabar")
    );
    assert_eq!(
        validate_origin_url("main_url", Some("   ")).ok(),
        Some(None)
    );
    assert!(validate_origin_url("main_url", Some("javascript:alert(1)")).is_err());
    assert!(validate_origin_url("main_url", Some("https://user:pass@example.com")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com?x=1")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com#frag")).is_err());
    assert!(
        validate_origin_url("main_url", Some("https://example.com/vundabar/../admin")).is_err()
    );
    assert!(validate_origin_url("main_url", Some("https://example.com/./vundabar")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com//vundabar")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com/vundabar//")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com/a\\b")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com/%2e%2e/admin")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com/a%2fb")).is_err());
    assert!(validate_origin_url("main_url", Some("https://example.com:99999")).is_err());
    assert!(validate_origin_url("main_url", Some("ftp://example.com")).is_err());
}

#[test]
fn url_preference_validation() {
    assert_eq!(validate_url_preference(None).ok(), Some(None));
    assert_eq!(validate_url_preference(Some("  ")).ok(), Some(None));
    assert_eq!(
        validate_url_preference(Some("prefer_main"))
            .ok()
            .flatten()
            .as_deref(),
        Some("prefer_main")
    );
    assert_eq!(
        validate_url_preference(Some("prefer_secondary"))
            .ok()
            .flatten()
            .as_deref(),
        Some("prefer_secondary")
    );
    assert!(validate_url_preference(Some("auto")).is_err());
}

#[test]
fn constant_time_eq_checks_bytes_and_length() {
    assert!(constant_time_eq(b"abcdef", b"abcdef"));
    assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
    assert!(!constant_time_eq(b"abc", b"abcd"));
}

#[test]
fn start_rate_limit_enforced_per_source() {
    let store = QrPairingStore::new();
    for _ in 0..START_RATE_MAX_PER_KEY {
        let res = store.start("203.0.113.10", QrClientKind::Native, "Phone".to_owned());
        assert!(res.is_ok());
    }
    let blocked = store.start("203.0.113.10", QrClientKind::Native, "Phone".to_owned());
    assert!(matches!(blocked, Err(err) if err.code == ErrorCode::RateLimited));
    // Distinct source IP still has its own bucket.
    assert!(
        store
            .start("203.0.113.11", QrClientKind::Native, "Other".to_owned())
            .is_ok()
    );
}
