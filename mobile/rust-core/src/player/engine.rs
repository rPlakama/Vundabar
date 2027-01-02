//! Unified native playback engine (`RustPlayerEngine`).
//!
//! Owns the bounded queue state machine, streaming source/demuxer pump,
//! platform pipeline (Android `AMediaCodec`/`AAudio` or host stub), fallback
//! ladder, subtitles, HLS session heartbeat and automatic EOS/gapless-style
//! preload of the next queue item.
//!
//! Concurrency model: one async pump task per session epoch fetches and feeds
//! packets; Android decode/output workers run on dedicated OS threads inside
//! [`crate::player::pipeline::Pipeline`]. Any new open/seek/queue navigation
//! bumps the epoch and aborts the previous pump; stale pumps observe the epoch
//! change and stop without mutating engine state.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use parking_lot::Mutex;
use tokio::task::JoinHandle;

use crate::player::demux::StreamDemuxer;
use crate::player::http::{HttpAuth, HttpConfig};
use crate::player::pipeline::Pipeline;
use crate::player::queue::{QueueState, ShuffleRng};
use crate::player::subtitles::SubtitleTrackCues;
use crate::player::{
    DemuxTrack, FallbackTier, OpenMediaRequest, PlayerSnapshot, PlayerState, QueueItem, RepeatMode,
    TrackKind,
};

#[path = "engine_queue.rs"]
mod engine_queue;
#[path = "engine_session.rs"]
mod engine_session;

struct Preloaded {
    epoch: u64,
    index: usize,
    demuxer: StreamDemuxer,
}

