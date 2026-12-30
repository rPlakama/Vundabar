//! Integration tests for QR Code Quick Connect authentication.

mod common;

use axum::http::StatusCode;
use serde_json::json;
use vundabar_types::{
    QrClientKind, QrLookupResponse, QrPairingStatus, QrRedeemResponse, QrStartResponse,
};

use common::{TestApp, cookie_header_from};

fn format_hyphenated_lower(code: &str) -> String {
    let lower = code.to_ascii_lowercase();
    if lower.len() == 6 {
        format!("{}-{}", &lower[..3], &lower[3..])
    } else {
        lower
    }
}

#[tokio::test]
async fn native_qr_flow_inherits_urls_and_is_single_use() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "correct-horse-battery").await;
    let anon = app.client();

    let long_label = format!("Living Room Android TV {}", "X".repeat(80));
    let start_res = anon
        .post(
            "/api/v1/auth/qr/start",
            Some(json!({
                "client_kind": "native",
                "device_label": long_label,
            })),
        )
        .await;
    assert_eq!(start_res.status, StatusCode::OK, "{}", start_res.text());
    let start: QrStartResponse = start_res.json();
    assert_eq!(start.user_code.len(), 6);
    assert_eq!(start.ttl_secs, 300);
    assert!(!start.pair_id.is_empty());
    assert!(!start.poll_secret.is_empty());

    // Unauthenticated lookup is rejected.
    let unauth_lookup = anon
        .get(&format!("/api/v1/auth/qr/lookup?code={}", start.user_code))
        .await;
    assert_eq!(unauth_lookup.status, StatusCode::UNAUTHORIZED);

    // Mismatched pair_id returns 404.
    let wrong_pair = admin
        .get(&format!(
            "/api/v1/auth/qr/lookup?code={}&pair_id=wrong-id",
            start.user_code
        ))
        .await;
    assert_eq!(wrong_pair.status, StatusCode::NOT_FOUND);

    // Case-insensitive + hyphenated lookup succeeds and never leaks poll_secret.
    let messy_code = format_hyphenated_lower(&start.user_code);
    let lookup_res = admin
        .get(&format!(
            "/api/v1/auth/qr/lookup?code={messy_code}&pair_id={}",
            start.pair_id
        ))
        .await;
    assert_eq!(lookup_res.status, StatusCode::OK, "{}", lookup_res.text());
    let raw_lookup = lookup_res.text();
    assert!(
        !raw_lookup.contains(&start.poll_secret),
        "lookup leaked poll_secret"
    );
    assert!(
        !raw_lookup.contains("poll_secret"),
        "lookup response contained poll_secret field"
    );
    let lookup: QrLookupResponse = lookup_res.json();
    assert_eq!(lookup.pair_id, start.pair_id);
    assert_eq!(lookup.user_code, start.user_code);
    assert_eq!(lookup.client_kind, QrClientKind::Native);
    assert_eq!(lookup.status, QrPairingStatus::Pending);
    assert_eq!(lookup.device_label.chars().count(), 64);

    // Polling while pending returns pending.
    let pending_res = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await;
    assert_eq!(pending_res.status, StatusCode::OK);
    let pending: QrRedeemResponse = pending_res.json();
    assert_eq!(pending.status, QrPairingStatus::Pending);
    assert!(pending.api_key.is_none());

    // Approve with inherited Main/Secondary URLs and admin scope.
    let approve_res = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "pair_id": start.pair_id,
                "user_code": messy_code,
                "include_admin": true,
                "main_url": "https://media.example.com/",
                "secondary_url": "http://192.168.1.50:8080/",
                "url_preference": "prefer_main",
            })),
        )
        .await;
    assert_eq!(approve_res.status, StatusCode::OK, "{}", approve_res.text());

    // Re-approving an already approved request conflicts.
    let second_approve = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": start.user_code,
            })),
        )
        .await;
    assert_eq!(second_approve.status, StatusCode::CONFLICT);

    // Wrong poll_secret returns 401 without consuming the entry.
    let bad_redeem = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": "definitely-wrong-secret",
            })),
        )
        .await;
    assert_eq!(bad_redeem.status, StatusCode::UNAUTHORIZED);

    // Valid redeem returns usable API key, account, inherited URLs, and instance_id.
    let redeem_res = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await;
    assert_eq!(redeem_res.status, StatusCode::OK, "{}", redeem_res.text());
    let redeemed: QrRedeemResponse = redeem_res.json();
    assert_eq!(redeemed.status, QrPairingStatus::Approved);
    assert!(redeemed.csrf_token.is_none());
    let token = redeemed.api_key.clone().unwrap_or_default();
    assert!(token.starts_with("vnd_"), "expected vnd_ API key");
    assert_eq!(
        redeemed.account.as_ref().map(|a| a.username.as_str()),
        Some("admin")
    );
    assert!(redeemed.scopes.contains(&"read:watch".to_owned()));
    assert!(redeemed.scopes.contains(&"read:read".to_owned()));
    assert!(redeemed.scopes.contains(&"write:progress".to_owned()));
    assert!(redeemed.scopes.contains(&"admin".to_owned()));
    assert_eq!(
        redeemed.main_url.as_deref(),
        Some("https://media.example.com")
    );
    assert_eq!(
        redeemed.secondary_url.as_deref(),
        Some("http://192.168.1.50:8080")
    );
    assert_eq!(redeemed.url_preference.as_deref(), Some("prefer_main"));
    assert_eq!(
        redeemed.server_instance_id.as_deref(),
        Some(app.state.instance_id.as_str())
    );

    // Issued API key authenticates requests.
    let me_res = anon.with_bearer(&token).get("/api/v1/auth/me").await;
    assert_eq!(me_res.status, StatusCode::OK, "{}", me_res.text());
    let me = me_res.json_value();
    assert_eq!(
        me.pointer("/account/username").and_then(|v| v.as_str()),
        Some("admin")
    );

    // Replay returns expired and issues no credentials.
    let replay_res = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await;
    assert_eq!(replay_res.status, StatusCode::OK);
    let replay: QrRedeemResponse = replay_res.json();
    assert_eq!(replay.status, QrPairingStatus::Expired);
    assert!(replay.api_key.is_none());
    assert!(replay.account.is_none());

    app.shutdown().await;
}

