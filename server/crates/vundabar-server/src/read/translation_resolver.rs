//! Per-language translation routing rules (`translation_language_routes`),
//! 6-level deterministic fallback resolution, provider/authority key isolation,
//! and SHA-256 config fingerprinting.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use sqlx::Row;
use vundabar_ao3::translate::effective_model;
use vundabar_ao3::{
    SecretString, SessionKey, TranslationSettings, decrypt_text_aad, encrypt_text_aad,
};
use vundabar_metadata::read_providers::authority_of;
use vundabar_types::{
    TranslationProvider, TranslationRouteDto, TranslationSettingsDto, normalize_language_tag,
};

use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::read::catalog_queries::sha256_hex;

pub const MAX_ROUTES_PER_SCOPE: usize = 64;
pub const MAX_MODEL_CHARS: usize = 128;
pub const MAX_API_KEY_CHARS: usize = 4096;
pub const MAX_ENDPOINT_CHARS: usize = 512;
pub const ROUTE_KEY_VERSION: i64 = 2;

const ROUTE_COLS: &str = "account_id, source_language, target_language, provider, endpoint, model, api_key_ciphertext, api_key_nonce, key_version, enabled, updated_at";

fn has_key_pair(ct: Option<&[u8]>, nonce: Option<&[u8]>) -> bool {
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
        return Err(AppError::validation(format!("{field} must be an http(s) URL")));
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(AppError::validation(format!("{field} must be an http(s) URL")));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') || authority.contains('\\') {
        return Err(AppError::validation(format!("{field} must not include userinfo")));
    }
    if authority_of(t).is_none() {
        return Err(AppError::validation(format!("{field} must be a valid http(s) URL")));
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
    let probe = TranslationSettings::new(provider, &norm_ep, target_language)
        .with_model(model.trim());
    let eff_model = effective_model(&probe).trim().to_ascii_lowercase();
    let norm_src = normalize_language_tag(source_language, true).unwrap_or_else(|| "*".to_owned());
    let norm_tgt = normalized_target_fallback(target_language);
    let payload = format!("{}|{norm_ep}|{eff_model}|{norm_src}|{norm_tgt}", provider.as_str());
    sha256_hex(payload.as_bytes())
}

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
        has_key_pair(self.api_key_ciphertext.as_deref(), self.api_key_nonce.as_deref())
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
        has_key_pair(self.api_key_ciphertext.as_deref(), self.api_key_nonce.as_deref())
    }

    fn key_source(&self) -> KeySource {
        match (self.has_api_key(), &self.api_key_ciphertext, &self.api_key_nonce) {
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
}

fn route_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<RouteRow> {
    let raw_source: String = row.try_get("source_language")?;
    let raw_target: String = row.try_get("target_language")?;
    let raw_provider: String = row.try_get("provider")?;
    let endpoint: String = row.try_get("endpoint")?;
    let model: String = row.try_get("model")?;
    Ok(RouteRow {
        account_id: row.try_get("account_id")?,
        source_language: normalize_language_tag(&raw_source, true)
            .unwrap_or_else(|| "*".to_owned()),
        target_language: normalized_target_fallback(&raw_target),
        provider: TranslationProvider::parse(&raw_provider)
            .unwrap_or(TranslationProvider::LibreTranslate),
        endpoint: endpoint.trim().trim_end_matches('/').to_owned(),
        model: model.trim().to_owned(),
        api_key_ciphertext: row.try_get("api_key_ciphertext")?,
        api_key_nonce: row.try_get("api_key_nonce")?,
        key_version: row.try_get("key_version")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        updated_at: row.try_get("updated_at")?,
    })
}

async fn load_routes_conn(
    conn: &mut sqlx::SqliteConnection,
    account_id: Option<i64>,
) -> AppResult<Vec<RouteRow>> {
    let rows = match account_id {
        Some(id) => {
            let sql = format!("SELECT {ROUTE_COLS} FROM translation_language_routes WHERE account_id = ?1 ORDER BY target_language, source_language");
            sqlx::query(sqlx::AssertSqlSafe(sql)).bind(id).fetch_all(&mut *conn).await?
        }
        None => {
            let sql = format!("SELECT {ROUTE_COLS} FROM translation_language_routes WHERE account_id IS NULL ORDER BY target_language, source_language");
            sqlx::query(sqlx::AssertSqlSafe(sql)).fetch_all(&mut *conn).await?
        }
    };
    rows.iter().map(route_from_row).collect()
}

/// Load routing rules for one scope (`None` = server, `Some(id)` = account).
pub async fn load_routes(db: &Db, account_id: Option<i64>) -> AppResult<Vec<RouteRow>> {
    let mut conn = db.library().acquire().await?;
    load_routes_conn(&mut conn, account_id).await
}

/// Load public DTOs (never containing key material) for one scope.
pub async fn load_route_dtos(db: &Db, account_id: Option<i64>) -> AppResult<Vec<TranslationRouteDto>> {
    Ok(load_routes(db, account_id).await?.iter().map(RouteRow::dto).collect())
}

/// Batched load of `(server_routes, account_routes)` in a single SQLite query.
pub async fn load_server_and_account_routes(
    db: &Db,
    account_id: i64,
) -> AppResult<(Vec<RouteRow>, Vec<RouteRow>)> {
    let sql = format!("SELECT {ROUTE_COLS} FROM translation_language_routes WHERE account_id IS NULL OR account_id = ?1 ORDER BY target_language, source_language");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(account_id).fetch_all(db.library()).await?;
    let (mut server, mut account) = (Vec::new(), Vec::new());
    for row in &rows {
        let parsed = route_from_row(row)?;
        if parsed.account_id.is_some() { account.push(parsed); } else { server.push(parsed); }
    }
    Ok((server, account))
}

/// Load an account's `translation_prefs` row overlaid on server defaults.
pub async fn load_account_default(
    db: &Db,
    account_id: i64,
    server: &ServerDefaults,
) -> AppResult<AccountDefaultRow> {
    let row = sqlx::query(
        "SELECT provider, source_language, target_language, model, endpoint, api_key_ciphertext, api_key_nonce FROM translation_prefs WHERE account_id = ?1",
    )
    .bind(account_id)
    .fetch_optional(db.library())
    .await?;
    let Some(row) = row else {
        return Ok(AccountDefaultRow {
            has_row: false,
            provider: server.provider,
            source_language: server.source_language.clone(),
            target_language: server.target_language.clone(),
            model: server.model.clone(),
            endpoint: server.endpoint.clone(),
            api_key_ciphertext: None,
            api_key_nonce: None,
        });
    };
    let raw_provider: String = row.try_get("provider")?;
    let raw_source: String = row.try_get("source_language")?;
    let raw_target: String = row.try_get("target_language")?;
    let raw_model: String = row.try_get("model")?;
    let raw_ep: String = row.try_get("endpoint")?;
    Ok(AccountDefaultRow {
        has_row: true,
        provider: TranslationProvider::parse(&raw_provider).unwrap_or(server.provider),
        source_language: if raw_source.trim().is_empty() {
            server.source_language.clone()
        } else {
            display_source_language(&raw_source)
        },
        target_language: if raw_target.trim().is_empty() {
            server.target_language.clone()
        } else {
            normalized_target_fallback(&raw_target)
        },
        model: raw_model.trim().to_owned(),
        endpoint: if raw_ep.trim().is_empty() {
            server.endpoint.clone()
        } else {
            raw_ep.trim().trim_end_matches('/').to_owned()
        },
        api_key_ciphertext: row.try_get("api_key_ciphertext")?,
        api_key_nonce: row.try_get("api_key_nonce")?,
    })
}

struct ValidatedRoute {
    source: String,
    target: String,
    provider: TranslationProvider,
    endpoint: String,
    model: String,
    enabled: bool,
    new_key: Option<String>,
    clear_key: bool,
}

fn validate_incoming_routes(incoming: &[TranslationRouteDto]) -> AppResult<Vec<ValidatedRoute>> {
    if incoming.len() > MAX_ROUTES_PER_SCOPE {
        return Err(AppError::validation(format!(
            "at most {MAX_ROUTES_PER_SCOPE} language routing rules are allowed"
        )));
    }
    let mut seen = HashSet::with_capacity(incoming.len());
    let mut out = Vec::with_capacity(incoming.len());
    for (idx, entry) in incoming.iter().enumerate() {
        let label = format!("language_routes[{idx}]");
        let src_raw = if entry.source_language.trim().is_empty() { "*" } else { entry.source_language.trim() };
        let source = normalize_language_tag(src_raw, true)
            .ok_or_else(|| AppError::validation(format!("{label}.source_language must be a valid BCP-47 tag or *")))?;
        let target = normalize_language_tag(&entry.target_language, false)
            .ok_or_else(|| AppError::validation(format!("{label}.target_language must be a valid BCP-47 tag")))?;
        if !seen.insert((source.clone(), target.clone())) {
            return Err(AppError::validation(format!("duplicate translation route for {source} -> {target}")));
        }
        let endpoint = validate_endpoint(&entry.endpoint, &format!("{label}.endpoint"), true)?;
        let model = validate_model(&entry.model, &format!("{label}.model"))?;
        let clear_key = entry.clear_api_key == Some(true);
        let new_key = if clear_key {
            None
        } else if let Some(raw) = entry.api_key.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(validate_api_key(raw, &format!("{label}.api_key"))?)
        } else {
            None
        };
        if new_key.is_some() && endpoint.is_empty() {
            return Err(AppError::validation(
                "endpoint is required when setting a route API key",
            ));
        }
        out.push(ValidatedRoute { source, target, provider: entry.provider, endpoint, model, enabled: entry.enabled, new_key, clear_key });
    }
    Ok(out)
}

