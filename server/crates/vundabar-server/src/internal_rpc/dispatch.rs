//! Closed-enum dispatcher mapping [`ExternalRequest`] directly to existing
//! Vundabar domain handlers with a hard-coded `AccountRole::Member` context.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde_json::json;
use tokio::net::UnixStream;
use vundabar_bridge_proto::{
    CONTROL_FRAME_TIMEOUT, ExternalError, ExternalJsonResponse, ExternalRequest,
    InternalRpcResponse, RpcResponse, VerifiedCaller, validate_request,
    write_control_frame_timeout,
};
use vundabar_types::{
    AccountDto, AccountRole, ApiKeyScope, AuthMeResponse, CollectionItemsRequest, ErrorCode,
    FavoriteRequest, LikeRequest, MediaSpace, PlayedRequest,
};

use crate::auth::acl::AuthContext;
use crate::auth::api_keys::ResolvedApiKey;
use crate::auth::extractors::{AdminUser, AuthUser};
use crate::error::{AppError, AppResult};
use crate::http::extract::{ApiJson, ApiQuery};
use crate::state::AppState;

use super::{admin_dispatch, stream};

/// Build an `AuthContext` from a verified internal caller.
/// The account role is preserved for library ACL visibility, while
/// `ApiKeyScope::Admin` (required by `is_admin()` / `require_admin()`) is only
/// honored when `allow_admin` is enabled on the core server AND the caller is
/// an admin carrying `ApiKeyScope::Admin`.
fn build_auth_context(caller: VerifiedCaller, allow_admin: bool) -> AuthContext {
    let grant_admin = allow_admin
        && caller.role == AccountRole::Admin
        && caller.scopes.contains(&ApiKeyScope::Admin);
    let scopes: Vec<ApiKeyScope> = if grant_admin {
        caller.scopes
    } else {
        caller
            .scopes
            .into_iter()
            .filter(|s| *s != ApiKeyScope::Admin)
            .collect()
    };
    AuthContext::from_api_key(ResolvedApiKey {
        key_id: caller.key_id,
        account: AccountDto {
            id: caller.account_id,
            username: caller.username,
            role: caller.role,
            disabled: false,
            created_at: 0,
        },
        scopes,
        allow_external: true,
    })
}

pub(crate) fn app_error_to_external(err: AppError) -> ExternalError {
    let status = err.code.status();
    if status >= 500 && err.code != ErrorCode::ServiceUnavailable {
        return ExternalError::internal("internal server error");
    }
    ExternalError::new(status, err.code.as_str(), err.message)
}

async fn send_response(stream: &mut UnixStream, resp: RpcResponse) {
    let wrapped = InternalRpcResponse::Call(resp);
    let _ = write_control_frame_timeout(stream, &wrapped, CONTROL_FRAME_TIMEOUT).await;
}

