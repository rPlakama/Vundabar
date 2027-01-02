//! Pure routing policy: language normalization, endpoint and API-key
//! validation, config fingerprinting, 6-level fallback resolution, and
//! provider/authority key-snapshot matching.

use std::collections::HashSet;

use vundabar_ao3::TranslationSettings;
use vundabar_ao3::translate::effective_model;
use vundabar_metadata::read_providers::authority_of;
use vundabar_types::{TranslationProvider, TranslationRouteDto, normalize_language_tag};

use crate::error::{AppError, AppResult};
use crate::read::catalog_queries::sha256_hex;

use super::{
    AccountDefaultRow, KeySource, MAX_API_KEY_CHARS, MAX_ENDPOINT_CHARS, MAX_MODEL_CHARS,
    MAX_ROUTES_PER_SCOPE, ResolvedRoute, RouteRow, ServerDefaults,
};

pub(super) fn has_key_pair(ct: Option<&[u8]>, nonce: Option<&[u8]>) -> bool {
    ct.is_some_and(|b| !b.is_empty()) && nonce.is_some_and(|b| !b.is_empty())
}

/// AAD binding a route's encrypted API key to its scope and normalized pair.
#[must_use]
pub fn route_key_aad(account_id: Option<i64>, source: &str, target: &str) -> String {
    match account_id {
        Some(id) => format!("vundabar/translation-route/account:{id}/{source}->{target}"),
        None => format!("vundabar/translation-route/server/{source}->{target}"),
    }
}

/// Normalize source language for provider calls (`*`/empty/`auto` -> `"auto"`).
#[must_use]
pub fn display_source_language(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() || t == "*" || t.eq_ignore_ascii_case("auto") {
        return "auto".to_owned();
    }
    normalize_language_tag(t, true)
        .map(|tag| if tag == "*" { "auto".to_owned() } else { tag })
        .unwrap_or_else(|| "auto".to_owned())
}

/// Normalize target language to lowercase BCP-47 (never `*` or `auto`).
#[must_use]
pub fn normalized_target_fallback(raw: &str) -> String {
    normalize_language_tag(raw, false)
        .unwrap_or_else(|| raw.trim().to_ascii_lowercase().replace('_', "-"))
}

/// BCP-47 fallback chain: `"zh-hant-tw"` -> `["zh-hant-tw", "zh-hant", "zh"]`.
#[must_use]
pub fn language_fallbacks(tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = tag;
    while !cur.is_empty() {
        out.push(cur.to_owned());
        match cur.rsplit_once('-') {
            Some((prefix, _)) => cur = prefix,
            None => break,
        }
    }
    out
}

/// Return `true` only when both URLs parse to the exact same `host:port`.
#[must_use]
pub fn same_authority(a: &str, b: &str) -> bool {
    matches!((authority_of(a), authority_of(b)), (Some(x), Some(y)) if x == y)
}

/// Validate an `http(s)` endpoint URL and reject embedded userinfo.
pub fn validate_endpoint(raw: &str, field: &str, allow_empty: bool) -> AppResult<String> {
    let t = raw.trim();
    if t.is_empty() {
        return if allow_empty {
            Ok(String::new())
        } else {
            Err(AppError::validation(format!("{field} is required")))
        };
    }
    if t.chars().count() > MAX_ENDPOINT_CHARS || t.chars().any(char::is_control) {
        return Err(AppError::validation(format!("{field} is invalid")));
    }
    let Some((scheme, rest)) = t.split_once("://") else {
        return Err(AppError::validation(format!(
            "{field} must be an http(s) URL"
        )));
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(AppError::validation(format!(
            "{field} must be an http(s) URL"
        )));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') || authority.contains('\\') {
        return Err(AppError::validation(format!(
            "{field} must not include userinfo"
        )));
    }
    if authority_of(t).is_none() {
        return Err(AppError::validation(format!(
            "{field} must be a valid http(s) URL"
        )));
    }
    Ok(t.trim_end_matches('/').to_owned())
}

/// Validate a model identifier string.
pub fn validate_model(raw: &str, field: &str) -> AppResult<String> {
    let t = raw.trim();
    if t.chars().count() > MAX_MODEL_CHARS || t.chars().any(char::is_control) {
        return Err(AppError::validation(format!(
            "{field} must be at most {MAX_MODEL_CHARS} printable characters"
        )));
    }
    Ok(t.to_owned())
}

