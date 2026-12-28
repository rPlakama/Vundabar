// Shared AO3 live tag search, cache-first autocomplete combobox, clickable tag
// chips, and Known Tags browser panel for `/read/ao3` and `/read/ao3/tag/:tag`.
//
// Strict CSP: zero inline styles/handlers; semantic HTML (<a href>, <button>,
// role="combobox", role="listbox") with full keyboard navigation.

import { api } from '../../core/api.js';
import { el, button, emptyState, formatDate, icon, linkButton, setButtonBusy, showSnackbar } from '../../core/components.js';
import { READ, openRoute, toQuery, errorMessage, importAo3Work } from './api_read.js';

export const AO3_TAG_KINDS = Object.freeze([
  { id: 'all', label: 'All Tags' },
  { id: 'fandom', label: 'Fandoms' },
  { id: 'relationship', label: 'Relationships' },
  { id: 'character', label: 'Characters' },
  { id: 'freeform', label: 'Additional Tags' },
]);

const KIND_LABELS = Object.freeze({
  fandom: 'Fandom',
  relationship: 'Relationship',
  character: 'Character',
  freeform: 'Tag',
  tag: 'Tag',
  pseud: 'Creator',
});

/** SPA route for browsing live works under an AO3 tag (query-safe for `/`, `.`, `?`, `#`, `&`). */
export function ao3TagRoute(tag) {
  return `/read/ao3/tag?name=${encodeURIComponent(String(tag ?? '').trim())}`;
}

/** SPA route for an AO3 work detail page. */
export function ao3WorkRoute(ao3Id) {
  return `/read/ao3/work/${encodeURIComponent(String(ao3Id))}`;
}

/** Format an AO3 epoch timestamp or ISO date string concisely. */
export function ao3Date(value) {
  if (value === undefined || value === null || value === '') return '';
  const numeric = Number(value);
  if (Number.isFinite(numeric)) return formatDate(numeric);
  const text = String(value).trim();
  if (!text) return '';
  return text.length > 10 ? text.slice(0, 10) : text;
}

/** Shared importer guard for AO3 hub cards, hub detail, and tag browse cards. */
export function createAo3Importer(ctx) {
  const importing = new Set();
  return async function importAo3(ao3Id, btn) {
    const key = String(ao3Id);
    if (importing.has(key)) return;
    importing.add(key);
    setButtonBusy(btn, true, 'Importing…');
    try {
      const result = await importAo3Work(ao3Id, {});
      const localId = result && result.local_work_id !== undefined && result.local_work_id !== null ? result.local_work_id : null;
      if (localId === null) throw new Error('The import did not return a local work.');
      showSnackbar(`Imported “${result.title || 'AO3 work'}” — opening reader.`, { variant: 'success' });
      ctx.navigate(openRoute(localId));
    } catch (err) {
      importing.delete(key);
      setButtonBusy(btn, false);
      showSnackbar(errorMessage(err, 'Could not import this AO3 work.'), { variant: 'error' });
    }
  };
}

