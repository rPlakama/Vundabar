//! Server settings store (`server_settings` key/value JSON rows) with defaults
//! derived from `Config` for runtime-editable values (branding, metadata
//! providers, translation/AO3 defaults, search budget, backup retention).

use serde_json::{Value, json};
use sqlx::Row;
use vundabar_types::{
    Ao3SettingsDto, BrandingDto, MetadataProviderConfigDto, MetadataProviderId, ServerSettingsDto,
    ServerSettingsUpdate, TranslationProvider, TranslationSettingsDto, normalize_language_tag,
};

use crate::config::Config;
use crate::db::{Db, now_ms};
use crate::error::{AppError, AppResult};
use crate::read::translation_resolver::{
    load_route_dtos, replace_routes, validate_endpoint, validate_model,
};

/// Settings keys stored in `server_settings`.
pub const KEY_BRANDING: &str = "branding";
pub const KEY_SEARCH_BUDGET: &str = "search_index_budget_mib";
pub const KEY_HW_TRANSCODE: &str = "hw_transcode";
pub const KEY_METADATA_PROVIDERS: &str = "metadata_providers";
pub const KEY_TRANSLATION: &str = "translation";
pub const KEY_AO3: &str = "ao3";
pub const KEY_BACKUP_RETENTION: &str = "backup_retention";

/// Default server branding.
#[must_use]
pub fn default_branding() -> BrandingDto {
    BrandingDto {
        title: "Vundabar".to_owned(),
        tagline: "Watch, Read & Listen".to_owned(),
        accent: None,
    }
}

/// Default external-metadata provider catalogue: every provider starts disabled
/// with its public base URL. Covers Watch (films, series, anime), Read (manga,
/// comic, novel, book) and Listen (music) spaces.
#[must_use]
pub fn default_metadata_providers() -> Vec<MetadataProviderConfigDto> {
    vec![
        provider(
            MetadataProviderId::Tmdb,
            "TMDB",
            "https://api.themoviedb.org/3",
            &["films", "series", "anime"],
        ),
        provider(
            MetadataProviderId::Imdb,
            "IMDb",
            "https://v3.sg.media-imdb.com",
            &["films", "series", "anime"],
        ),
        provider(
            MetadataProviderId::Tvmaze,
            "TVMaze",
            "https://api.tvmaze.com",
            &["series"],
        ),
        provider(
            MetadataProviderId::Omdb,
            "OMDb",
            "https://www.omdbapi.com",
            &["films", "series"],
        ),
        provider(
            MetadataProviderId::Jikan,
            "Jikan (MAL)",
            "https://api.jikan.moe/v4",
            &["anime"],
        ),
        provider(
            MetadataProviderId::Anilist,
            "AniList",
            "https://graphql.anilist.co",
            &["anime", "manga", "comic", "novel", "book"],
        ),
        provider(
            MetadataProviderId::Mangadex,
            "MangaDex",
            "https://api.mangadex.org",
            &["manga", "comic"],
        ),
        provider(
            MetadataProviderId::Mangaupdates,
            "MangaUpdates",
            "https://api.mangaupdates.com",
            &["manga", "comic"],
        ),
        provider(
            MetadataProviderId::Ranobedb,
            "RanobeDB",
            "https://ranobedb.org",
            &["novel"],
        ),
        provider(
            MetadataProviderId::Openlibrary,
            "Open Library",
            "https://openlibrary.org",
            &["book", "novel"],
        ),
        provider(
            MetadataProviderId::Hardcover,
            "Hardcover",
            "https://api.hardcover.app",
            &["book", "novel"],
        ),
        provider(
            MetadataProviderId::Musicbrainz,
            "MusicBrainz",
            "https://musicbrainz.org",
            &["music"],
        ),
        provider(
            MetadataProviderId::Coverartarchive,
            "Cover Art Archive",
            "https://coverartarchive.org",
            &["music"],
        ),
        provider(
            MetadataProviderId::Lrclib,
            "LRCLIB",
            "https://lrclib.net",
            &["music"],
        ),
        provider(
            MetadataProviderId::Itunes,
            "iTunes Search",
            "https://itunes.apple.com",
            &["music"],
        ),
        provider(
            MetadataProviderId::Theaudiodb,
            "TheAudioDB",
            "https://www.theaudiodb.com/api/v1/json",
            &["music"],
        ),
        provider(
            MetadataProviderId::Discogs,
            "Discogs",
            "https://api.discogs.com",
            &["music"],
        ),
        provider(
            MetadataProviderId::Lastfm,
            "Last.fm",
            "https://ws.audioscrobbler.com/2.0",
            &["music"],
        ),
    ]
}

