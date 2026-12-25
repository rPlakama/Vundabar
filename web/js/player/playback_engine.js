// Vundabar Web Shell — adaptive playback engine for `/watch/play/:id`.
//
// Negotiates `POST /watch/items/:id/playback-info` and drives one
// `<video id="video-el">` (never native `controls`): `tier=direct_play` → native
// `<video src=direct_url>`; HLS tiers → native HLS when available, else the MSE
// fMP4 loader in `hls_mse.js`. HLS sessions start at `start_position_ms`
// (playlist rebased near 0), so the engine tracks `baseMs` and reports absolute
// positions; seeks outside the buffer renegotiate a fresh session at the target.
//
// Sibling modules: `hls_mse.js` (MSE), `player_progress.js` (progress sync,
// beacons, offline queue), `player_tracks.js` (subtitle tracks + fonts),
// `player_video_events.js` (media-element event bridge).
//
// Events (`onEvent(type, payload)`): 'loading' | 'meta' {info, mode, baseMs} |
// 'tracks' | 'state' {state} | 'time' {positionMs, durationMs, bufferedMs,
// bufferedAheadMs} | 'buffer' | 'volume' | 'rate' | 'ended' | 'error' {message} |
// 'destroyed'. States: idle | loading | paused | playing | buffering | ended | error.

