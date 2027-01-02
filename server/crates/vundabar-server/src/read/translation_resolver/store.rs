//! SQLite persistence for routing rules and account defaults.

use std::collections::HashMap;
use std::path::Path;

use sqlx::Row;
use vundabar_ao3::{SessionKey, encrypt_text_aad};
use vundabar_types::{TranslationProvider, TranslationRouteDto, normalize_language_tag};

use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};

use super::routing::{
    display_source_language, normalized_target_fallback, route_key_aad, same_authority,
    validate_incoming_routes,
};
use super::{AccountDefaultRow, ROUTE_KEY_VERSION, RouteRow, ServerDefaults};

const ROUTE_COLS: &str = "account_id, source_language, target_language, provider, endpoint, model, api_key_ciphertext, api_key_nonce, key_version, enabled, updated_at";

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
            let sql = format!(
                "SELECT {ROUTE_COLS} FROM translation_language_routes WHERE account_id = ?1 ORDER BY target_language, source_language"
            );
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(id)
                .fetch_all(&mut *conn)
                .await?
        }
        None => {
            let sql = format!(
                "SELECT {ROUTE_COLS} FROM translation_language_routes WHERE account_id IS NULL ORDER BY target_language, source_language"
            );
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .fetch_all(&mut *conn)
                .await?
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
pub async fn load_route_dtos(
    db: &Db,
    account_id: Option<i64>,
) -> AppResult<Vec<TranslationRouteDto>> {
    Ok(load_routes(db, account_id)
        .await?
        .iter()
        .map(RouteRow::dto)
        .collect())
}

/// Batched load of `(server_routes, account_routes)` in a single SQLite query.
pub async fn load_server_and_account_routes(
    db: &Db,
    account_id: i64,
) -> AppResult<(Vec<RouteRow>, Vec<RouteRow>)> {
    let sql = format!(
        "SELECT {ROUTE_COLS} FROM translation_language_routes WHERE account_id IS NULL OR account_id = ?1 ORDER BY target_language, source_language"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .fetch_all(db.library())
        .await?;
    let (mut server, mut account) = (Vec::new(), Vec::new());
    for row in &rows {
        let parsed = route_from_row(row)?;
        if parsed.account_id.is_some() {
            account.push(parsed);
        } else {
            server.push(parsed);
        }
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

/// Validate and merge-preserving replace all routing rules inside an existing transaction.
pub async fn replace_routes_tx(
    conn: &mut sqlx::SqliteConnection,
    data_dir: &Path,
    account_id: Option<i64>,
    incoming: &[TranslationRouteDto],
) -> AppResult<()> {
    let validated = validate_incoming_routes(incoming)?;
    let mut existing: HashMap<(String, String), RouteRow> =
        load_routes_conn(&mut *conn, account_id)
            .await?
            .into_iter()
            .map(|row| {
                (
                    (row.source_language.clone(), row.target_language.clone()),
                    row,
                )
            })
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
        .filter_map(|(i, r)| {
            Some((
                i,
                r.new_key.clone()?,
                route_key_aad(account_id, &r.source, &r.target),
            ))
        })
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
                .bind(id)
                .execute(&mut *conn)
                .await?;
        }
        None => {
            sqlx::query("DELETE FROM translation_language_routes WHERE account_id IS NULL")
                .execute(&mut *conn)
                .await?;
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
            (
                prev.api_key_ciphertext,
                prev.api_key_nonce,
                prev.key_version,
            )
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
