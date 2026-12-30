//! Playback planner: negotiates DirectPlay / Remux / AudioTranscode /
//! HwTranscode / SwTranscode for a Watch item and returns the full
//! `PlaybackInfo` contract (streams, chapters, segments, subtitle tracks,
//! font attachments, direct/HLS URLs and the decision reason).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use sqlx::Row;
use vundabar_types::{
    FontAttachmentDto, HlsInfoDto, PlaybackInfo, PlaybackInfoRequest, PlaybackTier,
    SubtitleTrackDto, WatchChapterDto, WatchSegmentDto, WatchStreamDto,
};

use crate::auth::acl::{AuthContext, Credential};
use crate::auth::extractors::AuthUser;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::watch::access::require_item_access;

use super::codec::{self, HwKind};
use super::external::{SubtitleTrack, collect_subtitle_tracks};
use super::ffmpeg_caps::ServerMediaCaps;
use super::media::{self, MediaFileRow, StreamRow, load_streams, parse_id_i64};
use super::playback_trace::PlaybackTrace;
use super::selection;
use super::sessions::{AudioMode, NewSession, SessionPlan, VideoMode};
use super::ticket::CachedMediaMeta;

/// Planner routes (mounted under `/api/v1`).
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/watch/items/{id}/playback-info",
        post(playback_info),
    )
}

const DIRECT_PREWARM_DELAY: Duration = Duration::from_secs(3);

fn tier_label(tier: PlaybackTier) -> &'static str {
    match tier {
        PlaybackTier::DirectPlay => "direct_play",
        PlaybackTier::Remux => "remux",
        PlaybackTier::AudioTranscode => "audio_transcode",
        PlaybackTier::HwTranscode => "hw_transcode",
        PlaybackTier::SwTranscode => "sw_transcode",
    }
}

async fn playback_info(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(raw_id): Path<String>,
    body: Bytes,
) -> AppResult<Json<PlaybackInfo>> {
    let trace = PlaybackTrace::from_env("playback_info");
    let item_id = parse_id_i64(&raw_id, "watch item")?;
    let request = parse_playback_request(&body)?;
    let info = plan_playback_inner(&state, &auth, item_id, request, &trace).await?;
    let warm_subs = info.subtitle_streams.iter().any(|stream| {
        !stream.is_external && !codec::subtitle_codec_requires_burn_in(&stream.codec)
    });
    let warm_fonts = !info.fonts.is_empty();
    if warm_subs || warm_fonts {
        if info.tier == PlaybackTier::DirectPlay {
            // Defer Direct Play prewarm so initial range/seek I/O gets priority.
            let prewarm_state = Arc::clone(&state);
            let media_file_id = info.media_file_id;
            tokio::spawn(async move {
                tokio::time::sleep(DIRECT_PREWARM_DELAY).await;
                super::subtitles::spawn_media_prewarm(
                    prewarm_state,
                    media_file_id,
                    warm_subs,
                    warm_fonts,
                );
            });
        } else {
            super::subtitles::spawn_media_prewarm(
                Arc::clone(&state),
                info.media_file_id,
                warm_subs,
                warm_fonts,
            );
        }
    }
    trace.finish(tier_label(info.tier));
    Ok(Json(info))
}

/// Accept an empty body (or `{}`) as the default request; malformed JSON maps
/// to the typed validation envelope instead of axum's plain-text rejection.
fn parse_playback_request(body: &Bytes) -> AppResult<PlaybackInfoRequest> {
    if body.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Ok(PlaybackInfoRequest::default());
    }
    serde_json::from_slice::<PlaybackInfoRequest>(body)
        .map_err(|err| AppError::validation(format!("invalid playback request: {err}")))
}

/// Build the playback plan for `item_id` (enforces `read:watch` + item ACL).
pub async fn plan_playback(
    state: &AppState,
    auth: &AuthContext,
    item_id: i64,
    req: PlaybackInfoRequest,
) -> AppResult<PlaybackInfo> {
    let trace = PlaybackTrace::from_env("plan_playback");
    let info = plan_playback_inner(state, auth, item_id, req, &trace).await?;
    trace.finish(tier_label(info.tier));
    Ok(info)
}