pub(crate) async fn handle_call(
    state: Arc<AppState>,
    caller: Option<VerifiedCaller>,
    request: ExternalRequest,
    out: &mut UnixStream,
) {
    if let Err(err) = validate_request(&request) {
        send_response(out, RpcResponse::Error(err)).await;
        return;
    }

    if matches!(request, ExternalRequest::Health) {
        // Minimal health response: never expose git_rev, version, or capabilities.
        // Include the opaque instance_id UUID so clients can verify a Secondary
        // external-bridge URL belongs to the exact same Vundabar instance.
        send_response(
            out,
            RpcResponse::Json(ExternalJsonResponse {
                status: 200,
                body: json!({
                    "status": "ok",
                    "instance_id": state.instance_id,
                }),
            }),
        )
        .await;
        return;
    }

    if let ExternalRequest::Subsonic {
        ref endpoint,
        ref params,
    } = request
        && endpoint == "getOpenSubsonicExtensions"
    {
        let body =
            crate::listen::subsonic::handle_subsonic_rpc(&state, None, endpoint, params).await;
        send_response(
            out,
            RpcResponse::Json(ExternalJsonResponse { status: 200, body }),
        )
        .await;
        return;
    }

    let Some(caller) = caller else {
        send_response(
            out,
            RpcResponse::Error(ExternalError::unauthorized("authentication required")),
        )
        .await;
        return;
    };

    let ctx = build_auth_context(caller, state.config.internal_rpc_allow_admin);
    if request.is_admin() {
        if !state.config.internal_rpc_allow_admin {
            send_response(
                out,
                RpcResponse::Error(ExternalError::forbidden(
                    "admin routes are disabled on the external bridge",
                )),
            )
            .await;
            return;
        }
        if let Err(err) = ctx.require_admin() {
            send_response(out, RpcResponse::Error(app_error_to_external(err))).await;
            return;
        }
        let admin = AdminUser(ctx);
        match request {
            ExternalRequest::AdminDownloadBackup { file_name } => {
                admin_dispatch::handle_admin_download(&state, admin, file_name, out).await;
            }
            other => {
                let res = admin_dispatch::dispatch_admin_json(&state, admin, other)
                    .await
                    .map_err(app_error_to_external);
                match res {
                    Ok(resp) => send_response(out, RpcResponse::Json(resp)).await,
                    Err(err) => send_response(out, RpcResponse::Error(err)).await,
                }
            }
        }
        return;
    }
    let auth = AuthUser(ctx);

    // Streaming / binary endpoints write StreamStart + raw 64 KiB chunks directly.
    match request {
        ExternalRequest::WatchDirectStream {
            media_file_id,
            range,
            head_only,
        } => {
            stream::handle_watch_direct_stream(&state, auth, media_file_id, range, head_only, out)
                .await;
        }
        ExternalRequest::WatchArtwork {
            id,
            kind,
            is_series,
        } => {
            let res = if is_series {
                crate::watch::artwork_api::get_series_artwork(
                    State(Arc::clone(&state)),
                    auth,
                    Path((id, kind)),
                    Query(Default::default()),
                    HeaderMap::new(),
                )
                .await
            } else {
                crate::watch::artwork_api::get_artwork(
                    State(Arc::clone(&state)),
                    auth,
                    Path((id, kind)),
                    Query(Default::default()),
                    HeaderMap::new(),
                )
                .await
            };
            stream::send_app_response_or_error(res, out).await;
        }
        ExternalRequest::WatchSubtitle {
            media_file_id,
            stream_index,
            raw,
        } => {
            stream::handle_watch_subtitle(&state, auth, media_file_id, stream_index, raw, out)
                .await;
        }
        ExternalRequest::WatchFont {
            media_file_id,
            attachment_index,
        } => {
            stream::handle_watch_font(&state, auth, media_file_id, attachment_index, out).await;
        }
        ExternalRequest::WatchHlsFile { session_id, file } => {
            stream::handle_watch_hls_file(&state, auth, &session_id, &file, out).await;
        }
        ExternalRequest::ReadArtwork {
            id,
            kind,
            is_series,
        } => {
            let res = if is_series {
                crate::read::artwork_api::get_series_artwork(
                    State(Arc::clone(&state)),
                    auth,
                    Path((id.to_string(), kind)),
                    Query(Default::default()),
                    HeaderMap::new(),
                )
                .await
            } else {
                crate::read::artwork_api::get_work_artwork(
                    State(Arc::clone(&state)),
                    auth,
                    Path((id.to_string(), kind)),
                    Query(Default::default()),
                    HeaderMap::new(),
                )
                .await
            };
            stream::send_app_response_or_error(res, out).await;
        }
        ExternalRequest::ReadPage { work_id, page_idx } => {
            stream::handle_read_page(&state, auth, work_id, page_idx, out).await;
        }
        ExternalRequest::ReadResource { work_id, path } => {
            let mut params = std::collections::HashMap::new();
            params.insert("id".to_owned(), work_id.to_string());
            params.insert("path".to_owned(), path);
            let res = crate::read::formats::resources::get_resource(
                State(Arc::clone(&state)),
                auth,
                Path(params),
                HeaderMap::new(),
            )
            .await;
            stream::send_app_response_or_error(res, out).await;
        }
        ExternalRequest::Subsonic { endpoint, params } => {
            let body = crate::listen::subsonic::handle_subsonic_rpc(
                &state,
                Some(&auth.0),
                &endpoint,
                &params,
            )
            .await;
            send_response(
                out,
                RpcResponse::Json(ExternalJsonResponse { status: 200, body }),
            )
            .await;
        }
        ExternalRequest::SubsonicStream {
            endpoint,
            id,
            range,
            head_only,
            format,
            max_bit_rate,
        } => {
            let method = if head_only {
                axum::http::Method::HEAD
            } else {
                axum::http::Method::GET
            };
            let mut hdrs = HeaderMap::new();
            if let Some(r) = range {
                let spec = match r.end {
                    Some(end) => format!("bytes={}-{end}", r.start),
                    None => format!("bytes={}-", r.start),
                };
                if let Ok(val) = axum::http::HeaderValue::from_str(&spec) {
                    hdrs.insert(axum::http::header::RANGE, val);
                }
            }
            let res = crate::listen::subsonic::handle_subsonic_stream(
                &state,
                &auth.0,
                &endpoint,
                &id,
                method,
                &hdrs,
                format.as_deref(),
                max_bit_rate,
            )
            .await;
            match res {
                Ok(resp) => stream::send_app_response_or_error(Ok(resp), out).await,
                Err(err) => {
                    let (status, code) = match err.code {
                        70 => (404, "not_found"),
                        50 => (403, "forbidden"),
                        40 | 41 => (401, "unauthorized"),
                        _ => (400, "bad_request"),
                    };
                    send_response(
                        out,
                        RpcResponse::Error(ExternalError::new(status, code, err.message)),
                    )
                    .await;
                }
            }
        }
        other => {
            let res = dispatch_json(&state, auth, other)
                .await
                .map_err(app_error_to_external);
            match res {
                Ok(resp) => send_response(out, RpcResponse::Json(resp)).await,
                Err(err) => send_response(out, RpcResponse::Error(err)).await,
            }
        }
    }
}

