// Vundabar Web Shell — deterministic adaptive playback engine (`/watch/play/:id`).
//
// Negotiates `POST /watch/items/:id/playback-info` and drives one
// `<video id="video-el">` (never native `controls`): `tier=direct_play` → native
// `<video src=direct_url>`; HLS tiers → native HLS when available, else the MSE
// fMP4 loader in `hls_mse.js`.
//
// Deterministic Seek & Buffering State Machine:
//   - Monotonic `_token` (source/session generation) + `_seekEpoch` (seek
//     generation) reject all stale network responses, seeked events, and
//     timeupdates from superseded operations.
//   - `_pendingTargetMs` locks reported timeline position while seeking,
//     debouncing rapid ±10 s skips, or restarting an HLS transcode session.
//   - Both Direct Play and HLS wait for buffered media (`seeked` + `canplay` /
//     first fMP4 segment appended) before resuming playback; HLS tracks
//     `baseMs` + `_mediaStartSec` (`buffered.start(0)`) so non-zero fMP4 PTS
//     offsets never stall at 0 or jump to random positions.

import { getPlaybackInfo as getPlaybackInfoFor, stopSession as stopPlaybackSession } from '../spaces/watch/api_watch.js';
import { ProgressSync } from './player_progress.js';
import { TrackController } from './player_tracks.js';
import { abortError, isAbortName } from './hls_mse.js';
import { bindVideoEvents } from './player_video_events.js';
import {
  SEEKED_TIMEOUT_MS,
  cancelWaiters,
  mediaErrorFromVideo,
  probeSupportedVideoCodecs,
  startDirectSource,
  startMseSource,
  startNativeHlsSource,
  waitForCanPlay,
  waitForMediaEvent,
} from './player_media_waiters.js';

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

export class PlaybackEngine {
  /**
   * @param {{ itemId: number|string, video: HTMLVideoElement, onEvent?: (type: string, payload: any) => void }} options
   */
  constructor({ itemId, video, onEvent } = {}) {
    this.itemId = Number(itemId);
    this.video = video;
    this.onEvent = typeof onEvent === 'function' ? onEvent : () => {};
    this.info = null;
    this.mode = null; // 'direct' | 'hls-native' | 'hls-mse'
    this.state = 'idle';
    this.baseMs = 0;
    this.durationMs = 0;
    this.playIntent = false;
    this.completed = false;
    this.rate = 1;
    this.selectedAudio = null;
    this.selectedSubtitle = null;
    this.subtitleTracks = [];
    this.sessionId = null;
    this.error = null;
    this.destroyed = false;
    this.exited = false;

    this._token = 0;
    this._seekEpoch = 0;
    this._mediaStartSec = 0;
    this._loading = false;
    this._seeking = false;
    this._pendingTargetMs = null;
    this._seekDebounceTimer = 0;
    this._waiters = new Set();
    this._seekWaiters = new Set();
    this._mseLoader = null;
    this._mseUsesBlob = false;
    this._forcedTranscode = false;
    this._supportedVideoCodecs = probeSupportedVideoCodecs(video);
    this._tracks = new TrackController(video);
    this._internalPause = false;
    this._suppressVideoError = false;
    this._lastPositionMs = 0;
    this._progress = new ProgressSync({
      itemId: this.itemId,
      getPositionMs: () => this.getPositionMs(),
      getDurationMs: () => this.getDurationMs(),
      hasData: () => !!this.info,
      isCompleted: () => this.completed,
    });
    this._unbindVideo = bindVideoEvents(this, video);
  }

  // --- Public API -----------------------------------------------------------

  /** Fetch playback info and start from `startPositionMs`; autoplay rejection is silent. */
  async init({ startPositionMs = 0, play = true } = {}) {
    if (this.destroyed) return;
    const startMs = Math.max(0, Math.round(Number(startPositionMs) || 0));
    this.playIntent = !!play;
    this._lastPositionMs = startMs;
    await this._negotiate({ startPositionMs: startMs, play: !!play, reason: 'init' });
  }

