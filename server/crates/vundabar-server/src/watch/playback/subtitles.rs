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

use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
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
#[path = "subtitles_vtt.rs"]
mod vtt;

pub(crate) use extract::raw_subtitle_spec;
use extract::{
    MAX_SUBTITLE_BYTES, batch_raw_extract_args, raw_extract_args, remove_tmp, run_ffmpeg,
    vtt_extract_args,
};
use singleflight::SingleFlight;
use vtt::sanitize_webvtt;

/// In-flight WebVTT conversions keyed by their cache path.
static VTT_FLIGHT: OnceLock<SingleFlight<PathBuf, String>> = OnceLock::new();
/// In-flight raw subtitle extractions keyed by their cache path.
static RAW_FLIGHT: OnceLock<SingleFlight<PathBuf, Vec<u8>>> = OnceLock::new();
/// Single-pass batch extraction of all embedded text subtitle tracks for a
/// media file, keyed by `media_file_id`.
static RAW_BATCH_FLIGHT: OnceLock<SingleFlight<i64, ()>> = OnceLock::new();
/// Bounds concurrent background pre-warm tasks spawned from `PlaybackInfo`.
static PREWARM_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn vtt_flight() -> &'static SingleFlight<PathBuf, String> {
    VTT_FLIGHT.get_or_init(SingleFlight::new)
}

fn raw_flight() -> &'static SingleFlight<PathBuf, Vec<u8>> {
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

fn subtitle_response(body: Body, content_type: &'static str, len: Option<u64>) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Some(len) = len
        && let Ok(value) = HeaderValue::from_str(&len.to_string())
    {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    response
}

fn vtt_response(text: String) -> Response {
    subtitle_response(Body::from(text), "text/vtt; charset=utf-8", None)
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

/// Read a regular file into memory strictly capped at `max_bytes`.
async fn read_bounded_bytes(path: &FsPath, max_bytes: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt as _;
    let err_limit = || std::io::Error::new(std::io::ErrorKind::InvalidData, "file exceeds limit");
    let file = tokio::fs::File::open(path).await?;
    let meta = file.metadata().await?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if meta.len() > max_bytes {
        return Err(err_limit());
    }
    let mut buf = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .await?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(err_limit());
    }
    Ok(buf)
}

async fn read_bounded_string(path: &FsPath, max_bytes: u64) -> std::io::Result<String> {
    String::from_utf8(read_bounded_bytes(path, max_bytes).await?)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
}

/// Open a regular non-empty file for streaming via `ReaderStream`.
pub(super) async fn open_streamable_file(
    path: &FsPath,
) -> std::io::Result<Option<(tokio::fs::File, u64)>> {
    let file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let meta = file.metadata().await?;
    Ok((meta.is_file() && meta.len() > 0).then_some((file, meta.len())))
}

fn raw_response(bytes: Vec<u8>, content_type: &'static str) -> Response {
    subtitle_response(Body::from(bytes), content_type, None)
}

fn raw_stream_response(file: tokio::fs::File, len: u64, content_type: &'static str) -> Response {
    let cap = super::stream_io::DEFAULT_STREAM_CHUNK_BYTES;
    subtitle_response(
        Body::from_stream(ReaderStream::with_capacity(file, cap)),
        content_type,
        Some(len),
    )
}

/// GET `/api/v1/watch/subtitles/{media_file_id}/{stream_index}` — WebVTT by
/// default, or unmodified raw subtitle bytes when `?format=raw` is passed.
pub(crate) async fn get_subtitle(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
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
        return resolve_subtitle_raw(&state, &media, &library, &track, &tracks).await;
    }
    let vtt = resolve_subtitle_vtt(&state, &media, &library, &track, &tracks).await?;
    Ok(vtt_response(vtt))
}

async fn resolve_subtitle_raw(
    state: &AppState,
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
        let path = resolve_external_subtitle(raw_path, library).await?;
        let Some((file, len)) = open_streamable_file(&path)
            .await
            .map_err(|_| AppError::internal("failed to read subtitle file"))?
        else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        if len > MAX_SUBTITLE_BYTES {
            return Err(AppError::validation("subtitle file is too large"));
        }
        return Ok(raw_stream_response(file, len, mime));
    }
    let cache_path = raw_subtitle_cache_path(state, media.id, track.index, ext);
    if let Ok(Some((file, len))) = open_streamable_file(&cache_path).await {
        return Ok(raw_stream_response(file, len, mime));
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
        if let Ok(Some((file, len))) = open_streamable_file(&cache_path).await {
            return Ok(raw_stream_response(file, len, mime));
        }
    }
    let bytes = raw_flight()
        .run(cache_path.clone(), || async {
            extract_raw_subtitle(media, track, &cache_path, format).await
        })
        .await?;
    Ok(raw_response(bytes, mime))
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