/** Shared AO3 work card renderer (always sets accessible `ariaLabel` on Import). */
export function renderAo3WorkCard(card, { onImport, openClassName } = {}) {
  const ao3Id = String(card && card.ao3_id !== undefined && card.ao3_id !== null ? card.ao3_id : '');
  const localId = card && card.local_work_id !== undefined && card.local_work_id !== null ? card.local_work_id : null;
  const title = (card && card.title) || 'Untitled AO3 work';
  const cardEl = el('article', { class: 'ao3-work-card', dataset: { ao3Id } });
  cardEl.appendChild(el('h3', { class: 'ao3-work-title' }, el('a', { href: ao3WorkRoute(ao3Id) }, title)));
  const authors = Array.isArray(card.authors) ? card.authors.filter(Boolean) : [];
  cardEl.appendChild(el('p', { class: 'ao3-work-authors' }, authors.length ? `by ${authors.join(', ')}` : 'by Anonymous'));
  const tagWrap = renderAo3TagGroup({ fandoms: card.fandoms, tags: card.tags, maxFandoms: 3, maxTags: 8 });
  if (tagWrap) cardEl.appendChild(tagWrap);
  if (card.summary) cardEl.appendChild(el('p', { class: 'ao3-work-summary' }, card.summary));
  const meta = [];
  if (Number(card.words) > 0) meta.push(`${Number(card.words).toLocaleString()} words`);
  if (Number(card.chapters) > 0) meta.push(`${Number(card.chapters)} ${Number(card.chapters) === 1 ? 'chapter' : 'chapters'}`);
  if (Number(card.kudos) > 0) meta.push(`${Number(card.kudos).toLocaleString()} kudos`);
  if (card.rating) meta.push(String(card.rating));
  if (card.updated_at) meta.push(`Updated ${ao3Date(card.updated_at)}`);
  if (meta.length) cardEl.appendChild(el('p', { class: 'ao3-work-meta' }, meta.join(' · ')));

  const importBtn = button({
    label: 'Import & Read',
    icon: 'download',
    variant: 'filled',
    className: 'ao3-import-btn',
    ariaLabel: `Import & Read: ${title}`,
    onClick: () => {
      if (typeof onImport === 'function') void onImport(ao3Id, importBtn);
    },
  });
  const actions = el('div', { class: 'ao3-work-actions' });
  actions.appendChild(linkButton({ href: ao3WorkRoute(ao3Id), label: 'Open', icon: 'book', variant: 'tonal', className: openClassName }));
  if (localId !== null) {
    actions.appendChild(linkButton({ href: openRoute(localId), label: 'Read locally', icon: 'read', variant: 'outlined' }));
  }
  actions.appendChild(importBtn);
  cardEl.appendChild(actions);
  return cardEl;
}

/** Shared results header bar (count + live/cached status badge). */
export function renderAo3ResultsHead({ countText, source = 'remote', statusId } = {}) {
  const attrs = { class: `ao3-status ${source === 'cache' ? 'ao3-status--warn' : 'ao3-status--on'}` };
  if (statusId) attrs.id = statusId;
  return el(
    'div',
    { class: 'ao3-results-head' },
    el('span', {}, countText),
    el('span', attrs, source === 'cache' ? 'Cached results' : 'Live from AO3'),
  );
}

/** Shared cache/warning banner for AO3 result views. */
export function renderAo3CacheBanner(messages, { id } = {}) {
  const text = (Array.isArray(messages) ? messages : [messages]).filter(Boolean).join(' ');
  if (!text) return null;
  const attrs = { class: 'ao3-cache-banner', role: 'status' };
  if (id) attrs.id = id;
  return el('div', attrs, icon('info', { size: 18 }), el('span', {}, text));
}

/** `GET /api/v1/read/ao3/autocomplete` → Ao3AutocompleteResponse. */
export function autocompleteAo3(kind, term, { live = false, limit = 15, signal } = {}) {
  const query = { kind, term, limit };
  if (live) query.live = 'true';
  return api.get(`${READ}/ao3/autocomplete${toQuery(query)}`, signal ? { signal } : {});
}

/** `GET /api/v1/read/ao3/known-tags` → Ao3KnownTagsResponse (pure local cache). */
export function knownAo3Tags(params = {}, { signal } = {}) {
  return api.get(`${READ}/ao3/known-tags${toQuery(params)}`, signal ? { signal } : {});
}

/** `GET /api/v1/read/ao3/tags/search` → Ao3TagSearchResponse. */
export function searchAo3Tags(params = {}, { signal } = {}) {
  return api.get(`${READ}/ao3/tags/search${toQuery(params)}`, signal ? { signal } : {});
}

/** `GET /api/v1/read/ao3/tags/works?name=...` → Ao3TagWorksResponse (proxy/slash-safe). */
export function getAo3TagWorks(tag, params = {}, { signal } = {}) {
  const clean = String(tag ?? '').trim();
  return api.get(`${READ}/ao3/tags/works${toQuery({ ...params, name: clean })}`, signal ? { signal } : {});
}

