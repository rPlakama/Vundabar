// Vundabar Web Shell — media-element waiters & source startup helpers for PlaybackEngine.
//
// Encapsulates abortable event waiters (`loadedmetadata`, `seeked`, `canplay`)
// and the three source modes: Direct Play (`video.src = direct_url`), native
// HLS (`master_url` + manual seek after `loadedmetadata`) and hls.js VOD HLS
// (`hls_adapter.js`). All three share the exact same seek path:
// `video.currentTime = targetMs / 1000`.
//
// A seek that takes longer than `SEEKED_TIMEOUT_MS` (the server can hold a
// segment request while FFmpeg warms up) does NOT fail or clear the play
// intent: the pending position lock is released and playback stays in
// `buffering` until data arrives (`playing`/`canplay`/`timeupdate` resume).

import { HlsJsAdapter, abortError, isAbortName } from './hls_adapter.js';
import { playbackError } from './player_recovery.js';

export const CANPLAY_FALLBACK_MS = 3500;
export const SEEKED_TIMEOUT_MS = 20_000;
export const LOAD_START_TIMEOUT_MS = 30_000;

export function mediaErrorFromVideo(video) {
  const mediaError = video && video.error;
  const kind = mediaError && mediaError.code === 2 ? 'network' : mediaError && mediaError.code === 1 ? 'abort' : 'media';
  const messages = {
    1: 'Playback was aborted.',
    2: 'A network error interrupted playback.',
    3: 'This video could not be decoded by your browser.',
    4: 'This video format or stream is not supported by your browser.',
  };
  const message = (mediaError && messages[mediaError.code]) || 'Playback failed.';
  const error = playbackError(kind, message);
  error.name = 'MediaError';
  error.mediaCode = mediaError ? mediaError.code : 0;
  return error;
}

export function cancelWaiters(registry) {
  const pending = [...registry];
  registry.clear();
  for (const cancel of pending) {
    try {
      cancel();
    } catch {
      /* ignore */
    }
  }
}

export function waitForMediaEvent(target, eventName, registry, isStale, { timeoutMs = 0, errorFactory, rejectOnTimeout = false } = {}) {
  return new Promise((resolve, reject) => {
    let settled = false;
    let timer = 0;
    const cleanup = () => {
      clearTimeout(timer);
      target.removeEventListener(eventName, onEvent);
      target.removeEventListener('error', onError);
      registry.delete(cancel);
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
      reject(typeof errorFactory === 'function' ? errorFactory() : new Error('The media element failed to load.'));
    };
    const cancel = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(abortError());
    };
    target.addEventListener(eventName, onEvent);
    target.addEventListener('error', onError);
    registry.add(cancel);
    if (timeoutMs > 0) {
      timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        cleanup();
        if (rejectOnTimeout) {
          reject(typeof errorFactory === 'function' ? errorFactory() : playbackError('timeout', 'The media took too long to load.'));
        } else {
          resolve();
        }
      }, timeoutMs);
    }
    if (isStale()) cancel();
  });
}

export function waitForCanPlay(video, registry, isStale, timeoutMs = CANPLAY_FALLBACK_MS, { ignoreError = false } = {}) {
  if (video.readyState >= 3) return Promise.resolve();
  return new Promise((resolve, reject) => {
    let settled = false;
    let timer = 0;
    const cleanup = () => {
      clearTimeout(timer);
      video.removeEventListener('canplay', done);
      video.removeEventListener('canplaythrough', done);
      video.removeEventListener('playing', done);
      video.removeEventListener('loadeddata', onLoadedData);
      video.removeEventListener('error', onError);
      registry.delete(cancel);
    };
    const done = () => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve();
    };
    const onLoadedData = () => {
      if (video.readyState >= 3) done();
    };
    const onError = () => {
      if (settled) return;
      // For hls.js the adapter/media-error recovery path owns `video.error`
      // (it may call `recoverMediaError()` and clear it); never pre-empt it
      // with a terminal media failure from a startup waiter.
      if (ignoreError) return;
      settled = true;
      cleanup();
      reject(mediaErrorFromVideo(video));
    };
    const cancel = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(abortError());
    };
    video.addEventListener('canplay', done);
    video.addEventListener('canplaythrough', done);
    video.addEventListener('playing', done);
    video.addEventListener('loadeddata', onLoadedData);
    video.addEventListener('error', onError);
    registry.add(cancel);
    timer = setTimeout(done, timeoutMs);
    if (isStale()) cancel();
  });
}