async fn extract_missing_raw_batch(
    media: &MediaFileRow,
    cache_dir: &FsPath,
    embedded: &[(i32, &'static str, PathBuf)],
) -> AppResult<()> {
    let mut missing: Vec<(i32, &'static str, PathBuf, PathBuf)> = Vec::new();
    for &(stream_index, format, ref cache_path) in embedded {
        let cached = tokio::fs::metadata(cache_path)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if cached {
            continue;
        }
        let tmp_path = temp_extract_path(cache_dir, media.id, stream_index, "raw")?;
        missing.push((stream_index, format, tmp_path, cache_path.clone()));
    }
    if missing.is_empty() {
        return Ok(());
    }
    tokio::fs::create_dir_all(cache_dir).await?;
    let tmp_strings: Vec<(i32, &'static str, String)> = missing
        .iter()
        .map(|(idx, fmt, tmp, _)| (*idx, *fmt, tmp.to_string_lossy().into_owned()))
        .collect();
    let arg_refs: Vec<(i32, &str, &str)> = tmp_strings
        .iter()
        .map(|(idx, fmt, tmp)| (*idx, *fmt, tmp.as_str()))
        .collect();
    let args = batch_raw_extract_args(&media.fs_path, &arg_refs);
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            for (_, _, tmp, _) in &missing {
                remove_tmp(tmp).await;
            }
            return Err(err);
        }
    };
    if !outcome.success {
        for (_, _, tmp, _) in &missing {
            remove_tmp(tmp).await;
        }
        tracing::warn!(
            media_file_id = media.id,
            count = missing.len(),
            log = %outcome.stderr,
            "batch raw subtitle extraction failed"
        );
        return Err(AppError::internal("failed to extract subtitle tracks"));
    }
    for (_, _, tmp, cache_path) in &missing {
        let non_empty = tokio::fs::metadata(tmp)
            .await
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
        if !non_empty {
            remove_tmp(tmp).await;
            continue;
        }
        if let Err(err) = tokio::fs::rename(tmp, cache_path).await {
            remove_tmp(tmp).await;
            tracing::warn!(
                error = %err,
                media_file_id = media.id,
                path = %cache_path.display(),
                "cache batch-extracted raw subtitle"
            );
        }
    }
    Ok(())
}

async fn extract_raw_subtitle(
    media: &MediaFileRow,
    track: &SubtitleTrack,
    cache_path: &FsPath,
    format: &str,
) -> AppResult<Vec<u8>> {
    // Another flight may have completed between the caller's cache probe and
    // this leader's execution; re-check before spawning FFmpeg.
    if let Ok(bytes) = read_bounded_bytes(cache_path, MAX_SUBTITLE_BYTES).await
        && !bytes.is_empty()
    {
        return Ok(bytes);
    }
    let Some(cache_dir) = cache_path.parent() else {
        return Err(AppError::internal("invalid subtitle cache path"));
    };
    tokio::fs::create_dir_all(cache_dir).await?;
    let tmp_path = temp_extract_path(cache_dir, media.id, track.index, "raw")?;
    let tmp_string = tmp_path.to_string_lossy();
    let args = raw_extract_args(&media.fs_path, track.index, format, &tmp_string);
    let outcome = match run_ffmpeg(&args).await {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_tmp(&tmp_path).await;
            return Err(err);
        }
    };
    if !outcome.success {
        remove_tmp(&tmp_path).await;
        tracing::error!(media_file_id = media.id, stream_index = track.index, log = %outcome.stderr, "raw subtitle extraction failed");
        return Err(AppError::internal("failed to extract raw subtitle track"));
    }
    let bytes = match read_bounded_bytes(&tmp_path, MAX_SUBTITLE_BYTES).await {
        Ok(bytes) if !bytes.is_empty() => bytes,
        Ok(_) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(
                media_file_id = media.id,
                stream_index = track.index,
                "raw subtitle extraction produced no data"
            );
            return Err(AppError::internal("failed to extract raw subtitle track"));
        }
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            remove_tmp(&tmp_path).await;
            return Err(AppError::validation("subtitle file is too large"));
        }
        Err(err) => {
            remove_tmp(&tmp_path).await;
            tracing::error!(error = %err, media_file_id = media.id, stream_index = track.index, "read extracted raw subtitle");
            return Err(AppError::internal(
                "failed to read extracted subtitle track",
            ));
        }
    };
    if let Err(err) = tokio::fs::rename(&tmp_path, cache_path).await {
        // The bytes are valid even if caching failed; serve them and let a
        // later request try to populate the cache again.
        remove_tmp(&tmp_path).await;
        tracing::warn!(error = %err, media_file_id = media.id, stream_index = track.index, "cache raw subtitle track");
    }
    Ok(bytes)
}

