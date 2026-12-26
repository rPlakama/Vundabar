// Vundabar Web Shell — Watch search (`/watch/search`).
//
// Search input `#search-input` (prefilled from `?q=`), submit/Enter or 250 ms
// debounced live search against `GET /api/v1/search?space=watch&q=...`.
// Queries support hybrid text plus `@Library` / `@tag` include and
// `!@Library` / `!@tag` exclude directives (quoted multi-word names are parsed
// the same way the server does); response directives render as removable chips
// (`#search-tags`) formatted with the shared `formatTagToken` helper, and
// removing a chip strips that token from the query. The URL is kept in sync via
// `history.replaceState` (no remount → focus stays in the input). Results are
// media cards routed by `SearchHit.route` with a Film/Episode/Series badge.
// States: idle prompt (with example queries), loading, results, no-results +
// clear action, error + Retry; in-flight requests are abortable/sequence-guarded.

import {
  chip,
  clearChildren,
  el,
  emptyState,
  errorState,
  icon,
  mediaCard,
  renderSkeleton,
} from '../../core/components.js';
import { formatTagToken, normalizeQuery, stripTagToken } from '../../core/search_query.js';
import { searchWatch } from './api_watch.js';
import { initials, kindLabel } from './home.js';

const DEBOUNCE_MS = 250;
const SUGGESTIONS = ['@action', '@comedy', '!@horror'];

function searchUrl(query) {
  return query ? `/watch/search?q=${encodeURIComponent(query)}` : '/watch/search';
}

function hitBadge(hit) {
  const kind = String((hit && hit.kind) || '');
  if (kind === 'series') return 'Series';
  if (kind === 'film') return 'Film';
  if (kind === 'episode') return 'Episode';
  if (kind === 'extra') return 'Extra';
  return kindLabel(kind);
}

function hitHref(hit) {
  const route = hit && typeof hit.route === 'string' ? hit.route : '';
  if (route.startsWith('/')) return route;
  return hit && hit.kind === 'series' ? `/watch/series/${hit.entry_id}` : `/watch/item/${hit.entry_id}`;
}

function searchCard(hit) {
  const title = (hit && hit.title) || 'Untitled';
  const subtitle = [hit && hit.subtitle, hit && hit.year ? String(hit.year) : '', hit && hit.library_name]
    .filter(Boolean)
    .join(' · ');
  const card = mediaCard({
    href: hitHref(hit),
    title,
    subtitle,
    posterUrl: (hit && hit.poster_url) || null,
    paletteSeed: hit && hit.palette_seed,
    badge: hitBadge(hit),
    kind: 'watch',
    fallbackLabel: initials(title),
  });
  try {
    card.dataset.searchKind = String((hit && hit.kind) || '');
    card.dataset.entryId = String((hit && hit.entry_id) || '');
  } catch {
    /* ignore */
  }
  return card;
}

function searchErrorMessage(error) {
  const status = Number(error && error.status) || 0;
  if (status === 401) return 'Your session expired. Sign in again to search.';
  if (status === 403) return 'Your account does not have access to Watch search.';
  return error && error.message ? String(error.message) : 'Search is unavailable right now. Check your connection and try again.';
}

/**
 * Mount the Watch search view.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context (`ctx.query.get('q')`)
 */
