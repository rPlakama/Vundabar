//! Byte-budgeted PCM ring buffer shared between the decode worker (producer)
//! and the independent AAudio output worker (consumer).
//!
//! The ring owns one fixed-capacity `VecDeque<f32>` allocated at construction
//! time; nothing is allocated on the audio path and the default budget is
//! deliberately smaller than the `2^21` stereo-f32-frame (`16 MiB`) ceiling
//! from the task contract. Pushes block with a timeout when the ring is full
//! (backpressure for the decoder); pops block with a timeout when the ring is
//! empty (the output worker counts an underrun and writes silence instead of
//! spinning). `flush()` bumps a generation counter and drops queued samples on
//! seek / track switches.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

/// Default byte budget: 4 MiB ≡ `2^19` stereo f32 frames (~10.9 s at 48 kHz).
/// Strictly below the `2^21` stereo-frame (16 MiB) contract ceiling.
pub const DEFAULT_RING_BUDGET_BYTES: usize = 4 * 1024 * 1024;
/// Hard ceiling: `2^21` stereo f32 frames = 16 MiB.
pub const MAX_RING_BUDGET_BYTES: usize = 16 * 1024 * 1024;
/// Smallest sensible budget; keeps at least a few frames even for tests.
pub const MIN_RING_BUDGET_BYTES: usize = 64;

