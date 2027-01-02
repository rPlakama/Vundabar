//! Embedded/external subtitle extraction (WebVTT), raw ASS/SRT serving and
//! MKV font attachment routes.
//!
//! * Subtitle extraction runs FFmpeg with `-vn -an -dn`, allows up to two
//!   minutes for large Blu-ray remuxes, sanitizes the resulting WebVTT and
//!   caches artifacts outside library roots.
//! * Concurrent requests for the same artifact are coalesced through a
//!   single-flight registry, so one FFmpeg extraction serves every waiter;
//!   cache hits bypass the registry entirely.
//! * `?format=raw` serves untouched subtitle bytes (ASS/SSA for `jassub`).
//! * MKV font attachments live in the sibling `fonts` module.

use std::borrow::Cow;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use bytes::Bytes;
use serde::Deserialize;
use sqlx::Row;
use tokio::sync::Semaphore;
use tokio_util::io::ReaderStream;
use vundabar_types::ApiKeyScope;

use crate::auth::acl::LibraryRow;
use crate::auth::extractors::AuthUser;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::external::{SubtitleTrack, collect_subtitle_tracks};
use super::media::{self, MediaFileRow, load_streams, parse_id_i64, parse_index_i32};

#[path = "subtitles_extract.rs"]
mod extract;
#[path = "subtitles_fonts.rs"]
pub(crate) mod fonts;
#[path = "subtitle_singleflight.rs"]
mod singleflight;
#[path = "subtitles_srt.rs"]
mod srt;
#[path = "subtitles_vtt.rs"]
mod vtt;

pub(crate) use extract::raw_subtitle_spec;
use extract::{
    MAX_SUBTITLE_BYTES, extract_missing_raw_batch, extract_raw_subtitle, read_bounded_string,
    remove_tmp, run_ffmpeg, vtt_extract_args,
};
pub(super) use extract::{not_modified_if_match, open_streamable_file};
use singleflight::SingleFlight;
use vtt::{has_webvtt_header, sanitize_webvtt, sanitize_webvtt_cow};

const VTT_CONTENT_TYPE: &str = "text/vtt; charset=utf-8";
const SUBTITLE_CACHE_CONTROL: &str = "private, max-age=300";

/// In-flight WebVTT conversions keyed by their cache path.
static VTT_FLIGHT: OnceLock<SingleFlight<PathBuf, Bytes>> = OnceLock::new();
/// In-flight raw subtitle extractions keyed by their cache path (`None` means
/// the artifact was atomically renamed into cache and callers stream it).
static RAW_FLIGHT: OnceLock<SingleFlight<PathBuf, Option<Bytes>>> = OnceLock::new();
/// Single-pass batch extraction of all embedded text subtitle tracks for a
/// media file, keyed by `media_file_id`.
static RAW_BATCH_FLIGHT: OnceLock<SingleFlight<i64, ()>> = OnceLock::new();
/// Bounds concurrent background pre-warm tasks spawned from `PlaybackInfo`.
static PREWARM_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn vtt_flight() -> &'static SingleFlight<PathBuf, Bytes> {
    VTT_FLIGHT.get_or_init(SingleFlight::new)
}

fn raw_flight() -> &'static SingleFlight<PathBuf, Option<Bytes>> {
    RAW_FLIGHT.get_or_init(SingleFlight::new)
}

fn raw_batch_flight() -> &'static SingleFlight<i64, ()> {
    RAW_BATCH_FLIGHT.get_or_init(SingleFlight::new)
}

fn prewarm_semaphore() -> Arc<Semaphore> {
    Arc::clone(PREWARM_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(4))))
}

/// Spawn a bounded background task to pre-warm MKV font attachments (`-t 0`)
/// and embedded text subtitle tracks (single-pass batch demux) when playback
/// starts, sharing the exact same single-flight registries as HTTP requests.
pub fn spawn_media_prewarm(
    state: Arc<AppState>,
    media_file_id: i64,
    warm_subs: bool,
    warm_fonts: bool,
) {
    if !warm_subs && !warm_fonts {
        return;
    }
    let Ok(permit) = prewarm_semaphore().try_acquire_owned() else {
        return;
    };
    tokio::spawn(async move {
        let _permit = permit;
        let Ok(media) = media::load_media_file(&state.db, media_file_id).await else {
            return;
        };
        if warm_fonts && let Err(err) = fonts::ensure_fonts_extracted(&state, &media).await {
            tracing::debug!(error = %err.message, media_file_id, "prewarm fonts skipped");
        }
        if warm_subs {
            let Ok(streams) = load_streams(&state.db, media.id).await else {
                return;
            };
            let media_path = PathBuf::from(&media.fs_path);
            let tracks = collect_subtitle_tracks(&streams, &media_path).await;
            if let Err(err) = ensure_embedded_raw_extracted(&state, &media, &tracks).await {
                tracing::debug!(error = %err.message, media_file_id, "prewarm subtitles skipped");
            }
        }
    });
}

