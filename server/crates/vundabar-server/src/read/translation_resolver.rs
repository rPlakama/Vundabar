//! Per-language translation routing rules (`translation_language_routes`),
//! 6-level deterministic fallback resolution, provider/authority key isolation,
//! and SHA-256 config fingerprinting.

mod model;
mod routing;
mod runtime;
mod store;

pub use model::{
    AccountDefaultRow, JobRuntimeConfig, KeySource, ResolvedRoute, RouteRow, ServerDefaults,
};
pub use routing::{
    compute_config_fingerprint, display_source_language, key_source_matches_snapshot,
    language_fallbacks, normalized_target_fallback, resolve_translation_route, route_key_aad,
    same_authority, validate_api_key, validate_endpoint, validate_model,
};
pub use runtime::{decrypt_key_source, resolve_job_runtime};
pub use store::{
    load_account_default, load_route_dtos, load_routes, load_server_and_account_routes,
    replace_routes, replace_routes_tx,
};

#[cfg(test)]
use routing::{ValidatedRoute, validate_incoming_routes};

pub const MAX_ROUTES_PER_SCOPE: usize = 64;
pub const MAX_MODEL_CHARS: usize = 128;
pub const MAX_API_KEY_CHARS: usize = 4096;
pub const MAX_ENDPOINT_CHARS: usize = 512;
pub const ROUTE_KEY_VERSION: i64 = 2;

#[cfg(test)]
#[path = "translation_resolver_tests.rs"]
mod tests;
