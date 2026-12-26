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
//   - Recovery is classify-then-act: transient/expired-session failures
//     reconnect the same tier; only decode/unsupported failures escalate to a
//     full transcode or software transcode, bounded by `player_recovery.js`.

import { ProgressSync } from './player_progress.js';
import { TrackController } from './player_tracks.js';
import { abortError, isAbortName } from './hls_mse.js';
import { PlaybackSession } from './player_session.js';
import { probePlaybackCapabilities } from './player_capabilities.js';
import { createRecoveryAttempts } from './player_recovery.js';
import {
  bindPlayerVisibility,
  handlePlaybackFailure,
  needsSourceReconnect,
} from './player_recovery_runner.js';
import { negotiateSource } from './player_negotiation.js';
import {
  bindVideoEvents,
  clearGapBridgeTimer,
  handleMediaWaiting,
  maybeResumeFromRebuffer,
} from './player_video_events.js';
import {
  clamp,
  isBufferedMediaSec,
  mediaBufferedEndMs,
  mediaDurationMs,
  mediaPositionMs,
  readBufferedStart,
} from './player_media_clock.js';
import {
  cancelWaiters,
  mediaErrorFromVideo,
  seekWithinCurrentSource,
} from './player_media_waiters.js';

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
    this.error = null;
    this.destroyed = false;
    this.exited = false;
    this.capabilities = probePlaybackCapabilities(video);

    this._token = 0;
    this._seekEpoch = 0;
    this._mediaStartSec = 0;
    this._loading = false;
    this._seeking = false;
    this._rebuffering = false;
    this._lastObservedMediaSec = -1;
    this._gapBridgeTimer = 0;
    this._lastGapBridgeAt = 0;
    this._lastGapBridgeTargetSec = -1;
    this._hiddenAtMs = 0;
    this._returnedFromHiddenAt = 0;
    this._deferredRecovery = null;
    this._needsReconnectOnPlay = false;
    this._sessionExpired = false;
    this._pendingTargetMs = null;
    this._seekDebounceTimer = 0;
    this._waiters = new Set();
    this._seekWaiters = new Set();
    this._mseLoader = null;
    this._mseUsesBlob = false;
    this._forceTranscode = false;
    this._forceSoftware = false;
    this._preferences = { audioLanguage: null, subtitleLanguage: null, subtitleMode: null };
    this._qualityCap = 0;
    this._recoveryAttempts = createRecoveryAttempts();
    this._recoveryTimer = 0;
    this._positionTouched = false;
    this._session = new PlaybackSession({
      itemId: this.itemId,
      onExpired: () => {
        this._sessionExpired = true;
        this._needsReconnectOnPlay = true;
      },
    });
    this._tracks = new TrackController(video, {
      onError: (index, message) => this._handleSubtitleTrackError(index, message),
    });
    this._internalPause = false;
    this._suppressVideoError = false;
    this._lastPositionMs = 0;
    this._progress = new ProgressSync({
      itemId: this.itemId,
      getPositionMs: () => this.getPositionMs(),
      getDurationMs: () => this.getDurationMs(),
      hasData: () => !!this.info,
      isCompleted: () => this.completed,
      hasPositioned: () => this._positionTouched,
    });
    this._unbindVideo = bindVideoEvents(this, video);
    this._unbindVisibility = bindPlayerVisibility(this);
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

  /** Set session-effective preferences (account defaults or an Up-Next carry). */
  setPreferences(preferences = {}) {
    const next = preferences || {};
    this._preferences = {
      audioLanguage: next.audioLanguage ? String(next.audioLanguage) : null,
      subtitleLanguage: next.subtitleLanguage ? String(next.subtitleLanguage) : null,
      subtitleMode: next.subtitleMode ? String(next.subtitleMode) : null,
    };
  }

  getQualityCap() {
    return this._qualityCap;
  }

  /** Shift caption cue timing for the current source (device-local setting). */
  setSubtitleOffset(offsetMs) {
    return this._tracks.setCueOffset(offsetMs);
  }

  /**
   * Change the maximum output height (`0`/null = original) and renegotiate at
   * the current position without disturbing play intent or track choices.
   */
  setQualityCap(height) {
    const numeric = Number(height);
    const cap = Number.isFinite(numeric) && numeric > 0 ? Math.round(numeric) : 0;
    if (cap === this._qualityCap) return;
    this._qualityCap = cap;
    if (!this.info || this.state === 'loading' || this.state === 'error' || this.state === 'ended' || this.state === 'idle') return;
    void this._negotiate({
      startPositionMs: this.getPositionMs(),
      audioIndex: this.selectedAudio,
      subtitleIndex: this._subtitleRequestValue(),
      play: this.playIntent,
      reason: 'quality',
    });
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
    if (needsSourceReconnect(this)) {
      const resumeAt = Math.max(0, Math.round(Number(this._lastPositionMs) || this.getPositionMs()));
      await this._negotiate({
        startPositionMs: resumeAt,
        audioIndex: this.selectedAudio,
        subtitleIndex: this._subtitleRequestValue(),
        play: true,
        reason: this._sessionExpired ? 'session-expired' : 'reconnect',
      });
      return;
    }
    if (this._rebuffering) {
      this._setState('buffering');
      this._maybeResumeFromRebuffer();
      return;
    }
    if (this.video.readyState < 3) this._setState('buffering');
    await this._tryPlay();
  }

  pause() {
    this.playIntent = false;
    this._rebuffering = false;
    clearGapBridgeTimer(this);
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
    await this.seek(0, { keepPlayIntent: true });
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
    this._positionTouched = true;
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
  async seek(targetMs, { keepPlayIntent = false } = {}) {
    if (this.destroyed || !this.info || this.state === 'error') return;
    const duration = this.getDurationMs();
    let target = Number(targetMs);
    if (!Number.isFinite(target)) return;
    target = clamp(Math.round(target), 0, duration > 0 ? duration : Math.max(0, Math.round(target)));

    this._clearSeekDebounce();
    clearGapBridgeTimer(this);
    this._rebuffering = false;
    this._lastObservedMediaSec = -1;
    this.completed = false;
    this._positionTouched = true;
    if (this.state === 'ended') {
      if (keepPlayIntent) {
        this._setState('buffering');
      } else {
        this.playIntent = false;
        this._setState('paused');
      }
    }

    const epoch = this._nextSeekEpoch();
    this._pendingTargetMs = target;
    this._lastPositionMs = target;
    this._emit('time', this._timePayload(target));

    // A seek while a source is still starting cannot safely share the in-flight
    // direct/native startup: the startup would be invalidated by the new seek
    // epoch and return before clearing `_loading`, freezing the engine. Cancel
    // it and negotiate a fresh source at the requested position instead.
    if (this._loading) {
      await this._negotiate({
        startPositionMs: target,
        audioIndex: this.selectedAudio,
        subtitleIndex: this._subtitleRequestValue(),
        play: this.playIntent,
        reason: 'seek',
        epoch,
      });
      return;
    }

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
    if (streamIndex !== null && streamIndex !== undefined) {
      const index = Number(streamIndex);
      const tracks = this.info && Array.isArray(this.info.subtitle_tracks) ? this.info.subtitle_tracks : [];
      const track = tracks.find((entry) => entry && Number(entry.index) === index);
      if (!track || track.requires_burn_in) return this.selectedSubtitle;
      if (this._tracks.errors.has(index)) return this.selectedSubtitle;
    }
    this.selectedSubtitle = this._tracks.select(streamIndex);
    this._emit('tracks', this._tracksPayload());
    return this.selectedSubtitle;
  }

  /** Retry after an error, resuming near the last known position. */
  async retry() {
    if (this.destroyed) return;
    const resumeAt = this.completed ? 0 : this._lastPositionMs;
    this._clearRecoveryTimer();
    this._recoveryAttempts = createRecoveryAttempts();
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
    return mediaPositionMs(this.video, {
      mode: this.mode,
      baseMs: this.baseMs,
      mediaStartSec: this._mediaStartSec,
      durationMs: this.durationMs,
    });
  }

  getDurationMs() {
    return mediaDurationMs(this.video, this.durationMs);
  }

  getBufferedEndMs() {
    return mediaBufferedEndMs(this.video, {
      mode: this.mode,
      baseMs: this.baseMs,
      mediaStartSec: this._mediaStartSec,
      durationMs: this.durationMs,
    });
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
      sessionId: this._session.id || '',
      codecs: (info.hls && info.hls.codecs) || '',
      segmentFormat: (info.hls && info.hls.segment_format) || '',
      durationMs: this.getDurationMs(),
      positionMs: this.getPositionMs(),
      bufferedMs: this.getBufferedEndMs(),
      bufferedAheadMs: this.getBufferedAheadMs(),
      rate: this.rate,
      state: this.state,
      outputWidth: Number(this.video.videoWidth) || 0,
      outputHeight: Number(this.video.videoHeight) || 0,
      qualityCap: this._qualityCap,
      selectedAudio: this.selectedAudio,
      selectedSubtitle: this.selectedSubtitle,
      baseMs: this.baseMs,
    };
  }

  /** Flush final progress + stop the HLS session before leaving. Idempotent. */
  prepareExit() {
    if (this.exited) return;
    this.exited = true;
    this._clearRecoveryTimer();
    this._progress.prepareExit();
    void this._session.prepareExit();
  }

  destroy() {
    if (this.destroyed) return;
    try {
      this.prepareExit();
    } catch {
      /* ignore */
    }
    this.destroyed = true;
    this._clearRecoveryTimer();
    this._clearSeekDebounce();
    this._nextSeekEpoch();
    this._progress.destroy();
    this._session.destroy();
    this._teardownSource();
    this._tracks.destroy();
    this._unbindVideo();
    if (typeof this._unbindVisibility === 'function') this._unbindVisibility();
    this._emit('destroyed', {});
  }

  // --- Deterministic in-buffer seek -----------------------------------------

  async _seekWithinCurrentSource(targetMs, mediaSec, epoch) {
    await seekWithinCurrentSource(this, targetMs, mediaSec, epoch);
  }

  // --- Negotiation & sources -------------------------------------------------

  _subtitleRequestValue() {
    if (!this.info && this.selectedSubtitle === null) return undefined;
    return this.selectedSubtitle === null || this.selectedSubtitle === undefined ? -1 : Number(this.selectedSubtitle);
  }

  async _negotiate(options = {}) {
    await negotiateSource(this, options);
  }

  // --- Media element callbacks ----------------------------------------------

  _onEnded() {
    this.completed = true;
    this.playIntent = false;
    this._seeking = false;
    this._loading = false;
    this._rebuffering = false;
    clearGapBridgeTimer(this);
    this._lastObservedMediaSec = -1;
    this._hiddenAtMs = 0;
    this._returnedFromHiddenAt = 0;
    this._deferredRecovery = null;
    this._needsReconnectOnPlay = false;
    this._sessionExpired = false;
    this._pendingTargetMs = null;
    this._clearRecoveryTimer();
    this._setState('ended');
    this._emit('time', this._timePayload(this.getDurationMs()));
    this._emit('ended', {});
    // Mark watched through the unload-safe path and release the transcode slot
    // now; replay can reuse the buffered MSE source or start a fresh session.
    void this._session.stop({ keepalive: true });
    void this._progress.flush({ positionMs: 0, watched: true, force: true, beacon: true });
  }

  async _tryPlay() {
    const token = this._token;
    const epoch = this._seekEpoch;
    try {
      await this.video.play();
      if (this.destroyed || token !== this._token || epoch !== this._seekEpoch) return;
      if (!this.playIntent) {
        this._pauseInternal();
        this._setState('paused');
        return;
      }
      if (this.video.readyState >= 3 && !this.video.paused) this._setState('playing');
      else if (!this.video.paused) this._setState('buffering');
      if (typeof this._isSeekingOrLoading === 'function' && !this._isSeekingOrLoading() && typeof this._emit === 'function') {
        this._emit('time', this._timePayload());
      }
    } catch (error) {
      if (this.destroyed || token !== this._token || epoch !== this._seekEpoch) return;
      if (isAbortName(error)) {
        // Pause during the brief window where startup has completed but the
        // media element's play() promise is still pending: pause() cannot move
        // state out of `loading` because it sees the pre-play loading state,
        // and the pending play() aborts. Settle to paused so Play works again.
        if (!this.playIntent && !this._loading && !this._seeking && !this._seekDebounceTimer && this.state === 'loading') {
          this._setState('paused');
        }
        return;
      }
      // A concurrent failure/recovery or seek owns the state transition; do not
      // clear the play intent it will resume with.
      if (this._recoveryTimer || this._loading || this._seeking || this.state === 'error') return;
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
    this._rebuffering = false;
    this._lastObservedMediaSec = -1;
    clearGapBridgeTimer(this);
    this._lastGapBridgeAt = 0;
    this._lastGapBridgeTargetSec = -1;
    this._deferredRecovery = null;
    this._needsReconnectOnPlay = false;
    this._sessionExpired = false;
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

  _clearRecoveryTimer() {
    if (this._recoveryTimer) {
      clearTimeout(this._recoveryTimer);
      this._recoveryTimer = 0;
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
    handlePlaybackFailure(this, error);
  }

  _onMseBuffer() {
    this._emit('buffer', this._bufferPayload());
    this._maybeResumeFromRebuffer();
  }

  _onMediaWaiting(isStalled) {
    handleMediaWaiting(this, isStalled);
  }

  _maybeResumeFromRebuffer() {
    maybeResumeFromRebuffer(this);
  }

  // --- Helpers --------------------------------------------------------------

  _isSeekingOrLoading() {
    return this._loading || this._seeking || this._seekDebounceTimer !== 0;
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
    return readBufferedStart(this.video);
  }

  _isBufferedMediaSec(seconds) {
    return isBufferedMediaSec(this.video, seconds);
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
      subtitleErrors: Object.fromEntries(this._tracks.errors),
      switching: !!extra.switching,
    };
  }

  _handleSubtitleTrackError(index, message) {
    if (this.destroyed) return;
    if (this.selectedSubtitle !== null && Number(this.selectedSubtitle) === Number(index)) {
      this.selectedSubtitle = null;
      this._tracks.select(null);
      this._emit('notice', { message: message || 'Subtitles are unavailable for this track.' });
    }
    this._emit('tracks', this._tracksPayload());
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