  /** Attempt to play; replays from 0 when ended. Autoplay rejection stays paused. */
  async play() {
    if (this.destroyed || this.state === 'error' || !this.info) return;
    if (this.completed || this.state === 'ended') {
      await this.replay();
      return;
    }
    this.playIntent = true;
    if (this._isSeekingOrLoading()) {
      this._emit('state', { state: this.state, playIntent: this.playIntent });
      return;
    }
    if (this.video.readyState < 3) this._setState('buffering');
    await this._tryPlay();
  }

  pause() {
    this.playIntent = false;
    if (this.state === 'error') return;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    if (this._isSeekingOrLoading()) {
      this._emit('state', { state: this.state, playIntent: this.playIntent });
      return;
    }
    if (this.state !== 'ended') this._setState('paused');
    this._progress.schedule();
  }

  async toggle() {
    if (this.destroyed || this.state === 'error') return;
    if (this.completed || this.state === 'ended') {
      await this.replay();
      return;
    }
    if (this.playIntent || (!this.video.paused && !this._isSeekingOrLoading())) {
      this.pause();
      return;
    }
    await this.play();
  }

  /** Replay from the beginning (direct: seek 0; HLS: reuse buffer if at 0, else fresh session). */
  async replay() {
    if (this.destroyed || !this.info) return;
    this.completed = false;
    this.playIntent = true;
    await this.seek(0);
  }

  /**
   * Relative seek with optional debounce for rapid button/keyboard presses.
   * Accumulates against `_pendingTargetMs` so rapid ±10 s presses sum cleanly
   * and only commit one seek/HLS restart once the burst settles.
   */
  seekRelative(deltaMs, { debounceMs = 220 } = {}) {
    if (this.destroyed || !this.info || this.state === 'error') return Promise.resolve();
    const delta = Number(deltaMs) || 0;
    const duration = this.getDurationMs();
    const anchor = this._pendingTargetMs !== null ? this._pendingTargetMs : this.getPositionMs();
    const rawTarget = Math.round(anchor + delta);
    const target = clamp(rawTarget, 0, duration > 0 ? duration : Math.max(0, rawTarget));

    this.completed = false;
    if (this.state === 'ended') {
      this.playIntent = false;
      this._setState('paused');
    }
    this._pendingTargetMs = target;
    this._lastPositionMs = target;
    this._emit('time', this._timePayload(target));

    this._clearSeekDebounce();
    if (debounceMs > 0) {
      return new Promise((resolve) => {
        this._seekDebounceTimer = setTimeout(() => {
          this._seekDebounceTimer = 0;
          const committed = this._pendingTargetMs !== null ? this._pendingTargetMs : target;
          void this.seek(committed).finally(resolve);
        }, debounceMs);
      });
    }
    return this.seek(target);
  }

  seekBy(deltaMs) {
    return this.seekRelative(deltaMs, { debounceMs: 0 });
  }

  /** Seek to an absolute media position (ms). Waits for buffer readiness before resuming. */
  async seek(targetMs) {
    if (this.destroyed || !this.info || this.state === 'error') return;
    const duration = this.getDurationMs();
    let target = Number(targetMs);
    if (!Number.isFinite(target)) return;
    target = clamp(Math.round(target), 0, duration > 0 ? duration : Math.max(0, Math.round(target)));

    this._clearSeekDebounce();
    this.completed = false;
    if (this.state === 'ended') {
      this.playIntent = false;
      this._setState('paused');
    }

    const epoch = this._nextSeekEpoch();
    this._pendingTargetMs = target;
    this._lastPositionMs = target;
    this._emit('time', this._timePayload(target));

    if (this.mode === 'direct') {
      await this._seekWithinCurrentSource(target, target / 1000, epoch);
      return;
    }

    const relativeMs = target - this.baseMs;
    const remainingMs = duration > 0 ? duration - this.baseMs : 0;
    const canUseSession = relativeMs >= -150 && (remainingMs <= 0 || relativeMs <= remainingMs - 120);
    const clampedRelSec = Math.max(0, relativeMs) / 1000;
    const mediaSec = this._mediaStartSec + clampedRelSec;
    if (canUseSession && this._isBufferedMediaSec(mediaSec)) {
      await this._seekWithinCurrentSource(target, mediaSec, epoch);
      return;
    }

    // Outside the buffered window (or before baseMs): restart the HLS session
    // cleanly at the target, pausing & waiting for the first segment before resuming.
    const startAt = duration > 0 ? Math.max(0, Math.min(target, Math.max(0, duration - 400))) : target;
    await this._negotiate({
      startPositionMs: startAt,
      audioIndex: this.selectedAudio,
      subtitleIndex: this._subtitleRequestValue(),
      play: this.playIntent,
      reason: 'seek',
      epoch,
    });
  }

