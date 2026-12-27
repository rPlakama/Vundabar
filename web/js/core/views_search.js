// Vundabar Web Shell — Universal Search (`/search`).
//
// Searches across both Watch and Read libraries via `GET /api/v1/search?space=all&q=...`
// while `@Library`, `@AO3`, `@tag` and `!@exclude` directives narrow results.

import {
  chip,
  clearChildren,
  el,
  emptyState,
  errorState,
  icon,
  initials,
  renderSkeleton,
} from './components.js';
import { api } from './api.js';
import { formatTagToken, normalizeQuery, stripTagToken } from './search_query.js';

const SEARCH_LIMIT = 36;
const DEBOUNCE_MS = 250;
const SUGGESTIONS = ['@AO3', '@fantasy', '!@horror'];

function searchUrl(query) {
  return query ? `/search?q=${encodeURIComponent(query)}` : '/search';
}

function syncUrl(query) {
  const next = searchUrl(query);
  try {
    const current = `${window.location.pathname}${window.location.search}`;
    if (current !== next) window.history.replaceState(null, '', next);
  } catch {
    /* history unavailable */
  }
}

function hitBadge(hit) {
  const kind = String((hit && hit.kind) || '').toLowerCase();
  if (kind === 'series') return 'Series';
  if (kind === 'film') return 'Film';
  if (kind === 'episode') return 'Episode';
  if (kind === 'extra') return 'Extra';
  if (kind === 'manga') return 'Manga';
  if (kind === 'novel') return 'Novel';
  if (kind === 'book') return 'Book';
  if (kind === 'ao3') return 'AO3';
  return kind ? kind[0].toUpperCase() + kind.slice(1) : 'Item';
}

function hitHref(hit) {
  const route = hit && typeof hit.route === 'string' ? hit.route : '';
  if (route.startsWith('/')) return route;
  const isRead = hit && hit.space === 'read';
  if (isRead) {
    return hit.kind === 'series'
      ? `/read/series/${encodeURIComponent(hit.entry_id)}`
      : `/read/work/${encodeURIComponent(hit.entry_id)}`;
  }
  return hit && hit.kind === 'series'
    ? `/watch/series/${encodeURIComponent(hit.entry_id)}`
    : `/watch/item/${encodeURIComponent(hit && hit.entry_id)}`;
}

function searchRow(hit) {
  const title = (hit && hit.title) || 'Untitled';
  const spaceLabel = hit && hit.space === 'read' ? 'Read' : 'Watch';
  const cover = el('div', { class: 'search-result-cover' });
  const fallback = el('span', { class: 'search-result-fallback', 'aria-hidden': 'true' }, initials(title));
  if (hit && hit.poster_url) {
    const img = el('img', {
      class: 'search-result-cover-img',
      src: String(hit.poster_url),
      alt: '',
      loading: 'lazy',
      decoding: 'async',
    });
    img.addEventListener('error', () => {
      img.remove();
      cover.append(fallback);
    });
    cover.append(img);
  } else {
    cover.append(fallback);
  }

  const metaText = [
    hit && hit.subtitle,
    hit && hit.year ? String(hit.year) : '',
    hit && hit.library_name,
  ]
    .filter(Boolean)
    .join(' · ');

  const matched = Array.isArray(hit && hit.matched_tags)
    ? hit.matched_tags.map((tag) => formatTagToken(tag)).filter(Boolean)
    : [];

  const info = el(
    'div',
    { class: 'search-result-info' },
    el(
      'div',
      { class: 'search-result-head' },
      el('span', { class: 'search-result-title' }, title),
      el('span', { class: 'search-result-badge' }, hitBadge(hit)),
      el('span', { class: 'search-result-space' }, spaceLabel),
    ),
    metaText ? el('p', { class: 'search-result-meta' }, metaText) : null,
    matched.length
      ? el(
          'div',
          { class: 'search-result-tags' },
          ...matched.map((token) => el('span', { class: 'search-result-tag' }, token)),
        )
      : null,
  );

  return el(
    'a',
    { class: 'search-result-row', href: hitHref(hit), role: 'listitem' },
    cover,
    info,
    el('span', { class: 'search-result-chevron', 'aria-hidden': 'true' }, icon('chevron-right', { size: 18 })),
  );
}

function searchErrorMessage(error) {
  const status = Number(error && error.status) || 0;
  if (status === 401) return 'Your session expired. Sign in again to search.';
  if (status === 403) return 'Your account does not have permission to search.';
  return error && error.message
    ? String(error.message)
    : 'Search is unavailable right now. Check your connection and try again.';
}