async fn plan_playback_inner(
    state: &AppState,
    auth: &AuthContext,
    item_id: i64,
    req: PlaybackInfoRequest,
    trace: &PlaybackTrace,
) -> AppResult<PlaybackInfo> {
    let (item, _library) = require_item_access(&state.db, auth, item_id).await?;
    trace.mark("access");
    let mut media = media::load_primary_media_file(&state.db, item_id)
        .await?
        .ok_or_else(|| AppError::validation("watch item has no playable media file"))?;
    trace.mark("media_load");
    let ((), mut streams, chapters, segments, mut fonts) = tokio::try_join!(
        ensure_media_available(&media),
        load_streams(&state.db, media.id),
        load_chapters(&state.db, media.id),
        load_segments(&state.db, media.id),
        load_fonts(&state.db, media.id),
    )?;
    trace.mark("meta_parallel");
    let has_video_stream = streams.iter().any(|row| row.kind == "video");
    let reprobed =
        media::ensure_fresh_probe_nonblocking(Arc::clone(&state.db), &mut media, has_video_stream)
            .await?;
    if reprobed {
        streams = load_streams(&state.db, media.id).await?;
        fonts = load_fonts(&state.db, media.id).await?;
    }
    trace.mark("reprobe");
    let source_path = PathBuf::from(&media.fs_path);

    let video_rows: Vec<&StreamRow> = streams.iter().filter(|row| row.kind == "video").collect();
    let audio_rows: Vec<&StreamRow> = streams.iter().filter(|row| row.kind == "audio").collect();
    let Some(video) = video_rows.first().copied() else {
        return Err(AppError::validation("media file has no video stream"));
    };

    let selected_audio_pos = selection::select_audio(
        &audio_rows,
        req.audio_stream_index,
        req.preferred_audio_language.as_deref(),
    );
    let selected_audio = selected_audio_pos.and_then(|pos| audio_rows.get(pos).copied());
    let selected_audio_index = selected_audio.map(|stream| stream.stream_index);
    let audio_ordinal = selected_audio_pos.and_then(|pos| u32::try_from(pos).ok());

    let tracks = collect_subtitle_tracks(&streams, &source_path).await;
    trace.mark("subtitles");
    let video_streams: Vec<WatchStreamDto> = video_rows.iter().map(|row| row.to_dto()).collect();
    let audio_streams: Vec<WatchStreamDto> = audio_rows.iter().map(|row| row.to_dto()).collect();
    let subtitle_streams: Vec<WatchStreamDto> = tracks.iter().map(SubtitleTrack::to_dto).collect();
    let subtitle_tracks: Vec<SubtitleTrackDto> = tracks
        .iter()
        .map(|track| subtitle_track_dto(media.id, track))
        .collect();
    let subtitle_mode = req.subtitle_mode.unwrap_or_default();
    let selected_subtitle_index = selection::select_subtitle_for_audio(
        &tracks,
        req.subtitle_stream_index,
        req.preferred_subtitle_language.as_deref(),
        selected_audio.and_then(|stream| stream.language.as_deref()),
        subtitle_mode,
    );
    // Explicitly selected image-based subtitles (PGS/VobSub/DVD/DVB) cannot be
    // converted to WebVTT: burn them into a forced H.264/AAC video transcode.
    // Auto/always/forced modes never select these tracks (selection.rs), so
    // only an explicit request reaches this branch.
    let burn_in_track = selected_subtitle_index
        .and_then(|index| tracks.iter().find(|track| track.index == index))
        .filter(|track| track.requires_burn_in());
    let burn_in_requested = burn_in_track.is_some();
    let burn_in_subtitle_ordinal =
        burn_in_track.and_then(|track| embedded_subtitle_ordinal(&streams, track));

    let max_height = req.max_height.filter(|height| *height > 0);
    let force_transcode = req.force_transcode.unwrap_or(false);
    let force_software_transcode = req.force_software_transcode.unwrap_or(false);
    let server_caps = if needs_server_media_caps(
        video,
        selected_audio,
        &req,
        force_transcode,
        force_software_transcode,
        burn_in_requested,
    ) {
        super::ffmpeg_caps::server_media_caps().await
    } else {
        ServerMediaCaps::default()
    };
    let compat = super::compat_matrix::evaluate_compat(
        video,
        selected_audio,
        &audio_rows,
        &req,
        server_caps,
    );
    trace.mark("compat");
    let audio_codec = selected_audio.map(|stream| stream.codec.as_str());
    let audio_browser_ok = !compat.audio_requires_transcode;
    let audio_fmp4_copy_ok = audio_codec.is_none_or(codec::is_fmp4_audio_copy_codec);
    let client_video_ok = codec::is_client_video_codec_supported(
        &video.codec,
        video.profile.as_deref(),
        req.supported_video_codecs.as_deref(),
    );
    let needs_downscale =
        max_height.is_some_and(|limit| video.height.is_some_and(|height| height > limit));
    let est_bitrate = estimate_bandwidth(&media, PlaybackTier::Remux);
    let exceeds_bitrate = req
        .max_bitrate_bps
        .filter(|cap| *cap > 0)
        .is_some_and(|cap| est_bitrate > cap);
    let needs_video_transcode = force_transcode
        || force_software_transcode
        || !client_video_ok
        || needs_downscale
        || exceeds_bitrate
        || burn_in_requested
        || compat.video_requires_transcode;
    let needs_dovi_strip =
        compat.video_compat == super::compat_matrix::VideoCompatAction::StripDoviToHdr10;
    let audio_transcode_mode = AudioMode::Transcode(compat.audio_target);
    let audio_target_desc = format!(
        "{} {}ch {}k",
        compat.audio_target.codec.label(),
        compat.audio_target.channels,
        compat.audio_target.bitrate_kbps
    );
    let default_audio_pos = audio_rows
        .iter()
        .position(|stream| stream.is_default)
        .unwrap_or(0);
    let supports_multi_audio_direct = req.supports_multi_audio_direct.unwrap_or(false);
    let audio_is_default_selection =
        audio_rows.is_empty() || selected_audio_pos == Some(default_audio_pos);
    let container_direct =
        codec::is_client_container_supported(&media.container, req.supported_containers.as_deref())
            && !needs_dovi_strip;
    let audio_name = selected_audio.map_or("no", |stream| stream.codec.as_str());

    let (tier, video_mode, audio_mode, reason) = if needs_video_transcode {
        let burn_in_note = if burn_in_requested {
            " with subtitle burn-in overlay"
        } else {
            ""
        };
        let tonemap_backend = match compat.video_compat {
            super::compat_matrix::VideoCompatAction::TonemapToSdr(b) => Some(b),
            _ => None,
        };
        let why = video_transcode_why(
            &video.codec,
            video.height,
            max_height,
            needs_downscale,
            client_video_ok,
            force_transcode,
            force_software_transcode,
            burn_in_requested
                .then_some(selected_subtitle_index)
                .flatten(),
            tonemap_backend,
        );
        let hw_kind = if force_software_transcode {
            None
        } else {
            codec::resolve_hw_kind(&state.config.hw_transcode).await
        };
        if let Some(hw_kind) = hw_kind {
            (
                PlaybackTier::HwTranscode,
                VideoMode::Hw(hw_kind),
                audio_transcode_mode,
                format!(
                    "{why}; transcoding video to H.264 with the hardware {} encoder and audio to {audio_target_desc} in fMP4 HLS{burn_in_note}",
                    hw_kind.label()
                ),
            )
        } else {
            let hw_note =
                software_encoder_note(&state.config.hw_transcode, force_software_transcode);
            (
                PlaybackTier::SwTranscode,
                VideoMode::Sw,
                audio_transcode_mode,
                format!(
                    "{why}; transcoding video with libx264 and audio to {audio_target_desc} in fMP4 HLS{hw_note}{burn_in_note}"
                ),
            )
        }
    } else if !audio_browser_ok {
        let audio_why = if req.supported_audio_codecs.is_some() {
            format!("audio codec '{audio_name}' is not supported by the client")
        } else {
            format!("audio codec '{audio_name}' is not browser-compatible")
        };
        (
            PlaybackTier::AudioTranscode,
            VideoMode::Copy,
            audio_transcode_mode,
            format!(
                "{audio_why}; copying {} video and transcoding audio to {audio_target_desc} in fMP4 HLS",
                video.codec
            ),
        )
    } else if container_direct && (audio_is_default_selection || supports_multi_audio_direct) {
        (
            PlaybackTier::DirectPlay,
            VideoMode::Copy,
            AudioMode::Copy,
            format!(
                "{} container with client-compatible {} video and {} audio; serving the original file directly",
                media.container, video.codec, audio_name
            ),
        )
    } else if !audio_fmp4_copy_ok {
        (
            PlaybackTier::AudioTranscode,
            VideoMode::Copy,
            audio_transcode_mode,
            format!(
                "audio codec '{audio_name}' cannot be stream-copied into fMP4; copying {} video and transcoding audio to {audio_target_desc}",
                video.codec
            ),
        )
    } else {
        let why = if !container_direct && !audio_is_default_selection {
            format!(
                "'{}' container is not directly playable and a non-default audio stream is selected",
                media.container
            )
        } else if !container_direct {
            format!(
                "'{}' container is not directly playable in the browser",
                media.container
            )
        } else {
            "non-default audio stream selected".to_owned()
        };
        (
            PlaybackTier::Remux,
            VideoMode::Copy,
            AudioMode::Copy,
            format!(
                "{why}; remuxing {} video and {} audio into fMP4 HLS without re-encoding",
                video.codec, audio_name
            ),
        )
    };

    let codecs: Option<String> = match tier {
        PlaybackTier::DirectPlay => None,
        PlaybackTier::Remux | PlaybackTier::AudioTranscode => {
            let video_codec =
                codec::video_codec_string(&video.codec, video.profile.as_deref(), video.level);
            let audio_codec = match audio_mode {
                AudioMode::Copy => {
                    selected_audio.and_then(|stream| codec::audio_codec_string(&stream.codec))
                }
                AudioMode::Transcode(_) => {
                    selected_audio.map(|_| audio_mode.transcode_codec_string())
                }
            };
            codec::join_codecs(video_codec, audio_codec)
        }
        PlaybackTier::HwTranscode | PlaybackTier::SwTranscode => {
            let audio_codec = selected_audio.map(|_| audio_mode.transcode_codec_string());
            codec::join_codecs(Some(codec::TRANSCODE_VIDEO_CODECS.to_owned()), audio_codec)
        }
    };

    let mut direct_url: Option<String> = None;
    let mut hls_url: Option<String> = None;
    let mut hls: Option<HlsInfoDto> = None;
    let mut session_id: Option<String> = None;
    let mut hls_start_ms: Option<i64> = None;
    if tier == PlaybackTier::DirectPlay {
        let credential_id = match auth.credential {
            Credential::Session { session_id, .. } => session_id,
            Credential::ApiKey { key_id } => key_id,
        };
        let meta = CachedMediaMeta {
            media_file_id: media.id,
            item_id: media.item_id,
            library_id: item.library_id,
            fs_path: media.fs_path.clone(),
            fs_size: media.fs_size,
            container: media.container.clone(),
        };
        let url = if let Some(ticket) =
            state
                .playback_tickets
                .issue(&state.db, auth.account.id, credential_id, meta)
        {
            format!("/api/v1/watch/stream/direct/{}?ticket={ticket}", media.id)
        } else {
            format!("/api/v1/watch/stream/direct/{}", media.id)
        };
        direct_url = Some(url);
        trace.mark("ticket");
    } else {
        // The VOD playlist always starts at movie time 0; `start_ms` only
        // selects the initial on-demand segment (`-start_number N`, `-ss N*6`).
        // `hls_start_ms` stays `Some(0)` for wire compatibility.
        let start_ms = normalize_start(req.start_position_ms, media.duration_ms);
        hls_start_ms = Some(0);
        let scale_height = if needs_downscale { max_height } else { None };
        let (out_width, out_height) = output_dimensions(video, scale_height);
        let session_video_compat = match video_mode {
            VideoMode::Copy => compat.video_compat,
            VideoMode::Sw | VideoMode::Hw(_) => match compat.video_compat {
                super::compat_matrix::VideoCompatAction::TonemapToSdr(backend) => {
                    let hw = match video_mode {
                        VideoMode::Hw(kind) => Some(kind),
                        VideoMode::Copy | VideoMode::Sw => None,
                    };
                    super::compat_matrix::VideoCompatAction::TonemapToSdr(
                        super::compat_matrix::resolve_compatible_tonemap(
                            backend,
                            hw,
                            burn_in_requested,
                            Some(server_caps),
                        ),
                    )
                }
                other => other,
            },
        };
        let plan = SessionPlan {
            source_path,
            audio_ordinal,
            start_ms,
            duration_ms: media.duration_ms,
            video: video_mode,
            audio: audio_mode,
            source_video_codec: video.codec.clone(),
            source_audio_codec: selected_audio.map(|stream| stream.codec.clone()),
            scale_height,
            width: out_width,
            height: out_height,
            bandwidth_bps: estimate_bandwidth(&media, tier),
            codecs: codecs.clone(),
            burn_in_subtitle_ordinal,
            video_compat: session_video_compat,
            video_range: compat.hls_video_range.map(str::to_owned),
        };
        let session = state
            .transcode
            .create_session(NewSession {
                owner_account_id: auth.account.id,
                item_id: media.item_id,
                library_id: item.library_id,
                media_file_id: media.id,
                tier,
                plan,
            })
            .await?;
        let master_url = format!("/api/v1/watch/stream/hls/{}/master.m3u8", session.id);
        let playlist_url = format!("/api/v1/watch/stream/hls/{}/stream.m3u8", session.id);
        let expires_at = session.expires_at();
        session_id = Some(session.id.clone());
        hls_url = Some(master_url.clone());
        hls = Some(HlsInfoDto {
            session_id: session.id.clone(),
            master_url,
            playlist_url,
            segment_format: "fmp4".to_owned(),
            codecs: codecs.clone(),
            expires_at,
        });
        trace.mark("session");
    }

    Ok(PlaybackInfo {
        item_id: media.item_id,
        media_file_id: media.id,
        tier,
        reason,
        duration_ms: media.duration_ms,
        direct_url,
        hls_url,
        hls,
        video_streams,
        audio_streams,
        subtitle_streams,
        selected_audio_index,
        selected_subtitle_index,
        subtitle_tracks,
        fonts,
        chapters,
        segments,
        session_id,
        hls_start_ms,
        container: Some(media.container),
        size_bytes: Some(media.fs_size),
        overall_bitrate_bps: media.bit_rate,
        pipeline: Some(compat.pipeline),
        fallback_ladder: compat.fallback_ladder,
    })
}