struct EngineInner {
    state: PlayerState,
    play_intent: bool,
    started: bool,
    legacy_open: bool,
    queue: QueueState,
    rng: ShuffleRng,
    selected_audio: Option<u32>,
    selected_subtitle: Option<u32>,
    audio_only: bool,
    tracks: Vec<DemuxTrack>,
    duration_ms: i64,
    position_ms: i64,
    buffered_ms: i64,
    rate: f32,
    volume: f32,
    muted: bool,
    tier: String,
    fallback_rung: FallbackTier,
    subtitle_cues: SubtitleTrackCues,
    error: Option<String>,
    pipeline: Arc<Pipeline>,
    worker: Option<JoinHandle<()>>,
    preload: Option<Preloaded>,
    preload_worker: Option<JoinHandle<()>>,
    heartbeat: Option<JoinHandle<()>>,
    rt: Option<tokio::runtime::Handle>,
    epoch: u64,
    has_audio: bool,
    has_video: bool,
    is_hls: bool,
    hls_start_ms: i64,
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
        Self::with_runtime_opt(tokio::runtime::Handle::try_current().ok())
    }

    /// Construct an engine bound to an explicit Tokio runtime handle (used by
    /// the JNI runtime and tests).
    #[must_use]
    pub fn with_runtime(rt: tokio::runtime::Handle) -> Self {
        Self::with_runtime_opt(Some(rt))
    }

    fn with_runtime_opt(rt: Option<tokio::runtime::Handle>) -> Self {
        Self {
            inner: Mutex::new(EngineInner {
                state: PlayerState::Idle,
                play_intent: false,
                started: false,
                legacy_open: false,
                queue: QueueState::new(),
                rng: ShuffleRng::from_entropy(),
                selected_audio: None,
                selected_subtitle: None,
                audio_only: false,
                tracks: Vec::new(),
                duration_ms: 0,
                position_ms: 0,
                buffered_ms: 0,
                rate: 1.0,
                volume: 1.0,
                muted: false,
                tier: String::new(),
                fallback_rung: FallbackTier::DirectPlayHw,
                subtitle_cues: SubtitleTrackCues::default(),
                error: None,
                pipeline: Arc::new(Pipeline::new()),
                worker: None,
                preload: None,
                preload_worker: None,
                heartbeat: None,
                rt,
                epoch: 0,
                has_audio: false,
                has_video: false,
                is_hls: false,
                hls_start_ms: 0,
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
        let g = self.inner.lock();
        // SAFETY: Caller guarantees `raw_window` validity/ownership; the
        // pipeline either takes ownership (Android) or treats it as an opaque
        // presence flag (host stub).
        unsafe { g.pipeline.set_native_window(raw_window) };
    }

    /// Open a Watch Direct/HLS stream or a queue item (legacy `nativeOpen`
    /// compatibility). Internally seeds the queue with one item and starts the
    /// pumping session.
    pub fn open(self: &Arc<Self>, rt: &tokio::runtime::Handle, req: OpenMediaRequest) {
        if self.destroyed.load(Ordering::Acquire) {
            return;
        }
        let start_ms = req.start_position_ms.max(0);
        let item = QueueItem::from_open_request(&req);
        let mut g = self.inner.lock();
        g.rt = Some(rt.clone());
        g.legacy_open = true;
        g.selected_audio = None;
        g.selected_subtitle = None;
        g.subtitle_cues = SubtitleTrackCues::default();
        {
            let EngineInner { queue, rng, .. } = &mut *g;
            let _ = queue.set_queue(vec![item.clone()], 0, false, RepeatMode::Off, rng);
        }
        let epoch = self.bump_epoch(&mut g);
        self.launch_locked(&mut g, epoch, item, start_ms, true, None, true);
    }

    pub fn play(self: &Arc<Self>) {
        if self.destroyed.load(Ordering::Acquire) {
            return;
        }
        let mut g = self.inner.lock();
        let Some(item) = g.queue.current().cloned() else {
            return;
        };
        g.play_intent = true;
        match g.state {
            PlayerState::Playing => g.pipeline.set_playing(true),
            PlayerState::Buffering | PlayerState::Loading => {
                if g.started {
                    g.state = PlayerState::Playing;
                    g.pipeline.set_playing(true);
                }
            }
            PlayerState::Paused => {
                if g.worker.is_some() {
                    g.pipeline.set_playing(true);
                    g.state = if g.started {
                        PlayerState::Playing
                    } else {
                        PlayerState::Buffering
                    };
                } else {
                    let start = g.position_ms.max(0);
                    let epoch = self.bump_epoch(&mut g);
                    self.launch_locked(&mut g, epoch, item, start, true, None, false);
                }
            }
            PlayerState::Ended => {
                let epoch = self.bump_epoch(&mut g);
                self.launch_locked(&mut g, epoch, item, 0, true, None, false);
            }
            PlayerState::Error => {
                let start = g.position_ms.max(0);
                g.error = None;
                let epoch = self.bump_epoch(&mut g);
                self.launch_locked(&mut g, epoch, item, start, true, None, false);
            }
            PlayerState::Idle => {
                let start = item.start_position_ms.max(0);
                let epoch = self.bump_epoch(&mut g);
                self.launch_locked(&mut g, epoch, item, start, true, None, true);
            }
        }
    }

    pub fn pause(&self) {
        let mut g = self.inner.lock();
        g.play_intent = false;
        g.pipeline.set_playing(false);
        if matches!(
            g.state,
            PlayerState::Playing | PlayerState::Buffering | PlayerState::Loading
        ) {
            g.state = PlayerState::Paused;
        }
    }

    pub fn seek_to(self: &Arc<Self>, position_ms: i64) {
        if self.destroyed.load(Ordering::Acquire) {
            return;
        }
        let mut g = self.inner.lock();
        let target = if g.duration_ms > 0 {
            position_ms.clamp(0, g.duration_ms)
        } else {
            position_ms.max(0)
        };
        let _ = g.pipeline.flush(target);
        g.position_ms = target;
        g.buffered_ms = target;
        g.error = None;
        let Some(item) = g.queue.current().cloned() else {
            if g.state == PlayerState::Ended {
                g.state = PlayerState::Paused;
            }
            return;
        };
        let was_playing = g.play_intent
            && matches!(
                g.state,
                PlayerState::Playing | PlayerState::Buffering | PlayerState::Loading
            );
        let epoch = self.bump_epoch(&mut g);
        if was_playing {
            g.play_intent = true;
            self.launch_locked(&mut g, epoch, item, target, true, None, false);
        } else {
            self.load_paused_locked(&mut g, item, target, false);
        }
    }

    pub fn set_rate(&self, rate: f32) {
        let mut g = self.inner.lock();
        let clamped = if rate.is_finite() {
            rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
        g.rate = clamped;
        g.pipeline.set_rate(clamped);
    }

    pub fn set_volume(&self, volume: f32) {
        let mut g = self.inner.lock();
        g.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if g.volume > 0.0 {
            g.muted = false;
        }
        g.pipeline.set_volume(g.volume, g.muted);
    }

    pub fn set_muted(&self, muted: bool) {
        let mut g = self.inner.lock();
        g.muted = muted;
        g.pipeline.set_volume(g.volume, g.muted);
    }

    /// Select an audio track by its demuxer track number. Restarts the current
    /// item at the current position so the new track is decoded from the start;
    /// returns `false` if the track is not a known audio track.
    pub fn select_audio_track(self: &Arc<Self>, track_number: u32) -> bool {
        let mut g = self.inner.lock();
        let Some(track) = g
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Audio && track.track_number == track_number)
            .cloned()
        else {
            return false;
        };
        g.selected_audio = Some(track_number);
        if let Some(item) = g.queue.current().cloned() {
            let position = g.pipeline.stats().position_ms.max(g.position_ms).max(0);
            let was_playing = g.play_intent
                && matches!(
                    g.state,
                    PlayerState::Playing | PlayerState::Buffering | PlayerState::Loading
                );
            let epoch = self.bump_epoch(&mut g);
            if was_playing {
                self.launch_locked(&mut g, epoch, item, position, true, None, false);
            } else if g.worker.is_some() {
                self.load_paused_locked(&mut g, item, position, false);
            }
        }
        let _ = track;
        true
    }

    pub fn load_subtitle_text(&self, track_number: Option<u32>, raw_text: Option<&str>) {
        let mut g = self.inner.lock();
        g.selected_subtitle = track_number;
        g.subtitle_cues = match raw_text {
            Some(text) => SubtitleTrackCues::parse(text),
            None => SubtitleTrackCues::default(),
        };
    }

    /// Advance the fallback ladder by one rung (`None` when exhausted).
    pub fn advance_fallback(&self) -> Option<FallbackTier> {
        let mut g = self.inner.lock();
        let next = g.fallback_rung.next()?;
        g.fallback_rung = next;
        g.error = None;
        g.state = PlayerState::Loading;
        Some(next)
    }

    /// Snapshot for Kotlin polling (`nativeSnapshot`).
    #[must_use]
    pub fn snapshot(&self) -> PlayerSnapshot {
        let g = self.inner.lock();
        let stats = g.pipeline.stats();
        let duration_ms = if g.duration_ms > 0 {
            g.duration_ms
        } else {
            g.queue.current().map_or(0, |item| item.duration_ms.max(0))
        };
        let mut position_ms = stats.position_ms.max(0);
        if g.state == PlayerState::Ended {
            position_ms = duration_ms.max(0);
        } else if g.state == PlayerState::Idle {
            position_ms = g.position_ms.max(0);
        }
        let mut buffered_ms = g
            .buffered_ms
            .max(stats.buffered_ms)
            .max(position_ms);
        if duration_ms > 0 {
            buffered_ms = buffered_ms.min(duration_ms);
        }
        let effective_state = if g.state == PlayerState::Playing && stats.audio_underrun_active
        {
            PlayerState::Buffering
        } else {
            g.state
        };
        let current = g.queue.current();
        let video = g.tracks.iter().find(|t| t.kind == TrackKind::Video);
        let audio = g
            .selected_audio
            .and_then(|n| g.tracks.iter().find(|t| t.track_number == n))
            .or_else(|| g.tracks.iter().find(|t| t.kind == TrackKind::Audio));
        PlayerSnapshot {
            state: effective_state,
            position_ms,
            duration_ms,
            buffered_ms,
            buffered_ahead_ms: (buffered_ms - position_ms).max(0),
            rate: g.rate,
            volume: g.volume,
            muted: g.muted,
            video_width: video.and_then(|v| v.width).unwrap_or(0),
            video_height: video.and_then(|v| v.height).unwrap_or(0),
            video_codec: video.map(|v| v.codec_id.clone()).unwrap_or_default(),
            audio_codec: audio.map(|a| a.codec_id.clone()).unwrap_or_default(),
            tier: g.tier.clone(),
            fallback_rung: g.fallback_rung,
            hls_session_id: current.and_then(|item| item.session_id.clone()),
            dropped_frames: stats.dropped_frames,
            selected_audio_track: g.selected_audio,
            selected_subtitle_track: g.selected_subtitle,
            tracks: g.tracks.clone(),
            active_subtitles: g.subtitle_cues.active_at(position_ms),
            error: g.error.clone(),
            surface_attached: g.pipeline.has_surface(),
            using_native_ndk: g.pipeline.is_native(),
            queue_index: g.queue.index,
            queue_len: u32::try_from(g.queue.items.len()).unwrap_or(u32::MAX),
            shuffle: g.queue.shuffle,
            repeat: g.queue.repeat.as_str().to_owned(),
            current_title: current.map(|item| item.title.clone()).unwrap_or_default(),
            current_artist: current.map(|item| item.artist.clone()).unwrap_or_default(),
            current_album: current.map(|item| item.album.clone()).unwrap_or_default(),
            current_cover_url: current.and_then(|item| item.cover_url.clone()),
            is_audio_only: g.audio_only,
        }
    }

    /// Release workers and native codecs. The handle is unusable afterwards.
    pub fn destroy(self: &Arc<Self>) {
        if self.destroyed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
        let mut g = self.inner.lock();
        self.cancel_tasks_locked(&mut g);
        g.pipeline.set_playing(false);
        g.pipeline.release();
        g.state = PlayerState::Idle;
        g.play_intent = false;
        g.started = false;
        g.preload = None;
        g.queue.clear();
        g.tracks.clear();
        g.error = None;
        g.worker = None;
    }

    // ------------------------------------------------------------------
    // Navigation + queue helpers
    // ------------------------------------------------------------------

}

fn http_auth_for(item: &QueueItem) -> HttpAuth {
    HttpAuth::new(
        item.auth_header_name.clone(),
        item.auth_header_value.clone(),
        item.csrf_token.clone(),
    )
}

fn http_config_for(item: &QueueItem, auth: &HttpAuth) -> HttpConfig {
    let _ = item;
    HttpConfig::with_auth(auth.clone())
}

fn fallback_for_item(item: &QueueItem) -> (String, FallbackTier) {
    let tier = item.tier.clone().unwrap_or_else(|| {
        if item.is_hls {
            "hls".to_owned()
        } else {
            "direct_play".to_owned()
        }
    });
    let rung = match (item.is_hls, item.prefer_software_decode, tier.as_str()) {
        (false, false, _) => FallbackTier::DirectPlayHw,
        (false, true, _) => FallbackTier::DirectPlaySw,
        (true, _, "remux" | "audio_transcode") => FallbackTier::HlsRemux,
        (true, _, "hw_transcode") => FallbackTier::HlsHwTranscode,
        (true, _, _) => FallbackTier::HlsSwTranscode,
    };
    (tier, rung)
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
