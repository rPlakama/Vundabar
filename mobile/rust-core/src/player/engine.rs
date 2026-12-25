//! Unified in-house Rust playback state machine (`RustPlayerEngine`).
//!
//! Coordinates Direct Play (HTTP/2 Range or offline local file) and HLS fMP4
//! streams, maintains monotonic seek/session epochs, drives the native Android
//! `AMediaCodec`/`AAudio` pipeline, runs 15s HLS session heartbeats, evaluates
//! timed subtitles, and manages the deterministic fallback ladder.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::task::JoinHandle;

use crate::player::demux_mkv::{MkvHeader, demux_mkv_clusters, parse_mkv_header};
use crate::player::demux_mp4::{Mp4Init, demux_fmp4_segment, parse_mp4_init};
use crate::player::hls::{
    HLS_HEARTBEAT_SECS, HLS_START_RUNWAY_MS, absolute_hls_position_ms, parse_hls_playlist,
};
use crate::player::ndk_media::{AvSyncClock, NativePipeline};
use crate::player::subtitles::SubtitleTrackCues;
use crate::player::{
    DemuxTrack, FallbackTier, OpenMediaRequest, PlayerSnapshot, PlayerState, TrackKind,
};

struct EngineInner {
    state: PlayerState,
    play_intent: bool,
    open_req: Option<OpenMediaRequest>,
    position_ms: i64,
    duration_ms: i64,
    buffered_ms: i64,
    media_start_ms: i64,
    hls_start_ms: i64,
    rate: f32,
    volume: f32,
    muted: bool,
    tier: String,
    fallback_rung: FallbackTier,
    tracks: Vec<DemuxTrack>,
    selected_audio: Option<u32>,
    selected_subtitle: Option<u32>,
    subtitle_cues: SubtitleTrackCues,
    error: Option<String>,
    clock: AvSyncClock,
    pipeline: NativePipeline,
    worker: Option<JoinHandle<()>>,
    heartbeat: Option<JoinHandle<()>>,
}

/// Thread-safe native Rust player instance referenced via opaque JNI handle.
pub struct RustPlayerEngine {
    inner: Mutex<EngineInner>,
    generation: AtomicU64,
    destroyed: AtomicBool,
}