/// Subtitle + font attachment routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/watch/subtitles/{media_file_id}/{stream_index}",
            get(get_subtitle),
        )
        .merge(fonts::router())
}

fn subtitle_response(
    body: Body,
    content_type: &'static str,
    len: Option<u64>,
    etag: Option<HeaderValue>,
) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Some(len) = len
        && let Ok(value) = HeaderValue::from_str(&len.to_string())
    {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    if let Some(tag) = etag {
        headers.insert(header::ETAG, tag);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(SUBTITLE_CACHE_CONTROL),
    );
    response
}

fn bytes_response(bytes: Bytes, content_type: &'static str, etag: Option<HeaderValue>) -> Response {
    let len = u64::try_from(bytes.len()).ok();
    subtitle_response(Body::from(bytes), content_type, len, etag)
}

pub(crate) fn subtitle_cache_path(
    state: &AppState,
    media_file_id: i64,
    stream_index: i32,
) -> PathBuf {
    state
        .config
        .cache_dir
        .join("subtitles")
        .join(format!("{media_file_id}-{stream_index}.vtt"))
}

pub(super) fn temp_extract_path(
    dir: &FsPath,
    media_file_id: i64,
    index: i32,
    tag: &str,
) -> AppResult<PathBuf> {
    let token = crate::auth::password::random_token(4)?;
    let name = if tag.is_empty() {
        format!(".{media_file_id}-{index}.{token}.tmp")
    } else {
        format!(".{media_file_id}-{index}.{tag}.{token}.tmp")
    };
    Ok(dir.join(name))
}