  setRate(rate) {
    const value = clamp(Number(rate) || 1, 0.25, 4);
    this.rate = value;
    try {
      this.video.playbackRate = value;
    } catch {
      /* ignore */
    }
    this._emit('rate', { rate: value });
  }

  setVolume(value) {
    const volume = clamp(Number(value), 0, 1);
    if (!Number.isFinite(volume)) return;
    try {
      this.video.volume = volume;
      if (volume > 0 && this.video.muted) this.video.muted = false;
      if (volume === 0) this.video.muted = true;
    } catch {
      /* ignore */
    }
  }

  setMuted(muted) {
    try {
      if (!muted && this.video.volume === 0) this.video.volume = 0.6;
      this.video.muted = !!muted;
    } catch {
      /* ignore */
    }
  }

  toggleMuted() {
    const next = !this.video.muted;
    this.setMuted(next);
    return next;
  }

  /** Select an audio stream index; renegotiates PlaybackInfo preserving position. */
  async selectAudio(streamIndex) {
    if (this.destroyed || !this.info) return false;
    const targetIndex = Number(streamIndex);
    if (!Number.isFinite(targetIndex)) return false;
    if (this.selectedAudio !== null && targetIndex === Number(this.selectedAudio)) return true;
    const positionMs = this.getPositionMs();
    await this._negotiate({
      startPositionMs: positionMs,
      audioIndex: targetIndex,
      subtitleIndex: this._subtitleRequestValue(),
      play: this.playIntent,
      reason: 'audio',
    });
    return !this.error;
  }

  /** Select a WebVTT subtitle track by stream index, or `null` for Off. */
  selectSubtitle(streamIndex) {
    if (this.destroyed) return null;
    this.selectedSubtitle = this._tracks.select(streamIndex);
    this._emit('tracks', this._tracksPayload());
    return this.selectedSubtitle;
  }

  /** Retry after an error, resuming near the last known position. */
  async retry() {
    if (this.destroyed) return;
    const resumeAt = this.completed ? 0 : this._lastPositionMs;
    this.error = null;
    await this._negotiate({
      startPositionMs: resumeAt,
      audioIndex: this.selectedAudio,
      subtitleIndex: this._subtitleRequestValue(),
      play: true,
      reason: 'retry',
    });
  }

  getPositionMs() {
    if (this._pendingTargetMs !== null) return this._pendingTargetMs;
    const rawSec = Number.isFinite(this.video.currentTime) ? this.video.currentTime : 0;
    const relativeSec = this.mode === 'direct' ? Math.max(0, rawSec) : Math.max(0, rawSec - this._mediaStartSec);
    const duration = this.getDurationMs();
    const position = this.baseMs + relativeSec * 1000;
    return clamp(position, 0, duration > 0 ? duration : Math.max(0, position));
  }

  getDurationMs() {
    if (this.durationMs > 0) return this.durationMs;
    const raw = Number(this.video.duration);
    return Number.isFinite(raw) && raw > 0 ? raw * 1000 : 0;
  }

