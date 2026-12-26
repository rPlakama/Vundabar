// Vundabar Web Shell — `<video>` event bridge for the Watch playback engine.
//
// Maps raw HTMLMediaElement events onto deterministic engine state transitions
// and UI events while suppressing stale events during source teardown, session
// negotiation, or active seek-buffering (`engine._isSeekingOrLoading()`).
//
// `bindVideoEvents(engine, video)` returns an unbind function.

import { HLS_REBUFFER_RESUME_SEC } from './hls_mse.js';
import { findSmallBufferGapTargetSec } from './player_media_clock.js';
import { seekMediaElement } from './player_media_waiters.js';

const GAP_STALL_CONFIRM_MS = 300;
const GAP_BRIDGE_COOLDOWN_MS = 1500;

export const PLAYER_VIDEO_EVENTS = [
  'timeupdate', 'durationchange', 'loadedmetadata', 'progress',
  'play', 'playing', 'pause', 'waiting', 'canplay', 'canplaythrough',
  'seeking', 'seeked', 'ended', 'error', 'volumechange', 'ratechange', 'stalled',
];

/**
 * @param {import('./playback_engine.js').PlaybackEngine} engine
 * @param {HTMLVideoElement} video
 * @returns {() => void}
 */
export function bindVideoEvents(engine, video) {
  const handler = (event) => {
    if (engine.destroyed) return;
    const locked = typeof engine._isSeekingOrLoading === 'function' && engine._isSeekingOrLoading();

    switch (event.type) {
      case 'timeupdate': {
        if (locked) break;
        const mediaSec = Number.isFinite(video.currentTime) ? video.currentTime : 0;
        const lastSec = Number.isFinite(engine._lastObservedMediaSec) ? engine._lastObservedMediaSec : -1;
        const advanced = lastSec >= 0 && mediaSec > lastSec + 0.02;
        engine._lastObservedMediaSec = mediaSec;
        if (advanced) clearGapBridgeTimer(engine);
        if (
          !video.paused &&
          !video.seeking &&
          engine.playIntent &&
          !engine._rebuffering &&
          (engine.state === 'buffering' || engine.state === 'loading') &&
          (advanced || video.readyState >= 3)
        ) {
          engine._setState('playing');
        }
        engine._emit('time', engine._timePayload());
        if (engine.state === 'playing' && !video.paused) engine._progress.notePlaying();
        break;
      }
      case 'loadedmetadata':
      case 'durationchange': {
        if (!engine.info) break;
        const duration = engine.getDurationMs();
        if (duration > 0) engine.durationMs = Math.max(engine.durationMs, Math.round(duration));
        if (!locked) engine._emit('time', engine._timePayload());
        break;
      }
      case 'progress': {
        engine._emit('buffer', engine._bufferPayload());
        break;
      }
      case 'play': {
        if (engine._internalPause || locked || !engine.playIntent) break;
        if (engine._rebuffering) {
          engine._pauseInternal();
          break;
        }
        if (video.readyState >= 3) engine._setState('playing');
        else engine._setState('buffering');
        break;
      }
      case 'playing': {
        if (engine._internalPause || locked) break;
        if (engine._rebuffering) {
          engine._pauseInternal();
          break;
        }
        engine.playIntent = true;
        engine._setState('playing');
        engine._emit('time', engine._timePayload());
        break;
      }
      case 'canplay':
      case 'canplaythrough': {
        if (engine._internalPause || locked) break;
        engine._emit('buffer', engine._bufferPayload());
        if (engine._rebuffering) {
          if (typeof engine._maybeResumeFromRebuffer === 'function') engine._maybeResumeFromRebuffer();
          break;
        }
        if ((engine.state === 'buffering' || engine.state === 'loading') && engine.playIntent && !video.paused) {
          engine._setState('playing');
        }
        break;
      }
      case 'waiting': {
        if (engine._internalPause || locked) break;
        if (typeof engine._onMediaWaiting === 'function') engine._onMediaWaiting(false);
        else if (engine.playIntent && video.readyState < 3) engine._setState('buffering');
        break;
      }
      case 'stalled': {
        if (engine._internalPause || locked) break;
        if (typeof engine._onMediaWaiting === 'function') engine._onMediaWaiting(true);
        else if (engine.playIntent && video.readyState < 3) engine._setState('buffering');
        break;
      }
      case 'pause': {
        if (engine._internalPause || engine.completed || locked) break;
        if (engine.state === 'loading' || engine.state === 'error') break;
        engine.playIntent = false;
        if (engine.state !== 'ended') engine._setState('paused');
        engine._progress.schedule();
        break;
      }
      case 'seeking': {
        if (engine._internalPause || locked) break;
        engine._emit('time', engine._timePayload());
        break;
      }
      case 'seeked': {
        if (engine._internalPause || locked || engine.state === 'loading') break;
        engine._emit('time', engine._timePayload());
        engine._progress.schedule();
        break;
      }
      case 'ended': {
        if (engine._internalPause || locked) break;
        engine._onEnded();
        break;
      }
      case 'error': {
        if (engine._suppressVideoError || engine._internalPause || (!video.getAttribute('src') && !video.srcObject)) break;
        engine._fail(engine._mediaError());
        break;
      }
      case 'volumechange': {
        engine._emit('volume', {
          volume: video.muted ? 0 : video.volume,
          muted: !!video.muted,
          rawVolume: video.volume,
        });
        break;
      }
      default:
        break;
    }
  };
  for (const type of PLAYER_VIDEO_EVENTS) video.addEventListener(type, handler);
  return () => {
    for (const type of PLAYER_VIDEO_EVENTS) video.removeEventListener(type, handler);
  };
}

