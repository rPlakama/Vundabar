// Vundabar Web Shell — deterministic adaptive playback engine (`/watch/play/:id`).
//
// Negotiates `POST /watch/items/:id/playback-info` and drives one `<video
// id="video-el">` (never native `controls`): `tier=direct_play` → native
// `<video src=direct_url>`; HLS tiers → native HLS when available, else the
// hls.js adapter (`hls_adapter.js`).
//
// Single real timeline (full-timeline VOD HLS) — no `baseMs` rebasing, no gap
// skipper, no rebuffer-pause hack:
//   - `video.currentTime` is the movie timestamp for all three modes;
//     `_pendingTargetMs` is the only position override (explicit seek or
//     source-start seek in flight).
//   - Pause/unpause is pure `video.pause()` / `video.play()`; all modes seek
//     through `video.currentTime = targetMs / 1000` (never a session restart).
//   - PlaybackInfo renegotiates only when the recipe changes: init, audio,
//     quality cap, burn-in subtitle toggle, codec escalation or retry.
//   - Recovery reconnects at the exact current position; decode/unsupported
//     failures escalate to transcode or software transcode.

import { getDevicePreferences } from './player_preferences.js';
import { ProgressSync } from './player_progress.js';
import { TrackController } from './player_tracks.js';
import { isAbortName } from './hls_adapter.js';
import { PlaybackSession } from './player_session.js';
import { probePlaybackCapabilities } from './player_capabilities.js';
import { createRecoveryAttempts } from './player_recovery.js';
import {
  bindPlayerVisibility,
  handlePlaybackFailure,
  needsSourceReconnect,
  recordedPositionMs,
} from './player_recovery_runner.js';
import { negotiateSource, pickAudio } from './player_negotiation.js';
import { bindVideoEvents, clearVideoErrorTimer } from './player_video_events.js';
import { clamp, mediaBufferedEndMs, mediaDurationMs, mediaPositionMs } from './player_media_clock.js';
import { SEEKED_TIMEOUT_MS, attemptPlay, cancelWaiters, mediaErrorFromVideo, seekCurrentSource } from './player_media_waiters.js';

