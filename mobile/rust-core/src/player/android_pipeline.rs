//! Android playback pipeline: `AMediaCodec` decode worker + byte-budgeted
//! packet queues + `PcmRing` + independent `AAudio` output worker.
//!
//! Threading model:
//! - The engine's async pump calls [`AndroidPipeline::feed_video`] /
//!   [`feed_audio`]. Each queue is bounded by a `tokio::sync::Semaphore` byte
//!   budget; a packet owns its permits until the decode worker drops it.
//! - `vundabar-decode` owns the codecs and the `PcmRing` producer. It never
//!   touches the Android UI thread.
//! - `vundabar-audio` owns the `AAudioStream` and pops PCM from the ring,
//!   applying software gain and publishing the audible position (submitted
//!   frames minus estimated device latency) as the master clock.
//! - Control commands (`configure`, `flush`, `surface`, `close`) are
//!   acknowledged so the engine observes synchronous seek/flush semantics.
//!
//! Flush semantics: pending packet queues are drained (returning budget
//! permits), codecs are flushed, the PCM ring is flushed, and the AAudio
//! stream is paused+flushed with frame counters reset to the new base position.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::player::DemuxPacket;
use crate::player::ndk_ffi::{AaudioStream, SendWindow};
use crate::player::pipeline::{PipelineStats, StatsSnapshot};
use crate::player::ring::{PcmFormat, PcmRing};

#[path = "android_codec.rs"]
mod codec;
#[path = "android_decode.rs"]
mod decode;

use decode::DecodeWorker;

pub(super) const VIDEO_QUEUE_BUDGET_BYTES: usize = 24 * 1024 * 1024;
pub(super) const AUDIO_QUEUE_BUDGET_BYTES: usize = 6 * 1024 * 1024;
pub(super) const AUDIO_RING_BUDGET_BYTES: usize = 4 * 1024 * 1024;
pub(super) const AUDIO_REBUFFER_FRAMES: u64 = 4_800;
pub(super) const ACK_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const CODEC_TIMEOUT_US: i64 = 10_000;

/// Packet job carried to the decode worker. `packet == None` is an EOS marker;
/// `permit` releases the byte budget when the job is processed or drained.
pub(super) struct DecodeJob {
    pub packet: Option<DemuxPacket>,
    /// Holds the queue byte-budget permit until the job is processed or
    /// drained on flush.
    pub _permit: Option<OwnedSemaphorePermit>,
}

/// Byte-budgeted packet channel.
pub(super) struct QueueChannel {
    tx: Mutex<Sender<DecodeJob>>,
    semaphore: Arc<Semaphore>,
    budget_bytes: u32,
}

impl QueueChannel {
    fn new(budget_bytes: usize) -> (Self, Receiver<DecodeJob>) {
        let (tx, rx) = mpsc::channel();
        let budget = u32::try_from(budget_bytes).unwrap_or(u32::MAX);
        (
            Self {
                tx: Mutex::new(tx),
                semaphore: Arc::new(Semaphore::new(budget_bytes)),
                budget_bytes: budget,
            },
            rx,
        )
    }

    async fn feed(&self, packet: DemuxPacket) -> Result<(), String> {
        let bytes = packet.data.len().max(1);
        let permits = u32::try_from(bytes)
            .unwrap_or(self.budget_bytes)
            .min(self.budget_bytes)
            .max(1);
        let permit = Arc::clone(&self.semaphore)
            .acquire_many_owned(permits)
            .await
            .map_err(|_| "pipeline packet queue closed".to_owned())?;
        let job = DecodeJob {
            packet: Some(packet),
            _permit: Some(permit),
        };
        self.tx
            .lock()
            .send(job)
            .map_err(|_| "decode worker closed".to_owned())
    }

    fn send_eos(&self) -> Result<(), String> {
        let job = DecodeJob {
            packet: None,
            _permit: None,
        };
        self.tx
            .lock()
            .send(job)
            .map_err(|_| "decode worker closed".to_owned())
    }
}

pub(super) enum DecodeCommand {
    ConfigureVideo {
        track: crate::player::DemuxTrack,
        ack: Sender<Result<(), String>>,
    },
    ConfigureAudio {
        track: crate::player::DemuxTrack,
        ack: Sender<Result<(), String>>,
    },
    Flush {
        position_ms: i64,
        ack: Sender<Result<(), String>>,
    },
    SurfaceChanged,
    Close {
        ack: Sender<()>,
    },
}

