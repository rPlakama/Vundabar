// Vundabar Read Extended — AO3 clickable tag browse view (`/read/ao3/tag/:tag`).
//
// Displays live AO3 works for the clicked tag (`GET /api/v1/read/ao3/tags/:tag/works`)
// with short-TTL local cache + Refresh from AO3, filter/sort controls (with
// cache-first live tag autocomplete on the extra tag input), pagination,
// clickable tags on every result card, and Import & Read.

import {
  el,
  button,
  emptyState,
  formatDate,
  icon,
  linkButton,
  renderSkeleton,
  setButtonBusy,
  showSnackbar,
} from '../../core/components.js';
import * as read from './api_read.js';
import { AO3_RATINGS, AO3_SORTS, createAo3TagField } from './ao3_filters.js';
import { joinAo3Tags } from './ao3_tag_list.js';
import {
  ao3TagRoute,
  getAo3TagWorks,
  renderAo3TagGroup,
} from './ao3_tags_shared.js';

function ao3WorkRoute(ao3Id) {
  return `/read/ao3/work/${encodeURIComponent(String(ao3Id))}`;
}

function ao3Date(value) {
  if (value === undefined || value === null || value === '') return '';
  const numeric = Number(value);
  if (Number.isFinite(numeric)) return formatDate(numeric);
  const text = String(value).trim();
  return text.length > 10 ? text.slice(0, 10) : text;
}