/// PCM layout of the ring (interleaved `f32` samples).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl PcmFormat {
    pub fn new(sample_rate: u32, channels: u16) -> Result<Self, String> {
        if sample_rate == 0 || sample_rate > 384_000 {
            return Err(format!("invalid PCM sample rate: {sample_rate}"));
        }
        if channels == 0 || channels > 8 {
            return Err(format!("invalid PCM channel count: {channels}"));
        }
        Ok(Self {
            sample_rate,
            channels,
        })
    }

    #[must_use]
    pub fn bytes_per_frame(self) -> usize {
        usize::from(self.channels) * size_of::<f32>()
    }

    #[must_use]
    pub fn frames_to_bytes(self, frames: u64) -> u64 {
        frames.saturating_mul(self.bytes_per_frame() as u64)
    }

    #[must_use]
    pub fn frames_to_us(self, frames: u64) -> i64 {
        let numerator = u128::from(frames) * 1_000_000;
        let denom = u128::from(self.sample_rate).max(1);
        i64::try_from(numerator / denom).unwrap_or(i64::MAX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PushResult {
    pub samples_written: usize,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PopResult {
    pub samples_read: usize,
    pub timed_out: bool,
    pub generation: u64,
}

/// Snapshot of ring counters for diagnostics / snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RingStats {
    pub capacity_frames: u64,
    pub available_frames: u64,
    pub pushed_frames: u64,
    pub popped_frames: u64,
    pub flush_count: u64,
    pub underruns: u64,
    pub overruns: u64,
}

struct RingInner {
    samples: VecDeque<f32>,
    capacity_samples: usize,
    generation: u64,
    closed: bool,
    pushed_samples: u64,
    popped_samples: u64,
    flush_count: u64,
}

/// Lock-backed bounded PCM ring. `push`/`pop` are `&self` so producer and
/// consumer can share one `Arc<PcmRing>` without unsafe code.
pub struct PcmRing {
    format: PcmFormat,
    inner: Mutex<RingInner>,
    not_empty: Condvar,
    not_full: Condvar,
    underruns: AtomicU64,
    overruns: AtomicU64,
}

impl PcmRing {
    /// Allocate a ring for `format` with at most `budget_bytes` of PCM data.
    /// The budget is clamped into `[MIN_RING_BUDGET_BYTES, MAX_RING_BUDGET_BYTES]`
    /// and rounded down to a whole number of frames.
    pub fn new(format: PcmFormat, budget_bytes: usize) -> Self {
        let clamped = budget_bytes.clamp(MIN_RING_BUDGET_BYTES, MAX_RING_BUDGET_BYTES);
        let frame_bytes = format.bytes_per_frame().max(1);
        let frames = (clamped / frame_bytes).max(1);
        let capacity_samples = frames * usize::from(format.channels);
        Self {
            format,
            inner: Mutex::new(RingInner {
                samples: VecDeque::with_capacity(capacity_samples),
                capacity_samples,
                generation: 0,
                closed: false,
                pushed_samples: 0,
                popped_samples: 0,
                flush_count: 0,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            underruns: AtomicU64::new(0),
            overruns: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn format(&self) -> PcmFormat {
        self.format
    }

    #[must_use]
    pub fn capacity_bytes(&self) -> usize {
        self.inner.lock().capacity_samples * size_of::<f32>()
    }

    #[must_use]
    pub fn capacity_frames(&self) -> u64 {
        let inner = self.inner.lock();
        (inner.capacity_samples / usize::from(self.format.channels)) as u64
    }

    #[must_use]
    pub fn available_samples(&self) -> usize {
        self.inner.lock().samples.len()
    }

    #[must_use]
    pub fn available_frames(&self) -> u64 {
        (self.inner.lock().samples.len() / usize::from(self.format.channels)) as u64
    }

    #[must_use]
    pub fn free_samples(&self) -> usize {
        let inner = self.inner.lock();
        inner.capacity_samples.saturating_sub(inner.samples.len())
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.inner.lock().generation
    }

    /// Push interleaved samples, blocking up to `timeout` while the ring is
    /// full. Returns how many samples were accepted; a short write only happens
    /// on timeout or when the ring was closed.
    pub fn push(&self, input: &[f32], timeout: Duration) -> PushResult {
        if input.is_empty() {
            return PushResult::default();
        }
        let deadline = Instant::now() + timeout;
        let mut written = 0usize;
        let mut timed_out = false;
        let mut guard = self.inner.lock();
        while written < input.len() {
            if guard.closed {
                break;
            }
            let free = guard.capacity_samples.saturating_sub(guard.samples.len());
            if free > 0 {
                let take = free.min(input.len() - written);
                for sample in &input[written..written + take] {
                    guard.samples.push_back(*sample);
                }
                guard.pushed_samples = guard.pushed_samples.saturating_add(take as u64);
                written += take;
                self.not_empty.notify_all();
                continue;
            }
            if timeout.is_zero() {
                timed_out = true;
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                timed_out = true;
                break;
            }
            let wait = self.not_full.wait_for(&mut guard, deadline - now);
            if wait.timed_out() {
                timed_out = true;
                break;
            }
        }
        if timed_out && written < input.len() {
            self.overruns.fetch_add(1, Ordering::Relaxed);
        }
        PushResult {
            samples_written: written,
            timed_out,
        }
    }

    /// Pop up to `out.len()` samples, blocking up to `timeout` while empty.
    pub fn pop(&self, out: &mut [f32], timeout: Duration) -> PopResult {
        if out.is_empty() {
            return PopResult {
                samples_read: 0,
                timed_out: false,
                generation: self.generation(),
            };
        }
        let deadline = Instant::now() + timeout;
        let mut guard = self.inner.lock();
        loop {
            if !guard.samples.is_empty() {
                let take = guard.samples.len().min(out.len());
                for slot in &mut out[..take] {
                    *slot = guard.samples.pop_front().unwrap_or(0.0);
                }
                guard.popped_samples = guard.popped_samples.saturating_add(take as u64);
                let generation = guard.generation;
                self.not_full.notify_all();
                return PopResult {
                    samples_read: take,
                    timed_out: false,
                    generation,
                };
            }
            if guard.closed || timeout.is_zero() {
                return PopResult {
                    samples_read: 0,
                    timed_out: true,
                    generation: guard.generation,
                };
            }
            let now = Instant::now();
            if now >= deadline {
                return PopResult {
                    samples_read: 0,
                    timed_out: true,
                    generation: guard.generation,
                };
            }
            let wait = self.not_empty.wait_for(&mut guard, deadline - now);
            if wait.timed_out() {
                return PopResult {
                    samples_read: 0,
                    timed_out: true,
                    generation: guard.generation,
                };
            }
        }
    }

    /// Drop all queued samples and bump the generation so an output worker can
    /// detect a seek/track switch and reset its AAudio buffer.
    pub fn flush(&self) -> u64 {
        let mut guard = self.inner.lock();
        guard.samples.clear();
        guard.generation = guard.generation.wrapping_add(1);
        guard.flush_count = guard.flush_count.saturating_add(1);
        let generation = guard.generation;
        self.not_empty.notify_all();
        self.not_full.notify_all();
        generation
    }

    /// Wake both sides and make future pushes/pops return immediately.
    pub fn close(&self) {
        let mut guard = self.inner.lock();
        guard.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.lock().closed
    }

    pub fn record_underrun(&self) -> u64 {
        self.underruns.fetch_add(1, Ordering::Relaxed) + 1
    }

    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn stats(&self) -> RingStats {
        let inner = self.inner.lock();
        let channels = usize::from(self.format.channels).max(1) as u64;
        RingStats {
            capacity_frames: (inner.capacity_samples as u64) / channels,
            available_frames: (inner.samples.len() as u64) / channels,
            pushed_frames: inner.pushed_samples / channels,
            popped_frames: inner.popped_samples / channels,
            flush_count: inner.flush_count,
            underruns: self.underruns.load(Ordering::Relaxed),
            overruns: self.overruns.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn stereo() -> PcmFormat {
        PcmFormat::new(48_000, 2).unwrap_or_else(|err| unreachable!("{err}"))
    }

    #[test]
    fn budget_is_clamped_and_uint_capped() {
        let tiny = PcmRing::new(stereo(), 8);
        assert!(tiny.capacity_bytes() >= MIN_RING_BUDGET_BYTES);
        assert_eq!(tiny.capacity_bytes(), MIN_RING_BUDGET_BYTES);

        let huge = PcmRing::new(stereo(), usize::MAX);
        assert_eq!(huge.capacity_bytes(), MAX_RING_BUDGET_BYTES);
        assert_eq!(huge.capacity_frames(), (MAX_RING_BUDGET_BYTES / 8) as u64);

        let default = PcmRing::new(stereo(), DEFAULT_RING_BUDGET_BYTES);
        assert_eq!(default.capacity_bytes(), DEFAULT_RING_BUDGET_BYTES);
        assert!(default.capacity_frames() < (1 << 21));
    }

    #[test]
    fn invalid_formats_are_rejected() {
        assert!(PcmFormat::new(0, 2).is_err());
        assert!(PcmFormat::new(48_000, 0).is_err());
        assert!(PcmFormat::new(48_000, 9).is_err());
        assert!(PcmFormat::new(48_000, 2).is_ok());
    }

    #[test]
    fn push_pop_round_trip_and_bounded_capacity() {
        let ring = PcmRing::new(stereo(), 64);
        let capacity_samples = ring.capacity_bytes() / 4;
        let input: Vec<f32> = (0..capacity_samples * 2).map(|i| i as f32).collect();
        let result = ring.push(&input, Duration::ZERO);
        assert_eq!(result.samples_written, capacity_samples);
        assert!(result.timed_out);
        assert_eq!(ring.available_samples(), capacity_samples);

        let mut out = vec![0.0f32; capacity_samples + 16];
        let popped = ring.pop(&mut out, Duration::ZERO);
        assert_eq!(popped.samples_read, capacity_samples);
        assert!(!popped.timed_out);
        for (slot, expected) in out[..capacity_samples].iter().zip(0..) {
            assert_eq!(*slot, expected as f32);
        }
        assert_eq!(ring.available_samples(), 0);
        assert_eq!(ring.stats().pushed_frames, (capacity_samples / 2) as u64);
        assert_eq!(ring.stats().popped_frames, (capacity_samples / 2) as u64);
    }

    #[test]
    fn pop_times_out_then_succeeds_after_push() {
        let ring = Arc::new(PcmRing::new(stereo(), 64));
        let mut out = [0.0f32; 4];
        let empty = ring.pop(&mut out, Duration::from_millis(5));
        assert_eq!(empty.samples_read, 0);
        assert!(empty.timed_out);

        let producer = Arc::clone(&ring);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let data = [0.25f32, -0.25, 0.5, -0.5];
            producer
                .push(&data, Duration::from_millis(100))
                .samples_written
        });
        let got = ring.pop(&mut out, Duration::from_millis(500));
        assert_eq!(got.samples_read, 4);
        assert!(!got.timed_out);
        assert_eq!(out, [0.25, -0.25, 0.5, -0.5]);
        assert_eq!(handle.join().unwrap_or(0), 4);
    }

    #[test]
    fn push_blocks_until_consumer_frees_space() {
        let ring = Arc::new(PcmRing::new(stereo(), 64));
        let capacity_samples = ring.capacity_bytes() / 4;
        let first: Vec<f32> = vec![0.0; capacity_samples];
        assert_eq!(
            ring.push(&first, Duration::ZERO).samples_written,
            capacity_samples
        );

        let producer = Arc::clone(&ring);
        let handle = std::thread::spawn(move || {
            let block = vec![1.0f32; 32];
            producer.push(&block, Duration::from_millis(500))
        });
        std::thread::sleep(Duration::from_millis(15));
        let mut received = 0usize;
        while received < 32 {
            let mut out = vec![0.0f32; 32 - received];
            let popped = ring.pop(&mut out, Duration::from_millis(500));
            received += popped.samples_read;
            if popped.samples_read == 0 {
                break;
            }
        }
        assert_eq!(received, 32);
        let pushed = handle.join().unwrap_or_default();
        assert_eq!(pushed.samples_written, 32);
        assert!(!pushed.timed_out);
    }

    #[test]
    fn flush_drops_pending_samples_and_bumps_generation() {
        let ring = PcmRing::new(stereo(), 64);
        let gen0 = ring.generation();
        let data = [0.1f32; 8];
        assert_eq!(ring.push(&data, Duration::ZERO).samples_written, 8);
        let gen1 = ring.flush();
        assert_eq!(gen1, gen0.wrapping_add(1));
        assert_eq!(ring.available_samples(), 0);
        assert_eq!(ring.generation(), gen1);
        let mut out = [0.0f32; 8];
        let popped = ring.pop(&mut out, Duration::ZERO);
        assert_eq!(popped.samples_read, 0);
        assert_eq!(popped.generation, gen1);
        let stats = ring.stats();
        assert_eq!(stats.flush_count, 1);
        assert_eq!(stats.available_frames, 0);
    }

    #[test]
    fn close_wakes_blocked_pop_and_rejects_pushes() {
        let ring = Arc::new(PcmRing::new(stereo(), 64));
        let consumer = Arc::clone(&ring);
        let handle = std::thread::spawn(move || {
            let mut out = [0.0f32; 4];
            consumer.pop(&mut out, Duration::from_secs(5))
        });
        std::thread::sleep(Duration::from_millis(15));
        ring.close();
        let popped = handle.join().unwrap_or_default();
        assert_eq!(popped.samples_read, 0);
        assert!(popped.timed_out);
        assert_eq!(
            ring.push(&[0.5f32; 4], Duration::from_millis(50))
                .samples_written,
            0
        );
    }

    #[test]
    fn concurrent_producer_consumer_preserves_order_and_bounds() {
        let ring = Arc::new(PcmRing::new(stereo(), 256));
        let total = 20_000usize;
        let producer = Arc::clone(&ring);
        let writer = std::thread::spawn(move || {
            let mut next = 0u32;
            while next < total as u32 {
                let chunk: Vec<f32> = (0..32).map(|offset| (next + offset) as f32).collect();
                let mut written = 0;
                while written < chunk.len() {
                    let result = producer.push(&chunk[written..], Duration::from_millis(200));
                    written += result.samples_written;
                    if result.timed_out && result.samples_written == 0 {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                next += 32;
            }
            producer.close();
        });
        let mut received = Vec::with_capacity(total);
        let mut buf = [0.0f32; 40];
        loop {
            let popped = ring.pop(&mut buf, Duration::from_millis(200));
            if popped.samples_read > 0 {
                received.extend_from_slice(&buf[..popped.samples_read]);
            } else if ring.is_closed() && ring.available_samples() == 0 {
                break;
            }
        }
        writer.join().unwrap_or(());
        assert_eq!(received.len(), total);
        for (idx, value) in received.iter().enumerate() {
            assert_eq!(*value, idx as f32);
        }
        assert!(ring.stats().available_frames <= ring.capacity_frames());
    }

    #[test]
    fn pcm_format_converts_frames_to_time() {
        let format = stereo();
        assert_eq!(format.bytes_per_frame(), 8);
        assert_eq!(format.frames_to_us(48_000), 1_000_000);
        assert_eq!(format.frames_to_us(0), 0);
        assert_eq!(format.frames_to_bytes(1_000), 8_000);
    }
}
