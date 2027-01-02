//! Strict allowlisted HTTP routes translating 1:1 to [`ExternalRequest`].
//!
//! Every route not mounted here returns `404 {"error":{"code":"not_found",...}}`
//! locally without opening a frame to `vundabar-internal`.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, header};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use vundabar_bridge_proto::{ExternalError, ExternalRequest, parse_single_byte_range};
use vundabar_types::{
    CollectionItemsRequest, CreateBookmarkRequest, FavoriteRequest, LikeRequest, MediaSpace,
    PlaybackInfoRequest, PlayedRequest, ReadProgressUpdate, ReadWorksQuery, WatchItemsQuery,
    WatchProgressUpdate,
};

use crate::EdgeState;
use crate::http::{error_response, forward_json as watch_simple, forward_stream};

#[derive(Debug, Default, Deserialize)]
struct SearchParams {
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
struct SpaceParam {
    #[serde(default)]
    space: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SubtitleParams {
    #[serde(default)]
    format: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChapterParams {
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    original: Option<u8>,
}

fn parse_space(raw: Option<&str>) -> Result<MediaSpace, ExternalError> {
    match raw.unwrap_or("watch") {
        "watch" => Ok(MediaSpace::Watch),
        "read" => Ok(MediaSpace::Read),
        _ => Err(ExternalError::bad_request(
            "space must be 'watch' or 'read'",
        )),
    }
}

async fn not_found_handler() -> Response {
    error_response(&ExternalError::not_found("not found"))
}

async fn health(State(state): State<Arc<EdgeState>>) -> Response {
    state.bridge.call_json(None, ExternalRequest::Health).await
}

async fn auth_me(State(state): State<Arc<EdgeState>>, headers: HeaderMap) -> Response {
    watch_simple(state, headers, ExternalRequest::AuthMe).await
}

async fn search(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Query(params): Query<SearchParams>,
) -> Response {
    let space = match parse_space(params.space.as_deref()) {
        Ok(s) => s,
        Err(e) => return error_response(&e),
    };
    watch_simple(
        state,
        headers,
        ExternalRequest::Search {
            space,
            q: params.q.unwrap_or_default(),
            limit: params.limit,
        },
    )
    .await
}

async fn list_collections(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Query(params): Query<SpaceParam>,
) -> Response {
    let space = match parse_space(params.space.as_deref()) {
        Ok(s) => s,
        Err(e) => return error_response(&e),
    };
    watch_simple(state, headers, ExternalRequest::ListCollections { space }).await
}

async fn get_collection(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    watch_simple(state, headers, ExternalRequest::GetCollection { id }).await
}

async fn collection_add_item(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(collection_id): Path<i64>,
    Json(body): Json<CollectionItemsRequest>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::CollectionAddItem {
            collection_id,
            space: body.space,
            entry_id: body.entry_id,
        },
    )
    .await
}

async fn collection_remove_item(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((collection_id, entry_id)): Path<(i64, i64)>,
    Query(params): Query<SpaceParam>,
) -> Response {
    let space = match parse_space(params.space.as_deref()) {
        Ok(s) => s,
        Err(e) => return error_response(&e),
    };
    watch_simple(
        state,
        headers,
        ExternalRequest::CollectionRemoveItem {
            collection_id,
            space,
            entry_id,
        },
    )
    .await
}

// --- Watch routes ---

async fn watch_library_items(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(library_id): Path<i64>,
    Query(query): Query<WatchItemsQuery>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchLibraryItems { library_id, query },
    )
    .await
}

async fn watch_playback_info(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(req): Json<PlaybackInfoRequest>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchPlaybackInfo { id, req },
    )
    .await
}

async fn watch_direct_stream(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    method: Method,
    Path(media_file_id): Path<i64>,
) -> Response {
    let range = match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        Some(raw) => match parse_single_byte_range(raw) {
            Ok(r) => Some(r),
            Err(e) => return error_response(&e),
        },
        None => None,
    };
    forward_stream(
        state,
        headers,
        ExternalRequest::WatchDirectStream {
            media_file_id,
            range,
            head_only: method == Method::HEAD,
        },
    )
    .await
}

async fn watch_artwork(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((id, kind)): Path<(i64, String)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::WatchArtwork {
            id,
            kind,
            is_series: false,
        },
    )
    .await
}

async fn watch_series_artwork(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((id, kind)): Path<(i64, String)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::WatchArtwork {
            id,
            kind,
            is_series: true,
        },
    )
    .await
}

