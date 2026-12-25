// Vundabar Web Shell — `<video>` event bridge for the Watch playback engine.
//
// Keeps the engine class focused on negotiation/state while this module maps
// raw media-element events onto engine state transitions and UI events:
//   timeupdate → 'time' + throttled progress sync, play/playing/waiting/pause →
//   state transitions, seeking/seeked → 'time' + debounced progress sync,
//   ended → engine._onEnded(), error → engine._fail(...) (ignored while tearing
//   a source down or clearing `src`), volumechange → 'volume'.
//
// `bindVideoEvents(engine, video)` returns an unbind function.

export const PLAYER_VIDEO_EVENTS = [
  'timeupdate', 'durationchange', 'loadedmetadata', 'progress',
  'play', 'playing', 'pause', 'waiting', 'seeking', 'seeked', 'ended',
  'error', 'volumechange', 'ratechange', 'stalled',
];

/**
 * @param {import('./playback_engine.js').PlaybackEngine} engine
 * @param {HTMLVideoElement} video
 * @returns {() => void}
 */
export function bindVideoEvents(engine, video) {
  const handler = (event) => {
    if (engine.destroyed) return;
    switch (event.type) {
      case 'timeupdate': {
        engine._emit('time', engine._timePayload());
        if (engine.state === 'playing' && !video.paused) engine._progress.notePlaying();
        break;
      }
      case 'loadedmetadata':
      case 'durationchange': {
        if (!engine.info) break;
        const duration = engine.getDurationMs();
        if (duration > 0) engine.durationMs = Math.max(engine.durationMs, Math.round(duration));
        engine._emit('time', engine._timePayload());
        break;
      }
      case 'progress': {
        engine._emit('buffer', engine._bufferPayload());
        break;
      }
      case 'play': {
        if (engine._internalPause || !engine.playIntent) break;
        if (engine.state !== 'buffering') engine._setState('playing');
        break;
      }
      case 'playing': {
        if (engine._internalPause) break;
        engine.playIntent = true;
        engine._setState('playing');
        break;
      }
      case 'waiting': {
        if (engine._internalPause) break;
        if (engine.playIntent) engine._setState('buffering');
        break;
      }
      case 'pause': {
        if (engine._internalPause || engine.completed) break;
        if (engine.state === 'loading' || engine.state === 'error') break;
        engine.playIntent = false;
        if (engine.state !== 'ended') engine._setState('paused');
        engine._progress.schedule();
        break;
      }
      case 'seeking': {
        if (engine._internalPause) break;
        engine._emit('time', engine._timePayload());
        break;
      }
      case 'seeked': {
        if (engine._internalPause || engine.state === 'loading') break;
        engine._emit('time', engine._timePayload());
        engine._progress.schedule();
        break;
      }
      case 'ended': {
        if (engine._internalPause) break;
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