/// Validate a non-empty API key string.
pub fn validate_api_key(raw: &str, field: &str) -> AppResult<String> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > MAX_API_KEY_CHARS || t.chars().any(char::is_control) {
        return Err(AppError::validation(format!("{field} is invalid")));
    }
    Ok(t.to_owned())
}

/// SHA-256 fingerprint over `provider|endpoint|effective_model|source|target`.
#[must_use]
pub fn compute_config_fingerprint(
    provider: TranslationProvider,
    endpoint: &str,
    model: &str,
    source_language: &str,
    target_language: &str,
) -> String {
    let norm_ep = endpoint.trim().trim_end_matches('/').to_ascii_lowercase();
    let probe =
        TranslationSettings::new(provider, &norm_ep, target_language).with_model(model.trim());
    let eff_model = effective_model(&probe).trim().to_ascii_lowercase();
    let norm_src = normalize_language_tag(source_language, true).unwrap_or_else(|| "*".to_owned());
    let norm_tgt = normalized_target_fallback(target_language);
    let payload = format!(
        "{}|{norm_ep}|{eff_model}|{norm_src}|{norm_tgt}",
        provider.as_str()
    );
    sha256_hex(payload.as_bytes())
}

pub(super) struct ValidatedRoute {
    pub(super) source: String,
    pub(super) target: String,
    pub(super) provider: TranslationProvider,
    pub(super) endpoint: String,
    pub(super) model: String,
    pub(super) enabled: bool,
    pub(super) new_key: Option<String>,
    pub(super) clear_key: bool,
}

pub(super) fn validate_incoming_routes(
    incoming: &[TranslationRouteDto],
) -> AppResult<Vec<ValidatedRoute>> {
    if incoming.len() > MAX_ROUTES_PER_SCOPE {
        return Err(AppError::validation(format!(
            "at most {MAX_ROUTES_PER_SCOPE} language routing rules are allowed"
        )));
    }
    let mut seen = HashSet::with_capacity(incoming.len());
    let mut out = Vec::with_capacity(incoming.len());
    for (idx, entry) in incoming.iter().enumerate() {
        let label = format!("language_routes[{idx}]");
        let src_raw = if entry.source_language.trim().is_empty() {
            "*"
        } else {
            entry.source_language.trim()
        };
        let source = normalize_language_tag(src_raw, true).ok_or_else(|| {
            AppError::validation(format!(
                "{label}.source_language must be a valid BCP-47 tag or *"
            ))
        })?;
        let target = normalize_language_tag(&entry.target_language, false).ok_or_else(|| {
            AppError::validation(format!(
                "{label}.target_language must be a valid BCP-47 tag"
            ))
        })?;
        if !seen.insert((source.clone(), target.clone())) {
            return Err(AppError::validation(format!(
                "duplicate translation route for {source} -> {target}"
            )));
        }
        let endpoint = validate_endpoint(&entry.endpoint, &format!("{label}.endpoint"), true)?;
        let model = validate_model(&entry.model, &format!("{label}.model"))?;
        let clear_key = entry.clear_api_key == Some(true);
        let new_key = if clear_key {
            None
        } else if let Some(raw) = entry
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(validate_api_key(raw, &format!("{label}.api_key"))?)
        } else {
            None
        };
        if new_key.is_some() && endpoint.is_empty() {
            return Err(AppError::validation(
                "endpoint is required when setting a route API key",
            ));
        }
        out.push(ValidatedRoute {
            source,
            target,
            provider: entry.provider,
            endpoint,
            model,
            enabled: entry.enabled,
            new_key,
            clear_key,
        });
    }
    Ok(out)
}

fn match_routes<'a>(
    routes: &'a [RouteRow],
    src_fb: &[String],
    tgt_fb: &[String],
    pair_only: bool,
) -> Option<&'a RouteRow> {
    for tgt in tgt_fb {
        if pair_only {
            for src in src_fb {
                if let Some(r) = routes
                    .iter()
                    .find(|r| r.enabled && r.source_language == *src && r.target_language == *tgt)
                {
                    return Some(r);
                }
            }
        } else if let Some(r) = routes
            .iter()
            .find(|r| r.enabled && r.source_language == "*" && r.target_language == *tgt)
        {
            return Some(r);
        }
    }
    None
}

