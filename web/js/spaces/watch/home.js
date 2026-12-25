// Vundabar Web Shell — Watch Space home (`/watch/home`) + shared Watch card helpers.
//
// Home layout: welcome header (`<h1>Watch</h1>`) followed by shelves built with
// the shell's `shelf`/`mediaCard` primitives:
//   Libraries (tiles → `/watch/library/:id`) · Continue Watching (progress +
//   Resume → `/watch/play/:id`) · Next Up · Recently Added.
// Loading uses known-structure skeletons; empty and error states are explicit
// (no libraries → "No Watch libraries yet" + admin link for admins); the view
// subscribes to `library:updated` / terminal `scan:progress` events and
// refreshes quietly (debounced), and recovers an error state when connectivity
// returns. All listeners/timers are disposed via `ctx.onDispose`.
//
// Shared exports used by the other Watch views (keep card language consistent):
//   kindLabel, libraryKindLabel, initials, episodeLabel, cardSubtitle,
//   watchCard, libraryTile, toggleFavorite, setFavoriteUi, favoriteButtonFromEvent.

import { api } from '../../core/api.js';
import {
  button,
  chip,
  clearChildren,
  el,
  emptyState,
  errorState,
  formatDuration,
  mediaCard,
  renderSkeleton,
  shelf,
  showSnackbar,
} from '../../core/components.js';
import { getHome, getLibraries, setFavorite } from './api_watch.js';

export const KIND_LABELS = { film: 'Film', episode: 'Episode', extra: 'Extra', series: 'Series' };

const LIBRARY_KIND_LABELS = {
  films: 'Films',
  series: 'Series',
  anime: 'Anime',
  manga: 'Manga',
  novels: 'Novels',
  books: 'Books',
};

export function kindLabel(kind) {
  return KIND_LABELS[String(kind || '')] || 'Title';
}

export function libraryKindLabel(kind) {
  return LIBRARY_KIND_LABELS[String(kind || '')] || 'Library';
}

/** 1–2 letter monogram used when artwork is absent (never requests missing art). */
export function initials(text) {
  const words = String(text || '')
    .replace(/[^\p{L}\p{N}\s]+/gu, ' ')
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) return '?';
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
}

function pad2(value) {
  return String(Math.max(0, Number(value) || 0)).padStart(2, '0');
}

/** `S01E02` (or `E02`) for episode cards; empty for films. */
export function episodeLabel(card) {
  if (!card) return '';
  const season = card.season_number;
  const episode = card.episode_number;
  if (season !== null && season !== undefined && episode !== null && episode !== undefined) {
    return `S${pad2(season)}E${pad2(episode)}`;
  }
  if (episode !== null && episode !== undefined) return `E${pad2(episode)}`;
  return '';
}

/** Secondary line for a media card: year·duration for films, series·SxxEyy for episodes. */
export function cardSubtitle(card) {
  if (!card) return '';
  if (card.kind === 'episode') {
    const parts = [];
    if (card.subtitle) parts.push(card.subtitle);
    const tag = episodeLabel(card);
    if (tag) parts.push(tag);
    if (!parts.length && card.year) parts.push(String(card.year));
    return parts.join(' · ');
  }
  const parts = [];
  if (card.year) parts.push(String(card.year));
  if (Number(card.duration_ms) > 0) parts.push(formatDuration(card.duration_ms));
  return parts.join(' · ');
}

/**
 * Build the standard Watch media card (poster/monogram fallback, progress bar,
 * kind badge, favorite toggle). `href` defaults to the item detail route.
 */
export function watchCard(card, { href, badge, favorite, onFavorite, progressPct, subtitle, title } = {}) {
  const displayTitle = title || card.title || 'Untitled';
  const pct = progressPct !== undefined ? Number(progressPct) || 0 : Number(card.progress_pct) || 0;
  const watched = (card.progress && card.progress.watched) || pct >= 100;
  return mediaCard({
    href: href || `/watch/item/${card.id}`,
    title: displayTitle,
    subtitle: subtitle !== undefined ? subtitle : cardSubtitle(card),
    posterUrl: card.poster_url || null,
    paletteSeed: card.palette_seed,
    progressPct: pct,
    badge: badge !== undefined ? badge : watched ? 'Watched' : kindLabel(card.kind),
    favorite: favorite !== undefined ? !!favorite : !!card.favorite,
    onFavorite: typeof onFavorite === 'function' ? onFavorite : undefined,
    kind: 'watch',
    fallbackLabel: initials(displayTitle),
  });
}

