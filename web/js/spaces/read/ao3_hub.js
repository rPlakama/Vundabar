// Vundabar Read Extended — AO3 hub (`/read/ao3`) and AO3 work detail
// (`/read/ao3/work/:ao3_id`).
//
// Hub: contextual Read Extended tabs (`Local | AO3 | Translations`), session
// status card + encrypted cookie handoff dialog, AO3 search/browse form
// (title / fandom / tag / rating / sort), results cards with Open / Import &
// Read actions, cached-source banner, and calm 503/502 handling (never crashes).
// Work detail: remote metadata + chapter list, Import & Read → `/read/open/:id`
// (or “Read locally” when the work already has a `local_work_id`).

import {
  el,
  button,
  emptyState,
  errorState,
  formatDate,
  icon,
  linkButton,
  renderSkeleton,
  setButtonBusy,
  showSnackbar,
} from '../../core/components.js';
import * as read from './api_read.js';
import { createSessionCard } from './ao3_session.js';
import { createAo3SearchForm, readAo3Query, ao3QueryParams, hasAo3Filters } from './ao3_filters.js';

function ao3WorkRoute(ao3Id) {
  return `/read/ao3/work/${encodeURIComponent(String(ao3Id))}`;
}

function ao3Date(value) {
  if (value === undefined || value === null || value === '') return '';
  const numeric = Number(value);
  if (Number.isFinite(numeric)) return formatDate(numeric);
  const text = String(value).trim();
  if (!text) return '';
  return text.length > 10 ? text.slice(0, 10) : text;
}

function isAdminUser(ctx) {
  return Boolean(ctx.auth && ctx.auth.role === 'admin');
}

function renderAo3Error({ err, isAdmin = false, onRetry, context = 'search', notFound = false }) {
  const status = Number(err && err.status) || 0;
  const raw = read.errorMessage(err, 'AO3 could not be reached.');
  const disabled = !notFound && (status === 503 || /disabled|not configured|not enabled/i.test(raw));
  const panel = el('div', { class: 'ao3-error-panel', id: 'ao3-error', role: 'alert' });
  let title;
  let text;
  if (notFound) {
    title = context === 'work' ? 'This AO3 work could not be found' : 'This page could not be found';
    text = raw || 'The work may have been removed from the archive, or the AO3 id is not valid.';
  } else if (disabled) {
    title = 'AO3 integration is disabled';
    text =
      'AO3 requests are turned off on this server, or the AO3 connection is not configured. ' +
      (isAdmin
        ? 'Enable AO3 and set its base URL in Admin → Settings → AO3, then try again.'
        : 'Ask an administrator to enable AO3 in the server settings, then try again.');
  } else {
    title = context === 'work' ? 'AO3 work could not be loaded' : 'AO3 could not be reached';
    text =
      `${raw} The passive AO3 client may be rate-limited, or the archive may be offline. ` +
      'Cached results and works you already imported stay available.';
  }
  panel.appendChild(el('h2', { class: 'ao3-error-panel-title' }, title));
  panel.appendChild(el('p', { class: 'ao3-error-panel-text' }, text));
  if (!notFound && disabled && raw && !/disabled|not configured|not enabled/i.test(raw)) {
    panel.appendChild(el('p', { class: 'ao3-error-panel-text' }, raw));
  }
  const actions = el('div', { class: 'ao3-error-panel-actions' });
  if (disabled && isAdmin) {
    actions.appendChild(linkButton({ href: '/admin/settings', label: 'Open Admin settings', icon: 'settings', variant: 'filled' }));
  }
  actions.appendChild(button({ label: 'Retry', icon: 'refresh', variant: disabled && isAdmin ? 'tonal' : 'filled', onClick: () => onRetry() }));
  actions.appendChild(linkButton({ href: '/read/libraries', label: 'Browse local libraries', icon: 'library', variant: 'text' }));
  panel.appendChild(actions);
  return panel;
}