fn subtitle_track_dto(media_file_id: i64, track: &SubtitleTrack) -> SubtitleTrackDto {
    SubtitleTrackDto {
        index: track.index,
        language: track.language.clone(),
        title: track.title.clone(),
        codec: track.codec.clone(),
        format: "vtt".to_owned(),
        is_default: track.is_default,
        is_forced: track.is_forced,
        requires_burn_in: track.requires_burn_in(),
        url: format!("/api/v1/watch/subtitles/{media_file_id}/{}", track.index),
        raw_url: matches!(
            track.codec.trim().to_ascii_lowercase().as_str(),
            "ass" | "ssa"
        )
        .then(|| {
            format!(
                "/api/v1/watch/subtitles/{media_file_id}/{}?format=raw",
                track.index
            )
        }),
    }
}

/// Zero-based ordinal of an embedded container subtitle stream (the `s`
/// stream specifier in `[0:s:<ordinal>]` for FFmpeg overlay burn-in).
/// External subtitle files are not container streams and yield `None`.
fn embedded_subtitle_ordinal(streams: &[StreamRow], track: &SubtitleTrack) -> Option<u32> {
    if track.is_external {
        return None;
    }
    streams
        .iter()
        .filter(|stream| stream.kind == "subtitle" && !stream.is_external)
        .position(|stream| stream.stream_index == track.index)
        .and_then(|position| u32::try_from(position).ok())
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal reason builder mirrors the independent planner negotiation factors"
)]
fn video_transcode_why(
    video_codec: &str,
    video_height: Option<i32>,
    max_height: Option<i32>,
    needs_downscale: bool,
    client_video_ok: bool,
    force_transcode: bool,
    force_software_transcode: bool,
    burn_in_subtitle_index: Option<i32>,
    tonemap_backend: Option<super::compat_matrix::TonemapBackend>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if needs_downscale {
        parts.push(format!(
            "max_height {} requires downscaling from {}p",
            max_height.unwrap_or_default(),
            video_height.unwrap_or_default()
        ));
    }
    if !client_video_ok {
        parts.push(format!(
            "video codec '{video_codec}' is not browser-compatible"
        ));
    }
    if force_transcode {
        parts.push("force_transcode requested H.264/AAC transcoding".to_owned());
    }
    if force_software_transcode {
        parts.push("force_software_transcode requested software H.264 transcoding".to_owned());
    }
    if let Some(index) = burn_in_subtitle_index {
        parts.push(format!(
            "subtitle stream {index} is image-based and requires burn-in"
        ));
    }
    if let Some(backend) = tonemap_backend {
        parts.push(format!(
            "HDR/Dolby Vision tone mapping to SDR (backend: {})",
            backend.as_str()
        ));
    }
    parts.join("; ")
}

