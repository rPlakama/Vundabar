//! Queue commands, navigation, EOS stepping and session launch helpers for
//! [`RustPlayerEngine`].

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::player::demux::StreamDemuxer;
use crate::player::queue::{QueueCommand, StepOutcome, is_audio_only_hint, parse_queue_command};
use crate::player::subtitles::SubtitleTrackCues;
use crate::player::{PlayerState, QueueItem, RepeatMode};

use super::{EngineInner, RustPlayerEngine, fallback_for_item};

impl RustPlayerEngine {
    pub fn queue_command(self: &Arc<Self>, json: &str) -> bool {
        if self.destroyed.load(Ordering::Acquire) {
            return false;
        }
        let Ok(command) = parse_queue_command(json) else {
            return false;
        };
        match command {
            QueueCommand::Next { .. } => {
                self.next();
                true
            }
            QueueCommand::Previous { position_ms } => {
                self.previous(position_ms);
                true
            }
            QueueCommand::PlayIndex { index } => self.play_index(index),
            QueueCommand::SetQueue {
                items,
                start_index,
                shuffle,
                repeat,
                autoplay,
            } => self.set_queue(items, start_index, shuffle, repeat, autoplay),
            other => {
                let mut g = self.inner.lock();
                match other {
                    QueueCommand::Enqueue { item } => {
                        if g.queue.enqueue(vec![item]).is_err() {
                            return false;
                        }
                        let became_empty = g.queue.index == 0 && g.queue.items.len() == 1;
                        if became_empty && g.state == PlayerState::Idle {
                            let Some(current) = g.queue.current().cloned() else {
                                return true;
                            };
                            self.load_paused_locked(&mut g, current, 0, false);
                            return true;
                        }
                        self.mark_preload_dirty_locked(&mut g);
                        self.respawn_preload(&mut g);
                        true
                    }
                    QueueCommand::PlayNext { item } => {
                        let Some(item) = item else {
                            drop(g);
                            self.next();
                            return true;
                        };
                        let was_empty = g.queue.items.is_empty();
                        if g.queue.play_next(item).is_err() {
                            return false;
                        }
                        if was_empty && g.state == PlayerState::Idle {
                            let Some(current) = g.queue.current().cloned() else {
                                return true;
                            };
                            self.load_paused_locked(&mut g, current, 0, false);
                            return true;
                        }
                        self.mark_preload_dirty_locked(&mut g);
                        self.respawn_preload(&mut g);
                        true
                    }
                    QueueCommand::RemoveAt { index } => {
                        let old_index = g.queue.index;
                        if !g.queue.remove_at(index) {
                            return false;
                        }
                        if g.queue.items.is_empty() {
                            self.stop_and_idle_locked(&mut g);
                            return true;
                        }
                        if old_index >= 0 && index == i64::from(old_index) {
                            let current = g.queue.current().cloned().unwrap_or_default();
                            let was_playing = g.play_intent
                                && matches!(
                                    g.state,
                                    PlayerState::Playing
                                        | PlayerState::Buffering
                                        | PlayerState::Loading
                                );
                            let start = current.start_position_ms.max(0);
                            if was_playing {
                                let epoch = self.bump_epoch(&mut g);
                                self.launch_locked(&mut g, epoch, current, start, true, None, true);
                            } else {
                                self.load_paused_locked(&mut g, current, start, true);
                            }
                            return true;
                        }
                        self.mark_preload_dirty_locked(&mut g);
                        self.respawn_preload(&mut g);
                        true
                    }
                    QueueCommand::Move { from, to } => {
                        if !g.queue.move_item(from, to) {
                            return false;
                        }
                        self.mark_preload_dirty_locked(&mut g);
                        self.respawn_preload(&mut g);
                        true
                    }
                    QueueCommand::SetShuffle { enabled } => {
                        {
                            let EngineInner { queue, rng, .. } = &mut *g;
                            queue.set_shuffle(enabled, rng);
                        }
                        self.mark_preload_dirty_locked(&mut g);
                        self.respawn_preload(&mut g);
                        true
                    }
                    QueueCommand::CycleRepeat => {
                        g.queue.cycle_repeat();
                        self.mark_preload_dirty_locked(&mut g);
                        self.respawn_preload(&mut g);
                        true
                    }
                    QueueCommand::Clear => {
                        g.queue.clear();
                        self.stop_and_idle_locked(&mut g);
                        g.selected_audio = None;
                        g.selected_subtitle = None;
                        g.subtitle_cues = SubtitleTrackCues::default();
                        g.legacy_open = false;
                        true
                    }
                    QueueCommand::Next { .. }
                    | QueueCommand::Previous { .. }
                    | QueueCommand::PlayIndex { .. }
                    | QueueCommand::SetQueue { .. } => true,
                }
            }
        }
    }