/* ------------------------------------------------------------------ */
/* Hub: /read/ao3                                                      */
/* ------------------------------------------------------------------ */
export async function mount(root, ctx) {
  let disposed = false;
  let searchSeq = 0;
  const importing = new Set();

  const page = el('div', { class: 'page read-page ao3-page', id: 'ao3-page' });
  const header = el(
    'header',
    { class: 'page-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title' }, 'AO3'),
      el('p', { class: 'page-subtitle' }, 'Browse Archive of Our Own, import works into your library, and read them in the shared reader.'),
    ),
  );
  const tabsHost = el('div', { class: 'read-extended-tabs' }, read.readExtendedTabs({ active: 'ao3', navigate: (to) => ctx.navigate(to) }));
  const session = createSessionCard({});
  let searchForm = null;
  const resultsHost = el('section', {
    class: 'ao3-results',
    id: 'ao3-results',
    'aria-label': 'AO3 search results',
    'aria-live': 'polite',
  });
  const searchPanel = el(
    'section',
    { class: 'ao3-panel', id: 'ao3-search-panel' },
    el(
      'div',
      { class: 'ao3-panel-head' },
      el('h2', { class: 'ao3-panel-title' }, 'Search AO3'),
      el('span', { class: 'ao3-hub-note' }, 'Passive, rate-governed browsing'),
    ),
  );
  const initial = readAo3Query(ctx.query);
  searchForm = createAo3SearchForm({
    initial,
    onSubmit: (values) => {
      void runSearch(values);
    },
    onClear: () => clearSearch(),
  });
  searchPanel.appendChild(searchForm.element);
  page.append(header, tabsHost, session.element, searchPanel, resultsHost);
  root.appendChild(page);
  ctx.setTitle('AO3');

  function showIdle() {
    resultsHost.setAttribute('aria-busy', 'false');
    resultsHost.replaceChildren(
      emptyState({
        icon: 'ao3',
        title: 'Search the Archive',
        message: 'Enter a title, fandom, or tag above to browse AO3. Imported works stay in your local library and open in the shared reader.',
      }),
    );
  }

  function clearSearch() {
    searchSeq += 1;
    searchForm.setBusy(false);
    try {
      window.history.replaceState(window.history.state, '', '/read/ao3');
    } catch {
      /* ignore */
    }
    showIdle();
  }

  function renderAo3Card(card) {
    const ao3Id = String(card && card.ao3_id !== undefined && card.ao3_id !== null ? card.ao3_id : '');
    const localId = card && card.local_work_id !== undefined && card.local_work_id !== null ? card.local_work_id : null;
    const title = (card && card.title) || 'Untitled AO3 work';
    const cardEl = el('article', { class: 'ao3-work-card', dataset: { ao3Id } });
    cardEl.appendChild(el('h3', { class: 'ao3-work-title' }, el('a', { href: ao3WorkRoute(ao3Id) }, title)));
    const authors = Array.isArray(card.authors) ? card.authors.filter(Boolean) : [];
    cardEl.appendChild(el('p', { class: 'ao3-work-authors' }, authors.length ? `by ${authors.join(', ')}` : 'by Anonymous'));
    const fandoms = Array.isArray(card.fandoms) ? card.fandoms.filter(Boolean) : [];
    const tags = Array.isArray(card.tags) ? card.tags.filter(Boolean) : [];
    if (fandoms.length || tags.length) {
      const tagWrap = el('div', { class: 'ao3-work-tags' });
      for (const fandom of fandoms.slice(0, 3)) tagWrap.appendChild(el('span', { class: 'ao3-tag ao3-tag--fandom' }, fandom));
      for (const tag of tags.slice(0, 8)) tagWrap.appendChild(el('span', { class: 'ao3-tag' }, tag));
      cardEl.appendChild(tagWrap);
    }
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
        void importCard(ao3Id, importBtn);
      },
    });
    const actions = el('div', { class: 'ao3-work-actions' });
    actions.appendChild(linkButton({ href: ao3WorkRoute(ao3Id), label: 'Open', icon: 'book', variant: 'tonal', className: 'ao3-open-btn' }));
    if (localId !== null) {
      actions.appendChild(linkButton({ href: read.openRoute(localId), label: 'Read locally', icon: 'read', variant: 'outlined' }));
    }
    actions.appendChild(importBtn);
    cardEl.appendChild(actions);
    return cardEl;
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

  function renderResults(data) {
    resultsHost.setAttribute('aria-busy', 'false');
    resultsHost.textContent = '';
    const results = Array.isArray(data && data.results) ? data.results : [];
    const source = String((data && data.source) || 'remote');
    const head = el('div', { class: 'ao3-results-head' });
    const total = data && Number.isFinite(Number(data.total)) ? Number(data.total) : null;
    head.appendChild(
      el(
        'span',
        {},
        results.length
          ? `Showing ${results.length}${total !== null && total > results.length ? ` of ${total}` : ''} ${total === 1 ? 'work' : 'works'}`
          : 'No works found',
      ),
    );
    head.appendChild(
      el(
        'span',
        { class: `ao3-status ${source === 'cache' ? 'ao3-status--warn' : 'ao3-status--on'}`, id: 'ao3-source' },
        source === 'cache' ? 'Cached results' : 'Live from AO3',
      ),
    );
    resultsHost.appendChild(head);

    const warnings = [];
    if (source === 'cache') warnings.push('Showing cached AO3 results — AO3 was unreachable or rate-limited when this search ran.');
    if (data && data.warning) warnings.push(String(data.warning));
    if (warnings.length) {
      resultsHost.appendChild(
        el('div', { class: 'ao3-cache-banner', id: 'ao3-cache-banner', role: 'status' }, icon('info', { size: 18 }), el('span', {}, warnings.join(' '))),
      );
    }

    if (!results.length) {
      resultsHost.appendChild(
        emptyState({
          icon: 'ao3',
          title: 'No AO3 works matched',
          message: 'Try a different title, fandom, or tag — or clear the filters and search again.',
          actionLabel: 'Clear filters',
          onAction: () => {
            searchForm.setValues({ q: '', fandom: '', tag: '', rating: '', sort: '' });
            clearSearch();
          },
        }),
      );
      return;
    }

    const list = el('div', { class: 'ao3-work-list' });
    for (const card of results) list.appendChild(renderAo3Card(card || {}));
    resultsHost.appendChild(list);
  }

  async function runSearch(values) {
    const params = ao3QueryParams(values, { limit: 20 });
    try {
      const qs = new URLSearchParams(params).toString();
      window.history.replaceState(window.history.state, '', `/read/ao3${qs ? `?${qs}` : ''}`);
    } catch {
      /* ignore */
    }
    const token = ++searchSeq;
    resultsHost.setAttribute('aria-busy', 'true');
    resultsHost.replaceChildren(renderSkeleton({ kind: 'grid', count: 6 }));
    searchForm.setBusy(true);
    try {
      const data = await read.searchAo3(params);
      if (disposed || token !== searchSeq) return;
      renderResults(data);
    } catch (err) {
      if (disposed || token !== searchSeq) return;
      resultsHost.setAttribute('aria-busy', 'false');
      resultsHost.replaceChildren(
        renderAo3Error({
          err,
          isAdmin: isAdminUser(ctx),
          context: 'search',
          onRetry: () => {
            void runSearch(values);
          },
        }),
      );
    } finally {
      if (!disposed && token === searchSeq) searchForm.setBusy(false);
    }
  }

  if (hasAo3Filters(initial)) {
    void runSearch(initial);
  } else {
    showIdle();
  }
  void session.refresh();

  ctx.onDispose(() => {
    disposed = true;
    searchSeq += 1;
    session.destroy();
  });
}