export function clearGapBridgeTimer(engine) {
  if (engine && engine._gapBridgeTimer) {
    clearTimeout(engine._gapBridgeTimer);
    engine._gapBridgeTimer = 0;
  }
}

async function applyControlledGapBridge(engine, targetSec) {
  if (
    !engine ||
    engine.destroyed ||
    !engine.playIntent ||
    engine._isSeekingOrLoading() ||
    engine.video.seeking
  ) {
    return;
  }
  const epoch = engine._seekEpoch;
  engine._lastGapBridgeAt = Date.now();
  engine._lastGapBridgeTargetSec = targetSec;
  engine._seeking = true;
  engine._lastObservedMediaSec = -1;
  try {
    await seekMediaElement(engine, targetSec, epoch);
  } catch {
    /* ignore */
  } finally {
    if (!engine.destroyed && epoch === engine._seekEpoch) {
      engine._seeking = false;
    }
  }
  if (!engine.destroyed && epoch === engine._seekEpoch && engine.playIntent && engine.video.paused && !engine._rebuffering) {
    void engine._tryPlay();
  }
}

function scheduleBufferGapBridge(engine) {
  if (!engine || engine._gapBridgeTimer || engine._isSeekingOrLoading() || engine.video.seeking) return false;
  const nowSec = Number.isFinite(engine.video.currentTime) ? engine.video.currentTime : 0;
  const candidate = findSmallBufferGapTargetSec(engine.video.buffered, nowSec);
  if (candidate === null) return false;
  const nowMs = Date.now();
  if (
    engine._lastGapBridgeAt > 0 &&
    nowMs - engine._lastGapBridgeAt < GAP_BRIDGE_COOLDOWN_MS &&
    Math.abs(candidate - (engine._lastGapBridgeTargetSec || 0)) < 0.75
  ) {
    return false;
  }
  const anchorSec = nowSec;
  engine._gapBridgeTimer = setTimeout(() => {
    engine._gapBridgeTimer = 0;
    if (
      engine.destroyed ||
      !engine.playIntent ||
      engine._isSeekingOrLoading() ||
      engine.video.seeking ||
      engine.video.readyState >= 3
    ) {
      return;
    }
    const curSec = Number.isFinite(engine.video.currentTime) ? engine.video.currentTime : 0;
    // Playhead advanced on its own; do not jump.
    if (curSec > anchorSec + 0.015) return;
    const confirmed = findSmallBufferGapTargetSec(engine.video.buffered, curSec);
    if (confirmed !== null) void applyControlledGapBridge(engine, confirmed);
  }, GAP_STALL_CONFIRM_MS);
  return true;
}

export function handleMediaWaiting(engine, isStalled) {
  if (engine.destroyed || !engine.playIntent || engine._isSeekingOrLoading() || engine.video.seeking) return;
  const aheadMs = engine.getBufferedAheadMs();
  if (isStalled && (engine.video.readyState >= 3 || aheadMs >= 1000)) return;
  if (engine.mode === 'hls-mse') {
    if (engine._rebuffering) return;
    if (scheduleBufferGapBridge(engine)) return;
    const ended = !!(engine._mseLoader && engine._mseLoader.isEnded());
    if (!ended && aheadMs < 1000) {
      engine._rebuffering = true;
      engine._pauseInternal();
      engine._setState('buffering');
      return;
    }
  }
  if (engine.video.readyState < 3) engine._setState('buffering');
}

export function maybeResumeFromRebuffer(engine) {
  if (!engine._rebuffering || !engine.playIntent || engine._isSeekingOrLoading() || engine.destroyed) return;
  const ended = !!(engine._mseLoader && engine._mseLoader.isEnded());
  if (!ended && engine.getBufferedAheadMs() < HLS_REBUFFER_RESUME_SEC * 1000) return;
  engine._rebuffering = false;
  const nowSec = Number.isFinite(engine.video.currentTime) ? engine.video.currentTime : 0;
  const gapTarget = findSmallBufferGapTargetSec(engine.video.buffered, nowSec);
  if (gapTarget !== null) {
    void applyControlledGapBridge(engine, gapTarget);
    return;
  }
  void engine._tryPlay();
}

export default bindVideoEvents;
