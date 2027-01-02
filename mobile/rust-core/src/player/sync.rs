//! Audio-master A/V synchronization, frame scheduling and decode-state helpers.
//!
//! The Android pipeline owns blocking `AMediaCodec` / `AAudio` handles, but the
//! interesting decisions (when a frame is due, when to drop it, when EOS has
//! drained, how backpressure limits input queuing, how underruns recover) are
//! pure state machines covered by host unit tests here.

/// Decision for one decoded video frame relative to the master audio clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameAction {
    /// Render immediately.
    RenderNow,
    /// Render at `timestamp_ns` (early frame); `WaitUs` is the relative delay.
    WaitUs(u64),
    /// Frame is late beyond the drop threshold; drop to preserve A/V sync.
    Drop,
}

/// Concrete scheduling plan for `AMediaCodec_releaseOutputBuffer` /
/// `AMediaCodec_releaseOutputBufferAtTime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSchedule {
    pub action: FrameAction,
    pub render: bool,
    pub timestamp_ns: Option<i64>,
}

/// Frames earlier than the audio clock by more than this are rendered at their
/// presentation timestamp instead of being rushed to the surface.
pub const EARLY_FRAME_THRESHOLD_US: i64 = 15_000;
/// Frames late by more than this are dropped to preserve A/V sync.
pub const LATE_FRAME_DROP_US: i64 = 45_000;
/// Never schedule a frame further than this into the future (guards against a
/// broken stream clock starving the surface).
pub const MAX_SCHEDULE_AHEAD_US: u64 = 250_000;

/// Audio-master presentation clock used to synchronize video frames to audio.
#[derive(Debug, Clone)]
pub struct AvSyncClock {
    audio_pts_us: i64,
    rate: f32,
    dropped_frames: u64,
}

impl Default for AvSyncClock {
    fn default() -> Self {
        Self {
            audio_pts_us: 0,
            rate: 1.0,
            dropped_frames: 0,
        }
    }
}

impl AvSyncClock {
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = if rate.is_finite() {
            rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
    }

    #[must_use]
    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn update_audio_pts(&mut self, pts_us: i64) {
        self.audio_pts_us = pts_us.max(0);
    }

    pub fn reset(&mut self, pts_us: i64) {
        self.audio_pts_us = pts_us.max(0);
    }

    #[must_use]
    pub fn audio_pts_us(&self) -> i64 {
        self.audio_pts_us
    }

    #[must_use]
    pub fn audio_pts_ms(&self) -> i64 {
        self.audio_pts_us / 1_000
    }

    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    pub fn record_drop(&mut self) {
        self.dropped_frames = self.dropped_frames.saturating_add(1);
    }

    /// Classify a decoded video frame against the master audio clock.
    pub fn classify_video_frame(&mut self, video_pts_us: i64) -> FrameAction {
        let diff_us = video_pts_us.saturating_sub(self.audio_pts_us);
        if diff_us < -LATE_FRAME_DROP_US {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            FrameAction::Drop
        } else if diff_us > EARLY_FRAME_THRESHOLD_US {
            let scaled = ((diff_us as f64) / f64::from(self.rate)).round() as u64;
            FrameAction::WaitUs(scaled.min(MAX_SCHEDULE_AHEAD_US))
        } else {
            FrameAction::RenderNow
        }
    }

    /// Turn a frame classification into an explicit scheduling plan. Early
    /// frames are scheduled with `releaseOutputBufferAtTime` against the
    /// monotonic clock (`now_ns + delay`), which lets the compositor present
    /// them at the exact time without blocking the decode loop.
    pub fn schedule_video_frame(&mut self, video_pts_us: i64, now_ns: i64) -> FrameSchedule {
        let action = self.classify_video_frame(video_pts_us);
        match action {
            FrameAction::RenderNow => FrameSchedule {
                action,
                render: true,
                timestamp_ns: None,
            },
            FrameAction::WaitUs(delay_us) => {
                let target = now_ns.saturating_add(
                    i64::try_from(delay_us.saturating_mul(1_000)).unwrap_or(i64::MAX),
                );
                FrameSchedule {
                    action,
                    render: true,
                    timestamp_ns: Some(target.max(0)),
                }
            }
            FrameAction::Drop => FrameSchedule {
                action,
                render: false,
                timestamp_ns: None,
            },
        }
    }
}