fn software_encoder_note(configured_hw: &str, force_software_transcode: bool) -> String {
    let configured = HwKind::parse(configured_hw);
    if force_software_transcode {
        if configured.is_some() {
            format!(
                " (configured hardware encoder '{configured_hw}' bypassed by force_software_transcode)"
            )
        } else {
            " (force_software_transcode)".to_owned()
        }
    } else if configured.is_some() {
        format!(" (configured hardware encoder '{configured_hw}' is unavailable; using software)")
    } else {
        String::new()
    }
}

fn normalize_start(start_ms: Option<i64>, duration_ms: i64) -> i64 {
    let start = start_ms.unwrap_or(0);
    if start <= 0 {
        return 0;
    }
    if duration_ms > 0 {
        return start.min((duration_ms - 250).max(0));
    }
    start
}

fn output_dimensions(video: &StreamRow, scale_height: Option<i32>) -> (Option<i32>, Option<i32>) {
    match (video.width, video.height, scale_height) {
        (Some(width), Some(height), Some(target)) if width > 0 && height > 0 && target > 0 => {
            let scaled = (i64::from(width) * i64::from(target) / i64::from(height)) / 2 * 2;
            let scaled = i32::try_from(scaled.max(2)).unwrap_or(width);
            (Some(scaled), Some(target))
        }
        _ => (video.width, video.height),
    }
}