/// Commands from the decode worker to the AAudio output worker.
pub(super) enum OutputCommand {
    Open {
        ring: Arc<PcmRing>,
        format: PcmFormat,
        ack: Sender<Result<(), String>>,
    },
    Flush {
        base_us: i64,
        ack: Sender<Result<(), String>>,
    },
    Close {
        ack: Sender<()>,
    },
}

/// Shared state handed to both workers.
pub(super) struct Shared {
    pub stats: Arc<PipelineStats>,
    pub playing: Arc<AtomicBool>,
    pub rate_bits: Arc<AtomicU32>,
    pub volume_milli: Arc<AtomicU32>,
    pub flush_requested: Arc<AtomicU64>,
    pub window: Arc<Mutex<Option<Arc<SendWindow>>>>,
}

/// AAudio output worker state.
struct OutputWorker {
    shared: Shared,
    stream: Option<AaudioStream>,
    ring: Option<Arc<PcmRing>>,
    format: PcmFormat,
    source_rate: u32,
    resample_phase: f64,
    base_us: i64,
    frames_written: u64,
    started: bool,
    underrun_active: bool,
    eos_deadline: Option<Instant>,
    eos_drained: bool,
    pending: Vec<f32>,
    pending_pos: usize,
    chunk: Vec<f32>,
}

impl OutputWorker {
    fn new(shared: Shared) -> Self {
        Self {
            shared,
            stream: None,
            ring: None,
            format: PcmFormat {
                sample_rate: 48_000,
                channels: 2,
            },
            source_rate: 48_000,
            resample_phase: 0.0,
            base_us: 0,
            frames_written: 0,
            started: false,
            underrun_active: false,
            eos_deadline: None,
            eos_drained: false,
            pending: Vec::new(),
            pending_pos: 0,
            chunk: Vec::new(),
        }
    }