fn provider(
    id: MetadataProviderId,
    name: &str,
    base_url: &str,
    kinds: &[&str],
) -> MetadataProviderConfigDto {
    MetadataProviderConfigDto {
        id,
        name: name.to_owned(),
        enabled: false,
        base_url: base_url.to_owned(),
        supported_kinds: kinds.iter().map(|s| (*s).to_owned()).collect(),
        requires_api_key: id.requires_api_key(),
        api_key_configured: false,
        api_key: None,
        clear_api_key: None,
    }
}

fn env_var_for_provider(id: MetadataProviderId) -> Option<&'static str> {
    match id {
        MetadataProviderId::Tmdb => Some("VUNDABAR_TMDB_API_KEY"),
        MetadataProviderId::Omdb => Some("VUNDABAR_OMDB_API_KEY"),
        MetadataProviderId::Hardcover => Some("VUNDABAR_HARDCOVER_API_KEY"),
        MetadataProviderId::Theaudiodb => Some("VUNDABAR_THEAUDIODB_API_KEY"),
        MetadataProviderId::Discogs => Some("VUNDABAR_DISCOGS_API_KEY"),
        MetadataProviderId::Lastfm => Some("VUNDABAR_LASTFM_API_KEY"),
        _ => None,
    }
}

fn env_api_key(id: MetadataProviderId) -> Option<String> {
    let var = env_var_for_provider(id)?;
    std::env::var(var)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn provider_secret_aad(id: MetadataProviderId) -> String {
    format!("vundabar/provider-secret/{}", id.as_str())
}

/// Load a decrypted provider API key from `provider_secrets`, falling back to
/// the provider's environment variable when no DB secret is stored.
pub async fn load_provider_api_key(
    db: &Db,
    config: &Config,
    id: MetadataProviderId,
) -> AppResult<Option<String>> {
    let row = sqlx::query("SELECT ciphertext, nonce FROM provider_secrets WHERE provider_id = ?1")
        .bind(id.as_str())
        .fetch_optional(db.library())
        .await?;
    if let Some(row) = row {
        let ciphertext: Vec<u8> = row.try_get("ciphertext")?;
        let nonce: Vec<u8> = row.try_get("nonce")?;
        let data_dir = config.data_dir.clone();
        let key = tokio::task::spawn_blocking(move || {
            vundabar_ao3::SessionKey::load_or_create(&data_dir)
        })
        .await
        .map_err(|_| AppError::internal("secret key loader failed"))?
        .map_err(|_| AppError::internal("secret key unavailable"))?;
        let aad = provider_secret_aad(id);
        if let Ok(plain) = vundabar_ao3::decrypt_text_aad(&key, &ciphertext, &nonce, aad.as_bytes())
        {
            let trimmed = plain.expose().trim().to_owned();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed));
            }
        }
    }
    Ok(env_api_key(id))
}