fn estimate_bandwidth(media: &MediaFileRow, tier: PlaybackTier) -> u64 {
    if matches!(tier, PlaybackTier::HwTranscode | PlaybackTier::SwTranscode) {
        return 2_500_000;
    }
    let bytes = u64::try_from(media.fs_size.max(0)).unwrap_or(0);
    let duration = u64::try_from(media.duration_ms.max(1)).unwrap_or(1);
    (bytes.saturating_mul(8_000) / duration).clamp(256_000, 50_000_000)
}

async fn ensure_media_available(media: &MediaFileRow) -> AppResult<()> {
    match tokio::fs::metadata(&media.fs_path).await {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(AppError::not_found("media file is not available")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::not_found("media file is not available"))
        }
        Err(err) => {
            tracing::error!(error = %err, media_file_id = media.id, "stat media file");
            Err(AppError::internal("media file is not readable"))
        }
    }
}

/// Whether `compat_matrix::evaluate_compat` can inspect `ServerMediaCaps`.
/// Pure SDR Direct Play / Remux paths skip probing `ffmpeg` completely.
fn needs_server_media_caps(
    video: &StreamRow,
    selected_audio: Option<&StreamRow>,
    req: &PlaybackInfoRequest,
    force_transcode: bool,
    force_software_transcode: bool,
    burn_in_requested: bool,
) -> bool {
    if force_transcode || force_software_transcode || burn_in_requested {
        return true;
    }
    if let Some(hdr) = video.hdr_kind() {
        let is_known_hdr = matches!(
            hdr.as_str(),
            "dv_p5"
                | "dv_p7"
                | "dv_p8_1"
                | "dv_p8"
                | "dolby_vision"
                | "dv_p8_4"
                | "hdr10"
                | "hdr10_plus"
                | "hlg"
        );
        if is_known_hdr && (req.supported_hdr_formats.is_some() || hdr == "dv_p5") {
            return true;
        }
    }
    if let Some(audio) = selected_audio {
        let pref = req
            .audio_decode_preference
            .as_deref()
            .unwrap_or("auto")
            .trim()
            .to_ascii_lowercase();
        let force_server_audio = pref == "force_server_transcode";
        let norm_codec = codec::normalize_audio_codec(&audio.codec);
        let profile = audio
            .audio_profile
            .as_deref()
            .unwrap_or(norm_codec.as_str());
        let can_passthrough = !force_server_audio
            && req.audio_passthrough_codecs.as_deref().is_some_and(|list| {
                list.iter().any(|entry| {
                    let trimmed = entry.trim().to_ascii_lowercase();
                    trimmed == norm_codec || trimmed == profile
                })
            });
        let can_decode = !force_server_audio
            && codec::is_client_audio_codec_supported(
                &audio.codec,
                req.supported_audio_codecs.as_deref(),
            );
        if !can_passthrough && !can_decode {
            return true;
        }
    }
    false
}

