//! Public routes: `/api/v1/health`, `/api/v1/meta` and the SSE stream
//! `/api/v1/events`.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::stream::Stream;
use vundabar_types::events::default_capabilities;
use vundabar_types::{HealthResponse, ServerMetaResponse, SseEvent};

use crate::auth::extractors::AuthUser;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// GET /api/v1/health — unauthenticated liveness/identity probe used by the
/// Web Shell's silent offline detection and by the visual audit.
pub async fn health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_owned(),
        version: state.version.clone(),
        git_rev: state.git_rev.clone(),
        server_time_ms: now_ms(),
        capabilities: default_capabilities(),
        instance_id: Some(state.instance_id.clone()),
    })
}

/// GET /api/v1/meta — public bootstrap metadata (version + branding).
pub async fn meta(State(state): State<Arc<AppState>>) -> AppResult<Json<ServerMetaResponse>> {
    let branding = crate::settings::branding(&state.db).await?;
    Ok(Json(ServerMetaResponse {
        version: state.version.clone(),
        git_rev: state.git_rev.clone(),
        server_time_ms: now_ms(),
        capabilities: default_capabilities(),
        branding,
    }))
}

fn event_stream(
    hello: SseEvent,
    rx: tokio::sync::broadcast::Receiver<SseEvent>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let interval = tokio::time::interval(Duration::from_secs(15));
    futures_util::stream::unfold(
        (rx, interval, Some(hello)),
        |(mut rx, mut interval, first)| async move {
            if let Some(event) = first {
                let payload = serialize(&event);
                return Some((Ok(Event::default().data(payload)), (rx, interval, None)));
            }
            tokio::select! {
                msg = rx.recv() => match msg {
                    Ok(event) => {
                        let payload = serialize(&event);
                        Some((Ok(Event::default().data(payload)), (rx, interval, None)))
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        let event = SseEvent::Heartbeat { server_time_ms: now_ms() };
                        let payload = serialize(&event);
                        let _ = skipped;
                        Some((Ok(Event::default().data(payload)), (rx, interval, None)))
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
                },
                _ = interval.tick() => {
                    let event = SseEvent::Heartbeat { server_time_ms: now_ms() };
                    let payload = serialize(&event);
                    Some((Ok(Event::default().data(payload)), (rx, interval, None)))
                }
            }
        },
    )
}

fn serialize(event: &SseEvent) -> String {
    serde_json::to_string(event).unwrap_or_else(|_| "{\"type\":\"heartbeat\"}".to_owned())
}

/// GET /api/v1/events — live SSE stream. Emits `Hello` immediately on connect,
/// then scan/job/library events and a `Heartbeat` every 15s.
pub async fn events(State(state): State<Arc<AppState>>, _auth: AuthUser) -> Response {
    let rx = state.events.subscribe();
    let hello = state.events.hello_event();
    let stream = event_stream(hello, rx);
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(15))
        .text("keep-alive");
    Sse::new(stream).keep_alive(keep_alive).into_response()
}

/// Public routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/meta", get(meta))
        .route("/api/v1/events", get(events))
}

/// Ensure an unauthenticated error uses the standard envelope (kept for tests).
#[allow(dead_code, reason = "used by integration tests through public API")]
pub fn unauthorized_error() -> AppError {
    AppError::unauthorized("authentication required")
}