/** Wait for `seeked`, timing out as `{ ok: false, timedOut: true }` instead of failing. */
function createSeekWaiter(video, registry, isStale, timeoutMs, { ignoreError = false } = {}) {
  let cancelFn = null;
  const promise = new Promise((resolve, reject) => {
    let settled = false;
    let timer = 0;
    const cleanup = () => {
      clearTimeout(timer);
      video.removeEventListener('seeked', onSeeked);
      video.removeEventListener('error', onError);
      registry.delete(cancel);
    };
    const onSeeked = () => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve({ ok: true, timedOut: false });
    };
    const onError = () => {
      if (settled) return;
      // hls.js media-error recovery can reset the element and still complete
      // the seek; let the adapter/fallback path decide instead of failing here.
      if (ignoreError) return;
      settled = true;
      cleanup();
      reject(mediaErrorFromVideo(video));
    };
    const cancel = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(abortError());
    };
    cancelFn = cancel;
    video.addEventListener('seeked', onSeeked);
    video.addEventListener('error', onError);
    registry.add(cancel);
    if (isStale()) {
      cancel();
      return;
    }
    timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve({ ok: false, timedOut: true });
    }, timeoutMs);
  });
  return {
    promise,
    cancel: () => {
      if (cancelFn) cancelFn();
    },
  };
}

/**
 * Set `video.currentTime = targetSec` and wait for `seeked` when the element
 * actually enters the seeking state. Resolves `{ ok, timedOut }`; rejects with
 * `AbortError` when superseded/cancelled and with `mediaErrorFromVideo` on a
 * media element error.
 */
export async function seekVideoElement(video, targetSec, registry, isStale, { timeoutMs = SEEKED_TIMEOUT_MS, ignoreError = false } = {}) {
  if (isStale()) throw abortError();
  const target = Number.isFinite(targetSec) && targetSec > 0 ? targetSec : 0;
  const current = Number.isFinite(video.currentTime) ? video.currentTime : 0;
  if (Math.abs(current - target) <= 0.02 && !video.seeking) return { ok: true, timedOut: false };
  const waiter = createSeekWaiter(video, registry, isStale, timeoutMs, { ignoreError });
  try {
    video.currentTime = target;
  } catch {
    waiter.cancel();
    try {
      await waiter.promise;
    } catch {
      /* expected abort */
    }
    return { ok: false, timedOut: false };
  }
  if (!video.seeking && !isStale()) {
    // Position was applied without entering `seeking` (already there, or the
    // media element has no metadata yet): resolve and drop the waiter.
    waiter.cancel();
    try {
      await waiter.promise;
    } catch {
      /* expected abort */
    }
    return { ok: true, timedOut: false };
  }
  return waiter.promise;
}

function sourceStale(engine, token, epoch) {
  return () => engine._isStale(token) || engine._isSeekStale(epoch);
}

export async function startDirectSource(engine, startMs, token, epoch) {
  const video = engine.video;
  const info = engine.info || {};
  if (!info.direct_url) throw playbackError('network', 'No direct stream URL was returned.');
  const isStale = sourceStale(engine, token, epoch);
  engine._suppressVideoError = true;
  video.src = info.direct_url;
  engine._suppressVideoError = false;
  try {
    video.load();
  } catch {
    /* ignore */
  }
  await waitForMediaEvent(video, 'loadedmetadata', engine._waiters, () => engine._isStale(token), {
    timeoutMs: LOAD_START_TIMEOUT_MS,
    rejectOnTimeout: true,
    errorFactory: () => playbackError('timeout', 'This video is taking too long to start.'),
  });
  if (isStale()) return;
  if (startMs > 0) {
    const outcome = await seekVideoElement(video, startMs / 1000, engine._seekWaiters, isStale, {
      timeoutMs: engine._seekTimeoutMs || SEEKED_TIMEOUT_MS,
    });
    if (isStale()) return;
    if (!outcome || !outcome.ok) engine._pendingTargetMs = null;
  }
  await waitForCanPlay(video, engine._seekWaiters, isStale);
}