/** Build one clickable AO3 tag chip (`<a>` linking to `/read/ao3/tag/:tag`). */
export function renderAo3TagChip(tag, variant = '') {
  const text = String(tag ?? '').trim();
  const cls = variant ? `ao3-tag ao3-tag--link ao3-tag--${variant}` : 'ao3-tag ao3-tag--link';
  return el(
    'a',
    {
      class: cls,
      href: ao3TagRoute(text),
      title: `Browse AO3 works tagged “${text}”`,
    },
    text,
  );
}

/** Build a row of clickable fandom/tag/warning chips for a work card or detail hero. */
export function renderAo3TagGroup({ fandoms = [], tags = [], warnings = [], maxFandoms = 3, maxTags = 8 } = {}) {
  const cleanFandoms = (Array.isArray(fandoms) ? fandoms : []).map((v) => String(v || '').trim()).filter(Boolean);
  const cleanTags = (Array.isArray(tags) ? tags : []).map((v) => String(v || '').trim()).filter(Boolean);
  const cleanWarnings = (Array.isArray(warnings) ? warnings : []).map((v) => String(v || '').trim()).filter(Boolean);
  if (!cleanFandoms.length && !cleanTags.length && !cleanWarnings.length) return null;
  const wrap = el('div', { class: 'ao3-work-tags' });
  const visibleFandoms = maxFandoms > 0 ? cleanFandoms.slice(0, maxFandoms) : cleanFandoms;
  const visibleTags = maxTags > 0 ? cleanTags.slice(0, maxTags) : cleanTags;
  for (const fandom of visibleFandoms) wrap.appendChild(renderAo3TagChip(fandom, 'fandom'));
  for (const tag of visibleTags) wrap.appendChild(renderAo3TagChip(tag));
  for (const warning of cleanWarnings) wrap.appendChild(renderAo3TagChip(warning, 'warning'));
  return wrap;
}

/**
 * Attach a cache-first live AO3 tag autocomplete menu to a text `<input>`.
 * Typing queries local cached tags first (zero AO3 requests when hits exist),
 * with an inline “Search AO3 live for …” option to force an upstream fetch and
 * cache the returned tags permanently.
 */
