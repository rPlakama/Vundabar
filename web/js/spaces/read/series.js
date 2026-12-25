// Vundabar Read Space — Series detail (`/read/series/:id`).
//
// Hero: cover (`<img>` only when `series.cover_url` exists, else the
// `.read-hero-monogram` fallback), "Series" eyebrow, the page's single <h1>
// (hero title), year / work-count / kind pills and overview, with the cover
// palette scoped to the hero (`applyCoverPalette`, cleared on dispose). The
// resume CTA (`#read-resume`) opens `/read/open/:id` — labelled "Resume" when
// the resume work has progress, otherwise "Start reading" — next to a
// "Details" link to `/read/work/:id`. Works render in natural volume/chapter
// order as `ol.read-order-list` rows: index, title link to `/read/work/:id`,
// kind/format + progress %, a `--vnd-progress` bar and a Read/Resume link to
// `/read/open/:id`; the resume work's row is highlighted. Loading renders a
// page-title "Series" + detail skeleton; 404/error renders a page-title
// "Series" + errorState with Retry and a `/read/libraries` link; an empty
// works list renders emptyState.

import {
  button,
  clearChildren,
  el,
  emptyState,
  errorState,
  formatPct,
  icon,
  linkButton,
  renderSkeleton,
  splitLinkButton,
} from '../../core/components.js';
import { openIdentifyDialog } from '../../core/identify_dialog.js';
import { applyCoverPalette, clearCoverPalette } from '../../core/theme.js';
import * as read from './api_read.js';

function clampPct(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return 0;
  return Math.min(100, Math.max(0, Math.round(n * 10) / 10));
}

/** `progress_pct` is 0..100; `progress.pct` is a 0..1 fraction (defensive fallback). */
function workPct(work) {
  if (work && typeof work.progress_pct === 'number' && Number.isFinite(work.progress_pct)) {
    return clampPct(work.progress_pct);
  }
  const progress = work && work.progress;
  if (progress && typeof progress.pct === 'number' && Number.isFinite(progress.pct)) {
    return clampPct(progress.pct <= 1 ? progress.pct * 100 : progress.pct);
  }
  return 0;
}

function monogram(title) {
  const words = String(title || '').trim().split(/\s+/).filter(Boolean);
  if (!words.length) return 'Read';
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
}

function errorDetail(error, validId) {
  const status = Number(error && error.status) || 0;
  if (!validId || status === 404) return 'This series does not exist or may have been removed from your library.';
  if (status === 403) return 'Your account does not have access to this series.';
  if (status === 401) return 'Your session expired. Sign in again to continue.';
  return read.errorMessage(error, 'We could not load this series. Check your connection and try again.');
}

function progressBar(pct, title) {
  const value = clampPct(pct);
  const fill = el('span', { class: 'read-order-progress-fill', 'aria-hidden': 'true' });
  fill.style.setProperty('--vnd-progress', `${value}%`);
  return el(
    'div',
    {
      class: 'read-order-progress',
      role: 'progressbar',
      'aria-label': `Reading progress for ${title}`,
      'aria-valuemin': '0',
      'aria-valuemax': '100',
      'aria-valuenow': String(Math.round(value)),
    },
    fill,
  );
}

/** One ordered work row; returns null when the wire item has no id. */
function workRow(work, index, currentId) {
  if (!work || work.id === undefined || work.id === null) return null;
  const id = work.id;
  const title = work.title || 'Untitled';
  const pct = workPct(work);
  const isCurrent = currentId !== null && Number(id) === Number(currentId);
  const hasProgress = pct > 0 || Boolean(work.progress);
  const kindFormat = [read.workKindLabel(work.kind), read.formatLabel(work.format)].filter(Boolean).join(' · ');
  const meta = el(
    'div',
    { class: 'read-order-meta' },
    kindFormat ? el('span', {}, kindFormat) : null,
    el('span', {}, pct > 0 ? `${formatPct(pct)} read` : 'Not started'),
    isCurrent ? el('span', { class: 'read-pill read-pill--accent' }, 'Current') : null,
  );
  const actionLabel = hasProgress ? 'Resume' : 'Read';
  const actions = el(
    'div',
    { class: 'read-order-actions' },
    el(
      'a',
      {
        class: 'btn btn--tonal',
        href: read.openRoute(id),
        'aria-label': `${actionLabel} ${title}`,
      },
      icon('book', { size: 18 }),
      el('span', {}, actionLabel),
    ),
  );
  return el(
    'li',
    { class: `read-order-item${isCurrent ? ' is-current' : ''}`, 'data-work-id': String(id) },
    el('span', { class: 'read-order-index' }, String(index + 1)),
    el(
      'div',
      { class: 'read-order-main' },
      el('a', { class: 'read-order-title', href: read.workRoute(id) }, title),
      meta,
      progressBar(pct, title),
    ),
    actions,
  );
}