async fn save_provider_api_key(
    db: &Db,
    config: &Config,
    id: MetadataProviderId,
    raw_key: &str,
) -> AppResult<()> {
    let trimmed = raw_key.trim().to_owned();
    if trimmed.is_empty() {
        return Ok(());
    }
    let data_dir = config.data_dir.clone();
    let aad = provider_secret_aad(id);
    let encrypted = tokio::task::spawn_blocking(move || {
        let key = vundabar_ao3::SessionKey::load_or_create(&data_dir)?;
        vundabar_ao3::encrypt_text_aad(&key, &trimmed, aad.as_bytes())
    })
    .await
    .map_err(|_| AppError::internal("secret encryption task failed"))?
    .map_err(|_| AppError::internal("secret encryption failed"))?;
    sqlx::query(
        "INSERT INTO provider_secrets (provider_id, ciphertext, nonce, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(provider_id) DO UPDATE SET
            ciphertext = excluded.ciphertext,
            nonce = excluded.nonce,
            updated_at = excluded.updated_at",
    )
    .bind(id.as_str())
    .bind(&encrypted.ciphertext)
    .bind(&encrypted.nonce)
    .bind(now_ms())
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

async fn delete_provider_api_key(db: &Db, id: MetadataProviderId) -> AppResult<()> {
    sqlx::query("DELETE FROM provider_secrets WHERE provider_id = ?1")
        .bind(id.as_str())
        .execute(db.library())
        .await?;
    db.bump_write_epoch();
    Ok(())
}

async fn configured_provider_secret_ids(db: &Db) -> AppResult<std::collections::HashSet<String>> {
    let rows: Vec<String> = sqlx::query_scalar("SELECT provider_id FROM provider_secrets")
        .fetch_all(db.library())
        .await?;
    Ok(rows.into_iter().collect())
}

/// Default translation settings.
#[must_use]
pub fn default_translation() -> TranslationSettingsDto {
    TranslationSettingsDto {
        default_provider: "libre_translate".to_owned(),
        default_source_language: "auto".to_owned(),
        default_target_language: "en".to_owned(),
        default_model: String::new(),
        default_endpoint: "http://127.0.0.1:5000".to_owned(),
        audit_retention_days: 90,
        language_routes: Some(Vec::new()),
    }
}

/// Default AO3 settings derived from config.
#[must_use]
pub fn default_ao3(config: &Config) -> Ao3SettingsDto {
    Ao3SettingsDto {
        enabled: true,
        base_url: config.ao3_base_url.clone(),
        rate_limit_rpm: i64::from(config.ao3_rate_limit_rpm),
        flaresolverr_url: config.ao3_flaresolverr_url.clone(),
    }
}

/// Insert default settings rows when missing (called once at boot).
pub async fn ensure_defaults(db: &Db, config: &Config) -> AppResult<()> {
    let defaults: [(&str, Value); 7] = [
        (KEY_BRANDING, json!(default_branding())),
        (
            KEY_SEARCH_BUDGET,
            json!(i64::try_from(config.search_index_budget_mib).unwrap_or(64)),
        ),
        (KEY_HW_TRANSCODE, json!(config.hw_transcode)),
        (KEY_METADATA_PROVIDERS, json!(default_metadata_providers())),
        (KEY_TRANSLATION, json!(default_translation())),
        (KEY_AO3, json!(default_ao3(config))),
        (KEY_BACKUP_RETENTION, json!(7)),
    ];
    let now = now_ms();
    let mut inserted = false;
    for (key, value) in defaults {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO server_settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
        )
        .bind(key)
        .bind(value.to_string())
        .bind(now)
        .execute(db.library())
        .await?;
        if result.rows_affected() > 0 {
            inserted = true;
        }
    }
    if inserted {
        db.bump_write_epoch();
    }
    Ok(())
}

/// Read one settings value.
pub async fn get_raw(db: &Db, key: &str) -> AppResult<Option<Value>> {
    let row = sqlx::query("SELECT value FROM server_settings WHERE key = ?1")
        .bind(key)
        .fetch_optional(db.library())
        .await?;
    match row {
        Some(row) => {
            use sqlx::Row;
            let raw: String = row.try_get("value")?;
            Ok(serde_json::from_str(&raw).ok())
        }
        None => Ok(None),
    }
}