async fn resolve_subtitle_vtt(
    state: &AppState,
    media: &MediaFileRow,
    library: &LibraryRow,
    track: &SubtitleTrack,
    all_tracks: &[SubtitleTrack],
) -> AppResult<String> {
    if track.is_external {
        let Some(raw_path) = track.path.as_deref() else {
            return Err(AppError::not_found("subtitle file is not available"));
        };
        let path = resolve_external_subtitle(raw_path, library).await?;
        let codec = track.codec.to_ascii_lowercase();
        let is_webvtt = matches!(codec.as_str(), "webvtt" | "vtt")
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vtt"));
        if is_webvtt {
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
            return sanitize_webvtt(&raw)
                .ok_or_else(|| AppError::validation("subtitle file is not valid WebVTT"));
        }
        let cache_path = subtitle_cache_path(state, media.id, track.index);
        return cached_convert_vtt(state, media.id, track, &cache_path, &path, None).await;
    }

    let cache_path = subtitle_cache_path(state, media.id, track.index);
    if let Some(vtt) = read_cached_subtitle(state, media.id, track.index, &cache_path).await? {
        return Ok(vtt);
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
            return cached_convert_vtt(state, media.id, track, &cache_path, &raw_cache, None).await;
        }
    }

    let media_path = FsPath::new(&media.fs_path);
    cached_convert_vtt(
        state,
        media.id,
        track,
        &cache_path,
        media_path,
        Some(track.index),
    )
    .await
}

/// Resolve an external subtitle file inside the owning library root and apply
/// the size/type gates shared by raw and WebVTT serving.
async fn resolve_external_subtitle(raw_path: &FsPath, library: &LibraryRow) -> AppResult<PathBuf> {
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
    Ok(path)
}

/// External subtitle files must resolve inside the owning library root.
async fn verify_within_library(path: &FsPath, library: &LibraryRow) -> AppResult<PathBuf> {
    let root = PathBuf::from(&library.root_path);
    let candidate = path.to_path_buf();
    tokio::task::spawn_blocking(move || crate::paths::canonical_within(&root, &candidate))
        .await
        .map_err(|_| AppError::not_found("subtitle file is not available"))?
        .ok_or_else(|| AppError::not_found("subtitle file is not available"))
}

async fn read_cached_subtitle(
    state: &AppState,
    media_file_id: i64,
    stream_index: i32,
    fallback_path: &FsPath,
) -> AppResult<Option<String>> {
    let row = sqlx::query(
        "SELECT cache_path, format FROM subtitle_cache WHERE media_file_id = ?1 AND stream_index = ?2",
    )
    .bind(media_file_id)
    .bind(stream_index)
    .fetch_optional(state.db.media())
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let format: String = row.try_get("format")?;
    if format != "vtt" {
        return Ok(None);
    }
    let stored: String = row.try_get("cache_path")?;
    let path = if stored.is_empty() {
        fallback_path.to_path_buf()
    } else {
        PathBuf::from(stored)
    };
    let Ok(raw) = read_bounded_string(&path, MAX_SUBTITLE_BYTES).await else {
        return Ok(None);
    };
    Ok(sanitize_webvtt(&raw))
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

async fn cached_convert_vtt(
    state: &AppState,
    media_file_id: i64,
    track: &SubtitleTrack,
    cache_path: &FsPath,
    input: &FsPath,
    embedded_stream: Option<i32>,
) -> AppResult<String> {
    // Fast path: a cache hit never takes the single-flight map lock and never
    // spawns FFmpeg.
    if let Some(vtt) = read_cached_subtitle(state, media_file_id, track.index, cache_path).await? {
        return Ok(vtt);
    }
    vtt_flight()
        .run(cache_path.to_path_buf(), || async {
            // A previous flight may have populated the cache between our fast
            // path check and joining this flight.
            if let Some(vtt) =
                read_cached_subtitle(state, media_file_id, track.index, cache_path).await?
            {
                return Ok(vtt);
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
        .await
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
) -> AppResult<String> {
    let Some(cache_dir) = cache_path.parent() else {
        return Err(AppError::internal("invalid subtitle cache path"));
    };
    tokio::fs::create_dir_all(cache_dir).await?;

    let tmp_path = temp_extract_path(cache_dir, media_file_id, track.index, "")?;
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
    Ok(sanitized)
}