  getBufferedEndMs() {
    let end = 0;
    try {
      const ranges = this.video.buffered;
      const now = Number.isFinite(this.video.currentTime) ? this.video.currentTime : this._mediaStartSec;
      for (let i = 0; i < ranges.length; i += 1) {
        if (now >= ranges.start(i) - 0.5 && now <= ranges.end(i) + 0.5) {
          end = Math.max(end, ranges.end(i));
        }
      }
      if (end === 0 && ranges.length > 0) {
        for (let i = 0; i < ranges.length; i += 1) end = Math.max(end, ranges.end(i));
      }
    } catch {
      /* ignore */
    }
    const relativeEndSec = this.mode === 'direct' ? Math.max(0, end) : Math.max(0, end - this._mediaStartSec);
    const absolute = this.baseMs + relativeEndSec * 1000;
    const duration = this.getDurationMs();
    return duration > 0 ? Math.min(absolute, duration) : Math.max(0, absolute);
  }

  getBufferedAheadMs() {
    return Math.max(0, this.getBufferedEndMs() - this.getPositionMs());
  }

  /** Stats-for-nerds snapshot (the view adds container/stream/title details). */
  getStats() {
    const info = this.info || {};
    return {
      tier: info.tier || '',
      reason: info.reason || '',
      mode: this.mode || '',
      sessionId: this.sessionId || '',
      codecs: (info.hls && info.hls.codecs) || '',
      segmentFormat: (info.hls && info.hls.segment_format) || '',
      durationMs: this.getDurationMs(),
      positionMs: this.getPositionMs(),
      bufferedMs: this.getBufferedEndMs(),
      bufferedAheadMs: this.getBufferedAheadMs(),
      rate: this.rate,
      state: this.state,
      selectedAudio: this.selectedAudio,
      selectedSubtitle: this.selectedSubtitle,
      baseMs: this.baseMs,
    };
  }

  /** Flush final progress + stop the HLS session before leaving. Idempotent. */
  prepareExit() {
    if (this.exited) return;
    this.exited = true;
    this._progress.prepareExit();
    if (this.sessionId) {
      const sessionId = this.sessionId;
      this.sessionId = null;
      void stopPlaybackSession(sessionId);
    }
  }

  destroy() {
    if (this.destroyed) return;
    try {
      this.prepareExit();
    } catch {
      /* ignore */
    }
    this.destroyed = true;
    this._clearSeekDebounce();
    this._nextSeekEpoch();
    this._progress.destroy();
    this._teardownSource();
    this._tracks.destroy();
    this._unbindVideo();
    this._emit('destroyed', {});
  }

  // --- Deterministic in-buffer seek -----------------------------------------

  async _seekWithinCurrentSource(targetMs, mediaSec, epoch) {
    this._seeking = true;
    this._pauseInternal();
    if (this.playIntent) this._setState('buffering');

    try {
      const targetSec = Math.max(0, mediaSec);
      const curSec = Number.isFinite(this.video.currentTime) ? this.video.currentTime : 0;
      if (Math.abs(curSec - targetSec) > 0.05) {
        const seeked = waitForMediaEvent(
          this.video,
          'seeked',
          this._seekWaiters,
          () => this._isSeekStale(epoch),
          { timeoutMs: SEEKED_TIMEOUT_MS, errorFactory: () => mediaErrorFromVideo(this.video) },
        );
        try {
          this.video.currentTime = targetSec;
        } catch {
          cancelWaiters(this._seekWaiters);
          throw abortError();
        }
        if (this.video.seeking) await seeked;
        else cancelWaiters(this._seekWaiters);
      }
      if (this._isSeekStale(epoch)) return;

      const duration = this.getDurationMs();
      const nearEnd = duration > 0 && targetMs >= duration - 350;
      if (!nearEnd) await waitForCanPlay(this.video, this._seekWaiters, () => this._isSeekStale(epoch));
      if (this._isSeekStale(epoch)) return;

      this._seeking = false;
      this._pendingTargetMs = null;
      this._emit('time', this._timePayload());
      this._progress.schedule();

      if (this.playIntent) await this._tryPlay();
      else this._setState('paused');
    } catch (error) {
      if (this._isSeekStale(epoch) || isAbortName(error)) return;
      this._seeking = false;
      this._pendingTargetMs = null;
      this._fail(error);
    }
  }

