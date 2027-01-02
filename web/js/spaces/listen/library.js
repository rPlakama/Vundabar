// Vundabar Listen Space — Library browser.
// M3 primary tabs: Artists | Albums | Songs | Years | Genres (default: Albums).
// Supports library switcher chips, search filter, year/genre facet drill-down
// and keyset pagination.

import {
  button,
  el,
  emptyState,
  errorState,
  renderSkeleton,
  tabs,
} from '../../core/components.js';
import { ListenAudioEngine } from '../../listen/audio_engine.js';
import {
  errorMessage,
  getListenGenres,
  getListenYears,
  listListenAlbums,
  listListenArtists,
  listListenLibraries,
  listListenTracks,
  playListenQueue,
  setTrackLike,
} from './api_listen.js';
import { albumCard, artistCard, facetCard, trackRow } from './cards.js';

const LIBRARY_TABS = [
  { id: 'artists', label: 'Artists' },
  { id: 'albums', label: 'Albums' },
  { id: 'songs', label: 'Songs' },
  { id: 'years', label: 'Years' },
  { id: 'genres', label: 'Genres' },
];

function validTab(raw) {
  const value = String(raw || '').trim().toLowerCase();
  return LIBRARY_TABS.some((tab) => tab.id === value) ? value : 'albums';
}