    fn set_queue(
        self: &Arc<Self>,
        items: Vec<QueueItem>,
        start_index: i64,
        shuffle: bool,
        repeat: Option<String>,
        autoplay: bool,
    ) -> bool {
        let mut g = self.inner.lock();
        let repeat_mode = repeat
            .as_deref()
            .map(RepeatMode::parse)
            .unwrap_or(g.queue.repeat);
        {
            let EngineInner { queue, rng, .. } = &mut *g;
            if queue
                .set_queue(items, start_index, shuffle, repeat_mode, rng)
                .is_err()
            {
                return false;
            }
        }
        g.legacy_open = false;
        g.selected_audio = None;
        g.selected_subtitle = None;
        g.subtitle_cues = SubtitleTrackCues::default();
        let Some(current) = g.queue.current().cloned() else {
            self.stop_and_idle_locked(&mut g);
            return true;
        };
        let start = current.start_position_ms.max(0);
        if autoplay {
            let epoch = self.bump_epoch(&mut g);
            self.launch_locked(&mut g, epoch, current, start, true, None, true);
        } else {
            self.load_paused_locked(&mut g, current, start, true);
        }
        true
    }

    fn play_index(self: &Arc<Self>, index: i64) -> bool {
        let mut g = self.inner.lock();
        if !g.queue.play_index(index) {
            return false;
        }
        let Some(current) = g.queue.current().cloned() else {
            return false;
        };
        g.legacy_open = false;
        g.selected_audio = None;
        g.selected_subtitle = None;
        g.subtitle_cues = SubtitleTrackCues::default();
        let start = current.start_position_ms.max(0);
        let epoch = self.bump_epoch(&mut g);
        self.launch_locked(&mut g, epoch, current, start, true, None, true);
        true
    }


    fn next(self: &Arc<Self>) {
        if self.destroyed.load(Ordering::Acquire) {
            return;
        }
        let mut g = self.inner.lock();
        if g.queue.items.is_empty() || g.queue.index < 0 {
            return;
        }
        let was_playing = g.play_intent
            && matches!(
                g.state,
                PlayerState::Playing | PlayerState::Buffering | PlayerState::Loading
            );
        let step = g.queue.step_next(true);
        self.after_step_locked(&mut g, step, was_playing);
    }

    fn previous(self: &Arc<Self>, position_ms: Option<i64>) {
        if self.destroyed.load(Ordering::Acquire) {
            return;
        }
        let mut g = self.inner.lock();
        if g.queue.items.is_empty() || g.queue.index < 0 {
            return;
        }
        let position = position_ms
            .unwrap_or_else(|| g.pipeline.stats().position_ms.max(g.position_ms))
            .max(0);
        let was_playing = g.play_intent
            && matches!(
                g.state,
                PlayerState::Playing | PlayerState::Buffering | PlayerState::Loading
            );
        let step = g.queue.step_previous(position);
        self.after_step_locked(&mut g, step, was_playing);
    }

    pub(super) fn after_step_locked(
        self: &Arc<Self>,
        g: &mut EngineInner,
        step: StepOutcome,
        was_playing: bool,
    ) {
        if step.ended {
            self.finish_ended_locked(g);
            return;
        }
        let Some(index) = g.queue.current_index() else {
            self.finish_ended_locked(g);
            return;
        };
        let Some(item) = g.queue.items.get(index).cloned() else {
            self.finish_ended_locked(g);
            return;
        };
        let preloaded = if step.moved {
            g.preload
                .take()
                .filter(|preloaded| preloaded.epoch == g.epoch && preloaded.index == index)
                .map(|preloaded| preloaded.demuxer)
        } else {
            g.preload = None;
            None
        };
        let start_ms = if step.restart {
            0
        } else {
            item.start_position_ms.max(0)
        };
        let new_item = step.moved;
        g.error = None;
        if let Some(handle) = g.preload_worker.take() {
            handle.abort();
        }
        if was_playing {
            let epoch = self.bump_epoch(g);
            self.launch_locked(g, epoch, item, start_ms, true, preloaded, new_item);
        } else {
            self.load_paused_locked(g, item, start_ms, new_item);
        }
    }

    fn finish_ended_locked(&self, g: &mut EngineInner) {
        if let Some(handle) = g.worker.take() {
            handle.abort();
        }
        if let Some(handle) = g.preload_worker.take() {
            handle.abort();
        }
        g.preload = None;
        g.pipeline.set_playing(false);
        g.play_intent = false;
        g.started = false;
        g.state = PlayerState::Ended;
        g.error = None;
        g.position_ms = g.duration_ms.max(0);
        g.buffered_ms = g.buffered_ms.max(g.position_ms);
    }

