// Vundabar Listen Space — Likes, History and Playlists placeholder views.

import {
  button,
  el,
  emptyState,
  errorState,
  linkButton,
  renderSkeleton,
  showSnackbar,
} from '../../core/components.js';
import { ListenAudioEngine } from '../../listen/audio_engine.js';
import {
  errorMessage,
  formatListenTime,
  listListenHistory,
  listListenLikes,
  playListenQueue,
  setTrackLike,
} from './api_listen.js';
import { trackRow } from './cards.js';

export async function mountLikes(root, ctx = {}) {
  ctx.setTitle?.('Liked Songs');
  const page = el('div', { class: 'page listen-page' });
  const actionsHost = el('div', { class: 'listen-entry-actions' });
  const listHost = el('div', { class: 'listen-section' }, renderSkeleton({ kind: 'table', count: 6 }));
  const pagerHost = el('div', { class: 'listen-pagination' });
  page.append(
    el('div', { class: 'page-header' }, el('div', { class: 'page-header-main' }, el('h1', { class: 'page-title' }, 'Likes'), el('p', { class: 'page-subtitle' }, 'Your favorite songs')), actionsHost),
    listHost,
    pagerHost,
  );
  root.appendChild(page);

  let disposed = false;
  let items = [];
  let nextCursor = null;

  function render() {
    if (disposed) return;
    actionsHost.replaceChildren();
    if (items.some((t) => t.stream_url)) {
      actionsHost.append(
        button({ label: 'Play all', icon: 'play', variant: 'filled', onClick: () => playListenQueue(items, 0) }),
        button({ label: 'Shuffle', icon: 'shuffle', variant: 'tonal', onClick: () => playListenQueue(items, 0, { shuffle: true }) }),
      );
    }
    if (!items.length) {
      listHost.replaceChildren(emptyState({ icon: 'likes', title: 'No liked songs yet', message: 'Tap the heart on any song to save it here.' }));
      pagerHost.replaceChildren();
      return;
    }
    const snap = ListenAudioEngine.getSnapshot();
    const list = el('div', { class: 'listen-track-list', role: 'list' });
    items.forEach((track, idx) => {
      const isCurrent = Boolean(snap.track && snap.track.id === track.id);
      list.appendChild(
        trackRow(track, {
          index: idx,
          isCurrent,
          isPlaying: isCurrent && snap.isPlaying,
          onPlay: () => playListenQueue(items, idx),
          onToggleLike: async (item) => {
            try {
              await setTrackLike(item.id, false);
              items = items.filter((t) => t.id !== item.id);
              render();
            } catch (err) {
              showSnackbar(errorMessage(err), { variant: 'error' });
            }
          },
        }),
      );
    });
    listHost.replaceChildren(list);
    pagerHost.replaceChildren();
    if (nextCursor) {
      pagerHost.appendChild(button({ label: 'Load more', variant: 'tonal', onClick: () => void load(false) }));
    }
  }

  async function load(reset = true) {
    if (reset) {
      items = [];
      nextCursor = null;
      listHost.replaceChildren(renderSkeleton({ kind: 'table', count: 6 }));
    }
    try {
      const res = await listListenLikes({ limit: 50, cursor: reset ? undefined : (nextCursor || undefined) });
      if (disposed) return;
      items = reset ? (res.items || []) : items.concat(res.items || []);
      nextCursor = (res.page && res.page.next_cursor) || null;
      render();
    } catch (err) {
      if (disposed) return;
      listHost.replaceChildren(errorState({ title: 'Could not load liked songs', message: errorMessage(err), retry: () => void load(reset) }));
    }
  }

  const unsubscribe = ListenAudioEngine.subscribe(() => { if (!disposed && items.length) render(); });
  await load(true);
  return () => { disposed = true; unsubscribe(); };
}

