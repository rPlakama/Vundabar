//! Persisted/account route rows, resolved route values, and runtime config.

use vundabar_ao3::TranslationSettings;
use vundabar_types::{TranslationProvider, TranslationRouteDto, TranslationSettingsDto};

use super::routing::{display_source_language, has_key_pair, normalized_target_fallback};

/// Persisted route row (ciphertext never leaves the server).
#[derive(Clone)]
pub struct RouteRow {
    pub account_id: Option<i64>,
    pub source_language: String,
    pub target_language: String,
    pub provider: TranslationProvider,
    pub endpoint: String,
    pub model: String,
    pub api_key_ciphertext: Option<Vec<u8>>,
    pub api_key_nonce: Option<Vec<u8>>,
    pub key_version: i64,
    pub enabled: bool,
    pub updated_at: i64,
}

impl RouteRow {
    #[must_use]
    pub fn has_api_key(&self) -> bool {
        has_key_pair(
            self.api_key_ciphertext.as_deref(),
            self.api_key_nonce.as_deref(),
        )
    }

    #[must_use]
    pub fn dto(&self) -> TranslationRouteDto {
        TranslationRouteDto {
            source_language: self.source_language.clone(),
            target_language: self.target_language.clone(),
            provider: self.provider,
            endpoint: self.endpoint.clone(),
            model: self.model.clone(),
            enabled: self.enabled,
            api_key_configured: self.has_api_key(),
            api_key: None,
            clear_api_key: None,
        }
    }
}

/// Raw account default row (`translation_prefs`).
#[derive(Clone)]
pub struct AccountDefaultRow {
    pub has_row: bool,
    pub provider: TranslationProvider,
    pub source_language: String,
    pub target_language: String,
    pub model: String,
    pub endpoint: String,
    pub api_key_ciphertext: Option<Vec<u8>>,
    pub api_key_nonce: Option<Vec<u8>>,
}

impl AccountDefaultRow {
    #[must_use]
    pub fn has_api_key(&self) -> bool {
        has_key_pair(
            self.api_key_ciphertext.as_deref(),
            self.api_key_nonce.as_deref(),
        )
    }

    pub(super) fn key_source(&self) -> KeySource {
        match (
            self.has_api_key(),
            &self.api_key_ciphertext,
            &self.api_key_nonce,
        ) {
            (true, Some(ct), Some(n)) => KeySource::AccountPrefs {
                provider: self.provider,
                endpoint: self.endpoint.clone(),
                ciphertext: ct.clone(),
                nonce: n.clone(),
            },
            _ => KeySource::None,
        }
    }
}

/// Server-level translation defaults from `server_settings.translation`.
#[derive(Clone)]
pub struct ServerDefaults {
    pub provider: TranslationProvider,
    pub source_language: String,
    pub target_language: String,
    pub model: String,
    pub endpoint: String,
}

impl ServerDefaults {
    #[must_use]
    pub fn from_dto(dto: &TranslationSettingsDto) -> Self {
        let target_language = if dto.default_target_language.trim().is_empty() {
            "en".to_owned()
        } else {
            normalized_target_fallback(&dto.default_target_language)
        };
        Self {
            provider: TranslationProvider::parse(&dto.default_provider)
                .unwrap_or(TranslationProvider::LibreTranslate),
            source_language: display_source_language(&dto.default_source_language),
            target_language,
            model: dto.default_model.trim().to_owned(),
            endpoint: dto.default_endpoint.trim().trim_end_matches('/').to_owned(),
        }
    }
}

/// Encrypted key source bound to its owning provider and endpoint authority.
#[derive(Clone)]
pub enum KeySource {
    None,
    Route {
        account_id: Option<i64>,
        source_language: String,
        target_language: String,
        provider: TranslationProvider,
        endpoint: String,
        ciphertext: Vec<u8>,
        nonce: Vec<u8>,
    },
    AccountPrefs {
        provider: TranslationProvider,
        endpoint: String,
        ciphertext: Vec<u8>,
        nonce: Vec<u8>,
    },
}

/// Resolved translation target for a job.
#[derive(Clone)]
pub struct ResolvedRoute {
    pub provider: TranslationProvider,
    pub endpoint: String,
    pub model: String,
    pub source_language: String,
    pub target_language: String,
    pub route_source: String,
    pub key_source: KeySource,
    pub config_fingerprint: String,
}

/// Resolved runtime settings and fingerprint for a job worker.
pub struct JobRuntimeConfig {
    pub settings: TranslationSettings,
    pub config_fingerprint: String,
    /// `0` for shared server-default routes; `account_id` for custom per-account routes.
    pub scope_account_id: i64,
}
