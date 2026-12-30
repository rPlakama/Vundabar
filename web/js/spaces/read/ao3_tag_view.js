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
  linkButton,
  renderSkeleton,
  setButtonBusy,
} from '../../core/components.js';
import { createSearchRunner } from '../../core/search_view_shared.js';
import * as read from './api_read.js';
import { AO3_RATINGS, AO3_SORTS, createAo3TagField } from './ao3_filters.js';
import { joinAo3Tags } from './ao3_tag_list.js';
import {
  createAo3Importer,
  getAo3TagWorks,
  renderAo3CacheBanner,
  renderAo3ResultsHead,
  renderAo3WorkCard,
} from './ao3_tags_shared.js';

export async function mount(root, ctx) {
  const runner = createSearchRunner();
  const importCard = createAo3Importer(ctx);
  const qParam = (name) => (ctx.query && typeof ctx.query.get === 'function' ? String(ctx.query.get(name) || '') : '');
  const tag = String(qParam('name') || (ctx.params && ctx.params.tag) || '').trim();

  const page = el('div', { class: 'page read-page ao3-page ao3-tag-page', id: 'ao3-tag-page' });
  const backRow = el(
    'div',
    { class: 'ao3-back-row' },
    linkButton({ href: '/read/ao3', label: 'Back to AO3', icon: 'back', variant: 'text', id: 'ao3-tag-back' }),
  );
  const tabsHost = read.readExtendedTabs({ active: 'ao3', navigate: (to) => ctx.navigate(to) });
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
      runner.dispose();
      extraTagField.destroy();
    });
    return;
  }

  function syncUrl() {
    const params = new URLSearchParams();
    params.set('name', tag);
    if (state.q) params.set('q', state.q);
    if (state.tag) params.set('tag', state.tag);
    if (state.rating) params.set('rating', state.rating);
    if (state.sort) params.set('sort', state.sort);
    if (state.page > 1) params.set('page', String(state.page));
    const qs = params.toString();
    try {
      window.history.replaceState(window.history.state, '', `/read/ao3/tag?${qs}`);
    } catch {
      /* ignore */
    }
  }

  function renderCard(card) {
    return renderAo3WorkCard(card, { onImport: importCard });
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

    resultsHost.appendChild(
      renderAo3ResultsHead({
        countText: results.length
          ? `Page ${state.page} · ${results.length} ${results.length === 1 ? 'work' : 'works'}`
          : 'No works matched',
        source,
      }),
    );

    const banner = renderAo3CacheBanner(data && data.warning ? String(data.warning) : '');
    if (banner) resultsHost.appendChild(banner);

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
    const req = runner.nextRequest();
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
      const data = await getAo3TagWorks(tag, params, { signal: req.signal });
      if (!req.isCurrent()) return;
      renderResults(data);
    } catch (err) {
      if (!req.isCurrent() || (err && (err.name === 'AbortError' || err.code === 'aborted'))) return;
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
      req.finish();
      if (req.isCurrent()) {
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
    runner.dispose();
    extraTagField.destroy();
  });
}

export default { mount };
