//! Unit tests for per-language translation routing resolution, validation,
//! authority matching, and config fingerprinting.

use vundabar_types::{ErrorCode, TranslationProvider, TranslationRouteDto};

use super::*;
use crate::error::AppResult;

fn sample_server() -> ServerDefaults {
    ServerDefaults {
        provider: TranslationProvider::LibreTranslate,
        source_language: "auto".to_owned(),
        target_language: "en".to_owned(),
        model: "srv-model".to_owned(),
        endpoint: "https://server.example/translate".to_owned(),
    }
}

fn sample_account(
    has_row: bool,
    provider: TranslationProvider,
    endpoint: &str,
    model: &str,
    has_key: bool,
) -> AccountDefaultRow {
    AccountDefaultRow {
        has_row,
        provider,
        source_language: "auto".to_owned(),
        target_language: "zh-hant-tw".to_owned(),
        model: model.to_owned(),
        endpoint: endpoint.to_owned(),
        api_key_ciphertext: has_key.then(|| vec![1, 2, 3]),
        api_key_nonce: has_key.then(|| vec![4, 5, 6]),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "concise fixture builder mapping RouteRow fields directly"
)]
fn sample_route(
    account_id: Option<i64>,
    source_language: &str,
    target_language: &str,
    provider: TranslationProvider,
    endpoint: &str,
    model: &str,
    enabled: bool,
    has_key: bool,
) -> RouteRow {
    RouteRow {
        account_id,
        source_language: source_language.to_owned(),
        target_language: target_language.to_owned(),
        provider,
        endpoint: endpoint.to_owned(),
        model: model.to_owned(),
        api_key_ciphertext: has_key.then(|| vec![7, 8, 9]),
        api_key_nonce: has_key.then(|| vec![10, 11, 12]),
        key_version: ROUTE_KEY_VERSION,
        enabled,
        updated_at: 0,
    }
}

fn sample_dto(
    source_language: &str,
    target_language: &str,
    provider: TranslationProvider,
    endpoint: &str,
    model: &str,
    api_key: Option<&str>,
) -> TranslationRouteDto {
    TranslationRouteDto {
        source_language: source_language.to_owned(),
        target_language: target_language.to_owned(),
        provider,
        endpoint: endpoint.to_owned(),
        model: model.to_owned(),
        enabled: true,
        api_key_configured: false,
        api_key: api_key.map(str::to_owned),
        clear_api_key: None,
    }
}

fn is_validation_err(res: &AppResult<Vec<ValidatedRoute>>) -> bool {
    matches!(res, Err(err) if matches!(err.code, ErrorCode::ValidationFailed))
}

