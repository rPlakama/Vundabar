//! Host (Linux) playback pipeline stub.
//!
//! Used by `cargo test` and desktop development builds. It mirrors the Android
//! pipeline's observable contract (position/buffered/dropped/EOS/flush
//! telemetry) without native codecs or an audio device, so the engine state
//! machine, queue auto-advance and seek/flush behaviour can be tested
//! deterministically.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use crate::player::ndk_media::codec_id_to_mime;
use crate::player::pipeline::{PipelineStats, StatsSnapshot, publish_buffered};
use crate::player::sync::AvSyncClock;
use crate::player::{DemuxPacket, DemuxTrack};

struct HostState {
    has_video: bool,
    has_audio: bool,
    playing: bool,
    clock: AvSyncClock,
    base_ms: i64,
    audio_clock_ms: i64,
    video_clock_ms: i64,
    audio_pts_us: i64,
}

pub struct HostPipeline {
    stats: Arc<PipelineStats>,
    state: Mutex<HostState>,
    surface: AtomicBool,
}

impl Default for HostPipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl HostPipeline {
    #[must_use]
    pub fn new() -> Self {
        Self {
            stats: Arc::new(PipelineStats::new()),
            state: Mutex::new(HostState {
                has_video: false,
                has_audio: false,
                playing: false,
                clock: AvSyncClock::default(),
                base_ms: 0,
                audio_clock_ms: 0,
                video_clock_ms: 0,
                audio_pts_us: 0,
            }),
            surface: AtomicBool::new(false),
        }
    }

    pub fn configure_video(&self, track: &DemuxTrack) -> Result<(), String> {
        if codec_id_to_mime(&track.codec_id).is_none() {
            return Err(format!("unsupported video codec: {}", track.codec_id));
        }
        let mut state = self.state.lock();
        state.has_video = true;
        Ok(())
    }

    pub fn configure_audio(&self, track: &DemuxTrack) -> Result<(), String> {
        let raw_pcm = track.codec_id.starts_with("pcm_");
        if !raw_pcm && codec_id_to_mime(&track.codec_id).is_none() {
            return Err(format!("unsupported audio codec: {}", track.codec_id));
        }
        let mut state = self.state.lock();
        state.has_audio = true;
        Ok(())
    }

    pub fn feed_video(&self, packet: DemuxPacket) -> Result<(), String> {
        self.stats.fed_video_packets.fetch_add(1, Ordering::Relaxed);
        let end_us = packet.pts_us.saturating_add(packet.duration_us.max(0));
        publish_buffered(&self.stats, end_us);
        let mut state = self.state.lock();
        if !state.playing {
            return Ok(());
        }
        if state.has_audio {
            let action = state.clock.classify_video_frame(packet.pts_us);
            if action == crate::player::sync::FrameAction::Drop {
                self.stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
            }
        } else {
            // Video-only: advance the fallback clock from decoded packets.
            let end_ms = end_us / 1_000;
            if end_ms > state.video_clock_ms {
                state.video_clock_ms = end_ms;
            }
            state.clock.update_audio_pts(end_us.max(0));
            let position_us = state.video_clock_ms.saturating_mul(1_000);
            self.stats.position_us.store(position_us, Ordering::Release);
        }
        Ok(())
    }

    pub fn feed_audio(&self, packet: DemuxPacket) -> Result<(), String> {
        self.stats.fed_audio_packets.fetch_add(1, Ordering::Relaxed);
        let end_us = packet.pts_us.saturating_add(packet.duration_us.max(0));
        publish_buffered(&self.stats, end_us);
        let mut state = self.state.lock();
        if !state.playing {
            return Ok(());
        }
        let audio_pts = state.audio_pts_us.max(end_us).max(packet.pts_us.max(0));
        state.audio_pts_us = audio_pts;
        state.clock.update_audio_pts(audio_pts);
        let clock_ms = (state.audio_pts_us / 1_000).max(state.base_ms);
        if clock_ms >= state.audio_clock_ms {
            state.audio_clock_ms = clock_ms;
        }
        self.stats
            .position_us
            .store(state.audio_clock_ms.saturating_mul(1_000), Ordering::Release);
        Ok(())
    }

    pub fn end_of_stream(&self) -> Result<(), String> {
        let state = self.state.lock();
        let _ = (state.has_audio, state.has_video);
        self.stats.video_eos.store(true, Ordering::Release);
        self.stats.audio_eos.store(true, Ordering::Release);
        self.stats.audio_drained.store(true, Ordering::Release);
        Ok(())
    }

    pub fn set_playing(&self, playing: bool) {
        let mut state = self.state.lock();
        state.playing = playing;
    }

    pub fn set_rate(&self, rate: f32) {
        let mut state = self.state.lock();
        state.clock.set_rate(rate);
    }

    pub fn set_volume(&self, _volume: f32, _muted: bool) {}

