// Vundabar Listen Space — immersive Now Playing view (`/listen/now`).

import {
  button,
  el,
  emptyState,
  linkButton,
  showSnackbar,
} from '../../core/components.js';
import { ListenAudioEngine } from '../../listen/audio_engine.js';
import {
  errorMessage,
  formatListenTime,
  getTrackLyrics,
  setTrackLike,
  triggerAudioDownload,
} from './api_listen.js';
import { listenCover, trackRow } from './cards.js';

export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Now Playing');
  const page = el('div', { class: 'page listen-now' });
  root.appendChild(page);

  let disposed = false;
  let lastTrackId = null;
  let lastCoverKey = '';
  let lyricsCache = new Map();
  let showLyrics = false;

  const topBar = el(
    'div',
    { class: 'listen-now-top' },
    linkButton({ href: '/listen/home', label: 'Back', icon: 'back', variant: 'text' }),
    el('div', { class: 'listen-chips' }),
  );
  const coverHost = el('div', { class: 'listen-entry-cover-block' });
  const titleEl = el('h1', { class: 'listen-entry-title' });
  const subEl = el('p', { class: 'listen-entry-subtitle' });
  const actionsHost = el('div', { class: 'listen-entry-actions' });

  const scrubber = el('input', {
    type: 'range',
    class: 'listen-now-range',
    min: '0',
    max: '100',
    step: '0.5',
    value: '0',
    'aria-label': 'Playback position',
  });
  let dragging = false;
  scrubber.addEventListener('pointerdown', () => { dragging = true; });
  scrubber.addEventListener('pointerup', () => {
    dragging = false;
    ListenAudioEngine.seek(Number(scrubber.value));
  });
  scrubber.addEventListener('change', () => {
    dragging = false;
    ListenAudioEngine.seek(Number(scrubber.value));
  });
  const elapsedEl = el('span', {}, '0:00');
  const totalEl = el('span', {}, '0:00');
  const scrubberWrap = el('div', { class: 'listen-now-scrubber' }, scrubber, el('div', { class: 'listen-now-times' }, elapsedEl, totalEl));

  const controlsHost = el('div', { class: 'listen-now-controls', role: 'group', 'aria-label': 'Playback controls' });
  const volumeSlider = el('input', {
    type: 'range',
    min: '0',
    max: '1',
    step: '0.02',
    value: '1',
    'aria-label': 'Volume',
    onInput: (event) => ListenAudioEngine.setVolume(Number(event.target.value)),
  });
  const muteBtn = button({
    icon: 'volume',
    variant: 'text',
    ariaLabel: 'Toggle mute',
    onClick: () => ListenAudioEngine.toggleMute(),
  });
  const volumeWrap = el('div', { class: 'listen-now-volume' }, muteBtn, volumeSlider);
  const panelHost = el('section', { class: 'listen-now-panel listen-section' });

  function renderPanel(snap) {
    panelHost.replaceChildren();
    if (showLyrics && snap.track) {
      const entry = lyricsCache.get(snap.track.id);
      if (entry && entry.text) {
        panelHost.append(el('h2', { class: 'listen-section-heading' }, 'Lyrics'), el('pre', { class: 'listen-lyrics-body' }, entry.text));
      } else if (entry && entry.loading) {
        panelHost.appendChild(el('p', { class: 'listen-entry-subtitle' }, 'Loading lyrics…'));
      } else {
        panelHost.appendChild(el('p', { class: 'listen-entry-subtitle' }, (entry && entry.error) || 'No lyrics found for this track.'));
      }
      return;
    }
    const items = Array.isArray(snap.items) ? snap.items : [];
    if (!items.length) return;
    const list = el('div', { class: 'listen-track-list', role: 'list' });
    items.forEach((item, idx) => {
      const isCurrent = idx === snap.index;
      list.appendChild(
        trackRow(item, {
          index: idx,
          showNumber: true,
          showCover: false,
          isCurrent,
          isPlaying: isCurrent && snap.isPlaying,
          showDetailsLink: false,
          onPlay: () => ListenAudioEngine.setQueue(items, idx, { autoplay: true }),
        }),
      );
    });
    panelHost.append(el('h2', { class: 'listen-section-heading' }, `Queue (${items.length})`), list);
  }

  async function ensureLyrics(track) {
    if (!track || lyricsCache.has(track.id)) return;
    lyricsCache.set(track.id, { loading: true, text: '', error: '' });
    render(ListenAudioEngine.getSnapshot());
    try {
      const res = await getTrackLyrics(track.id);
      const text = (res && (res.plain_lyrics || res.synced_lyrics)) || '';
      lyricsCache.set(track.id, { loading: false, text, error: text ? '' : 'No lyrics available.' });
    } catch (err) {
      lyricsCache.set(track.id, { loading: false, text: '', error: errorMessage(err) });
    }
    if (!disposed) render(ListenAudioEngine.getSnapshot());
  }

  function render(snap) {
    if (disposed || !snap) return;
    const items = Array.isArray(snap.items) ? snap.items : [];
    if (!items.length || !snap.track) {
      page.replaceChildren(
        topBar,
        emptyState({
          icon: 'listen',
          title: 'Nothing playing',
          message: 'Pick an album or song from Listen to start playback.',
        }),
      );
      return;
    }
    const track = snap.track;
    const coverKey = `${track.id}:${snap.coverUrl || ''}`;
    if (coverKey !== lastCoverKey) {
      lastCoverKey = coverKey;
      coverHost.replaceChildren(
        listenCover({ url: snap.coverUrl || track.cover_url, alt: `Cover for ${snap.title}`, title: snap.title, variant: 'now' }),
        titleEl,
        subEl,
      );
    }
    titleEl.textContent = snap.title || track.title || 'Untitled';
    subEl.textContent = [snap.artist || track.artist_name, snap.album || track.album_title].filter(Boolean).join(' · ');

    if (track.id !== lastTrackId) {
      lastTrackId = track.id;
      if (showLyrics) void ensureLyrics(track);
    }

    const duration = Number.isFinite(snap.duration) && snap.duration > 0 ? snap.duration : (track.duration_ms || 0) / 1000;
    const current = Number.isFinite(snap.currentTime) ? snap.currentTime : 0;
    scrubber.max = String(Math.max(1, duration));
    if (!dragging) scrubber.value = String(Math.min(duration, Math.max(0, current)));
    elapsedEl.textContent = formatListenTime(current * 1000) || '0:00';
    totalEl.textContent = formatListenTime(duration * 1000) || '0:00';

    const toggleBtn = button({
      label: showLyrics ? 'Queue' : 'Lyrics',
      icon: showLyrics ? 'queue' : 'list',
      variant: 'tonal',
      onClick: () => {
        showLyrics = !showLyrics;
        if (showLyrics) void ensureLyrics(track);
        render(ListenAudioEngine.getSnapshot());
      },
    });
    topBar.lastElementChild.replaceChildren(toggleBtn);

    actionsHost.replaceChildren(
      button({
        label: track.liked ? 'Favorited' : 'Favorite',
        icon: track.liked ? 'heart-filled' : 'heart',
        variant: track.liked ? 'filled' : 'tonal',
        onClick: async () => {
          const next = !track.liked;
          track.liked = next;
          render(ListenAudioEngine.getSnapshot());
          try {
            await setTrackLike(track.id, next);
          } catch (err) {
            track.liked = !next;
            showSnackbar(errorMessage(err), { variant: 'error' });
            render(ListenAudioEngine.getSnapshot());
          }
        },
      }),
      track.audio_file_id
        ? button({
            label: 'Download',
            icon: 'download',
            variant: 'outlined',
            onClick: () => triggerAudioDownload(track.audio_file_id, track.title || ''),
          })
        : null,
      track.album_id
        ? linkButton({ href: `/listen/album/${encodeURIComponent(String(track.album_id))}`, label: 'Album', icon: 'listen', variant: 'outlined' })
        : null,
    );

    const repeatLabel = snap.repeat === 'one' ? 'Repeat one' : snap.repeat === 'all' ? 'Repeat all' : 'Repeat off';
    controlsHost.replaceChildren(
      button({
        icon: 'shuffle',
        variant: snap.shuffle ? 'filled' : 'text',
        ariaLabel: snap.shuffle ? 'Shuffle on' : 'Shuffle off',
        title: snap.shuffle ? 'Shuffle on' : 'Shuffle off',
        onClick: () => ListenAudioEngine.toggleShuffle(),
      }),
      button({ icon: 'skip-prev', variant: 'tonal', ariaLabel: 'Previous track', onClick: () => ListenAudioEngine.prev() }),
      button({
        icon: snap.isPlaying ? 'pause' : 'play',
        label: snap.isPlaying ? 'Pause' : 'Play',
        variant: 'filled',
        onClick: () => {
          if (snap.isPlaying) ListenAudioEngine.pause();
          else void ListenAudioEngine.play();
        },
      }),
      button({ icon: 'skip-next', variant: 'tonal', ariaLabel: 'Next track', onClick: () => ListenAudioEngine.next() }),
      button({
        icon: 'repeat',
        variant: snap.repeat !== 'off' ? 'filled' : 'text',
        ariaLabel: repeatLabel,
        title: repeatLabel,
        onClick: () => ListenAudioEngine.cycleRepeat(),
      }),
    );

    volumeSlider.value = String(snap.muted ? 0 : (snap.volume ?? 1));
    if (!page.contains(coverHost)) {
      page.replaceChildren(topBar, coverHost, actionsHost, scrubberWrap, controlsHost, volumeWrap, panelHost);
    }
    renderPanel(snap);
  }

  const unsubscribe = ListenAudioEngine.subscribe(render);
  render(ListenAudioEngine.getSnapshot());
  return () => { disposed = true; unsubscribe(); };
}