async fn dispatch_json(
    state: &Arc<AppState>,
    auth: AuthUser,
    req: ExternalRequest,
) -> AppResult<ExternalJsonResponse> {
    match req {
        ExternalRequest::AuthMe => {
            let body = AuthMeResponse {
                account: auth.account.clone(),
                csrf_token: String::new(),
                scopes: auth.scope_names(),
            };
            super::json_ok(body)
        }
        ExternalRequest::Search { space, q, limit } => {
            let query = crate::search::SearchQuery {
                space: Some(space.as_str().to_owned()),
                q: Some(q),
                limit,
            };
            let Json(resp) =
                crate::search::search_handler(State(Arc::clone(state)), auth, ApiQuery(query))
                    .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ListCollections { space } => {
            let query = crate::collections::CollectionQuery {
                space: Some(space.as_str().to_owned()),
            };
            let Json(resp) = crate::collections::list_collections(
                State(Arc::clone(state)),
                auth,
                ApiQuery(query),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::GetCollection { id } => {
            let Json(resp) =
                crate::collections::get_collection(State(Arc::clone(state)), auth, Path(id))
                    .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchHome => {
            let Json(resp) = crate::watch::home::home(State(Arc::clone(state)), auth).await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchLibraries => {
            let Json(resp) =
                crate::watch::home::list_libraries(State(Arc::clone(state)), auth).await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchLibraryItems { library_id, query } => {
            let Json(resp) = crate::watch::catalog::list_items(
                State(Arc::clone(state)),
                auth,
                Path(library_id),
                ApiQuery(query),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchLibraryFacets { library_id } => {
            let Json(resp) = crate::watch::catalog::library_facets(
                State(Arc::clone(state)),
                auth,
                Path(library_id),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchItemDetail { id } => {
            let Json(resp) =
                crate::watch::detail::get_item(State(Arc::clone(state)), auth, Path(id)).await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchSeriesDetail { id } => {
            let Json(resp) =
                crate::watch::detail::get_series(State(Arc::clone(state)), auth, Path(id)).await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchLikes => {
            let Json(resp) = crate::watch::progress::list_likes(
                State(Arc::clone(state)),
                auth,
                ApiQuery(Default::default()),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchHistory => {
            let Json(resp) = crate::watch::progress::list_history(
                State(Arc::clone(state)),
                auth,
                ApiQuery(Default::default()),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchContinue => {
            let Json(resp) = crate::watch::progress::list_continue(
                State(Arc::clone(state)),
                auth,
                ApiQuery(Default::default()),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchPlaybackInfo { id, mut req } => {
            if !state.config.internal_rpc_allow_subprocesses {
                // Force direct-play-only when subprocesses are disabled.
                req.force_transcode = Some(false);
                req.force_software_transcode = Some(false);
            }
            let info =
                crate::watch::playback::planner::plan_playback(state, &auth, id, req).await?;
            if !state.config.internal_rpc_allow_subprocesses && info.hls.is_some() {
                return Err(AppError::new(
                    ErrorCode::ServiceUnavailable,
                    "transcoding is disabled on the external bridge",
                ));
            }
            super::json_ok(info)
        }
        ExternalRequest::WatchSessionHeartbeat { session_id } => {
            if !state.config.internal_rpc_allow_subprocesses {
                return Err(AppError::new(
                    ErrorCode::ServiceUnavailable,
                    "transcoding is disabled on the external bridge",
                ));
            }
            let resp = crate::watch::playback::hls::heartbeat_session_owned(
                state,
                &auth,
                &session_id,
                auth.account.id,
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchSessionDelete { session_id } => {
            if !state.config.internal_rpc_allow_subprocesses {
                return Err(AppError::new(
                    ErrorCode::ServiceUnavailable,
                    "transcoding is disabled on the external bridge",
                ));
            }
            let resp = crate::watch::playback::hls::delete_session_owned(
                state,
                &auth,
                &session_id,
                auth.account.id,
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadHome => {
            let Json(resp) = crate::read::home::get_home(State(Arc::clone(state)), auth).await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadLibraries => {
            let Json(resp) =
                crate::read::catalog::list_libraries(State(Arc::clone(state)), auth).await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadLibraryWorks { library_id, query } => {
            let Json(resp) = crate::read::catalog::list_library_works(
                State(Arc::clone(state)),
                auth,
                Path(library_id),
                ApiQuery(query),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadWorkDetail { id } => {
            let Json(resp) =
                crate::read::catalog::get_work(State(Arc::clone(state)), auth, Path(id)).await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadSeriesDetail { id } => {
            let Json(resp) =
                crate::read::catalog::get_series(State(Arc::clone(state)), auth, Path(id)).await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadPageManifest { work_id } => {
            if !state.config.internal_rpc_allow_subprocesses {
                let (work, _) =
                    crate::read::access::require_work_access(&state.db, &auth, work_id).await?;
                if work.read_format() == vundabar_types::ReadFormat::Cbr {
                    let cached =
                        crate::read::formats::media::load_archive_entries(&state.db, work.id)
                            .await?;
                    if cached.is_empty() {
                        return Err(AppError::new(
                            ErrorCode::ServiceUnavailable,
                            "archive listing requires disabled subprocesses",
                        ));
                    }
                }
            }
            let Json(resp) = crate::read::formats::page_manifest::get_pages(
                State(Arc::clone(state)),
                auth,
                Path(work_id),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadChapter {
            work_id,
            chapter_idx,
            lang,
            original,
        } => {
            let query = crate::read::formats::chapters::ChapterQuery {
                lang,
                original: Some(u8::from(original)),
            };
            let Json(resp) = crate::read::formats::chapters::get_chapter(
                State(Arc::clone(state)),
                auth,
                Path((work_id, i64::from(chapter_idx))),
                ApiQuery(query),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadLikes => {
            let Json(resp) = crate::read::progress::get_likes(
                State(Arc::clone(state)),
                auth,
                ApiQuery(Default::default()),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadHistory => {
            let Json(resp) = crate::read::progress::get_history(
                State(Arc::clone(state)),
                auth,
                ApiQuery(Default::default()),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadContinue => {
            let Json(resp) = crate::read::progress::get_continue(
                State(Arc::clone(state)),
                auth,
                ApiQuery(Default::default()),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchUpdateProgress { id, update } => {
            let Json(resp) = crate::watch::progress::update_progress(
                State(Arc::clone(state)),
                auth,
                Path(id),
                HeaderMap::new(),
                ApiJson(update),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchSetPlayed { id, played } => {
            let Json(resp) = crate::watch::progress::mark_played(
                State(Arc::clone(state)),
                auth,
                Path(id),
                HeaderMap::new(),
                ApiJson(PlayedRequest { watched: played }),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::WatchSetFavorite { id, favorite } => {
            let Json(resp) = crate::watch::progress::favorite_item(
                State(Arc::clone(state)),
                auth,
                Path(id),
                HeaderMap::new(),
                ApiJson(FavoriteRequest { favorite }),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadUpdateProgress { work_id, update } => {
            let Json(resp) = crate::read::progress::post_progress(
                State(Arc::clone(state)),
                auth,
                HeaderMap::new(),
                Path(work_id),
                ApiJson(update),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadSetFavorite { work_id, favorite } => {
            let Json(resp) = crate::read::progress::post_like(
                State(Arc::clone(state)),
                auth,
                HeaderMap::new(),
                Path(work_id),
                ApiJson(LikeRequest { liked: favorite }),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadCreateBookmark { work_id, req } => {
            let Json(resp) = crate::read::annotations::create_bookmark(
                State(Arc::clone(state)),
                auth,
                HeaderMap::new(),
                Path(work_id),
                ApiJson(req),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::ReadDeleteBookmark {
            work_id: _,
            bookmark_id,
        } => {
            let Json(resp) = crate::read::annotations::delete_bookmark(
                State(Arc::clone(state)),
                auth,
                HeaderMap::new(),
                Path(bookmark_id),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::CollectionAddItem {
            collection_id,
            space,
            entry_id,
        } => {
            let Json(resp) = crate::collections::add_item(
                State(Arc::clone(state)),
                auth,
                HeaderMap::new(),
                Path(collection_id),
                ApiJson(CollectionItemsRequest { space, entry_id }),
            )
            .await?;
            super::json_ok(resp)
        }
        ExternalRequest::CollectionRemoveItem {
            collection_id,
            space: _,
            entry_id,
        } => {
            let Json(resp) = crate::collections::remove_item(
                State(Arc::clone(state)),
                auth,
                HeaderMap::new(),
                Path((collection_id, entry_id)),
            )
            .await?;
            super::json_ok(resp)
        }
        // Handled before `dispatch_json`.
        other => {
            let _ = other;
            let _ = MediaSpace::Watch;
            Err(AppError::internal("unexpected RPC variant"))
        }
    }
}