export function attachAo3Autocomplete(input, { kind = 'tag', onPick } = {}) {
  if (!input || !input.parentElement) return { destroy() {} };
  const listId = `ao3-ac-${Math.random().toString(36).slice(2, 9)}`;
  const wrap = el('div', { class: 'ao3-ac-wrap' });
  input.parentElement.insertBefore(wrap, input);
  wrap.appendChild(input);

  input.setAttribute('role', 'combobox');
  input.setAttribute('aria-autocomplete', 'list');
  input.setAttribute('aria-expanded', 'false');
  input.setAttribute('aria-controls', listId);

  const menu = el('ul', { class: 'ao3-ac-menu', id: listId, role: 'listbox', hidden: true });
  wrap.appendChild(menu);

  let timer = 0;
  let seq = 0;
  let activeIndex = -1;
  let currentHits = [];
  let controller = null;
  let destroyed = false;

  function cancelPending() {
    window.clearTimeout(timer);
    timer = 0;
    if (controller) {
      try {
        controller.abort();
      } catch {
        /* ignore */
      }
      controller = null;
    }
    seq += 1;
  }

  function closeMenu() {
    cancelPending();
    currentHits = [];
    activeIndex = -1;
    menu.textContent = '';
    menu.hidden = true;
    input.setAttribute('aria-expanded', 'false');
  }

  function pick(name) {
    input.value = name;
    closeMenu();
    if (typeof onPick === 'function') onPick(name);
  }

  function updateActive(nextIdx) {
    const options = [...menu.querySelectorAll('.ao3-ac-item')];
    if (!options.length) {
      activeIndex = -1;
      return;
    }
    activeIndex = ((nextIdx % options.length) + options.length) % options.length;
    options.forEach((opt, idx) => {
      const selected = idx === activeIndex;
      opt.setAttribute('aria-selected', String(selected));
      opt.classList.toggle('ao3-ac-item--active', selected);
    });
  }

  function renderMenu(term, data, liveRequested) {
    menu.textContent = '';
    currentHits = Array.isArray(data && data.hits) ? data.hits : [];
    activeIndex = -1;
    const source = String((data && data.source) || 'cache');

    if (currentHits.length) {
      menu.appendChild(
        el(
          'li',
          { class: 'ao3-ac-header', role: 'presentation' },
          source === 'remote' ? 'Live AO3 (saved to local cache)' : 'Local tag cache (instant)',
        ),
      );
      currentHits.forEach((hit) => {
        const name = String(hit.name || '').trim();
        if (!name) return;
        const meta = [];
        if (hit.kind && kind === 'tag' && KIND_LABELS[hit.kind]) meta.push(KIND_LABELS[hit.kind]);
        if (Number(hit.work_count) > 0) meta.push(`${Number(hit.work_count).toLocaleString()} works`);
        const item = el(
          'li',
          {
            class: 'ao3-ac-item',
            role: 'option',
            'aria-selected': 'false',
            dataset: { value: name },
          },
          el('span', { class: 'ao3-ac-name' }, name),
          meta.length ? el('span', { class: 'ao3-ac-meta' }, meta.join(' · ')) : null,
        );
        item.addEventListener('mousedown', (event) => {
          event.preventDefault();
          pick(name);
        });
        menu.appendChild(item);
      });
    } else {
      menu.appendChild(
        el(
          'li',
          { class: 'ao3-ac-empty', role: 'presentation' },
          liveRequested ? `No AO3 tags matched “${term}”.` : `No cached tags matched “${term}”.`,
        ),
      );
    }

    if (!liveRequested && source !== 'remote') {
      const liveAction = el(
        'li',
        { class: 'ao3-ac-action', role: 'option', 'aria-selected': 'false' },
        `Search AO3 live for “${term}”`,
      );
      liveAction.addEventListener('mousedown', (event) => {
        event.preventDefault();
        void fetchSuggestions(term, { live: true });
      });
      menu.appendChild(liveAction);
    }

    menu.hidden = false;
    input.setAttribute('aria-expanded', 'true');
  }

  async function fetchSuggestions(term, { live = false } = {}) {
    if (destroyed) return;
    const cleaned = String(term || '').trim();
    if (cleaned.length < 2) {
      closeMenu();
      return;
    }
    if (controller) controller.abort();
    controller = typeof AbortController === 'function' ? new AbortController() : null;
    const token = ++seq;
    if (live) {
      menu.textContent = '';
      menu.appendChild(el('li', { class: 'ao3-ac-empty', role: 'presentation' }, `Searching AO3 for “${cleaned}”…`));
      menu.hidden = false;
      input.setAttribute('aria-expanded', 'true');
    }
    try {
      const data = await autocompleteAo3(kind, cleaned, {
        live,
        limit: 12,
        signal: controller ? controller.signal : undefined,
      });
      if (destroyed || token !== seq) return;
      renderMenu(cleaned, data, live);
    } catch (err) {
      if (destroyed || token !== seq || (err && err.name === 'AbortError')) return;
      menu.textContent = '';
      menu.appendChild(
        el('li', { class: 'ao3-ac-empty', role: 'presentation' }, errorMessage(err, 'Tag lookup failed.')),
      );
      menu.hidden = false;
    }
  }

  function onInput() {
    cancelPending();
    const val = input.value.trim();
    if (val.length < 2) {
      closeMenu();
      return;
    }
    timer = window.setTimeout(() => {
      void fetchSuggestions(val, { live: false });
    }, 220);
  }

  function onKeydown(event) {
    if (menu.hidden) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      updateActive(activeIndex + 1);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      updateActive(activeIndex <= 0 ? currentHits.length - 1 : activeIndex - 1);
    } else if (event.key === 'Enter' && activeIndex >= 0 && currentHits[activeIndex]) {
      event.preventDefault();
      pick(currentHits[activeIndex].name);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      closeMenu();
    }
  }

  function onBlur() {
    window.setTimeout(() => {
      if (!destroyed) closeMenu();
    }, 120);
  }

  input.addEventListener('input', onInput);
  input.addEventListener('keydown', onKeydown);
  input.addEventListener('blur', onBlur);

  return {
    close: closeMenu,
    destroy() {
      destroyed = true;
      cancelPending();
      input.removeEventListener('input', onInput);
      input.removeEventListener('keydown', onKeydown);
      input.removeEventListener('blur', onBlur);
    },
  };
}

