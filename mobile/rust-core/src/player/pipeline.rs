//! Cross-platform playback pipeline facade.
//!
//! The engine talks to a [`Pipeline`] for codec configuration, packet feeding,
//! flushing and playback clock telemetry. On Android the pipeline owns the
//! `AMediaCodec` decode worker, the byte-budgeted PCM ring and the independent
//! `AAudio` output worker (`android_pipeline`). On host builds a deterministic
//! `HostPipeline` stub tracks the same telemetry so the full engine state
//! machine (open/seek/EOS/auto-advance/buffering) is unit-testable without an
//! Android device.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;

#[cfg(not(target_os = "android"))]
use crate::player::host_pipeline::HostPipeline;
use crate::player::{DemuxPacket, DemuxTrack};

#[cfg(target_os = "android")]
use crate::player::android_pipeline::AndroidPipeline;

/// Shared telemetry updated by the active pipeline worker(s) and polled by the
/// engine snapshot / EOS drain logic.
#[derive(Debug, Default)]
pub struct PipelineStats {
    pub position_us: AtomicI64,
    pub buffered_us: AtomicI64,
    pub dropped_frames: AtomicU64,
    pub audio_underruns: AtomicU64,
    pub audio_underrun_active: AtomicBool,
    pub video_eos: AtomicBool,
    pub audio_eos: AtomicBool,
    pub audio_drained: AtomicBool,
    pub flush_count: AtomicU64,
    pub fed_video_packets: AtomicU64,
    pub fed_audio_packets: AtomicU64,
    pub error: Mutex<Option<String>>,
}

impl PipelineStats {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_error(&self, message: impl Into<String>) {
        let mut guard = self.error.lock();
        if guard.is_none() {
            *guard = Some(message.into());
        }
    }

    pub fn clear_error(&self) {
        *self.error.lock() = None;
    }

    pub fn reset_eos(&self) {
        self.video_eos.store(false, Ordering::Release);
        self.audio_eos.store(false, Ordering::Release);
        self.audio_drained.store(false, Ordering::Release);
    }

    pub fn reset_for_flush(&self, position_ms: i64) {
        let us = position_ms.max(0).saturating_mul(1_000);
        self.position_us.store(us, Ordering::Release);
        self.buffered_us.store(us, Ordering::Release);
        self.audio_underrun_active.store(false, Ordering::Release);
        self.reset_eos();
        self.flush_count.fetch_add(1, Ordering::AcqRel);
    }

    #[must_use]
    pub fn snapshot(&self) -> StatsSnapshot {
        StatsSnapshot {
            position_ms: self.position_us.load(Ordering::Acquire) / 1_000,
            buffered_ms: self.buffered_us.load(Ordering::Acquire) / 1_000,
            dropped_frames: self.dropped_frames.load(Ordering::Relaxed),
            audio_underruns: self.audio_underruns.load(Ordering::Relaxed),
            audio_underrun_active: self.audio_underrun_active.load(Ordering::Acquire),
            video_eos: self.video_eos.load(Ordering::Acquire),
            audio_eos: self.audio_eos.load(Ordering::Acquire),
            audio_drained: self.audio_drained.load(Ordering::Acquire),
            flush_count: self.flush_count.load(Ordering::Relaxed),
            fed_video_packets: self.fed_video_packets.load(Ordering::Relaxed),
            fed_audio_packets: self.fed_audio_packets.load(Ordering::Relaxed),
            error: self.error.lock().clone(),
        }
    }
}

/// Plain-data snapshot of [`PipelineStats`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatsSnapshot {
    pub position_ms: i64,
    pub buffered_ms: i64,
    pub dropped_frames: u64,
    pub audio_underruns: u64,
    pub audio_underrun_active: bool,
    pub video_eos: bool,
    pub audio_eos: bool,
    pub audio_drained: bool,
    pub flush_count: u64,
    pub fed_video_packets: u64,
    pub fed_audio_packets: u64,
    pub error: Option<String>,
}

/// Platform pipeline facade. Cloneable via `Arc`; owned by the player engine.
pub enum Pipeline {
    #[cfg(not(target_os = "android"))]
    Host(Arc<HostPipeline>),
    #[cfg(target_os = "android")]
    Android(Arc<AndroidPipeline>),
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Pipeline {
    #[must_use]
    pub fn new() -> Self {
        #[cfg(not(target_os = "android"))]
        {
            Self::Host(Arc::new(HostPipeline::new()))
        }
        #[cfg(target_os = "android")]
        {
            Self::Android(Arc::new(AndroidPipeline::new()))
        }
    }

    pub fn configure_video(&self, track: &DemuxTrack) -> Result<(), String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.configure_video(track),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.configure_video(track),
        }
    }

    pub fn configure_audio(&self, track: &DemuxTrack) -> Result<(), String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.configure_audio(track),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.configure_audio(track),
        }
    }

    pub async fn feed_video(&self, packet: DemuxPacket) -> Result<(), String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.feed_video(packet),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.feed_video(packet).await,
        }
    }

    pub async fn feed_audio(&self, packet: DemuxPacket) -> Result<(), String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.feed_audio(packet),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.feed_audio(packet).await,
        }
    }

    pub async fn end_of_stream(&self) -> Result<(), String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.end_of_stream(),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.end_of_stream().await,
        }
    }

    pub fn set_playing(&self, playing: bool) {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.set_playing(playing),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.set_playing(playing),
        }
    }

    pub fn set_rate(&self, rate: f32) {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.set_rate(rate),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.set_rate(rate),
        }
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.set_volume(volume, muted),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.set_volume(volume, muted),
        }
    }

    pub fn flush(&self, position_ms: i64) -> Result<(), String> {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.flush(position_ms),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.flush(position_ms),
        }
    }

    #[must_use]
    pub fn stats(&self) -> StatsSnapshot {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.stats(),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.stats(),
        }
    }

    #[must_use]
    pub fn is_native(&self) -> bool {
        cfg!(target_os = "android")
    }

    #[must_use]
    pub fn has_surface(&self) -> bool {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.has_surface(),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.has_surface(),
        }
    }

    /// Attach/detach the `ANativeWindow` from Compose's `SurfaceView`.
    ///
    /// # Safety
    /// `raw_window` must be null or a valid retained `ANativeWindow*`; on
    /// Android ownership transfers to the pipeline (released on replacement or
    /// drop).
    pub unsafe fn set_native_window(&self, raw_window: *mut c_void) {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => {
                // SAFETY: `set_native_window` documents the same pointer
                // contract as this function.
                unsafe { host.set_native_window(raw_window) };
            }
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => {
                // SAFETY: `set_native_window` documents the same pointer
                // contract as this function.
                unsafe { pipeline.set_native_window(raw_window) };
            }
        }
    }

    /// Stop all workers and release native resources (idempotent).
    pub fn release(&self) {
        match self {
            #[cfg(not(target_os = "android"))]
            Self::Host(host) => host.release(),
            #[cfg(target_os = "android")]
            Self::Android(pipeline) => pipeline.release(),
        }
    }

}

/// Small helper used by both pipelines to atomically publish the buffered
/// horizon without regressing.
pub fn publish_buffered(stats: &PipelineStats, pts_us: i64) {
    let target = pts_us.max(0);
    let mut current = stats.buffered_us.load(Ordering::Acquire);
    while target > current {
        match stats.buffered_us.compare_exchange_weak(
            current,
            target,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(actual) => current = actual,
        }
    }
}