export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Search');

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

  const input = el('input', {
    id: 'search-input',
    class: 'watch-search-input',
    type: 'search',
    name: 'q',
    placeholder: 'Search titles, authors, @Library, @AO3, @tag, !@tag',
    autocomplete: 'off',
    spellcheck: 'false',
    enterkeyhint: 'search',
    'aria-label': 'Search',
  });
  const clearBtn = el(
    'button',
    { id: 'search-clear', type: 'button', class: 'watch-search-clear', 'aria-label': 'Clear search' },
    icon('close', { size: 18 }),
  );
  clearBtn.hidden = true;
  const submitBtn = el(
    'button',
    { id: 'search-submit', type: 'submit', class: 'btn btn--filled watch-search-submit' },
    icon('search', { size: 18 }),
    el('span', {}, 'Search'),
  );
  const form = el(
    'form',
    { class: 'watch-search-form', role: 'search' },
    el(
      'div',
      { class: 'watch-search-field' },
      el('span', { class: 'watch-search-field-icon', 'aria-hidden': 'true' }, icon('search', { size: 20 })),
      input,
      clearBtn,
      submitBtn,
    ),
  );
  const tagsRow = el('div', { id: 'search-tags', class: 'cluster watch-search-tags', hidden: true });
  const noticeBox = el('div', { class: 'watch-search-notice', hidden: true });
  const summary = el('p', { class: 'muted watch-search-summary', role: 'status', 'aria-live': 'polite' });
  const resultsHost = el('div', { id: 'search-results', class: 'watch-search-results' });

  function updateClear() {
    clearBtn.hidden = !input.value.trim();
  }

  function renderChips(response) {
    clearChildren(tagsRow);
    const inc = Array.isArray(response?.include_tags) ? response.include_tags : [];
    const exc = Array.isArray(response?.exclude_tags) ? response.exclude_tags : [];
    if (!inc.length && !exc.length) {
      tagsRow.hidden = true;
      return;
    }
    tagsRow.hidden = false;
    for (const tag of inc) {
      tagsRow.append(
        chip({
          label: `${formatTagToken(tag, false)} ×`,
          selected: true,
          onClick: () => runSearch(stripTagToken(input.value, tag, false), { syncInput: true }),
        }),
      );
    }
    for (const tag of exc) {
      tagsRow.append(
        chip({
          label: `${formatTagToken(tag, true)} ×`,
          selected: true,
          onClick: () => runSearch(stripTagToken(input.value, tag, true), { syncInput: true }),
        }),
      );
    }
  }

  function renderIdle() {
    tagsRow.hidden = true;
    noticeBox.hidden = true;
    summary.textContent = '';
    clearChildren(resultsHost);
    const sugRow = el(
      'div',
      { class: 'cluster' },
      ...SUGGESTIONS.map((q) =>
        chip({
          label: q,
          onClick: () => runSearch(q, { syncInput: true }),
        }),
      ),
    );
    resultsHost.append(
      emptyState({
        icon: 'search',
        title: 'Search your library',
        message: 'Search across Watch and Read at once. Use @Library or @AO3 to scope, @tag to filter, and !@tag to exclude.',
      }),
      sugRow,
    );
  }

  function renderLoading() {
    clearChildren(resultsHost);
    resultsHost.setAttribute('aria-busy', 'true');
    resultsHost.append(renderSkeleton({ kind: 'table', count: 6 }));
  }

  async function runSearch(raw, { syncInput = false } = {}) {
    if (disposed) return;
    const q = normalizeQuery(raw);
    if (syncInput) input.value = q;
    updateClear();
    currentQuery = q;
    syncUrl(q);
    if (activeController) {
      try {
        activeController.abort();
      } catch {
        /* ignore */
      }
      activeController = null;
    }
    if (!q) {
      renderIdle();
      return;
    }
    const seq = ++requestSeq;
    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    activeController = controller;
    renderLoading();
    try {
      const qs = new URLSearchParams({ space: 'all', q, limit: String(SEARCH_LIMIT) });
      const response = await api.get(`/api/v1/search?${qs.toString()}`, {
        signal: controller ? controller.signal : undefined,
      });
      if (disposed || seq !== requestSeq) return;
      resultsHost.removeAttribute('aria-busy');
      renderChips(response);
      if (response && response.warning) {
        clearChildren(noticeBox);
        noticeBox.hidden = false;
        noticeBox.append(el('p', { class: 'alert alert-info', role: 'status' }, String(response.warning)));
      } else {
        noticeBox.hidden = true;
      }
      const hits = Array.isArray(response?.results) ? response.results : [];
      summary.textContent = hits.length
        ? `${hits.length} result${hits.length === 1 ? '' : 's'} for “${q}”`
        : `No matches for “${q}”`;
      clearChildren(resultsHost);
      if (!hits.length) {
        resultsHost.append(
          emptyState({
            icon: 'search',
            title: 'No matches',
            message: `Nothing matched “${q}”. Try fewer tags or a different phrase.`,
            actionLabel: 'Clear search',
            onAction: () => runSearch('', { syncInput: true }),
          }),
        );
        return;
      }
      const list = el('div', { class: 'search-results-list', role: 'list' }, ...hits.map(searchRow));
      resultsHost.append(list);
    } catch (err) {
      if (disposed || seq !== requestSeq || (err && err.name === 'AbortError')) return;
      resultsHost.removeAttribute('aria-busy');
      clearChildren(resultsHost);
      resultsHost.append(
        errorState({
          title: 'Search failed',
          message: searchErrorMessage(err),
          retry: () => {
            void runSearch(currentQuery);
          },
        }),
      );
    }
  }

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    clearTimeout(debounceTimer);
    void runSearch(input.value);
  });
  input.addEventListener('input', () => {
    updateClear();
    clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
      void runSearch(input.value);
    }, DEBOUNCE_MS);
  });
  clearBtn.addEventListener('click', () => {
    clearTimeout(debounceTimer);
    void runSearch('', { syncInput: true });
    input.focus();
  });

  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
      clearTimeout(debounceTimer);
      if (activeController) {
        try {
          activeController.abort();
        } catch {
          /* ignore */
        }
      }
    });
  }

  root.append(
    el(
      'div',
      { class: 'page watch-search-page' },
      el(
        'header',
        { class: 'page-header' },
        el(
          'div',
          { class: 'page-header-main' },
          el('h1', { class: 'page-title' }, 'Search'),
          el(
            'p',
            { class: 'page-subtitle' },
            'Search across Watch and Read. Use @Library, @AO3, @tag or !@exclude to filter.',
          ),
        ),
      ),
      form,
      tagsRow,
      noticeBox,
      summary,
      resultsHost,
    ),
  );

  if (initialQuery) {
    void runSearch(initialQuery, { syncInput: true });
  } else {
    renderIdle();
  }
}

export default { mount };