pub(crate) fn raw_subtitle_cache_path(
    state: &AppState,
    media_file_id: i64,
    stream_index: i32,
    ext: &str,
) -> PathBuf {
    state
        .config
        .cache_dir
        .join("subtitles")
        .join(format!("{media_file_id}-{stream_index}.raw.{ext}"))
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SubtitleQuery {
    #[serde(default)]
    pub(crate) format: Option<String>,
}

fn raw_stream_response(
    request_headers: &HeaderMap,
    file: tokio::fs::File,
    len: u64,
    mtime_ms: Option<i64>,
    content_type: &'static str,
) -> Response {
    let etag = super::direct::weak_etag(len, mtime_ms);
    if let Some(resp) = not_modified_if_match(
        request_headers,
        etag.as_ref(),
        content_type,
        SUBTITLE_CACHE_CONTROL,
    ) {
        return resp;
    }
    let cap = super::stream_io::DEFAULT_STREAM_CHUNK_BYTES;
    subtitle_response(
        Body::from_stream(ReaderStream::with_capacity(file, cap)),
        content_type,
        Some(len),
        etag,
    )
}

/// GET `/api/v1/watch/subtitles/{media_file_id}/{stream_index}` — WebVTT by
/// default, or unmodified raw subtitle bytes when `?format=raw` is passed.
pub(crate) async fn get_subtitle(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    headers: HeaderMap,
    AxumPath((raw_media, raw_index)): AxumPath<(String, String)>,
    Query(query): Query<SubtitleQuery>,
) -> AppResult<Response> {
    auth.require_scope(ApiKeyScope::ReadWatch)?;
    let media_file_id = parse_id_i64(&raw_media, "media file")?;
    let stream_index = parse_index_i32(&raw_index, "subtitle stream")?;
    let media = media::load_media_file(&state.db, media_file_id).await?;
    let (_item, library) = require_item_access(&state.db, &auth, media.item_id).await?;

    let media_path = PathBuf::from(&media.fs_path);
    let streams = load_streams(&state.db, media.id).await?;
    let tracks = collect_subtitle_tracks(&streams, &media_path).await;
    let Some(track) = tracks
        .iter()
        .find(|track| track.index == stream_index)
        .cloned()
    else {
        return Err(AppError::not_found("subtitle track not found"));
    };
    if query
        .format
        .as_deref()
        .is_some_and(|fmt| fmt.eq_ignore_ascii_case("raw"))
    {
        return resolve_subtitle_raw(&state, &headers, &media, &library, &track, &tracks).await;
    }
    resolve_subtitle_vtt(&state, &headers, &media, &library, &track, &tracks).await
}

async fn resolve_subtitle_raw(
    state: &AppState,
    request_headers: &HeaderMap,
    media: &MediaFileRow,
    library: &LibraryRow,
    track: &SubtitleTrack,
    all_tracks: &[SubtitleTrack],
) -> AppResult<Response> {
    let (ext, format, mime) = raw_subtitle_spec(&track.codec);
    if track.is_external {
        let Some(raw_path) = track.path.as_deref() else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        let (path, _len, _mtime_ms) = resolve_external_subtitle(raw_path, library).await?;
        let Some((file, len, mtime_ms)) = open_streamable_file(&path)
            .await
            .map_err(|_| AppError::internal("failed to read subtitle file"))?
        else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        if len > MAX_SUBTITLE_BYTES {
            return Err(AppError::validation("subtitle file is too large"));
        }
        return Ok(raw_stream_response(
            request_headers,
            file,
            len,
            mtime_ms,
            mime,
        ));
    }
    let cache_path = raw_subtitle_cache_path(state, media.id, track.index, ext);
    if let Ok(Some((file, len, mtime_ms))) = open_streamable_file(&cache_path).await {
        return Ok(raw_stream_response(
            request_headers,
            file,
            len,
            mtime_ms,
            mime,
        ));
    }
    if !track.requires_burn_in() {
        if let Err(err) = ensure_embedded_raw_extracted(state, media, all_tracks).await {
            tracing::debug!(
                error = %err.message,
                media_file_id = media.id,
                stream_index = track.index,
                "batch raw subtitle extraction fell back to single stream"
            );
        }
        if let Ok(Some((file, len, mtime_ms))) = open_streamable_file(&cache_path).await {
            return Ok(raw_stream_response(
                request_headers,
                file,
                len,
                mtime_ms,
                mime,
            ));
        }
    }
    if let Some(bytes) = raw_flight()
        .run(cache_path.clone(), || async {
            extract_raw_subtitle(media, track, &cache_path, format).await
        })
        .await?
    {
        return Ok(bytes_response(bytes, mime, None));
    }
    if let Ok(Some((file, len, mtime_ms))) = open_streamable_file(&cache_path).await {
        return Ok(raw_stream_response(
            request_headers,
            file,
            len,
            mtime_ms,
            mime,
        ));
    }
    Err(AppError::internal(
        "failed to read extracted subtitle track",
    ))
}

/// Extract every uncached embedded text subtitle track for `media` in a single
/// FFmpeg demux pass so subsequent track switches hit the disk cache instantly.
async fn ensure_embedded_raw_extracted(
    state: &AppState,
    media: &MediaFileRow,
    tracks: &[SubtitleTrack],
) -> AppResult<()> {
    let embedded: Vec<(i32, &'static str, PathBuf)> = tracks
        .iter()
        .filter(|track| !track.is_external && !track.requires_burn_in())
        .map(|track| {
            let (ext, format, _) = raw_subtitle_spec(&track.codec);
            (
                track.index,
                format,
                raw_subtitle_cache_path(state, media.id, track.index, ext),
            )
        })
        .collect();
    if embedded.is_empty() {
        return Ok(());
    }
    let mut all_present = true;
    for (_, _, path) in &embedded {
        let cached = tokio::fs::metadata(path)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if !cached {
            all_present = false;
            break;
        }
    }
    if all_present {
        return Ok(());
    }
    let cache_dir = state.config.cache_dir.join("subtitles");
    raw_batch_flight()
        .run(media.id, || async {
            extract_missing_raw_batch(media, &cache_dir, &embedded).await
        })
        .await
}

enum CachedVtt {
    Miss,
    NotModified(Response),
    Hit(Bytes, Option<HeaderValue>),
}

async fn resolve_subtitle_vtt(
    state: &AppState,
    request_headers: &HeaderMap,
    media: &MediaFileRow,
    library: &LibraryRow,
    track: &SubtitleTrack,
    all_tracks: &[SubtitleTrack],
) -> AppResult<Response> {
    if track.is_external {
        let Some(raw_path) = track.path.as_deref() else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        let (path, len, mtime_ms) = resolve_external_subtitle(raw_path, library).await?;
        let codec = track.codec.to_ascii_lowercase();
        let is_webvtt = matches!(codec.as_str(), "webvtt" | "vtt")
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vtt"));
        if is_webvtt {
            let etag = super::direct::weak_etag(len, mtime_ms);
            if let Some(resp) = not_modified_if_match(
                request_headers,
                etag.as_ref(),
                VTT_CONTENT_TYPE,
                SUBTITLE_CACHE_CONTROL,
            ) {
                return Ok(resp);
            }
            let raw = read_bounded_string(&path, MAX_SUBTITLE_BYTES)
                .await
                .map_err(|err| {
                    if err.kind() == std::io::ErrorKind::InvalidData {
                        AppError::validation("subtitle file is too large")
                    } else {
                        tracing::error!(error = %err, media_file_id = media.id, "read external WebVTT");
                        AppError::internal("failed to read subtitle file")
                    }
                })?;
            let clean_owned = match sanitize_webvtt_cow(&raw) {
                None => return Err(AppError::validation("subtitle file is not valid WebVTT")),
                Some(Cow::Borrowed(clean)) if clean.len() == raw.len() => None,
                Some(Cow::Borrowed(clean)) => Some(clean.to_owned()),
                Some(Cow::Owned(clean)) => Some(clean),
            };
            return Ok(bytes_response(
                Bytes::from(clean_owned.unwrap_or(raw)),
                VTT_CONTENT_TYPE,
                etag,
            ));
        }
        let cache_path = subtitle_cache_path(state, media.id, track.index);
        return cached_convert_vtt(
            state,
            request_headers,
            media.id,
            track,
            &cache_path,
            &path,
            None,
            true,
        )
        .await;
    }

    let cache_path = subtitle_cache_path(state, media.id, track.index);
    match read_cached_subtitle(
        state,
        Some(request_headers),
        media.id,
        track.index,
        &cache_path,
    )
    .await?
    {
        CachedVtt::NotModified(resp) => return Ok(resp),
        CachedVtt::Hit(bytes, etag) => return Ok(bytes_response(bytes, VTT_CONTENT_TYPE, etag)),
        CachedVtt::Miss => {}
    }

    // Prefer converting from the small cached raw subtitle file (populating
    // every embedded text track in a single MKV pass on a cold cache) rather
    // than re-scanning the multi-GB video container for WebVTT.
    if !track.requires_burn_in() {
        let (ext, _, _) = raw_subtitle_spec(&track.codec);
        let raw_cache = raw_subtitle_cache_path(state, media.id, track.index, ext);
        let has_raw = tokio::fs::metadata(&raw_cache)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if !has_raw && let Err(err) = ensure_embedded_raw_extracted(state, media, all_tracks).await
        {
            tracing::debug!(
                error = %err.message,
                media_file_id = media.id,
                stream_index = track.index,
                "batch raw pre-extract before VTT conversion fell back to direct demux"
            );
        }
        if tokio::fs::metadata(&raw_cache)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        {
            return cached_convert_vtt(
                state,
                request_headers,
                media.id,
                track,
                &cache_path,
                &raw_cache,
                None,
                false,
            )
            .await;
        }
    }

    let media_path = FsPath::new(&media.fs_path);
    cached_convert_vtt(
        state,
        request_headers,
        media.id,
        track,
        &cache_path,
        media_path,
        Some(track.index),
        false,
    )
    .await
}

/// Resolve an external subtitle file inside the owning library root and apply
/// the size/type gates shared by raw and WebVTT serving.
async fn resolve_external_subtitle(
    raw_path: &FsPath,
    library: &LibraryRow,
) -> AppResult<(PathBuf, u64, Option<i64>)> {
    let path = verify_within_library(raw_path, library).await?;
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|_| AppError::not_found("subtitle file is not available"))?;
    if !metadata.is_file() {
        return Err(AppError::not_found("subtitle file is not available"));
    }
    if metadata.len() > MAX_SUBTITLE_BYTES {
        return Err(AppError::validation("subtitle file is too large"));
    }
    Ok((path, metadata.len(), crate::db::file_mtime_ms(&metadata)))
}

/// External subtitle files must resolve inside the owning library root.
async fn verify_within_library(path: &FsPath, library: &LibraryRow) -> AppResult<PathBuf> {
    let library_id = library.id;
    let raw_root = library.root_path.clone();
    let candidate = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let root = crate::paths::canonical_library_root(library_id, &raw_root)?;
        crate::paths::canonical_within(&root, &candidate)
    })
    .await
    .map_err(|_| AppError::not_found("subtitle file is not available"))?
    .ok_or_else(|| AppError::not_found("subtitle file is not available"))
}

