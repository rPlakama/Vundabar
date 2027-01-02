// Vundabar Listen Space — Library browser.
// M3 primary tabs: Artists | Albums | Songs | Years | Genres (default: Albums).
// Supports library switcher chips, search input, filter SVG popover (sort by
// name/title/artist/album/year/added/duration, asc/desc, year, genre, liked),
// facet drill-down and keyset pagination.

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

const SORT_OPTIONS = {
  artists: [
    { value: 'name', label: 'Name', defaultOrder: 'asc' },
    { value: 'albums', label: 'Albums', defaultOrder: 'desc' },
    { value: 'tracks', label: 'Songs', defaultOrder: 'desc' },
  ],
  albums: [
    { value: 'title', label: 'Name', defaultOrder: 'asc' },
    { value: 'artist', label: 'Artist', defaultOrder: 'asc' },
    { value: 'year', label: 'Year', defaultOrder: 'desc' },
    { value: 'added', label: 'Date added', defaultOrder: 'desc' },
  ],
  songs: [
    { value: 'title', label: 'Name', defaultOrder: 'asc' },
    { value: 'artist', label: 'Artist', defaultOrder: 'asc' },
    { value: 'album', label: 'Album', defaultOrder: 'asc' },
    { value: 'added', label: 'Date added', defaultOrder: 'desc' },
    { value: 'duration', label: 'Duration', defaultOrder: 'asc' },
  ],
};

function validTab(raw) {
  const value = String(raw || '').trim().toLowerCase();
  return LIBRARY_TABS.some((tab) => tab.id === value) ? value : 'albums';
}

function defaultSortFor(tab) {
  const list = SORT_OPTIONS[tab];
  return list ? list[0].value : 'title';
}

function defaultOrderFor(tab, sortValue) {
  const opt = (SORT_OPTIONS[tab] || []).find((o) => o.value === sortValue);
  return opt ? opt.defaultOrder : 'asc';
}