export async function mount(root, ctx) {
  let disposed = false;
  let loadSeq = 0;
  const importing = new Set();
  const tag = String((ctx.params && ctx.params.tag) || '').trim();

  const page = el('div', { class: 'page read-page ao3-page ao3-tag-page', id: 'ao3-tag-page' });
  const backRow = el(
    'div',
    { class: 'ao3-back-row' },
    linkButton({ href: '/read/ao3', label: 'Back to AO3', icon: 'back', variant: 'text', id: 'ao3-tag-back' }),
  );
  const tabsHost = el(
    'div',
    { class: 'read-extended-tabs' },
    read.readExtendedTabs({ active: 'ao3', navigate: (to) => ctx.navigate(to) }),
  );
  const titleEl = el('h1', { class: 'page-title', id: 'ao3-tag-heading' }, tag || 'AO3 Tag');
  const subtitleEl = el('p', { class: 'page-subtitle', id: 'ao3-tag-subtitle' }, 'Loading AO3 works for this tag…');
  const refreshBtn = button({
    label: 'Refresh from AO3',
    icon: 'refresh',
    variant: 'outlined',
    id: 'ao3-tag-refresh',
    onClick: () => {
      void load({ refresh: true });
    },
  });
  const header = el(
    'header',
    { class: 'page-header' },
    el('div', { class: 'page-header-main' }, titleEl, subtitleEl),
    el('div', { class: 'page-header-actions' }, refreshBtn),
  );

  const qParam = (name) => (ctx.query && typeof ctx.query.get === 'function' ? String(ctx.query.get(name) || '') : '');
  const state = {
    q: qParam('q'),
    tag: qParam('tag'),
    rating: qParam('rating'),
    sort: qParam('sort'),
    page: Math.max(1, Number(qParam('page')) || 1),
  };

  const qField = read.textField({
    id: 'ao3-tag-within',
    name: 'q',
    label: 'Search within results',
    type: 'search',
    value: state.q,
    placeholder: 'Keyword or title…',
    autocomplete: 'off',
  });
  const extraTagField = createAo3TagField({
    id: 'ao3-tag-extra',
    name: 'tag',
    label: 'Include tag',
    placeholder: 'e.g. Slow Burn',
    initial: state.tag,
  });
  const ratingField = read.selectField({
    id: 'ao3-tag-rating',
    name: 'rating',
    label: 'Rating',
    value: state.rating,
    options: AO3_RATINGS,
  });
  const sortField = read.selectField({
    id: 'ao3-tag-sort',
    name: 'sort',
    label: 'Sort by',
    value: state.sort,
    options: AO3_SORTS,
  });
  const applyBtn = button({ label: 'Apply filters', icon: 'search', variant: 'filled', type: 'submit' });
  const clearBtn = button({
    label: 'Reset',
    icon: 'close',
    variant: 'text',
    type: 'button',
    onClick: () => {
      qField.input.value = '';
      extraTagField.setTags([]);
      ratingField.select.value = '';
      sortField.select.value = '';
      state.q = '';
      state.tag = '';
      state.rating = '';
      state.sort = '';
      state.page = 1;
      void load();
    },
  });
  const filterForm = el(
    'form',
    { class: 'ao3-search-form', role: 'search', novalidate: '' },
    el('div', { class: 'ao3-filter-grid' }, qField.wrapper, extraTagField.field, ratingField.wrapper, sortField.wrapper),
    extraTagField.chips,
    el('div', { class: 'ao3-filter-actions' }, applyBtn, clearBtn),
  );
  const filterPanel = el('section', { class: 'ao3-panel', id: 'ao3-tag-filters' }, filterForm);
  const resultsHost = el('section', {
    class: 'ao3-results',
    id: 'ao3-tag-results',
    'aria-label': 'Tagged AO3 works',
    'aria-live': 'polite',
  });

  page.append(backRow, tabsHost, header, filterPanel, resultsHost);
  root.appendChild(page);
  ctx.setTitle(tag ? `${tag} · AO3` : 'AO3 Tag');

  if (!tag) {
    subtitleEl.textContent = 'No AO3 tag was provided.';
    resultsHost.replaceChildren(
      emptyState({
        icon: 'ao3',
        title: 'Missing AO3 tag',
        message: 'Return to the AO3 hub and pick or search for a tag.',
      }),
    );
    ctx.onDispose(() => {
      disposed = true;
      extraTagField.destroy();
    });
    return;
  }

  function syncUrl() {
    const params = new URLSearchParams();
    if (state.q) params.set('q', state.q);
    if (state.tag) params.set('tag', state.tag);
    if (state.rating) params.set('rating', state.rating);
    if (state.sort) params.set('sort', state.sort);
    if (state.page > 1) params.set('page', String(state.page));
    const qs = params.toString();
    try {
      window.history.replaceState(window.history.state, '', qs ? `${ao3TagRoute(tag)}?${qs}` : ao3TagRoute(tag));
    } catch {
      /* ignore */
    }
  }

  async function importCard(ao3Id, btn) {
    const key = String(ao3Id);
    if (importing.has(key)) return;
    importing.add(key);
    setButtonBusy(btn, true, 'Importing…');
    try {
      const result = await read.importAo3Work(ao3Id, {});
      const localId = result && result.local_work_id !== undefined && result.local_work_id !== null ? result.local_work_id : null;
      if (localId === null) throw new Error('The import did not return a local work.');
      showSnackbar(`Imported “${result.title || 'AO3 work'}” — opening reader.`, { variant: 'success' });
      ctx.navigate(read.openRoute(localId));
    } catch (err) {
      importing.delete(key);
      setButtonBusy(btn, false);
      showSnackbar(read.errorMessage(err, 'Could not import this AO3 work.'), { variant: 'error' });
    }
  }

  function renderCard(card) {
    const ao3Id = String(card && card.ao3_id !== undefined && card.ao3_id !== null ? card.ao3_id : '');
    const localId = card && card.local_work_id !== undefined && card.local_work_id !== null ? card.local_work_id : null;
    const title = (card && card.title) || 'Untitled AO3 work';
    const cardEl = el('article', { class: 'ao3-work-card', dataset: { ao3Id } });
    cardEl.appendChild(el('h3', { class: 'ao3-work-title' }, el('a', { href: ao3WorkRoute(ao3Id) }, title)));
    const authors = Array.isArray(card.authors) ? card.authors.filter(Boolean) : [];
    cardEl.appendChild(el('p', { class: 'ao3-work-authors' }, authors.length ? `by ${authors.join(', ')}` : 'by Anonymous'));
    const tagRow = renderAo3TagGroup({ fandoms: card.fandoms, tags: card.tags });
    if (tagRow) cardEl.appendChild(tagRow);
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
      onClick: () => {
        void importCard(ao3Id, importBtn);
      },
    });
    const actions = el('div', { class: 'ao3-work-actions' });
    actions.appendChild(linkButton({ href: ao3WorkRoute(ao3Id), label: 'Open', icon: 'book', variant: 'tonal' }));
    if (localId !== null) {
      actions.appendChild(linkButton({ href: read.openRoute(localId), label: 'Read locally', icon: 'read', variant: 'outlined' }));
    }
    actions.appendChild(importBtn);
    cardEl.appendChild(actions);
    return cardEl;
  }

  function renderResults(data) {
    resultsHost.setAttribute('aria-busy', 'false');
    resultsHost.textContent = '';
    const results = Array.isArray(data && data.results) ? data.results : [];
    const source = String((data && data.source) || 'remote');
    const canonical = data && data.canonical_tag ? String(data.canonical_tag) : null;
    const total = data && Number.isFinite(Number(data.total)) ? Number(data.total) : null;

    if (canonical && canonical.toLowerCase() !== tag.toLowerCase()) {
      titleEl.textContent = canonical;
      subtitleEl.textContent = `Canonical AO3 tag for “${tag}”${total !== null ? ` · ${total.toLocaleString()} works` : ''}`;
    } else {
      subtitleEl.textContent =
        total !== null
          ? `${total.toLocaleString()} AO3 ${total === 1 ? 'work' : 'works'} · page ${state.page}`
          : `Showing ${results.length} works · page ${state.page}`;
    }

    const head = el('div', { class: 'ao3-results-head' });
    head.appendChild(
      el(
        'span',
        {},
        results.length
          ? `Page ${state.page} · ${results.length} ${results.length === 1 ? 'work' : 'works'}`
          : 'No works matched',
      ),
    );
    head.appendChild(
      el(
        'span',
        { class: `ao3-status ${source === 'cache' ? 'ao3-status--warn' : 'ao3-status--on'}` },
        source === 'cache' ? 'Cached results' : 'Live from AO3',
      ),
    );
    resultsHost.appendChild(head);

    if (data && data.warning) {
      resultsHost.appendChild(
        el('div', { class: 'ao3-cache-banner', role: 'status' }, icon('info', { size: 18 }), el('span', {}, String(data.warning))),
      );
    }

    if (!results.length) {
      resultsHost.appendChild(
        emptyState({
          icon: 'ao3',
          title: 'No AO3 works matched this tag',
          message: 'Try clearing the filters or refreshing from AO3.',
        }),
      );
      return;
    }

    const list = el('div', { class: 'ao3-work-list' });
    for (const card of results) list.appendChild(renderCard(card || {}));
    resultsHost.appendChild(list);

    const pager = el('div', { class: 'ao3-pager' });
    const prevBtn = button({
      label: 'Previous',
      variant: 'outlined',
      onClick: () => {
        if (state.page > 1) {
          state.page -= 1;
          void load();
        }
      },
    });
    prevBtn.disabled = state.page <= 1;
    const nextBtn = button({
      label: 'Next',
      variant: 'outlined',
      onClick: () => {
        state.page += 1;
        void load();
      },
    });
    nextBtn.disabled = results.length < 20;
    pager.append(prevBtn, el('span', { class: 'ao3-hub-note' }, `Page ${state.page}`), nextBtn);
    resultsHost.appendChild(pager);
  }

  async function load({ refresh = false } = {}) {
    syncUrl();
    const token = ++loadSeq;
    resultsHost.setAttribute('aria-busy', 'true');
    resultsHost.replaceChildren(renderSkeleton({ kind: 'grid', count: 6 }));
    setButtonBusy(applyBtn, true, 'Loading…');
    setButtonBusy(refreshBtn, refresh, 'Refreshing…');
    try {
      const params = { page: state.page, limit: 20 };
      if (state.q) params.q = state.q;
      if (state.tag) params.tag = state.tag;
      if (state.rating) params.rating = state.rating;
      if (state.sort) params.sort = state.sort;
      if (refresh) params.refresh = 'true';
      const data = await getAo3TagWorks(tag, params);
      if (disposed || token !== loadSeq) return;
      renderResults(data);
    } catch (err) {
      if (disposed || token !== loadSeq) return;
      resultsHost.setAttribute('aria-busy', 'false');
      resultsHost.replaceChildren(
        el(
          'div',
          { class: 'ao3-error-panel', role: 'alert' },
          el('h2', { class: 'ao3-error-panel-title' }, 'Could not load works for this tag'),
          el('p', { class: 'ao3-error-panel-text' }, read.errorMessage(err, 'AO3 could not be reached.')),
          el(
            'div',
            { class: 'ao3-error-panel-actions' },
            button({
              label: 'Retry',
              icon: 'refresh',
              variant: 'filled',
              onClick: () => void load({ refresh: true }),
            }),
            linkButton({ href: '/read/ao3', label: 'Back to AO3', icon: 'back', variant: 'text' }),
          ),
        ),
      );
    } finally {
      if (!disposed && token === loadSeq) {
        setButtonBusy(applyBtn, false);
        setButtonBusy(refreshBtn, false);
      }
    }
  }

  filterForm.addEventListener('submit', (event) => {
    event.preventDefault();
    state.q = qField.input.value.trim();
    extraTagField.commitPending();
    state.tag = joinAo3Tags(extraTagField.getTags());
    state.rating = ratingField.select.value || '';
    state.sort = sortField.select.value || '';
    state.page = 1;
    void load();
  });

  await load();

  ctx.onDispose(() => {
    disposed = true;
    loadSeq += 1;
    extraTagField.destroy();
  });
}

export default { mount };
