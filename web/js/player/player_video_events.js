// Vundabar Web Shell — `<video>` event bridge for the Watch playback engine.
//
// Maps raw HTMLMediaElement events onto deterministic engine state transitions
// and UI events while suppressing stale events during source teardown, session
// negotiation, or active seek-buffering (`engine._isSeekingOrLoading()`).
//
// `bindVideoEvents(engine, video)` returns an unbind function.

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
        if (video.readyState >= 3) engine._setState('playing');
        else engine._setState('buffering');
        break;
      }
      case 'playing': {
        if (engine._internalPause || locked) break;
        engine.playIntent = true;
        engine._setState('playing');
        break;
      }
      case 'canplay':
      case 'canplaythrough': {
        if (engine._internalPause || locked) break;
        engine._emit('buffer', engine._bufferPayload());
        if (engine.state === 'buffering' && engine.playIntent && !video.paused) {
          engine._setState('playing');
        }
        break;
      }
      case 'waiting':
      case 'stalled': {
        if (engine._internalPause || locked) break;
        if (engine.playIntent && video.readyState < 3) engine._setState('buffering');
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

export default bindVideoEvents;
