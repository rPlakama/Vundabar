// Vundabar Read Space — Read libraries index (`/read/libraries`) and typed
// library browser (`/read/library/:id`).
//
// Library browser: contextual Primary Tabs (`Works | Series | Tags & Filters |
// Unread`), sort menu, `@tag` / `!tag` filter chips (toolbar cycles
// none → include → exclude → none; the Tags & Filters tab shows dedicated
// Include / Exclude rows), active-filter summary, a wasm-virtualised grid
// (`virtualGrid` + `mediaCard`), keyset “Load more” pagination, a client-side
// `Downloaded` filter backed by the offline ledger, and live refresh on
// `library:updated`.

import {
  el,
  button,
  emptyState,
  errorState,
  icon,
  linkButton,
  openMenu,
  renderSkeleton,
  showSnackbar,
  tabs,
  virtualGrid,
} from '../../core/components.js';
import { ledger } from '../../core/offline_ledger.js';
import * as read from './api_read.js';
import {
  SORT_OPTIONS,
  libraryKindLabel,
  normalizeSort,
  parseTagList,
  sortLabel,
  mountIndex,
  buildTagChips,
  buildFiltersPanel,
  buildSeriesGrid,
  buildDownloadedGrid,
} from './library_grid.js';

export { mountIndex };

const TAB_IDS = ['works', 'series', 'filters', 'unread'];
const LIBRARY_TABS = [
  { id: 'works', label: 'Works', icon: 'book' },
  { id: 'series', label: 'Series', icon: 'list' },
  { id: 'filters', label: 'Tags & Filters', icon: 'search' },
  { id: 'unread', label: 'Unread', icon: 'bookmark' },
];
const PAGE_LIMIT = 24;
function setButtonLabel(btn, text) {
  if (!btn) return;
  const label = btn.querySelector('.btn-label');
  if (label) label.textContent = text;
  else btn.textContent = text;
}

function revertFavoriteButton(event, title, liked) {
  const node = event && (event.currentTarget || event.target);
  const btn = node && typeof node.closest === 'function' ? node.closest('.media-card-favorite') : null;
  if (!btn) return;
  const on = Boolean(liked);
  const name = title || 'Untitled';
  btn.setAttribute('aria-pressed', on ? 'true' : 'false');
  btn.setAttribute('aria-label', on ? `Remove ${name} from favourites` : `Add ${name} to favourites`);
  btn.setAttribute('title', on ? 'Remove from favourites' : 'Add to favourites');
  btn.replaceChildren(icon(on ? 'heart-filled' : 'heart', { size: 20 }));
}

function applyLike(work, next, event) {
  const previous = Boolean(work.liked);
  work.liked = Boolean(next);
  read.likeWork(work, next).catch((err) => {
    work.liked = previous;
    revertFavoriteButton(event, work.title, previous);
    showSnackbar(read.errorMessage(err, 'Could not update your like.'), { variant: 'error' });
  });
}