export async function startNativeHlsSource(engine, startMs, token, epoch) {
  const video = engine.video;
  const info = engine.info || {};
  const url = (info.hls && info.hls.master_url) || info.hls_url;
  if (!url) throw playbackError('network', 'No HLS stream URL was returned.');
  const isStale = sourceStale(engine, token, epoch);
  engine._suppressVideoError = true;
  video.src = url;
  engine._suppressVideoError = false;
  try {
    video.load();
  } catch {
    /* ignore */
  }
  await waitForMediaEvent(video, 'loadedmetadata', engine._waiters, () => engine._isStale(token), {
    timeoutMs: LOAD_START_TIMEOUT_MS,
    rejectOnTimeout: true,
    errorFactory: () => playbackError('timeout', 'This stream is taking too long to start.'),
  });
  if (isStale()) return;
  if (startMs > 0) {
    const outcome = await seekVideoElement(video, startMs / 1000, engine._seekWaiters, isStale, {
      timeoutMs: engine._seekTimeoutMs || SEEKED_TIMEOUT_MS,
    });
    if (isStale()) return;
    if (!outcome || !outcome.ok) engine._pendingTargetMs = null;
  }
  await waitForCanPlay(video, engine._seekWaiters, isStale);
}

export async function startHlsJsSource(engine, startMs, token, epoch) {
  const info = engine.info || {};
  const hlsInfo = info.hls || {};
  const playlistUrl = hlsInfo.playlist_url || info.hls_url;
  if (!playlistUrl) throw playbackError('network', 'No HLS playlist URL was returned.');
  const isStale = sourceStale(engine, token, epoch);
  const adapter = new HlsJsAdapter({
    video: engine.video,
    loadModule: engine._hlsLoadModule,
    hlsModule: engine._hlsModule,
    onTimelineShift: (shiftMs) => {
      if (engine.destroyed || engine._isStale(token)) return;
      if (engine._hlsAdapter !== adapter) return;
      if (engine._tracks && typeof engine._tracks.setTimelineShift === 'function') {
        engine._tracks.setTimelineShift(shiftMs);
      }
    },
    onError: (error) => {
      if (engine.destroyed || engine._isStale(token)) return;
      if (engine._hlsAdapter !== adapter) return;
      engine._fail(error);
    },
  });
  engine._hlsAdapter = adapter;
  try {
    // hls.js picks the fragment containing `startPosition` and seeks the media
    // element there after the first segment is appended; the engine keeps the
    // pending target lock until `seeked`/`playing` confirms the position.
    await adapter.load(playlistUrl, Math.max(0, startMs / 1000));
  } catch (error) {
    if (engine._hlsAdapter === adapter) engine._hlsAdapter = null;
    try {
      adapter.destroy();
    } catch {
      /* ignore */
    }
    throw error;
  }
  if (isStale()) return;
  // A media element error during hls.js startup is handled by the adapter
  // (`recoverMediaError()` once) or the video-error fallback timer; do not
  // pre-empt that recovery with a terminal startup failure.
  await waitForCanPlay(engine.video, engine._seekWaiters, isStale, CANPLAY_FALLBACK_MS, { ignoreError: true });
}

/**
 * Start/resume playback on the currently attached source. Only called when
 * `playIntent` is true; an autoplay rejection (`NotAllowedError`) or aborted
 * `play()` settles back to `paused` without touching the source or position.
 */