  // --- Negotiation & sources -------------------------------------------------

  _subtitleRequestValue() {
    return this.selectedSubtitle === null || this.selectedSubtitle === undefined ? -1 : Number(this.selectedSubtitle);
  }

  async _negotiate({ startPositionMs = 0, audioIndex, subtitleIndex, play = true, reason = 'switch', epoch } = {}) {
    if (this.destroyed) return;
    this._clearSeekDebounce();
    const activeEpoch = epoch !== undefined ? epoch : this._nextSeekEpoch();
    const targetMs = Math.max(0, Math.round(Number(startPositionMs) || 0));
    const oldSession = this.sessionId;
    this.sessionId = null;

    // Tear down active source immediately so stale timeupdates/fetches stop
    // before the network request starts.
    this._teardownSource();
    const token = this._token;
    this._loading = true;
    this._seeking = false;
    this._pendingTargetMs = targetMs;
    this._lastPositionMs = targetMs;
    this.playIntent = !!play;
    this._emit('loading', { reason });
    this._setState('loading');
    this._emit('time', this._timePayload(targetMs));
    this._emit('tracks', this._tracksPayload({ switching: true }));
    if (oldSession) void stopPlaybackSession(oldSession);

    try {
      const request = {
        start_position_ms: targetMs,
        supported_video_codecs: this._supportedVideoCodecs,
      };
      if (this._forcedTranscode) request.force_transcode = true;
      if (audioIndex !== undefined && audioIndex !== null) request.audio_stream_index = Number(audioIndex);
      if (subtitleIndex !== undefined && subtitleIndex !== null) request.subtitle_stream_index = Number(subtitleIndex);
      const info = await getPlaybackInfoFor(this.itemId, request);
      const newSession = (info && info.hls && info.hls.session_id) || (info && info.session_id) || null;
      if (this._isStale(token) || this._isSeekStale(activeEpoch)) {
        if (newSession) void stopPlaybackSession(newSession);
        return;
      }
      await this._applyInfo(info, { startPositionMs: targetMs, token, epoch: activeEpoch });
    } catch (error) {
      if (this._isStale(token) || this._isSeekStale(activeEpoch) || isAbortName(error)) return;
      this._loading = false;
      this._pendingTargetMs = null;
      this._fail(error);
    }
  }

  async _applyInfo(info, { startPositionMs = 0, token, epoch } = {}) {
    this.info = info;
    this.durationMs = Number(info.duration_ms) > 0 ? Number(info.duration_ms) : 0;
    this.subtitleTracks = Array.isArray(info.subtitle_tracks) ? info.subtitle_tracks : [];
    this.selectedAudio = this._pickAudio(info);
    const rawSub = info.selected_subtitle_index;
    this.selectedSubtitle = rawSub === null || rawSub === undefined || Number(rawSub) < 0 ? null : Number(rawSub);
    this.error = null;
    this.completed = false;
    this._mediaStartSec = 0;
    this._tracks.registerFonts(info.fonts);

    let mode = 'direct';
    let startMs = Math.max(0, Math.round(Number(startPositionMs) || 0));
    if (info.tier !== 'direct_play' || !info.direct_url) {
      mode = this._canNativeHls() ? 'hls-native' : 'hls-mse';
      if (this.durationMs > 0) startMs = Math.min(startMs, Math.max(0, this.durationMs - 400));
    } else if (this.durationMs > 0) {
      startMs = Math.min(startMs, Math.max(0, this.durationMs - 250));
    }
    this.mode = mode;
    this.baseMs = mode === 'direct' ? 0 : startMs;
    this._pendingTargetMs = startMs;
    this._lastPositionMs = startMs;
    this.sessionId = (info.hls && info.hls.session_id) || info.session_id || null;

    this._tracks.setTracks(this.subtitleTracks, this.selectedSubtitle);
    this._emit('meta', { info, mode, baseMs: this.baseMs });
    this._emit('tracks', this._tracksPayload());
    this._emit('time', this._timePayload(startMs));

    try {
      if (this.mode === 'direct') await startDirectSource(this, startMs, token, epoch);
      else if (this.mode === 'hls-native') await startNativeHlsSource(this, token, epoch);
      else await startMseSource(this, token, epoch);
      if (this._isStale(token) || this._isSeekStale(epoch)) return;

      this._loading = false;
      this._seeking = false;
      this._pendingTargetMs = null;
      this.setRate(this.rate);
      this._tracks.select(this.selectedSubtitle);
      this._emit('time', this._timePayload());
      this._emit('buffer', this._bufferPayload());

      if (this.playIntent) await this._tryPlay();
      else this._setState('paused');
    } catch (error) {
      if (this._isAborted(token, error) || this._isSeekStale(epoch)) return;
      this._loading = false;
      this._seeking = false;
      this._pendingTargetMs = null;
      this._fail(error);
    }
  }