#[test]
fn fallback_precedence_six_levels() {
    let server = sample_server();
    let account = sample_account(
        true,
        TranslationProvider::Ollama,
        "https://acct.example/v1",
        "acct-model",
        true,
    );
    let account_pair = sample_route(
        Some(10),
        "ja",
        "zh-hant-tw",
        TranslationProvider::Openai,
        "https://acct-pair.example/v1",
        "ap-model",
        true,
        true,
    );
    let account_target = sample_route(
        Some(10),
        "*",
        "zh-hant-tw",
        TranslationProvider::Claude,
        "https://acct-target.example/v1",
        "at-model",
        true,
        false,
    );
    let server_pair = sample_route(
        None,
        "ja",
        "zh-hant-tw",
        TranslationProvider::Gemini,
        "https://srv-pair.example/v1",
        "sp-model",
        true,
        false,
    );
    let server_target = sample_route(
        None,
        "*",
        "zh-hant-tw",
        TranslationProvider::Ctranslate2,
        "https://srv-target.example/v1",
        "st-model",
        true,
        false,
    );

    // 1. account_pair wins over everything else.
    let r1 = resolve_translation_route(
        &server,
        &account,
        &[server_pair.clone(), server_target.clone()],
        &[account_pair, account_target.clone()],
        Some("ja"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(r1.route_source, "account_pair");
    assert_eq!(r1.provider, TranslationProvider::Openai);
    assert_eq!(r1.endpoint, "https://acct-pair.example/v1");
    assert_eq!(r1.model, "ap-model");
    assert!(matches!(
        r1.key_source,
        KeySource::Route {
            account_id: Some(10),
            ..
        }
    ));

    // 2. account_target wins when no account_pair matches.
    let r2 = resolve_translation_route(
        &server,
        &account,
        &[server_pair.clone(), server_target.clone()],
        &[account_target],
        Some("ja"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(r2.route_source, "account_target");
    assert_eq!(r2.provider, TranslationProvider::Claude);
    assert_eq!(r2.endpoint, "https://acct-target.example/v1");
    assert_eq!(r2.model, "at-model");
    assert!(matches!(r2.key_source, KeySource::None));

    // 3. server_pair wins when no account route matches.
    let r3 = resolve_translation_route(
        &server,
        &account,
        &[server_pair, server_target.clone()],
        &[],
        Some("ja"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(r3.route_source, "server_pair");
    assert_eq!(r3.provider, TranslationProvider::Gemini);
    assert_eq!(r3.endpoint, "https://srv-pair.example/v1");
    assert_eq!(r3.model, "sp-model");
    assert!(matches!(r3.key_source, KeySource::None));

    // 4. server_target wins when no pair route matches.
    let r4 = resolve_translation_route(
        &server,
        &account,
        &[server_target],
        &[],
        Some("ja"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(r4.route_source, "server_target");
    assert_eq!(r4.provider, TranslationProvider::Ctranslate2);
    assert_eq!(r4.endpoint, "https://srv-target.example/v1");
    assert_eq!(r4.model, "st-model");
    assert!(matches!(r4.key_source, KeySource::None));

    // 5. account_default wins when no route matches and account row exists.
    let r5 = resolve_translation_route(
        &server,
        &account,
        &[],
        &[],
        Some("ja"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(r5.route_source, "account_default");
    assert_eq!(r5.provider, TranslationProvider::Ollama);
    assert_eq!(r5.endpoint, "https://acct.example/v1");
    assert_eq!(r5.model, "acct-model");
    assert!(matches!(r5.key_source, KeySource::AccountPrefs { .. }));

    // 6. server_default is the final fallback when account has no row.
    let no_account = sample_account(
        false,
        server.provider,
        &server.endpoint,
        &server.model,
        false,
    );
    let r6 = resolve_translation_route(
        &server,
        &no_account,
        &[],
        &[],
        Some("ja"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(r6.route_source, "server_default");
    assert_eq!(r6.provider, TranslationProvider::LibreTranslate);
    assert_eq!(r6.endpoint, "https://server.example/translate");
    assert_eq!(r6.model, "srv-model");
    assert!(matches!(r6.key_source, KeySource::None));
}

#[test]
fn bcp47_subtag_fallback_and_disabled_rule_skipping() {
    assert_eq!(
        language_fallbacks("zh-hant-tw"),
        vec![
            "zh-hant-tw".to_owned(),
            "zh-hant".to_owned(),
            "zh".to_owned()
        ]
    );
    assert_eq!(language_fallbacks("en"), vec!["en".to_owned()]);
    assert!(language_fallbacks("").is_empty());

    assert_eq!(display_source_language(""), "auto");
    assert_eq!(display_source_language("*"), "auto");
    assert_eq!(display_source_language("AUTO"), "auto");
    assert_eq!(display_source_language("zh_CN"), "zh-cn");
    assert_eq!(display_source_language("123"), "auto");
    assert_eq!(normalized_target_fallback("zh_Hant_TW"), "zh-hant-tw");

    let server = sample_server();
    let account = sample_account(
        true,
        TranslationProvider::Openai,
        "https://acct.example:443/v1",
        "gpt-4o-mini",
        true,
    );
    let disabled_exact = sample_route(
        Some(10),
        "en-gb",
        "zh-hant-tw",
        TranslationProvider::Claude,
        "https://disabled.example/v1",
        "disabled-model",
        false,
        true,
    );
    let disabled_script = sample_route(
        Some(10),
        "*",
        "zh-hant",
        TranslationProvider::Gemini,
        "https://disabled-script.example/v1",
        "disabled-script",
        false,
        false,
    );
    let enabled_pair_parent = sample_route(
        Some(10),
        "en",
        "zh-hant",
        TranslationProvider::Openai,
        "https://ACCT.EXAMPLE/v2",
        "",
        true,
        false,
    );
    let enabled_base_target = sample_route(
        Some(10),
        "*",
        "zh",
        TranslationProvider::Ollama,
        "https://base-zh.example/v1",
        "llama3.1",
        true,
        false,
    );

    // Skips disabled exact pair and disabled wildcard script; hits en -> zh-hant
    // and inherits account key because provider and authority match.
    let resolved_pair = resolve_translation_route(
        &server,
        &account,
        &[],
        &[
            disabled_exact,
            disabled_script,
            enabled_pair_parent.clone(),
            enabled_base_target.clone(),
        ],
        Some("en_GB"),
        Some("zh_Hant_TW"),
        None,
    );
    assert_eq!(resolved_pair.route_source, "account_pair");
    assert_eq!(resolved_pair.provider, TranslationProvider::Openai);
    assert_eq!(resolved_pair.model, "gpt-4o-mini");
    assert!(matches!(
        resolved_pair.key_source,
        KeySource::AccountPrefs { .. }
    ));

    // Wildcard/auto source skips pair rules and falls back to base `zh` target.
    let resolved_target = resolve_translation_route(
        &server,
        &account,
        &[],
        &[enabled_pair_parent, enabled_base_target],
        Some("auto"),
        Some("zh-hant-tw"),
        None,
    );
    assert_eq!(resolved_target.route_source, "account_target");
    assert_eq!(resolved_target.provider, TranslationProvider::Ollama);
    assert_eq!(resolved_target.endpoint, "https://base-zh.example/v1");
    assert!(matches!(resolved_target.key_source, KeySource::None));
}

#[test]
fn provider_override_clears_incompatible_endpoint_model_and_key() {
    let server = sample_server();
    let account = sample_account(
        true,
        TranslationProvider::Openai,
        "https://acct-openai.example/v1",
        "gpt-4o-mini",
        true,
    );
    let pair = sample_route(
        Some(10),
        "ja",
        "en",
        TranslationProvider::Claude,
        "https://claude.example/v1",
        "claude-model",
        true,
        true,
    );

    // Same provider override keeps the matched route unchanged.
    let kept = resolve_translation_route(
        &server,
        &account,
        &[],
        std::slice::from_ref(&pair),
        Some("ja"),
        Some("en"),
        Some(TranslationProvider::Claude),
    );
    assert_eq!(kept.route_source, "account_pair");
    assert_eq!(kept.endpoint, "https://claude.example/v1");
    assert_eq!(kept.model, "claude-model");
    assert!(matches!(kept.key_source, KeySource::Route { .. }));

    // Switching to an unconfigured provider clears endpoint, model, and key_source.
    let cleared = resolve_translation_route(
        &server,
        &account,
        &[],
        std::slice::from_ref(&pair),
        Some("ja"),
        Some("en"),
        Some(TranslationProvider::Gemini),
    );
    assert_eq!(cleared.route_source, "override");
    assert_eq!(cleared.provider, TranslationProvider::Gemini);
    assert!(cleared.endpoint.is_empty());
    assert!(cleared.model.is_empty());
    assert!(matches!(cleared.key_source, KeySource::None));

    // Switching to account's default provider adopts account endpoint, model, and key.
    let acct_override = resolve_translation_route(
        &server,
        &account,
        &[],
        std::slice::from_ref(&pair),
        Some("ja"),
        Some("en"),
        Some(TranslationProvider::Openai),
    );
    assert_eq!(acct_override.route_source, "override");
    assert_eq!(acct_override.provider, TranslationProvider::Openai);
    assert_eq!(acct_override.endpoint, "https://acct-openai.example/v1");
    assert_eq!(acct_override.model, "gpt-4o-mini");
    assert!(matches!(
        acct_override.key_source,
        KeySource::AccountPrefs { .. }
    ));
    assert!(key_source_matches_snapshot(
        &acct_override.key_source,
        TranslationProvider::Openai,
        "https://ACCT-OPENAI.EXAMPLE:443/other"
    ));
    assert!(!key_source_matches_snapshot(
        &acct_override.key_source,
        TranslationProvider::Claude,
        "https://acct-openai.example/v1"
    ));
    assert!(!key_source_matches_snapshot(
        &acct_override.key_source,
        TranslationProvider::Openai,
        "https://other.example/v1"
    ));

    // Switching to server's default provider adopts server endpoint/model with no key.
    let srv_override = resolve_translation_route(
        &server,
        &account,
        &[],
        &[pair],
        Some("ja"),
        Some("en"),
        Some(TranslationProvider::LibreTranslate),
    );
    assert_eq!(srv_override.route_source, "override");
    assert_eq!(srv_override.provider, TranslationProvider::LibreTranslate);
    assert_eq!(srv_override.endpoint, "https://server.example/translate");
    assert_eq!(srv_override.model, "srv-model");
    assert!(matches!(srv_override.key_source, KeySource::None));
}

#[test]
fn validate_incoming_routes_enforces_keys_urls_uniqueness_and_limit() -> AppResult<()> {
    // Reject duplicate normalized keys (case/underscore and auto/* aliases).
    assert!(is_validation_err(&validate_incoming_routes(&[
        sample_dto(
            "zh_CN",
            "en_US",
            TranslationProvider::Openai,
            "https://api.example/v1",
            "",
            None,
        ),
        sample_dto(
            "zh-cn",
            "en-us",
            TranslationProvider::Claude,
            "https://api.example/v1",
            "",
            None,
        ),
    ])));
    assert!(is_validation_err(&validate_incoming_routes(&[
        sample_dto(
            "",
            "fr",
            TranslationProvider::Openai,
            "https://api.example/v1",
            "",
            None,
        ),
        sample_dto(
            "auto",
            "fr",
            TranslationProvider::Openai,
            "https://api.example/v1",
            "",
            None,
        ),
    ])));

    // Reject embedded userinfo and backslash inside authority.
    assert!(is_validation_err(&validate_incoming_routes(&[sample_dto(
        "en",
        "ja",
        TranslationProvider::Openai,
        "https://user:pass@api.openai.com/v1",
        "",
        None,
    )])));
    assert!(is_validation_err(&validate_incoming_routes(&[sample_dto(
        "en",
        "ja",
        TranslationProvider::Openai,
        "https://api.openai.com\\@evil.example/v1",
        "",
        None,
    )])));

    // Reject empty endpoint when setting a dedicated route API key.
    assert!(is_validation_err(&validate_incoming_routes(&[sample_dto(
        "en",
        "ja",
        TranslationProvider::Openai,
        "",
        "gpt-4o-mini",
        Some("sk-route-key"),
    )])));

    // Allow empty endpoint when clear_api_key=true ignores api_key.
    let mut cleared = sample_dto(
        "en",
        "ja",
        TranslationProvider::Openai,
        "",
        " gpt-4o-mini ",
        Some("ignored"),
    );
    cleared.clear_api_key = Some(true);
    let parsed_cleared = validate_incoming_routes(&[cleared])?;
    assert_eq!(parsed_cleared.len(), 1);
    assert!(parsed_cleared[0].clear_key);
    assert!(parsed_cleared[0].new_key.is_none());
    assert_eq!(parsed_cleared[0].model, "gpt-4o-mini");

    // Enforce MAX_ROUTES_PER_SCOPE (64 allowed, 65 rejected).
    let ok_batch: Vec<TranslationRouteDto> = (0..MAX_ROUTES_PER_SCOPE)
        .map(|i| {
            sample_dto(
                "",
                &format!("en-r{i:02}"),
                TranslationProvider::Openai,
                "https://api.example/v1/",
                "model",
                None,
            )
        })
        .collect();
    let validated = validate_incoming_routes(&ok_batch)?;
    assert_eq!(validated.len(), MAX_ROUTES_PER_SCOPE);
    assert_eq!(validated[0].source, "*");
    assert_eq!(validated[0].endpoint, "https://api.example/v1");

    let mut too_many = ok_batch;
    too_many.push(sample_dto(
        "",
        "en-overflow",
        TranslationProvider::Openai,
        "https://api.example/v1",
        "model",
        None,
    ));
    assert!(is_validation_err(&validate_incoming_routes(&too_many)));
    Ok(())
}

#[test]
fn same_authority_handles_empty_case_and_default_ports() {
    assert!(!same_authority("", ""));
    assert!(!same_authority("", "https://api.openai.com"));
    assert!(!same_authority("not-a-url", "not-a-url"));
    assert!(same_authority(
        "https://API.OpenAI.COM/v1",
        "https://api.openai.com/v2"
    ));
    assert!(same_authority(
        "https://api.openai.com",
        "https://api.openai.com:443/v1"
    ));
    assert!(same_authority(
        "http://LOCALHOST",
        "http://localhost:80/translate"
    ));
    assert!(!same_authority(
        "http://localhost:80",
        "https://localhost:443"
    ));
    assert!(same_authority(
        "http://127.0.0.1:5000/a",
        "http://127.0.0.1:5000/b"
    ));
    assert!(!same_authority(
        "http://127.0.0.1:5000",
        "http://127.0.0.1:5001"
    ));
}

#[test]
fn config_fingerprint_is_normalized_and_sensitive_to_every_field() {
    let base = compute_config_fingerprint(
        TranslationProvider::Openai,
        "https://api.openai.com/v1",
        "gpt-4o-mini",
        "en",
        "zh-hant-tw",
    );
    assert_eq!(base.len(), 64);
    assert!(base.bytes().all(|b| b.is_ascii_hexdigit()));

    // Normalization equivalence (trailing slash, casing, default model, auto/*, underscore).
    assert_eq!(
        base,
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://API.OPENAI.COM/v1/",
            "",
            "EN",
            "zh_Hant_TW",
        )
    );
    assert_eq!(
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            "auto",
            "en",
        ),
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            "*",
            "en",
        )
    );

    // Changing any single field changes the fingerprint.
    assert_ne!(
        base,
        compute_config_fingerprint(
            TranslationProvider::Claude,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            "en",
            "zh-hant-tw",
        )
    );
    assert_ne!(
        base,
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://api.other.example/v1",
            "gpt-4o-mini",
            "en",
            "zh-hant-tw",
        )
    );
    assert_ne!(
        base,
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://api.openai.com/v1",
            "gpt-4.1-mini",
            "en",
            "zh-hant-tw",
        )
    );
    assert_ne!(
        base,
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            "ja",
            "zh-hant-tw",
        )
    );
    assert_ne!(
        base,
        compute_config_fingerprint(
            TranslationProvider::Openai,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            "en",
            "zh-hans",
        )
    );
}