/// Validate and merge-preserving replace all routing rules inside an existing transaction.
pub async fn replace_routes_tx(
    conn: &mut sqlx::SqliteConnection,
    data_dir: &Path,
    account_id: Option<i64>,
    incoming: &[TranslationRouteDto],
) -> AppResult<()> {
    let validated = validate_incoming_routes(incoming)?;
    let mut existing: HashMap<(String, String), RouteRow> = load_routes_conn(&mut *conn, account_id)
        .await?
        .into_iter()
        .map(|row| ((row.source_language.clone(), row.target_language.clone()), row))
        .collect();
    for route in &validated {
        let pair_key = (route.source.clone(), route.target.clone());
        if !route.clear_key
            && route.new_key.is_none()
            && route.endpoint.is_empty()
            && existing.get(&pair_key).is_some_and(|prev| {
                prev.has_api_key() && prev.provider == route.provider && prev.endpoint.is_empty()
            })
        {
            return Err(AppError::validation(
                "endpoint is required when setting a route API key",
            ));
        }
    }
    let to_encrypt: Vec<(usize, String, String)> = validated
        .iter()
        .enumerate()
        .filter_map(|(i, r)| Some((i, r.new_key.clone()?, route_key_aad(account_id, &r.source, &r.target))))
        .collect();
    let mut encrypted_map: HashMap<usize, (Vec<u8>, Vec<u8>)> = HashMap::new();
    if !to_encrypt.is_empty() {
        let dir = data_dir.to_path_buf();
        let results = tokio::task::spawn_blocking(move || {
            let key = SessionKey::load_or_create(&dir)?;
            let mut out = Vec::with_capacity(to_encrypt.len());
            for (idx, plaintext, aad) in to_encrypt {
                let enc = encrypt_text_aad(&key, &plaintext, aad.as_bytes())?;
                out.push((idx, enc.ciphertext, enc.nonce));
            }
            Ok::<_, vundabar_ao3::SecretError>(out)
        })
        .await
        .map_err(|_| AppError::internal("route secret encryption task failed"))?
        .map_err(|_| AppError::internal("route secret encryption failed"))?;
        for (idx, ct, nonce) in results {
            encrypted_map.insert(idx, (ct, nonce));
        }
    }
    let now = now_ms();
    match account_id {
        Some(id) => {
            sqlx::query("DELETE FROM translation_language_routes WHERE account_id = ?1")
                .bind(id).execute(&mut *conn).await?;
        }
        None => {
            sqlx::query("DELETE FROM translation_language_routes WHERE account_id IS NULL")
                .execute(&mut *conn).await?;
        }
    }
    for (idx, route) in validated.iter().enumerate() {
        let pair_key = (route.source.clone(), route.target.clone());
        let (ct, nonce, ver) = if route.clear_key {
            (None, None, ROUTE_KEY_VERSION)
        } else if let Some((c, n)) = encrypted_map.remove(&idx) {
            (Some(c), Some(n), ROUTE_KEY_VERSION)
        } else if let Some(prev) = existing.remove(&pair_key)
            && prev.has_api_key()
            && prev.provider == route.provider
            && same_authority(&prev.endpoint, &route.endpoint)
        {
            (prev.api_key_ciphertext, prev.api_key_nonce, prev.key_version)
        } else {
            (None, None, ROUTE_KEY_VERSION)
        };
        sqlx::query(
            "INSERT INTO translation_language_routes (account_id, source_language, target_language, provider, endpoint, model, api_key_ciphertext, api_key_nonce, key_version, enabled, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )
        .bind(account_id).bind(&route.source).bind(&route.target)
        .bind(route.provider.as_str()).bind(&route.endpoint).bind(&route.model)
        .bind(&ct).bind(&nonce).bind(ver).bind(i64::from(route.enabled)).bind(now)
        .execute(&mut *conn).await?;
    }
    Ok(())
}

/// Validate and merge-preserving replace all routing rules for a scope.
pub async fn replace_routes(
    db: &Db,
    data_dir: &Path,
    account_id: Option<i64>,
    incoming: &[TranslationRouteDto],
) -> AppResult<Vec<TranslationRouteDto>> {
    let mut tx = db.library().begin().await?;
    replace_routes_tx(&mut tx, data_dir, account_id, incoming).await?;
    tx.commit().await?;
    db.bump_write_epoch();
    load_route_dtos(db, account_id).await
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
                if let Some(r) = routes.iter().find(|r| r.enabled && r.source_language == *src && r.target_language == *tgt) {
                    return Some(r);
                }
            }
        } else if let Some(r) = routes.iter().find(|r| r.enabled && r.source_language == "*" && r.target_language == *tgt) {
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
    let source_display = requested_source.map(str::trim).filter(|v| !v.is_empty()).map_or_else(
        || display_source_language(if account.has_row { &account.source_language } else { &server.source_language }),
        display_source_language,
    );
    let target_norm = requested_target.map(str::trim).filter(|v| !v.is_empty()).map_or_else(
        || normalized_target_fallback(if account.has_row { &account.target_language } else { &server.target_language }),
        normalized_target_fallback,
    );
    let src_tag = normalize_language_tag(&source_display, true).unwrap_or_else(|| "*".to_owned());
    let src_fb = if src_tag == "*" { Vec::new() } else { language_fallbacks(&src_tag) };
    let tgt_fb = language_fallbacks(&target_norm);

    let matched = (!src_fb.is_empty()).then(|| match_routes(account_routes, &src_fb, &tgt_fb, true)).flatten()
        .map(|r| ("account_pair", r))
        .or_else(|| match_routes(account_routes, &src_fb, &tgt_fb, false).map(|r| ("account_target", r)))
        .or_else(|| (!src_fb.is_empty()).then(|| match_routes(server_routes, &src_fb, &tgt_fb, true)).flatten().map(|r| ("server_pair", r)))
        .or_else(|| match_routes(server_routes, &src_fb, &tgt_fb, false).map(|r| ("server_target", r)));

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
            ("account_default".to_owned(), account.provider, account.endpoint.clone(), account.model.clone(), account.key_source())
        } else {
            ("server_default".to_owned(), server.provider, server.endpoint.clone(), server.model.clone(), KeySource::None)
        };

    if let Some(req_p) = provider_override && req_p != provider {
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

    let config_fingerprint = compute_config_fingerprint(provider, &endpoint, &model, &source_display, &target_norm);
    ResolvedRoute { provider, endpoint, model, source_language: source_display, target_language: target_norm, route_source, key_source, config_fingerprint }
}

