//! Router assembly: public + auth + search + Watch + Read + Admin API routes,
//! the embedded-asset fallback and the global security-headers middleware.

use std::sync::Arc;

use axum::Router;
use axum::middleware::from_fn_with_state;

use crate::auth;
use crate::http::headers::security_headers_middleware;
use crate::state::AppState;

/// Build the complete Axum application.
pub fn build_app(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .merge(crate::public::router())
        .merge(auth::router())
        .merge(crate::collections::router())
        .merge(crate::search::router())
        .merge(crate::watch::router())
        .merge(crate::read::router())
        .merge(crate::admin::router());

    Router::new()
        .merge(api)
        .fallback(crate::assets::serve)
        .layer(from_fn_with_state(
            Arc::clone(&state),
            security_headers_middleware,
        ))
        .with_state(state)
}
