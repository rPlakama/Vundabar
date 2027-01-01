//! Read Space server module: scanner/series ordering, fixed-page + reflowable
//! format adapters, page manifests, catalog/home/progress/bookmarks/annotations,
//! external metadata/identify and AO3 + translation APIs.

pub mod access;
pub mod annotations;
pub mod ao3_api;
pub mod ao3_store;
pub mod ao3_tag_cache;
pub mod ao3_tags_api;
pub mod artwork_api;
pub mod catalog;
pub mod catalog_queries;
pub mod cover_proxy;
pub mod formats;
pub mod home;
pub mod identify_store;
pub mod metadata_api;
pub mod metadata_review;
pub mod progress;
pub mod scanner;
pub mod series_order;
pub mod translation_api;
pub mod translation_jobs;
pub mod translation_resolver;

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

/// Read Space routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(annotations::router())
        .merge(ao3_api::router())
        .merge(ao3_tags_api::router())
        .merge(artwork_api::router())
        .merge(catalog::router())
        .merge(cover_proxy::router())
        .merge(formats::router())
        .merge(home::router())
        .merge(metadata_api::router())
        .merge(progress::router())
        .merge(translation_api::router())
}