/**
 * Known Tags & Live Tag Search browser panel for `/read/ao3`.
 * Defaults to local `ao3_known_tags` (zero upstream calls) and lets users
 * trigger a live AO3 tag search whose results are cached locally and link
 * straight into `/read/ao3/tag/:tag`.
 */
export function createKnownTagsPanel() {
  let activeKind = 'all';
  let destroyed = false;
  let filterTimer = 0;
  let seq = 0;

  const queryInput = el('input', {
    class: 'read-input',
    id: 'ao3-tag-browser-input',
    type: 'search',
    placeholder: 'Filter cached tags or search AO3 live…',
    autocomplete: 'off',
    'aria-label': 'Filter cached AO3 tags or search AO3 live',
  });
  const liveBtn = button({
    label: 'Search AO3 tags',
    icon: 'search',
    variant: 'tonal',
    type: 'submit',
    id: 'ao3-tag-browser-live',
  });
  const form = el('form', { class: 'ao3-tag-browser-form' }, queryInput, liveBtn);

  const chipRow = el('div', {
    class: 'ao3-mode-tabs',
    role: 'group',
    'aria-label': 'Filter cached AO3 tags by kind',
  });
  const chipButtons = new Map();
  for (const item of AO3_TAG_KINDS) {
    const btn = el(
      'button',
      {
        type: 'button',
        class: 'ao3-mode-tab',
        'aria-selected': String(item.id === activeKind),
      },
      item.label,
    );
    btn.addEventListener('click', () => {
      activeKind = item.id;
      for (const [id, node] of chipButtons.entries()) {
        node.setAttribute('aria-selected', String(id === activeKind));
      }
      void loadLocal();
    });
    chipButtons.set(item.id, btn);
    chipRow.appendChild(btn);
  }

  const statusLine = el('p', { class: 'ao3-hub-note', id: 'ao3-tag-browser-status' }, 'Loading local tag cache…');
  const grid = el('div', { class: 'ao3-known-tags-grid', id: 'ao3-tag-browser-grid' });

  const panel = el(
    'section',
    { class: 'ao3-panel', id: 'ao3-tag-browser' },
    el(
      'div',
      { class: 'ao3-panel-head' },
      el('h2', { class: 'ao3-panel-title' }, 'AO3 Tags (Local Cache & Live Search)'),
      el('span', { class: 'ao3-hub-note' }, 'Click any tag to browse live AO3 works'),
    ),
    form,
    chipRow,
    statusLine,
    grid,
  );

  function updateCounts(counts) {
    if (!counts || typeof counts !== 'object') return;
    let total = 0;
    for (const [k, v] of Object.entries(counts)) {
      if (k !== 'pseud' && Number.isFinite(Number(v))) total += Number(v);
    }
    for (const item of AO3_TAG_KINDS) {
      const btn = chipButtons.get(item.id);
      if (!btn) continue;
      const n = item.id === 'all' ? total : Number(counts[item.id] ?? 0);
      btn.textContent = n > 0 ? `${item.label} (${n.toLocaleString()})` : item.label;
    }
  }

  function renderTags(items, { emptyTitle, emptyMessage } = {}) {
    grid.textContent = '';
    if (!items.length) {
      grid.appendChild(
        emptyState({
          icon: 'ao3',
          title: emptyTitle || 'No tags found',
          message: emptyMessage || 'Click “Search AO3 tags” to query AO3 live and cache matching tags.',
        }),
      );
      return;
    }
    for (const entry of items) {
      const name = String(entry && entry.name ? entry.name : '').trim();
      if (!name) continue;
      const metaParts = [];
      if (entry.kind && KIND_LABELS[entry.kind]) metaParts.push(KIND_LABELS[entry.kind]);
      if (Number(entry.work_count) > 0) metaParts.push(`${Number(entry.work_count).toLocaleString()} works`);
      else if (Number(entry.use_count) > 1) metaParts.push(`seen ${Number(entry.use_count)}×`);
      grid.appendChild(
        el(
          'a',
          { class: 'ao3-tag-card', href: ao3TagRoute(name) },
          el('span', { class: 'ao3-tag-card-name' }, name),
          metaParts.length ? el('span', { class: 'ao3-tag-card-meta' }, metaParts.join(' · ')) : null,
        ),
      );
    }
  }

  async function loadLocal() {
    const token = ++seq;
    const term = queryInput.value.trim();
    try {
      const data = await knownAo3Tags({
        q: term || undefined,
        kind: activeKind !== 'all' ? activeKind : undefined,
        limit: 80,
      });
      if (destroyed || token !== seq) return;
      updateCounts(data && data.counts);
      const items = Array.isArray(data && data.tags) ? data.tags : [];
      const total = Number((data && data.total) ?? items.length);
      statusLine.textContent = term
        ? `${total.toLocaleString()} cached ${total === 1 ? 'tag' : 'tags'} matching “${term}” (0 AO3 requests)`
        : `${total.toLocaleString()} cached ${total === 1 ? 'tag' : 'tags'} stored locally (0 AO3 requests)`;
      renderTags(items, {
        emptyTitle: term ? 'No cached tags matched' : 'No cached AO3 tags yet',
        emptyMessage: term
          ? 'Press Enter or click “Search AO3 tags” to fetch live from AO3 and save matching tags locally.'
          : 'Tags are cached automatically as you search AO3, browse tags, or open works — or search live above.',
      });
    } catch (err) {
      if (destroyed || token !== seq) return;
      statusLine.textContent = errorMessage(err, 'Could not load local tag cache.');
    }
  }

  async function runLiveSearch() {
    const term = queryInput.value.trim();
    if (!term) {
      await loadLocal();
      return;
    }
    const token = ++seq;
    setButtonBusy(liveBtn, true, 'Searching…');
    statusLine.textContent = `Searching AO3 live for tags matching “${term}”…`;
    try {
      const data = await searchAo3Tags({
        q: term,
        kind: activeKind !== 'all' ? activeKind : undefined,
        live: 'true',
        limit: 80,
      });
      if (destroyed || token !== seq) return;
      const items = Array.isArray(data && data.tags) ? data.tags : [];
      const source = String((data && data.source) || 'remote');
      statusLine.textContent =
        source === 'remote'
          ? `${items.length.toLocaleString()} live AO3 ${items.length === 1 ? 'tag' : 'tags'} for “${term}” (saved to local cache)`
          : `${items.length.toLocaleString()} cached ${items.length === 1 ? 'tag' : 'tags'} for “${term}”${data && data.warning ? ` — ${data.warning}` : ''}`;
      renderTags(items, {
        emptyTitle: `No AO3 tags matched “${term}”`,
        emptyMessage: 'Try a broader spelling or switch the tag kind filter.',
      });
      // Refresh counts quietly after harvesting.
      knownAo3Tags({ limit: 1 })
        .then((meta) => {
          if (!destroyed && meta && meta.counts) updateCounts(meta.counts);
        })
        .catch(() => {});
    } catch (err) {
      if (destroyed || token !== seq) return;
      statusLine.textContent = errorMessage(err, 'Live AO3 tag search failed.');
    } finally {
      if (!destroyed && token === seq) setButtonBusy(liveBtn, false);
    }
  }

  queryInput.addEventListener('input', () => {
    window.clearTimeout(filterTimer);
    filterTimer = window.setTimeout(() => {
      void loadLocal();
    }, 180);
  });

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    void runLiveSearch();
  });

  return {
    element: panel,
    refresh: () => void loadLocal(),
    destroy() {
      destroyed = true;
      window.clearTimeout(filterTimer);
      seq += 1;
    },
  };
}
