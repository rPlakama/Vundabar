//! Job runtime resolution: snapshot fallback, config fingerprinting, and
//! isolated API-key decryption on the blocking pool.

use std::path::Path;

use vundabar_ao3::{SecretString, SessionKey, TranslationSettings, decrypt_text_aad};
use vundabar_types::{TranslationProvider, TranslationSettingsDto};

use crate::db::Db;
use crate::error::AppResult;

use super::routing::{
    compute_config_fingerprint, display_source_language, key_source_matches_snapshot,
    normalized_target_fallback, resolve_translation_route, route_key_aad,
};
use super::store::{load_account_default, load_server_and_account_routes};
use super::{JobRuntimeConfig, KeySource, ServerDefaults};

/// Resolve runtime endpoint, model, fingerprint and isolated API key for a job.
#[allow(
    clippy::too_many_arguments,
    reason = "maps persisted translation_jobs snapshot columns directly"
)]
pub async fn resolve_job_runtime(
    db: &Db,
    data_dir: &Path,
    server_dto: &TranslationSettingsDto,
    account_id: i64,
    provider: TranslationProvider,
    raw_source: &str,
    raw_target: &str,
    snap_endpoint: &str,
    snap_model: &str,
    snap_fingerprint: &str,
) -> AppResult<JobRuntimeConfig> {
    let server_defaults = ServerDefaults::from_dto(server_dto);
    let account_default = load_account_default(db, account_id, &server_defaults).await?;
    let (server_routes, account_routes) = load_server_and_account_routes(db, account_id).await?;
    let source_lang = display_source_language(raw_source);
    let target_lang = normalized_target_fallback(raw_target);
    let candidate = resolve_translation_route(
        &server_defaults,
        &account_default,
        &server_routes,
        &account_routes,
        Some(&source_lang),
        Some(&target_lang),
        Some(provider),
    );
    let (endpoint, model, config_fingerprint, api_key) = if !snap_endpoint.trim().is_empty() {
        let ep = snap_endpoint.trim().trim_end_matches('/').to_owned();
        let mdl = snap_model.trim().to_owned();
        let fp = if snap_fingerprint.trim().is_empty() {
            compute_config_fingerprint(provider, &ep, &mdl, &source_lang, &target_lang)
        } else {
            snap_fingerprint.to_owned()
        };
        let key = if key_source_matches_snapshot(&candidate.key_source, provider, &ep) {
            decrypt_key_source(data_dir, &candidate.key_source).await
        } else {
            None
        };
        (ep, mdl, fp, key)
    } else {
        let key = decrypt_key_source(data_dir, &candidate.key_source).await;
        (
            candidate.endpoint,
            candidate.model,
            candidate.config_fingerprint,
            key,
        )
    };
    let scope_account_id = match candidate.route_source.as_str() {
        "server_pair" | "server_target" | "server_default" => 0,
        _ => account_id,
    };
    Ok(JobRuntimeConfig {
        settings: TranslationSettings {
            provider,
            endpoint,
            model,
            source_language: source_lang,
            target_language: target_lang,
            api_key,
            chunk_chars: vundabar_ao3::translate::DEFAULT_CHUNK_CHARS,
        },
        config_fingerprint,
        scope_account_id,
    })
}

/// Decrypt a validated [`KeySource`] on the blocking pool (never logs plaintext).
pub async fn decrypt_key_source(data_dir: &Path, source: &KeySource) -> Option<SecretString> {
    let (ct, n, aad) = match source {
        KeySource::None => return None,
        KeySource::Route {
            account_id,
            source_language,
            target_language,
            ciphertext,
            nonce,
            ..
        } => (
            ciphertext,
            nonce,
            Some(route_key_aad(*account_id, source_language, target_language)),
        ),
        KeySource::AccountPrefs {
            ciphertext, nonce, ..
        } => (ciphertext, nonce, None),
    };
    if ct.is_empty() || n.is_empty() {
        return None;
    }
    let dir = data_dir.to_path_buf();
    let (ct_buf, n_buf) = (ct.clone(), n.clone());
    let joined = tokio::task::spawn_blocking(move || {
        let key = SessionKey::load_or_create(&dir).ok()?;
        match aad {
            Some(a) => decrypt_text_aad(&key, &ct_buf, &n_buf, a.as_bytes()).ok(),
            None => vundabar_ao3::decrypt_text(&key, &ct_buf, &n_buf).ok(),
        }
    })
    .await;
    match joined {
        Ok(Some(secret)) if !secret.is_empty() => Some(secret),
        _ => None,
    }
}
