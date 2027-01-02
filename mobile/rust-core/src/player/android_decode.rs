//! Decode worker for the Android pipeline: owns `AMediaCodec` decoders, pulls
//! packets from the byte-budgeted queues, converts decoded PCM to f32 samples
//! and pushes them into the `PcmRing`, and schedules video frames against the
//! audio master clock (or a monotonic fallback clock for video-only streams).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::player::DemuxTrack;
use crate::player::demux_wav::{WavSample, decode_pcm_to_f32, wav_sample_for_codec};
use crate::player::ndk_ffi::{
    AMEDIAFORMAT_KEY_CHANNEL_COUNT, AMEDIAFORMAT_KEY_PCM_ENCODING, AMEDIAFORMAT_KEY_SAMPLE_RATE,
    AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM, MediaCodec, OutputEvent, SendWindow,
};
use crate::player::ring::{PcmFormat, PcmRing};
use crate::player::sync::{AvSyncClock, FrameAction};

use super::codec::{create_audio_codec, create_video_codec, pcm_output_to_f32};
use super::{
    ACK_TIMEOUT, AUDIO_RING_BUDGET_BYTES, CODEC_TIMEOUT_US, DecodeCommand, DecodeJob, OutputCommand,
    Shared, monotonic_ns,
};

/// Owns the codecs and feeds the PCM ring.
pub(super) struct DecodeWorker {
    shared: Shared,
    audio_rx: Receiver<DecodeJob>,
    video_rx: Receiver<DecodeJob>,
    output_tx: Sender<OutputCommand>,
    applied_flush: u64,
    clock: AvSyncClock,
    video_anchor: Option<(Instant, i64)>,
    was_playing: bool,
    video_codec: Option<MediaCodec>,
    video_track: Option<DemuxTrack>,
    video_window: Option<Arc<SendWindow>>,
    video_cfg_with_surface: bool,
    video_eos_deadline: Option<Instant>,
    last_render_deadline: Option<Instant>,
    audio_codec: Option<MediaCodec>,
    audio_ring: Option<Arc<PcmRing>>,
    audio_pcm: Option<WavSample>,
    audio_out_channels: usize,
    audio_pcm_encoding: i32,
}

impl DecodeWorker {
    pub(super) fn new(
        shared: Shared,
        audio_rx: Receiver<DecodeJob>,
        video_rx: Receiver<DecodeJob>,
        output_tx: Sender<OutputCommand>,
    ) -> Self {
        Self {
            shared,
            audio_rx,
            video_rx,
            output_tx,
            applied_flush: 0,
            clock: AvSyncClock::default(),
            video_anchor: None,
            was_playing: false,
            video_codec: None,
            video_track: None,
            video_window: None,
            video_cfg_with_surface: false,
            video_eos_deadline: None,
            last_render_deadline: None,
            audio_codec: None,
            audio_ring: None,
            audio_pcm: None,
            audio_out_channels: 2,
            audio_pcm_encoding: 2,
        }
    }