/// Write one settings value.
pub async fn set_raw(db: &Db, key: &str, value: &Value) -> AppResult<()> {
    let now = now_ms();
    sqlx::query(
        "INSERT INTO server_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(value.to_string())
    .bind(now)
    .execute(db.library())
    .await?;
    db.bump_write_epoch();
    Ok(())
}

/// Read branding (falls back to defaults when absent).
pub async fn branding(db: &Db) -> AppResult<BrandingDto> {
    match get_raw(db, KEY_BRANDING).await? {
        Some(value) => Ok(serde_json::from_value(value).unwrap_or_else(|_| default_branding())),
        None => Ok(default_branding()),
    }
}

/// Full server settings view.
pub async fn load_settings(db: &Db, config: &Config) -> AppResult<ServerSettingsDto> {
    let branding = match get_raw(db, KEY_BRANDING).await? {
        Some(v) => serde_json::from_value::<BrandingDto>(v).unwrap_or_else(|_| default_branding()),
        None => default_branding(),
    };
    let search_index_budget_mib = match get_raw(db, KEY_SEARCH_BUDGET).await? {
        Some(v) => v
            .as_i64()
            .unwrap_or_else(|| i64::try_from(config.search_index_budget_mib).unwrap_or(64)),
        None => i64::try_from(config.search_index_budget_mib).unwrap_or(64),
    };
    let hw_transcode = match get_raw(db, KEY_HW_TRANSCODE).await? {
        Some(v) => v.as_str().unwrap_or("none").to_owned(),
        None => config.hw_transcode.clone(),
    };
    let stored_providers: Vec<MetadataProviderConfigDto> =
        match get_raw(db, KEY_METADATA_PROVIDERS).await? {
            Some(v) => serde_json::from_value(v).unwrap_or_else(|_| default_metadata_providers()),
            None => default_metadata_providers(),
        };
    let secret_ids = configured_provider_secret_ids(db).await?;
    let mut metadata_providers = Vec::new();
    for mut def in default_metadata_providers() {
        if let Some(saved) = stored_providers.iter().find(|p| p.id == def.id) {
            def.enabled = saved.enabled;
            if !saved.base_url.trim().is_empty() {
                def.base_url = saved.base_url.clone();
            }
        }
        def.requires_api_key = def.id.requires_api_key();
        def.api_key_configured =
            secret_ids.contains(def.id.as_str()) || env_api_key(def.id).is_some();
        def.api_key = None;
        def.clear_api_key = None;
        metadata_providers.push(def);
    }
    let mut translation: TranslationSettingsDto = match get_raw(db, KEY_TRANSLATION).await? {
        Some(v) => serde_json::from_value(v).unwrap_or_else(|_| default_translation()),
        None => default_translation(),
    };
    translation.language_routes = Some(load_route_dtos(db, None).await?);
    let ao3 = match get_raw(db, KEY_AO3).await? {
        Some(v) => serde_json::from_value(v).unwrap_or_else(|_| default_ao3(config)),
        None => default_ao3(config),
    };
    let backup_retention = match get_raw(db, KEY_BACKUP_RETENTION).await? {
        Some(v) => v.as_i64().unwrap_or(7),
        None => 7,
    };
    Ok(ServerSettingsDto {
        branding,
        search_index_budget_mib,
        hw_transcode,
        metadata_providers,
        translation,
        ao3,
        backup_retention,
    })
}

/// Apply a settings patch (validated), persist, and return the new view.
pub async fn save_settings(
    db: &Db,
    config: &Config,
    update: ServerSettingsUpdate,
) -> AppResult<ServerSettingsDto> {
    let current = load_settings(db, config).await?;

    if let Some(branding) = update.branding {
        let title = branding.title.trim();
        if title.is_empty() || title.chars().count() > 48 {
            return Err(AppError::validation(
                "branding.title must be 1–48 characters",
            ));
        }
        if branding.tagline.chars().count() > 96 {
            return Err(AppError::validation(
                "branding.tagline must be at most 96 characters",
            ));
        }
        if let Some(accent) = &branding.accent
            && !is_hex_color(accent)
        {
            return Err(AppError::validation("branding.accent must be #RRGGBB"));
        }
        let clean = BrandingDto {
            title: title.to_owned(),
            tagline: branding.tagline.trim().to_owned(),
            accent: branding.accent.map(|a| a.to_ascii_lowercase()),
        };
        set_raw(db, KEY_BRANDING, &json!(clean)).await?;
    }

    if let Some(mib) = update.search_index_budget_mib {
        if !(8..=1024).contains(&mib) {
            return Err(AppError::validation(
                "search_index_budget_mib must be 8–1024",
            ));
        }
        set_raw(db, KEY_SEARCH_BUDGET, &json!(mib)).await?;
    }

    if let Some(hw) = update.hw_transcode {
        if !matches!(hw.as_str(), "auto" | "none" | "vaapi" | "qsv" | "nvenc") {
            return Err(AppError::validation(
                "hw_transcode must be auto|none|vaapi|qsv|nvenc",
            ));
        }
        set_raw(db, KEY_HW_TRANSCODE, &json!(hw)).await?;
    }

    if let Some(providers) = update.metadata_providers {
        let mut sanitized = Vec::with_capacity(providers.len());
        for p in &providers {
            if !p.base_url.starts_with("https://") && !p.base_url.starts_with("http://") {
                return Err(AppError::validation(format!(
                    "provider {}: base_url must be http(s)",
                    p.id.as_str()
                )));
            }
            if p.clear_api_key == Some(true) {
                delete_provider_api_key(db, p.id).await?;
            } else if let Some(raw_key) = p
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                save_provider_api_key(db, config, p.id, raw_key).await?;
            }
            sanitized.push(MetadataProviderConfigDto {
                id: p.id,
                name: p.name.clone(),
                enabled: p.enabled,
                base_url: p.base_url.clone(),
                supported_kinds: p.supported_kinds.clone(),
                requires_api_key: p.id.requires_api_key(),
                api_key_configured: false,
                api_key: None,
                clear_api_key: None,
            });
        }
        set_raw(db, KEY_METADATA_PROVIDERS, &json!(sanitized)).await?;
    }

    if let Some(mut translation) = update.translation {
        let provider_raw = translation.default_provider.trim().to_ascii_lowercase();
        let Some(provider) = TranslationProvider::parse(&provider_raw) else {
            return Err(AppError::validation(
                "translation.default_provider is invalid",
            ));
        };
        translation.default_provider = provider.as_str().to_owned();
        let source_raw = translation.default_source_language.trim();
        translation.default_source_language = if source_raw.is_empty()
            || source_raw.eq_ignore_ascii_case("auto")
            || source_raw == "*"
        {
            "auto".to_owned()
        } else {
            normalize_language_tag(source_raw, true).ok_or_else(|| {
                AppError::validation(
                    "translation.default_source_language must be a valid BCP-47 tag or auto",
                )
            })?
        };
        translation.default_target_language =
            normalize_language_tag(&translation.default_target_language, false).ok_or_else(
                || {
                    AppError::validation(
                        "translation.default_target_language must be a valid BCP-47 language tag",
                    )
                },
            )?;
        translation.default_endpoint = validate_endpoint(
            &translation.default_endpoint,
            "translation.default_endpoint",
            true,
        )?;
        translation.default_model =
            validate_model(&translation.default_model, "translation.default_model")?;
        if translation.audit_retention_days < 1 || translation.audit_retention_days > 3650 {
            translation.audit_retention_days = current.translation.audit_retention_days;
        }
        if let Some(routes) = translation.language_routes.take() {
            replace_routes(db, &config.data_dir, None, &routes).await?;
        }
        set_raw(db, KEY_TRANSLATION, &json!(translation)).await?;
    }

    if let Some(mut ao3) = update.ao3 {
        if !ao3.base_url.starts_with("https://") && !ao3.base_url.starts_with("http://") {
            return Err(AppError::validation("ao3.base_url must be http(s)"));
        }
        ao3.rate_limit_rpm = ao3.rate_limit_rpm.clamp(1, 120);
        set_raw(db, KEY_AO3, &json!(ao3)).await?;
    }

    if let Some(retention) = update.backup_retention {
        if !(1..=365).contains(&retention) {
            return Err(AppError::validation("backup_retention must be 1–365 days"));
        }
        set_raw(db, KEY_BACKUP_RETENTION, &json!(retention)).await?;
    }

    load_settings(db, config).await
}

/// Validate `#RRGGBB`.
#[must_use]
pub fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_color_validation() {
        assert!(is_hex_color("#6750a4"));
        assert!(is_hex_color("#FFFFFF"));
        assert!(!is_hex_color("6750a4"));
        assert!(!is_hex_color("#6750a"));
        assert!(!is_hex_color("#6750ag"));
    }
}