/// Coarse video decode phase; drives EOS / flush / backpressure transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoDecodePhase {
    Idle,
    Streaming,
    Draining,
    Ended,
    Error,
}

/// Pure video decode bookkeeping shared by the Android worker and host tests.
///
/// Input buffers are fed only while [`VideoDecodeState::can_accept_input`] is
/// true; queued inputs are later matched by decoded outputs. When the demuxer
/// reaches EOS the worker queues an empty EOS input buffer exactly once, drains
/// every remaining output buffer, and only then reports [`VideoDecodeState::is_ended`].
/// A seek calls [`VideoDecodeState::flush`], which clears EOS/pending state so
/// the next keyframe can be queued immediately.
#[derive(Debug, Clone)]
pub struct VideoDecodeState {
    phase: VideoDecodePhase,
    max_in_flight: u32,
    pending_inputs: u32,
    eos_queued: bool,
    eos_output_seen: bool,
    queued_frames: u64,
    released_frames: u64,
}

impl VideoDecodeState {
    #[must_use]
    pub fn new(max_in_flight: u32) -> Self {
        Self {
            phase: VideoDecodePhase::Idle,
            max_in_flight: max_in_flight.max(1),
            pending_inputs: 0,
            eos_queued: false,
            eos_output_seen: false,
            queued_frames: 0,
            released_frames: 0,
        }
    }

    pub fn configure(&mut self) {
        self.phase = VideoDecodePhase::Streaming;
        self.pending_inputs = 0;
        self.eos_queued = false;
        self.eos_output_seen = false;
    }

    /// Flush codecs after a seek: clears pending/EOS bookkeeping and returns to
    /// streaming so the new keyframe can be queued immediately.
    pub fn flush(&mut self) {
        self.phase = VideoDecodePhase::Streaming;
        self.pending_inputs = 0;
        self.eos_queued = false;
        self.eos_output_seen = false;
    }

    pub fn mark_error(&mut self) {
        self.phase = VideoDecodePhase::Error;
    }

    #[must_use]
    pub fn phase(&self) -> VideoDecodePhase {
        self.phase
    }

    #[must_use]
    pub fn max_in_flight(&self) -> u32 {
        self.max_in_flight
    }

    #[must_use]
    pub fn pending_inputs(&self) -> u32 {
        self.pending_inputs
    }

    /// Whether the worker may queue another encoded packet right now.
    #[must_use]
    pub fn can_accept_input(&self) -> bool {
        self.phase == VideoDecodePhase::Streaming
            && !self.eos_queued
            && self.pending_inputs < self.max_in_flight
    }

    /// Account for a successfully queued input buffer.
    pub fn on_input_queued(&mut self) -> bool {
        if !self.can_accept_input() {
            return false;
        }
        self.pending_inputs = self.pending_inputs.saturating_add(1);
        self.queued_frames = self.queued_frames.saturating_add(1);
        true
    }

    /// Whether the EOS input buffer still has to be queued (once input is fully
    /// consumed and the decoder is still streaming).
    #[must_use]
    pub fn needs_eos_input(&self) -> bool {
        self.phase == VideoDecodePhase::Streaming && !self.eos_queued
    }

    /// Mark the empty EOS input buffer as queued; returns `false` if it was
    /// already queued or the state machine is not streaming.
    pub fn on_eos_queued(&mut self) -> bool {
        if !self.needs_eos_input() {
            return false;
        }
        self.eos_queued = true;
        self.phase = VideoDecodePhase::Draining;
        true
    }