async fn read_cached_subtitle(
    state: &AppState,
    request_headers: Option<&HeaderMap>,
    media_file_id: i64,
    stream_index: i32,
    fallback_path: &FsPath,
) -> AppResult<CachedVtt> {
    let row = sqlx::query(
        "SELECT cache_path, format FROM subtitle_cache WHERE media_file_id = ?1 AND stream_index = ?2",
    )
    .bind(media_file_id)
    .bind(stream_index)
    .fetch_optional(state.db.media())
    .await?;
    let Some(row) = row else {
        return Ok(CachedVtt::Miss);
    };
    let format: String = row.try_get("format")?;
    if format != "vtt" {
        return Ok(CachedVtt::Miss);
    }
    let stored: String = row.try_get("cache_path")?;
    let path = if stored.is_empty() {
        fallback_path.to_path_buf()
    } else {
        PathBuf::from(stored)
    };
    let Ok(meta) = tokio::fs::metadata(&path).await else {
        return Ok(CachedVtt::Miss);
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SUBTITLE_BYTES {
        return Ok(CachedVtt::Miss);
    }
    let etag = super::direct::weak_etag(meta.len(), crate::db::file_mtime_ms(&meta));
    if let Some(req_headers) = request_headers
        && let Some(resp) = not_modified_if_match(
            req_headers,
            etag.as_ref(),
            VTT_CONTENT_TYPE,
            SUBTITLE_CACHE_CONTROL,
        )
    {
        return Ok(CachedVtt::NotModified(resp));
    }
    let Ok(raw) = read_bounded_string(&path, MAX_SUBTITLE_BYTES).await else {
        return Ok(CachedVtt::Miss);
    };
    // Cached entries were sanitized before publish; verify the WebVTT header
    // without re-running full document sanitization on the hot path.
    if !has_webvtt_header(&raw) {
        return Ok(CachedVtt::Miss);
    }
    Ok(CachedVtt::Hit(Bytes::from(raw), etag))
}

async fn upsert_subtitle_cache(
    state: &AppState,
    media_file_id: i64,
    stream_index: i32,
    codec: &str,
    cache_path: &FsPath,
) -> AppResult<()> {
    let stored = cache_path.to_string_lossy().into_owned();
    sqlx::query(
        "INSERT INTO subtitle_cache (media_file_id, stream_index, codec, cache_path, format, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'vtt', ?5)
         ON CONFLICT(media_file_id, stream_index) DO UPDATE SET
            codec = excluded.codec,
            cache_path = excluded.cache_path,
            format = 'vtt',
            updated_at = excluded.updated_at",
    )
    .bind(media_file_id)
    .bind(stream_index)
    .bind(codec)
    .bind(stored)
    .bind(crate::db::now_ms())
    .execute(state.db.media())
    .await?;
    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "internal cache helper")]