import { getPlaybackInfo as getPlaybackInfoFor, stopSession as stopPlaybackSession } from '../spaces/watch/api_watch.js';
import { ProgressSync } from './player_progress.js';
import { TrackController } from './player_tracks.js';
import { MseLoader, abortError, isAbortName } from './hls_mse.js';
import { bindVideoEvents } from './player_video_events.js';

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function probeSupportedVideoCodecs(video) {
  const mse = typeof window !== 'undefined' ? window.MediaSource || window.ManagedMediaSource : null;
  const check = (mime) => Boolean((mse && typeof mse.isTypeSupported === 'function' && mse.isTypeSupported(mime)) || (video && typeof video.canPlayType === 'function' && video.canPlayType(mime) === 'probably'));
  const out = ['h264'];
  if (check('video/mp4; codecs="hvc1.1.6.L93.B0"')) out.push('hevc');
  if (check('video/mp4; codecs="hvc1.2.4.L150.B0"')) out.push('hevc_main10');
  if (check('video/mp4; codecs="vp09.00.10.08"')) out.push('vp9');
  if (check('video/mp4; codecs="av01.0.04M.08"')) out.push('av1');
  return out;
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
    this._waiters = new Set();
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
    this.playIntent = !!play;
    this._lastPositionMs = Math.max(0, Math.round(Number(startPositionMs) || 0));
    this._setState('loading');
    this._emit('loading', { reason: 'init' });
    try {
      const request = {
        start_position_ms: this._lastPositionMs,
        supported_video_codecs: this._supportedVideoCodecs,
      };
      if (this._forcedTranscode) request.force_transcode = true;
      const info = await getPlaybackInfoFor(this.itemId, request);
      if (this.destroyed) return;
      await this._applyInfo(info, { startPositionMs: this._lastPositionMs, play: !!play });
    } catch (error) {
      if (this.destroyed) return;
      this._fail(error);
    }
  }

  /** Attempt to play; replays from 0 when ended. Autoplay rejection stays paused. */
  async play() {
    if (this.destroyed || this.state === 'error' || !this.info) return;
    if (this.completed || this.state === 'ended') {
      await this.replay();
      return;
    }
    this.playIntent = true;
    if (this.state === 'loading') return;
    try {
      await this.video.play();
      if (this.state !== 'playing' && !this.video.paused) this._setState('playing');
    } catch (error) {
      if (isAbortName(error)) return;
      this.playIntent = false;
      if (this.state !== 'error') this._setState('paused');
    }
  }

  pause() {
    this.playIntent = false;
    if (this.state === 'loading' || this.state === 'error') return;
    try {
      this.video.pause();
    } catch {
      /* ignore */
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
    if (this.playIntent && (this.state === 'playing' || this.state === 'buffering')) {
      this.pause();
      return;
    }
    if (!this.video.paused && this.state !== 'loading' && this.state !== 'paused') {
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
    this._lastPositionMs = 0;
    if (this.mode === 'direct') {
      try {
        this.video.currentTime = 0;
      } catch {
        /* ignore */
      }
      this._emit('time', this._timePayload(0));
      await this._tryPlay();
      return;
    }
    if (this.baseMs === 0 && this._isBufferedRelative(0.05)) {
      try {
        this.video.currentTime = 0;
      } catch {
        /* ignore */
      }
      this._emit('time', this._timePayload(0));
      await this._tryPlay();
      return;
    }
    await this._negotiate({
      startPositionMs: 0,
      audioIndex: this.selectedAudio,
      subtitleIndex: this._subtitleRequestValue(),
      play: true,
      reason: 'replay',
    });
  }

  /** Seek to an absolute media position (ms). HLS seeks outside the buffer renegotiate. */
  async seek(targetMs) {
    if (this.destroyed || !this.info || this.state === 'error') return;
    const duration = this.getDurationMs();
    let target = Number(targetMs);
    if (!Number.isFinite(target)) return;
    target = clamp(Math.round(target), 0, duration > 0 ? duration : Math.max(0, Math.round(target)));
    this.completed = false;
    if (this.state === 'ended') {
      this.playIntent = false;
      this._setState('paused');
    }
    this._lastPositionMs = target;

    if (this.mode === 'direct') {
      try {
        this.video.currentTime = target / 1000;
      } catch {
        return;
      }
      this._emit('time', this._timePayload(target));
      if (this.playIntent && this.video.paused) await this._tryPlay();
      this._progress.schedule();
      return;
    }

    const relativeMs = target - this.baseMs;
    const remainingMs = duration > 0 ? duration - this.baseMs : 0;
    const canUseSession = relativeMs >= 0 && (remainingMs <= 0 || relativeMs <= remainingMs - 120);
    const buffered = this.mode === 'hls-native' ? true : this._isBufferedRelative(relativeMs / 1000);
    if (canUseSession && buffered) {
      try {
        this.video.currentTime = relativeMs / 1000;
      } catch {
        /* ignore */
      }
      this._emit('time', this._timePayload(target));
      if (this.playIntent && this.video.paused) await this._tryPlay();
      this._progress.schedule();
      return;
    }

    // Outside the buffered window (or before baseMs): restart the session at the target.
    // Keep at least ~400 ms of media after a session restart so a seek near the
    // end (e.g. "Skip Credits" -> end_ms == duration) still finishes cleanly
    // instead of restarting at 0 on short items.
    const startAt = duration > 0 ? Math.max(0, Math.min(target, Math.max(0, duration - 400))) : target;
    const play = this.playIntent || this.state === 'playing' || this.state === 'buffering';
    await this._negotiate({
      startPositionMs: startAt,
      audioIndex: this.selectedAudio,
      subtitleIndex: this._subtitleRequestValue(),
      play,
      reason: 'seek',
    });
  }

  seekBy(deltaMs) {
    return this.seek(this.getPositionMs() + (Number(deltaMs) || 0));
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
    const wasPlaying = this.playIntent || this.state === 'playing' || this.state === 'buffering';
    await this._negotiate({
      startPositionMs: positionMs,
      audioIndex: targetIndex,
      subtitleIndex: this._subtitleRequestValue(),
      play: wasPlaying,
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
    const relative = Number.isFinite(this.video.currentTime) ? this.video.currentTime * 1000 : 0;
    const duration = this.getDurationMs();
    const position = this.baseMs + relative;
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
      for (let i = 0; i < ranges.length; i += 1) end = Math.max(end, ranges.end(i));
    } catch {
      /* ignore */
    }
    const absolute = this.baseMs + end * 1000;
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

  /**
   * Flush final progress + stop the HLS session before leaving. Idempotent.
   * Safe from the Back handler, `pagehide`, and `destroy`.
   */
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
    this._progress.destroy();
    this._teardownSource();
    this._tracks.destroy();
    this._unbindVideo();
    this._emit('destroyed', {});
  }

  // --- Negotiation & sources -------------------------------------------------

  _subtitleRequestValue() {
    return this.selectedSubtitle === null || this.selectedSubtitle === undefined ? -1 : Number(this.selectedSubtitle);
  }

  async _negotiate({ startPositionMs = 0, audioIndex, subtitleIndex, play = true, reason = 'switch' } = {}) {
    if (this.destroyed) return;
    const oldSession = this.sessionId;
    this._emit('loading', { reason });
    this._setState('loading');
    this._emit('tracks', this._tracksPayload({ switching: true }));
    try {
      const request = {
        start_position_ms: Math.max(0, Math.round(Number(startPositionMs) || 0)),
        supported_video_codecs: this._supportedVideoCodecs,
      };
      if (this._forcedTranscode) request.force_transcode = true;
      if (audioIndex !== undefined && audioIndex !== null) request.audio_stream_index = Number(audioIndex);
      if (subtitleIndex !== undefined && subtitleIndex !== null) request.subtitle_stream_index = Number(subtitleIndex);
      const info = await getPlaybackInfoFor(this.itemId, request);
      if (this.destroyed) return;
      await this._applyInfo(info, { startPositionMs: request.start_position_ms, play: !!play, oldSession });
    } catch (error) {
      if (this.destroyed) return;
      this._fail(error);
    }
  }

  async _applyInfo(info, { startPositionMs = 0, play = true, oldSession = null } = {}) {
    this.info = info;
    this.durationMs = Number(info.duration_ms) > 0 ? Number(info.duration_ms) : 0;
    this.subtitleTracks = Array.isArray(info.subtitle_tracks) ? info.subtitle_tracks : [];
    this.selectedAudio = this._pickAudio(info);
    const rawSub = info.selected_subtitle_index;
    this.selectedSubtitle = rawSub === null || rawSub === undefined || Number(rawSub) < 0 ? null : Number(rawSub);
    this.error = null;
    this.completed = false;
    this.playIntent = !!play;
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

    const newSession = (info.hls && info.hls.session_id) || info.session_id || null;
    this.sessionId = newSession;
    if (oldSession && oldSession !== newSession) void stopPlaybackSession(oldSession);

    this._teardownSource();
    this._tracks.setTracks(this.subtitleTracks, this.selectedSubtitle);
    this._emit('meta', { info, mode, baseMs: this.baseMs });
    this._emit('tracks', this._tracksPayload());
    this._emit('time', this._timePayload(this.baseMs));
    await this._startSource(startMs);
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

  async _startSource(startMs) {
    const token = this._token;
    try {
      if (this.mode === 'direct') await this._startDirect(startMs, token);
      else if (this.mode === 'hls-native') await this._startNativeHls(token);
      else await this._startMse(token);
      if (this._isStale(token)) return;
      if (this.playIntent) void this._tryPlay();
      else this._setState('paused');
    } catch (error) {
      if (this._isAborted(token, error)) return;
      this._fail(error);
    }
  }

  async _startDirect(startMs, token) {
    const video = this.video;
    if (!this.info.direct_url) throw new Error('No direct stream URL was returned.');
    this._suppressVideoError = true;
    video.src = this.info.direct_url;
    this._suppressVideoError = false;
    try {
      video.load();
    } catch {
      /* ignore */
    }
    await this._waitFor(video, 'loadedmetadata', token);
    if (this._isStale(token)) return;
    if (startMs > 0) {
      try {
        video.currentTime = startMs / 1000;
      } catch {
        /* ignore */
      }
    }
    this._tracks.select(this.selectedSubtitle);
    this._emit('time', this._timePayload(startMs));
  }

  async _startNativeHls(token) {
    const video = this.video;
    const url = (this.info.hls && this.info.hls.master_url) || this.info.hls_url;
    if (!url) throw new Error('No HLS stream URL was returned.');
    this._suppressVideoError = true;
    video.src = url;
    this._suppressVideoError = false;
    try {
      video.load();
    } catch {
      /* ignore */
    }
    await this._waitFor(video, 'loadedmetadata', token);
    if (this._isStale(token)) return;
    // Native HLS sessions are rebased at `startMs` too: relative 0 == baseMs.
    this._tracks.select(this.selectedSubtitle);
    this._emit('time', this._timePayload(this.baseMs));
  }

  async _startMse(token) {
    const hls = this.info.hls || {};
    const playlistUrl = hls.playlist_url || this.info.hls_url;
    if (!playlistUrl) throw new Error('No HLS playlist URL was returned.');
    const loader = new MseLoader({
      video: this.video,
      playlistUrl,
      codecs: hls.codecs || '',
      segmentFormat: hls.segment_format || 'fmp4',
      baseMs: this.baseMs,
      getPositionMs: () => this.getPositionMs(),
      isPlaying: () => this.state === 'playing',
      onBuffer: () => {
        if (!this._isStale(token)) this._emit('buffer', this._bufferPayload());
      },
      onError: (error) => {
        if (!this._isStale(token)) this._fail(error);
      },
    });
    this._mseLoader = loader;
    try {
      await loader.start();
    } catch (error) {
      if (this._mseLoader === loader) this._mseLoader = null;
      throw error;
    }
    if (this._isStale(token)) return;
    this._mseUsesBlob = !!loader.usesBlob;
    this._tracks.select(this.selectedSubtitle);
  }

  // --- Media element callbacks (invoked by player_video_events.js) -----------

  _onEnded() {
    this.completed = true;
    this.playIntent = false;
    this._setState('ended');
    this._emit('time', this._timePayload(this.getDurationMs()));
    this._emit('ended', {});
    void this._progress.flush({ positionMs: 0, watched: true, force: true });
  }

  async _tryPlay() {
    try {
      await this.video.play();
      this.playIntent = true;
      if (this.state !== 'playing' && !this.video.paused) this._setState('playing');
    } catch (error) {
      if (isAbortName(error)) return;
      // Autoplay rejection (NotAllowedError) before a user gesture is expected: stay paused.
      this.playIntent = false;
      if (this.state !== 'error') this._setState('paused');
    }
  }

  // --- Teardown / errors ------------------------------------------------------

  _teardownSource() {
    this._token += 1;
    this._cancelWaiters();
    try {
      if (this._mseLoader) this._mseLoader.stop();
    } catch {
      /* ignore */
    }
    this._mseLoader = null;
    this._mseUsesBlob = false;
    this._internalPause = true;
    try {
      this.video.pause();
    } catch {
      /* ignore */
    }
    this._internalPause = false;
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

  _waitFor(target, eventName, token) {
    return new Promise((resolve, reject) => {
      let settled = false;
      const cleanup = () => {
        target.removeEventListener(eventName, onEvent);
        target.removeEventListener('error', onError);
        this._waiters.delete(cancel);
      };
      const onEvent = (event) => {
        if (settled) return;
        settled = true;
        cleanup();
        resolve(event);
      };
      const onError = () => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(new Error('The media element failed to load.'));
      };
      const cancel = () => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(abortError());
      };
      target.addEventListener(eventName, onEvent);
      target.addEventListener('error', onError);
      this._waiters.add(cancel);
      if (token !== undefined && token !== this._token) cancel();
    });
  }

  _cancelWaiters() {
    const pending = [...this._waiters];
    this._waiters.clear();
    for (const cancel of pending) {
      try {
        cancel();
      } catch {
        /* ignore */
      }
    }
  }

  _mediaError() {
    const mediaError = this.video.error;
    const messages = {
      1: 'Playback was aborted.',
      2: 'A network error interrupted playback.',
      3: 'This video could not be decoded by your browser.',
      4: 'This video format or stream is not supported by your browser.',
    };
    const message = (mediaError && messages[mediaError.code]) || 'Playback failed.';
    const error = new Error(message);
    error.name = 'MediaError';
    return error;
  }

  _fail(error) {
    if (this.destroyed) return;
    const tier = this.info && this.info.tier;
    const canFallback =
      !this._forcedTranscode &&
      tier &&
      tier !== 'hw_transcode' &&
      tier !== 'sw_transcode';
    if (canFallback) {
      this._forcedTranscode = true;
      void this._negotiate({
        startPositionMs: this.getPositionMs() || this._lastPositionMs || 0,
        audioIndex: this.selectedAudio,
        subtitleIndex: this._subtitleRequestValue(),
        play: this.playIntent,
        reason: 'transcode-fallback',
      });
      return;
    }
    const message = error && error.message ? String(error.message) : 'Playback failed.';
    this.playIntent = false;
    this.error = { message, status: (error && error.status) || 0 };
    this._setState('error');
    this._emit('error', { message, status: this.error.status });
  }

  // --- Helpers -----------------------------------------------------------------

  _isStale(token) {
    return this.destroyed || token !== this._token;
  }

  _isAborted(token, error) {
    return this._isStale(token) || isAbortName(error);
  }

  _isBufferedRelative(seconds) {
    try {
      const ranges = this.video.buffered;
      for (let i = 0; i < ranges.length; i += 1) {
        if (seconds >= ranges.start(i) + 0.05 && seconds <= ranges.end(i) - 0.2) return true;
      }
    } catch {
      /* ignore */
    }
    return false;
  }

  _setState(state) {
    if (this.state === state) return;
    this.state = state;
    this._emit('state', { state });
  }

  _timePayload(overridePositionMs) {
    const durationMs = this.getDurationMs();
    let positionMs = overridePositionMs === undefined ? this.getPositionMs() : Number(overridePositionMs);
    if (!Number.isFinite(positionMs)) positionMs = 0;
    if (durationMs > 0) positionMs = clamp(positionMs, 0, durationMs);
    if (overridePositionMs === undefined) this._lastPositionMs = positionMs;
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