impl Default for RustPlayerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RustPlayerEngine {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(EngineInner {
                state: PlayerState::Idle,
                play_intent: false,
                open_req: None,
                position_ms: 0,
                duration_ms: 0,
                buffered_ms: 0,
                media_start_ms: 0,
                hls_start_ms: 0,
                rate: 1.0,
                volume: 1.0,
                muted: false,
                tier: String::new(),
                fallback_rung: FallbackTier::DirectPlayHw,
                tracks: Vec::new(),
                selected_audio: None,
                selected_subtitle: None,
                subtitle_cues: SubtitleTrackCues::default(),
                error: None,
                clock: AvSyncClock::default(),
                pipeline: NativePipeline::new(),
                worker: None,
                heartbeat: None,
            }),
            generation: AtomicU64::new(0),
            destroyed: AtomicBool::new(false),
        }
    }

    /// Attach or detach the `ANativeWindow*` backed by Compose's `SurfaceView`.
    ///
    /// # Safety
    /// `raw_window` must be null or a valid retained `ANativeWindow*`.
    pub unsafe fn set_surface(&self, raw_window: *mut c_void) {
        let mut g = self.inner.lock();
        // SAFETY: Caller guarantees `raw_window` validity/ownership.
        unsafe { g.pipeline.set_native_window(raw_window) };
    }

    /// Open a Direct Play, local file, or HLS stream and spawn its Rust pump.
    pub fn open(self: &Arc<Self>, rt: &tokio::runtime::Handle, req: OpenMediaRequest) {
        if self.destroyed.load(Ordering::Acquire) {
            return;
        }
        let epoch = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut g = self.inner.lock();
            cancel_tasks(&mut g);
            g.state = PlayerState::Loading;
            g.play_intent = true;
            g.error = None;
            g.position_ms = req.start_position_ms.max(0);
            g.duration_ms = req.duration_ms.max(0);
            g.buffered_ms = req.start_position_ms.max(0);
            g.hls_start_ms = if req.is_hls {
                req.hls_start_ms.max(0)
            } else {
                0
            };
            g.media_start_ms = 0;
            g.tier = req.tier.clone().unwrap_or_else(|| {
                if req.is_hls {
                    "hls".to_owned()
                } else {
                    "direct_play".to_owned()
                }
            });
            g.fallback_rung = match (req.is_hls, req.prefer_software_decode, g.tier.as_str()) {
                (false, false, _) => FallbackTier::DirectPlayHw,
                (false, true, _) => FallbackTier::DirectPlaySw,
                (true, _, "remux" | "audio_transcode") => FallbackTier::HlsRemux,
                (true, _, "hw_transcode") => FallbackTier::HlsHwTranscode,
                (true, _, _) => FallbackTier::HlsSwTranscode,
            };
            g.clock.reset(req.start_position_ms.saturating_mul(1_000));
            g.open_req = Some(req.clone());

            let engine_ref = Arc::clone(self);
            let req_clone = req.clone();
            g.worker = Some(rt.spawn(async move {
                engine_ref.run_media_pump(epoch, req_clone).await;
            }));

            if req.is_hls
                && let (Some(sid), Some(base)) = (req.session_id.clone(), req.base_url.clone())
            {
                let engine_hb = Arc::clone(self);
                let auth_name = req.auth_header_name.clone();
                let auth_val = req.auth_header_value.clone();
                let csrf = req.csrf_token.clone();
                g.heartbeat = Some(rt.spawn(async move {
                    engine_hb
                        .run_hls_heartbeat(epoch, base, sid, auth_name, auth_val, csrf)
                        .await;
                }));
            }
        }
    }

    pub fn play(&self) {
        let mut g = self.inner.lock();
        g.play_intent = true;
        if g.state == PlayerState::Paused {
            g.pipeline.set_playing(true);
            g.state = PlayerState::Playing;
        }
    }

    pub fn pause(&self) {
        let mut g = self.inner.lock();
        g.play_intent = false;
        g.pipeline.set_playing(false);
        if matches!(g.state, PlayerState::Playing | PlayerState::Buffering) {
            g.state = PlayerState::Paused;
        }
    }

    pub fn seek_to(&self, target_ms: i64) {
        let mut g = self.inner.lock();
        let clamped = if g.duration_ms > 0 {
            target_ms.clamp(0, g.duration_ms)
        } else {
            target_ms.max(0)
        };
        g.position_ms = clamped;
        g.clock.reset(clamped.saturating_mul(1_000));
        g.pipeline.flush();
    }

    pub fn set_rate(&self, rate: f32) {
        let mut g = self.inner.lock();
        let clamped = rate.clamp(0.25, 4.0);
        g.rate = clamped;
        g.clock.set_rate(clamped);
    }

    pub fn set_volume(&self, volume: f32) {
        let mut g = self.inner.lock();
        g.volume = volume.clamp(0.0, 1.0);
        if g.volume > 0.0 {
            g.muted = false;
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.inner.lock().muted = muted;
    }

    pub fn select_audio_track(&self, track_number: u32) -> bool {
        let mut g = self.inner.lock();
        let maybe_track = g
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio && t.track_number == track_number)
            .cloned();
        if let Some(track) = maybe_track {
            g.selected_audio = Some(track_number);
            let _ = g.pipeline.configure_audio(&track);
            true
        } else {
            false
        }
    }

    pub fn load_subtitle_text(&self, track_number: Option<u32>, raw_text: Option<&str>) {
        let mut g = self.inner.lock();
        g.selected_subtitle = track_number;
        g.subtitle_cues = match raw_text {
            Some(text) => SubtitleTrackCues::parse(text),
            None => SubtitleTrackCues::default(),
        };
    }

    /// Advance the fallback ladder by one rung (returns `None` when exhausted).
    pub fn advance_fallback(&self) -> Option<FallbackTier> {
        let mut g = self.inner.lock();
        let next = g.fallback_rung.next()?;
        g.fallback_rung = next;
        g.error = None;
        g.state = PlayerState::Loading;
        Some(next)
    }

    /// Snapshot current playback state, tracks, active subtitles, and Stats-for-Nerds.
    #[must_use]
    pub fn snapshot(&self) -> PlayerSnapshot {
        let g = self.inner.lock();
        let video = g.tracks.iter().find(|t| t.kind == TrackKind::Video);
        let audio = g
            .selected_audio
            .and_then(|n| g.tracks.iter().find(|t| t.track_number == n))
            .or_else(|| g.tracks.iter().find(|t| t.kind == TrackKind::Audio));
        PlayerSnapshot {
            state: g.state,
            position_ms: g.position_ms,
            duration_ms: g.duration_ms,
            buffered_ms: g.buffered_ms,
            buffered_ahead_ms: (g.buffered_ms - g.position_ms).max(0),
            rate: g.rate,
            volume: g.volume,
            muted: g.muted,
            video_width: video.and_then(|v| v.width).unwrap_or(0),
            video_height: video.and_then(|v| v.height).unwrap_or(0),
            video_codec: video.map(|v| v.codec_id.clone()).unwrap_or_default(),
            audio_codec: audio.map(|a| a.codec_id.clone()).unwrap_or_default(),
            tier: g.tier.clone(),
            fallback_rung: g.fallback_rung,
            hls_session_id: g.open_req.as_ref().and_then(|r| r.session_id.clone()),
            dropped_frames: g.clock.dropped_frames(),
            selected_audio_track: g.selected_audio,
            selected_subtitle_track: g.selected_subtitle,
            tracks: g.tracks.clone(),
            active_subtitles: g.subtitle_cues.active_at(g.position_ms),
            error: g.error.clone(),
            surface_attached: g.pipeline.has_surface(),
            using_native_ndk: g.pipeline.is_native(),
        }
    }

    pub fn destroy(&self) {
        self.destroyed.store(true, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        let mut g = self.inner.lock();
        cancel_tasks(&mut g);
        g.pipeline.release_video();
        g.pipeline.release_audio();
        g.state = PlayerState::Idle;
    }

    fn is_stale(&self, epoch: u64) -> bool {
        self.destroyed.load(Ordering::Acquire) || self.generation.load(Ordering::Acquire) != epoch
    }

    async fn run_media_pump(self: Arc<Self>, epoch: u64, req: OpenMediaRequest) {
        let result = if req.is_hls {
            self.pump_hls(epoch, &req).await
        } else if req.is_local_file {
            self.pump_local_file(epoch, &req).await
        } else {
            self.pump_direct_http(epoch, &req).await
        };
        if self.is_stale(epoch) {
            return;
        }
        if let Err(err) = result {
            let mut g = self.inner.lock();
            g.state = PlayerState::Error;
            g.error = Some(err);
        }
    }

    async fn pump_local_file(&self, epoch: u64, req: &OpenMediaRequest) -> Result<(), String> {
        let bytes = tokio::fs::read(&req.url)
            .await
            .map_err(|e| format!("failed to read local media file: {e}"))?;
        if self.is_stale(epoch) {
            return Ok(());
        }
        self.ingest_container_bytes(epoch, &bytes)
    }

    async fn pump_direct_http(&self, epoch: u64, req: &OpenMediaRequest) -> Result<(), String> {
        let client = build_http_client(req)?;
        let resp = client
            .get(&req.url)
            .header("Range", "bytes=0-2097151")
            .send()
            .await
            .map_err(|e| format!("direct stream request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "direct stream returned HTTP {}",
                resp.status().as_u16()
            ));
        }
        let header_bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("direct stream read failed: {e}"))?;
        if self.is_stale(epoch) {
            return Ok(());
        }
        self.ingest_container_bytes(epoch, &header_bytes)
    }

    fn ingest_container_bytes(&self, epoch: u64, bytes: &[u8]) -> Result<(), String> {
        if let Some(mkv) = parse_mkv_header(bytes) {
            self.configure_from_mkv(&mkv)?;
            let packets = demux_mkv_clusters(bytes, &mkv);
            self.feed_packets(epoch, &packets, false);
            return Ok(());
        }
        if let Some(mp4) = parse_mp4_init(bytes) {
            self.configure_from_mp4(&mp4)?;
            let packets = demux_fmp4_segment(bytes, &mp4);
            self.feed_packets(epoch, &packets, false);
            return Ok(());
        }
        Err("unrecognized container header".to_owned())
    }

    async fn pump_hls(&self, epoch: u64, req: &OpenMediaRequest) -> Result<(), String> {
        let client = build_http_client(req)?;
        let mut init: Option<Mp4Init> = None;
        let mut seg_idx = 0usize;
        let mut appended_ms = 0i64;
        let mut started = false;

        while !self.is_stale(epoch) {
            let text = fetch_text_with_503(&client, &req.url).await?;
            let playlist = parse_hls_playlist(&text, &req.url);
            if init.is_none()
                && let Some(map_url) = playlist.map_uri.as_deref()
            {
                let init_bytes = fetch_bytes_with_503(&client, map_url).await?;
                let parsed = parse_mp4_init(&init_bytes)
                    .ok_or_else(|| "invalid fMP4 init segment".to_owned())?;
                self.configure_from_mp4(&parsed)?;
                init = Some(parsed);
            }
            if let Some(ref mp4_init) = init {
                while seg_idx < playlist.segments.len() && !self.is_stale(epoch) {
                    let seg = &playlist.segments[seg_idx];
                    let bytes = fetch_bytes_with_503(&client, &seg.uri).await?;
                    let packets = demux_fmp4_segment(&bytes, mp4_init);
                    self.feed_packets(epoch, &packets, true);
                    appended_ms = appended_ms.saturating_add(seg.duration_ms);
                    seg_idx += 1;
                    {
                        let mut g = self.inner.lock();
                        g.buffered_ms = g.hls_start_ms.saturating_add(appended_ms);
                        if !started && (appended_ms >= HLS_START_RUNWAY_MS || playlist.ended) {
                            started = true;
                            g.state = if g.play_intent {
                                g.pipeline.set_playing(true);
                                PlayerState::Playing
                            } else {
                                PlayerState::Paused
                            };
                        }
                    }
                }
            }
            if playlist.ended {
                break;
            }
            tokio::time::sleep(Duration::from_millis(if started { 800 } else { 250 })).await;
        }
        Ok(())
    }

    fn configure_from_mkv(&self, mkv: &MkvHeader) -> Result<(), String> {
        let mut g = self.inner.lock();
        if mkv.duration_ms > 0 && g.duration_ms == 0 {
            g.duration_ms = mkv.duration_ms;
        }
        g.tracks = mkv.tracks.clone();
        configure_default_tracks(&mut g)?;
        g.state = if g.play_intent {
            g.pipeline.set_playing(true);
            PlayerState::Playing
        } else {
            PlayerState::Paused
        };
        Ok(())
    }

    fn configure_from_mp4(&self, mp4: &Mp4Init) -> Result<(), String> {
        let mut g = self.inner.lock();
        if mp4.duration_ms > 0 && g.duration_ms == 0 {
            g.duration_ms = mp4.duration_ms;
        }
        g.tracks = mp4.tracks.clone();
        configure_default_tracks(&mut g)
    }

    fn feed_packets(&self, epoch: u64, packets: &[crate::player::DemuxPacket], is_hls: bool) {
        for pkt in packets {
            if self.is_stale(epoch) {
                return;
            }
            let mut g = self.inner.lock();
            if is_hls && g.media_start_ms == 0 && pkt.pts_us > 0 {
                g.media_start_ms = pkt.pts_us / 1_000;
            }
            let clock_pts = pkt.pts_us / 1_000;
            let hls_start = g.hls_start_ms;
            let media_start = g.media_start_ms;
            let duration = g.duration_ms;
            let EngineInner {
                ref mut pipeline,
                ref mut clock,
                selected_audio,
                ..
            } = *g;
            match pkt.kind {
                TrackKind::Video => pipeline.feed_video(pkt, clock),
                TrackKind::Audio if selected_audio.is_none_or(|n| n == pkt.track_number) => {
                    pipeline.feed_audio(pkt, clock);
                }
                _ => {}
            }
            g.position_ms = if is_hls {
                absolute_hls_position_ms(hls_start, media_start, clock_pts, duration)
            } else {
                clock_pts.max(g.position_ms)
            };
        }
    }

    async fn run_hls_heartbeat(
        self: Arc<Self>,
        epoch: u64,
        base_url: String,
        session_id: String,
        auth_name: Option<String>,
        auth_val: Option<String>,
        csrf: Option<String>,
    ) {
        let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
        else {
            return;
        };
        let url = format!(
            "{}/api/v1/watch/playback/sessions/{session_id}/heartbeat",
            base_url.trim_end_matches('/')
        );
        let mut ticker = tokio::time::interval(Duration::from_secs(HLS_HEARTBEAT_SECS));
        loop {
            ticker.tick().await;
            if self.is_stale(epoch) {
                break;
            }
            let mut rb = client.post(&url);
            if let (Some(k), Some(v)) = (auth_name.as_deref(), auth_val.as_deref()) {
                rb = rb.header(k, v);
            }
            if let Some(token) = csrf.as_deref() {
                rb = rb.header("X-CSRF-Token", token);
            }
            let _ = rb.send().await;
        }
    }
}