/** Library tile linking to `/watch/library/:id` (monogram/cover + kind + count). */
export function libraryTile(lib) {
  const count = Number(lib && lib.entry_count);
  const hasCount = Number.isFinite(count) && count >= 0;
  const meta = [libraryKindLabel(lib && lib.kind), hasCount ? `${count} ${count === 1 ? 'title' : 'titles'}` : '']
    .filter(Boolean)
    .join(' · ');
  const media = el('span', { class: 'watch-library-tile-media', 'aria-hidden': 'true' });
  if (lib && lib.cover_url) {
    media.append(
      el('img', {
        class: 'watch-library-tile-img',
        src: lib.cover_url,
        alt: '',
        loading: 'lazy',
        decoding: 'async',
      }),
    );
  } else {
    media.append(el('span', { class: 'watch-library-tile-monogram' }, initials(lib && lib.name)));
  }
  return el(
    'a',
    { class: 'watch-library-tile', href: `/watch/library/${lib.id}`, 'data-library-id': String(lib.id) },
    media,
    el(
      'span',
      { class: 'watch-library-tile-body' },
      el('span', { class: 'watch-library-tile-name' }, (lib && lib.name) || 'Library'),
      el('span', { class: 'watch-library-tile-meta' }, meta || 'Watch library'),
    ),
  );
}

// --- Favorite toggle helper (optimistic, reverts + snackbar on failure) -----

export function favoriteButtonFromEvent(event) {
  if (!event) return null;
  let node = null;
  if (typeof event.closest === 'function') node = event;
  else node = event.currentTarget || event.target || null;
  if (node && typeof node.closest === 'function') return node.closest('.media-card-favorite');
  return null;
}

/** Reflect favorite state on a `.media-card-favorite` button (icon + aria). */
export function setFavoriteUi(button, favorite) {
  if (!button || typeof button.setAttribute !== 'function') return;
  const on = !!favorite;
  button.setAttribute('aria-pressed', on ? 'true' : 'false');
  button.setAttribute('aria-label', on ? 'Remove from favorites' : 'Add to favorites');
  button.setAttribute('title', on ? 'Remove from favorites' : 'Add to favorites');
  const use = typeof button.querySelector === 'function' ? button.querySelector('use') : null;
  if (use) use.setAttribute('href', on ? '#icon-heart-filled' : '#icon-heart');
}

/**
 * Toggle an item favorite optimistically. `mediaCard` invokes `onFavorite(next,
 * event)` after it has already flipped its own heart; `next` is the desired
 * state and `event` locates the `.media-card-favorite` button for rollback.
 * Calls with only `(card)` fall back to flipping `card.favorite`. Failures
 * revert both the data and the button and show an error snackbar.
 */
export async function toggleFavorite(card, next, event) {
  if (!card || card.id === undefined || card.id === null) return;
  const desired = typeof next === 'boolean' ? next : !card.favorite;
  const button = favoriteButtonFromEvent(event);
  card.favorite = desired;
  setFavoriteUi(button, desired);
  try {
    await setFavorite(card.id, desired);
  } catch {
    card.favorite = !desired;
    setFavoriteUi(button, !desired);
    showSnackbar('Could not update favorite. Please try again.', { variant: 'error' });
  }
}

// --- Shared library helpers (filters, series cards, index view) ---------------

export const FILTER_GROUPS = [
  { key: 'genre', label: 'Genres', facet: 'genres' },
  { key: 'year', label: 'Years', facet: 'years' },
  { key: 'studio', label: 'Studios', facet: 'studios' },
  { key: 'person', label: 'People', facet: 'people' },
  { key: 'tag', label: 'Tags', facet: 'tags' },
];

export const EMPTY_FILTERS = { genre: '', year: '', studio: '', person: '', tag: '' };

export function isAdminContext(ctx) {
  const auth = (ctx && ctx.auth) || (typeof api.getAuthState === 'function' ? api.getAuthState() : null);
  return !!(auth && auth.role === 'admin');
}

export function openAdminLibraries(ctx) {
  if (ctx && typeof ctx.navigate === 'function') ctx.navigate('/admin/libraries');
  else window.location.assign('/admin/libraries');
}