#[tokio::test]
async fn web_qr_flow_sets_httponly_session_cookie() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "correct-horse-battery").await;
    let anon = app.client();

    let start: QrStartResponse = anon
        .post(
            "/api/v1/auth/qr/start",
            Some(json!({
                "client_kind": "web",
                "device_label": "Desktop Browser",
            })),
        )
        .await
        .json();

    let approve_res = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": start.user_code,
                "include_admin": true,
                "main_url": "https://ignored-for-web.example.com",
            })),
        )
        .await;
    assert_eq!(approve_res.status, StatusCode::OK, "{}", approve_res.text());

    let redeem_res = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await;
    assert_eq!(redeem_res.status, StatusCode::OK, "{}", redeem_res.text());
    let cookies = redeem_res.set_cookies();
    assert!(
        cookies
            .iter()
            .any(|c| c.starts_with("vundabar_session=") && c.contains("HttpOnly")),
        "expected HttpOnly vundabar_session cookie, got {cookies:?}"
    );
    let redeemed: QrRedeemResponse = redeem_res.json();
    assert_eq!(redeemed.status, QrPairingStatus::Approved);
    assert!(redeemed.api_key.is_none());
    assert!(redeemed.csrf_token.is_some());
    assert!(redeemed.main_url.is_none());
    assert!(redeemed.secondary_url.is_none());
    assert!(redeemed.url_preference.is_none());
    assert_eq!(
        redeemed.server_instance_id.as_deref(),
        Some(app.state.instance_id.as_str())
    );

    // Cookie authenticates `/api/v1/auth/me`.
    let cookie_header = cookie_header_from(&redeem_res);
    let me_res = anon
        .with_cookies(cookie_header)
        .get("/api/v1/auth/me")
        .await;
    assert_eq!(me_res.status, StatusCode::OK, "{}", me_res.text());

    // Replay returns expired and sets no cookies.
    let replay_res = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await;
    let replay: QrRedeemResponse = replay_res.json();
    assert_eq!(replay.status, QrPairingStatus::Expired);
    assert!(replay_res.set_cookies().is_empty());

    app.shutdown().await;
}

