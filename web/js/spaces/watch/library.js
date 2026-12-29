// Vundabar Web Shell — Watch library page (`/watch/library/:id`).
//
// Contextual M3 Primary Tabs:
//   - Films/default: Items | Series | Genres & Filters | Unwatched
//   - Series/Anime:  Series | Genres & Filters | Unwatched | Items
// Items/Unwatched share a toolbar (sort menu `#watch-sort`, facet chips
// `#watch-filters`, result count, `#watch-load-more` on keyset pagination) and
// a WASM-virtualized grid (`virtualGrid` + `mediaCard`). Genres & Filters shows
// the full facet panel; filters apply to Items/Unwatched. Series loads directly
// from `GET /api/v1/watch/libraries/:id/series` with keyset pagination.
//
// Tab state persists per library in sessionStorage (seedable via `?tab=`).
// Requests are sequence-guarded so rapid filter/tab/sort changes never render
// stale data; `Load more` appends in place via `grid.update()`.
//
// `mountIndex` (`/watch/libraries`) is implemented in `home.js` alongside the
// shared library tile/filter helpers and re-exported here for the route table.

import {
  button,
  clearChildren,
  el,
  emptyState,
  errorState,
  icon,
  openMenu,
  renderSkeleton,
  setButtonBusy,
  showSnackbar,
  tabs,
  virtualGrid,
} from '../../core/components.js';
import { getFacets, getLibraryItems, listLibrarySeries } from './api_watch.js';
import {
  EMPTY_FILTERS,
  FILTER_GROUPS,
  activeFilterEntries,
  buildFiltersBar,
  isAdminContext,
  libraryErrorMessage,
  openAdminLibraries,
  seriesCard,
  toggleFavorite,
  watchCard,
} from './home.js';

export { mountLibrariesIndex as mountIndex } from './home.js';

const DEFAULT_TABS = [
  { id: 'items', label: 'Items' },
  { id: 'series', label: 'Series' },
  { id: 'filters', label: 'Genres & Filters' },
  { id: 'unwatched', label: 'Unwatched' },
];

const SERIES_TABS = [
  { id: 'series', label: 'Series' },
  { id: 'filters', label: 'Genres & Filters' },
  { id: 'unwatched', label: 'Unwatched' },
  { id: 'items', label: 'Items' },
];

function isSeriesLibrary(library) {
  const kind = String((library && library.kind) || '').toLowerCase();
  return kind === 'series' || kind === 'anime';
}

function tabsForLibrary(library) {
  return isSeriesLibrary(library) ? SERIES_TABS : DEFAULT_TABS;
}

const SORTS = [
  { key: 'title', order: 'asc', label: 'Title (A–Z)' },
  { key: 'title', order: 'desc', label: 'Title (Z–A)' },
  { key: 'year', order: 'desc', label: 'Year (Newest first)' },
  { key: 'year', order: 'asc', label: 'Year (Oldest first)' },
  { key: 'added', order: 'desc', label: 'Added (Newest first)' },
  { key: 'added', order: 'asc', label: 'Added (Oldest first)' },
  { key: 'duration', order: 'desc', label: 'Duration (Longest first)' },
  { key: 'duration', order: 'asc', label: 'Duration (Shortest first)' },
  { key: 'rating', order: 'desc', label: 'Rating (Highest first)' },
  { key: 'rating', order: 'asc', label: 'Rating (Lowest first)' },
];

const PAGE_LIMIT = 24;

function normalizeSeriesEntry(entry) {
  if (!entry || typeof entry !== 'object') return null;
  const id = Number(entry.id);
  if (!Number.isFinite(id) || id <= 0) return null;
  return {
    id,
    title: entry.title || 'Series',
    year: entry.year ?? null,
    posterUrl: entry.poster_url ?? entry.posterUrl ?? null,
    paletteSeed: entry.palette_seed ?? entry.paletteSeed ?? null,
    seasons: Number(entry.season_count ?? entry.seasons ?? 0) || 0,
    episodes: Number(entry.episode_count ?? entry.episodes ?? 0) || 0,
  };
}

function buildLoadMoreRow({ id, busy, onClick }) {
  const btn = button({ id, label: 'Load more', variant: 'tonal', icon: 'chevron-down', onClick });
  if (busy) setButtonBusy(btn, true, 'Loading…');
  return { btn, row: el('div', { class: 'watch-load-more-row' }, btn) };
}