export function libraryErrorMessage(error) {
  const status = Number(error && error.status) || 0;
  if (status === 404) return 'This library does not exist or may have been removed.';
  if (status === 403) return 'Your account does not have access to this library.';
  if (status === 401) return 'Your session expired. Sign in again to continue.';
  let offline = false;
  try {
    offline = typeof api.getConnectionState === 'function' && api.getConnectionState() === 'offline';
  } catch {
    offline = false;
  }
  if (offline) return "You're offline — reconnect to load this library.";
  return 'We could not load this library. Check your connection and try again.';
}

/** Active `{key, label, value}` filter entries in canonical group order. */
export function activeFilterEntries(filters) {
  const source = filters || {};
  return FILTER_GROUPS.filter((group) => {
    const value = source[group.key];
    return value !== '' && value !== null && value !== undefined;
  }).map((group) => ({ key: group.key, label: group.label, value: source[group.key] }));
}

/**
 * Build the `#watch-filters` region: active-filter chips (+ Clear filters),
 * then facet chip groups (genres+years compactly on Items/Unwatched; all
 * groups on the Genres & Filters tab). Pure builder — callbacks own state:
 *   onToggle(key, value, selected), onClear(), onRemove(key), onRetryFacets().
 */
export function buildFiltersBar({
  filters = EMPTY_FILTERS,
  facets = null,
  facetsFailed = false,
  full = false,
  onToggle,
  onClear,
  onRemove,
  onRetryFacets,
} = {}) {
  const wrap = el('div', { class: 'watch-filters', id: 'watch-filters', role: 'group', 'aria-label': 'Filter titles' });
  const actives = activeFilterEntries(filters);
  if (actives.length) {
    const bar = el('div', { class: 'watch-active-filters', id: 'watch-active-filters', role: 'group', 'aria-label': 'Active filters' });
    for (const active of actives) {
      bar.append(
        chip({
          label: `${active.label.replace(/s$/, '')}: ${String(active.value)}`,
          selected: true,
          removable: true,
          onRemove: () => {
            if (typeof onRemove === 'function') onRemove(active.key);
          },
        }),
      );
    }
    bar.append(
      button({
        id: 'watch-clear-filters',
        label: 'Clear filters',
        variant: 'text',
        icon: 'close',
        onClick: () => {
          if (typeof onClear === 'function') onClear();
        },
      }),
    );
    wrap.append(bar);
  }
  if (facets) {
    let rendered = 0;
    for (const group of FILTER_GROUPS) {
      const values = Array.isArray(facets[group.facet]) ? facets[group.facet] : [];
      if (!values.length) continue;
      if (!full && group.key !== 'genre' && group.key !== 'year') continue;
      const shown = full ? values : values.slice(0, 10);
      wrap.append(
        el(
          'div',
          { class: 'watch-filter-group', role: 'group', 'aria-label': `Filter by ${group.label.toLowerCase()}` },
          el('span', { class: 'watch-filter-label' }, group.label),
          el(
            'div',
            { class: 'chip-row watch-filter-chips' },
            ...shown.map((value) => {
              const current = filters[group.key];
              const selected = current !== '' && current !== null && current !== undefined && String(current) === String(value);
              const node = chip({
                label: String(value),
                selected,
                onClick: () => {
                  if (typeof onToggle === 'function') onToggle(group.key, value, selected);
                },
              });
              try {
                node.dataset.filterKey = group.key;
                node.dataset.filterValue = String(value);
              } catch {
                /* ignore */
              }
              return node;
            }),
          ),
        ),
      );
      rendered += 1;
      if (!full) break;
    }
    if (!full && !rendered) wrap.append(el('p', { class: 'watch-filter-hint muted' }, 'No facets available for this library.'));
  } else if (facetsFailed) {
    wrap.append(
      el(
        'div',
        { class: 'watch-filter-hint' },
        el('span', { class: 'muted' }, 'Filters are unavailable right now.'),
        button({
          id: 'watch-retry-facets',
          label: 'Retry filters',
          variant: 'text',
          icon: 'refresh',
          onClick: () => {
            if (typeof onRetryFacets === 'function') onRetryFacets();
          },
        }),
      ),
    );
  } else {
    wrap.append(el('p', { class: 'watch-filter-hint muted' }, 'Loading filters…'));
  }
  return wrap;
}