#[tokio::test]
async fn approve_enforces_rbac_csrf_and_url_validation() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "correct-horse-battery").await;
    let (_, member) = app
        .create_member(&admin, "reader", "member-password-1")
        .await;
    let anon = app.client();

    let start: QrStartResponse = anon
        .post(
            "/api/v1/auth/qr/start",
            Some(json!({
                "client_kind": "native",
                "device_label": "Phone",
            })),
        )
        .await
        .json();

    // Missing CSRF on cookie session returns 401.
    let no_csrf = admin
        .without_csrf()
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({ "user_code": start.user_code })),
        )
        .await;
    assert_eq!(no_csrf.status, StatusCode::UNAUTHORIZED);
    assert_eq!(no_csrf.error_code().as_deref(), Some("invalid_csrf"));

    // Non-admin attempting include_admin returns 403.
    let member_admin = member
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": start.user_code,
                "include_admin": true,
            })),
        )
        .await;
    assert_eq!(member_admin.status, StatusCode::FORBIDDEN);

    // Invalid secondary_url and url_preference return 422.
    for bad_url in [
        "https://example.com/?x=1",
        "javascript:alert(1)",
        "https://user:pass@example.com",
        "https://example.com/#frag",
        "https://example.com/vundabar/../admin",
        "https://example.com//vundabar",
        "https://example.com/a\\b",
    ] {
        let res = admin
            .post(
                "/api/v1/auth/qr/approve",
                Some(json!({
                    "user_code": start.user_code,
                    "secondary_url": bad_url,
                })),
            )
            .await;
        assert_eq!(
            res.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "expected 422 for {bad_url}, got {}: {}",
            res.status,
            res.text()
        );
        assert_eq!(res.error_code().as_deref(), Some("validation_failed"));
    }

    let bad_pref = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": start.user_code,
                "url_preference": "invalid_pref",
            })),
        )
        .await;
    assert_eq!(bad_pref.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_pref.error_code().as_deref(), Some("validation_failed"));

    // Member approving without include_admin succeeds with non-admin scopes.
    let ok = member
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": start.user_code,
                "include_admin": false,
            })),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text());

    let redeemed: QrRedeemResponse = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await
        .json();
    assert_eq!(redeemed.status, QrPairingStatus::Approved);
    assert_eq!(
        redeemed.account.as_ref().map(|a| a.username.as_str()),
        Some("reader")
    );
    assert!(!redeemed.scopes.contains(&"admin".to_owned()));
    assert!(redeemed.scopes.contains(&"read:watch".to_owned()));

    app.shutdown().await;
}