export async function attemptPlay(engine) {
  if (engine.destroyed) return;
  if (!engine.playIntent) {
    engine._pauseInternal();
    if (engine.state === 'loading' || engine.state === 'buffering' || engine.state === 'playing') engine._setState('paused');
    return;
  }
  const token = engine._token;
  const epoch = engine._seekEpoch;
  try {
    await engine.video.play();
    if (engine.destroyed || token !== engine._token || epoch !== engine._seekEpoch) return;
    if (!engine.playIntent) {
      engine._pauseInternal();
      if (engine.state !== 'ended' && engine.state !== 'error') engine._setState('paused');
      return;
    }
    if (engine._isSeekingOrLoading()) return;
    const pending = engine._pendingTargetMs !== null && engine._pendingTargetMs !== undefined;
    if (!pending && !engine.video.seeking && engine.video.readyState >= 3 && !engine.video.paused) {
      engine._setState('playing');
    } else if (!engine.video.paused) {
      // Still seeking to the resume target or waiting for the first frames.
      engine._setState('buffering');
    }
  } catch (error) {
    if (engine.destroyed || token !== engine._token || epoch !== engine._seekEpoch) return;
    if (isAbortName(error)) {
      // Pause during the brief window where startup completed but the media
      // element's play() promise was still pending: settle to paused.
      if (!engine.playIntent && !engine._loading && !engine._seeking && engine.state !== 'ended' && engine.state !== 'error') {
        engine._setState('paused');
      }
      return;
    }
    // A concurrent failure/recovery or seek owns the state transition; do not
    // clear the play intent it will resume with.
    if (engine._recoveryTimer || engine._loading || engine._seeking || engine.state === 'error') return;
    if (error && error.name === 'NotSupportedError') {
      // A decode/source failure: the media `error` event or the hls.js adapter
      // owns recovery (and preserves play intent across transcode escalation).
      return;
    }
    // e.g. `NotAllowedError` autoplay policy rejection: stay paused, clear intent.
    engine.playIntent = false;
    if (engine.state !== 'error' && engine.state !== 'ended') engine._setState('paused');
  }
}

/**
 * Commit an explicit seek on the current source: set `video.currentTime` and
 * settle the seek state machine once `seeked` fires (or after the timeout).
 * Never renegotiates PlaybackInfo.
 */
export async function seekCurrentSource(engine, targetMs, epoch) {
  const video = engine.video;
  let outcome;
  try {
    outcome = await seekVideoElement(video, Math.max(0, targetMs) / 1000, engine._seekWaiters, () => engine._isSeekStale(epoch), {
      timeoutMs: engine._seekTimeoutMs || SEEKED_TIMEOUT_MS,
      ignoreError: engine.mode === 'hls-js',
    });
  } catch (error) {
    if (engine.destroyed || engine._isSeekStale(epoch) || isAbortName(error)) return;
    engine._seeking = false;
    engine._fail(error);
    return;
  }
  if (engine.destroyed || engine._isSeekStale(epoch)) return;
  engine._seeking = false;
  engine._pendingTargetMs = null;
  engine._syncLastPosition?.();
  engine._emit('time', engine._timePayload());
  if (!outcome || !outcome.ok) {
    // Timed out (server still warming up the target segment) or the position
    // could not be applied: keep the play intent and stay buffering until
    // `playing`/`canplay`/`timeupdate` confirm data arrived.
    if (engine.playIntent) {
      if (engine.state !== 'buffering') engine._setState('buffering');
    } else if (engine.state !== 'ended' && engine.state !== 'error') {
      engine._setState('paused');
    }
    return;
  }
  engine._emit('buffer', engine._bufferPayload());
  engine._progress.schedule();
  if (engine.playIntent) {
    if (!video.paused && video.readyState >= 3) engine._setState('playing');
    else if (engine.state !== 'playing') engine._setState('buffering');
    await attemptPlay(engine);
  } else if (engine.state !== 'ended' && engine.state !== 'error') {
    engine._setState('paused');
  }
}