/// True when `source` matches the exact provider and endpoint authority of a snapshot.
#[must_use]
pub fn key_source_matches_snapshot(source: &KeySource, provider: TranslationProvider, endpoint: &str) -> bool {
    match source {
        KeySource::None => false,
        KeySource::Route { provider: op, endpoint: oe, .. }
        | KeySource::AccountPrefs { provider: op, endpoint: oe, .. } => {
            *op == provider && same_authority(oe, endpoint)
        }
    }
}

/// Resolve runtime endpoint, model, fingerprint and isolated API key for a job.
#[allow(clippy::too_many_arguments, reason = "maps persisted translation_jobs snapshot columns directly")]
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
        &server_defaults, &account_default, &server_routes, &account_routes,
        Some(&source_lang), Some(&target_lang), Some(provider),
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
        (candidate.endpoint, candidate.model, candidate.config_fingerprint, key)
    };
    Ok(JobRuntimeConfig {
        settings: TranslationSettings {
            provider, endpoint, model, source_language: source_lang, target_language: target_lang,
            api_key, chunk_chars: vundabar_ao3::translate::DEFAULT_CHUNK_CHARS,
        },
        config_fingerprint,
    })
}

/// Decrypt a validated [`KeySource`] on the blocking pool (never logs plaintext).
pub async fn decrypt_key_source(data_dir: &Path, source: &KeySource) -> Option<SecretString> {
    let (ct, n, aad) = match source {
        KeySource::None => return None,
        KeySource::Route { account_id, source_language, target_language, ciphertext, nonce, .. } => {
            (ciphertext, nonce, Some(route_key_aad(*account_id, source_language, target_language)))
        }
        KeySource::AccountPrefs { ciphertext, nonce, .. } => (ciphertext, nonce, None),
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

#[cfg(test)]
#[path = "translation_resolver_tests.rs"]
mod tests;