async fn cached_convert_vtt(
    state: &AppState,
    request_headers: &HeaderMap,
    media_file_id: i64,
    track: &SubtitleTrack,
    cache_path: &FsPath,
    input: &FsPath,
    embedded_stream: Option<i32>,
    probe_cache: bool,
) -> AppResult<Response> {
    if probe_cache {
        match read_cached_subtitle(
            state,
            Some(request_headers),
            media_file_id,
            track.index,
            cache_path,
        )
        .await?
        {
            CachedVtt::NotModified(resp) => return Ok(resp),
            CachedVtt::Hit(bytes, etag) => {
                return Ok(bytes_response(bytes, VTT_CONTENT_TYPE, etag));
            }
            CachedVtt::Miss => {}
        }
    }
    let bytes = vtt_flight()
        .run(cache_path.to_path_buf(), || async {
            // A previous flight may have populated the cache between our fast
            // path check and joining this flight.
            if let CachedVtt::Hit(bytes, _) =
                read_cached_subtitle(state, None, media_file_id, track.index, cache_path).await?
            {
                return Ok(bytes);
            }
            convert_vtt_to_cache(
                state,
                media_file_id,
                track,
                cache_path,
                input,
                embedded_stream,
            )
            .await
        })
        .await?;
    Ok(bytes_response(bytes, VTT_CONTENT_TYPE, None))
}