async fn watch_subtitle(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((media_file_id, stream_index)): Path<(i64, i32)>,
    Query(params): Query<SubtitleParams>,
) -> Response {
    let raw = params
        .format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("raw"));
    forward_stream(
        state,
        headers,
        ExternalRequest::WatchSubtitle {
            media_file_id,
            stream_index,
            raw,
        },
    )
    .await
}

async fn watch_font(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((media_file_id, attachment_index)): Path<(i64, i32)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::WatchFont {
            media_file_id,
            attachment_index,
        },
    )
    .await
}

async fn watch_hls_file(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((session_id, file)): Path<(String, String)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::WatchHlsFile { session_id, file },
    )
    .await
}

async fn watch_session_heartbeat(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchSessionHeartbeat { session_id },
    )
    .await
}

async fn watch_session_delete(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchSessionDelete { session_id },
    )
    .await
}

async fn watch_update_progress(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(update): Json<WatchProgressUpdate>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchUpdateProgress { id, update },
    )
    .await
}

async fn watch_set_played(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<PlayedRequest>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchSetPlayed {
            id,
            played: body.watched,
        },
    )
    .await
}

async fn watch_set_favorite(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<FavoriteRequest>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::WatchSetFavorite {
            id,
            favorite: body.favorite,
        },
    )
    .await
}

// --- Read routes ---

async fn read_library_works(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(library_id): Path<i64>,
    Query(query): Query<ReadWorksQuery>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::ReadLibraryWorks { library_id, query },
    )
    .await
}

async fn read_artwork(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((id, kind)): Path<(i64, String)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::ReadArtwork {
            id,
            kind,
            is_series: false,
        },
    )
    .await
}

async fn read_series_artwork(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((id, kind)): Path<(i64, String)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::ReadArtwork {
            id,
            kind,
            is_series: true,
        },
    )
    .await
}

async fn read_page(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((work_id, page_idx)): Path<(i64, u32)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::ReadPage { work_id, page_idx },
    )
    .await
}

async fn read_chapter(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((work_id, chapter_idx)): Path<(i64, u32)>,
    Query(params): Query<ChapterParams>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::ReadChapter {
            work_id,
            chapter_idx,
            lang: params.lang,
            original: params.original.unwrap_or(0) != 0,
        },
    )
    .await
}

async fn read_resource(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((work_id, path)): Path<(i64, String)>,
) -> Response {
    forward_stream(
        state,
        headers,
        ExternalRequest::ReadResource { work_id, path },
    )
    .await
}

async fn read_update_progress(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    Json(update): Json<ReadProgressUpdate>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::ReadUpdateProgress { work_id, update },
    )
    .await
}

async fn read_set_favorite(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    Json(body): Json<LikeRequest>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::ReadSetFavorite {
            work_id,
            favorite: body.liked,
        },
    )
    .await
}

async fn read_create_bookmark(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path(work_id): Path<i64>,
    Json(req): Json<CreateBookmarkRequest>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::ReadCreateBookmark { work_id, req },
    )
    .await
}

async fn read_delete_bookmark(
    State(state): State<Arc<EdgeState>>,
    headers: HeaderMap,
    Path((work_id, bookmark_id)): Path<(i64, i64)>,
) -> Response {
    watch_simple(
        state,
        headers,
        ExternalRequest::ReadDeleteBookmark {
            work_id,
            bookmark_id,
        },
    )
    .await
}