  _pickAudio(info) {
    if (info.selected_audio_index !== null && info.selected_audio_index !== undefined) {
      return Number(info.selected_audio_index);
    }
    const streams = Array.isArray(info.audio_streams) ? info.audio_streams : [];
    const chosen = streams.find((stream) => stream && stream.is_default) || streams[0];
    return chosen && chosen.index !== undefined ? Number(chosen.index) : null;
  }

  _canNativeHls() {
    try {
      return typeof this.video.canPlayType === 'function' && !!this.video.canPlayType('application/vnd.apple.mpegurl');
    } catch {
      return false;
    }
  }

  // --- Media element callbacks ----------------------------------------------

  _onEnded() {
    this.completed = true;
    this.playIntent = false;
    this._seeking = false;
    this._loading = false;
    this._pendingTargetMs = null;
    this._setState('ended');
    this._emit('time', this._timePayload(this.getDurationMs()));
    this._emit('ended', {});
    void this._progress.flush({ positionMs: 0, watched: true, force: true });
  }

  async _tryPlay() {
    try {
      await this.video.play();
      if (this.destroyed) return;
      if (!this.playIntent) {
        this._pauseInternal();
        this._setState('paused');
        return;
      }
      if (this.video.readyState >= 3 && !this.video.paused) this._setState('playing');
      else if (!this.video.paused) this._setState('buffering');
    } catch (error) {
      if (isAbortName(error)) return;
      this.playIntent = false;
      if (this.state !== 'error') this._setState('paused');
    }
  }

  _pauseInternal() {
    this._internalPause = true;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    this._internalPause = false;
  }

  // --- Teardown / errors ----------------------------------------------------

  _teardownSource() {
    this._token += 1;
    cancelWaiters(this._waiters);
    cancelWaiters(this._seekWaiters);
    try {
      if (this._mseLoader) this._mseLoader.stop();
    } catch {
      /* ignore */
    }
    this._mseLoader = null;
    this._mseUsesBlob = false;
    this._mediaStartSec = 0;
    this._pauseInternal();
    this._suppressVideoError = true;
    try {
      if (this.video.srcObject) this.video.srcObject = null;
    } catch {
      /* ignore */
    }
    try {
      this.video.removeAttribute('src');
      this.video.load();
    } catch {
      /* ignore */
    }
    this._suppressVideoError = false;
    this._tracks.clear();
  }

  _clearSeekDebounce() {
    if (this._seekDebounceTimer) {
      clearTimeout(this._seekDebounceTimer);
      this._seekDebounceTimer = 0;
    }
  }

  _nextSeekEpoch() {
    this._seekEpoch += 1;
    cancelWaiters(this._seekWaiters);
    return this._seekEpoch;
  }