#[tokio::test]
async fn approve_rejects_api_key_and_unscoped_admin_web_and_accepts_subpath() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "correct-horse-battery").await;
    let anon = app.client();

    // Mint an API key with admin scope; it still must not approve QR pairings.
    let key_res = admin
        .post(
            "/api/v1/auth/api-keys",
            Some(json!({
                "name": "Admin key",
                "scopes": ["read:watch", "read:read", "write:progress", "admin"],
            })),
        )
        .await;
    assert_eq!(key_res.status, StatusCode::OK, "{}", key_res.text());
    let key_token = key_res
        .json_value()
        .get("token")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    assert!(key_token.starts_with("vnd_"));

    let native_start: QrStartResponse = anon
        .post(
            "/api/v1/auth/qr/start",
            Some(json!({
                "client_kind": "native",
                "device_label": "CLI",
            })),
        )
        .await
        .json();

    let key_approve = anon
        .with_bearer(&key_token)
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": native_start.user_code,
                "include_admin": false,
            })),
        )
        .await;
    assert_eq!(
        key_approve.status,
        StatusCode::FORBIDDEN,
        "{}",
        key_approve.text()
    );

    // Reverse-proxy subpath prefix is accepted and normalized (trailing slash trimmed).
    let subpath_approve = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": native_start.user_code,
                "include_admin": false,
                "main_url": "https://media.example.com/vundabar",
                "secondary_url": "https://lan.example.com/apps/vundabar/",
            })),
        )
        .await;
    assert_eq!(
        subpath_approve.status,
        StatusCode::OK,
        "{}",
        subpath_approve.text()
    );
    let redeemed: QrRedeemResponse = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": native_start.pair_id,
                "poll_secret": native_start.poll_secret,
            })),
        )
        .await
        .json();
    assert_eq!(
        redeemed.main_url.as_deref(),
        Some("https://media.example.com/vundabar")
    );
    assert_eq!(
        redeemed.secondary_url.as_deref(),
        Some("https://lan.example.com/apps/vundabar")
    );

    // Admin browser session approving a web pairing with include_admin=false is rejected (422).
    let web_start: QrStartResponse = anon
        .post(
            "/api/v1/auth/qr/start",
            Some(json!({
                "client_kind": "web",
                "device_label": "Laptop Browser",
            })),
        )
        .await
        .json();

    let web_unscoped = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": web_start.user_code,
                "include_admin": false,
            })),
        )
        .await;
    assert_eq!(
        web_unscoped.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        web_unscoped.text()
    );
    assert_eq!(
        web_unscoped.error_code().as_deref(),
        Some("validation_failed")
    );

    // Explicit include_admin=true allows approving the web pairing.
    let web_ok = admin
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": web_start.user_code,
                "include_admin": true,
            })),
        )
        .await;
    assert_eq!(web_ok.status, StatusCode::OK, "{}", web_ok.text());

    let web_redeemed: QrRedeemResponse = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": web_start.pair_id,
                "poll_secret": web_start.poll_secret,
            })),
        )
        .await
        .json();
    assert_eq!(web_redeemed.status, QrPairingStatus::Approved);
    assert!(web_redeemed.scopes.contains(&"admin".to_owned()));

    app.shutdown().await;
}

#[tokio::test]
async fn redeem_fails_when_account_disabled_after_approve() {
    let app = TestApp::new().await;
    let admin = app.setup_admin("admin", "correct-horse-battery").await;
    let (member_id, member) = app
        .create_member(&admin, "soon_disabled", "member-password-1")
        .await;
    let anon = app.client();

    let start: QrStartResponse = anon
        .post(
            "/api/v1/auth/qr/start",
            Some(json!({
                "client_kind": "native",
                "device_label": "Phone",
            })),
        )
        .await
        .json();

    let approve_res = member
        .post(
            "/api/v1/auth/qr/approve",
            Some(json!({
                "user_code": start.user_code,
                "include_admin": false,
            })),
        )
        .await;
    assert_eq!(approve_res.status, StatusCode::OK, "{}", approve_res.text());

    // Disable the account before the initiating device redeems.
    let update = sqlx::query("UPDATE accounts SET disabled = 1 WHERE id = ?1")
        .bind(member_id)
        .execute(app.state.db.library())
        .await;
    assert!(update.is_ok(), "disable account: {:?}", update.err());

    let redeem_res = anon
        .post(
            "/api/v1/auth/qr/redeem",
            Some(json!({
                "pair_id": start.pair_id,
                "poll_secret": start.poll_secret,
            })),
        )
        .await;
    assert_eq!(
        redeem_res.status,
        StatusCode::FORBIDDEN,
        "{}",
        redeem_res.text()
    );
    assert_eq!(redeem_res.error_code().as_deref(), Some("account_disabled"));

    app.shutdown().await;
}