/// 6-level deterministic fallback:
/// `account_pair > account_target > server_pair > server_target > account_default > server_default`.
#[must_use]
pub fn resolve_translation_route(
    server: &ServerDefaults,
    account: &AccountDefaultRow,
    server_routes: &[RouteRow],
    account_routes: &[RouteRow],
    requested_source: Option<&str>,
    requested_target: Option<&str>,
    provider_override: Option<TranslationProvider>,
) -> ResolvedRoute {
    let source_display = requested_source
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map_or_else(
            || {
                display_source_language(if account.has_row {
                    &account.source_language
                } else {
                    &server.source_language
                })
            },
            display_source_language,
        );
    let target_norm = requested_target
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map_or_else(
            || {
                normalized_target_fallback(if account.has_row {
                    &account.target_language
                } else {
                    &server.target_language
                })
            },
            normalized_target_fallback,
        );
    let src_tag = normalize_language_tag(&source_display, true).unwrap_or_else(|| "*".to_owned());
    let src_fb = if src_tag == "*" {
        Vec::new()
    } else {
        language_fallbacks(&src_tag)
    };
    let tgt_fb = language_fallbacks(&target_norm);

    let matched = (!src_fb.is_empty())
        .then(|| match_routes(account_routes, &src_fb, &tgt_fb, true))
        .flatten()
        .map(|r| ("account_pair", r))
        .or_else(|| {
            match_routes(account_routes, &src_fb, &tgt_fb, false).map(|r| ("account_target", r))
        })
        .or_else(|| {
            (!src_fb.is_empty())
                .then(|| match_routes(server_routes, &src_fb, &tgt_fb, true))
                .flatten()
                .map(|r| ("server_pair", r))
        })
        .or_else(|| {
            match_routes(server_routes, &src_fb, &tgt_fb, false).map(|r| ("server_target", r))
        });

    let (mut route_source, mut provider, mut endpoint, mut model, mut key_source) =
        if let Some((kind, r)) = matched {
            let eff_ep = if !r.endpoint.is_empty() {
                r.endpoint.clone()
            } else if account.provider == r.provider && !account.endpoint.is_empty() {
                account.endpoint.clone()
            } else if server.provider == r.provider {
                server.endpoint.clone()
            } else {
                String::new()
            };
            let eff_model = if !r.model.is_empty() {
                r.model.clone()
            } else if account.provider == r.provider {
                account.model.clone()
            } else if server.provider == r.provider {
                server.model.clone()
            } else {
                String::new()
            };
            let ks = match (r.has_api_key(), &r.api_key_ciphertext, &r.api_key_nonce) {
                (true, Some(ct), Some(n)) => KeySource::Route {
                    account_id: r.account_id,
                    source_language: r.source_language.clone(),
                    target_language: r.target_language.clone(),
                    provider: r.provider,
                    endpoint: eff_ep.clone(),
                    ciphertext: ct.clone(),
                    nonce: n.clone(),
                },
                _ if r.account_id.is_some()
                    && account.provider == r.provider
                    && same_authority(&account.endpoint, &eff_ep) =>
                {
                    account.key_source()
                }
                _ => KeySource::None,
            };
            (kind.to_owned(), r.provider, eff_ep, eff_model, ks)
        } else if account.has_row {
            (
                "account_default".to_owned(),
                account.provider,
                account.endpoint.clone(),
                account.model.clone(),
                account.key_source(),
            )
        } else {
            (
                "server_default".to_owned(),
                server.provider,
                server.endpoint.clone(),
                server.model.clone(),
                KeySource::None,
            )
        };

    if let Some(req_p) = provider_override
        && req_p != provider
    {
        route_source = "override".to_owned();
        provider = req_p;
        if account.has_row && account.provider == req_p {
            endpoint = account.endpoint.clone();
            model = account.model.clone();
            key_source = account.key_source();
        } else if server.provider == req_p {
            endpoint = server.endpoint.clone();
            model = server.model.clone();
            key_source = KeySource::None;
        } else {
            endpoint = String::new();
            model = String::new();
            key_source = KeySource::None;
        }
    }

    let config_fingerprint =
        compute_config_fingerprint(provider, &endpoint, &model, &source_display, &target_norm);
    ResolvedRoute {
        provider,
        endpoint,
        model,
        source_language: source_display,
        target_language: target_norm,
        route_source,
        key_source,
        config_fingerprint,
    }
}

/// True when `source` matches the exact provider and endpoint authority of a snapshot.
#[must_use]
pub fn key_source_matches_snapshot(
    source: &KeySource,
    provider: TranslationProvider,
    endpoint: &str,
) -> bool {
    match source {
        KeySource::None => false,
        KeySource::Route {
            provider: op,
            endpoint: oe,
            ..
        }
        | KeySource::AccountPrefs {
            provider: op,
            endpoint: oe,
            ..
        } => *op == provider && same_authority(oe, endpoint),
    }
}