/** Series card linking to `/watch/series/:id` (poster/monogram, season/episode counts). */
export function seriesCard(series) {
  const media = el('span', { class: 'watch-series-card-poster', 'aria-hidden': 'true' });
  if (series.posterUrl) {
    media.append(el('img', { class: 'watch-series-card-img', src: series.posterUrl, alt: '', loading: 'lazy', decoding: 'async' }));
  } else {
    media.append(el('span', { class: 'watch-series-card-monogram' }, initials(series.title)));
  }
  const seasons = Number(series.seasons) || 0;
  const episodes = Number(series.episodes) || 0;
  const meta = [`${seasons} ${seasons === 1 ? 'season' : 'seasons'}`, `${episodes} ${episodes === 1 ? 'episode' : 'episodes'}`].join(' · ');
  return el(
    'a',
    { class: 'watch-series-card', href: `/watch/series/${series.id}`, 'data-series-id': String(series.id) },
    media,
    el(
      'span',
      { class: 'watch-series-card-body' },
      el('span', { class: 'watch-series-card-title' }, series.title || 'Series'),
      el('span', { class: 'watch-series-card-meta' }, meta),
    ),
  );
}

/**
 * Fold episode item cards into the per-series aggregation map used by the
 * library "Series" tab (items carry `series_id`, `subtitle` = series title,
 * `season_number`/`episode_number`, and the series/item poster URL).
 */
export function mergeSeriesCards(map, cards) {
  for (const card of Array.isArray(cards) ? cards : []) {
    if (!card || card.kind === 'film' || card.kind === 'extra') continue;
    if (card.series_id === null || card.series_id === undefined) continue;
    const id = Number(card.series_id);
    if (!Number.isFinite(id)) continue;
    let entry = map.get(id);
    if (!entry) {
      entry = {
        id,
        title: card.subtitle || 'Series',
        year: card.year || null,
        posterUrl: card.poster_url || null,
        paletteSeed: card.palette_seed !== undefined ? card.palette_seed : null,
        seasons: new Set(),
        episodes: 0,
      };
      map.set(id, entry);
    }
    entry.episodes += 1;
    if (card.season_number !== null && card.season_number !== undefined) entry.seasons.add(Number(card.season_number));
    if (!entry.posterUrl && card.poster_url) entry.posterUrl = card.poster_url;
    if ((!entry.title || entry.title === 'Series') && card.subtitle) entry.title = card.subtitle;
  }
  return map;
}

/** Convert the series aggregation map into renderable summaries. */
export function seriesSummaries(map) {
  return [...map.values()].map((entry) => ({
    id: entry.id,
    title: entry.title,
    year: entry.year,
    posterUrl: entry.posterUrl,
    paletteSeed: entry.paletteSeed,
    seasons: entry.seasons.size,
    episodes: entry.episodes,
  }));
}

/**
 * Mount the Watch libraries index (`/watch/libraries`; re-exported as
 * `library.js::mountIndex` by the route table).
 */
export async function mountLibrariesIndex(root, ctx = {}) {
  ctx.setTitle?.('Libraries');
  const isAdmin = isAdminContext(ctx);
  const content = el('div', { class: 'watch-libraries-content', id: 'watch-libraries-content', 'aria-busy': 'true' });
  const page = el(
    'div',
    { class: 'page watch-libraries-page', id: 'watch-libraries' },
    el(
      'header',
      { class: 'page-header' },
      el(
        'div',
        { class: 'page-header-main' },
        el('h1', { class: 'page-title' }, 'Libraries'),
        el('p', { class: 'page-subtitle' }, 'Every Watch library you can access — films, series and anime.'),
      ),
    ),
    content,
  );
  root.append(page);

  let disposed = false;
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
    });
  }

  async function load() {
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton({ kind: 'grid', count: 6 }));
    try {
      const homeData = await getHome().catch(async () => ({ libraries: await getLibraries(), library_shelves: [] }));
      if (disposed) return;
      const libraryShelves = Array.isArray(homeData?.library_shelves) ? homeData.library_shelves : [];
      const libraries = libraryShelves.length
        ? libraryShelves.map((entry) => entry.library).filter(Boolean)
        : (Array.isArray(homeData?.libraries) ? homeData.libraries : []);
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      if (!libraries.length) {
        const options = {
          icon: 'library',
          title: 'No Watch libraries yet',
          message: isAdmin
            ? 'Add a Watch library (Films, Series or Anime) under Admin → Libraries, then scan it to discover titles.'
            : 'Ask an administrator to add a Watch library and grant you access; it will appear here.',
        };
        if (isAdmin) {
          options.actionLabel = 'Open Admin libraries';
          options.onAction = () => openAdminLibraries(ctx);
        }
        content.append(emptyState(options));
        return;
      }
      const shelves = (libraryShelves.length
        ? libraryShelves
        : libraries.map((library) => ({ library, items: [] }))
      ).map(({ library, items }) => {
        const list = Array.isArray(items) ? items : [];
        return shelf({
          id: `watch-library-shelf-${library.id}`,
          title: library.name || 'Library',
          href: `/watch/library/${library.id}`,
          items: list,
          renderItem: (card) => watchCard(card, { onFavorite: (next, event) => toggleFavorite(card, next, event) }),
          emptyState: el(
            'p',
            { class: 'read-subtle' },
            'No titles in this library yet. ',
            el('a', { href: `/watch/library/${library.id}` }, 'Open library'),
          ),
        });
      });
      content.append(el('div', { class: 'watch-home-shelves', id: 'watch-library-shelves' }, ...shelves));
    } catch (error) {
      if (disposed) return;
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      content.append(
        errorState({
          title: 'Could not load libraries',
          message: libraryErrorMessage(error),
          retry: () => {
            void load();
          },
        }),
      );
    }
  }

  await load();
}