async fn load_chapters(db: &Db, media_file_id: i64) -> AppResult<Vec<WatchChapterDto>> {
    let rows = sqlx::query(
        "SELECT start_ms, end_ms, title FROM watch_chapters WHERE media_file_id = ?1 ORDER BY start_ms, id",
    )
    .bind(media_file_id)
    .fetch_all(db.library_ro())
    .await?;
    rows.iter()
        .map(|row| {
            Ok(WatchChapterDto {
                start_ms: row.try_get("start_ms")?,
                end_ms: row.try_get("end_ms")?,
                title: row.try_get("title")?,
            })
        })
        .collect()
}

async fn load_segments(db: &Db, media_file_id: i64) -> AppResult<Vec<WatchSegmentDto>> {
    let rows = sqlx::query(
        "SELECT kind, start_ms, end_ms, source FROM watch_segments WHERE media_file_id = ?1 ORDER BY start_ms, id",
    )
    .bind(media_file_id)
    .fetch_all(db.library_ro())
    .await?;
    rows.iter()
        .map(|row| {
            Ok(WatchSegmentDto {
                kind: row.try_get("kind")?,
                start_ms: row.try_get("start_ms")?,
                end_ms: row.try_get("end_ms")?,
                source: row.try_get("source")?,
            })
        })
        .collect()
}

async fn load_fonts(db: &Db, media_file_id: i64) -> AppResult<Vec<FontAttachmentDto>> {
    let rows = sqlx::query(
        "SELECT attachment_index, file_name, mime_type FROM watch_attachments WHERE media_file_id = ?1 ORDER BY attachment_index",
    )
    .bind(media_file_id)
    .fetch_all(db.library_ro())
    .await?;
    rows.iter()
        .map(|row| {
            let index: i32 = row.try_get("attachment_index")?;
            let file_name: String = row.try_get("file_name")?;
            let mime_type: String = row.try_get("mime_type")?;
            Ok(FontAttachmentDto {
                index,
                file_name,
                mime_type,
                url: format!("/api/v1/watch/fonts/{media_file_id}/{index}"),
            })
        })
        .collect()
}