export async function mountHistory(root, ctx = {}) {
  ctx.setTitle?.('Listening History');
  const page = el('div', { class: 'page listen-page' });
  const listHost = el('div', { class: 'listen-section' }, renderSkeleton({ kind: 'table', count: 6 }));
  const pagerHost = el('div', { class: 'listen-pagination' });
  page.append(
    el('div', { class: 'page-header' }, el('div', { class: 'page-header-main' }, el('h1', { class: 'page-title' }, 'History'), el('p', { class: 'page-subtitle' }, 'Recently played songs'))),
    listHost,
    pagerHost,
  );
  root.appendChild(page);

  let disposed = false;
  let entries = [];
  let nextCursor = null;

  function render() {
    if (disposed) return;
    if (!entries.length) {
      listHost.replaceChildren(emptyState({ icon: 'history', title: 'No listening history yet', message: 'Played songs will appear here automatically.' }));
      pagerHost.replaceChildren();
      return;
    }
    const tracks = entries.map((e) => e.track);
    const snap = ListenAudioEngine.getSnapshot();
    const list = el('div', { class: 'listen-track-list', role: 'list' });
    entries.forEach((entry, idx) => {
      const track = entry.track;
      const isCurrent = Boolean(snap.track && snap.track.id === track.id);
      const status = entry.completed
        ? 'Played'
        : entry.position_ms > 0
          ? `Paused at ${formatListenTime(entry.position_ms)}`
          : 'Started';
      const subtitle = [status, track.artist_name || 'Unknown Artist'].filter(Boolean).join(' · ');
      list.appendChild(
        trackRow(track, {
          index: idx,
          subtitle,
          isCurrent,
          isPlaying: isCurrent && snap.isPlaying,
          onPlay: () => playListenQueue(tracks, idx),
          onToggleLike: async (item) => {
            const next = !item.liked;
            item.liked = next;
            render();
            try {
              await setTrackLike(item.id, next);
            } catch (err) {
              item.liked = !next;
              showSnackbar(errorMessage(err), { variant: 'error' });
              render();
            }
          },
        }),
      );
    });
    listHost.replaceChildren(list);
    pagerHost.replaceChildren();
    if (nextCursor) {
      pagerHost.appendChild(button({ label: 'Load more', variant: 'tonal', onClick: () => void load(false) }));
    }
  }

  async function load(reset = true) {
    if (reset) {
      entries = [];
      nextCursor = null;
      listHost.replaceChildren(renderSkeleton({ kind: 'table', count: 6 }));
    }
    try {
      const res = await listListenHistory({ limit: 50, cursor: reset ? undefined : (nextCursor || undefined) });
      if (disposed) return;
      entries = reset ? (res.items || []) : entries.concat(res.items || []);
      nextCursor = (res.page && res.page.next_cursor) || null;
      render();
    } catch (err) {
      if (disposed) return;
      listHost.replaceChildren(errorState({ title: 'Could not load history', message: errorMessage(err), retry: () => void load(reset) }));
    }
  }

  const unsubscribe = ListenAudioEngine.subscribe(() => { if (!disposed && entries.length) render(); });
  await load(true);
  return () => { disposed = true; unsubscribe(); };
}

export async function mountPlaylists(root, ctx = {}) {
  ctx.setTitle?.('Playlists');
  const empty = emptyState({
    icon: 'list',
    title: 'Playlists are not configured yet',
    message: 'Browse your albums, artists, songs, years, and genres in Library or jump into your liked songs.',
  });
  empty.appendChild(
    el(
      'div',
      { class: 'empty-state-actions' },
      linkButton({ href: '/listen/home', label: 'Albums', icon: 'home', variant: 'filled' }),
      linkButton({ href: '/listen/libraries', label: 'Library', icon: 'library', variant: 'tonal' }),
      linkButton({ href: '/listen/likes', label: 'Likes', icon: 'likes', variant: 'outlined' }),
    ),
  );
  root.appendChild(
    el(
      'div',
      { class: 'page listen-page' },
      el('div', { class: 'page-header' }, el('div', { class: 'page-header-main' }, el('h1', { class: 'page-title' }, 'Playlists'))),
      empty,
    ),
  );
}