    fn run(mut self, rx: Receiver<OutputCommand>) {
        loop {
            while let Ok(command) = rx.try_recv() {
                if !self.handle(command) {
                    self.shutdown();
                    return;
                }
            }
            self.pump_step();
            match rx.recv_timeout(Duration::from_millis(3)) {
                Ok(command) => {
                    if !self.handle(command) {
                        self.shutdown();
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.shutdown();
                    return;
                }
            }
        }
    }

    fn shutdown(&mut self) {
        self.stream = None;
        self.ring = None;
        self.pending.clear();
        self.pending_pos = 0;
        self.shared.playing.store(false, Ordering::Release);
    }

    fn handle(&mut self, command: OutputCommand) -> bool {
        match command {
            OutputCommand::Open { ring, format, ack } => {
                if let Some(old_ring) = self.ring.take() {
                    old_ring.close();
                }
                self.stream = None;
                self.frames_written = 0;
                self.started = false;
                self.underrun_active = false;
                self.eos_deadline = None;
                self.eos_drained = false;
                self.pending.clear();
                self.pending_pos = 0;
                self.resample_phase = 0.0;
                self.base_us = self.shared.stats.position_us.load(Ordering::Acquire);
                self.source_rate = format.sample_rate.max(1);
                self.format = format;
                self.shared.stats.audio_underrun_active.store(false, Ordering::Release);
                let result = match AaudioStream::open(format) {
                    Ok(stream) => {
                        self.format = stream.format();
                        self.stream = Some(stream);
                        self.ring = Some(ring);
                        Ok(())
                    }
                    Err(err) => {
                        self.ring = None;
                        Err(err)
                    }
                };
                let _ = ack.send(result);
                true
            }
            OutputCommand::Flush { base_us, ack } => {
                let mut error = None;
                if let Some(stream) = &self.stream
                    && let Err(err) = stream.flush()
                {
                    error = Some(err);
                }
                self.frames_written = 0;
                self.base_us = base_us.max(0);
                self.started = false;
                self.underrun_active = false;
                self.eos_deadline = None;
                self.eos_drained = false;
                self.pending.clear();
                self.pending_pos = 0;
                self.shared.stats.position_us.store(self.base_us, Ordering::Release);
                self.shared
                    .stats
                    .audio_underrun_active
                    .store(false, Ordering::Release);
                self.shared.stats.audio_eos.store(false, Ordering::Release);
                self.shared.stats.audio_drained.store(false, Ordering::Release);
                let _ = ack.send(match error {
                    Some(err) => Err(err),
                    None => Ok(()),
                });
                true
            }
            OutputCommand::Close { ack } => {
                self.shutdown();
                let _ = ack.send(());
                false
            }
        }
    }

    fn publish_position(&self) {
        let rate = u64::from(self.format.sample_rate.max(1));
        let latency = self
            .stream
            .as_ref()
            .map_or(0, |stream| u64::try_from(stream.latency_frames().max(0)).unwrap_or(0));
        let audible = self.frames_written.saturating_sub(latency);
        let position_us = self
            .base_us
            .saturating_add(i64::try_from(audible.saturating_mul(1_000_000) / rate).unwrap_or(0));
        self.shared.stats.position_us.store(position_us, Ordering::Release);
    }

    fn publish_end_position(&self) {
        let rate = u64::from(self.format.sample_rate.max(1));
        let position_us = self
            .base_us
            .saturating_add(i64::try_from(self.frames_written.saturating_mul(1_000_000) / rate).unwrap_or(0));
        self.shared.stats.position_us.store(position_us, Ordering::Release);
    }

    fn record_error(&mut self, message: String) {
        self.shared.stats.set_error(message);
        self.stream = None;
        self.started = false;
    }

    fn pump_step(&mut self) {
        let (Some(stream), Some(ring)) = (&self.stream, &self.ring) else {
            return;
        };
        let playing = self.shared.playing.load(Ordering::Acquire);
        if !playing {
            if self.started {
                let _ = stream.pause();
                self.started = false;
            }
            self.publish_position();
            return;
        }
        let format = self.format;
        let channels = usize::from(format.channels).max(1);
        let eos = self.shared.stats.audio_eos.load(Ordering::Acquire);
        // End-of-stream drain: wait for the estimated device latency so the
        // last buffered frames are heard before declaring the stream drained.
        if eos && self.pending_pos >= self.pending.len() && ring.available_frames() == 0 {
            if self.eos_deadline.is_none() {
                let rate = u64::from(format.sample_rate.max(1));
                let latency = self
                    .stream
                    .as_ref()
                    .map_or(0, |stream| u64::try_from(stream.latency_frames().max(0)).unwrap_or(0));
                let remaining = latency.min(self.frames_written);
                let delay_us = remaining.saturating_mul(1_000_000) / rate;
                self.eos_deadline = Some(Instant::now() + Duration::from_micros(delay_us));
                self.publish_end_position();
            }
            if self
                .eos_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
                && !self.eos_drained
            {
                self.eos_drained = true;
                self.publish_end_position();
                self.shared
                    .stats
                    .audio_drained
                    .store(true, Ordering::Release);
                if self.started {
                    let _ = stream.pause();
                    self.started = false;
                }
            }
            return;
        }
        if !self.started {
            let available = ring.available_frames();
            if available < AUDIO_REBUFFER_FRAMES && !eos {
                return;
            }
            if available == 0 && !eos {
                return;
            }
            if let Err(err) = stream.start() {
                self.record_error(format!("AAudio start: {err}"));
                return;
            }
            self.started = true;
            if self.underrun_active {
                self.underrun_active = false;
                self.shared
                    .stats
                    .audio_underrun_active
                    .store(false, Ordering::Release);
            }
        }
        if self.pending_pos >= self.pending.len() {
            self.pending.clear();
            self.pending_pos = 0;
            let need = 1024 * channels;
            if self.chunk.len() != need {
                self.chunk.resize(need, 0.0);
            }
            let popped = ring.pop(&mut self.chunk, Duration::ZERO);
            if popped.samples_read == 0 {
                if ring.available_frames() == 0 && !eos {
                    if !self.underrun_active {
                        self.underrun_active = true;
                        self.shared
                            .stats
                            .audio_underrun_active
                            .store(true, Ordering::Release);
                        self.shared
                            .stats
                            .audio_underruns
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    if self.started {
                        let _ = stream.pause();
                        self.started = false;
                    }
                    self.publish_position();
                }
                return;
            }
            let raw_samples = &self.chunk[..popped.samples_read];
            if self.source_rate > 0
                && self.format.sample_rate > 0
                && self.source_rate != self.format.sample_rate
                && channels > 0
            {
                let in_frames = raw_samples.len() / channels;
                let step = f64::from(self.source_rate) / f64::from(self.format.sample_rate);
                let mut pos = self.resample_phase;
                while in_frames > 0 && pos < in_frames as f64 {
                    let i0 = (pos as usize).min(in_frames - 1);
                    let i1 = (i0 + 1).min(in_frames - 1);
                    let frac = (pos - i0 as f64) as f32;
                    for ch in 0..channels {
                        let s0 = raw_samples[i0 * channels + ch];
                        let s1 = raw_samples[i1 * channels + ch];
                        self.pending.push(s0 + (s1 - s0) * frac);
                    }
                    pos += step;
                }
                self.resample_phase = (pos - in_frames as f64).max(0.0);
            } else {
                self.pending.extend_from_slice(raw_samples);
            }
            self.pending_pos = 0;
        }
        let frames_left = (self.pending.len() - self.pending_pos) / channels;
        let frames = frames_left.min(1024);
        let start = self.pending_pos;
        let end = start + frames * channels;
        let milli = self.shared.volume_milli.load(Ordering::Relaxed);
        let gain_buf: Vec<f32>;
        let slice_to_write: &[f32] = if milli != 1000 {
            let gain = milli as f32 / 1000.0;
            gain_buf = self.pending[start..end].iter().map(|s| s * gain).collect();
            &gain_buf
        } else {
            &self.pending[start..end]
        };
        match stream.write(slice_to_write, 10_000_000) {
            Ok(written) => {
                self.pending_pos = start + written * channels;
                if written > 0 {
                    self.frames_written = self.frames_written.saturating_add(written as u64);
                }
                self.publish_position();
            }
            Err(err) if err.contains("-899") || err.contains("DISCONNECTED") => {
                // Device output disconnected (headphones/Bluetooth); drop stream
                // so the next pump step reopens cleanly on the active route.
                self.stream = None;
            }
            Err(err) => {
                self.record_error(format!("audio output: {err}"));
            }
        }
    }
}

/// Android implementation of the cross-platform [`crate::player::pipeline::Pipeline`].
pub struct AndroidPipeline {
    shared: Shared,
    audio_q: QueueChannel,
    video_q: QueueChannel,
    control_tx: Mutex<Option<Sender<DecodeCommand>>>,
    decode_handle: Mutex<Option<JoinHandle<()>>>,
    output_handle: Mutex<Option<JoinHandle<()>>>,
    released: AtomicBool,
}

impl AndroidPipeline {
    #[must_use]
    pub fn new() -> Self {
        let (audio_q, audio_rx) = QueueChannel::new(AUDIO_QUEUE_BUDGET_BYTES);
        let (video_q, video_rx) = QueueChannel::new(VIDEO_QUEUE_BUDGET_BYTES);
        let (control_tx, control_rx) = mpsc::channel();
        let (output_tx, output_rx) = mpsc::channel();
        let shared = Shared {
            stats: Arc::new(PipelineStats::new()),
            playing: Arc::new(AtomicBool::new(false)),
            rate_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            volume_milli: Arc::new(AtomicU32::new(1000)),
            flush_requested: Arc::new(AtomicU64::new(0)),
            window: Arc::new(Mutex::new(None)),
        };
        let worker = DecodeWorker::new(
            Shared {
                stats: Arc::clone(&shared.stats),
                playing: Arc::clone(&shared.playing),
                rate_bits: Arc::clone(&shared.rate_bits),
                volume_milli: Arc::clone(&shared.volume_milli),
                flush_requested: Arc::clone(&shared.flush_requested),
                window: Arc::clone(&shared.window),
            },
            audio_rx,
            video_rx,
            output_tx,
        );
        let decode_handle = std::thread::Builder::new()
            .name("vundabar-decode".to_owned())
            .spawn(move || worker.run(control_rx))
            .ok();
        let output_worker = OutputWorker::new(Shared {
            stats: Arc::clone(&shared.stats),
            playing: Arc::clone(&shared.playing),
            rate_bits: Arc::clone(&shared.rate_bits),
            volume_milli: Arc::clone(&shared.volume_milli),
            flush_requested: Arc::clone(&shared.flush_requested),
            window: Arc::clone(&shared.window),
        });
        let output_handle = std::thread::Builder::new()
            .name("vundabar-audio".to_owned())
            .spawn(move || output_worker.run(output_rx))
            .ok();
        if decode_handle.is_none() || output_handle.is_none() {
            shared
                .stats
                .set_error("failed to spawn Android decode/audio worker thread");
        }
        Self {
            shared,
            audio_q,
            video_q,
            control_tx: Mutex::new(Some(control_tx)),
            decode_handle: Mutex::new(decode_handle),
            output_handle: Mutex::new(output_handle),
            released: AtomicBool::new(false),
        }
    }

    fn request(
        &self,
        build: impl FnOnce(Sender<Result<(), String>>) -> DecodeCommand,
    ) -> Result<(), String> {
        let (ack_tx, ack_rx) = mpsc::channel();
        let command = build(ack_tx);
        let sender = self
            .control_tx
            .lock()
            .clone()
            .ok_or_else(|| "decode worker is not running".to_owned())?;
        sender
            .send(command)
            .map_err(|_| "decode worker is not running".to_owned())?;
        match ack_rx.recv_timeout(ACK_TIMEOUT) {
            Ok(result) => result,
            Err(_) => Err("decode worker did not acknowledge command".to_owned()),
        }
    }

    pub fn configure_video(&self, track: &crate::player::DemuxTrack) -> Result<(), String> {
        if self.released.load(Ordering::Acquire) {
            return Err("pipeline released".to_owned());
        }
        let track = track.clone();
        self.request(move |ack| DecodeCommand::ConfigureVideo { track, ack })
    }

    pub fn configure_audio(&self, track: &crate::player::DemuxTrack) -> Result<(), String> {
        if self.released.load(Ordering::Acquire) {
            return Err("pipeline released".to_owned());
        }
        let track = track.clone();
        self.request(move |ack| DecodeCommand::ConfigureAudio { track, ack })
    }

    pub async fn feed_video(&self, packet: DemuxPacket) -> Result<(), String> {
        self.video_q.feed(packet).await
    }

    pub async fn feed_audio(&self, packet: DemuxPacket) -> Result<(), String> {
        self.audio_q.feed(packet).await
    }

    pub async fn end_of_stream(&self) -> Result<(), String> {
        self.audio_q.send_eos()?;
        self.video_q.send_eos()?;
        Ok(())
    }

    pub fn set_playing(&self, playing: bool) {
        self.shared.playing.store(playing, Ordering::Release);
    }

    pub fn set_rate(&self, rate: f32) {
        let clamped = if rate.is_finite() {
            rate.clamp(0.25, 4.0)
        } else {
            1.0
        };
        self.shared
            .rate_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let milli = if muted {
            0
        } else {
            (clamped * 1000.0).round().clamp(0.0, 1000.0) as u32
        };
        self.shared.volume_milli.store(milli, Ordering::Release);
    }

    pub fn flush(&self, position_ms: i64) -> Result<(), String> {
        if self.released.load(Ordering::Acquire) {
            return Err("pipeline released".to_owned());
        }
        let position_ms = position_ms.max(0);
        self.shared.flush_requested.fetch_add(1, Ordering::AcqRel);
        self.shared.stats.clear_error();
        let result = self.request(|ack| DecodeCommand::Flush { position_ms, ack });
        self.shared.stats.reset_for_flush(position_ms);
        result
    }

    #[must_use]
    pub fn stats(&self) -> StatsSnapshot {
        self.shared.stats.snapshot()
    }

    #[must_use]
    pub fn has_surface(&self) -> bool {
        self.shared.window.lock().is_some()
    }

    /// Attach or detach the output surface. Ownership of a non-null retained
    /// `ANativeWindow*` transfers to the pipeline.
    ///
    /// # Safety
    /// `raw_window` must be null or a valid retained `ANativeWindow*`.
    pub unsafe fn set_native_window(&self, raw_window: *mut std::ffi::c_void) {
        // SAFETY: caller transfers ownership of a retained ANativeWindow*
        // (or null); SendWindow releases it on drop.
        let window = unsafe { SendWindow::from_raw(raw_window) };
        if self.released.load(Ordering::Acquire) {
            drop(window);
            return;
        }
        *self.shared.window.lock() = window;
        if let Some(sender) = self.control_tx.lock().clone() {
            let _ = sender.send(DecodeCommand::SurfaceChanged);
        }
    }

    /// Stop both workers and release native codecs/streams (idempotent).
    pub fn release(&self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        self.audio_q.semaphore.close();
        self.video_q.semaphore.close();
        // Wake a decode worker parked in the blocking PCM-ring push loop (e.g.
        // paused with a full ring) so it can observe the Close command.
        self.shared.flush_requested.fetch_add(1, Ordering::AcqRel);
        let sender = self.control_tx.lock().take();
        if let Some(sender) = sender {
            let (ack_tx, ack_rx) = mpsc::channel();
            if sender.send(DecodeCommand::Close { ack: ack_tx }).is_ok() {
                let _ = ack_rx.recv_timeout(Duration::from_secs(1));
            }
        }
        if let Some(handle) = self.decode_handle.lock().take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.output_handle.lock().take() {
            let _ = handle.join();
        }
        self.shared.window.lock().take();
        self.shared.playing.store(false, Ordering::Release);
    }
}

impl Default for AndroidPipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AndroidPipeline {
    fn drop(&mut self) {
        self.release();
    }
}

/// Monotonic clock in nanoseconds matching `Surface` / `releaseOutputBufferAtTime`.
pub(super) fn monotonic_ns() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid writable timespec and CLOCK_MONOTONIC is a valid
    // clock id; clock_gettime fills `ts` without retaining pointers.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if status != 0 {
        return 0;
    }
    i64::try_from(ts.tv_sec)
        .unwrap_or(0)
        .saturating_mul(1_000_000_000)
        .saturating_add(i64::from(ts.tv_nsec))
}