    pub fn flush(&self, position_ms: i64) -> Result<(), String> {
        let position_ms = position_ms.max(0);
        let mut state = self.state.lock();
        let us = position_ms.saturating_mul(1_000);
        state.base_ms = position_ms;
        state.audio_clock_ms = position_ms;
        state.video_clock_ms = position_ms;
        state.audio_pts_us = us;
        state.clock.reset(us);
        self.stats.reset_for_flush(position_ms);
        self.stats.clear_error();
        Ok(())
    }

    #[must_use]
    pub fn stats(&self) -> StatsSnapshot {
        self.stats.snapshot()
    }

    #[must_use]
    pub fn has_surface(&self) -> bool {
        self.surface.load(Ordering::Acquire)
    }

    /// Host stub: only records attachment so snapshots mirror Android.
    ///
    /// # Safety
    /// `raw_window` is treated as an opaque presence flag and never
    /// dereferenced.
    pub unsafe fn set_native_window(&self, raw_window: *mut c_void) {
        self.surface
            .store(!raw_window.is_null(), Ordering::Release);
    }

    pub fn release(&self) {
        self.set_playing(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::TrackKind;

    fn track(kind: TrackKind, codec: &str) -> DemuxTrack {
        DemuxTrack {
            track_number: 1,
            kind,
            codec_id: codec.to_owned(),
            language: None,
            name: None,
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(2),
            codec_private: Vec::new(),
            extra_codec_config: Vec::new(),
            is_default: true,
        }
    }

    fn packet(kind: TrackKind, pts_us: i64, duration_us: i64) -> DemuxPacket {
        DemuxPacket {
            track_number: 1,
            kind,
            pts_us,
            duration_us,
            keyframe: true,
            data: vec![0u8; 4],
        }
    }

    #[test]
    fn accepts_known_codecs_and_rejects_unknown() {
        let pipeline = HostPipeline::new();
        assert!(pipeline.configure_video(&track(TrackKind::Video, "avc1")).is_ok());
        assert!(pipeline.configure_audio(&track(TrackKind::Audio, "mp4a")).is_ok());
        assert!(pipeline.configure_audio(&track(TrackKind::Audio, "pcm_s16le")).is_ok());
        assert!(pipeline.configure_audio(&track(TrackKind::Audio, "weird")).is_err());
        assert!(pipeline.configure_video(&track(TrackKind::Video, "weird")).is_err());
    }

    #[test]
    fn audio_clock_advances_position_and_flush_resets_it() {
        let pipeline = HostPipeline::new();
        pipeline.configure_audio(&track(TrackKind::Audio, "mp4a")).unwrap_or_else(|err| panic!("{err}"));
        pipeline.set_playing(true);
        pipeline
            .feed_audio(packet(TrackKind::Audio, 0, 100_000))
            .unwrap_or_else(|err| panic!("{err}"));
        pipeline
            .feed_audio(packet(TrackKind::Audio, 100_000, 100_000))
            .unwrap_or_else(|err| panic!("{err}"));
        let stats = pipeline.stats();
        assert_eq!(stats.position_ms, 200);
        assert_eq!(stats.buffered_ms, 200);
        assert_eq!(stats.fed_audio_packets, 2);

        pipeline.flush(1_500).unwrap_or_else(|err| panic!("{err}"));
        let stats = pipeline.stats();
        assert_eq!(stats.position_ms, 1_500);
        assert_eq!(stats.buffered_ms, 1_500);
        assert_eq!(stats.flush_count, 1);
        assert_eq!(stats.fed_audio_packets, 2);

        pipeline.end_of_stream().unwrap_or_else(|err| panic!("{err}"));
        let stats = pipeline.stats();
        assert!(stats.audio_eos && stats.audio_drained && stats.video_eos);
    }

    #[test]
    fn video_only_advances_from_frames_and_pause_freezes_clock() {
        let pipeline = HostPipeline::new();
        pipeline.configure_video(&track(TrackKind::Video, "avc1")).unwrap_or_else(|err| panic!("{err}"));
        pipeline.set_playing(true);
        pipeline
            .feed_video(packet(TrackKind::Video, 0, 40_000))
            .unwrap_or_else(|err| panic!("{err}"));
        pipeline
            .feed_video(packet(TrackKind::Video, 40_000, 40_000))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(pipeline.stats().position_ms, 80);
        pipeline.set_playing(false);
        pipeline
            .feed_video(packet(TrackKind::Video, 80_000, 40_000))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(pipeline.stats().position_ms, 80);
        assert_eq!(pipeline.stats().buffered_ms, 120);
    }

    #[test]
    fn surface_presence_mirrors_attach_detach() {
        let pipeline = HostPipeline::new();
        assert!(!pipeline.has_surface());
        // SAFETY: host stub never dereferences the pointer.
        unsafe { pipeline.set_native_window(std::ptr::null_mut()) };
        assert!(!pipeline.has_surface());
        // SAFETY: host stub only checks nullness.
        unsafe { pipeline.set_native_window(std::ptr::dangling_mut::<c_void>()) };
        assert!(pipeline.has_surface());
        // SAFETY: host stub only checks nullness.
        unsafe { pipeline.set_native_window(std::ptr::null_mut()) };
        assert!(!pipeline.has_surface());
    }
}