fn configure_default_tracks(g: &mut EngineInner) -> Result<(), String> {
    if let Some(video) = g
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .cloned()
    {
        g.pipeline.configure_video(&video)?;
    }
    if let Some(audio) = g
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio && t.is_default)
        .or_else(|| g.tracks.iter().find(|t| t.kind == TrackKind::Audio))
        .cloned()
    {
        g.selected_audio = Some(audio.track_number);
        let _ = g.pipeline.configure_audio(&audio);
    }
    Ok(())
}

fn cancel_tasks(g: &mut EngineInner) {
    if let Some(h) = g.worker.take() {
        h.abort();
    }
    if let Some(h) = g.heartbeat.take() {
        h.abort();
    }
}

fn build_http_client(req: &OpenMediaRequest) -> Result<reqwest::Client, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    if let (Some(k), Some(v)) = (
        req.auth_header_name.as_deref(),
        req.auth_header_value.as_deref(),
    ) && let (Ok(name), Ok(val)) = (
        reqwest::header::HeaderName::from_bytes(k.as_bytes()),
        reqwest::header::HeaderValue::from_str(v),
    ) {
        headers.insert(name, val);
    }
    reqwest::Client::builder()
        .default_headers(headers)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("http client init failed: {e}"))
}

async fn fetch_text_with_503(client: &reqwest::Client, url: &str) -> Result<String, String> {
    for attempt in 0..5u64 {
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("playlist request failed: {e}"))?;
        if resp.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE && attempt < 4 {
            tokio::time::sleep(Duration::from_millis(400 * (attempt + 1))).await;
            continue;
        }
        if !resp.status().is_success() {
            return Err(format!("playlist returned HTTP {}", resp.status().as_u16()));
        }
        return resp
            .text()
            .await
            .map_err(|e| format!("playlist read failed: {e}"));
    }
    Err("playlist unavailable after retries".to_owned())
}