export class PlaybackEngine {
  /**
   * @param {{ itemId: number|string, video: HTMLVideoElement, onEvent?: (type: string, payload: any) => void }} options
   */
  constructor({ itemId, video, onEvent } = {}) {
    this.itemId = Number(itemId);
    this.video = video;
    this.onEvent = typeof onEvent === 'function' ? onEvent : () => {};
    this.info = null;
    this.mode = null; // 'direct' | 'hls-native' | 'hls-js'
    this.state = 'idle';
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
    this._loading = false;
    this._seeking = false;
    this._seekDebounceTimer = 0;
    this._seekDebounceResolve = null;
    this._pendingTargetMs = null;
    this._waiters = new Set();
    this._seekWaiters = new Set();
    this._hlsAdapter = null;
    this._hlsLoadModule = null; // test injection for the dynamic `/vendor/hls.mjs` import
    this._hlsModule = null; // test injection for an already-loaded HLS module
    this._burnInIndex = null;
    this._subtitleTarget = null; // index last requested/negotiated (burn-in switch dedupe)
    this._forceTranscode = false;
    this._forceSoftware = false;
    this._preferences = { audioLanguage: null, subtitleLanguage: null, subtitleMode: null };
    this._qualityCap = 0;
    this._recoveryAttempts = createRecoveryAttempts();
    this._recoveryTimer = 0;
    this._videoErrorTimer = 0;
    this._pauseGuard = 0;
    this._seekTimeoutMs = SEEKED_TIMEOUT_MS;
    this._positionTouched = false;
    this._hiddenAtMs = 0;
    this._returnedFromHiddenAt = 0;
    this._deferredRecovery = null;
    this._needsReconnectOnPlay = false;
    this._sessionExpired = false;
    this._session = new PlaybackSession({
      itemId: this.itemId,
      onExpired: () => {
        this._sessionExpired = true;
        this._needsReconnectOnPlay = true;
      },
    });
    const initialDevice = getDevicePreferences();
    this._tracks = new TrackController(video, {
      onError: (index, message) => this._handleSubtitleTrackError(index, message),
      onLoading: (index, isLoading) => this._handleSubtitleLoading(index, isLoading),
      preferPlainSubtitles: !!initialDevice.preferPlainSubtitles,
      subtitlePosition: initialDevice.subtitlePosition || 'bottom',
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
    // A cap change during an in-flight negotiation (e.g. startup or a burn-in
    // switch) supersedes that request so the new cap is part of the recipe.
    if (!this.info || this.state === 'error' || this.state === 'ended' || this.state === 'idle') return;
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
    // Only a broken/expired source reconnects on Play; a normal pause/unpause
    // is just `video.play()` on the still-attached source.
    if (needsSourceReconnect(this)) {
      const resumeAt = recordedPositionMs(this);
      await this._negotiate({
        startPositionMs: resumeAt,
        audioIndex: this.selectedAudio,
        subtitleIndex: this._subtitleRequestValue(),
        play: true,
        reason: this._sessionExpired ? 'session-expired' : 'reconnect',
      });
      return;
    }
    if (this.video.readyState < 3 && this.state !== 'playing') this._setState('buffering');
    await attemptPlay(this);
  }

  /** Pure pause: `video.pause()` + intent + state only; never tears down or renegotiates. */
  pause() {
    if (this.destroyed || this.state === 'error') return;
    this.playIntent = false;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    this._syncLastPosition();
    if (this._loading) {
      // The source startup owns the transition; it settles to `paused` once
      // the startup resolves without play intent.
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

  /** Replay from the beginning on the same source/session (`seek(0)`), never a new session. */
  async replay() {
    if (this.destroyed || !this.info) return;
    this.completed = false;
    this.playIntent = true;
    await this.seek(0, { keepPlayIntent: true });
  }

  /**
   * Relative seek with optional debounce for rapid button/keyboard presses.
   * Accumulates against `_pendingTargetMs` so rapid ±10 s presses sum cleanly
   * and only commit one `video.currentTime` seek once the burst settles.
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
        this._seekDebounceResolve = resolve;
        this._seekDebounceTimer = setTimeout(() => {
          this._seekDebounceTimer = 0;
          this._seekDebounceResolve = null;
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

  /**
   * Seek to an absolute media position (ms) on the current source. Never
   * renegotiates PlaybackInfo — except while the initial source is still
   * loading, where the startup itself is the negotiation path.
   */
  async seek(targetMs, { keepPlayIntent = false } = {}) {
    if (this.destroyed || !this.info || this.state === 'error') return;
    const duration = this.getDurationMs();
    let target = Number(targetMs);
    if (!Number.isFinite(target)) return;
    target = clamp(Math.round(target), 0, duration > 0 ? duration : Math.max(0, Math.round(target)));

    this._clearSeekDebounce();
    this.completed = false;
    this._positionTouched = true;
    if (this.state === 'ended') {
      if (keepPlayIntent) {
        this.playIntent = true;
        this._setState('buffering');
      } else {
        this.playIntent = false;
        this._setState('paused');
      }
    }

    this._pendingTargetMs = target;
    this._lastPositionMs = target;
    this._emit('time', this._timePayload(target));

    // A seek while a source is still starting cannot safely share the in-flight
    // direct/native startup: cancel it and negotiate a fresh source at the
    // requested position instead.
    if (this._loading) {
      const epoch = this._nextSeekEpoch();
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

    const epoch = this._nextSeekEpoch();
    this._seeking = true;
    if (this.playIntent) this._setState('buffering');
    else if (this.state !== 'ended' && this.state !== 'error') this._setState('paused');
    await seekCurrentSource(this, target, epoch);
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
    const currentAudio =
      this.selectedAudio !== null && this.selectedAudio !== undefined ? Number(this.selectedAudio) : pickAudio(this.info || {});
    if (currentAudio !== null && targetIndex === currentAudio) return true;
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

  /**
   * Select a subtitle track by stream index, or `null` for Off.
   * Text/ASS tracks are switched in place by TrackController; burn-in tracks
   * (PGS/VobSub) change the server recipe, so selecting one, or leaving one,
   * renegotiates PlaybackInfo at the current position.
   */
  selectSubtitle(streamIndex) {
    if (this.destroyed) return this.selectedSubtitle;
    // Only `null` means Off; `undefined` is "not specified" (return current).
    if (streamIndex === undefined) return this.selectedSubtitle;
    let index = null;
    if (streamIndex !== null) {
      const parsed = Number(streamIndex);
      if (!Number.isFinite(parsed)) return this.selectedSubtitle;
      const track = this._subtitleTrack(parsed);
      if (!track) return this.selectedSubtitle;
      index = parsed;
    }
    const targetTrack = index === null ? null : this._subtitleTrack(index);
    const targetBurnIn = !!(targetTrack && targetTrack.requires_burn_in);
    const currentBurnIn = this._isBurnInSelected();
    const unchanged = index === null ? this.selectedSubtitle === null : Number(this.selectedSubtitle) === index;
    // Duplicate request for the already-active/requested selection is a no-op.
    // Anything else runs, including retrying a failed track and superseding an
    // in-flight burn-in switch (e.g. burn-in click immediately followed by Off).
    if (unchanged && targetBurnIn === currentBurnIn && this._subtitleTarget === index) return this.selectedSubtitle;
    // Re-selecting a previously failed track clears its error so the user can
    // retry; a transient subtitle failure is never a permanent lockout.
    if (index !== null) this._clearSubtitleError(index);
    this._subtitleTarget = index;
    this.selectedSubtitle = index;
    this._burnInIndex = targetBurnIn ? index : null;

    // A burn-in toggle changes the recipe (overlay transcode vs. direct play /
    // remux). A selection made while a PlaybackInfo request is already in
    // flight must renegotiate too, otherwise the in-flight response (which
    // carries the older subtitle index) would overwrite the user's newer pick.
    if (targetBurnIn || currentBurnIn || this._loading) {
      // TrackController renders nothing for burn-in; it only records the index.
      if (!this._loading && targetBurnIn && this._tracks && typeof this._tracks.select === 'function') {
        try {
          this._tracks.select(index);
        } catch {
          /* ignore */
        }
      }
      this._emit('tracks', this._tracksPayload());
      void this._renegotiateForSubtitle(index);
      return this.selectedSubtitle;
    }

    const selected = this._tracks && typeof this._tracks.select === 'function' ? this._tracks.select(index) : index;
    this.selectedSubtitle = selected === null || selected === undefined ? null : Number(selected);
    if (this.selectedSubtitle === null) this._burnInIndex = null;
    else this.syncSubtitles();
    this._emit('tracks', this._tracksPayload());
    return this.selectedSubtitle;
  }

  /** Synchronize the active subtitle renderer/track to the video's current time. */
  syncSubtitles() {
    if (this.destroyed) return false;
    return !!(this._tracks && typeof this._tracks.sync === 'function' && this._tracks.sync());
  }

  /** Retry after an error, resuming at the exact last known position. */
  async retry() {
    if (this.destroyed) return;
    const resumeAt = this.completed ? 0 : recordedPositionMs(this);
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
    return mediaPositionMs(this.video, { durationMs: this.getDurationMs() });
  }

  getDurationMs() {
    return mediaDurationMs(this.video, this.durationMs);
  }

  getBufferedEndMs() {
    return mediaBufferedEndMs(this.video, { durationMs: this.getDurationMs() });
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
      burnIn: this._burnInIndex,
    };
  }

  /** Flush final progress + stop the HLS session before leaving. Idempotent. */
  prepareExit() {
    if (this.exited) return;
    this.exited = true;
    this._clearRecoveryTimer();
    this._clearVideoErrorTimer();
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
    this._clearVideoErrorTimer();
    this._clearSeekDebounce();
    this._nextSeekEpoch();
    this._progress.destroy();
    this._session.destroy();
    this._teardownSource();
    if (this._tracks && typeof this._tracks.destroy === 'function') this._tracks.destroy();
    this._unbindVideo();
    if (typeof this._unbindVisibility === 'function') this._unbindVisibility();
    this._emit('destroyed', {});
  }

  // --- Negotiation & sources -------------------------------------------------

  _subtitleRequestValue() {
    return this.selectedSubtitle === null || this.selectedSubtitle === undefined ? -1 : Number(this.selectedSubtitle);
  }

  _subtitleTrack(index) {
    if (index === null || index === undefined) return null;
    const numeric = Number(index);
    if (!Number.isFinite(numeric)) return null;
    const tracks = this.info && Array.isArray(this.info.subtitle_tracks) ? this.info.subtitle_tracks : [];
    return tracks.find((track) => track && Number(track.index) === numeric) || null;
  }

  _isBurnInSelected() {
    const track = this._subtitleTrack(this.selectedSubtitle);
    return !!(track && track.requires_burn_in);
  }

  _clearSubtitleError(index) {
    const errors = this._tracks && this._tracks.errors;
    if (!errors) return;
    if (typeof errors.delete === 'function') {
      errors.delete(index);
      errors.delete(String(index));
    } else {
      delete errors[index];
      delete errors[String(index)];
    }
  }

  async _renegotiateForSubtitle(index) {
    if (this.destroyed || !this.info) return;
    await this._negotiate({
      startPositionMs: this.getPositionMs(),
      audioIndex: this.selectedAudio,
      subtitleIndex: index === null || index === undefined ? -1 : Number(index),
      play: this.playIntent,
      reason: 'subtitle',
    });
  }

  async _negotiate(options = {}) {
    await negotiateSource(this, options);
  }

  _pauseInternal() {
    this._pauseGuard = Date.now();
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
    this._clearVideoErrorTimer();
    // Destroy the hls.js instance before touching the media element so its
    // own detach/error handlers never fire for a source we already abandoned.
    const adapter = this._hlsAdapter;
    this._hlsAdapter = null;
    if (adapter) {
      try {
        adapter.destroy();
      } catch {
        /* ignore */
      }
    }
    this._pauseInternal();
    this._suppressVideoError = true;
    try {
      if (this.video.srcObject) this.video.srcObject = null;
    } catch {
      /* ignore */
    }
    try {
      if (typeof this.video.removeAttribute === 'function') this.video.removeAttribute('src');
      else this.video.src = '';
      if (typeof this.video.load === 'function') this.video.load();
    } catch {
      /* ignore */
    }
    this._suppressVideoError = false;
    this._deferredRecovery = null;
    this._needsReconnectOnPlay = false;
    this._sessionExpired = false;
    this._pendingTargetMs = null;
    if (this._tracks) {
      try {
        if (typeof this._tracks.setTimelineShift === 'function') this._tracks.setTimelineShift(0);
        if (typeof this._tracks.clear === 'function') this._tracks.clear();
      } catch {
        /* ignore */
      }
    }
  }

  _clearSeekDebounce() {
    if (this._seekDebounceTimer) {
      clearTimeout(this._seekDebounceTimer);
      this._seekDebounceTimer = 0;
    }
    // Superseded/aborted debounce bursts: settle the awaiting caller so no
    // promise stays pending forever (the newer target/seek owns the commit).
    const resolve = this._seekDebounceResolve;
    this._seekDebounceResolve = null;
    if (typeof resolve === 'function') resolve();
  }

  _clearRecoveryTimer() {
    if (this._recoveryTimer) {
      clearTimeout(this._recoveryTimer);
      this._recoveryTimer = 0;
    }
  }

  _clearVideoErrorTimer() {
    if (this._videoErrorTimer) clearVideoErrorTimer(this);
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
    if (this.destroyed || this.exited || this.state === 'error') return;
    // Capture the exact position before recovery tears the source down.
    const position = Number(this.getPositionMs());
    if (Number.isFinite(position) && position > 0) this._lastPositionMs = Math.round(position);
    handlePlaybackFailure(this, error);
  }

  _syncLastPosition() {
    const position = Number(this.getPositionMs());
    if (Number.isFinite(position) && position >= 0) this._lastPositionMs = Math.round(position);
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
    if (overridePositionMs === undefined && !this._isSeekingOrLoading()) this._syncLastPosition();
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
    const errors = this._tracks && this._tracks.errors;
    const loading = this._tracks && this._tracks.loading;
    const subtitleErrors = errors instanceof Map ? Object.fromEntries(errors) : errors && typeof errors === 'object' ? { ...errors } : {};
    const subtitleLoading = loading && typeof loading[Symbol.iterator] === 'function' ? [...loading] : [];
    return {
      audioStreams: Array.isArray(info.audio_streams) ? info.audio_streams : [],
      subtitleTracks: Array.isArray(info.subtitle_tracks) ? info.subtitle_tracks : [],
      selectedAudio: this.selectedAudio,
      selectedSubtitle: this.selectedSubtitle,
      subtitleErrors,
      subtitleLoading,
      switching: !!extra.switching,
    };
  }

  _handleSubtitleLoading() {
    if (this.destroyed) return;
    this._emit('tracks', this._tracksPayload());
  }

  _handleSubtitleTrackError(index, message) {
    if (this.destroyed) return;
    if (this.selectedSubtitle !== null && Number(this.selectedSubtitle) === Number(index)) {
      this.selectedSubtitle = null;
      this._burnInIndex = null;
      this._subtitleTarget = null;
      if (this._tracks && typeof this._tracks.select === 'function') {
        try {
          this._tracks.select(null);
        } catch {
          /* ignore */
        }
      }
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