    /// Account for one released output buffer. Returns `true` when the EOS
    /// output buffer was seen (the caller still releases the buffer itself).
    pub fn on_output_released(&mut self, eos_flag: bool) -> bool {
        self.pending_inputs = self.pending_inputs.saturating_sub(1);
        self.released_frames = self.released_frames.saturating_add(1);
        if eos_flag {
            self.eos_output_seen = true;
            self.phase = VideoDecodePhase::Ended;
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn is_ended(&self) -> bool {
        self.phase == VideoDecodePhase::Ended && self.eos_output_seen
    }

    #[must_use]
    pub fn queued_frames(&self) -> u64 {
        self.queued_frames
    }

    #[must_use]
    pub fn released_frames(&self) -> u64 {
        self.released_frames
    }
}

/// Underrun recovery state for the audio output worker.
///
/// The ring is allowed to drain below `rebuffer_frames`; when it hits zero
/// during active playback the worker writes a short silence burst and marks an
/// underrun episode. The episode clears only once the decode worker has
/// refilled at least `rebuffer_frames` again, which prevents audible stutter
/// from oscillating around an empty ring.
#[derive(Debug, Clone)]
pub struct AudioBufferState {
    rebuffer_frames: u64,
    underrun: bool,
    underrun_events: u64,
    silence_frames: u64,
    started: bool,
}

impl AudioBufferState {
    #[must_use]
    pub fn new(rebuffer_frames: u64) -> Self {
        Self {
            rebuffer_frames: rebuffer_frames.max(1),
            underrun: false,
            underrun_events: 0,
            silence_frames: 0,
            started: false,
        }
    }

    /// Record that `frames` are currently buffered in the ring.
    pub fn on_buffered_frames(&mut self, frames: u64) {
        if frames > 0 {
            self.started = true;
        }
        if self.underrun && frames >= self.rebuffer_frames {
            self.underrun = false;
        }
    }

    /// Record that the ring was empty while playback was requested.
    pub fn on_empty(&mut self) {
        if !self.underrun {
            self.underrun = true;
            self.underrun_events = self.underrun_events.saturating_add(1);
        }
    }

    /// Record a silence burst written while recovering from an underrun.
    pub fn on_silence(&mut self, frames: u64) {
        self.silence_frames = self.silence_frames.saturating_add(frames);
    }

    #[must_use]
    pub fn in_underrun(&self) -> bool {
        self.underrun
    }

    #[must_use]
    pub fn underrun_events(&self) -> u64 {
        self.underrun_events
    }

    #[must_use]
    pub fn silence_frames(&self) -> u64 {
        self.silence_frames
    }

    #[must_use]
    pub fn started(&self) -> bool {
        self.started
    }

    pub fn reset(&mut self) {
        self.underrun = false;
        self.started = false;
    }
}

/// Rebuffer threshold for audio underrun recovery (100 ms at 48 kHz).
pub const AUDIO_REBUFFER_FRAMES: u64 = 4_800;
/// Number of silence frames written on an underrun (one 10 ms burst at 48 kHz).
pub const AUDIO_UNDERRUN_SILENCE_FRAMES: u64 = 480;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_on_time_early_and_late_frames() {
        let mut clock = AvSyncClock::default();
        clock.update_audio_pts(1_000_000);
        assert_eq!(
            clock.classify_video_frame(1_005_000),
            FrameAction::RenderNow
        );
        assert_eq!(
            clock.classify_video_frame(1_050_000),
            FrameAction::WaitUs(50_000)
        );
        assert_eq!(clock.classify_video_frame(900_000), FrameAction::Drop);
        assert_eq!(clock.dropped_frames(), 1);
    }

    #[test]
    fn schedules_early_frames_with_absolute_monotonic_timestamps() {
        let mut clock = AvSyncClock::default();
        clock.update_audio_pts(2_000_000);
        let on_time = clock.schedule_video_frame(2_010_000, 10_000);
        assert_eq!(on_time.action, FrameAction::RenderNow);
        assert!(on_time.render);
        assert_eq!(on_time.timestamp_ns, None);

        let early = clock.schedule_video_frame(2_050_000, 10_000);
        assert_eq!(early.action, FrameAction::WaitUs(50_000));
        assert!(early.render);
        assert_eq!(early.timestamp_ns, Some(10_000 + 50_000_000));

        let late = clock.schedule_video_frame(1_900_000, 10_000);
        assert_eq!(late.action, FrameAction::Drop);
        assert!(!late.render);
        assert_eq!(late.timestamp_ns, None);
        assert_eq!(clock.dropped_frames(), 1);
    }

    #[test]
    fn rate_scales_early_frame_delay_and_clamps_to_ceiling() {
        let mut clock = AvSyncClock::default();
        clock.update_audio_pts(0);
        clock.set_rate(2.0);
        assert_eq!(
            clock.schedule_video_frame(100_000, 0).action,
            FrameAction::WaitUs(50_000)
        );
        clock.set_rate(0.25);
        clock.update_audio_pts(0);
        assert_eq!(
            clock.schedule_video_frame(100_000, 0).action,
            FrameAction::WaitUs(MAX_SCHEDULE_AHEAD_US)
        );
        clock.set_rate(f32::NAN);
        assert!((clock.rate() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn video_state_enforces_input_backpressure() {
        let mut state = VideoDecodeState::new(2);
        assert_eq!(state.phase(), VideoDecodePhase::Idle);
        assert!(!state.can_accept_input());
        state.configure();
        assert_eq!(state.phase(), VideoDecodePhase::Streaming);
        assert!(state.on_input_queued());
        assert!(state.on_input_queued());
        assert!(!state.can_accept_input());
        assert!(!state.on_input_queued());
        assert_eq!(state.pending_inputs(), 2);

        assert!(!state.on_output_released(false));
        assert_eq!(state.pending_inputs(), 1);
        assert!(state.can_accept_input());
        assert!(state.on_input_queued());
        assert_eq!(state.pending_inputs(), 2);
    }

    #[test]
    fn video_state_queues_eos_once_then_drains_to_ended() {
        let mut state = VideoDecodeState::new(3);
        state.configure();
        assert!(state.on_input_queued());
        assert!(state.needs_eos_input());
        assert!(state.on_eos_queued());
        assert!(!state.on_eos_queued());
        assert_eq!(state.phase(), VideoDecodePhase::Draining);
        assert!(!state.can_accept_input());
        assert!(!state.needs_eos_input());

        assert!(!state.on_output_released(false));
        assert_eq!(state.phase(), VideoDecodePhase::Draining);
        assert!(!state.is_ended());
        assert!(state.on_output_released(true));
        assert!(state.is_ended());
        assert_eq!(state.phase(), VideoDecodePhase::Ended);
        assert_eq!(state.queued_frames(), 1);
        assert_eq!(state.released_frames(), 2);
    }

    #[test]
    fn video_flush_after_seek_clears_eos_and_pending_state() {
        let mut state = VideoDecodeState::new(2);
        state.configure();
        assert!(state.on_input_queued());
        assert!(state.on_eos_queued());
        assert_eq!(state.phase(), VideoDecodePhase::Draining);
        state.flush();
        assert_eq!(state.phase(), VideoDecodePhase::Streaming);
        assert_eq!(state.pending_inputs(), 0);
        assert!(!state.is_ended());
        assert!(state.can_accept_input());
        assert!(state.needs_eos_input());
        state.mark_error();
        assert_eq!(state.phase(), VideoDecodePhase::Error);
        assert!(!state.can_accept_input());
        state.configure();
        assert_eq!(state.phase(), VideoDecodePhase::Streaming);
    }

    #[test]
    fn audio_buffer_state_tracks_underrun_episodes_and_recovery() {
        let mut state = AudioBufferState::new(AUDIO_REBUFFER_FRAMES);
        assert!(!state.started());
        state.on_empty();
        assert!(state.in_underrun());
        assert_eq!(state.underrun_events(), 1);
        state.on_empty();
        assert_eq!(state.underrun_events(), 1, "one episode until recovery");
        state.on_silence(AUDIO_UNDERRUN_SILENCE_FRAMES);
        assert_eq!(state.silence_frames(), AUDIO_UNDERRUN_SILENCE_FRAMES);

        state.on_buffered_frames(2_400);
        assert!(
            state.in_underrun(),
            "below rebuffer threshold stays in underrun"
        );
        state.on_buffered_frames(AUDIO_REBUFFER_FRAMES);
        assert!(!state.in_underrun());
        assert!(state.started());

        state.on_empty();
        assert_eq!(state.underrun_events(), 2);
        state.reset();
        assert!(!state.in_underrun());
        assert!(!state.started());
    }
}