/// Build the strictly allowlisted external HTTP router.
/// Admin routes (`/api/v1/admin/*`) are mounted only when `allow_admin` is `true`.
pub fn router(state: Arc<EdgeState>, allow_admin: bool) -> Router {
    let base = Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/auth/me", get(auth_me))
        .route("/api/v1/search", get(search))
        .route("/api/v1/collections", get(list_collections))
        .route("/api/v1/collections/{id}", get(get_collection))
        .route("/api/v1/collections/{id}/items", post(collection_add_item))
        .route(
            "/api/v1/collections/{id}/items/{entry_id}",
            delete(collection_remove_item),
        )
        // Watch
        .route(
            "/api/v1/watch/home",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::WatchHome).await
            }),
        )
        .route(
            "/api/v1/watch/libraries",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::WatchLibraries).await
            }),
        )
        .route(
            "/api/v1/watch/libraries/{id}/items",
            get(watch_library_items),
        )
        .route(
            "/api/v1/watch/libraries/{id}/facets",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    watch_simple(
                        s.0,
                        h,
                        ExternalRequest::WatchLibraryFacets { library_id: id },
                    )
                    .await
                },
            ),
        )
        .route(
            "/api/v1/watch/items/{id}",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    watch_simple(s.0, h, ExternalRequest::WatchItemDetail { id }).await
                },
            ),
        )
        .route(
            "/api/v1/watch/items/{id}/progress",
            post(watch_update_progress),
        )
        .route("/api/v1/watch/items/{id}/played", post(watch_set_played))
        .route(
            "/api/v1/watch/items/{id}/favorite",
            post(watch_set_favorite),
        )
        .route(
            "/api/v1/watch/items/{id}/playback-info",
            post(watch_playback_info),
        )
        .route(
            "/api/v1/watch/series/{id}",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    watch_simple(s.0, h, ExternalRequest::WatchSeriesDetail { id }).await
                },
            ),
        )
        .route(
            "/api/v1/watch/likes",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::WatchLikes).await
            }),
        )
        .route(
            "/api/v1/watch/history",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::WatchHistory).await
            }),
        )
        .route(
            "/api/v1/watch/continue",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::WatchContinue).await
            }),
        )
        .route(
            "/api/v1/watch/artwork/series/{id}/{kind}",
            get(watch_series_artwork),
        )
        .route("/api/v1/watch/artwork/{id}/{kind}", get(watch_artwork))
        .route(
            "/api/v1/watch/stream/direct/{media_file_id}",
            get(watch_direct_stream),
        )
        .route(
            "/api/v1/watch/stream/hls/{session_id}/{file}",
            get(watch_hls_file),
        )
        .route(
            "/api/v1/watch/playback/sessions/{session_id}/heartbeat",
            post(watch_session_heartbeat),
        )
        .route(
            "/api/v1/watch/playback/sessions/{session_id}",
            delete(watch_session_delete),
        )
        .route(
            "/api/v1/watch/subtitles/{media_file_id}/{stream_index}",
            get(watch_subtitle),
        )
        .route(
            "/api/v1/watch/fonts/{media_file_id}/{attachment_index}",
            get(watch_font),
        )
        // Read
        .route(
            "/api/v1/read/home",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::ReadHome).await
            }),
        )
        .route(
            "/api/v1/read/libraries",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::ReadLibraries).await
            }),
        )
        .route("/api/v1/read/libraries/{id}/works", get(read_library_works))
        .route(
            "/api/v1/read/works/{id}",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    watch_simple(s.0, h, ExternalRequest::ReadWorkDetail { id }).await
                },
            ),
        )
        .route(
            "/api/v1/read/works/{id}/pages",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(work_id): Path<i64>| async move {
                    watch_simple(s.0, h, ExternalRequest::ReadPageManifest { work_id }).await
                },
            ),
        )
        .route("/api/v1/read/works/{id}/pages/{idx}", get(read_page))
        .route("/api/v1/read/works/{id}/chapters/{idx}", get(read_chapter))
        .route(
            "/api/v1/read/works/{id}/resources/{*path}",
            get(read_resource),
        )
        .route(
            "/api/v1/read/works/{id}/progress",
            post(read_update_progress),
        )
        .route("/api/v1/read/works/{id}/like", post(read_set_favorite))
        .route(
            "/api/v1/read/works/{id}/bookmarks",
            post(read_create_bookmark),
        )
        .route(
            "/api/v1/read/works/{id}/bookmarks/{bookmark_id}",
            delete(read_delete_bookmark),
        )
        .route(
            "/api/v1/read/series/{id}",
            get(
                |s: State<Arc<EdgeState>>, h: HeaderMap, Path(id): Path<i64>| async move {
                    watch_simple(s.0, h, ExternalRequest::ReadSeriesDetail { id }).await
                },
            ),
        )
        .route("/api/v1/read/artwork/work/{id}/{kind}", get(read_artwork))
        .route(
            "/api/v1/read/artwork/series/{id}/{kind}",
            get(read_series_artwork),
        )
        .route("/api/v1/read/artwork/{id}/{kind}", get(read_artwork))
        .route(
            "/api/v1/read/likes",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::ReadLikes).await
            }),
        )
        .route(
            "/api/v1/read/history",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::ReadHistory).await
            }),
        )
        .route(
            "/api/v1/read/continue",
            get(|s: State<Arc<EdgeState>>, h: HeaderMap| async move {
                watch_simple(s.0, h, ExternalRequest::ReadContinue).await
            }),
        );
    let merged = if allow_admin {
        base.merge(crate::admin_routes::router())
    } else {
        base
    };
    merged
        .merge(crate::subsonic::router())
        .fallback(not_found_handler)
        .with_state(state)
}
