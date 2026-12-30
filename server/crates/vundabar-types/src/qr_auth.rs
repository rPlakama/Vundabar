//! QR Code Quick Connect pairing DTOs shared between server, web, and native clients.

use serde::{Deserialize, Serialize};

use crate::AccountDto;

/// Client kind initiating a QR pairing flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QrClientKind {
    Native,
    Web,
}

/// Lifecycle state of a QR pairing request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QrPairingStatus {
    Pending,
    Approved,
    Redeemed,
    Expired,
}

fn default_client_kind() -> QrClientKind {
    QrClientKind::Native
}

/// `POST /api/v1/auth/qr/start` request body.
///
/// Defaults tolerate older clients using `encodeDefaults = false` where
/// `client_kind: "native"` was omitted on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrStartRequest {
    #[serde(default = "default_client_kind")]
    pub client_kind: QrClientKind,
    #[serde(default)]
    pub device_label: String,
}

/// `POST /api/v1/auth/qr/start` response body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrStartResponse {
    pub pair_id: String,
    pub user_code: String,
    pub poll_secret: String,
    pub expires_at: i64,
    pub ttl_secs: u64,
}

impl std::fmt::Debug for QrStartResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrStartResponse")
            .field("pair_id", &self.pair_id)
            .field("user_code", &self.user_code)
            .field("poll_secret", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .field("ttl_secs", &self.ttl_secs)
            .finish()
    }
}

/// `GET /api/v1/auth/qr/lookup` response body (never exposes `poll_secret`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrLookupResponse {
    pub pair_id: String,
    pub user_code: String,
    pub device_label: String,
    pub client_kind: QrClientKind,
    pub status: QrPairingStatus,
    pub expires_at: i64,
}

/// `POST /api/v1/auth/qr/approve` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrApproveRequest {
    #[serde(default)]
    pub pair_id: Option<String>,
    pub user_code: String,
    #[serde(default)]
    pub include_admin: bool,
    #[serde(default)]
    pub main_url: Option<String>,
    #[serde(default)]
    pub secondary_url: Option<String>,
    #[serde(default)]
    pub url_preference: Option<String>,
}

/// `POST /api/v1/auth/qr/redeem` request body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrRedeemRequest {
    pub pair_id: String,
    pub poll_secret: String,
}

impl std::fmt::Debug for QrRedeemRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrRedeemRequest")
            .field("pair_id", &self.pair_id)
            .field("poll_secret", &"[redacted]")
            .finish()
    }
}

/// `POST /api/v1/auth/qr/redeem` response body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QrRedeemResponse {
    pub status: QrPairingStatus,
    pub account: Option<AccountDto>,
    pub api_key: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub csrf_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_preference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_instance_id: Option<String>,
}

impl std::fmt::Debug for QrRedeemResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrRedeemResponse")
            .field("status", &self.status)
            .field("account", &self.account)
            .field("api_key", &self.api_key.as_deref().map(|_| "[redacted]"))
            .field("scopes", &self.scopes)
            .field(
                "csrf_token",
                &self.csrf_token.as_deref().map(|_| "[redacted]"),
            )
            .field("main_url", &self.main_url)
            .field("secondary_url", &self.secondary_url)
            .field("url_preference", &self.url_preference)
            .field("server_instance_id", &self.server_instance_id)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_enums_are_snake_case() {
        assert_eq!(
            serde_json::to_string(&QrClientKind::Native).ok().as_deref(),
            Some("\"native\"")
        );
        assert_eq!(
            serde_json::to_string(&QrClientKind::Web).ok().as_deref(),
            Some("\"web\"")
        );
        assert_eq!(
            serde_json::to_string(&QrPairingStatus::Pending)
                .ok()
                .as_deref(),
            Some("\"pending\"")
        );
        assert_eq!(
            serde_json::to_string(&QrPairingStatus::Approved)
                .ok()
                .as_deref(),
            Some("\"approved\"")
        );
        assert_eq!(
            serde_json::to_string(&QrPairingStatus::Redeemed)
                .ok()
                .as_deref(),
            Some("\"redeemed\"")
        );
        assert_eq!(
            serde_json::to_string(&QrPairingStatus::Expired)
                .ok()
                .as_deref(),
            Some("\"expired\"")
        );
    }

    #[test]
    fn qr_start_request_defaults_missing_client_kind() {
        let parsed: Result<QrStartRequest, _> =
            serde_json::from_str(r#"{"device_label":"TCL Smart TV"}"#);
        assert_eq!(
            parsed.ok(),
            Some(QrStartRequest {
                client_kind: QrClientKind::Native,
                device_label: "TCL Smart TV".to_owned(),
            })
        );
    }

    #[test]
    fn qr_approve_request_defaults_optional_fields() {
        let parsed: Result<QrApproveRequest, _> = serde_json::from_str(r#"{"user_code":"AB23CD"}"#);
        assert_eq!(
            parsed.ok(),
            Some(QrApproveRequest {
                pair_id: None,
                user_code: "AB23CD".to_owned(),
                include_admin: false,
                main_url: None,
                secondary_url: None,
                url_preference: None,
            })
        );
    }

    #[test]
    fn qr_redeem_response_omits_none_optional_fields() {
        let resp = QrRedeemResponse {
            status: QrPairingStatus::Expired,
            account: None,
            api_key: None,
            scopes: Vec::new(),
            csrf_token: None,
            main_url: None,
            secondary_url: None,
            url_preference: None,
            server_instance_id: None,
        };
        let value = serde_json::to_value(&resp).ok();
        assert!(value.is_some());
        if let Some(value) = value {
            assert!(value.get("main_url").is_none());
            assert!(value.get("secondary_url").is_none());
            assert!(value.get("url_preference").is_none());
            assert!(value.get("server_instance_id").is_none());
        }
    }

    #[test]
    fn qr_debug_impls_redact_secrets() {
        let start = QrStartResponse {
            pair_id: "pair-1".to_owned(),
            user_code: "AB23CD".to_owned(),
            poll_secret: "super-secret-poll".to_owned(),
            expires_at: 100,
            ttl_secs: 300,
        };
        let start_dbg = format!("{start:?}");
        assert!(!start_dbg.contains("super-secret-poll"));
        assert!(start_dbg.contains("[redacted]"));

        let req = QrRedeemRequest {
            pair_id: "pair-1".to_owned(),
            poll_secret: "super-secret-poll".to_owned(),
        };
        let req_dbg = format!("{req:?}");
        assert!(!req_dbg.contains("super-secret-poll"));
        assert!(req_dbg.contains("[redacted]"));

        let resp = QrRedeemResponse {
            status: QrPairingStatus::Approved,
            account: None,
            api_key: Some("vnd_secret_key".to_owned()),
            scopes: vec!["read:watch".to_owned()],
            csrf_token: Some("secret-csrf-token".to_owned()),
            main_url: None,
            secondary_url: None,
            url_preference: None,
            server_instance_id: None,
        };
        let resp_dbg = format!("{resp:?}");
        assert!(!resp_dbg.contains("vnd_secret_key"));
        assert!(!resp_dbg.contains("secret-csrf-token"));
        assert!(resp_dbg.contains("[redacted]"));
    }
}