export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Listen Library');
  const query = ctx.query && typeof ctx.query.get === 'function' ? ctx.query : new URLSearchParams();
  const routeLibId = ctx.params && ctx.params.id ? Number(ctx.params.id) : null;

  let activeTab = validTab(query.get('tab'));
  let activeYear = query.get('year') || '';
  let activeGenre = query.get('genre') || '';
  let activeLikedOnly = query.get('liked') === '1' || query.get('liked') === 'true';
  let searchQuery = query.get('q') || '';
  let activeSort = query.get('sort') || defaultSortFor(activeTab);
  if (!(SORT_OPTIONS[activeTab] || []).some((o) => o.value === activeSort)) {
    activeSort = defaultSortFor(activeTab);
  }
  let activeOrder = query.get('order') === 'desc' || query.get('order') === 'asc'
    ? query.get('order')
    : defaultOrderFor(activeTab, activeSort);
  let filtersOpen = Boolean(activeYear || activeGenre || activeLikedOnly);

  let libraries = [];
  let availableYears = [];
  let availableGenres = [];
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
  const activeChipsHost = el('div', { class: 'listen-chips' });
  const contentHost = el('div', { class: 'listen-section' }, renderSkeleton({ kind: 'grid', count: 8 }));
  const pagerHost = el('div', { class: 'listen-pagination' });
  page.append(libChipsHost, tabsHost, filterHost, activeChipsHost, contentHost, pagerHost);
  root.appendChild(page);

  function buildLibraryHref(overrides = {}) {
    const targetLib = overrides.libId ?? libraryId;
    const base = targetLib ? `/listen/library/${encodeURIComponent(String(targetLib))}` : '/listen/libraries';
    const params = new URLSearchParams();
    const nextTab = overrides.tab ?? activeTab;
    const nextYear = overrides.year !== undefined ? overrides.year : activeYear;
    const nextGenre = overrides.genre !== undefined ? overrides.genre : activeGenre;
    const nextQ = overrides.q !== undefined ? overrides.q : searchQuery;
    const nextLiked = overrides.liked !== undefined ? overrides.liked : activeLikedOnly;
    const nextSort = overrides.sort !== undefined ? overrides.sort : activeSort;
    const nextOrder = overrides.order !== undefined ? overrides.order : activeOrder;
    if (nextTab && nextTab !== 'albums') params.set('tab', nextTab);
    if (nextYear) params.set('year', String(nextYear));
    if (nextGenre) params.set('genre', String(nextGenre));
    if (nextQ) params.set('q', String(nextQ));
    if (nextLiked && nextTab === 'songs') params.set('liked', '1');
    if (nextSort && nextSort !== defaultSortFor(nextTab)) params.set('sort', nextSort);
    if (nextOrder && nextOrder !== defaultOrderFor(nextTab, nextSort)) params.set('order', nextOrder);
    const qs = params.toString();
    return qs ? `${base}?${qs}` : base;
  }

  function syncUrl() {
    if (typeof history === 'undefined' || !history.replaceState) return;
    history.replaceState(null, '', buildLibraryHref());
  }

  async function loadFacetOptions() {
    if (!libraryId) return;
    try {
      const [yearsRes, genresRes] = await Promise.all([
        getListenYears(libraryId).catch(() => ({ items: [] })),
        getListenGenres(libraryId).catch(() => ({ items: [] })),
      ]);
      if (disposed) return;
      availableYears = Array.isArray(yearsRes && yearsRes.items) ? yearsRes.items : [];
      availableGenres = Array.isArray(genresRes && genresRes.items) ? genresRes.items : [];
      renderFilterBar();
    } catch {
      /* keep current facet lists */
    }
  }

  function switchTab(nextId) {
    activeTab = validTab(nextId);
    if (!(SORT_OPTIONS[activeTab] || []).some((o) => o.value === activeSort)) {
      activeSort = defaultSortFor(activeTab);
      activeOrder = defaultOrderFor(activeTab, activeSort);
    }
    syncUrl();
    renderFilterBar();
    void loadContent(true);
  }

  function renderTabs() {
    tabsHost.replaceChildren(
      tabs({
        items: LIBRARY_TABS,
        active: activeTab,
        label: 'Library sections',
        onSelect: (nextId) => switchTab(nextId),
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
            void loadFacetOptions();
            void loadContent(true);
          },
        }),
      );
    }
  }

  function renderActiveChips() {
    activeChipsHost.replaceChildren();
    const showFacetChips = activeTab === 'albums' || activeTab === 'songs';
    if (showFacetChips && activeYear) {
      activeChipsHost.appendChild(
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
    if (showFacetChips && activeGenre) {
      activeChipsHost.appendChild(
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
    if (activeTab === 'songs' && activeLikedOnly) {
      activeChipsHost.appendChild(
        button({
          label: 'Favorites only ×',
          variant: 'tonal',
          onClick: () => {
            activeLikedOnly = false;
            syncUrl();
            renderFilterBar();
            void loadContent(true);
          },
        }),
      );
    }
    if (searchQuery) {
      activeChipsHost.appendChild(
        button({
          label: `“${searchQuery}” ×`,
          variant: 'outlined',
          onClick: () => {
            searchQuery = '';
            syncUrl();
            renderFilterBar();
            void loadContent(true);
          },
        }),
      );
    }
  }

  function renderFilterBar() {
    filterHost.replaceChildren();
    renderActiveChips();
    const sortList = SORT_OPTIONS[activeTab];
    if (!sortList) return;

    const input = el('input', {
      type: 'search',
      class: 'field-input',
      placeholder: `Search ${activeTab}…`,
      value: searchQuery,
      'aria-label': `Search ${activeTab}`,
    });
    const hasFilter = Boolean(activeYear || activeGenre || (activeTab === 'songs' && activeLikedOnly));
    const filterBtn = button({
      icon: 'filter',
      variant: filtersOpen || hasFilter ? 'filled' : 'tonal',
      className: 'listen-filter-toggle',
      ariaLabel: 'Filter and sort',
      title: 'Filter and sort',
      onClick: () => {
        filtersOpen = !filtersOpen;
        renderFilterBar();
      },
    });
    filterBtn.setAttribute('aria-expanded', filtersOpen ? 'true' : 'false');

    const form = el(
      'form',
      {
        class: 'listen-search-form',
        onSubmit: (event) => {
          event.preventDefault();
          searchQuery = input.value.trim();
          syncUrl();
          renderActiveChips();
          void loadContent(true);
        },
      },
      input,
      filterBtn,
    );
    filterHost.appendChild(form);

    if (!filtersOpen) return;

    const panel = el('div', { class: 'listen-filter-panel', role: 'region', 'aria-label': 'Filter and sort options' });

    // Sort by select
    const sortSelect = el('select', { class: 'field-input', id: 'listen-sort-select' });
    for (const opt of sortList) {
      const optionEl = el('option', { value: opt.value }, opt.label);
      if (opt.value === activeSort) optionEl.selected = true;
      sortSelect.appendChild(optionEl);
    }
    sortSelect.addEventListener('change', () => {
      activeSort = sortSelect.value;
      activeOrder = defaultOrderFor(activeTab, activeSort);
      syncUrl();
      renderFilterBar();
      void loadContent(true);
    });
    panel.appendChild(
      el('div', { class: 'listen-filter-field' }, el('label', { for: 'listen-sort-select' }, 'Sort by'), sortSelect),
    );

    // Order toggle
    const orderSelect = el('select', { class: 'field-input', id: 'listen-order-select' });
    const ascOpt = el('option', { value: 'asc' }, 'Ascending');
    const descOpt = el('option', { value: 'desc' }, 'Descending');
    if (activeOrder === 'desc') descOpt.selected = true;
    else ascOpt.selected = true;
    orderSelect.append(ascOpt, descOpt);
    orderSelect.addEventListener('change', () => {
      activeOrder = orderSelect.value === 'desc' ? 'desc' : 'asc';
      syncUrl();
      void loadContent(true);
    });
    panel.appendChild(
      el('div', { class: 'listen-filter-field' }, el('label', { for: 'listen-order-select' }, 'Order'), orderSelect),
    );

    if (activeTab === 'albums' || activeTab === 'songs') {
      const yearSelect = el('select', { class: 'field-input', id: 'listen-year-select' });
      yearSelect.appendChild(el('option', { value: '' }, 'All years'));
      for (const y of availableYears) {
        const optionEl = el('option', { value: y.value }, `${y.label} (${y.album_count})`);
        if (y.value === activeYear) optionEl.selected = true;
        yearSelect.appendChild(optionEl);
      }
      yearSelect.addEventListener('change', () => {
        activeYear = yearSelect.value;
        syncUrl();
        renderActiveChips();
        void loadContent(true);
      });
      panel.appendChild(
        el('div', { class: 'listen-filter-field' }, el('label', { for: 'listen-year-select' }, 'Year'), yearSelect),
      );

      const genreSelect = el('select', { class: 'field-input', id: 'listen-genre-select' });
      genreSelect.appendChild(el('option', { value: '' }, 'All genres'));
      for (const g of availableGenres) {
        const optionEl = el('option', { value: g.value }, `${g.label} (${g.track_count})`);
        if (g.value === activeGenre) optionEl.selected = true;
        genreSelect.appendChild(optionEl);
      }
      genreSelect.addEventListener('change', () => {
        activeGenre = genreSelect.value;
        syncUrl();
        renderActiveChips();
        void loadContent(true);
      });
      panel.appendChild(
        el('div', { class: 'listen-filter-field' }, el('label', { for: 'listen-genre-select' }, 'Genre'), genreSelect),
      );
    }

    const actions = el('div', { class: 'listen-filter-actions' });
    if (activeTab === 'songs') {
      actions.appendChild(
        button({
          label: activeLikedOnly ? 'Favorites only' : 'All songs',
          icon: activeLikedOnly ? 'heart-filled' : 'heart',
          variant: activeLikedOnly ? 'filled' : 'outlined',
          onClick: () => {
            activeLikedOnly = !activeLikedOnly;
            syncUrl();
            renderFilterBar();
            void loadContent(true);
          },
        }),
      );
    }
    actions.appendChild(
      button({
        label: 'Clear',
        variant: 'text',
        onClick: () => {
          searchQuery = '';
          activeYear = '';
          activeGenre = '';
          activeLikedOnly = false;
          activeSort = defaultSortFor(activeTab);
          activeOrder = defaultOrderFor(activeTab, activeSort);
          syncUrl();
          renderFilterBar();
          void loadContent(true);
        },
      }),
    );
    panel.appendChild(actions);
    filterHost.appendChild(panel);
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
          sort: activeSort,
          order: activeOrder,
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
          sort: activeSort,
          order: activeOrder,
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
          sort: activeSort,
          order: activeOrder,
          q: searchQuery || undefined,
          year: activeYear || undefined,
          genre: activeGenre || undefined,
          liked: activeLikedOnly ? true : undefined,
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
        availableYears = items;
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
        availableGenres = items;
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
    await Promise.all([loadFacetOptions(), loadContent(true)]);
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
