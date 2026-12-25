// Vundabar Read Space — Search (`/read/search`).
//
// Hybrid Read search over `GET /api/v1/search?space=read&q=...` with `@tag`
// include and `!@tag` exclude directives (quoted multi-word tags are parsed the
// same way the server does). `#search-input` is prefilled from `?q=` and the
// query auto-runs on mount. Submitting the form, removing a tag chip, the
// no-match "Clear search" action and a short typing debounce all re-run
// `read.searchRead(q, { limit: 30 })`; the URL is kept in sync with
// `history.replaceState` (never `ctx.navigate`, so the view is not remounted and
// focus stays in the input). Active directives render as removable
// `#search-chips` buttons (`data-state="include|exclude"`). Results are
// `mediaCard`s in the `#search-results` grid, routed by `hit.route`, with
// `warning`/`fallback` surfaced as an inline `.alert`. Loading shows a grid
// skeleton with `aria-busy`, empty query shows the search prompt, no matches
// shows emptyState with Clear search, and errors show errorState with Retry
// re-running the current query.

import {
  button,
  clearChildren,
  el,
  emptyState,
  errorState,
  icon,
  mediaCard,
  renderSkeleton,
} from '../../core/components.js';
import * as read from './api_read.js';

const SEARCH_LIMIT = 30;
const DEBOUNCE_MS = 300;

function normalizeQuery(raw) {
  return String(raw === null || raw === undefined ? '' : raw)
    .replace(/\s+/g, ' ')
    .trim();
}

function searchUrl(query) {
  return `/read/search${query ? `?q=${encodeURIComponent(query)}` : ''}`;
}

/** Keep the address bar in sync without remounting the view. */
function syncUrl(query) {
  const next = searchUrl(query);
  try {
    const current = `${window.location.pathname}${window.location.search}`;
    if (current !== next) window.history.replaceState(null, '', next);
  } catch {
    /* history unavailable */
  }
}

/**
 * Remove one tag directive from a raw query, mirroring the server parser:
 * `@tag`, `!@tag`, `@"multi word"` and `!@"multi word"` are directives; the
 * matching directive token is dropped while free text and other directives are
 * preserved verbatim. The include/exclude flag must match so removing an
 * include never drops the same tag written as an exclude.
 */
function stripTagToken(rawQuery, tag, exclude) {
  const text = String(rawQuery === null || rawQuery === undefined ? '' : rawQuery);
  const wantTag = String(tag || '').trim().toLowerCase();
  const wantExclude = Boolean(exclude);
  const kept = [];
  let index = 0;
  while (index < text.length) {
    while (index < text.length && /\s/.test(text[index])) index += 1;
    if (index >= text.length) break;
    const start = index;
    let isTag = false;
    let isExclude = false;
    if (text[index] === '!' && text[index + 1] === '@') {
      isTag = true;
      isExclude = true;
      index += 2;
    } else if (text[index] === '@') {
      isTag = true;
      index += 1;
    }
    if (isTag) {
      let quoted = false;
      let value = '';
      while (index < text.length) {
        const ch = text[index];
        if (ch === '"') {
          quoted = !quoted;
          index += 1;
          continue;
        }
        if (!quoted && /\s/.test(ch)) break;
        value += ch;
        index += 1;
      }
      if (value.trim().toLowerCase() === wantTag && isExclude === wantExclude) continue;
      kept.push(text.slice(start, index));
      continue;
    }
    let quoted = false;
    while (index < text.length) {
      const ch = text[index];
      if (!quoted && /\s/.test(ch)) break;
      if (ch === '"') quoted = !quoted;
      index += 1;
    }
    kept.push(text.slice(start, index));
  }
  return kept.join(' ').trim();
}

function initials(label) {
  const words = String(label || '').trim().split(/\s+/).filter(Boolean);
  if (!words.length) return 'Read';
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
}

function hitBadge(hit) {
  const kind = String((hit && hit.kind) || '').toLowerCase();
  if (kind === 'series') return 'Series';
  return read.workKindLabel(kind);
}

function hitHref(hit) {
  const route = hit && typeof hit.route === 'string' ? hit.route : '';
  if (route.startsWith('/')) return route;
  if (hit && hit.kind === 'series') return `/read/series/${encodeURIComponent(hit.entry_id)}`;
  return `/read/work/${encodeURIComponent(hit && hit.entry_id)}`;
}