export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Search Watch');

  let initialQuery = '';
  try {
    initialQuery = normalizeQuery(ctx.query && typeof ctx.query.get === 'function' ? ctx.query.get('q') : '');
  } catch {
    initialQuery = '';
  }

  let disposed = false;
  let debounceTimer = 0;
  let activeController = null;
  let requestSeq = 0;
  let currentQuery = '';
  let lastResponse = null;

  const input = el('input', {
    id: 'search-input',
    class: 'watch-search-input',
    type: 'search',
    name: 'q',
    placeholder: 'Search titles, @Films, @tags, !@tag',
    autocomplete: 'off',
    spellcheck: 'false',
    enterkeyhint: 'search',
    'aria-label': 'Search Watch',
  });
  const clearBtn = el(
    'button',
    { id: 'search-clear', type: 'button', class: 'watch-search-clear', 'aria-label': 'Clear search' },
    icon('close', { size: 18 }),
  );
  clearBtn.hidden = true;
  const submitBtn = el(
    'button',
    { id: 'search-submit', type: 'submit', class: 'btn btn--filled watch-search-submit', 'aria-label': 'Search' },
    icon('search', { size: 18 }),
    el('span', { class: 'btn-label' }, 'Search'),
  );
  const form = el(
    'form',
    { id: 'search-form', class: 'watch-search-form', role: 'search', action: '/watch/search', method: 'get' },
    el('label', { class: 'visually-hidden', htmlFor: 'search-input' }, 'Search Watch'),
    el('div', { class: 'watch-search-field' }, icon('search', { size: 20, className: 'watch-search-field-icon' }), input, clearBtn, submitBtn),
  );

  const tagsRow = el('div', { class: 'watch-search-tags chip-row', id: 'search-tags', 'aria-label': 'Search tag filters' });
  tagsRow.hidden = true;

  const content = el('div', { class: 'watch-search-content', id: 'search-content', 'aria-busy': 'false' });

  const page = el(
    'div',
    { class: 'page watch-search-page', id: 'watch-search' },
    el(
      'header',
      { class: 'page-header' },
      el(
        'div',
        { class: 'page-header-main' },
        el('h1', { class: 'page-title' }, 'Search Watch'),
        el('p', { class: 'page-subtitle' }, 'Hybrid search across the films, series and episodes in your libraries.'),
      ),
    ),
    form,
    tagsRow,
    el(
      'p',
      { class: 'watch-search-hint muted' },
      'Tip: ',
      el('code', {}, '@Library'),
      ' or ',
      el('code', {}, '@tag'),
      ' filters to a library or tag; ',
      el('code', {}, '!@Library'),
      ' / ',
      el('code', {}, '!@tag'),
      ' excludes. Quote multi-word names, e.g. ',
      el('code', {}, '@Films @"Watch A" !@horror'),
      '.',
    ),
    content,
  );
  root.append(page);

  function cleanup() {
    if (disposed) return;
    disposed = true;
    clearTimeout(debounceTimer);
    debounceTimer = 0;
    if (activeController) {
      try {
        activeController.abort();
      } catch {
        /* ignore */
      }
      activeController = null;
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  function updateClearButton() {
    clearBtn.hidden = input.value.length === 0;
  }

  function syncUrl(query) {
    const next = searchUrl(query);
    try {
      const current = `${window.location.pathname}${window.location.search}`;
      if (current !== next) {
        window.history.replaceState(window.history.state, '', next);
      }
    } catch {
      /* history unavailable */
    }
    try {
      const globalInput = document.getElementById('global-search-input');
      if (globalInput && globalInput.value !== query) globalInput.value = query;
    } catch {
      /* ignore */
    }
  }

  function setTagsVisible(visible) {
    tagsRow.hidden = !visible || tagsRow.childNodes.length === 0;
  }

  function renderTagChips(includeTags, excludeTags) {
    clearChildren(tagsRow);
    const include = Array.isArray(includeTags) ? includeTags : [];
    const exclude = Array.isArray(excludeTags) ? excludeTags : [];
    if (include.length) {
      tagsRow.append(el('span', { class: 'watch-search-tags-label muted' }, 'Include'));
      for (const tag of include) {
        tagsRow.append(
          chip({
            label: formatTagToken(tag, false),
            selected: true,
            removable: true,
            onRemove: () => removeTagToken(tag, false),
          }),
        );
      }
    }
    if (exclude.length) {
      tagsRow.append(el('span', { class: 'watch-search-tags-label muted' }, 'Exclude'));
      for (const tag of exclude) {
        tagsRow.append(
          chip({
            label: formatTagToken(tag, true),
            selected: true,
            removable: true,
            onRemove: () => removeTagToken(tag, true),
          }),
        );
      }
    }
    setTagsVisible(include.length > 0 || exclude.length > 0);
  }

  function removeTagToken(tag, exclude) {
    const next = stripTagToken(input.value, tag, exclude);
    input.value = next;
    updateClearButton();
    void runSearch(next);
  }

  function renderPrompt() {
    lastResponse = null;
    setTagsVisible(false);
    content.setAttribute('aria-busy', 'false');
    clearChildren(content);
    const suggestions = el('div', { class: 'watch-search-suggestions', role: 'group', 'aria-label': 'Example searches' });
    for (const example of SUGGESTIONS) {
      suggestions.append(
        chip({
          label: example,
          icon: 'search',
          onClick: () => {
            input.value = example;
            updateClearButton();
            void runSearch(example);
            try {
              input.focus({ preventScroll: true });
            } catch {
              /* ignore */
            }
          },
        }),
      );
    }
    content.append(
      el(
        'div',
        { class: 'watch-search-prompt', id: 'search-prompt' },
        emptyState({
          icon: 'search',
          title: 'Search your Watch library',
          message: 'Find films, series and episodes by title. Use @Library or @tag to filter and !@Library / !@tag to exclude.',
        }),
        suggestions,
      ),
    );
  }

  function renderLoading(query) {
    setTagsVisible(false);
    content.setAttribute('aria-busy', 'true');
    clearChildren(content);
    content.append(
      el(
        'div',
        { class: 'watch-search-loading', id: 'search-loading', role: 'status', 'aria-live': 'polite' },
        el('p', { class: 'watch-search-summary muted' }, `Searching for “${query}”…`),
        renderSkeleton({ kind: 'grid', count: 6 }),
      ),
    );
  }

  function renderError(error, query) {
    lastResponse = null;
    setTagsVisible(false);
    content.setAttribute('aria-busy', 'false');
    clearChildren(content);
    content.append(
      errorState({
        title: 'Search failed',
        message: searchErrorMessage(error),
        retry: () => {
          void runSearch(query || input.value);
        },
      }),
    );
  }

  function renderResults(response, query) {
    lastResponse = response;
    const results = Array.isArray(response && response.results) ? response.results : [];
    const includeTags = (response && response.include_tags) || [];
    const excludeTags = (response && response.exclude_tags) || [];
    renderTagChips(includeTags, excludeTags);
    content.setAttribute('aria-busy', 'false');
    clearChildren(content);

    if (!results.length) {
      content.append(
        el(
          'div',
          { class: 'watch-search-empty', id: 'search-empty' },
          emptyState({
            icon: 'search',
            title: `No results for “${query}”`,
            message:
              includeTags.length || excludeTags.length
                ? 'No titles match that text and tag combination. Try removing a tag filter or searching a different term.'
                : 'Try a different title, check the spelling, or use fewer words.',
            actionLabel: 'Clear search',
            onAction: () => {
              input.value = '';
              updateClearButton();
              void runSearch('');
              try {
                input.focus({ preventScroll: true });
              } catch {
                /* ignore */
              }
            },
          }),
        ),
      );
      return;
    }

    const total = response && response.total !== null && response.total !== undefined ? Number(response.total) : results.length;
    const includeLabel = includeTags.map((tag) => formatTagToken(tag, false)).join(' ');
    const excludeLabel = excludeTags.map((tag) => formatTagToken(tag, true)).join(' ');
    const summary = el(
      'p',
      { class: 'watch-search-summary muted', id: 'search-summary', role: 'status', 'aria-live': 'polite' },
      `${total} ${total === 1 ? 'result' : 'results'} for “${query}”${includeLabel ? ` · ${includeLabel}` : ''}${excludeLabel ? ` · without ${excludeLabel}` : ''}`,
    );
    content.append(summary);
    if (response && response.warning) {
      content.append(el('p', { class: 'watch-search-note muted', role: 'status' }, String(response.warning)));
    }
    const grid = el('div', { class: 'watch-card-grid watch-search-results', id: 'search-results' });
    for (const hit of results) grid.append(searchCard(hit));
    content.append(grid);
  }

  async function runSearch(rawValue) {
    if (disposed) return;
    clearTimeout(debounceTimer);
    debounceTimer = 0;
    const query = normalizeQuery(rawValue);
    currentQuery = query;
    syncUrl(query);

    if (activeController) {
      try {
        activeController.abort();
      } catch {
        /* ignore */
      }
      activeController = null;
    }
    if (!query) {
      requestSeq += 1;
      renderPrompt();
      return;
    }
    const seq = ++requestSeq;
    const controller = new AbortController();
    activeController = controller;
    renderLoading(query);
    try {
      const response = await searchWatch(query, { signal: controller.signal });
      if (disposed || seq !== requestSeq || controller.signal.aborted) return;
      activeController = null;
      renderResults(response || {}, query);
    } catch (error) {
      if (disposed || seq !== requestSeq || controller.signal.aborted) return;
      if (error && error.name === 'AbortError') return;
      activeController = null;
      renderError(error, query);
    }
  }

  // --- Wiring ---------------------------------------------------------------------------

  function scheduleSearch() {
    clearTimeout(debounceTimer);
    debounceTimer = window.setTimeout(() => {
      debounceTimer = 0;
      void runSearch(input.value);
    }, DEBOUNCE_MS);
  }

  input.addEventListener('input', () => {
    updateClearButton();
    scheduleSearch();
  });
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    clearTimeout(debounceTimer);
    debounceTimer = 0;
    void runSearch(input.value);
  });
  clearBtn.addEventListener('click', () => {
    input.value = '';
    updateClearButton();
    clearTimeout(debounceTimer);
    debounceTimer = 0;
    void runSearch('');
    try {
      input.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  });

  // --- Initial query (from `?q=`; the router remounts when the URL changes) ------------------

  input.value = initialQuery;
  updateClearButton();
  if (initialQuery) {
    await runSearch(initialQuery);
  } else {
    renderPrompt();
  }
  void lastResponse;
  void currentQuery;
}

export default { mount };