function syncLoadMoreBtn(btn, hasMore) {
  if (!btn) return null;
  setButtonBusy(btn, false);
  if (!hasMore) {
    btn.parentNode?.parentNode?.removeChild(btn.parentNode);
    return null;
  }
  return btn;
}

function tabStorageKey(libraryId) {
  return `vundabar.watch.library.${libraryId}.tab`;
}

function readExplicitTab(ctx, libraryId) {
  let fromQuery = '';
  try {
    fromQuery = ctx.query && typeof ctx.query.get === 'function' ? ctx.query.get('tab') || '' : '';
  } catch {
    fromQuery = '';
  }
  if (DEFAULT_TABS.some((tab) => tab.id === fromQuery)) return fromQuery;
  try {
    const saved = window.sessionStorage.getItem(tabStorageKey(libraryId));
    if (DEFAULT_TABS.some((tab) => tab.id === saved)) return saved;
  } catch {
    /* storage unavailable */
  }
  return null;
}

/**
 * Mount one Watch library page.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context (`ctx.params.id` = library id)
 */
export async function mount(root, ctx = {}) {
  const libraryId = Number(ctx.params && ctx.params.id);
  const validId = Number.isInteger(libraryId) && libraryId > 0;
  ctx.setTitle?.('Library');

  const explicitTab = validId ? readExplicitTab(ctx, libraryId) : null;
  let appliedSeriesDefault = false;

  const state = {
    tab: explicitTab || 'items',
    sort: 'title',
    order: 'asc',
    filters: { ...EMPTY_FILTERS },
    library: null,
    items: [],
    total: null,
    nextCursor: null,
    loading: true,
    loadingMore: false,
    error: null,
    facets: null,
    facetsLoading: false,
    facetsFailed: false,
    series: { loaded: false, loading: false, loadingMore: false, error: null, items: [], nextCursor: null },
  };

  let disposed = false;
  let requestSeq = 0;
  let seriesRequestSeq = 0;
  let grid = null;
  let loadMoreBtn = null;
  let seriesLoadMoreBtn = null;
  let sortBtnRef = null;
  let pendingFilterFocus = null;

  const headerHost = el('div', { class: 'watch-lib-header-host', id: 'watch-library-header' });
  const tabsHost = el('div', { class: 'watch-lib-tabs-host', id: 'watch-library-tabs-host' });
  const content = el('div', { class: 'watch-lib-content', id: 'watch-library-content', 'aria-busy': 'true' });
  const page = el('div', { class: 'page watch-library-page', id: 'watch-library' }, headerHost, tabsHost, content);
  root.append(page);

  function destroyGrid() {
    if (grid) {
      try {
        grid.destroy();
      } catch {
        /* ignore */
      }
      grid = null;
    }
    loadMoreBtn = null;
  }

  function dispose() {
    if (disposed) return;
    disposed = true;
    requestSeq += 1;
    seriesRequestSeq += 1;
    seriesLoadMoreBtn = null;
    destroyGrid();
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  // --- Header & tabs ----------------------------------------------------------

  function renderHeader() {
    const lib = state.library;
    const name = (lib && lib.name) || 'Library';
    const kind = lib ? libraryKindLabelOf(lib) : '';
    let count = state.total;
    if ((count === null || count === undefined) && lib && lib.entry_count !== null && lib.entry_count !== undefined) {
      count = Number(lib.entry_count);
    }
    const hasCount = count !== null && count !== undefined && Number.isFinite(Number(count));
    const meta = [kind, hasCount ? `${Number(count)} ${Number(count) === 1 ? 'title' : 'titles'}` : '']
      .filter(Boolean)
      .join(' · ');
    headerHost.replaceChildren(
      el(
        'header',
        { class: 'page-header watch-lib-header' },
        el(
          'div',
          { class: 'page-header-main' },
          el('h1', { class: 'page-title', id: 'watch-library-title' }, name),
          el('p', { class: 'page-subtitle' }, meta || 'Browse titles in this library.'),
        ),
        el(
          'div',
          { class: 'page-actions' },
          el('a', { class: 'btn btn--text', href: '/watch/libraries' }, icon('back', { size: 18 }), el('span', {}, 'All libraries')),
        ),
      ),
    );
    if (lib && lib.name) ctx.setTitle?.(lib.name);
  }

  function libraryKindLabelOf(lib) {
    const labels = { films: 'Films', series: 'Series', anime: 'Anime', manga: 'Manga', novels: 'Novels', books: 'Books' };
    return labels[String((lib && lib.kind) || '')] || 'Library';
  }

  function renderTabs() {
    if (!validId) {
      clearChildren(tabsHost);
      return;
    }
    const hadFocus = tabsHost.contains(document.activeElement);
    clearChildren(tabsHost);
    tabsHost.append(
      tabs({
        id: 'watch-library-tabs',
        label: 'Library sections',
        items: tabsForLibrary(state.library),
        active: state.tab,
        onSelect: (value) => {
          const id = typeof value === 'string' ? value : value && value.id;
          switchTab(id);
        },
      }),
    );
    if (hadFocus) {
      const active = [...tabsHost.querySelectorAll('[role="tab"]')].find((node) => node.getAttribute('aria-selected') === 'true');
      if (active && typeof active.focus === 'function') active.focus({ preventScroll: true });
    }
  }

  function switchTab(id) {
    if (!DEFAULT_TABS.some((tab) => tab.id === id)) return;
    appliedSeriesDefault = true;
    const changed = state.tab !== id;
    state.tab = id;
    try {
      window.sessionStorage.setItem(tabStorageKey(libraryId), id);
    } catch {
      /* storage unavailable */
    }
    renderTabs();
    if (!changed && id !== 'series') {
      renderContent();
      return;
    }
    if (id === 'items' || id === 'unwatched') {
      void loadItems();
    } else if (id === 'series') {
      if (!state.series.loaded || state.series.error) void loadSeries();
      else renderContent();
    } else {
      renderContent();
    }
  }

  // --- Filters ------------------------------------------------------------------

  function applyFilterChange(nextFilters, focusTarget) {
    state.filters = nextFilters;
    pendingFilterFocus = focusTarget || null;
    state.series.loaded = false;
    if (state.tab === 'filters') renderContent();
    else if (state.tab === 'series') void loadSeries();
    else void loadItems();
  }

  function setFilter(key, value, selected) {
    const next = { ...state.filters, [key]: selected ? '' : value };
    applyFilterChange(next, selected ? null : { key, value: String(value) });
  }

  function clearFilters() {
    applyFilterChange({ ...EMPTY_FILTERS }, null);
  }

  function buildFilters({ full = false } = {}) {
    return buildFiltersBar({
      filters: state.filters,
      facets: state.facets,
      facetsFailed: state.facetsFailed,
      full,
      onToggle: (key, value, selected) => setFilter(key, value, selected),
      onClear: () => clearFilters(),
      onRemove: (key) => applyFilterChange({ ...state.filters, [key]: '' }, null),
      onRetryFacets: () => {
        state.facetsFailed = false;
        void loadFacets();
      },
    });
  }

  function refreshFiltersUi() {
    const host = content.querySelector('#watch-filters');
    if (!host || !host.parentNode) return false;
    try {
      host.parentNode.replaceChild(buildFilters({ full: state.tab === 'filters' }), host);
      return true;
    } catch {
      return false;
    }
  }

  // --- Toolbar -------------------------------------------------------------------

  function sortEntry() {
    return SORTS.find((entry) => entry.key === state.sort && entry.order === state.order) || SORTS[0];
  }

  function countText() {
    if (state.loading) return 'Loading titles…';
    const total = state.total !== null && state.total !== undefined ? Number(state.total) : state.items.length;
    const label = `${total} ${total === 1 ? 'title' : 'titles'}`;
    const active = activeFilterEntries(state.filters).length;
    if (active) return `${label} · ${active} filter${active === 1 ? '' : 's'} active`;
    if (state.tab === 'unwatched') return `${label} unwatched`;
    return label;
  }

  function openSortMenu() {
    const anchor = content.querySelector('#watch-sort') || (sortBtnRef && sortBtnRef.isConnected ? sortBtnRef : null);
    if (!anchor) return;
    const current = sortEntry();
    openMenu(
      anchor,
      SORTS.map((entry) => ({
        label: entry.label,
        icon: entry.key === current.key && entry.order === current.order ? 'check' : undefined,
        onSelect: () => {
          if (entry.key === state.sort && entry.order === state.order) return;
          state.sort = entry.key;
          state.order = entry.order;
          state.series.loaded = false;
          void loadItems();
        },
      })),
      { align: 'start', label: 'Sort titles' },
    );
  }

  function buildToolbar() {
    const sortBtn = button({
      id: 'watch-sort',
      label: `Sort: ${sortEntry().label}`,
      variant: 'outlined',
      icon: 'list',
      onClick: () => openSortMenu(),
    });
    sortBtn.setAttribute('aria-haspopup', 'menu');
    sortBtn.setAttribute('aria-expanded', 'false');
    sortBtn.setAttribute('aria-label', `Sort titles: ${sortEntry().label}`);
    sortBtnRef = sortBtn;
    const filtersBtn = button({
      id: 'watch-open-filters',
      label: 'All filters',
      variant: 'text',
      icon: 'chevron-right',
      onClick: () => switchTab('filters'),
    });
    return el(
      'div',
      { class: 'watch-toolbar', role: 'group', 'aria-label': 'Sort and filter titles' },
      el('div', { class: 'watch-toolbar-group' }, sortBtn, filtersBtn),
      el('p', { class: 'watch-result-count muted', id: 'watch-result-count', role: 'status', 'aria-live': 'polite' }, countText()),
    );
  }

  // --- Filters tab ------------------------------------------------------------------

  function buildFiltersTab() {
    const actives = activeFilterEntries(state.filters);
    return el(
      'div',
      { class: 'watch-filters-panel', id: 'watch-filters-panel' },
      el(
        'div',
        { class: 'watch-section-intro' },
        el('h2', { class: 'section-title' }, 'Genres & Filters'),
        el('p', { class: 'muted' }, 'Combine facets to narrow this library. Filters apply to the Items and Unwatched tabs.'),
      ),
      buildFilters({ full: true }),
      el(
        'div',
        { class: 'watch-filters-actions' },
        button({
          id: 'watch-apply-filters',
          label: actives.length ? `Show matching titles (${actives.length})` : 'Show all titles',
          variant: 'filled',
          icon: 'grid',
          onClick: () => switchTab('items'),
        }),
        actives.length
          ? button({
              id: 'watch-clear-filters-panel',
              label: 'Clear filters',
              variant: 'text',
              icon: 'close',
              onClick: () => clearFilters(),
            })
          : null,
      ),
    );
  }

  // --- Series tab ---------------------------------------------------------------------

  function buildSeriesRegion() {
    const region = el('div', { class: 'watch-series-region' },
      el('div', { class: 'watch-section-intro' },
        el('h2', { class: 'section-title' }, 'Series'),
        el('p', { class: 'muted' }, 'Series with episodes in this library.'),
      ),
    );
    seriesLoadMoreBtn = null;
    if (state.series.loading) {
      region.append(renderSkeleton({ kind: 'grid', count: 6 }));
      return region;
    }
    if (state.series.error) {
      region.append(errorState({
        title: 'Could not load series',
        message: libraryErrorMessage(state.series.error),
        retry: () => { void loadSeries(); },
      }));
      return region;
    }
    if (!state.series.items.length) {
      region.append(emptyState({
        icon: 'tv',
        title: 'No series in this library',
        message: 'Series appear here when episode files are grouped under a show folder. Films are listed under Items.',
        actionLabel: 'Show all titles',
        onAction: () => switchTab('items'),
      }));
      return region;
    }
    region.append(el('div', { class: 'watch-series-grid', id: 'watch-series-grid' }, ...state.series.items.map((series) => seriesCard(series))));
    if (state.series.nextCursor) {
      const more = buildLoadMoreRow({ id: 'watch-series-load-more', busy: state.series.loadingMore, onClick: () => { void loadSeries({ append: true }); } });
      seriesLoadMoreBtn = more.btn;
      region.append(more.row);
    }
    return region;
  }

  async function loadSeries({ append = false } = {}) {
    if (!validId || (append && (state.series.loadingMore || !state.series.nextCursor))) return;
    const seq = ++seriesRequestSeq;
    const query = buildQuery(append ? state.series.nextCursor : null);
    if (append) {
      state.series = { ...state.series, loadingMore: true };
      if (seriesLoadMoreBtn) setButtonBusy(seriesLoadMoreBtn, true, 'Loading…');
    } else {
      state.series = { loaded: false, loading: true, loadingMore: false, error: null, items: [], nextCursor: null };
      if (state.tab === 'series') renderContent();
    }
    try {
      const page = await listLibrarySeries(libraryId, query);
      if (disposed || seq !== seriesRequestSeq) return;
      if (!append) {
        if (page && page.library) state.library = page.library;
        renderHeader();
        renderTabs();
        if (!state.facets && !state.facetsLoading && !state.facetsFailed) void loadFacets();
      }
      const incoming = (Array.isArray(page && page.items) ? page.items : []).map(normalizeSeriesEntry).filter(Boolean);
      const nextCursor = (page && page.next_cursor) || (page && page.page && page.page.next_cursor) || null;
      state.series = {
        loaded: true,
        loading: false,
        loadingMore: false,
        error: null,
        items: append ? [...state.series.items, ...incoming] : incoming,
        nextCursor,
      };
      const gridHost = append ? content.querySelector('#watch-series-grid') : null;
      if (gridHost && incoming.length) {
        for (const series of incoming) gridHost.append(seriesCard(series));
        seriesLoadMoreBtn = syncLoadMoreBtn(seriesLoadMoreBtn, nextCursor);
      } else if (state.tab === 'series') {
        renderContent();
      }
    } catch (error) {
      if (disposed || seq !== seriesRequestSeq) return;
      state.series = append
        ? { ...state.series, loadingMore: false }
        : { ...state.series, loading: false, loadingMore: false, error };
      if (append) {
        if (seriesLoadMoreBtn) setButtonBusy(seriesLoadMoreBtn, false);
        showSnackbar('Could not load more series. Please try again.', { variant: 'error' });
      } else if (state.tab === 'series') {
        renderContent();
      }
    }
  }

  // --- Items / Unwatched region ---------------------------------------------------------

  function buildItemsEmpty() {
    const filtered = activeFilterEntries(state.filters).length > 0;
    if (filtered) {
      return emptyState({
        icon: 'search',
        title: 'No titles match these filters',
        message: 'Try removing a filter or choosing a different combination of facets.',
        actionLabel: 'Clear filters',
        onAction: () => clearFilters(),
      });
    }
    if (state.tab === 'unwatched') {
      return emptyState({
        icon: 'check',
        title: 'You are all caught up',
        message: 'No unwatched titles remain in this library. Switch to Items to browse everything.',
        actionLabel: 'Show all titles',
        onAction: () => switchTab('items'),
      });
    }
    const admin = isAdminContext(ctx);
    return emptyState({
      icon: 'library',
      title: 'No titles in this library yet',
      message: admin
        ? 'Scan this library from Admin → Libraries to discover films and series.'
        : 'An administrator can scan this library to add films and series.',
      ...(admin ? { actionLabel: 'Open Admin libraries', onAction: () => openAdminLibraries(ctx) } : {}),
    });
  }

  function buildItemsRegion() {
    const region = el('div', { class: 'watch-items-region' });
    if (state.error) {
      region.append(
        errorState({
          title: 'Could not load this library',
          message: libraryErrorMessage(state.error),
          retry: () => {
            void loadItems();
          },
        }),
      );
      return region;
    }
    region.append(buildToolbar());
    region.append(buildFilters({ full: false }));
    if (state.loading) {
      region.append(renderSkeleton({ kind: 'grid', count: 8 }));
      return region;
    }
    if (!state.items.length) {
      region.append(buildItemsEmpty());
      return region;
    }
    region.append(el('div', { class: 'watch-grid-host', id: 'watch-grid-host' }));
    if (state.nextCursor) {
      const more = buildLoadMoreRow({ id: 'watch-load-more', busy: state.loadingMore, onClick: () => { void loadItems({ append: true }); } });
      loadMoreBtn = more.btn;
      region.append(more.row);
    }
    return region;
  }

  // --- Content rendering -------------------------------------------------------------------

  function restoreFilterFocus() {
    if (!pendingFilterFocus) return;
    const target = pendingFilterFocus;
    pendingFilterFocus = null;
    try {
      const nodes = [...content.querySelectorAll('[data-filter-key]')];
      const match = nodes.find((node) => node.dataset.filterKey === target.key && node.dataset.filterValue === target.value);
      if (match && typeof match.focus === 'function') match.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  function renderContent() {
    destroyGrid();
    clearChildren(content);
    if (!validId) {
      content.setAttribute('aria-busy', 'false');
      content.append(
        errorState({
          title: 'Library not found',
          message: 'This library link is not valid. Open Libraries to choose one of your Watch libraries.',
          retry: () => {
            if (typeof ctx.rerender === 'function') ctx.rerender();
          },
        }),
      );
      return;
    }
    const busy = state.tab === 'series' ? state.series.loading : state.loading;
    content.setAttribute('aria-busy', busy ? 'true' : 'false');
    let region;
    if (state.tab === 'series') region = buildSeriesRegion();
    else if (state.tab === 'filters') region = buildFiltersTab();
    else region = buildItemsRegion();
    content.append(region);

    if ((state.tab === 'items' || state.tab === 'unwatched') && !state.loading && !state.error && state.items.length) {
      const host = content.querySelector('#watch-grid-host');
      if (host) {
        grid = virtualGrid({
          container: host,
          items: state.items,
          renderItem: (card) => watchCard(card, { onFavorite: (next, event) => toggleFavorite(card, next, event) }),
          minItemWidth: 168,
          maxColumns: 6,
          rowHeight: 280,
          gap: 16,
          overscan: 2,
        });
      }
    }
    if (pendingFilterFocus) restoreFilterFocus();
  }

  function updateListUi() {
    const count = content.querySelector('#watch-result-count');
    if (count) count.textContent = countText();
    loadMoreBtn = syncLoadMoreBtn(loadMoreBtn, state.nextCursor);
  }

  // --- Data loading ---------------------------------------------------------------------------

  function buildQuery(cursor) {
    const query = { sort: state.sort, order: state.order, limit: PAGE_LIMIT };
    if (state.tab === 'unwatched') query.unwatched = 'true';
    for (const group of FILTER_GROUPS) {
      const value = state.filters[group.key];
      if (value === '' || value === null || value === undefined) continue;
      query[group.key] = group.key === 'year' ? Number(value) : value;
    }
    if (cursor) query.cursor = cursor;
    return query;
  }

  async function loadFacets() {
    if (!validId || state.facetsLoading) return;
    state.facetsLoading = true;
    try {
      const data = await getFacets(libraryId);
      if (disposed) return;
      state.facets = data && typeof data === 'object' ? data : null;
      state.facetsFailed = !state.facets;
      state.facetsLoading = false;
      if (!refreshFiltersUi() && state.tab === 'filters') renderContent();
    } catch {
      if (disposed) return;
      state.facetsLoading = false;
      state.facetsFailed = true;
      if (!refreshFiltersUi() && state.tab === 'filters') renderContent();
    }
  }

  async function loadItems({ append = false } = {}) {
    if (!validId) return;
    if (append && (state.loadingMore || !state.nextCursor)) return;
    const seq = ++requestSeq;
    const query = buildQuery(append ? state.nextCursor : null);
    if (append) {
      state.loadingMore = true;
      if (loadMoreBtn) setButtonBusy(loadMoreBtn, true, 'Loading…');
    } else {
      state.loading = true;
      state.loadingMore = false;
      state.error = null;
      state.items = [];
      state.nextCursor = null;
      renderContent();
    }
    try {
      const page = await getLibraryItems(libraryId, query);
      if (disposed || seq !== requestSeq) return;
      const incoming = Array.isArray(page && page.items) ? page.items : [];
      const nextCursor = (page && page.next_cursor) || (page && page.page && page.page.next_cursor) || null;
      if (page && page.library) state.library = page.library;
      if (page && page.page && page.page.total !== null && page.page.total !== undefined) state.total = Number(page.page.total);
      state.loading = false;
      state.loadingMore = false;
      state.error = null;
      if (append) {
        state.items = [...state.items, ...incoming];
        state.nextCursor = nextCursor;
        if (grid) grid.update(state.items);
        else renderContent();
        updateListUi();
      } else {
        state.items = incoming;
        state.nextCursor = nextCursor;
        renderHeader();
        if (!state.facets && !state.facetsLoading && !state.facetsFailed) void loadFacets();
        if (!explicitTab && !appliedSeriesDefault && isSeriesLibrary(state.library)) {
          appliedSeriesDefault = true;
          state.tab = 'series';
          renderTabs();
          void loadSeries();
          return;
        }
        renderTabs();
        renderContent();
      }
    } catch (error) {
      if (disposed || seq !== requestSeq) return;
      state.loading = false;
      state.loadingMore = false;
      if (append) {
        if (loadMoreBtn) setButtonBusy(loadMoreBtn, false);
        showSnackbar('Could not load more titles. Please try again.', { variant: 'error' });
      } else {
        state.error = error;
        renderContent();
      }
    }
  }

  // --- Boot ------------------------------------------------------------------------------------

  renderHeader();
  if (!validId) {
    renderContent();
    return;
  }
  renderTabs();
  if (state.tab === 'series') {
    await loadSeries();
  } else {
    await loadItems();
  }
}

export default { mount };