function searchCard(hit) {
  const title = (hit && hit.title) || 'Untitled';
  const matched = Array.isArray(hit && hit.matched_tags) ? hit.matched_tags.map((tag) => `@${tag}`) : [];
  const subtitle = [hit && hit.subtitle, hit && hit.library_name, ...matched].filter(Boolean).join(' · ');
  return mediaCard({
    href: hitHref(hit),
    title,
    subtitle,
    posterUrl: (hit && hit.poster_url) || undefined,
    paletteSeed: hit && hit.palette_seed,
    badge: hitBadge(hit),
    kind: 'read',
    fallbackLabel: initials(title),
  });
}

/**
 * Mount the Read search view.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context (`ctx.query.get('q')`)
 */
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
    class: 'read-input read-search-field',
    type: 'search',
    name: 'q',
    placeholder: 'Search titles, authors, or @tags',
    autocomplete: 'off',
    spellcheck: 'false',
    enterkeyhint: 'search',
    'aria-describedby': 'search-hint',
  });
  const submitBtn = button({
    id: 'search-submit',
    type: 'submit',
    label: 'Search',
    icon: 'search',
    variant: 'filled',
  });
  const form = el(
    'form',
    {
      id: 'search-form',
      class: 'read-search-form',
      role: 'search',
      action: '/read/search',
      method: 'get',
      'aria-label': 'Search Read',
    },
    el('label', { class: 'visually-hidden', htmlFor: 'search-input' }, 'Search Read'),
    input,
    submitBtn,
  );

  const hint = el(
    'p',
    { class: 'read-search-hint', id: 'search-hint' },
    'Use ',
    el('code', {}, '@tag'),
    ' to include a tag and ',
    el('code', {}, '!@tag'),
    ' to exclude it. Quote multi-word tags, for example ',
    el('code', {}, '@"science fiction"'),
    '.',
  );

  const chipsRow = el('div', {
    class: 'read-search-chips',
    id: 'search-chips',
    role: 'group',
    'aria-label': 'Active tag filters',
    hidden: true,
  });
  const content = el('div', {
    class: 'read-search-content stack',
    id: 'search-content',
    'aria-busy': 'false',
  });

  const page = el(
    'div',
    { class: 'page read-page read-search-page', id: 'read-search' },
    el(
      'header',
      { class: 'page-header' },
      el(
        'div',
        { class: 'page-header-main' },
        el('h1', { class: 'page-title' }, 'Search'),
        el('p', { class: 'page-subtitle' }, 'Search manga, novels, books and AO3 works by title, author, or tag.'),
      ),
    ),
    form,
    hint,
    chipsRow,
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
    try {
      if (root && typeof root.removeAttribute === 'function') root.removeAttribute('aria-busy');
    } catch {
      /* ignore */
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  function setBusy(busy) {
    const value = busy ? 'true' : 'false';
    content.setAttribute('aria-busy', value);
    page.setAttribute('aria-busy', value);
    try {
      if (root && typeof root.setAttribute === 'function') root.setAttribute('aria-busy', value);
    } catch {
      /* ignore */
    }
  }

  function clearChips() {
    clearChildren(chipsRow);
    chipsRow.hidden = true;
  }

  function removeTagToken(tag, exclude) {
    const next = stripTagToken(input.value, tag, exclude);
    input.value = next;
    try {
      input.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
    void runSearch(next);
  }

  function tagChip(tag, exclude) {
    const raw = String(tag);
    const display = /\s/.test(raw) ? `@"${raw}"` : `@${raw}`;
    const label = `${exclude ? '!' : ''}${display}`;
    const chipBtn = el(
      'button',
      {
        type: 'button',
        class: 'read-tag-chip',
        dataset: { state: exclude ? 'exclude' : 'include', tag: raw },
        title: `Remove filter ${label}`,
        'aria-label': `Remove filter ${label}`,
      },
      icon('close', { size: 14 }),
      el('span', {}, label),
    );
    chipBtn.addEventListener('click', () => removeTagToken(tag, exclude));
    return chipBtn;
  }

  function renderChips(includeTags, excludeTags) {
    clearChildren(chipsRow);
    const include = Array.isArray(includeTags) ? includeTags : [];
    const exclude = Array.isArray(excludeTags) ? excludeTags : [];
    for (const tag of include) chipsRow.append(tagChip(tag, false));
    for (const tag of exclude) chipsRow.append(tagChip(tag, true));
    chipsRow.hidden = include.length === 0 && exclude.length === 0;
  }

  function clearSearch() {
    input.value = '';
    try {
      input.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
    void runSearch('');
  }

  function renderIdle() {
    currentQuery = '';
    clearChips();
    setBusy(false);
    clearChildren(content);
    content.append(
      el(
        'div',
        { class: 'read-search-idle', id: 'search-idle' },
        emptyState({
          icon: 'search',
          title: 'Search your reading room',
          message: 'Find manga, novels, books and AO3 works by title, author, or @tag / !@tag.',
        }),
      ),
    );
  }

  function renderLoading(query) {
    clearChips();
    setBusy(true);
    clearChildren(content);
    content.append(
      el(
        'div',
        { class: 'read-search-loading', id: 'search-loading', role: 'status', 'aria-live': 'polite' },
        el('p', { class: 'read-search-summary muted' }, `Searching for “${query}”…`),
      ),
      renderSkeleton({ kind: 'grid', count: 6 }),
    );
  }

  function renderError(error, query) {
    currentQuery = query;
    clearChips();
    setBusy(false);
    clearChildren(content);
    content.append(
      errorState({
        title: 'Search failed',
        message: read.errorMessage(error, 'Search is unavailable right now. Check your connection and try again.'),
        retry: () => {
          void runSearch(query || input.value);
        },
      }),
    );
  }

  function renderResults(response, query) {
    currentQuery = query;
    const results = Array.isArray(response && response.results) ? response.results : [];
    const includeTags = Array.isArray(response && response.include_tags) ? response.include_tags : [];
    const excludeTags = Array.isArray(response && response.exclude_tags) ? response.exclude_tags : [];
    renderChips(includeTags, excludeTags);
    setBusy(false);
    clearChildren(content);

    if (!results.length) {
      content.append(
        el(
          'div',
          { class: 'read-search-empty', id: 'search-empty' },
          emptyState({
            icon: 'search',
            title: 'No matches',
            message: 'Try a different title, author or tag.',
            actionLabel: 'Clear search',
            onAction: clearSearch,
          }),
        ),
      );
      return;
    }

    const notes = [];
    if (response && response.warning) notes.push(String(response.warning));
    if (response && response.fallback) {
      notes.push('Showing fallback results — the fast search index is temporarily over budget.');
    }
    if (notes.length) {
      content.append(
        el(
          'div',
          { class: 'alert alert-info', role: 'status' },
          icon('info', { size: 18 }),
          el('div', { class: 'alert-body' }, notes.join(' ')),
        ),
      );
    }

    const rawTotal = response && response.total !== null && response.total !== undefined ? Number(response.total) : results.length;
    const total = Number.isFinite(rawTotal) ? rawTotal : results.length;
    content.append(
      el(
        'p',
        { class: 'read-search-summary muted', id: 'search-summary', role: 'status', 'aria-live': 'polite' },
        `${total} ${total === 1 ? 'result' : 'results'} for “${query}”`,
      ),
    );

    const grid = el('div', { class: 'read-grid read-search-results', id: 'search-results' });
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
    requestSeq += 1;
    const seq = requestSeq;
    if (!query) {
      renderIdle();
      return;
    }

    const controller = new AbortController();
    activeController = controller;
    renderLoading(query);
    try {
      const response = await read.searchRead(query, { limit: SEARCH_LIMIT, signal: controller.signal });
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

  function scheduleSearch() {
    clearTimeout(debounceTimer);
    debounceTimer = window.setTimeout(() => {
      debounceTimer = 0;
      if (disposed) return;
      if (normalizeQuery(input.value) === currentQuery) return;
      void runSearch(input.value);
    }, DEBOUNCE_MS);
  }

  input.addEventListener('input', () => {
    scheduleSearch();
  });
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    clearTimeout(debounceTimer);
    debounceTimer = 0;
    void runSearch(input.value);
  });

  input.value = initialQuery;
  await runSearch(initialQuery);
}

export default { mount };