/* ------------------------------------------------------------------ */
/* Library browser: /read/library/:id                                  */
/* ------------------------------------------------------------------ */
export async function mount(root, ctx) {
  const libraryId = ctx.params.id;
  const query = ctx.query;
  const initialSort = normalizeSort(query.get('sort'), query.get('order'));
  const initialTab = TAB_IDS.includes(String(query.get('tab') || '')) ? String(query.get('tab')) : 'works';

  const state = {
    tab: initialTab,
    sort: initialSort.sort,
    order: initialSort.order,
    q: String(query.get('q') || ''),
    includeTags: new Set(parseTagList(query.get('tag') || query.get('tags'))),
    excludeTags: new Set(parseTagList(query.get('exclude') || query.get('exclude_tag') || query.get('not'))),
    downloaded: query.get('downloaded') === '1',
    cursor: null,
    items: [],
    libraryName: 'Library',
    libraryKind: '',
    total: null,
  };

  let disposed = false;
  let loadToken = 0;
  let grid = null;
  let facets = { tags: [], years: [], authors: [], kinds: [] };
  let downloadedIds = new Set();
  let refreshTimer = 0;
  let moreBusy = false;
  const unsubscribers = [];
  let loadMoreBtn = null;

  // --- DOM skeleton -----------------------------------------------------------
  const page = el('div', { class: 'page read-page read-library' });
  const titleEl = el('h1', { class: 'page-title', id: 'read-library-title' }, 'Library');
  const subtitleEl = el('p', { class: 'page-subtitle' }, 'Loading library…');
  const backLink = linkButton({ href: '/read/libraries', label: 'All libraries', icon: 'back', variant: 'text', className: 'read-library-back' });
  const header = el(
    'header',
    { class: 'page-header read-library-header' },
    el('div', { class: 'page-header-main' }, titleEl, subtitleEl),
    el('div', { class: 'page-actions' }, backLink),
  );
  const tabsHost = el('div', { class: 'read-library-tabs', id: 'read-library-tabs' });
  const toolbar = el('div', { class: 'read-library-toolbar', id: 'read-library-toolbar' });
  const toolbarMain = el('div', { class: 'read-library-toolbar-main' });
  const toolbarButtons = el('div', { class: 'read-library-filter-buttons' });
  const activeFiltersEl = el('div', { class: 'read-active-filters', id: 'read-active-filters', hidden: true });
  const activeFiltersText = el('span', { class: 'read-active-filters-text' });
  const clearBtn = button({ label: 'Clear filters', icon: 'close', variant: 'text', id: 'read-library-clear', onClick: () => clearFilters() });
  activeFiltersEl.append(activeFiltersText, clearBtn);
  const sortBtn = button({
    label: 'Sort: Title A–Z',
    icon: 'chevron-down',
    variant: 'outlined',
    id: 'read-library-sort',
    onClick: () => openSortMenu(),
  });
  const downloadedChip = el(
    'button',
    {
      type: 'button',
      class: 'chip read-filter-chip',
      id: 'read-library-downloaded',
      dataset: { filter: 'downloaded' },
      'aria-pressed': 'false',
      onClick: () => toggleDownloaded(),
    },
    icon('download', { size: 18 }),
    el('span', { class: 'chip-label-text' }, 'Downloaded'),
  );
  const tagsRow = el('div', { class: 'read-chip-row read-tag-row', id: 'read-library-tags', hidden: true });
  const filtersHost = el('div', { class: 'read-facet-panel', id: 'read-library-filters', hidden: true });
  const resultsHost = el('div', { class: 'read-library-results', id: 'read-library-results' });
  const moreHost = el('div', { class: 'read-load-more', id: 'read-library-more-host', hidden: true });
  loadMoreBtn = button({ label: 'Load more', icon: 'chevron-down', variant: 'outlined', id: 'read-library-more', onClick: () => loadWorks({ append: true }) });
  moreHost.appendChild(loadMoreBtn);
  toolbarMain.append(activeFiltersEl, sortBtn);
  toolbarButtons.append(downloadedChip);
  toolbar.append(toolbarMain, toolbarButtons);
  page.append(header, tabsHost, toolbar, tagsRow, filtersHost, resultsHost, moreHost);
  root.appendChild(page);
  ctx.setTitle('Library');

  // --- URL / chrome sync --------------------------------------------------------
  function syncUrl() {
    try {
      const params = new URLSearchParams();
      if (state.tab !== 'works') params.set('tab', state.tab);
      if (state.sort !== 'title' || state.order !== 'asc') {
        params.set('sort', state.sort);
        params.set('order', state.order);
      }
      if (state.includeTags.size) params.set('tag', [...state.includeTags].join(','));
      if (state.excludeTags.size) params.set('exclude', [...state.excludeTags].join(','));
      if (state.downloaded) params.set('downloaded', '1');
      if (state.q) params.set('q', state.q);
      const qs = params.toString();
      window.history.replaceState(window.history.state, '', `/read/library/${encodeURIComponent(libraryId)}${qs ? `?${qs}` : ''}`);
    } catch {
      /* history may be unavailable (sandboxed iframe) */
    }
  }

  function updateSubtitle() {
    const parts = [];
    if (state.libraryKind) parts.push(`${state.libraryKind} library`);
    if (typeof state.total === 'number' && state.total > 0) parts.push(`${state.total} ${state.total === 1 ? 'work' : 'works'}`);
    if (state.tab === 'works' || state.tab === 'unread') parts.push(`Sorted: ${sortLabel(state.sort, state.order)}`);
    subtitleEl.textContent = parts.join(' · ') || 'Browse this library.';
  }

  function setLibraryMeta(library, pageInfo) {
    if (library && typeof library === 'object') {
      state.libraryName = library.name || 'Library';
      state.libraryKind = libraryKindLabel(library.kind);
      titleEl.textContent = state.libraryName;
      ctx.setTitle(state.libraryName || 'Library');
    }
    const total = Number(pageInfo?.total);
    if (Number.isFinite(total) && total >= 0) state.total = total;
    updateSubtitle();
  }

  function activeFilterText() {
    const parts = [];
    for (const tag of state.includeTags) parts.push(`@${tag}`);
    for (const tag of state.excludeTags) parts.push(`!${tag}`);
    if (state.downloaded) parts.push('Downloaded only');
    if (state.q) parts.push(`“${state.q}”`);
    return parts.join(' ');
  }

  function updateChrome() {
    updateSubtitle();
    const isFilters = state.tab === 'filters';
    toolbar.hidden = isFilters;
    filtersHost.hidden = !isFilters;
    resultsHost.hidden = isFilters;
    const isPagedTab = state.tab === 'works' || state.tab === 'unread';
    sortBtn.hidden = !isPagedTab || state.downloaded;
    sortBtn.setAttribute('aria-label', `Sort works — ${sortLabel(state.sort, state.order)}`);
    setButtonLabel(sortBtn, `Sort: ${sortLabel(state.sort, state.order)}`);
    downloadedChip.setAttribute('aria-pressed', state.downloaded ? 'true' : 'false');
    tagsRow.hidden = !isPagedTab || state.downloaded || !facets.tags.length;
    const filterText = activeFilterText();
    activeFiltersEl.hidden = !filterText;
    activeFiltersText.textContent = filterText ? `Filtering: ${filterText}` : '';
    clearBtn.hidden = !filterText;
    if (!isFilters) moreHost.hidden = state.downloaded || state.tab === 'series' || !state.cursor;
  }

  function renderTabs() {
    tabsHost.replaceChildren(
      tabs({
        items: LIBRARY_TABS,
        active: state.tab,
        label: 'Library sections',
        onSelect: (selection) => {
          const id = read.selectionId(selection);
          if (id && id !== state.tab) switchTab(id);
        },
      }),
    );
  }

  // --- filters ------------------------------------------------------------------
  function toggleTag(tag, mode) {
    const name = String(tag || '').trim();
    if (!name) return;
    const lower = name.toLowerCase();
    const include = new Set([...state.includeTags].filter((item) => item.toLowerCase() !== lower));
    const exclude = new Set([...state.excludeTags].filter((item) => item.toLowerCase() !== lower));
    if (mode === 'exclude') {
      if (state.excludeTags.has(name) || [...state.excludeTags].some((item) => item.toLowerCase() === lower)) {
        // already excluded -> clear
      } else {
        exclude.add(name);
      }
    } else if (mode === 'include') {
      if (!(state.includeTags.has(name) || [...state.includeTags].some((item) => item.toLowerCase() === lower))) include.add(name);
    } else {
      const wasInclude = state.includeTags.has(name) || [...state.includeTags].some((item) => item.toLowerCase() === lower);
      const wasExclude = state.excludeTags.has(name) || [...state.excludeTags].some((item) => item.toLowerCase() === lower);
      if (wasInclude) {
        include.delete(name);
        exclude.add(name);
      } else if (wasExclude) {
        exclude.delete(name);
      } else {
        include.add(name);
      }
      // Clean any casing variants that survived the filter above.
      for (const item of [...state.includeTags]) if (item.toLowerCase() === lower && !include.has(item) && !wasInclude) include.delete(item);
      for (const item of [...state.excludeTags]) if (item.toLowerCase() === lower && !exclude.has(item) && !wasExclude) exclude.delete(item);
    }
    state.includeTags = include;
    state.excludeTags = exclude;
    state.cursor = null;
    syncUrl();
    renderTagsRow();
    renderFiltersPanel();
    updateChrome();
    loadForTab();
  }

  function renderTagsRow() {
    tagsRow.replaceChildren(
      ...buildTagChips({
        tags: facets.tags,
        includeTags: state.includeTags,
        excludeTags: state.excludeTags,
        onToggle: (tag, mode) => toggleTag(tag, mode),
      }),
    );
  }

  function renderFiltersPanel() {
    const filterText = activeFilterText();
    if (!filterText && state.tab !== 'filters' && !filtersHost.childElementCount) return;
    filtersHost.replaceChildren(
      buildFiltersPanel({
        tags: facets.tags,
        authors: facets.authors,
        years: facets.years,
        includeTags: state.includeTags,
        excludeTags: state.excludeTags,
        activeText: filterText,
        onToggle: (tag, mode) => toggleTag(tag, mode),
        onClear: () => clearFilters(),
      }),
    );
  }

  function clearFilters() {
    state.includeTags = new Set();
    state.excludeTags = new Set();
    state.downloaded = false;
    state.q = '';
    state.cursor = null;
    syncUrl();
    renderTagsRow();
    renderFiltersPanel();
    updateChrome();
    loadForTab();
  }

  function toggleDownloaded() {
    state.downloaded = !state.downloaded;
    state.cursor = null;
    syncUrl();
    updateChrome();
    loadForTab();
  }

  function setSort(value) {
    const [sort, order] = String(value || '').split(':');
    const next = normalizeSort(sort, order);
    state.sort = next.sort;
    state.order = next.order;
    state.cursor = null;
    syncUrl();
    updateChrome();
    loadForTab();
  }

  function openSortMenu() {
    const current = `${state.sort}:${state.order}`;
    openMenu(
      sortBtn,
      SORT_OPTIONS.map((option) => ({
        label: `${option.value === current ? '✓ ' : ''}${option.label}`,
        icon: option.value === current ? 'check' : 'list',
        onSelect: () => setSort(option.value),
      })),
      { align: 'end', label: 'Sort works' },
    );
  }

  // --- matching / rendering helpers ------------------------------------------------
  function itemMatches(work) {
    const tags = Array.isArray(work?.tags) ? work.tags.map((tag) => String(tag).toLowerCase()) : [];
    for (const included of state.includeTags) {
      if (!tags.includes(included.toLowerCase())) return false;
    }
    for (const excluded of state.excludeTags) {
      if (tags.includes(excluded.toLowerCase())) return false;
    }
    return true;
  }

  function renderWorkCard(work) {
    const downloaded = downloadedIds.has(String(work.id));
    return read.workCard(work, {
      downloaded,
      onFavorite: (next, event) => applyLike(work, next, event),
      subtitle: [work.author, work.series_title, read.workKindLabel(work.kind)].filter(Boolean).join(' · '),
    });
  }

  function destroyGrid() {
    if (grid) {
      try {
        grid.destroy();
      } catch {
        /* ignore */
      }
      grid = null;
    }
  }

  function updateMore() {
    updateChrome();
    if (loadMoreBtn) {
      loadMoreBtn.disabled = Boolean(moreBusy);
      setButtonLabel(loadMoreBtn, moreBusy ? 'Loading…' : 'Load more');
    }
  }

  function renderWorkResults() {
    resultsHost.setAttribute('aria-busy', 'false');
    destroyGrid();
    resultsHost.textContent = '';
    if (!state.items.length) {
      const filtered = state.includeTags.size || state.excludeTags.size || state.q;
      resultsHost.appendChild(
        emptyState({
          icon: 'book',
          title: filtered ? 'No works match these filters' : 'This library has no works yet',
          message: filtered
            ? 'Try removing a tag filter or clearing the active filters.'
            : 'Run a scan for this library from the admin dashboard, or check that the library root contains supported formats.',
          actionLabel: filtered ? 'Clear filters' : undefined,
          onAction: filtered ? () => clearFilters() : undefined,
        }),
      );
      updateMore();
      return;
    }
    const container = el('div', { class: 'read-library-grid-host' });
    resultsHost.appendChild(container);
    grid = virtualGrid({
      container,
      items: state.items,
      renderItem: renderWorkCard,
      minItemWidth: 150,
      maxColumns: 6,
      rowHeight: 300,
      gap: 16,
    });
    updateMore();
  }

  function renderSeriesResults(groups) {
    resultsHost.setAttribute('aria-busy', 'false');
    destroyGrid();
    resultsHost.textContent = '';
    resultsHost.appendChild(buildSeriesGrid(groups, { onBrowseWorks: () => switchTab('works') }));
    updateMore();
  }

  function renderLoadError(err, retry, { notFound = false } = {}) {
    resultsHost.setAttribute('aria-busy', 'false');
    destroyGrid();
    resultsHost.textContent = '';
    updateMore();
    if (notFound) {
      titleEl.textContent = 'Library not found';
      ctx.setTitle('Library not found');
      subtitleEl.textContent = 'This library may have been removed, or your account may not have access to it.';
    }
    resultsHost.appendChild(
      el(
        'div',
        { class: 'stack' },
        errorState({
          title: notFound ? 'This library is unavailable' : 'Could not load this library',
          message: read.errorMessage(err, 'The library could not be loaded. Please try again.'),
          retry: () => loadForTab(),
        }),
        el('div', { class: 'read-actions' }, linkButton({ href: '/read/libraries', label: 'Browse all libraries', icon: 'library', variant: 'tonal' })),
      ),
    );
  }

  // --- data loading ------------------------------------------------------------------
  async function loadDownloaded() {
    const token = ++loadToken;
    destroyGrid();
    resultsHost.setAttribute('aria-busy', 'true');
    resultsHost.textContent = '';
    resultsHost.appendChild(renderSkeleton({ kind: 'grid', count: 4 }));
    moreHost.hidden = true;
    let metas = [];
    try {
      metas = await ledger.listDownloaded('read');
    } catch {
      metas = [];
    }
    if (disposed || token !== loadToken) return;
    resultsHost.setAttribute('aria-busy', 'false');
    resultsHost.textContent = '';
    const list = Array.isArray(metas) ? metas : [];
    if (!list.length) {
      resultsHost.appendChild(
        emptyState({
          icon: 'download',
          title: 'No offline downloads yet',
          message: 'Open a work and choose “Download for offline” to read it without a connection.',
          actionLabel: 'Browse libraries',
          onAction: () => ctx.navigate('/read/libraries'),
        }),
      );
      return;
    }
    const gridEl = buildDownloadedGrid(list);
    if (!gridEl) {
      resultsHost.appendChild(
        emptyState({
          icon: 'download',
          title: 'No offline downloads yet',
          message: 'Open a work and choose “Download for offline” to read it without a connection.',
          actionLabel: 'Browse libraries',
          onAction: () => ctx.navigate('/read/libraries'),
        }),
      );
      return;
    }
    resultsHost.appendChild(gridEl);
  }

  async function loadWorks({ append = false, silent = false } = {}) {
    if (append && moreBusy) return;
    if (append) {
      moreBusy = true;
      updateMore();
    } else {
      destroyGrid();
      state.items = [];
      state.cursor = null;
      if (!silent) {
        resultsHost.setAttribute('aria-busy', 'true');
        resultsHost.textContent = '';
        resultsHost.appendChild(renderSkeleton({ kind: 'grid', count: 8 }));
        moreHost.hidden = true;
      }
    }
    const token = ++loadToken;
    try {
      const params = { sort: state.sort, order: state.order, limit: PAGE_LIMIT };
      if (state.tab === 'unread') params.unread = 'true';
      if (state.includeTags.size) params.tag = [...state.includeTags][0];
      if (state.q) params.q = state.q;
      if (append && state.cursor) params.cursor = state.cursor;
      const page = await read.getLibraryWorks(libraryId, params);
      if (disposed || token !== loadToken) return;
      setLibraryMeta(page.library, page.page);
      const filtered = (Array.isArray(page.works) ? page.works : []).filter(itemMatches);
      if (append) state.items = [...state.items, ...filtered];
      else state.items = filtered;
      state.cursor = page.next_cursor || null;
      if (!append && !silent) {
        renderWorkResults();
      } else if (append) {
        if (grid) grid.update(state.items);
        else renderWorkResults();
      } else {
        renderWorkResults();
      }
      if (!append && !state.downloaded) {
        ledger.cacheJson(`library:${libraryId}`, { works: state.items, library: page.library, tab: state.tab }).catch(() => {});
      }
    } catch (err) {
      if (disposed || token !== loadToken) return;
      if (append) {
        showSnackbar(read.errorMessage(err, 'Could not load more works.'), { variant: 'error' });
      } else if (silent && state.items.length) {
        /* keep existing results; surface a calm snackbar */
        showSnackbar(read.errorMessage(err, 'Could not refresh this library.'), { variant: 'error' });
      } else if (read.isOffline() || read.isNetworkError(err)) {
        const cached = await ledger.getJson(`library:${libraryId}`).catch(() => null);
        if (cached && !disposed && token === loadToken && !append) {
          const cachedWorks = Array.isArray(cached.works) ? cached.works.filter(itemMatches) : [];
          state.items = cachedWorks;
          state.cursor = null;
          if (cached.library) setLibraryMeta(cached.library, null);
          renderWorkResults();
          resultsHost.prepend(read.offlineNote('Offline — showing cached works from this library.'));
          return;
        }
        renderLoadError(err, () => loadForTab());
      } else {
        renderLoadError(err, () => loadForTab(), { notFound: err && err.status === 404 });
      }
    } finally {
      if (append) {
        moreBusy = false;
        updateMore();
      }
    }
  }

  async function loadSeries({ silent = false } = {}) {
    if (!silent) {
      destroyGrid();
      resultsHost.setAttribute('aria-busy', 'true');
      resultsHost.textContent = '';
      resultsHost.appendChild(renderSkeleton({ kind: 'grid', count: 6 }));
      moreHost.hidden = true;
    }
    const token = ++loadToken;
    try {
      const params = {};
      if (state.includeTags.size) params.tag = [...state.includeTags][0];
      if (state.q) params.q = state.q;
      const page = await read.getLibrarySeries(libraryId, params);
      if (disposed || token !== loadToken) return;
      const list = Array.isArray(page?.series) ? page.series : [];
      setLibraryMeta(page?.library, { total: list.length });
      renderSeriesResults(list);
    } catch (err) {
      if (disposed || token !== loadToken) return;
      if (silent && resultsHost.childElementCount) {
        showSnackbar(read.errorMessage(err, 'Could not refresh this library.'), { variant: 'error' });
        return;
      }
      renderLoadError(err, () => loadForTab(), { notFound: err && err.status === 404 });
    }
  }

  function loadForTab({ silent = false } = {}) {
    if (state.downloaded && state.tab !== 'filters') return loadDownloaded();
    if (state.tab === 'series') return loadSeries({ silent });
    if (state.tab === 'filters') {
      renderFiltersPanel();
      return Promise.resolve();
    }
    return loadWorks({ silent });
  }

  function switchTab(tab) {
    if (!TAB_IDS.includes(tab) || state.tab === tab) return;
    state.tab = tab;
    state.cursor = null;
    state.items = [];
    if (tab !== 'works' && tab !== 'unread') state.downloaded = false;
    syncUrl();
    renderTabs();
    updateChrome();
    loadForTab();
  }

  // --- events ------------------------------------------------------------------------
  function scheduleRefresh() {
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => {
      refreshTimer = 0;
      if (disposed || state.tab === 'filters') return;
      if (state.downloaded) loadDownloaded();
      else loadForTab({ silent: true });
    }, 600);
  }

  try {
    const events = ctx.api || null;
    if (events && typeof events.on === 'function') {
      const offLibrary = events.on('library:updated', () => scheduleRefresh());
      if (typeof offLibrary === 'function') unsubscribers.push(offLibrary);
    }
  } catch {
    /* ignore */
  }

  // --- boot ----------------------------------------------------------------------------
  renderTabs();
  updateChrome();
  await Promise.all([
    read
      .getFacets(libraryId)
      .then((result) => {
        if (disposed) return;
        facets = {
          tags: Array.isArray(result?.tags) ? result.tags : [],
          years: Array.isArray(result?.years) ? result.years : [],
          authors: Array.isArray(result?.authors) ? result.authors : [],
          kinds: Array.isArray(result?.kinds) ? result.kinds : [],
        };
        renderTagsRow();
        renderFiltersPanel();
        updateChrome();
      })
      .catch(() => {
        /* facets are optional */
      }),
    ledger
      .listDownloaded('read')
      .then((metas) => {
        downloadedIds = new Set((Array.isArray(metas) ? metas : []).map((meta) => String(meta.workId ?? meta.work_id ?? meta.id ?? '')));
      })
      .catch(() => {
        downloadedIds = new Set();
      }),
  ]);
  if (disposed) return;
  await loadForTab();

  ctx.onDispose(() => {
    disposed = true;
    loadToken += 1;
    if (refreshTimer) clearTimeout(refreshTimer);
    destroyGrid();
    for (const off of unsubscribers) {
      try {
        if (typeof off === 'function') off();
      } catch {
        /* ignore */
      }
    }
    unsubscribers.length = 0;
  });
}

export default { mount, mountIndex };