async fn fetch_bytes_with_503(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    for attempt in 0..5u64 {
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("segment request failed: {e}"))?;
        if resp.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE && attempt < 4 {
            tokio::time::sleep(Duration::from_millis(400 * (attempt + 1))).await;
            continue;
        }
        if !resp.status().is_success() {
            return Err(format!("segment returned HTTP {}", resp.status().as_u16()));
        }
        return resp
            .bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| format!("segment read failed: {e}"));
    }
    Err("segment unavailable after retries".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_tracks_fallback_ladder_seek_and_subtitles() {
        let engine = RustPlayerEngine::new();
        engine.load_subtitle_text(
            Some(3),
            Some("WEBVTT\n\n00:00:05.000 --> 00:00:10.000\nBlade Works\n"),
        );
        engine.seek_to(7_000);
        engine.set_rate(1.5);
        let snap = engine.snapshot();
        assert_eq!(snap.position_ms, 7_000);
        assert!((snap.rate - 1.5).abs() < 0.01);
        assert_eq!(snap.active_subtitles.len(), 1);
        assert_eq!(snap.active_subtitles[0].text, "Blade Works");

        assert_eq!(engine.advance_fallback(), Some(FallbackTier::DirectPlaySw));
        assert_eq!(engine.advance_fallback(), Some(FallbackTier::HlsRemux));
        assert_eq!(
            engine.advance_fallback(),
            Some(FallbackTier::HlsHwTranscode)
        );
        assert_eq!(
            engine.advance_fallback(),
            Some(FallbackTier::HlsSwTranscode)
        );
        assert_eq!(engine.advance_fallback(), None);
    }
}
