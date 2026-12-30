// Vundabar Read Space — library grid/toolbar builders + libraries index.
// Kept separate from `library.js` (state + data loading) for modularity.
// Exports the `mountIndex` view for `/read/libraries` plus pure element
// builders for the tag chip row, Tags & Filters panel and series aggregation
// grid used by `/read/library/:id`.

import {
  el,
  button,
  emptyState,
  errorState,
  formatPct,
  icon,
  mediaCard,
  renderSkeleton,
  shelf,
  showSnackbar,
} from '../../core/components.js';
import { isAdminAuth } from '../../core/api.js';
import * as read from './api_read.js';

export const SORT_OPTIONS = [
  { value: 'title:asc', label: 'Title A–Z' },
  { value: 'title:desc', label: 'Title Z–A' },
  { value: 'added:desc', label: 'Recently added' },
  { value: 'year:desc', label: 'Year (newest)' },
  { value: 'progress:desc', label: 'Progress' },
];
export const SORT_FIELDS = ['title', 'added', 'year', 'progress'];

export function libraryKindLabel(kind) {
  switch (String(kind || '').toLowerCase()) {
    case 'manga':
      return 'Manga';
    case 'novels':
      return 'Novels';
    case 'books':
      return 'Books';
    default:
      return 'Read';
  }
}

export function parseTagList(raw) {
  return String(raw || '')
    .split(',')
    .map((part) => part.trim().replace(/^[@!]/, ''))
    .filter(Boolean);
}

export function normalizeSort(rawSort, rawOrder) {
  const sort = SORT_FIELDS.includes(String(rawSort || '').toLowerCase()) ? String(rawSort).toLowerCase() : 'title';
  const order = ['asc', 'desc'].includes(String(rawOrder || '').toLowerCase())
    ? String(rawOrder).toLowerCase()
    : sort === 'title'
      ? 'asc'
      : 'desc';
  return { sort, order };
}

export function sortLabel(sort, order) {
  const key = `${sort}:${order}`;
  const found = SORT_OPTIONS.find((option) => option.value === key);
  if (found) return found.label;
  return order === 'desc' ? 'Newest first' : 'Title A–Z';
}

function libraryTile(library) {
  const count = typeof library.entry_count === 'number' ? library.entry_count : null;
  const meta = [libraryKindLabel(library.kind), count !== null ? `${count} ${count === 1 ? 'work' : 'works'}` : null]
    .filter(Boolean)
    .join(' · ');
  return el(
    'a',
    { class: 'read-library-tile', href: read.libraryRoute(library.id) },
    el(
      'span',
      { class: 'read-library-tile-art', 'aria-hidden': 'true' },
      library.cover_url
        ? el('img', { src: library.cover_url, alt: '', loading: 'lazy', decoding: 'async' })
        : icon(library.kind === 'manga' ? 'book' : 'menu-book', { size: 30 }),
    ),
    el(
      'span',
      { class: 'read-library-tile-body' },
      el('span', { class: 'read-library-tile-name' }, library.name || 'Library'),
      el('span', { class: 'read-library-tile-meta' }, meta || 'Read library'),
    ),
  );
}

/* ------------------------------------------------------------------ */
/* Index: /read/libraries                                              */
/* ------------------------------------------------------------------ */
export async function mountIndex(root, ctx) {
  const page = el('div', { class: 'page read-page read-libraries' });
  const header = el(
    'header',
    { class: 'page-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title' }, 'Libraries'),
      el('p', { class: 'page-subtitle' }, 'Every Manga, Novels and Books library shared with your account.'),
    ),
  );
  const tabsHost = read.readExtendedTabs({ active: 'local', navigate: (to) => ctx.navigate(to) });
  const content = el('div', { class: 'read-library-results' });
  page.append(header, tabsHost, content);
  root.appendChild(page);
  ctx.setTitle('Libraries');

  let disposed = false;
  let seq = 0;

  function handleCardLike(work, next) {
    const previous = Boolean(work.liked);
    work.liked = Boolean(next);
    return read.likeWork(work, next).then(
      () => true,
      (err) => {
        work.liked = previous;
        showSnackbar(read.errorMessage(err, 'Could not update your like.'), { variant: 'error' });
        return false;
      },
    );
  }

  async function load() {
    const token = ++seq;
    content.setAttribute('aria-busy', 'true');
    content.textContent = '';
    content.appendChild(renderSkeleton({ kind: 'shelf', count: 2 }));
    try {
      const homeData = await read.getHome().catch(async () => ({ libraries: await read.getLibraries(), library_shelves: [] }));
      if (disposed || token !== seq) return;
      content.setAttribute('aria-busy', 'false');
      content.textContent = '';
      const libraryShelves = Array.isArray(homeData?.library_shelves) ? homeData.library_shelves : [];
      const list = libraryShelves.length
        ? libraryShelves.map((entry) => entry.library).filter(Boolean)
        : (Array.isArray(homeData?.libraries) ? homeData.libraries : []);
      if (!list.length) {
        const isAdmin = isAdminAuth(ctx);
        content.appendChild(
          emptyState({
            icon: 'library',
            title: 'No read libraries yet',
            message: isAdmin
              ? 'Add a Manga, Novels or Books library in the admin dashboard, then run a scan.'
              : 'Ask an administrator to add a Read library for your account.',
            actionLabel: isAdmin ? 'Open Admin libraries' : undefined,
            onAction: isAdmin ? () => ctx.navigate('/admin/libraries') : undefined,
          }),
        );
        return;
      }
      const rows = (libraryShelves.length ? libraryShelves : list.map((library) => ({ library, works: [] }))).map(
        ({ library, works }) => {
          const items = Array.isArray(works) ? works : [];
          return shelf({
            id: `read-library-shelf-${library.id}`,
            title: library.name || 'Library',
            href: read.libraryRoute(library.id),
            items,
            renderItem: (work) => read.workCard(work, { onFavorite: (next) => handleCardLike(work, next) }),
            emptyState: el(
              'p',
              { class: 'read-subtle' },
              'No works in this library yet. ',
              el('a', { href: read.libraryRoute(library.id) }, 'Open library'),
            ),
          });
        },
      );
      content.appendChild(el('div', { class: 'read-home-body', id: 'read-library-shelves' }, ...rows));
    } catch (err) {
      if (disposed || token !== seq) return;
      content.setAttribute('aria-busy', 'false');
      content.textContent = '';
      content.appendChild(
        errorState({
          title: 'Could not load Read libraries',
          message: read.errorMessage(err, 'The libraries are unavailable right now. Please try again.'),
          retry: () => load(),
        }),
      );
    }
  }

  await load();
  ctx.onDispose(() => {
    disposed = true;
    seq += 1;
  });
}

