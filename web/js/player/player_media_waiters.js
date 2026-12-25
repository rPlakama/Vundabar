// Vundabar Web Shell — media-element waiters & source startup helpers for PlaybackEngine.
//
// Encapsulates abortable event waiters (`loadedmetadata`, `seeked`, `canplay`),
// and deterministic startup for Direct Play, Native HLS, and MSE fMP4 streams
// so `playback_engine.js` stays compact and focused on the seek/buffering state
// machine. Codec probing lives in `player_capabilities.js`.

import { MseLoader, abortError, isAbortName } from './hls_mse.js';
import { playbackError } from './player_recovery.js';

export const CANPLAY_FALLBACK_MS = 3500;
export const SEEKED_TIMEOUT_MS = 5000;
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

export function waitForCanPlay(video, registry, isStale, timeoutMs = CANPLAY_FALLBACK_MS) {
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

export async function startDirectSource(engine, startMs, token, epoch) {
  const video = engine.video;
  if (!engine.info.direct_url) throw new Error('No direct stream URL was returned.');
  engine._suppressVideoError = true;
  video.src = engine.info.direct_url;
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
  if (engine._isStale(token) || engine._isSeekStale(epoch)) return;

  if (startMs > 0) {
    const targetSec = startMs / 1000;
    const seeked = waitForMediaEvent(
      video,
      'seeked',
      engine._seekWaiters,
      () => engine._isSeekStale(epoch),
      { timeoutMs: SEEKED_TIMEOUT_MS, errorFactory: () => mediaErrorFromVideo(video) },
    );
    try {
      video.currentTime = targetSec;
    } catch {
      cancelWaiters(engine._seekWaiters);
    }
    if (video.seeking) await seeked;
    else cancelWaiters(engine._seekWaiters);
    if (engine._isStale(token) || engine._isSeekStale(epoch)) return;
  }

  await waitForCanPlay(video, engine._seekWaiters, () => engine._isSeekStale(epoch));
}

export async function startNativeHlsSource(engine, token, epoch) {
  const video = engine.video;
  const url = (engine.info.hls && engine.info.hls.master_url) || engine.info.hls_url;
  if (!url) throw new Error('No HLS stream URL was returned.');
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
  if (engine._isStale(token) || engine._isSeekStale(epoch)) return;
  await waitForCanPlay(video, engine._seekWaiters, () => engine._isSeekStale(epoch));
  if (engine._isStale(token) || engine._isSeekStale(epoch)) return;
  engine._mediaStartSec = engine._readVideoBufferedStart();
}

export async function startMseSource(engine, token, epoch) {
  const hls = engine.info.hls || {};
  const playlistUrl = hls.playlist_url || engine.info.hls_url;
  if (!playlistUrl) throw new Error('No HLS playlist URL was returned.');
  const loader = new MseLoader({
    video: engine.video,
    playlistUrl,
    codecs: hls.codecs || '',
    segmentFormat: hls.segment_format || 'fmp4',
    baseMs: engine.baseMs,
    getPositionMs: () => engine.getPositionMs(),
    isPlaying: () => engine.state === 'playing' || engine.state === 'buffering',
    onBuffer: () => {
      if (!engine._isStale(token)) engine._onMseBuffer();
    },
    onError: (error) => {
      if (!engine._isStale(token)) engine._fail(error);
    },
  });
  engine._mseLoader = loader;
  try {
    // Resolves only after init.mp4 + startup buffer runway (or ENDLIST) are appended.
    await loader.start();
  } catch (error) {
    try {
      loader.stop();
    } catch {
      /* ignore */
    }
    if (engine._mseLoader === loader) engine._mseLoader = null;
    throw error;
  }
  if (engine._isStale(token) || engine._isSeekStale(epoch)) return;
  engine._mseUsesBlob = !!loader.usesBlob;
  engine._mediaStartSec = loader.getInitialOffsetSec();

  // Align video.currentTime with the actual first buffered frame so non-zero
  // fMP4 tfdt / B-frame offsets (even 42ms) never leave the decoder stalled at 0.
  const cur = Number.isFinite(engine.video.currentTime) ? engine.video.currentTime : 0;
  if (engine._mediaStartSec > 0.001 && cur < engine._mediaStartSec - 0.001) {
    const seeked = waitForMediaEvent(
      engine.video,
      'seeked',
      engine._seekWaiters,
      () => engine._isSeekStale(epoch),
      { timeoutMs: SEEKED_TIMEOUT_MS, errorFactory: () => mediaErrorFromVideo(engine.video) },
    );
    try {
      engine.video.currentTime = engine._mediaStartSec;
    } catch {
      cancelWaiters(engine._seekWaiters);
    }
    if (engine.video.seeking) await seeked;
    else cancelWaiters(engine._seekWaiters);
    if (engine._isStale(token) || engine._isSeekStale(epoch)) return;
  }

  await waitForCanPlay(engine.video, engine._seekWaiters, () => engine._isSeekStale(epoch));
}

export async function seekWithinCurrentSource(engine, targetMs, mediaSec, epoch) {
  engine._seeking = true;
  engine._pauseInternal();
  if (engine.playIntent) engine._setState('buffering');

  try {
    const targetSec = Math.max(0, mediaSec);
    const curSec = Number.isFinite(engine.video.currentTime) ? engine.video.currentTime : 0;
    if (Math.abs(curSec - targetSec) > 0.05) {
      const seeked = waitForMediaEvent(
        engine.video,
        'seeked',
        engine._seekWaiters,
        () => engine._isSeekStale(epoch),
        { timeoutMs: SEEKED_TIMEOUT_MS, errorFactory: () => mediaErrorFromVideo(engine.video) },
      );
      try {
        engine.video.currentTime = targetSec;
      } catch {
        cancelWaiters(engine._seekWaiters);
        throw abortError();
      }
      if (engine.video.seeking) await seeked;
      else cancelWaiters(engine._seekWaiters);
    }
    if (engine._isSeekStale(epoch)) return;

    const duration = engine.getDurationMs();
    const nearEnd = duration > 0 && targetMs >= duration - 350;
    if (!nearEnd) await waitForCanPlay(engine.video, engine._seekWaiters, () => engine._isSeekStale(epoch));
    if (engine._isSeekStale(epoch)) return;

    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._emit('time', engine._timePayload());
    engine._progress.schedule();

    if (engine.playIntent) await engine._tryPlay();
    else engine._setState('paused');
  } catch (error) {
    if (engine._isSeekStale(epoch) || isAbortName(error)) return;
    engine._seeking = false;
    engine._pendingTargetMs = null;
    engine._fail(error);
  }
}