    pub(super) fn run(mut self, control_rx: Receiver<DecodeCommand>) {
        loop {
            while let Ok(command) = control_rx.try_recv() {
                if !self.handle_command(command) {
                    return;
                }
            }
            self.sync_playing();
            let mut worked = false;
            let playing = self.shared.playing.load(Ordering::Acquire);
            if playing && let Ok(job) = self.audio_rx.try_recv() {
                self.handle_audio_job(job);
                worked = true;
            }
            if playing && let Ok(job) = self.video_rx.try_recv() {
                self.handle_video_job(job);
                worked = true;
            }
            if let Some(deadline) = self.video_eos_deadline
                && Instant::now() >= deadline
            {
                self.shared.stats.video_eos.store(true, Ordering::Release);
                self.video_eos_deadline = None;
            }
            if playing && self.audio_ring.is_none() && self.video_track.is_some() {
                let master = self.video_master_us(Instant::now());
                self.shared.stats.position_us.store(master, Ordering::Release);
            }
            if !worked {
                match control_rx.recv_timeout(Duration::from_millis(2)) {
                    Ok(command) => {
                        if !self.handle_command(command) {
                            return;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    }

    fn handle_command(&mut self, command: DecodeCommand) -> bool {
        match command {
            DecodeCommand::ConfigureVideo { track, ack } => {
                let result = self.configure_video(&track);
                let _ = ack.send(result);
                true
            }
            DecodeCommand::ConfigureAudio { track, ack } => {
                let result = self.configure_audio(&track);
                let _ = ack.send(result);
                true
            }
            DecodeCommand::Flush { position_ms, ack } => {
                let result = self.handle_flush(position_ms);
                let _ = ack.send(result);
                true
            }
            DecodeCommand::SurfaceChanged => {
                self.surface_changed();
                true
            }
            DecodeCommand::Close { ack } => {
                self.shutdown();
                let _ = ack.send(());
                false
            }
        }
    }

    fn shutdown(&mut self) {
        self.audio_codec = None;
        self.video_codec = None;
        self.video_window = None;
        self.audio_pcm = None;
        if let Some(ring) = self.audio_ring.take() {
            ring.close();
        }
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.output_tx.send(OutputCommand::Close { ack: ack_tx }).is_ok() {
            let _ = ack_rx.recv_timeout(Duration::from_secs(1));
        }
    }

    fn record_error(&mut self, message: String) {
        self.shared.stats.set_error(message);
    }

    fn flush_pending(&mut self) -> bool {
        self.shared.flush_requested.load(Ordering::Acquire) != self.applied_flush
    }

    fn sync_playing(&mut self) {
        let rate = f32::from_bits(self.shared.rate_bits.load(Ordering::Acquire));
        self.clock.set_rate(rate);
        let playing = self.shared.playing.load(Ordering::Acquire);
        if playing != self.was_playing {
            if playing {
                let base = self.shared.stats.position_us.load(Ordering::Acquire).max(0);
                self.video_anchor = Some((Instant::now(), base));
            } else if self.video_anchor.take().is_some() {
                let master = self.video_master_us(Instant::now());
                self.clock.update_audio_pts(master);
                if self.audio_ring.is_none() {
                    self.shared.stats.position_us.store(master, Ordering::Release);
                }
            }
            self.was_playing = playing;
        }
    }

    fn video_master_us(&self, now: Instant) -> i64 {
        match self.video_anchor {
            Some((start, base)) => {
                let elapsed = now.saturating_duration_since(start).as_micros() as i64;
                base.saturating_add(
                    (elapsed as f64 * f64::from(self.clock.rate())).round() as i64,
                )
            }
            None => self.clock.audio_pts_us(),
        }
    }

    fn drain_queues(&mut self) {
        while self.audio_rx.try_recv().is_ok() {}
        while self.video_rx.try_recv().is_ok() {}
    }

    fn configure_video(&mut self, track: &DemuxTrack) -> Result<(), String> {
        self.video_codec = None;
        self.video_window = None;
        self.video_cfg_with_surface = false;
        self.video_track = Some(track.clone());
        self.video_eos_deadline = None;
        self.last_render_deadline = None;
        self.shared.stats.video_eos.store(false, Ordering::Release);
        let window = self.shared.window.lock().clone();
        let codec = create_video_codec(track, window.as_ref())?;
        self.video_cfg_with_surface = window.is_some();
        self.video_window = window;
        self.video_codec = Some(codec);
        Ok(())
    }

    fn configure_audio(&mut self, track: &DemuxTrack) -> Result<(), String> {
        self.audio_codec = None;
        self.audio_pcm = None;
        let _old_ring = self.audio_ring.take();
        self.shared.stats.audio_eos.store(false, Ordering::Release);
        self.shared.stats.audio_drained.store(false, Ordering::Release);
        self.shared
            .stats
            .audio_underrun_active
            .store(false, Ordering::Release);
        let channels = track.channels.unwrap_or(2).clamp(1, 8) as u16;
        let rate = track.sample_rate.unwrap_or(48_000).clamp(8_000, 192_000);
        let format = PcmFormat::new(rate, channels)?;
        let ring = Arc::new(PcmRing::new(format, AUDIO_RING_BUDGET_BYTES));
        let mut codec = None;
        if let Some(sample) = wav_sample_for_codec(&track.codec_id) {
            self.audio_pcm = Some(sample);
        } else {
            codec = Some(create_audio_codec(track)?);
        }
        let (ack_tx, ack_rx) = mpsc::channel();
        self.output_tx
            .send(OutputCommand::Open {
                ring: Arc::clone(&ring),
                format,
                ack: ack_tx,
            })
            .map_err(|_| "audio output worker closed".to_owned())?;
        match ack_rx.recv_timeout(ACK_TIMEOUT) {
            Ok(Ok(())) => {}
            Ok(Err(err)) => return Err(err),
            Err(_) => return Err("audio output worker did not respond".to_owned()),
        }
        self.audio_codec = codec;
        self.audio_ring = Some(ring);
        self.audio_out_channels = usize::from(format.channels);
        self.audio_pcm_encoding = 2;
        Ok(())
    }

    fn surface_changed(&mut self) {
        let Some(track) = self.video_track.clone() else {
            return;
        };
        let new_window = self.shared.window.lock().clone();
        match new_window {
            Some(window) => {
                if self.video_codec.is_none() || !self.video_cfg_with_surface {
                    self.video_codec = None;
                    self.video_window = None;
                    self.video_cfg_with_surface = false;
                    match create_video_codec(&track, Some(&window)) {
                        Ok(codec) => {
                            self.video_codec = Some(codec);
                            self.video_window = Some(window);
                            self.video_cfg_with_surface = true;
                            self.video_eos_deadline = None;
                            self.last_render_deadline = None;
                            self.shared.stats.video_eos.store(false, Ordering::Release);
                        }
                        Err(err) => self.record_error(err),
                    }
                } else if let Some(codec) = self.video_codec.as_mut() {
                    match codec.set_output_surface(window.as_ptr()) {
                        Ok(()) => self.video_window = Some(window),
                        Err(err) => self.record_error(err),
                    }
                }
            }
            None => {
                if self.video_cfg_with_surface {
                    self.video_codec = None;
                    self.video_window = None;
                    self.video_cfg_with_surface = false;
                    self.video_eos_deadline = None;
                }
            }
        }
    }

    fn handle_flush(&mut self, position_ms: i64) -> Result<(), String> {
        self.applied_flush = self.shared.flush_requested.load(Ordering::Acquire);
        self.drain_queues();
        let mut errors: Vec<String> = Vec::new();
        if let Some(codec) = self.video_codec.as_mut()
            && let Err(err) = codec.flush()
        {
            errors.push(err);
        }
        if let Some(codec) = self.audio_codec.as_mut()
            && let Err(err) = codec.flush()
        {
            errors.push(err);
        }
        if let Some(ring) = &self.audio_ring {
            ring.flush();
        }
        self.video_eos_deadline = None;
        self.last_render_deadline = None;
        self.shared.stats.reset_eos();
        self.shared
            .stats
            .audio_underrun_active
            .store(false, Ordering::Release);
        let base_us = position_ms.max(0).saturating_mul(1_000);
        self.clock.reset(base_us);
        let playing = self.shared.playing.load(Ordering::Acquire);
        self.video_anchor = if playing {
            Some((Instant::now(), base_us))
        } else {
            None
        };
        self.was_playing = playing;
        let (ack_tx, ack_rx) = mpsc::channel();
        self.output_tx
            .send(OutputCommand::Flush {
                base_us,
                ack: ack_tx,
            })
            .map_err(|_| "audio output worker closed".to_owned())?;
        let output_result = match ack_rx.recv_timeout(ACK_TIMEOUT) {
            Ok(result) => result,
            Err(_) => Err("audio output worker did not respond to flush".to_owned()),
        };
        if errors.is_empty() {
            output_result
        } else {
            Err(errors.join("; "))
        }
    }

    // ------------------------------------------------------------------
    // Audio path
    // ------------------------------------------------------------------

    fn push_samples(&mut self, samples: &[f32]) {
        let Some(ring) = self.audio_ring.clone() else {
            return;
        };
        let mut offset = 0usize;
        while offset < samples.len() {
            if self.flush_pending() {
                return;
            }
            let result = ring.push(&samples[offset..], Duration::from_millis(15));
            offset += result.samples_written;
            if result.samples_written == 0 && ring.is_closed() {
                return;
            }
        }
    }

    fn handle_audio_job(&mut self, job: DecodeJob) {
        let Some(packet) = job.packet else {
            self.handle_audio_eos();
            return;
        };
        if let Some(sample) = self.audio_pcm {
            let Some(ring) = self.audio_ring.clone() else {
                return;
            };
            let channels = usize::from(ring.format().channels).max(1);
            let samples = decode_pcm_to_f32(&packet.data, sample, channels);
            self.push_samples(&samples);
            return;
        }
        if self.audio_codec.is_none() || self.audio_ring.is_none() {
            return;
        }
        let Some(mut codec) = self.audio_codec.take() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(80);
        loop {
            if self.flush_pending() {
                self.audio_codec = Some(codec);
                return;
            }
            if let Some(index) = codec.dequeue_input(CODEC_TIMEOUT_US) {
                if let Err(err) = codec.queue_input(index, &packet.data, packet.pts_us, 0) {
                    self.record_error(err);
                    self.audio_codec = Some(codec);
                    return;
                }
                break;
            }
            // Drain output buffers while waiting for an input slot to avoid
            // stalling hardware codecs with tight input/output pools.
            if self.drain_one_audio_output(&mut codec) == Some(false) {
                self.audio_codec = Some(codec);
                return;
            }
            if Instant::now() >= deadline {
                self.record_error("audio decoder input starvation".to_owned());
                self.audio_codec = Some(codec);
                return;
            }
        }
        self.audio_codec = Some(codec);
        self.drain_audio_outputs();
    }

    fn drain_one_audio_output(&mut self, codec: &mut MediaCodec) -> Option<bool> {
        match codec.dequeue_output(0) {
            Ok(OutputEvent::TryAgain) => None,
            Ok(OutputEvent::Buffer(out)) => Some(
                self.handle_audio_buffer(codec, out)
                    .map_err(|err| self.record_error(err))
                    .is_ok(),
            ),
            Ok(OutputEvent::FormatChanged) => Some(
                self.audio_format_changed(codec)
                    .map_err(|err| self.record_error(err))
                    .is_ok(),
            ),
            Err(err) => {
                self.record_error(err);
                Some(false)
            }
        }
    }

    fn drain_audio_outputs(&mut self) {
        let Some(mut codec) = self.audio_codec.take() else {
            return;
        };
        while !self.flush_pending() {
            match self.drain_one_audio_output(&mut codec) {
                Some(true) => continue,
                Some(false) | None => break,
            }
        }
        self.audio_codec = Some(codec);
    }

    fn handle_audio_buffer(
        &mut self,
        codec: &mut MediaCodec,
        out: crate::player::ndk_ffi::OutputBuffer,
    ) -> Result<(), String> {
        let size = usize::try_from(out.info.size.max(0)).unwrap_or(0);
        let offset = usize::try_from(out.info.offset.max(0)).unwrap_or(0);
        let eos = out.info.flags & AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0;
        let encoding = self.audio_pcm_encoding;
        let channels = self.audio_out_channels.max(1);
        let decode_result = if size > 0 {
            codec
                .with_output_slice(out.index, offset, size, |bytes| {
                    pcm_output_to_f32(bytes, encoding)
                })
                .and_then(|inner| inner)
        } else {
            Ok(Vec::new())
        };
        let _ = codec.release_output(out.index, false);
        let mut decoded = decode_result?;
        let usable = decoded.len() / channels * channels;
        decoded.truncate(usable);
        if !decoded.is_empty() {
            self.push_samples(&decoded);
        }
        if eos {
            self.shared.stats.audio_eos.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn audio_format_changed(&mut self, codec: &mut MediaCodec) -> Result<(), String> {
        let format = codec.output_format()?;
        let current = self.audio_ring.as_ref().map(|ring| ring.format());
        let rate = format
            .get_int32(AMEDIAFORMAT_KEY_SAMPLE_RATE)
            .filter(|value| *value > 0)
            .map_or_else(
                || current.map_or(48_000, |fmt| fmt.sample_rate),
                |value| value as u32,
            );
        let channels = format
            .get_int32(AMEDIAFORMAT_KEY_CHANNEL_COUNT)
            .filter(|value| *value > 0)
            .map_or_else(
                || {
                    current.map_or(self.audio_out_channels.max(1) as u16, |fmt| {
                        fmt.channels
                    })
                },
                |value| value.clamp(1, 8) as u16,
            );
        self.audio_pcm_encoding = format.get_int32(AMEDIAFORMAT_KEY_PCM_ENCODING).unwrap_or(2);
        self.audio_out_channels = usize::from(channels);
        let target = PcmFormat::new(rate, channels)?;
        if current == Some(target) {
            return Ok(());
        }
        let ring = Arc::new(PcmRing::new(target, AUDIO_RING_BUDGET_BYTES));
        let (ack_tx, ack_rx) = mpsc::channel();
        self.output_tx
            .send(OutputCommand::Open {
                ring: Arc::clone(&ring),
                format: target,
                ack: ack_tx,
            })
            .map_err(|_| "audio output worker closed".to_owned())?;
        match ack_rx.recv_timeout(ACK_TIMEOUT) {
            Ok(Ok(())) => {
                self.audio_ring = Some(ring);
                Ok(())
            }
            Ok(Err(err)) => Err(err),
            Err(_) => Err("audio output worker did not respond".to_owned()),
        }
    }

    fn handle_audio_eos(&mut self) {
        if self.audio_ring.is_none() || self.audio_pcm.is_some() {
            self.shared.stats.audio_eos.store(true, Ordering::Release);
            if self.audio_ring.is_none() {
                self.shared.stats.audio_drained.store(true, Ordering::Release);
            }
            return;
        }
        let Some(mut codec) = self.audio_codec.take() else {
            self.shared.stats.audio_eos.store(true, Ordering::Release);
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(1_000);
        let mut eos_queued = false;
        loop {
            if self.flush_pending() {
                self.audio_codec = Some(codec);
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            if !eos_queued {
                if let Some(index) = codec.dequeue_input(CODEC_TIMEOUT_US) {
                    match codec.queue_input(index, &[], 0, AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM) {
                        Ok(()) => eos_queued = true,
                        Err(err) => {
                            self.record_error(err);
                            self.audio_codec = Some(codec);
                            return;
                        }
                    }
                }
                continue;
            }
            match codec.dequeue_output(CODEC_TIMEOUT_US) {
                Ok(OutputEvent::Buffer(out)) => {
                    let eos = out.info.flags & AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0;
                    if let Err(err) = self.handle_audio_buffer(&mut codec, out) {
                        self.record_error(err);
                        self.audio_codec = Some(codec);
                        return;
                    }
                    if eos {
                        self.audio_codec = Some(codec);
                        return;
                    }
                }
                Ok(OutputEvent::FormatChanged) => {
                    if let Err(err) = self.audio_format_changed(&mut codec) {
                        self.record_error(err);
                        self.audio_codec = Some(codec);
                        return;
                    }
                }
                Ok(OutputEvent::TryAgain) => {}
                Err(err) => {
                    self.record_error(err);
                    self.audio_codec = Some(codec);
                    return;
                }
            }
        }
        self.audio_codec = Some(codec);
        self.record_error("audio decoder did not signal EOS".to_owned());
        self.shared.stats.audio_eos.store(true, Ordering::Release);
    }

    // ------------------------------------------------------------------
    // Video path
    // ------------------------------------------------------------------

    fn handle_video_job(&mut self, job: DecodeJob) {
        let Some(packet) = job.packet else {
            self.handle_video_eos();
            return;
        };
        if self.video_codec.is_none() {
            return;
        }
        let Some(mut codec) = self.video_codec.take() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(80);
        loop {
            if self.flush_pending() {
                self.video_codec = Some(codec);
                return;
            }
            if let Some(index) = codec.dequeue_input(CODEC_TIMEOUT_US) {
                if let Err(err) = codec.queue_input(index, &packet.data, packet.pts_us, 0) {
                    self.record_error(err);
                    self.video_codec = Some(codec);
                    return;
                }
                break;
            }
            if Instant::now() >= deadline {
                self.record_error("video decoder input starvation".to_owned());
                self.video_codec = Some(codec);
                return;
            }
        }
        self.video_codec = Some(codec);
        self.drain_video_outputs();
    }

    fn drain_video_outputs(&mut self) {
        let Some(mut codec) = self.video_codec.take() else {
            return;
        };
        loop {
            if self.flush_pending() {
                break;
            }
            match codec.dequeue_output(0) {
                Ok(OutputEvent::Buffer(out)) => {
                    if let Err(err) = self.process_video_buffer(&mut codec, &out) {
                        self.record_error(err);
                        break;
                    }
                }
                Ok(OutputEvent::FormatChanged) => {}
                Ok(OutputEvent::TryAgain) => break,
                Err(err) => {
                    self.record_error(err);
                    break;
                }
            }
        }
        self.video_codec = Some(codec);
    }

    fn handle_video_eos(&mut self) {
        if self.video_codec.is_none() {
            self.shared.stats.video_eos.store(true, Ordering::Release);
            return;
        }
        let Some(mut codec) = self.video_codec.take() else {
            self.shared.stats.video_eos.store(true, Ordering::Release);
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut eos_queued = false;
        loop {
            if self.flush_pending() {
                self.video_codec = Some(codec);
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            if !eos_queued {
                if let Some(index) = codec.dequeue_input(CODEC_TIMEOUT_US) {
                    match codec.queue_input(index, &[], 0, AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM) {
                        Ok(()) => eos_queued = true,
                        Err(err) => {
                            self.record_error(err);
                            self.video_codec = Some(codec);
                            return;
                        }
                    }
                }
                continue;
            }
            match codec.dequeue_output(CODEC_TIMEOUT_US) {
                Ok(OutputEvent::Buffer(out)) => {
                    let eos = out.info.flags & AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0;
                    if let Err(err) = self.process_video_buffer(&mut codec, &out) {
                        self.record_error(err);
                        self.video_codec = Some(codec);
                        return;
                    }
                    if eos {
                        self.video_codec = Some(codec);
                        return;
                    }
                }
                Ok(OutputEvent::FormatChanged) => {}
                Ok(OutputEvent::TryAgain) => {}
                Err(err) => {
                    self.record_error(err);
                    self.video_codec = Some(codec);
                    return;
                }
            }
        }
        self.video_codec = Some(codec);
        self.record_error("video decoder did not signal EOS".to_owned());
        self.shared.stats.video_eos.store(true, Ordering::Release);
    }

    fn mark_video_eos(&mut self) {
        let now = Instant::now();
        if let Some(deadline) = self.last_render_deadline.filter(|deadline| *deadline > now) {
            self.video_eos_deadline = Some(
                self.video_eos_deadline
                    .map_or(deadline, |existing| existing.max(deadline)),
            );
        } else {
            self.shared.stats.video_eos.store(true, Ordering::Release);
        }
    }

    fn process_video_buffer(
        &mut self,
        codec: &mut MediaCodec,
        out: &crate::player::ndk_ffi::OutputBuffer,
    ) -> Result<(), String> {
        let eos = out.info.flags & AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0;
        if eos {
            codec.release_output(out.index, false)?;
            self.mark_video_eos();
            return Ok(());
        }
        if self.video_window.is_none() || !self.video_cfg_with_surface {
            // No surface to render into: release without rendering so the
            // decoder keeps draining; audio remains the playback clock.
            codec.release_output(out.index, false)?;
            return Ok(());
        }
        let now = Instant::now();
        let now_ns = monotonic_ns();
        let audio_master = self.audio_ring.is_some();
        let master = if audio_master {
            self.shared.stats.position_us.load(Ordering::Acquire)
        } else {
            let master = self.video_master_us(now);
            self.shared
                .stats
                .position_us
                .store(master, Ordering::Release);
            master
        };
        self.clock.update_audio_pts(master);
        let schedule = self
            .clock
            .schedule_video_frame(out.info.presentation_time_us, now_ns);
        match schedule.action {
            FrameAction::RenderNow => {
                codec.release_output(out.index, true)?;
            }
            FrameAction::WaitUs(_) => {
                let target_ns = schedule.timestamp_ns.unwrap_or(now_ns);
                codec.release_output_at_time(out.index, target_ns)?;
                let delay_ns = target_ns.saturating_sub(now_ns).max(0);
                let target = now + Duration::from_nanos(u64::try_from(delay_ns).unwrap_or(0));
                self.last_render_deadline = Some(
                    self.last_render_deadline
                        .map_or(target, |previous| previous.max(target)),
                );
            }
            FrameAction::Drop => {
                codec.release_output(out.index, false)?;
            }
        }
        self.shared
            .stats
            .dropped_frames
            .store(self.clock.dropped_frames(), Ordering::Relaxed);
        Ok(())
    }
}
