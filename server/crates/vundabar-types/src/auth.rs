//! Authentication, RBAC, sessions and scoped API-key DTOs.

use serde::{Deserialize, Serialize};

/// Account role. Admins bypass per-library ACLs and may call `/api/v1/admin/*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountRole {
    Admin,
    Member,
}

impl AccountRole {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            _ => None,
        }
    }
}

/// Capability scope embedded in a Bearer API key. Cookie sessions for admins
/// implicitly carry every scope; member sessions carry the user scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApiKeyScope {
    #[serde(rename = "read:watch")]
    ReadWatch,
    #[serde(rename = "read:read")]
    ReadRead,
    #[serde(rename = "read:listen")]
    ReadListen,
    #[serde(rename = "write:progress")]
    WriteProgress,
    #[serde(rename = "admin")]
    Admin,
}

impl ApiKeyScope {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadWatch => "read:watch",
            Self::ReadRead => "read:read",
            Self::ReadListen => "read:listen",
            Self::WriteProgress => "write:progress",
            Self::Admin => "admin",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "read:watch" => Some(Self::ReadWatch),
            "read:read" => Some(Self::ReadRead),
            "read:listen" => Some(Self::ReadListen),
            "write:progress" => Some(Self::WriteProgress),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    /// All scopes, in a stable display order.
    #[must_use]
    pub fn all() -> [Self; 5] {
        [
            Self::ReadWatch,
            Self::ReadRead,
            Self::ReadListen,
            Self::WriteProgress,
            Self::Admin,
        ]
    }
}

/// Public account identity (never includes password material).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountDto {
    pub id: i64,
    pub username: String,
    pub role: AccountRole,
    pub disabled: bool,
    pub created_at: i64,
}

/// Response for `GET /api/v1/auth/me` and successful setup/login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthMeResponse {
    pub account: AccountDto,
    /// CSRF token for cookie-authenticated mutations (double-submit + header).
    pub csrf_token: String,
    /// Scopes the current credential carries (`["*"]` for admin cookie sessions).
    pub scopes: Vec<String>,
}

/// Public auth bootstrap state (`GET /api/v1/auth/status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatusResponse {
    /// True when no account exists yet; the client must show `/setup`.
    pub needs_setup: bool,
    pub authenticated: bool,
    pub account: Option<AccountDto>,
    pub csrf_token: Option<String>,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// Active cookie session / device listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDto {
    pub id: i64,
    pub account_id: i64,
    pub username: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_seen_at: Option<i64>,
    pub user_agent: Option<String>,
    /// True for the session that issued the current request.
    pub current: bool,
}

/// API key metadata (token is only returned once at creation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyDto {
    pub id: i64,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<ApiKeyScope>,
    /// Whether this key may authenticate through the isolated external bridge.
    #[serde(default)]
    pub allow_external: bool,
    pub created_at: i64,
    pub last_used: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateApiKeyRequest {
    pub name: String,
    pub scopes: Vec<ApiKeyScope>,
    /// Opt-in flag allowing this key on the isolated external bridge.
    /// Forbidden on admin accounts and cannot include the `admin` scope.
    #[serde(default)]
    pub allow_external: bool,
}

/// One-time API key response; `token` starts with `vnd_`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedApiKeyResponse {
    pub key: ApiKeyDto,
    pub token: String,
}

/// Generic success response for mutations that return no payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OkResponse {
    pub ok: bool,
}

impl OkResponse {
    #[must_use]
    pub fn ok() -> Self {
        Self { ok: true }
    }
}

/// Response for `POST /api/v1/auth/sign-out-all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignOutAllResponse {
    pub revoked: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_scopes_are_wire_stable() {
        let scopes = [
            ApiKeyScope::ReadWatch,
            ApiKeyScope::ReadRead,
            ApiKeyScope::ReadListen,
            ApiKeyScope::WriteProgress,
            ApiKeyScope::Admin,
        ];
        let text = serde_json::to_string(&scopes);
        assert_eq!(
            text.ok().as_deref(),
            Some(r#"["read:watch","read:read","read:listen","write:progress","admin"]"#)
        );
        for scope in ApiKeyScope::all() {
            assert_eq!(ApiKeyScope::parse(scope.as_str()), Some(scope));
        }
    }

    #[test]
    fn roles_round_trip() {
        assert_eq!(AccountRole::parse("admin"), Some(AccountRole::Admin));
        assert_eq!(AccountRole::parse("member"), Some(AccountRole::Member));
        assert_eq!(AccountRole::parse("root"), None);
        assert_eq!(
            serde_json::to_string(&AccountRole::Admin).ok().as_deref(),
            Some("\"admin\"")
        );
    }
}