  _mediaError() {
    return mediaErrorFromVideo(this.video);
  }

  _fail(error) {
    if (this.destroyed) return;
    const tier = this.info && this.info.tier;
    const canFallback =
      !this._forcedTranscode && tier && tier !== 'hw_transcode' && tier !== 'sw_transcode';
    if (canFallback) {
      this._forcedTranscode = true;
      void this._negotiate({
        startPositionMs: this._lastPositionMs || this.getPositionMs() || 0,
        audioIndex: this.selectedAudio,
        subtitleIndex: this._subtitleRequestValue(),
        play: this.playIntent,
        reason: 'transcode-fallback',
      });
      return;
    }
    const message = error && error.message ? String(error.message) : 'Playback failed.';
    this.playIntent = false;
    this._loading = false;
    this._seeking = false;
    this._pendingTargetMs = null;
    this.error = { message, status: (error && error.status) || 0 };
    this._setState('error');
    this._emit('error', { message, status: this.error.status });
  }

  // --- Helpers --------------------------------------------------------------

  _isSeekingOrLoading() {
    return this._loading || this._seeking || this._seekDebounceTimer !== 0 || this.state === 'loading';
  }

  _isStale(token) {
    return this.destroyed || token !== this._token;
  }

  _isSeekStale(epoch) {
    return this.destroyed || epoch !== this._seekEpoch;
  }

  _isAborted(token, error) {
    return this._isStale(token) || isAbortName(error);
  }

  _readVideoBufferedStart() {
    try {
      const ranges = this.video.buffered;
      if (ranges && ranges.length > 0) {
        const start = ranges.start(0);
        if (Number.isFinite(start) && start >= 0) return start;
      }
    } catch {
      /* ignore */
    }
    return 0;
  }

  _isBufferedMediaSec(seconds) {
    try {
      const ranges = this.video.buffered;
      for (let i = 0; i < ranges.length; i += 1) {
        if (seconds >= ranges.start(i) - 0.05 && seconds <= ranges.end(i) - 0.15) return true;
      }
    } catch {
      /* ignore */
    }
    return false;
  }

  _setState(state) {
    if (this.state === state) return;
    this.state = state;
    this._emit('state', { state, playIntent: this.playIntent });
  }

  _timePayload(overridePositionMs) {
    const durationMs = this.getDurationMs();
    let positionMs = overridePositionMs === undefined ? this.getPositionMs() : Number(overridePositionMs);
    if (!Number.isFinite(positionMs)) positionMs = 0;
    if (durationMs > 0) positionMs = clamp(positionMs, 0, durationMs);
    if (overridePositionMs === undefined && !this._isSeekingOrLoading()) this._lastPositionMs = positionMs;
    const bufferedMs = this.getBufferedEndMs();
    return {
      positionMs,
      durationMs,
      bufferedMs,
      bufferedAheadMs: Math.max(0, bufferedMs - positionMs),
    };
  }

  _bufferPayload() {
    const positionMs = this.getPositionMs();
    const bufferedMs = this.getBufferedEndMs();
    return { positionMs, bufferedMs, bufferedAheadMs: Math.max(0, bufferedMs - positionMs) };
  }

  _tracksPayload(extra = {}) {
    const info = this.info || {};
    return {
      audioStreams: Array.isArray(info.audio_streams) ? info.audio_streams : [],
      subtitleTracks: Array.isArray(info.subtitle_tracks) ? info.subtitle_tracks : [],
      selectedAudio: this.selectedAudio,
      selectedSubtitle: this.selectedSubtitle,
      switching: !!extra.switching,
    };
  }

  _emit(type, payload) {
    try {
      this.onEvent(type, payload);
    } catch {
      /* a view listener must never break playback */
    }
  }
}

/** Convenience factory; the engine starts on `init()`. */
export function createPlaybackEngine(options) {
  return new PlaybackEngine(options);
}

export default createPlaybackEngine;
