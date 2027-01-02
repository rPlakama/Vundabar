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
  icon,
  linkButton,
  renderSkeleton,
} from '../../core/components.js';
import { isAdminAuth } from '../../core/api.js';
import { syncSearchUrl } from '../../core/search_view_shared.js';
import * as read from './api_read.js';
import { createSessionCard } from './ao3_session.js';
import { createAo3SearchForm, readAo3Query, ao3QueryParams, hasAo3Filters } from './ao3_filters.js';
import { AO3_TAG_KINDS, emptyAo3Values } from './ao3_filter_defs.js';
import {
  ao3Date,
  ao3TagRoute,
  createAo3Importer,
  renderAo3CacheBanner,
  renderAo3ResultsHead,
  renderAo3TagGroup,
  renderAo3WorkCard,
  searchAo3Tags,
} from './ao3_tags_shared.js';

function isAbortError(err) {
  return Boolean(err && (err.code === 'aborted' || err.name === 'AbortError'));
}

function abortController(ctrl) {
  if (!ctrl) return;
  try {
    ctrl.abort();
  } catch {
    /* ignore */
  }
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
  let searchAbort = null;
  const importCard = createAo3Importer(ctx);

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
  const tabsHost = read.readExtendedTabs({ active: 'ao3', navigate: (to) => ctx.navigate(to) });
  const session = createSessionCard({});
  let searchForm = null;
  const resultsHost = el('section', {
    class: 'ao3-results',
    id: 'ao3-results',
    'aria-label': 'AO3 search results',
    'aria-live': 'polite',
  });
  let searchMode = ctx.query && ctx.query.get('mode') === 'tags' ? 'tags' : 'works';
  const worksModeBtn = el('button', { type: 'button', class: 'ao3-mode-btn', id: 'ao3-mode-works', 'aria-pressed': searchMode === 'works' ? 'true' : 'false' }, 'Works');
  const tagsModeBtn = el('button', { type: 'button', class: 'ao3-mode-btn', id: 'ao3-mode-tags', 'aria-pressed': searchMode === 'tags' ? 'true' : 'false' }, 'Tags');
  const modeToggle = el('div', { class: 'ao3-mode-toggle', role: 'group', 'aria-label': 'AO3 search mode' }, worksModeBtn, tagsModeBtn);

  const searchPanel = el(
    'section',
    { class: 'ao3-panel', id: 'ao3-search-panel' },
    el(
      'div',
      { class: 'ao3-panel-head' },
      el('h2', { class: 'ao3-panel-title' }, 'Search AO3'),
      modeToggle,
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

  const tagQField = read.textField({
    id: 'ao3-tag-search-input',
    name: 'tag_q',
    label: 'Tag name',
    type: 'search',
    value: (ctx.query && ctx.query.get('tag_q')) || '',
    placeholder: 'e.g. Slow Burn, Re:Zero, Subaru/Ram',
    autocomplete: 'off',
  });
  const tagKindField = read.selectField({
    id: 'ao3-tag-search-kind',
    name: 'tag_kind',
    label: 'Tag type',
    value: (ctx.query && ctx.query.get('tag_kind')) || 'tag',
    options: AO3_TAG_KINDS,
  });
  const tagSubmitBtn = button({ label: 'Search Tags', icon: 'search', variant: 'filled', type: 'submit', id: 'ao3-tag-search-submit' });
  const tagSearchForm = el(
    'form',
    { class: 'ao3-search-form', id: 'ao3-tag-search-form', role: 'search', novalidate: '', hidden: searchMode !== 'tags' },
    el('div', { class: 'ao3-filter-grid' }, tagQField.wrapper, tagKindField.wrapper),
    el('div', { class: 'ao3-filter-actions' }, tagSubmitBtn),
  );
  searchForm.element.hidden = searchMode !== 'works';

  function setSearchMode(next) {
    searchMode = next === 'tags' ? 'tags' : 'works';
    worksModeBtn.setAttribute('aria-pressed', searchMode === 'works' ? 'true' : 'false');
    tagsModeBtn.setAttribute('aria-pressed', searchMode === 'tags' ? 'true' : 'false');
    searchForm.element.hidden = searchMode !== 'works';
    tagSearchForm.hidden = searchMode !== 'tags';
    if (searchMode === 'tags') {
      syncSearchUrl(`/read/ao3${read.toQuery({ mode: 'tags', tag_q: tagQField.input.value.trim(), tag_kind: tagKindField.select.value })}`);
      showTagIdle();
    } else {
      syncSearchUrl(`/read/ao3${read.toQuery(ao3QueryParams(searchForm.readValues()))}`);
      showIdle();
    }
  }
  worksModeBtn.addEventListener('click', () => setSearchMode('works'));
  tagsModeBtn.addEventListener('click', () => setSearchMode('tags'));

  function showTagIdle() {
    resultsHost.setAttribute('aria-busy', 'false');
    resultsHost.replaceChildren(
      emptyState({
        icon: 'ao3',
        title: 'Search AO3 Tags',
        message: 'Search fandoms, relationships, characters, or freeform tags live on AO3, then click any tag to browse its works.',
      }),
    );
  }

  async function runTagSearch() {
    const q = tagQField.input.value.trim();
    const kind = tagKindField.select.value || 'tag';
    if (!q) {
      showTagIdle();
      return;
    }
    syncSearchUrl(`/read/ao3${read.toQuery({ mode: 'tags', tag_q: q, tag_kind: kind })}`);
    const token = ++searchSeq;
    abortController(searchAbort);
    const controller = new AbortController();
    searchAbort = controller;
    resultsHost.setAttribute('aria-busy', 'true');
    resultsHost.replaceChildren(renderSkeleton({ kind: 'grid', count: 6 }));
    try {
      const data = await searchAo3Tags({ q, kind, live: '1' }, { signal: controller.signal });
      if (disposed || token !== searchSeq) return;
      const tags = Array.isArray(data && data.tags) ? data.tags : [];
      resultsHost.setAttribute('aria-busy', 'false');
      resultsHost.textContent = '';
      resultsHost.appendChild(
        renderAo3ResultsHead({
          countText: tags.length ? `Showing ${tags.length} ${tags.length === 1 ? 'tag' : 'tags'}` : 'No tags found',
          source: (data && data.source) || 'remote',
        }),
      );
      if (!tags.length) {
        resultsHost.appendChild(
          emptyState({
            icon: 'ao3',
            title: 'No matching AO3 tags',
            message: 'Try a broader term or switch tag type to All tag types.',
          }),
        );
        return;
      }
      const grid = el('div', { class: 'ao3-known-tags-grid' });
      for (const entry of tags) {
        const meta = [
          entry.kind || '',
          entry.canonical ? 'Canonical' : '',
          entry.work_count != null ? `${Number(entry.work_count).toLocaleString()} works` : '',
        ].filter(Boolean).join(' · ');
        grid.appendChild(
          el(
            'a',
            { class: 'ao3-tag-card', href: ao3TagRoute(entry.name) },
            el('span', { class: 'ao3-tag-card-name' }, entry.name),
            meta ? el('span', { class: 'ao3-tag-card-meta' }, meta) : null,
          ),
        );
      }
      resultsHost.appendChild(grid);
    } catch (err) {
      if (disposed || token !== searchSeq || isAbortError(err)) return;
      resultsHost.setAttribute('aria-busy', 'false');
      resultsHost.replaceChildren(
        renderAo3Error({
          err,
          isAdmin: isAdminAuth(ctx),
          context: 'search',
          onRetry: () => {
            void runTagSearch();
          },
        }),
      );
    } finally {
      if (searchAbort === controller) searchAbort = null;
    }
  }
  tagSearchForm.addEventListener('submit', (event) => {
    event.preventDefault();
    void runTagSearch();
  });

  searchPanel.append(searchForm.element, tagSearchForm);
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
    abortController(searchAbort);
    searchAbort = null;
    searchForm.setBusy(false);
    syncSearchUrl('/read/ao3');
    showIdle();
  }

  function renderAo3Card(card) {
    return renderAo3WorkCard(card, { onImport: importCard, openClassName: 'ao3-open-btn' });
  }

  function renderResults(data) {
    resultsHost.setAttribute('aria-busy', 'false');
    resultsHost.textContent = '';
    const results = Array.isArray(data && data.results) ? data.results : [];
    const source = String((data && data.source) || 'remote');
    const total = data && Number.isFinite(Number(data.total)) ? Number(data.total) : null;
    resultsHost.appendChild(
      renderAo3ResultsHead({
        countText: results.length
          ? `Showing ${results.length}${total !== null && total > results.length ? ` of ${total}` : ''} ${total === 1 ? 'work' : 'works'}`
          : 'No works found',
        source,
        statusId: 'ao3-source',
      }),
    );

    const banner = renderAo3CacheBanner(
      [
        source === 'cache'
          ? 'Showing cached AO3 results — AO3 was unreachable or rate-limited when this search ran.'
          : '',
        data && data.warning ? String(data.warning) : '',
      ],
      { id: 'ao3-cache-banner' },
    );
    if (banner) resultsHost.appendChild(banner);

    if (!results.length) {
      resultsHost.appendChild(
        emptyState({
          icon: 'ao3',
          title: 'No AO3 works matched',
          message: 'Try a different title, fandom, or tag — or clear the filters and search again.',
          actionLabel: 'Clear filters',
          onAction: () => {
            searchForm.setValues(emptyAo3Values());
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
    syncSearchUrl(`/read/ao3${read.toQuery(params)}`);
    const token = ++searchSeq;
    abortController(searchAbort);
    const controller = new AbortController();
    searchAbort = controller;
    resultsHost.setAttribute('aria-busy', 'true');
    resultsHost.replaceChildren(renderSkeleton({ kind: 'grid', count: 6 }));
    searchForm.setBusy(true);
    try {
      const data = await read.searchAo3(params, { signal: controller.signal });
      if (disposed || token !== searchSeq) return;
      renderResults(data);
    } catch (err) {
      if (disposed || token !== searchSeq || isAbortError(err)) return;
      resultsHost.setAttribute('aria-busy', 'false');
      resultsHost.replaceChildren(
        renderAo3Error({
          err,
          isAdmin: isAdminAuth(ctx),
          context: 'search',
          onRetry: () => {
            void runSearch(values);
          },
        }),
      );
    } finally {
      if (searchAbort === controller) searchAbort = null;
      if (!disposed && token === searchSeq) searchForm.setBusy(false);
    }
  }

  if (searchMode === 'tags') {
    if (tagQField.input.value.trim()) void runTagSearch();
    else showTagIdle();
  } else if (hasAo3Filters(initial)) {
    void runSearch(initial);
  } else {
    showIdle();
  }
  void session.refresh();

  ctx.onDispose(() => {
    disposed = true;
    searchSeq += 1;
    abortController(searchAbort);
    searchAbort = null;
    searchForm.destroy();
    session.destroy();
  });
}

/* ------------------------------------------------------------------ */
/* Work detail: /read/ao3/work/:ao3_id                                 */
/* ------------------------------------------------------------------ */
export async function mountWork(root, ctx) {
  let disposed = false;
  let loadSeq = 0;
  let loadAbort = null;
  const ao3Id = ctx.params.id;

  const page = el('div', { class: 'page read-page ao3-page ao3-work-page', id: 'ao3-work-page' });
  const backRow = el('div', { class: 'ao3-back-row' }, linkButton({ href: '/read/ao3', label: 'Back to AO3', icon: 'back', variant: 'text', id: 'ao3-back' }));
  const tabsHost = read.readExtendedTabs({ active: 'ao3', navigate: (to) => ctx.navigate(to) });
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
        isAdmin: isAdminAuth(ctx),
        context: 'work',
        notFound,
        onRetry: () => {
          void load();
        },
      }),
    );
  }

  const importAo3 = createAo3Importer(ctx);
  async function importFromDetail(btn) {
    await importAo3(ao3Id, btn);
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

    const tagWrap = renderAo3TagGroup({ fandoms, tags, warnings, maxFandoms: 0, maxTags: 0 });
    if (tagWrap) hero.appendChild(tagWrap);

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
    abortController(loadAbort);
    const controller = new AbortController();
    loadAbort = controller;
    heading.textContent = 'AO3 work';
    ctx.setTitle('AO3 work');
    contentHost.textContent = '';
    contentHost.appendChild(renderSkeleton({ kind: 'detail', count: 5 }));
    try {
      const detail = await read.getAo3Work(ao3Id, { signal: controller.signal });
      if (disposed || token !== loadSeq) return;
      renderWork(detail);
    } catch (err) {
      if (disposed || token !== loadSeq || isAbortError(err)) return;
      renderError(err);
    } finally {
      if (loadAbort === controller) loadAbort = null;
    }
  }

  await load();

  ctx.onDispose(() => {
    disposed = true;
    loadSeq += 1;
    abortController(loadAbort);
    loadAbort = null;
  });
}

export default { mount, mountWork };