export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Listen Library');
  const query = ctx.query && typeof ctx.query.get === 'function' ? ctx.query : new URLSearchParams();
  const routeLibId = ctx.params && ctx.params.id ? Number(ctx.params.id) : null;

  let activeTab = validTab(query.get('tab'));
  let activeYear = query.get('year') || '';
  let activeGenre = query.get('genre') || '';
  let searchQuery = query.get('q') || '';
  let libraries = [];
  let libraryId = Number.isFinite(routeLibId) && routeLibId > 0 ? routeLibId : null;
  let disposed = false;
  let loadSeq = 0;

  let currentItems = [];
  let nextCursor = null;

  const page = el('div', { class: 'page listen-page' });
  const headingTitle = el('h1', { class: 'page-title' }, 'Library');
  const headingSub = el('p', { class: 'page-subtitle' }, 'Artists, Albums, Songs, Years & Genres');
  page.appendChild(el('div', { class: 'page-header' }, el('div', { class: 'page-header-main' }, headingTitle, headingSub)));

  const libChipsHost = el('div', { class: 'listen-chips', role: 'group', 'aria-label': 'Music libraries' });
  const tabsHost = el('div');
  const filterHost = el('div', { class: 'listen-filter-bar' });
  const contentHost = el('div', { class: 'listen-section' }, renderSkeleton({ kind: 'grid', count: 8 }));
  const pagerHost = el('div', { class: 'listen-pagination' });
  page.append(libChipsHost, tabsHost, filterHost, contentHost, pagerHost);
  root.appendChild(page);

  function buildLibraryHref(overrides = {}) {
    const targetLib = overrides.libId ?? libraryId;
    const base = targetLib ? `/listen/library/${encodeURIComponent(String(targetLib))}` : '/listen/libraries';
    const params = new URLSearchParams();
    const nextTab = overrides.tab ?? activeTab;
    const nextYear = overrides.year !== undefined ? overrides.year : activeYear;
    const nextGenre = overrides.genre !== undefined ? overrides.genre : activeGenre;
    const nextQ = overrides.q !== undefined ? overrides.q : searchQuery;
    if (nextTab && nextTab !== 'albums') params.set('tab', nextTab);
    if (nextYear) params.set('year', String(nextYear));
    if (nextGenre) params.set('genre', String(nextGenre));
    if (nextQ) params.set('q', String(nextQ));
    const qs = params.toString();
    return qs ? `${base}?${qs}` : base;
  }

  function syncUrl() {
    if (typeof history === 'undefined' || !history.replaceState) return;
    history.replaceState(null, '', buildLibraryHref());
  }

  function renderTabs() {
    tabsHost.replaceChildren(
      tabs({
        items: LIBRARY_TABS,
        active: activeTab,
        label: 'Library sections',
        onChange: (nextId) => {
          activeTab = nextId;
          syncUrl();
          renderFilterBar();
          void loadContent(true);
        },
      }),
    );
  }

  function renderLibChips() {
    libChipsHost.replaceChildren();
    if (libraries.length <= 1) return;
    for (const lib of libraries) {
      libChipsHost.appendChild(
        button({
          label: lib.name,
          variant: lib.id === libraryId ? 'filled' : 'outlined',
          onClick: () => {
            if (libraryId === lib.id) return;
            libraryId = lib.id;
            headingTitle.textContent = lib.name;
            syncUrl();
            void loadContent(true);
          },
        }),
      );
    }
  }

  function renderFilterBar() {
    filterHost.replaceChildren();
    const showSearch = activeTab === 'artists' || activeTab === 'albums' || activeTab === 'songs';
    if (showSearch) {
      const input = el('input', {
        type: 'search',
        class: 'field-input',
        placeholder: `Filter ${activeTab}…`,
        value: searchQuery,
        'aria-label': `Filter ${activeTab}`,
      });
      const form = el(
        'form',
        {
          class: 'listen-search-form',
          onSubmit: (event) => {
            event.preventDefault();
            searchQuery = input.value.trim();
            syncUrl();
            void loadContent(true);
          },
        },
        input,
        button({ label: 'Filter', variant: 'tonal', type: 'submit' }),
      );
      filterHost.appendChild(form);
    }
    if ((activeTab === 'albums' || activeTab === 'songs') && activeYear) {
      filterHost.appendChild(
        button({
          label: `Year: ${activeYear} ×`,
          variant: 'tonal',
          onClick: () => {
            activeYear = '';
            syncUrl();
            renderFilterBar();
            void loadContent(true);
          },
        }),
      );
    }
    if ((activeTab === 'albums' || activeTab === 'songs') && activeGenre) {
      filterHost.appendChild(
        button({
          label: `Genre: ${activeGenre} ×`,
          variant: 'tonal',
          onClick: () => {
            activeGenre = '';
            syncUrl();
            renderFilterBar();
            void loadContent(true);
          },
        }),
      );
    }
  }

  function paintTracks() {
    const snap = ListenAudioEngine.getSnapshot();
    const list = el('div', { class: 'listen-track-list', role: 'list' });
    currentItems.forEach((track, idx) => {
      const isCurrent = Boolean(snap.track && snap.track.id === track.id);
      list.appendChild(
        trackRow(track, {
          index: idx,
          isCurrent,
          isPlaying: isCurrent && snap.isPlaying,
          onPlay: () => playListenQueue(currentItems, idx),
          onToggleLike: async (item) => {
            const next = !item.liked;
            item.liked = next;
            paintTracks();
            try {
              await setTrackLike(item.id, next);
            } catch {
              item.liked = !next;
              paintTracks();
            }
          },
        }),
      );
    });
    contentHost.replaceChildren(list);
  }

  function renderPager() {
    pagerHost.replaceChildren();
    if (!nextCursor) return;
    pagerHost.appendChild(
      button({
        label: 'Load more',
        variant: 'tonal',
        onClick: () => void loadContent(false),
      }),
    );
  }

  async function loadContent(reset = true) {
    if (disposed || !libraryId) return;
    const seq = ++loadSeq;
    if (reset) {
      currentItems = [];
      nextCursor = null;
      pagerHost.replaceChildren();
      contentHost.replaceChildren(renderSkeleton({ kind: activeTab === 'songs' ? 'table' : 'grid', count: 8 }));
    }
    const cursor = reset ? undefined : (nextCursor || undefined);
    try {
      if (activeTab === 'albums') {
        const res = await listListenAlbums(libraryId, {
          sort: 'title',
          order: 'asc',
          q: searchQuery || undefined,
          year: activeYear || undefined,
          genre: activeGenre || undefined,
          cursor,
          limit: 48,
        });
        if (disposed || seq !== loadSeq) return;
        currentItems = reset ? (res.items || []) : currentItems.concat(res.items || []);
        nextCursor = res.next_cursor || null;
        if (!currentItems.length) {
          contentHost.replaceChildren(emptyState({ icon: 'listen', title: 'No matching albums', message: 'Try clearing filters or scanning the library.' }));
        } else {
          const grid = el('div', { class: 'listen-grid' });
          for (const album of currentItems) grid.appendChild(albumCard(album));
          contentHost.replaceChildren(grid);
        }
      } else if (activeTab === 'artists') {
        const res = await listListenArtists(libraryId, {
          sort: 'name',
          order: 'asc',
          q: searchQuery || undefined,
          cursor,
          limit: 48,
        });
        if (disposed || seq !== loadSeq) return;
        currentItems = reset ? (res.items || []) : currentItems.concat(res.items || []);
        nextCursor = res.next_cursor || null;
        if (!currentItems.length) {
          contentHost.replaceChildren(emptyState({ icon: 'user', title: 'No matching artists', message: 'Artists appear after scanning audio files with artist tags.' }));
        } else {
          const grid = el('div', { class: 'listen-grid' });
          for (const artist of currentItems) grid.appendChild(artistCard(artist));
          contentHost.replaceChildren(grid);
        }
      } else if (activeTab === 'songs') {
        const res = await listListenTracks(libraryId, {
          sort: 'title',
          order: 'asc',
          q: searchQuery || undefined,
          year: activeYear || undefined,
          genre: activeGenre || undefined,
          cursor,
          limit: 48,
        });
        if (disposed || seq !== loadSeq) return;
        currentItems = reset ? (res.items || []) : currentItems.concat(res.items || []);
        nextCursor = res.next_cursor || null;
        if (!currentItems.length) {
          contentHost.replaceChildren(emptyState({ icon: 'listen', title: 'No matching songs', message: 'Try clearing filters or scanning the library.' }));
        } else {
          paintTracks();
        }
      } else if (activeTab === 'years') {
        const res = await getListenYears(libraryId);
        if (disposed || seq !== loadSeq) return;
        const items = res.items || [];
        nextCursor = null;
        if (!items.length) {
          contentHost.replaceChildren(emptyState({ icon: 'history', title: 'No release years yet', message: 'Years appear when scanned files carry year tags.' }));
        } else {
          const grid = el('div', { class: 'listen-facet-grid' });
          for (const facet of items) {
            grid.appendChild(facetCard(facet, { href: buildLibraryHref({ tab: 'albums', year: facet.value, genre: '' }) }));
          }
          contentHost.replaceChildren(grid);
        }
      } else if (activeTab === 'genres') {
        const res = await getListenGenres(libraryId);
        if (disposed || seq !== loadSeq) return;
        const items = res.items || [];
        nextCursor = null;
        if (!items.length) {
          contentHost.replaceChildren(emptyState({ icon: 'list', title: 'No genres yet', message: 'Genres appear when scanned files carry genre tags.' }));
        } else {
          const grid = el('div', { class: 'listen-facet-grid' });
          for (const facet of items) {
            grid.appendChild(facetCard(facet, { href: buildLibraryHref({ tab: 'albums', genre: facet.value, year: '' }) }));
          }
          contentHost.replaceChildren(grid);
        }
      }
      renderPager();
    } catch (err) {
      if (disposed || seq !== loadSeq) return;
      contentHost.replaceChildren(
        errorState({
          title: `Could not load ${activeTab}`,
          message: errorMessage(err),
          retry: () => void loadContent(reset),
        }),
      );
    }
  }

  const unsubscribe = ListenAudioEngine.subscribe(() => {
    if (!disposed && activeTab === 'songs' && currentItems.length) paintTracks();
  });

  try {
    libraries = await listListenLibraries();
    if (disposed) return;
    if (!libraries.length) {
      contentHost.replaceChildren(
        emptyState({
          icon: 'library',
          title: 'No music libraries available',
          message: 'Ask an administrator to add a Listen library in Admin → Libraries.',
        }),
      );
      return;
    }
    const found = libraries.find((l) => l.id === libraryId);
    const chosen = found || libraries[0];
    libraryId = chosen.id;
    headingTitle.textContent = chosen.name;
    renderLibChips();
    renderTabs();
    renderFilterBar();
    await loadContent(true);
  } catch (err) {
    if (disposed) return;
    contentHost.replaceChildren(
      errorState({
        title: 'Could not load music libraries',
        message: errorMessage(err),
        retry: () => void mount(root, ctx),
      }),
    );
  }

  return () => {
    disposed = true;
    unsubscribe();
  };
}