function buildHero(series, works, resumeWork, ctx, onReload) {
  const title = series.title || 'Series';
  const hero = el('header', {
    class: 'hero hero-palette read-hero',
    id: 'read-series-hero',
    'aria-labelledby': 'read-series-title',
  });

  const poster = el('div', { class: 'hero-poster read-hero-poster' });
  if (typeof series.cover_url === 'string' && series.cover_url) {
    poster.append(el('img', { src: series.cover_url, alt: '', decoding: 'async' }));
  } else {
    poster.append(el('span', { class: 'read-hero-monogram', 'aria-hidden': 'true' }, monogram(title)));
  }

  const main = el('div', { class: 'hero-body read-hero-main' });
  main.append(el('p', { class: 'read-hero-eyebrow' }, 'Series'));
  main.append(el('h1', { class: 'hero-title read-hero-title', id: 'read-series-title' }, title));

  const pills = el('div', { class: 'read-badge-row' });
  if (series.year !== null && series.year !== undefined && Number.isFinite(Number(series.year))) {
    pills.append(el('span', { class: 'read-pill' }, String(series.year)));
  }
  const workCount = works.length || Number(series.work_count) || 0;
  if (workCount > 0) {
    pills.append(el('span', { class: 'read-pill' }, `${workCount} ${workCount === 1 ? 'work' : 'works'}`));
  }
  const kinds = [];
  for (const work of works) {
    const label = read.workKindLabel(work && work.kind);
    if (label && label !== 'Read' && !kinds.includes(label)) kinds.push(label);
  }
  if (kinds.length) {
    pills.append(el('span', { class: 'read-pill read-pill--accent' }, kinds.slice(0, 3).join(' · ')));
  }
  if (pills.childNodes.length) main.append(pills);

  if (series.overview) main.append(el('p', { class: 'hero-overview read-hero-overview' }, series.overview));

  const actions = el('div', { class: 'read-hero-actions' });
  const openManualIdentify = () => openIdentifyDialog({
    kind: 'read_series',
    id: series.id,
    title,
    onApplied: () => { if (typeof onReload === 'function') onReload(); },
  });
  const isAdmin = Boolean(ctx && ctx.user && ctx.user.role === 'admin');
  if (resumeWork && resumeWork.id !== undefined && resumeWork.id !== null) {
    const resumeTitle = resumeWork.title || title;
    const label = resumeWork.progress ? 'Resume' : 'Start reading';
    const split = splitLinkButton({
      id: 'read-resume',
      href: read.openRoute(resumeWork.id),
      label,
      icon: 'book',
      variant: 'filled',
      ariaLabel: `${label} ${resumeTitle}`,
      menuLabel: `Metadata actions for ${title}`,
      menuItems: [
        {
          label: 'Review / match metadata',
          icon: 'search',
          onSelect: () => {
            if (isAdmin && typeof ctx.navigate === 'function') ctx.navigate('/admin/metadata');
            else openManualIdentify();
          },
        },
        {
          label: 'Manual identify / lock…',
          icon: 'settings',
          onSelect: openManualIdentify,
        },
      ],
    });
    actions.append(
      split,
      el(
        'a',
        {
          class: 'btn btn--tonal',
          href: read.workRoute(resumeWork.id),
          'aria-label': `Details for ${resumeTitle}`,
        },
        el('span', {}, 'Details'),
      ),
    );
  } else {
    actions.append(
      button({
        label: 'Identify metadata…',
        icon: 'search',
        variant: 'tonal',
        onClick: openManualIdentify,
      }),
    );
  }
  if (actions.childNodes.length) main.append(actions);

  hero.append(poster, main);
  return hero;
}