/* ------------------------------------------------------------------ */
/* Filter builders                                                     */
/* ------------------------------------------------------------------ */
function hasTag(tags, name) {
  const lower = String(name || '').toLowerCase();
  return [...tags].some((item) => String(item).toLowerCase() === lower);
}

/** Toolbar tag chips: click cycles none → include (@tag) → exclude (!tag) → none. */
export function buildTagChips({ tags = [], includeTags = new Set(), excludeTags = new Set(), onToggle, limit = 18 }) {
  const nodes = [];
  for (const tag of tags.slice(0, limit)) {
    const included = hasTag(includeTags, tag);
    const excluded = hasTag(excludeTags, tag);
    const state = included ? 'include' : excluded ? 'exclude' : 'none';
    const label = included ? `@${tag}` : excluded ? `!${tag}` : tag;
    nodes.push(
      el(
        'button',
        {
          type: 'button',
          class: 'read-tag-chip',
          dataset: { state, tag },
          'aria-pressed': included ? 'true' : 'false',
          'aria-label': included ? `Included tag ${tag}` : excluded ? `Excluded tag ${tag}` : `Tag ${tag}`,
          onClick: () => onToggle(tag, 'cycle'),
        },
        label,
      ),
    );
  }
  return nodes;
}

/**
 * Tags & Filters panel: separate Include tags and Exclude tags rows, active
 * filter summary + clear action, and author/year overview.
 */
