// Vundabar Listen Space — Home view.
// Displays Albums prominently as the default primary view, with library filter
// chips when multiple Listen libraries exist, plus Continue Listening and
// Recently Added Songs below.

import {
  button,
  el,
  emptyState,
  errorState,
  linkButton,
  renderSkeleton,
} from '../../core/components.js';
import { ListenAudioEngine } from '../../listen/audio_engine.js';
import {
  errorMessage,
  getListenHome,
  listListenAlbums,
  playListenQueue,
  setTrackLike,
} from './api_listen.js';
import { albumCard, trackRow } from './cards.js';

export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Listen');
  const page = el('div', { class: 'page listen-page' });
  const header = el(
    'div',
    { class: 'page-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title' }, 'Listen'),
      el('p', { class: 'page-subtitle' }, 'Albums across your music libraries'),
    ),
    linkButton({ href: '/listen/libraries', label: 'Library', icon: 'library', variant: 'tonal' }),
  );
  const body = el('div', { class: 'listen-page' }, renderSkeleton({ kind: 'grid', count: 8 }));
  page.append(header, body);
  root.appendChild(page);

  let disposed = false;
  let homeData = null;
  let activeLibraryId = null;
  let trackRowsWrap = null;
  let continueWrap = null;
  let unsubscribe = () => {};

  function renderTrackSection(title, tracks, host) {
    host.replaceChildren();
    if (!tracks.length) return;
    const snap = ListenAudioEngine.getSnapshot();
    const list = el('div', { class: 'listen-track-list', role: 'list' });
    tracks.forEach((track, idx) => {
      const isCurrent = Boolean(snap.track && snap.track.id === track.id);
      list.appendChild(
        trackRow(track, {
          index: idx,
          isCurrent,
          isPlaying: isCurrent && snap.isPlaying,
          onPlay: () => playListenQueue(tracks, idx),
          onToggleLike: async (item) => {
            const next = !item.liked;
            item.liked = next;
            renderTrackSection(title, tracks, host);
            try {
              await setTrackLike(item.id, next);
            } catch {
              item.liked = !next;
              renderTrackSection(title, tracks, host);
            }
          },
        }),
      );
    });
    host.append(el('h2', { class: 'listen-section-heading' }, title), list);
  }

  async function render(libId = null) {
    if (disposed || !homeData) return;
    activeLibraryId = libId;
    const libraries = Array.isArray(homeData.libraries) ? homeData.libraries : [];
    const continueTracks = Array.isArray(homeData.continue_tracks) ? homeData.continue_tracks : [];
    const recentTracks = Array.isArray(homeData.recent_tracks) ? homeData.recent_tracks : [];
    let albums = Array.isArray(homeData.recent_albums) ? homeData.recent_albums : [];

    const hasAnything = libraries.length || albums.length || recentTracks.length || continueTracks.length;
    if (!hasAnything) {
      body.replaceChildren(
        emptyState({
          icon: 'listen',
          title: 'Your Listen space is empty',
          message: 'Add and scan a music library in the admin dashboard to browse albums here.',
        }),
      );
      return;
    }

    const targetLibId = libId ?? (libraries.length === 1 ? libraries[0].id : null);
    if (targetLibId !== null) {
      try {
        const pageRes = await listListenAlbums(targetLibId, { sort: 'added', order: 'desc', limit: 48 });
        if (disposed || activeLibraryId !== libId) return;
        albums = Array.isArray(pageRes.items) ? pageRes.items : albums;
      } catch {
        /* keep recent_albums fallback */
      }
    }

    const children = [];
    if (libraries.length > 1) {
      const chips = el('div', { class: 'listen-chips', role: 'group', 'aria-label': 'Filter by library' });
      chips.appendChild(
        button({
          label: 'All libraries',
          variant: libId === null ? 'filled' : 'outlined',
          onClick: () => void render(null),
        }),
      );
      for (const lib of libraries) {
        chips.appendChild(
          button({
            label: lib.name,
            variant: libId === lib.id ? 'filled' : 'outlined',
            onClick: () => void render(lib.id),
          }),
        );
      }
      children.push(chips);
    }

    const albumsSection = el('section', { class: 'listen-section' });
    albumsSection.appendChild(
      el('h2', { class: 'listen-section-heading' }, libId === null ? 'Albums' : (libraries.find((l) => l.id === libId)?.name || 'Albums')),
    );
    if (albums.length) {
      const grid = el('div', { class: 'listen-grid' });
      for (const album of albums) grid.appendChild(albumCard(album));
      albumsSection.appendChild(grid);
    } else {
      albumsSection.appendChild(
        emptyState({
          icon: 'listen',
          title: 'No albums yet',
          message: 'Run a scan on your music library from Admin → Libraries.',
        }),
      );
    }
    children.push(albumsSection);

    continueWrap = el('section', { class: 'listen-section' });
    if (continueTracks.length) renderTrackSection('Continue Listening', continueTracks, continueWrap);
    if (continueTracks.length) children.push(continueWrap);

    trackRowsWrap = el('section', { class: 'listen-section' });
    if (recentTracks.length) renderTrackSection('Recent Songs', recentTracks, trackRowsWrap);
    if (recentTracks.length) children.push(trackRowsWrap);

    body.replaceChildren(...children);
  }

  async function load() {
    body.replaceChildren(renderSkeleton({ kind: 'grid', count: 8 }));
    try {
      homeData = await getListenHome();
      if (disposed) return;
      await render(activeLibraryId);
    } catch (err) {
      if (disposed) return;
      body.replaceChildren(
        errorState({
          title: 'Could not load Listen Home',
          message: errorMessage(err),
          retry: () => void load(),
        }),
      );
    }
  }

  unsubscribe = ListenAudioEngine.subscribe(() => {
    if (!homeData || disposed) return;
    if (continueWrap && Array.isArray(homeData.continue_tracks) && homeData.continue_tracks.length) {
      renderTrackSection('Continue Listening', homeData.continue_tracks, continueWrap);
    }
    if (trackRowsWrap && Array.isArray(homeData.recent_tracks) && homeData.recent_tracks.length) {
      renderTrackSection('Recent Songs', homeData.recent_tracks, trackRowsWrap);
    }
  });

  await load();
  return () => {
    disposed = true;
    unsubscribe();
  };
}