/* ------------------------------------------------------------------ */
/* Work detail: /read/ao3/work/:ao3_id                                 */
/* ------------------------------------------------------------------ */
export async function mountWork(root, ctx) {
  let disposed = false;
  let loadSeq = 0;
  let importing = false;
  const ao3Id = ctx.params.id;

  const page = el('div', { class: 'page read-page ao3-page ao3-work-page', id: 'ao3-work-page' });
  const backRow = el('div', { class: 'ao3-back-row' }, linkButton({ href: '/read/ao3', label: 'Back to AO3', icon: 'back', variant: 'text', id: 'ao3-back' }));
  const tabsHost = el('div', { class: 'read-extended-tabs' }, read.readExtendedTabs({ active: 'ao3', navigate: (to) => ctx.navigate(to) }));
  const heading = el('h1', { class: 'page-title', id: 'ao3-work-heading' }, 'AO3 work');
  const header = el('header', { class: 'page-header' }, el('div', { class: 'page-header-main' }, heading));
  const contentHost = el('div', { class: 'ao3-work-detail', id: 'ao3-work-detail' });
  page.append(backRow, tabsHost, header, contentHost);
  root.appendChild(page);
  ctx.setTitle('AO3 work');

  function renderError(err) {
    const status = Number(err && err.status) || 0;
    const notFound = status === 404;
    heading.textContent = notFound ? 'AO3 work not found' : 'AO3 work unavailable';
    ctx.setTitle(notFound ? 'AO3 work not found' : 'AO3 work');
    contentHost.textContent = '';
    contentHost.appendChild(
      renderAo3Error({
        err,
        isAdmin: isAdminUser(ctx),
        context: 'work',
        notFound,
        onRetry: () => {
          void load();
        },
      }),
    );
  }

  async function importFromDetail(btn) {
    if (importing) return;
    importing = true;
    setButtonBusy(btn, true, 'Importing…');
    try {
      const result = await read.importAo3Work(ao3Id, {});
      const localId = result && result.local_work_id !== undefined && result.local_work_id !== null ? result.local_work_id : null;
      if (localId === null) throw new Error('The import did not return a local work.');
      showSnackbar(`Imported “${result.title || 'AO3 work'}” — opening reader.`, { variant: 'success' });
      ctx.navigate(read.openRoute(localId));
    } catch (err) {
      importing = false;
      setButtonBusy(btn, false);
      showSnackbar(read.errorMessage(err, 'Could not import this AO3 work.'), { variant: 'error' });
    }
  }

  function renderWork(detail) {
    const work = (detail && detail.work) || {};
    const title = work.title || 'AO3 work';
    const localId = detail && detail.local_work_id !== undefined && detail.local_work_id !== null
      ? detail.local_work_id
      : work.local_work_id !== undefined && work.local_work_id !== null
        ? work.local_work_id
        : null;
    const authors = Array.isArray(work.authors) ? work.authors.filter(Boolean) : [];
    const fandoms = Array.isArray(work.fandoms) ? work.fandoms.filter(Boolean) : [];
    const tags = Array.isArray(work.tags) ? work.tags.filter(Boolean) : [];
    const warnings = Array.isArray(work.warnings) ? work.warnings.filter(Boolean) : [];
    const chapterTitles = Array.isArray(detail && detail.chapter_titles) ? detail.chapter_titles : [];

    heading.textContent = title;
    ctx.setTitle(title);
    contentHost.textContent = '';

    const hero = el('section', { class: 'ao3-work-hero', 'aria-label': 'AO3 work details' });
    hero.appendChild(el('p', { class: 'ao3-work-hero-authors' }, authors.length ? `by ${authors.join(', ')}` : 'by Anonymous'));

    const pills = el('div', { class: 'read-badge-row' });
    if (work.rating) pills.appendChild(el('span', { class: 'read-pill read-pill--accent' }, String(work.rating)));
    if (work.category) pills.appendChild(el('span', { class: 'read-pill' }, String(work.category)));
    if (Number(work.words) > 0) pills.appendChild(el('span', { class: 'read-pill' }, `${Number(work.words).toLocaleString()} words`));
    if (Number(work.chapters) > 0) pills.appendChild(el('span', { class: 'read-pill' }, `${Number(work.chapters)} ${Number(work.chapters) === 1 ? 'chapter' : 'chapters'}`));
    if (Number(work.kudos) > 0) pills.appendChild(el('span', { class: 'read-pill' }, `${Number(work.kudos).toLocaleString()} kudos`));
    if (work.updated_at) pills.appendChild(el('span', { class: 'read-pill' }, `Updated ${ao3Date(work.updated_at)}`));
    if (pills.childElementCount) hero.appendChild(pills);

    if (work.summary) hero.appendChild(el('p', { class: 'ao3-work-hero-summary' }, work.summary));

    if (fandoms.length || tags.length || warnings.length) {
      const tagWrap = el('div', { class: 'ao3-work-tags' });
      for (const fandom of fandoms) tagWrap.appendChild(el('span', { class: 'ao3-tag ao3-tag--fandom' }, fandom));
      for (const tag of tags) tagWrap.appendChild(el('span', { class: 'ao3-tag' }, tag));
      for (const warning of warnings) tagWrap.appendChild(el('span', { class: 'ao3-tag ao3-tag--warning' }, warning));
      hero.appendChild(tagWrap);
    }

    const actions = el('div', { class: 'ao3-work-actions' });
    if (localId !== null) {
      actions.appendChild(linkButton({ href: read.openRoute(localId), label: 'Read locally', icon: 'read', variant: 'filled', id: 'ao3-import' }));
      actions.appendChild(linkButton({ href: read.workRoute(localId), label: 'Local work page', icon: 'book', variant: 'tonal' }));
      hero.appendChild(el('p', { class: 'ao3-hub-note' }, 'This work is already imported into your library — open it in the shared reader.'));
    } else {
      const importBtn = button({
        label: 'Import & Read',
        icon: 'download',
        variant: 'filled',
        id: 'ao3-import',
        onClick: () => {
          void importFromDetail(importBtn);
        },
      });
      actions.appendChild(importBtn);
      hero.appendChild(el('p', { class: 'ao3-hub-note' }, 'Importing fetches this work through the server’s passive AO3 client and adds it to your local library so you can read it offline.'));
    }
    actions.appendChild(linkButton({ href: '/read/ao3', label: 'Back to AO3', icon: 'back', variant: 'text' }));
    hero.appendChild(actions);
    contentHost.appendChild(hero);

    const chaptersSection = el('section', { class: 'read-detail-section', id: 'ao3-chapters' });
    chaptersSection.appendChild(el('h2', { class: 'read-detail-section-title' }, `Chapters${chapterTitles.length ? ` (${chapterTitles.length})` : ''}`));
    if (chapterTitles.length) {
      const list = el('ol', { class: 'ao3-chapter-list' });
      chapterTitles.forEach((chapterTitle, index) => {
        list.appendChild(
          el(
            'li',
            { class: 'ao3-chapter-item' },
            el('span', { class: 'ao3-chapter-num' }, `Ch. ${index + 1}`),
            el('span', {}, chapterTitle || `Chapter ${index + 1}`),
          ),
        );
      });
      chaptersSection.appendChild(list);
    } else {
      chaptersSection.appendChild(el('p', { class: 'read-subtle' }, 'No chapter list is available for this work.'));
    }
    if (localId === null) {
      chaptersSection.appendChild(el('p', { class: 'ao3-hub-note' }, 'Import this work to read its chapters in the shared reader (with bookmarks, highlights and offline caching).'));
    }
    contentHost.appendChild(chaptersSection);
  }

  async function load() {
    const token = ++loadSeq;
    heading.textContent = 'AO3 work';
    ctx.setTitle('AO3 work');
    contentHost.textContent = '';
    contentHost.appendChild(renderSkeleton({ kind: 'detail', count: 5 }));
    try {
      const detail = await read.getAo3Work(ao3Id);
      if (disposed || token !== loadSeq) return;
      renderWork(detail);
    } catch (err) {
      if (disposed || token !== loadSeq) return;
      renderError(err);
    }
  }

  await load();

  ctx.onDispose(() => {
    disposed = true;
    loadSeq += 1;
  });
}

export default { mount, mountWork };
