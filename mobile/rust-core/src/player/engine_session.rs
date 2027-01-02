//! Pump task, EOS drain handling, next-item preload and HLS heartbeat for
//! [`RustPlayerEngine`].

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::player::demux::{DemuxHint, StreamDemuxer};
use crate::player::hls::{HLS_HEARTBEAT_SECS, HLS_START_RUNWAY_MS};
use crate::player::ndk_media::{codec_id_to_mime, is_raw_pcm_codec};
use crate::player::queue::is_audio_only_hint;
use crate::player::reader::MediaSource;
use crate::player::{DemuxTrack, PlayerState, QueueItem, TrackKind};

use super::{Preloaded, RustPlayerEngine, http_auth_for, http_config_for};

const HLS_START_HIGH_WATER_BYTES: u64 = 12 * 1024 * 1024;
const EOS_DRAIN_TIMEOUT: Duration = Duration::from_secs(15);
const PRELOAD_SKIP_EXTENSIONS: [&str; 0] = [];

impl RustPlayerEngine {
    pub(super) async fn run_pump(
        self: Arc<Self>,
        epoch: u64,
        item: QueueItem,
        start_ms: i64,
        preloaded: Option<StreamDemuxer>,
    ) -> Result<(), String> {
        let hint = DemuxHint::from_item(&item);
        let auth = http_auth_for(&item);
        let config = http_config_for(&item, &auth);
        let mut demuxer = match preloaded {
            Some(mut demuxer) => {
                if start_ms > 0 {
                    demuxer
                        .seek(start_ms)
                        .await
                        .map_err(|err| format!("seek failed: {err}"))?;
                }
                demuxer
            }
            None => {
                let source = if hint.is_hls {
                    None
                } else {
                    Some(
                        MediaSource::open(
                            &item.url,
                            item.is_local_file,
                            auth.clone(),
                            config.clone(),
                        )
                        .await
                        .map_err(|err| format!("open source: {err}"))?,
                    )
                };
                let mut demuxer = StreamDemuxer::open(source, &item.url, &hint, &config)
                    .await
                    .map_err(|err| format!("open media: {err}"))?;
                if start_ms > 0 {
                    demuxer
                        .seek(start_ms)
                        .await
                        .map_err(|err| format!("seek failed: {err}"))?;
                }
                demuxer
            }
        };
        if !self.is_epoch_active(epoch) {
            return Ok(());
        }
        let pipeline = {
            let g = self.inner.lock();
            if g.epoch != epoch {
                return Ok(());
            }
            Arc::clone(&g.pipeline)
        };
        let info = demuxer.info().clone();
        let video_track = if info.audio_only {
            None
        } else {
            info.tracks
                .iter()
                .find(|track| {
                    track.kind == TrackKind::Video
                        && codec_id_to_mime(&track.codec_id).is_some()
                })
                .cloned()
        };
        let (requested_audio, legacy) = {
            let g = self.inner.lock();
            (g.selected_audio, g.legacy_open)
        };
        let audio_candidates: Vec<&DemuxTrack> = info
            .tracks
            .iter()
            .filter(|track| {
                track.kind == TrackKind::Audio
                    && (is_raw_pcm_codec(&track.codec_id)
                        || codec_id_to_mime(&track.codec_id).is_some())
            })
            .collect();
        let audio_track = requested_audio
            .and_then(|number| {
                audio_candidates
                    .iter()
                    .find(|track| track.track_number == number)
                    .copied()
            })
            .or_else(|| audio_candidates.first().copied())
            .cloned();
        let has_audio = audio_track.is_some();
        let has_video = video_track.is_some();
        if !has_audio && !has_video {
            return Err("stream has no supported audio or video tracks".to_owned());
        }
        if let Some(track) = video_track.as_ref() {
            pipeline.configure_video(track)?;
        }
        if let Some(track) = audio_track.as_ref() {
            pipeline.configure_audio(track)?;
        }
        let selected_audio_number = audio_track.as_ref().map(|track| track.track_number);
        if let Some(number) = selected_audio_number {
            demuxer.select_audio(Some(number));
        }
        let hls_ended = hint.is_hls && demuxer.playlist_ended().unwrap_or(true);
        let mut hls_started = !hint.is_hls || hls_ended;
        {
            let mut g = self.inner.lock();
            if g.epoch != epoch {
                return Ok(());
            }
            g.tracks = info.tracks.clone();
            if info.duration_ms > 0 {
                g.duration_ms = info.duration_ms;
            }
            g.audio_only = if legacy {
                false
            } else {
                info.audio_only || is_audio_only_hint(&item)
            };
            g.selected_audio = selected_audio_number;
            g.has_audio = has_audio;
            g.has_video = has_video;
            g.started = hls_started;
            g.is_hls = hint.is_hls;
            g.hls_start_ms = hint.hls_start_ms;
            g.state = if hls_started {
                if g.play_intent {
                    PlayerState::Playing
                } else {
                    PlayerState::Paused
                }
            } else if g.play_intent {
                PlayerState::Buffering
            } else {
                PlayerState::Paused
            };
            let playing = g.play_intent && hls_started;
            pipeline.set_playing(playing);
            pipeline.set_rate(g.rate);
            pipeline.set_volume(g.volume, g.muted);
        }
        if hint.is_hls
            && let (Some(session_id), Some(base_url)) =
                (item.session_id.clone(), item.base_url.clone())
        {
            self.spawn_heartbeat(
                epoch,
                base_url,
                session_id,
                item.auth_header_name.clone(),
                item.auth_header_value.clone(),
                item.csrf_token.clone(),
            );
        }
        self.spawn_preload(epoch);

        let mut last_buffered_ms = start_ms;
        let mut bytes_fed = 0u64;
        loop {
            let (play_intent, started_flag) = {
                let g = self.inner.lock();
                if g.epoch != epoch || self.destroyed.load(Ordering::Acquire) {
                    return Ok(());
                }
                (g.play_intent, g.started)
            };
            if started_flag && !play_intent {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
            if hint.is_hls && !hls_started {
                let relative = last_buffered_ms.saturating_sub(hint.hls_start_ms);
                let ended = demuxer.playlist_ended().unwrap_or(false);
                if ended
                    || relative >= HLS_START_RUNWAY_MS
                    || bytes_fed >= HLS_START_HIGH_WATER_BYTES
                {
                    hls_started = true;
                    let mut g = self.inner.lock();
                    if g.epoch == epoch {
                        g.started = true;
                        if g.play_intent {
                            g.state = PlayerState::Playing;
                            pipeline.set_playing(true);
                        } else {
                            g.state = PlayerState::Paused;
                        }
                    }
                }
            }
            let Some(packet) = demuxer
                .next_packet()
                .await
                .map_err(|err| format!("demux failed: {err}"))?
            else {
                break;
            };
            if !self.is_epoch_active(epoch) {
                return Ok(());
            }
            let end_ms = packet
                .pts_us
                .saturating_add(packet.duration_us.max(0))
                .max(0)
                / 1_000;
            if end_ms > last_buffered_ms {
                last_buffered_ms = end_ms;
            }
            bytes_fed = bytes_fed.saturating_add(packet.data.len() as u64);
            {
                let mut g = self.inner.lock();
                if g.epoch != epoch {
                    return Ok(());
                }
                if last_buffered_ms > g.buffered_ms {
                    g.buffered_ms = last_buffered_ms;
                }
                if g.duration_ms == 0 && end_ms > 0 {
                    g.duration_ms = end_ms;
                }
            }
            match packet.kind {
                TrackKind::Video => pipeline.feed_video(packet).await?,
                TrackKind::Audio => pipeline.feed_audio(packet).await?,
                TrackKind::Subtitle => {}
            }
        }
        if !hls_started && hint.is_hls {
            let mut g = self.inner.lock();
            if g.epoch == epoch {
                g.started = true;
                if g.play_intent {
                    g.state = PlayerState::Playing;
                    pipeline.set_playing(true);
                }
            }
        }
        if !self.is_epoch_active(epoch) {
            return Ok(());
        }
        pipeline.end_of_stream().await?;
        let (has_audio, has_video) = {
            let g = self.inner.lock();
            (g.has_audio, g.has_video)
        };
        let deadline = Instant::now() + EOS_DRAIN_TIMEOUT;
        loop {
            if !self.is_epoch_active(epoch) {
                return Ok(());
            }
            let stats = pipeline.stats();
            if let Some(err) = stats.error {
                return Err(err);
            }
            let video_ok = !has_video || stats.video_eos;
            let audio_ok = !has_audio || (stats.audio_eos && stats.audio_drained);
            if video_ok && audio_ok {
                break;
            }
            if Instant::now() >= deadline {
                return Err("pipeline did not drain at end of stream".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.handle_eos(epoch);
        Ok(())
    }

    fn handle_eos(self: &Arc<Self>, epoch: u64) {
        let mut g = self.inner.lock();
        if g.epoch != epoch || self.destroyed.load(Ordering::Acquire) {
            return;
        }
        g.worker = None;
        let was_playing = g.play_intent;
        let step = g.queue.step_next(false);
        self.after_step_locked(&mut g, step, was_playing);
    }

    pub(super) fn handle_pump_error(self: &Arc<Self>, epoch: u64, error: String) {
        let mut g = self.inner.lock();
        if g.epoch != epoch || self.destroyed.load(Ordering::Acquire) {
            return;
        }
        if let Some(handle) = g.preload_worker.take() {
            handle.abort();
        }
        g.preload = None;
        g.worker = None;
        g.state = PlayerState::Error;
        g.error = Some(error);
        g.play_intent = false;
        g.started = false;
        g.pipeline.set_playing(false);
    }

    // ------------------------------------------------------------------
    // Preload + HLS heartbeat tasks
    // ------------------------------------------------------------------

    pub(super) fn spawn_preload(self: &Arc<Self>, epoch: u64) {
        let (next, rt) = {
            let mut g = self.inner.lock();
            if g.epoch != epoch || self.destroyed.load(Ordering::Acquire) {
                return;
            }
            let Some(index) = g.queue.preload_next_index() else {
                return;
            };
            let Some(item) = g.queue.items.get(index).cloned() else {
                return;
            };
            if item.is_hls || PRELOAD_SKIP_EXTENSIONS.iter().any(|ext| item.url.ends_with(ext)) {
                return;
            }
            let Some(rt) = g.rt.clone() else {
                return;
            };
            if let Some(handle) = g.preload_worker.take() {
                handle.abort();
            }
            (Some((index, item)), rt)
        };
        let Some((index, item)) = next else {
            return;
        };
        let engine = Arc::clone(self);
        let handle = rt.spawn(async move {
            let hint = DemuxHint::from_item(&item);
            let auth = http_auth_for(&item);
            let config = http_config_for(&item, &auth);
            let source = match MediaSource::open(
                &item.url,
                item.is_local_file,
                auth,
                config.clone(),
            )
            .await
            {
                Ok(source) => source,
                Err(_) => return,
            };
            let demuxer = match StreamDemuxer::open(Some(source), &item.url, &hint, &config).await {
                Ok(demuxer) => demuxer,
                Err(_) => return,
            };
            let mut g = engine.inner.lock();
            if g.epoch == epoch
                && !engine.destroyed.load(Ordering::Acquire)
                && g.queue.preload_next_index() == Some(index)
                && g.preload.is_none()
            {
                g.preload = Some(Preloaded {
                    epoch,
                    index,
                    demuxer,
                });
            }
        });
        self.inner.lock().preload_worker = Some(handle);
    }

    fn spawn_heartbeat(
        self: &Arc<Self>,
        epoch: u64,
        base_url: String,
        session_id: String,
        auth_name: Option<String>,
        auth_value: Option<String>,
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
        let engine = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(HLS_HEARTBEAT_SECS));
            loop {
                ticker.tick().await;
                if !engine.is_epoch_active(epoch) {
                    break;
                }
                let mut request = client.post(&url);
                if let (Some(name), Some(value)) = (auth_name.as_deref(), auth_value.as_deref()) {
                    match (
                        reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                        reqwest::header::HeaderValue::from_str(value),
                    ) {
                        (Ok(header_name), Ok(header_value)) => {
                            request = request.header(header_name, header_value);
                        }
                        _ => continue,
                    }
                }
                if let Some(token) = csrf.as_deref()
                    && let Ok(header_value) = reqwest::header::HeaderValue::from_str(token)
                {
                    request = request.header("X-CSRF-Token", header_value);
                }
                let _ = request.send().await;
            }
        });
        let mut g = self.inner.lock();
        if g.epoch == epoch {
            if let Some(old) = g.heartbeat.take() {
                old.abort();
            }
            g.heartbeat = Some(handle);
        } else {
            handle.abort();
        }
    }
}