// --- Home view ----------------------------------------------------------------

function homeHeader() {
  return el(
    'header',
    { class: 'page-header watch-home-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title' }, 'Watch'),
      el('p', { class: 'page-subtitle' }, 'Films, series and anime from your libraries.'),
    ),
  );
}

function noLibrariesState(isAdmin, ctx) {
  const options = {
    icon: 'watch',
    title: 'No Watch libraries yet',
    message: isAdmin
      ? 'Add a Watch library (Films, Series or Anime) under Admin → Libraries, then scan it to discover titles.'
      : 'Ask an administrator to add a Watch library and grant you access; your films and series will appear here.',
  };
  if (isAdmin) {
    options.actionLabel = 'Open Admin libraries';
    options.onAction = () => openAdminLibraries(ctx);
  }
  return emptyState(options);
}

function emptyHomeState(isAdmin, libraries, ctx) {
  if (!libraries.length) return noLibrariesState(isAdmin, ctx);
  const options = {
    icon: 'watch',
    title: 'Nothing to watch yet',
    message: 'Your Watch libraries are connected but empty. Scan them from Admin to discover films and series.',
  };
  if (isAdmin) {
    options.actionLabel = 'Open Admin libraries';
    options.onAction = () => openAdminLibraries(ctx);
  }
  return emptyState(options);
}

function friendlyError(error) {
  let offline = false;
  try {
    offline = typeof api.getConnectionState === 'function' && api.getConnectionState() === 'offline';
  } catch {
    offline = false;
  }
  if (offline) return "You're offline — reconnect to load your Watch shelves.";
  if (error && error.status === 403) return 'Your account does not have access to any Watch libraries yet.';
  return 'We could not load your Watch shelves. Check your connection and try again.';
}

/**
 * Mount the Watch home view.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context
 */
