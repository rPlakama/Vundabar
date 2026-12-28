//! Auth, bootstrap setup, account security, sessions, and API key HTTP endpoints.

use reqwest::Method;
use vundabar_types::{
    ApiKeyDto, ApiKeyScope, AuthMeResponse, AuthStatusResponse, ChangePasswordRequest,
    CreateApiKeyRequest, CreatedApiKeyResponse, OkResponse, SessionDto, SetupRequest,
    SignOutAllResponse,
};

use crate::client::{ApiClientError, VundabarClient};
use crate::secret::SecretString;

impl VundabarClient {
    /// `GET /api/v1/auth/status` (unauthenticated bootstrap check).
    pub async fn auth_status(&self) -> Result<AuthStatusResponse, ApiClientError> {
        self.get_json("/api/v1/auth/status", true).await
    }

    /// `POST /api/v1/auth/setup` — first-run admin bootstrap.
    pub async fn auth_setup(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(AuthMeResponse, SecretString), ApiClientError> {
        let body = SetupRequest {
            username: username.to_owned(),
            password: password.to_owned(),
        };
        self.post_session_auth("/api/v1/auth/setup", &body).await
    }

    /// `POST /api/v1/auth/password`
    pub async fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            "/api/v1/auth/password",
            &ChangePasswordRequest {
                current_password: current_password.to_owned(),
                new_password: new_password.to_owned(),
            },
        )
        .await
    }

    /// `POST /api/v1/auth/sign-out-all`
    pub async fn sign_out_all(&self) -> Result<SignOutAllResponse, ApiClientError> {
        self.request_json(
            Method::POST,
            "/api/v1/auth/sign-out-all",
            true,
            Option::<&()>::None,
        )
        .await
    }

    /// `GET /api/v1/auth/sessions`
    pub async fn list_sessions(&self) -> Result<Vec<SessionDto>, ApiClientError> {
        self.get_json("/api/v1/auth/sessions", true).await
    }

    /// `DELETE /api/v1/auth/sessions/{id}`
    pub async fn revoke_session(&self, session_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/auth/sessions/{session_id}"))
            .await
    }

    /// `GET /api/v1/auth/api-keys`
    pub async fn list_api_keys(&self) -> Result<Vec<ApiKeyDto>, ApiClientError> {
        self.get_json("/api/v1/auth/api-keys", true).await
    }

    /// `POST /api/v1/auth/api-keys`
    pub async fn create_api_key(
        &self,
        name: &str,
        scopes: Vec<ApiKeyScope>,
        allow_external: bool,
    ) -> Result<CreatedApiKeyResponse, ApiClientError> {
        self.post_json(
            "/api/v1/auth/api-keys",
            &CreateApiKeyRequest {
                name: name.to_owned(),
                scopes,
                allow_external,
            },
        )
        .await
    }

    /// `DELETE /api/v1/auth/api-keys/{id}`
    pub async fn revoke_api_key(&self, key_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/auth/api-keys/{key_id}"))
            .await
    }
}
