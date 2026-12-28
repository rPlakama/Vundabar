// Vundabar Web Shell — browser-platform integrations for the Watch player:
// fullscreen (element API + iOS native-video fallback), Picture-in-Picture,
// Screen Wake Lock, and Media Session metadata/actions/position.
//
// Every integration is feature-detected and failure-tolerant; unsupported
// controls stay hidden and platform calls never throw into playback.

import { t } from '../core/i18n.js';

function mediaSessionSupported() {
  return typeof navigator !== 'undefined' && !!navigator.mediaSession;
}

function absoluteUrl(url) {
  try {
    return new URL(String(url), location.href).href;
  } catch {
    return '';
  }
}

export function createPlaybackPlatform({ video, stage, fullscreenBtn, getEngine, onPrevEpisode, onNextEpisode } = {}) {
  const engine = () => (typeof getEngine === 'function' ? getEngine() : null);
  let lastState = 'idle';
  let wakeLock = null;
  let wakeLockPending = false;
  let destroyed = false;
  let positionSyncedAt = 0;

  const onFullscreenChange = () => syncFullscreenUi();
  const onVisibility = () => {
    if (typeof document !== 'undefined' && document.visibilityState === 'visible') {
      syncWakeLock(lastState);
      syncPosition(true);
    } else {
      releaseWakeLock();
    }
  };
  if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
    document.addEventListener('fullscreenchange', onFullscreenChange);
    document.addEventListener('visibilitychange', onVisibility);
  }
  if (video && typeof video.addEventListener === 'function') {
    video.addEventListener('webkitbeginfullscreen', onFullscreenChange);
    video.addEventListener('webkitendfullscreen', onFullscreenChange);
  }

  function nativeVideoFullscreen() {
    return !!(video && video.webkitDisplayingFullscreen);
  }

  function fullscreenSupported() {
    return typeof stage.requestFullscreen === 'function' || (video && typeof video.webkitEnterFullscreen === 'function');
  }

  function isFullscreen() {
    return !!(document.fullscreenElement === stage || nativeVideoFullscreen());
  }

  function syncFullscreenUi() {
    if (!fullscreenBtn) return;
    const active = isFullscreen();
    fullscreenBtn.setAttribute('aria-pressed', active ? 'true' : 'false');
    fullscreenBtn.setAttribute('aria-label', active ? t('player.fullscreenExit') : t('player.fullscreenEnter'));
    fullscreenBtn.setAttribute('title', active ? t('player.fullscreenExit') : t('player.fullscreen'));
    fullscreenBtn.hidden = !fullscreenSupported();
  }

  function exitFullscreen() {
    try {
      if (nativeVideoFullscreen() && typeof video.webkitExitFullscreen === 'function') {
        video.webkitExitFullscreen();
        return;
      }
      if (document.fullscreenElement && typeof document.exitFullscreen === 'function' && document.fullscreenElement === stage) {
        const pending = document.exitFullscreen();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
      }
    } catch {
      /* ignore */
    }
  }

  function toggleFullscreen() {
    try {
      if (isFullscreen()) {
        exitFullscreen();
        return;
      }
      if (typeof stage.requestFullscreen === 'function') {
        const pending = stage.requestFullscreen();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
        return;
      }
      if (video && typeof video.webkitEnterFullscreen === 'function') video.webkitEnterFullscreen();
    } catch {
      /* fullscreen unavailable or denied */
    }
  }

  function pipSupported() {
    return !!(
      typeof document !== 'undefined' &&
      document.pictureInPictureEnabled &&
      video &&
      typeof video.requestPictureInPicture === 'function' &&
      !video.disablePictureInPicture
    );
  }

  function togglePip() {
    if (!pipSupported()) return false;
    try {
      if (document.pictureInPictureElement === video) {
        const pending = document.exitPictureInPicture();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
      } else {
        const pending = video.requestPictureInPicture();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
      }
      return true;
    } catch {
      return false;
    }
  }

  async function syncWakeLock(state) {
    const playing = state === 'playing';
    if (!playing || (typeof document !== 'undefined' && document.visibilityState === 'hidden')) {
      await releaseWakeLock();
      return;
    }
    if (destroyed || wakeLock || wakeLockPending || typeof navigator === 'undefined' || !navigator.wakeLock || typeof navigator.wakeLock.request !== 'function') return;
    wakeLockPending = true;
    try {
      const sentinel = await navigator.wakeLock.request('screen');
      if (destroyed || lastState !== 'playing' || (typeof document !== 'undefined' && document.visibilityState === 'hidden')) {
        try {
          await sentinel.release();
        } catch {
          /* ignore */
        }
        return;
      }
      wakeLock = sentinel;
      sentinel.addEventListener('release', () => {
        if (wakeLock === sentinel) wakeLock = null;
      });
    } catch {
      wakeLock = null;
    } finally {
      wakeLockPending = false;
    }
  }

  async function releaseWakeLock() {
    const sentinel = wakeLock;
    wakeLock = null;
    if (!sentinel) return;
    try {
      await sentinel.release();
    } catch {
      /* ignore */
    }
  }

  function setHandler(action, handler) {
    if (!mediaSessionSupported()) return;
    try {
      navigator.mediaSession.setActionHandler(action, handler);
    } catch {
      /* action may be unsupported in this browser */
    }
  }

  function syncPosition(force = false) {
    if (!mediaSessionSupported() || typeof navigator.mediaSession.setPositionState !== 'function') return;
    const now = Date.now();
    if (!force && now - positionSyncedAt < 1000) return;
    const player = engine();
    if (!player || typeof player.getStats !== 'function') return;
    const stats = player.getStats();
    const duration = Number(stats.durationMs) / 1000;
    if (!(duration > 0)) return;
    const position = Math.min(duration, Math.max(0, Number(stats.positionMs) / 1000));
    const playbackRate = Number(stats.rate) > 0 ? Number(stats.rate) : 1;
    try {
      navigator.mediaSession.setPositionState({ duration, position, playbackRate });
      positionSyncedAt = now;
    } catch {
      /* ignore invalid transient states */
    }
  }

  function applyMediaSession(detail) {
    if (!mediaSessionSupported()) return;
    const item = (detail && detail.item) || {};
    const artwork = [];
    for (const raw of [item.poster_url, item.backdrop_url]) {
      const src = raw ? absoluteUrl(raw) : '';
      if (src) artwork.push({ src });
    }
    try {
      if (typeof MediaMetadata !== 'undefined') {
        navigator.mediaSession.metadata = new MediaMetadata({
          title: item.title || 'Vundabar',
          artist: (detail && detail.series && detail.series.title) || item.subtitle || 'Vundabar',
          album: (detail && detail.series && detail.series.title) || 'Vundabar',
          artwork,
        });
      }
    } catch {
      /* metadata unsupported */
    }
    setHandler('play', () => {
      const player = engine();
      if (player) void player.play();
    });
    setHandler('pause', () => {
      const player = engine();
      if (player) player.pause();
    });
    setHandler('seekbackward', (details) => {
      const player = engine();
      if (player) void player.seekBy(-(Number(details && details.seekOffset) > 0 ? Number(details.seekOffset) * 1000 : 10000));
    });
    setHandler('seekforward', (details) => {
      const player = engine();
      if (player) void player.seekBy(Number(details && details.seekOffset) > 0 ? Number(details.seekOffset) * 1000 : 10000);
    });
    setHandler('seekto', (details) => {
      const player = engine();
      if (player && details && Number.isFinite(Number(details.seekTime))) void player.seek(Number(details.seekTime) * 1000);
    });
    const prev = detail && detail.previous_episode;
    setHandler(
      'previoustrack',
      prev && typeof onPrevEpisode === 'function'
        ? () => onPrevEpisode(prev)
        : null,
    );
    const next = detail && detail.next_episode;
    setHandler(
      'nexttrack',
      next && typeof onNextEpisode === 'function'
        ? () => onNextEpisode(next)
        : null,
    );
    syncPosition(true);
  }

  function syncState(state) {
    lastState = String(state || 'idle');
    if (mediaSessionSupported()) {
      try {
        navigator.mediaSession.playbackState = lastState === 'playing' ? 'playing' : lastState === 'paused' || lastState === 'ended' ? 'paused' : 'none';
      } catch {
        /* ignore */
      }
    }
    void syncWakeLock(lastState);
    syncPosition(true);
  }

  function destroy() {
    destroyed = true;
    void releaseWakeLock();
    if (typeof document !== 'undefined' && typeof document.removeEventListener === 'function') {
      document.removeEventListener('fullscreenchange', onFullscreenChange);
      document.removeEventListener('visibilitychange', onVisibility);
    }
    if (video && typeof video.removeEventListener === 'function') {
    video.removeEventListener('webkitbeginfullscreen', onFullscreenChange);
    video.removeEventListener('webkitendfullscreen', onFullscreenChange);
    }
    if (mediaSessionSupported()) {
      for (const action of ['play', 'pause', 'seekbackward', 'seekforward', 'seekto', 'previoustrack', 'nexttrack']) setHandler(action, null);
      try {
        navigator.mediaSession.metadata = null;
        navigator.mediaSession.playbackState = 'none';
      } catch {
        /* ignore */
      }
    }
    try {
      if (typeof document !== 'undefined' && document.pictureInPictureElement === video && typeof document.exitPictureInPicture === 'function') {
        const pending = document.exitPictureInPicture();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
      }
    } catch {
      /* ignore */
    }
    try {
      if (isFullscreen()) exitFullscreen();
    } catch {
      /* ignore */
    }
  }

  syncFullscreenUi();

  return {
    syncFullscreenUi,
    toggleFullscreen,
    exitFullscreen,
    applyMediaSession,
    syncState,
    syncPosition,
    pipSupported,
    togglePip,
    destroy,
  };
}

export default createPlaybackPlatform;