export async function mount(root, ctx = {}) {
  ctx.setTitle?.('Watch');
  const isAdmin = isAdminContext(ctx);
  const page = el('div', { class: 'page watch-home', id: 'watch-home' }, homeHeader());
  const content = el('div', { class: 'watch-home-content', id: 'watch-home-content', 'aria-busy': 'true' });
  page.append(content);
  root.append(page);

  let disposed = false;
  let failed = false;
  let refreshTimer = 0;
  let loadSeq = 0;

  function cleanup() {
    if (disposed) return;
    disposed = true;
    clearTimeout(refreshTimer);
    refreshTimer = 0;
    for (const unsubscribe of unsubscribers) {
      try {
        unsubscribe();
      } catch {
        /* ignore */
      }
    }
    unsubscribers.length = 0;
  }
  const unsubscribers = [];
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  function showSkeleton() {
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton({ kind: 'shelf', count: 3 }), renderSkeleton({ kind: 'grid', count: 6 }));
  }

  function renderError(error) {
    failed = true;
    clearChildren(content);
    content.setAttribute('aria-busy', 'false');
    content.append(
      errorState({
        title: 'Could not load Watch home',
        message: friendlyError(error),
        retry: () => {
          void loadHome();
        },
      }),
    );
  }

  function renderHome(data) {
    failed = false;
    clearChildren(content);
    content.setAttribute('aria-busy', 'false');
    const libraries = Array.isArray(data && data.libraries) ? data.libraries : [];
    const continueWatching = Array.isArray(data && data.continue_watching) ? data.continue_watching : [];
    const nextUp = Array.isArray(data && data.next_up) ? data.next_up : [];
    const recentlyAdded = Array.isArray(data && data.recently_added) ? data.recently_added : [];
    const libraryShelves = Array.isArray(data && data.library_shelves) ? data.library_shelves : [];
    const shelves = [];

    if (libraries.length) {
      shelves.push(
        shelf({
          id: 'watch-shelf-libraries',
          title: 'Libraries',
          href: '/watch/libraries',
          items: libraries,
          renderItem: (lib) => libraryTile(lib),
        }),
      );
    }
    if (continueWatching.length) {
      shelves.push(
        shelf({
          id: 'watch-shelf-continue',
          title: 'Continue Watching',
          href: '/watch/history',
          items: continueWatching,
          renderItem: (card) =>
            watchCard(card, {
              href: `/watch/play/${card.id}`,
              badge: 'Resume',
              subtitle: cardSubtitle(card),
              onFavorite: (next, event) => toggleFavorite(card, next, event),
            }),
        }),
      );
    }
    if (nextUp.length) {
      shelves.push(
        shelf({
          id: 'watch-shelf-next-up',
          title: 'Next Up',
          items: nextUp,
          renderItem: (card) =>
            watchCard(card, {
              badge: card.kind === 'film' ? 'Up next' : 'Next episode',
              onFavorite: (next, event) => toggleFavorite(card, next, event),
            }),
        }),
      );
    }
    let renderedLibraryShelf = false;
    for (const entry of libraryShelves) {
      const lib = entry && entry.library;
      const items = Array.isArray(entry && entry.items) ? entry.items : [];
      if (!lib || !items.length) continue;
      renderedLibraryShelf = true;
      shelves.push(
        shelf({
          id: `watch-shelf-lib-${lib.id}`,
          title: lib.name || 'Library',
          href: `/watch/library/${lib.id}`,
          items,
          renderItem: (card) => watchCard(card, { onFavorite: (next, event) => toggleFavorite(card, next, event) }),
        }),
      );
    }
    if (!renderedLibraryShelf && recentlyAdded.length) {
      shelves.push(
        shelf({
          id: 'watch-shelf-recent',
          title: 'Recently Added',
          items: recentlyAdded,
          renderItem: (card) => watchCard(card, { onFavorite: (next, event) => toggleFavorite(card, next, event) }),
        }),
      );
    }

    if (!shelves.length) {
      content.append(emptyHomeState(isAdmin, libraries, ctx));
      return;
    }
    content.append(el('div', { class: 'watch-home-shelves' }, ...shelves));
    if (!libraries.length) content.append(noLibrariesState(isAdmin, ctx));
  }

  async function loadHome() {
    const seq = ++loadSeq;
    showSkeleton();
    try {
      const data = await getHome();
      if (disposed || seq !== loadSeq) return;
      renderHome(data || {});
    } catch (error) {
      if (disposed || seq !== loadSeq) return;
      renderError(error);
    }
  }

  async function refreshQuietly() {
    try {
      const data = await getHome();
      if (disposed) return;
      renderHome(data || {});
    } catch {
      /* keep the current shelves on a failed background refresh */
    }
  }

  function scheduleRefresh() {
    if (disposed) return;
    clearTimeout(refreshTimer);
    refreshTimer = window.setTimeout(() => {
      refreshTimer = 0;
      void refreshQuietly();
    }, 900);
  }

  // Live refresh: library metadata changed or a scan reached a terminal phase.
  unsubscribers.push(
    api.on('library:updated', () => {
      scheduleRefresh();
    }),
  );
  unsubscribers.push(
    api.on('scan:progress', (progress) => {
      const phase = progress && progress.phase;
      if (
        progress &&
        (progress.done === true || phase === 'completed' || phase === 'failed' || phase === 'cancelled')
      ) {
        scheduleRefresh();
      }
    }),
  );
  // Silent recovery: when connectivity returns after an offline error, reload.
  unsubscribers.push(
    api.on('connectivity', (state) => {
      if (state === 'online' && failed) void loadHome();
    }),
  );

  await loadHome();
}

export default { mount };
