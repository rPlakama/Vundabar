// Vundabar — persistent Listen MiniPlayer.
//
// A single compact M3 tonal player mounted directly under `#app-shell` (never
// inside `#main-content`). It renders only while the engine queue is non-empty,
// keeps controls accessible at 320px, and hides itself through CSS on immersive
// and chrome-hidden routes.

import { el, icon, button } from '../core/components.js';
import { api } from '../core/api.js';
import { t, onLocaleChange } from '../core/i18n.js';
import { ListenAudioEngine } from './audio_engine.js';

let mountedPlayer = null;

function normalizedOptions(options) {
  if (options && options.nodeType === 1) return { root: options };
  return options && typeof options === 'object' ? options : {};
}

/**
 * Mount the MiniPlayer once inside `#app-shell`, outside `#main-content`.
 * Accepts `{ root, appShell, engine }` or an explicit root element.
 */
export function mountMiniPlayer(options = {}) {
  if (typeof document === 'undefined') return null;
  const opts = normalizedOptions(options);
  const root = opts.root || opts.appShell || document.getElementById('app-shell');
  if (!root) return null;
  const appShell = root.id === 'app-shell' ? root : (typeof root.closest === 'function' ? root.closest('#app-shell') : null) || root;
  if (mountedPlayer) {
    if (mountedPlayer.appShell === appShell && mountedPlayer.root.isConnected) return mountedPlayer;
    mountedPlayer.destroy();
  }
  const stale = Array.from(appShell.children || []).find((node) => node.classList && node.classList.contains('mini-player'));
  if (stale) stale.remove();

  const engine = opts.engine || ListenAudioEngine;
  const progress = el('progress', {
    class: 'mini-player-progress',
    max: '1',
    value: '0',
    'aria-label': 'Playback progress',
  });
  progress.setAttribute('value', '0');
  const fallback = el('span', { class: 'mini-player-cover-fallback', 'aria-hidden': 'true' }, icon('listen', { size: 22 }));
  const coverImage = el('img', { class: 'mini-player-cover-image', alt: '', decoding: 'async', hidden: true });
  const cover = el('span', { class: 'mini-player-cover' }, fallback, coverImage);
  const title = el('span', { class: 'mini-player-title' });
  const artist = el('span', { class: 'mini-player-artist' });
  const meta = el('span', { class: 'mini-player-meta' }, title, artist);
  const body = el('a', { class: 'mini-player-body', href: '/listen/now' }, cover, meta);

  const prevButton = button({
    icon: 'skip-prev',
    variant: 'text',
    className: 'mini-player-btn mini-player-prev',
    ariaLabel: 'Previous track',
    title: 'Previous track',
  });
  const playButton = button({
    icon: 'play',
    variant: 'filled',
    className: 'mini-player-btn mini-player-play',
    ariaLabel: t('common.play'),
    title: t('common.play'),
  });
  const nextButton = button({
    icon: 'skip-next',
    variant: 'text',
    className: 'mini-player-btn mini-player-next',
    ariaLabel: 'Next track',
    title: 'Next track',
  });
  const closeButton = button({
    icon: 'close',
    variant: 'text',
    className: 'mini-player-btn mini-player-close',
    ariaLabel: 'Clear queue',
    title: 'Clear queue',
  });
  const controls = el(
    'div',
    { class: 'mini-player-controls', role: 'group', 'aria-label': t('player.controls') },
    prevButton,
    playButton,
    nextButton,
    closeButton,
  );
  const inner = el('div', { class: 'mini-player-inner' }, body, controls);
  const player = el(
    'section',
    { id: 'mini-player', class: 'mini-player', 'aria-label': 'Audio player', hidden: true },
    progress,
    inner,
  );

  let lastCoverUrl = '';
  let lastPlaying = null;
  let destroyed = false;

  function updatePlayButton(playing) {
    playButton.replaceChildren(icon(playing ? 'pause' : 'play', { size: 24 }));
    const label = t(playing ? 'common.pause' : 'common.play');
    playButton.setAttribute('aria-label', label);
    playButton.setAttribute('title', label);
    lastPlaying = playing;
  }

  function refreshPlayLabel() {
    controls.setAttribute('aria-label', t('player.controls'));
    if (lastPlaying === null) return;
    const label = t(lastPlaying ? 'common.pause' : 'common.play');
    playButton.setAttribute('aria-label', label);
    playButton.setAttribute('title', label);
  }

  function updateCover(rawUrl) {
    const url = typeof rawUrl === 'string' ? rawUrl.trim() : '';
    if (url === lastCoverUrl) return;
    lastCoverUrl = url;
    coverImage.onload = null;
    coverImage.onerror = null;
    if (!url) {
      coverImage.hidden = true;
      coverImage.removeAttribute('src');
      fallback.hidden = false;
      return;
    }
    coverImage.hidden = true;
    fallback.hidden = false;
    coverImage.onload = () => {
      if (lastCoverUrl !== url) return;
      coverImage.hidden = false;
      fallback.hidden = true;
    };
    coverImage.onerror = () => {
      if (lastCoverUrl !== url) return;
      coverImage.hidden = true;
      fallback.hidden = false;
      coverImage.removeAttribute('src');
    };
    coverImage.setAttribute('src', url);
  }

  function sync(snapshot) {
    if (destroyed || !snapshot) return;
    const items = Array.isArray(snapshot.items) ? snapshot.items : [];
    const visible = items.length > 0;
    player.hidden = !visible;
    if (appShell && appShell.classList) appShell.classList.toggle('has-mini-player', visible);
    if (!visible) {
      title.textContent = '';
      artist.textContent = '';
      progress.value = 0;
      progress.setAttribute('value', '0');
      updateCover('');
      lastPlaying = null;
      return;
    }
    const track = snapshot.track && typeof snapshot.track === 'object' ? snapshot.track : {};
    const titleText = String(snapshot.title || track.title || track.name || 'Untitled');
    const artistText = String(snapshot.artist || track.artist || track.artist_name || track.album_title || '');
    title.textContent = titleText;
    artist.textContent = artistText;
    artist.hidden = !artistText;

    const current = Number(snapshot.currentTime);
    const duration = Number(snapshot.duration);
    const fraction = Number.isFinite(duration) && duration > 0 && Number.isFinite(current)
      ? Math.min(1, Math.max(0, current / duration))
      : 0;
    progress.value = fraction;
    progress.setAttribute('value', String(fraction));

    updateCover(snapshot.coverUrl || track.cover_url || track.coverUrl || '');

    const playing = Boolean(snapshot.isPlaying);
    if (playing !== lastPlaying) updatePlayButton(playing);
  }

  prevButton.addEventListener('click', () => engine.prev());
  playButton.addEventListener('click', () => {
    const snapshot = typeof engine.getSnapshot === 'function' ? engine.getSnapshot() : null;
    if (snapshot && snapshot.isPlaying) engine.pause();
    else void engine.play();
  });
  nextButton.addEventListener('click', () => engine.next());
  closeButton.addEventListener('click', () => engine.setQueue([]));

  appShell.appendChild(player);
  let unsubscribe = () => {};
  try {
    if (typeof engine.subscribe === 'function') unsubscribe = engine.subscribe(sync);
  } catch {
    /* the player still renders its initial snapshot */
  }
  if (typeof engine.getSnapshot === 'function') sync(engine.getSnapshot());
  const unsubscribeLocale = onLocaleChange(refreshPlayLabel);
  const onSignOut = () => {
    if (typeof engine.setQueue === 'function') engine.setQueue([]);
  };
  let lastAuthAccountId = null;
  const offAuthExpired = typeof api.on === 'function' ? api.on('auth:expired', onSignOut) : () => {};
  const offAuthChanged = typeof api.on === 'function' ? api.on('auth:changed', (payload) => {
    const authenticated = Boolean(payload && payload.authenticated);
    const nextId = authenticated && payload.account ? String(payload.account.id || '') : '';
    if (!authenticated || (lastAuthAccountId && nextId && nextId !== lastAuthAccountId)) {
      onSignOut();
    }
    lastAuthAccountId = nextId;
  }) : () => {};
  document.addEventListener('vundabar:auth-signout', onSignOut);

  const handle = {
    root: player,
    appShell,
    destroy() {
      if (destroyed) return;
      destroyed = true;
      if (typeof unsubscribe === 'function') unsubscribe();
      if (typeof unsubscribeLocale === 'function') unsubscribeLocale();
      if (typeof offAuthExpired === 'function') offAuthExpired();
      if (typeof offAuthChanged === 'function') offAuthChanged();
      document.removeEventListener('vundabar:auth-signout', onSignOut);
      coverImage.onload = null;
      coverImage.onerror = null;
      coverImage.removeAttribute('src');
      if (appShell && appShell.classList) appShell.classList.remove('has-mini-player');
      player.remove();
      if (mountedPlayer === handle) mountedPlayer = null;
    },
  };
  mountedPlayer = handle;
  return handle;
}

export const initMiniPlayer = mountMiniPlayer;
export default mountMiniPlayer;