/// Extract one subtitle track to WebVTT, sanitize it and atomically publish it
/// to the cache path + `subtitle_cache` table. Runs only as a flight leader.
async fn convert_vtt_to_cache(
    state: &AppState,
    media_file_id: i64,
    track: &SubtitleTrack,
    cache_path: &FsPath,
    input: &FsPath,
    embedded_stream: Option<i32>,
) -> AppResult<Bytes> {
    let Some(cache_dir) = cache_path.parent() else {
        return Err(AppError::internal("invalid subtitle cache path"));
    };
    tokio::fs::create_dir_all(cache_dir).await?;

    let tmp_path = temp_extract_path(cache_dir, media_file_id, track.index, "")?;
    let is_srt = input
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"));
    if is_srt
        && let Ok(meta) = tokio::fs::metadata(input).await
        && meta.len() <= MAX_SUBTITLE_BYTES
        && let Ok(bytes) = tokio::fs::read(input).await
        && u64::try_from(bytes.len()).is_ok_and(|len| len <= MAX_SUBTITLE_BYTES)
        && let Ok(Some(sanitized)) =
            tokio::task::spawn_blocking(move || srt::srt_bytes_to_webvtt(&bytes)).await
    {
        if tokio::fs::write(&tmp_path, sanitized.as_bytes())
            .await
            .is_ok()
            && tokio::fs::rename(&tmp_path, cache_path).await.is_ok()
        {
            if let Err(err) =
                upsert_subtitle_cache(state, media_file_id, track.index, &track.codec, cache_path)
                    .await
            {
                tracing::warn!(error = %err, media_file_id, stream_index = track.index, "record subtitle cache row");
            }
            return Ok(Bytes::from(sanitized));
        }
        remove_tmp(&tmp_path).await;
    }
    let input_string = input.to_string_lossy();
    let tmp_string = tmp_path.to_string_lossy();
    let args = vtt_extract_args(&input_string, embedded_stream, &tmp_string);
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            return Err(err);
        }
    };
    if !outcome.success {
        remove_tmp(&tmp_path).await;
        tracing::error!(media_file_id, stream_index = track.index, log = %outcome.stderr, "subtitle extraction failed");
        return Err(AppError::internal("failed to extract subtitle track"));
    }
    let raw = match read_bounded_string(&tmp_path, MAX_SUBTITLE_BYTES).await {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            remove_tmp(&tmp_path).await;
            return Err(AppError::validation("subtitle file is too large"));
        }
        Err(err) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(error = %err, media_file_id, stream_index = track.index, "read extracted subtitle");
            return Err(AppError::internal("failed to extract subtitle track"));
        }
    };
    let Some(sanitized) = sanitize_webvtt(&raw) else {
        remove_tmp(&tmp_path).await;
        tracing::error!(
            media_file_id,
            stream_index = track.index,
            "extracted subtitle was not WebVTT"
        );
        return Err(AppError::internal(
            "subtitle extraction produced invalid WebVTT",
        ));
    };
    if let Err(err) = tokio::fs::write(&tmp_path, sanitized.as_bytes()).await {
        remove_tmp(&tmp_path).await;
        tracing::error!(error = %err, "write extracted subtitle");
        return Err(AppError::internal("failed to extract subtitle track"));
    }
    if let Err(err) = tokio::fs::rename(&tmp_path, cache_path).await {
        remove_tmp(&tmp_path).await;
        tracing::error!(error = %err, "cache extracted subtitle");
        return Err(AppError::internal("failed to cache subtitle track"));
    }
    if let Err(err) =
        upsert_subtitle_cache(state, media_file_id, track.index, &track.codec, cache_path).await
    {
        tracing::warn!(error = %err, media_file_id, stream_index = track.index, "record subtitle cache row");
    }
    Ok(Bytes::from(sanitized))
}