    fn stop_and_idle_locked(&self, g: &mut EngineInner) {
        if let Some(handle) = g.worker.take() {
            handle.abort();
        }
        if let Some(handle) = g.preload_worker.take() {
            handle.abort();
        }
        if let Some(handle) = g.heartbeat.take() {
            handle.abort();
        }
        g.preload = None;
        g.pipeline.set_playing(false);
        g.play_intent = false;
        g.started = false;
        g.state = PlayerState::Idle;
        g.error = None;
        g.tracks.clear();
        g.has_audio = false;
        g.has_video = false;
        g.audio_only = false;
        g.duration_ms = 0;
        g.position_ms = 0;
        g.buffered_ms = 0;
        g.worker = None;
        let _ = g.pipeline.flush(0);
    }

    fn mark_preload_dirty_locked(&self, g: &mut EngineInner) {
        g.preload = None;
        if let Some(handle) = g.preload_worker.take() {
            handle.abort();
        }
    }

    fn respawn_preload(self: &Arc<Self>, g: &mut EngineInner) {
        if g.worker.is_some() && g.play_intent {
            let epoch = g.epoch;
            self.spawn_preload(epoch);
        }
    }

    pub(super) fn load_paused_locked(
        &self,
        g: &mut EngineInner,
        item: QueueItem,
        start_ms: i64,
        new_item: bool,
    ) {
        self.cancel_tasks_locked(g);
        g.worker = None;
        g.play_intent = false;
        g.started = false;
        g.state = PlayerState::Paused;
        g.error = None;
        g.tracks.clear();
        g.has_audio = false;
        g.has_video = false;
        g.duration_ms = item.duration_ms.max(0);
        g.position_ms = start_ms.max(0);
        g.buffered_ms = start_ms.max(0);
        g.audio_only = is_audio_only_hint(&item);
        g.is_hls = item.is_hls;
        g.hls_start_ms = item.hls_start_ms.max(0);
        let (tier, rung) = fallback_for_item(&item);
        g.tier = tier;
        g.fallback_rung = rung;
        if new_item {
            g.subtitle_cues = SubtitleTrackCues::default();
            g.selected_subtitle = None;
            g.selected_audio = None;
        }
        let _ = g.pipeline.flush(start_ms.max(0));
        g.pipeline.set_playing(false);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn launch_locked(
        self: &Arc<Self>,
        g: &mut EngineInner,
        epoch: u64,
        item: QueueItem,
        start_ms: i64,
        play_now: bool,
        preloaded: Option<StreamDemuxer>,
        new_item: bool,
    ) {
        g.epoch = epoch;
        self.cancel_tasks_locked(g);
        g.worker = None;
        g.preload = None;
        g.error = None;
        g.play_intent = play_now;
        g.started = false;
        g.state = if play_now {
            PlayerState::Loading
        } else {
            PlayerState::Paused
        };
        g.position_ms = start_ms.max(0);
        g.buffered_ms = start_ms.max(0);
        g.duration_ms = item.duration_ms.max(0);
        g.audio_only = is_audio_only_hint(&item);
        g.is_hls = item.is_hls;
        g.hls_start_ms = item.hls_start_ms.max(0);
        g.tracks.clear();
        g.has_audio = false;
        g.has_video = false;
        let (tier, rung) = fallback_for_item(&item);
        g.tier = tier;
        g.fallback_rung = rung;
        if new_item {
            g.subtitle_cues = SubtitleTrackCues::default();
            g.selected_subtitle = None;
            g.selected_audio = None;
        }
        if let Err(err) = g.pipeline.flush(start_ms.max(0)) {
            g.state = PlayerState::Error;
            g.error = Some(err);
            return;
        }
        g.pipeline.set_playing(false);
        let Some(rt) = g.rt.clone() else {
            return;
        };
        let engine = Arc::clone(self);
        let pump_item = item;
        g.worker = Some(rt.spawn(async move {
            let pump_engine = Arc::clone(&engine);
            let result = pump_engine
                .run_pump(epoch, pump_item, start_ms.max(0), preloaded)
                .await;
            if let Err(err) = result {
                engine.handle_pump_error(epoch, err);
            }
        }));
    }

    pub(super) fn cancel_tasks_locked(&self, g: &mut EngineInner) {
        for handle in [
            g.worker.take(),
            g.preload_worker.take(),
            g.heartbeat.take(),
        ]
        .into_iter()
        .flatten()
        {
            handle.abort();
        }
    }

    pub(super) fn bump_epoch(&self, g: &mut EngineInner) -> u64 {
        let epoch = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        g.epoch = epoch;
        epoch
    }

    pub(super) fn is_epoch_active(&self, epoch: u64) -> bool {
        if self.destroyed.load(Ordering::Acquire) {
            return false;
        }
        let g = self.inner.lock();
        g.epoch == epoch
    }

    // ------------------------------------------------------------------
    // Pump + EOS handling
    // ------------------------------------------------------------------

}