export function buildFiltersPanel({
  tags = [],
  authors = [],
  years = [],
  includeTags = new Set(),
  excludeTags = new Set(),
  activeText = '',
  onToggle,
  onClear,
} = {}) {
  const panel = el('div', { class: 'read-facet-panel' });
  if (activeText) {
    panel.appendChild(
      el(
        'div',
        { class: 'read-active-filters' },
        el('span', { class: 'read-active-filters-text' }, `Filtering: ${activeText}`),
        button({ label: 'Clear filters', icon: 'close', variant: 'text', id: 'read-library-filters-clear', onClick: () => onClear() }),
      ),
    );
  }
  panel.appendChild(
    el(
      'p',
      { class: 'read-facet-hint' },
      'Click a tag to include it (@tag); click again to exclude it (!tag); click a third time to clear it. The toolbar chips cycle the same way.',
    ),
  );
  if (!tags.length) {
    panel.appendChild(
      el(
        'div',
        { class: 'read-facet-group' },
        el('h2', { class: 'read-facet-title' }, 'Tags'),
        el('p', { class: 'read-facet-hint' }, 'No tags were found in this library yet. Scan the library or add tags to its works.'),
      ),
    );
    return panel;
  }
  const includeRow = el('div', { class: 'read-chip-row', id: 'read-filter-include-tags' });
  const excludeRow = el('div', { class: 'read-chip-row', id: 'read-filter-exclude-tags' });
  for (const tag of tags) {
    const included = hasTag(includeTags, tag);
    const excluded = hasTag(excludeTags, tag);
    includeRow.appendChild(
      el(
        'button',
        {
          type: 'button',
          class: 'read-tag-chip',
          dataset: { state: included ? 'include' : 'none', tag },
          'aria-pressed': included ? 'true' : 'false',
          'aria-label': included ? `Remove included tag ${tag}` : `Include tag ${tag}`,
          onClick: () => onToggle(tag, 'include'),
        },
        included ? `@${tag}` : tag,
      ),
    );
    excludeRow.appendChild(
      el(
        'button',
        {
          type: 'button',
          class: 'read-tag-chip',
          dataset: { state: excluded ? 'exclude' : 'none', tag },
          'aria-pressed': excluded ? 'true' : 'false',
          'aria-label': excluded ? `Remove excluded tag ${tag}` : `Exclude tag ${tag}`,
          onClick: () => onToggle(tag, 'exclude'),
        },
        `!${tag}`,
      ),
    );
  }
  panel.appendChild(
    el(
      'section',
      { class: 'read-facet-group' },
      el('h2', { class: 'read-facet-title' }, 'Include tags'),
      el('p', { class: 'read-facet-hint' }, 'Only show works tagged with every selected tag.'),
      includeRow,
    ),
  );
  panel.appendChild(
    el(
      'section',
      { class: 'read-facet-group' },
      el('h2', { class: 'read-facet-title' }, 'Exclude tags'),
      el('p', { class: 'read-facet-hint' }, 'Hide works that carry any selected tag.'),
      excludeRow,
    ),
  );
  if (authors.length) {
    panel.appendChild(
      el(
        'section',
        { class: 'read-facet-group' },
        el('h2', { class: 'read-facet-title' }, 'Authors'),
        el('p', { class: 'read-facet-hint' }, authors.slice(0, 24).join(' · ')),
      ),
    );
  }
  if (years.length) {
    panel.appendChild(
      el(
        'section',
        { class: 'read-facet-group' },
        el('h2', { class: 'read-facet-title' }, 'Years'),
        el('p', { class: 'read-facet-hint' }, years.slice(0, 24).join(' · ')),
      ),
    );
  }
  return panel;
}

/** Series tab: poster grid with series metadata cover or first-volume fallback. */
export function buildSeriesGrid(groups = [], { onBrowseWorks } = {}) {
  if (!groups.length) {
    return emptyState({
      icon: 'book',
      title: 'No series in this library yet',
      message: 'Works that belong to a series appear here together. Standalone works are under the Works tab.',
      actionLabel: 'Browse works',
      onAction: typeof onBrowseWorks === 'function' ? onBrowseWorks : undefined,
    });
  }
  const gridEl = el('div', { class: 'read-grid read-series-poster-grid' });
  for (const group of groups) {
    const count =
      typeof group.work_count === 'number'
        ? group.work_count
        : Array.isArray(group.works)
          ? group.works.length
          : 0;
    const avg =
      typeof group.progress_pct === 'number'
        ? Math.round(group.progress_pct)
        : count && Array.isArray(group.works)
          ? Math.round(group.works.reduce((sum, work) => sum + (Number(work.progress_pct) || 0), 0) / count)
          : 0;
    const fallbackCover = Array.isArray(group.works)
      ? group.works.find((work) => work && work.cover_url)?.cover_url || null
      : null;
    const coverUrl = group.cover_url || fallbackCover;
    const countLabel = `${count} ${count === 1 ? 'work' : 'works'}`;
    const subtitle = [countLabel, group.year ? String(group.year) : null, avg > 0 ? `${formatPct(avg)} read` : null]
      .filter(Boolean)
      .join(' · ');
    gridEl.appendChild(
      mediaCard({
        href: read.seriesRoute(group.id),
        title: group.title || 'Series',
        subtitle,
        posterUrl: coverUrl,
        paletteSeed: group.palette_seed ?? null,
        progressPct: avg,
        badge: count > 0 ? `${count} ${count === 1 ? 'vol' : 'vols'}` : undefined,
        kind: 'read',
      }),
    );
  }
  return gridEl;
}

/** Downloaded filter: cards for offline-saved runs, linking straight to the reader. */
export function buildDownloadedGrid(metas = []) {
  const list = Array.isArray(metas) ? metas : [];
  if (!list.length) return null;
  const gridEl = el('div', { class: 'read-grid' });
  for (const meta of list) {
    const id = meta.workId ?? meta.work_id ?? meta.id;
    if (id === undefined || id === null) continue;
    const card = read.workCard(
      {
        id,
        title: meta.title || 'Untitled',
        author: meta.author || '',
        format: meta.format || '',
        kind: meta.kind || 'manga',
        cover_url: meta.cover_url || null,
        palette_seed: meta.palette_seed ?? null,
        liked: false,
      },
      {
        downloaded: true,
        subtitle: [meta.author, 'Available offline'].filter(Boolean).join(' · '),
      },
    );
    gridEl.appendChild(card);
  }
  return gridEl.childElementCount ? gridEl : null;
}

export default { mountIndex, buildTagChips, buildFiltersPanel, buildSeriesGrid, buildDownloadedGrid };