/**
 * Mount the Read series detail view.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context (`ctx.params.id` = series id)
 */
export async function mount(root, ctx = {}) {
  const rawId = ctx.params && ctx.params.id;
  const seriesId = Number(rawId);
  const validId =
    rawId !== undefined && rawId !== null && rawId !== '' && Number.isInteger(seriesId) && seriesId > 0;

  const page = el('div', { class: 'page read-page read-series', id: 'read-series' });
  root.append(page);
  ctx.setTitle?.('Series');

  let disposed = false;
  let heroEl = null;

  function clearHero() {
    if (heroEl) {
      clearCoverPalette(heroEl);
      heroEl = null;
    }
  }

  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
      clearHero();
    });
  }

  function setBusy(busy) {
    page.setAttribute('aria-busy', busy ? 'true' : 'false');
  }

  function renderLoading() {
    clearHero();
    clearChildren(page);
    setBusy(true);
    ctx.setTitle?.('Series');
    page.append(el('h1', { class: 'page-title' }, 'Series'), renderSkeleton({ kind: 'detail' }));
  }

  function renderError(error) {
    clearHero();
    clearChildren(page);
    setBusy(false);
    ctx.setTitle?.('Series');
    page.append(
      el(
        'header',
        { class: 'page-header' },
        el('div', { class: 'page-header-main' }, el('h1', { class: 'page-title' }, 'Series')),
        el(
          'div',
          { class: 'page-actions' },
          linkButton({ href: '/read/libraries', label: 'Browse libraries', icon: 'library', variant: 'tonal' }),
        ),
      ),
      errorState({
        title: 'Could not load this series',
        message: errorDetail(error, validId),
        retry: () => {
          if (typeof ctx.rerender === 'function') ctx.rerender();
          else void load();
        },
      }),
    );
  }

  function renderDetail(data) {
    clearHero();
    clearChildren(page);
    setBusy(false);
    const series = (data && data.series) || {};
    const works = Array.isArray(data && data.works) ? data.works : [];
    const resumeWork = (data && data.resume_work) || works[0] || null;
    const title = series.title || 'Series';
    ctx.setTitle?.(title);

    const hero = buildHero(series, works, resumeWork, ctx, () => { void load(); });
    heroEl = hero;
    page.append(hero);
    if (data && data.palette) applyCoverPalette(hero, data.palette);

    if (!works.length) {
      page.append(
        emptyState({
          icon: 'book',
          title: 'No works in this series yet',
          message: 'Works appear here once they are scanned into this series.',
          actionLabel: 'Browse libraries',
          onAction: () => {
            if (typeof ctx.navigate === 'function') ctx.navigate('/read/libraries');
          },
        }),
      );
      return;
    }

    const list = el('ol', { class: 'read-order-list', id: 'read-series-works' });
    const currentId = resumeWork && resumeWork.id !== undefined && resumeWork.id !== null ? resumeWork.id : null;
    works.forEach((work, index) => {
      const row = workRow(work, index, currentId);
      if (row) list.append(row);
    });
    page.append(
      el(
        'section',
        { class: 'read-detail-section read-series-works-section', 'aria-labelledby': 'read-series-works-title' },
        el(
          'div',
          { class: 'section-header' },
          el('h2', { class: 'read-detail-section-title', id: 'read-series-works-title' }, 'Works in this series'),
          el('p', { class: 'read-order-meta muted' }, `${works.length} ${works.length === 1 ? 'work' : 'works'} in reading order`),
        ),
        list,
      ),
    );
  }

  async function load() {
    if (disposed || !validId) return;
    renderLoading();
    try {
      const data = await read.getSeries(seriesId);
      if (disposed) return;
      renderDetail(data || {});
    } catch (error) {
      if (disposed) return;
      renderError(error);
    }
  }

  if (!validId) {
    renderError(null);
    return;
  }
  await load();
}

export default { mount };
