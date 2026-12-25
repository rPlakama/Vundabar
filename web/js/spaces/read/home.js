// Vundabar Read Space — Home (`/read/home`).
// Shelves: Library tiles → `/read/library/:id`, Continue Reading (progress bar +
// Resume → `/read/open/:id`), Recently Added → `/read/work/:id`. Loading,
// empty, error + retry, silent refresh on `library:updated`, and an offline
// fallback to the last cached snapshot in the ledger.

import {
  el,
  emptyState,
  errorState,
  formatPct,
  icon,
  renderSkeleton,
  shelf,
  showSnackbar,
} from '../../core/components.js';
import { ledger } from '../../core/offline_ledger.js';
import * as read from './api_read.js';

function libraryKindLabel(kind) {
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

export async function mount(root, ctx) {
  const page = el('div', { class: 'page read-page read-home' });
  const header = el(
    'header',
    { class: 'page-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title' }, 'Read'),
      el('p', { class: 'page-subtitle' }, 'Manga, novels, books, AO3 and translations — your reading room.'),
    ),
  );
  const content = el('div', { class: 'read-home-body' });
  page.append(header, content);
  root.appendChild(page);
  ctx.setTitle('Read');

  let disposed = false;
  let loadSeq = 0;
  let refreshTimer = 0;
  const unsubscribers = [];

  function handleCardLike(work, next) {
    const previous = Boolean(work.liked);
    work.liked = Boolean(next);
    read.likeWork(work, next).catch((err) => {
      work.liked = previous;
      showSnackbar(read.errorMessage(err, 'Could not update your like.'), { variant: 'error' });
    });
  }

  function render(data, { offline = false } = {}) {
    content.setAttribute('aria-busy', 'false');
    content.textContent = '';
    const libraries = Array.isArray(data?.libraries) ? data.libraries : [];
    const continueReading = Array.isArray(data?.continue_reading) ? data.continue_reading : [];
    const recentlyAdded = Array.isArray(data?.recently_added) ? data.recently_added : [];
    const libraryShelves = Array.isArray(data?.library_shelves) ? data.library_shelves : [];

    if (offline) content.appendChild(read.offlineNote('Offline — showing the last cached Read home.'));

    const isAdmin = ctx.auth && ctx.auth.role === 'admin';

    if (!libraries.length && !continueReading.length && !recentlyAdded.length) {
      content.appendChild(
        emptyState({
          icon: 'library',
          title: 'No read libraries yet',
          message: isAdmin
            ? 'Add a Manga, Novels or Books library in the admin dashboard, then run a scan to start building your reading room.'
            : 'Ask an administrator to add a Manga, Novels or Books library for your account.',
          actionLabel: isAdmin ? 'Open Admin libraries' : undefined,
          onAction: isAdmin ? () => ctx.navigate('/admin/libraries') : undefined,
        }),
      );
      return;
    }

    if (libraries.length) {
      content.appendChild(
        shelf({
          title: 'Libraries',
          href: '/read/libraries',
          items: libraries,
          renderItem: libraryTile,
          id: 'read-home-libraries',
        }),
      );
    }

    if (continueReading.length) {
      content.appendChild(
        shelf({
          title: 'Continue Reading',
          href: '/read/history',
          items: continueReading,
          id: 'read-home-continue',
          renderItem: (work) => {
            const pct = Math.max(0, Math.min(100, Number(work.progress_pct) || 0));
            const subtitleParts = [work.author, pct > 0 ? `Resume · ${formatPct(pct)}` : 'Resume'].filter(Boolean);
            return read.workCard(work, {
              href: read.openRoute(work.id),
              badge: 'Resume',
              subtitle: subtitleParts.join(' · '),
              onFavorite: (next) => handleCardLike(work, next),
            });
          },
        }),
      );
    }

    let renderedLibraryShelf = false;
    for (const entry of libraryShelves) {
      const lib = entry?.library;
      const works = Array.isArray(entry?.works) ? entry.works : [];
      if (!lib || !works.length) continue;
      renderedLibraryShelf = true;
      content.appendChild(
        shelf({
          title: lib.name || 'Library',
          href: read.libraryRoute(lib.id),
          items: works,
          id: `read-home-lib-${lib.id}`,
          renderItem: (work) => read.workCard(work, { onFavorite: (next) => handleCardLike(work, next) }),
        }),
      );
    }

    if (!renderedLibraryShelf && recentlyAdded.length) {
      content.appendChild(
        shelf({
          title: 'Recently Added',
          href: '/read/libraries',
          items: recentlyAdded,
          id: 'read-home-recent',
          renderItem: (work) => read.workCard(work, { onFavorite: (next) => handleCardLike(work, next) }),
        }),
      );
    }

    if (libraries.length && !continueReading.length && !recentlyAdded.length) {
      content.appendChild(
        emptyState({
          icon: 'book',
          title: 'Nothing to read yet',
          message: isAdmin
            ? 'Your libraries are connected but empty. Scan them from the admin dashboard to pick up manga, novels and books.'
            : 'Your libraries are connected but empty. Ask an administrator to run a library scan.',
          actionLabel: isAdmin ? 'Open Admin libraries' : undefined,
          onAction: isAdmin ? () => ctx.navigate('/admin/libraries') : undefined,
        }),
      );
    }
  }

  function renderError(err) {
    content.setAttribute('aria-busy', 'false');
    content.textContent = '';
    content.appendChild(
      errorState({
        title: 'Could not load your reading room',
        message: read.errorMessage(err, 'The Read home is unavailable right now. Please try again.'),
        retry: () => load(),
      }),
    );
  }

  async function load({ silent = false } = {}) {
    const seq = ++loadSeq;
    if (!silent) {
      content.setAttribute('aria-busy', 'true');
      content.textContent = '';
      content.appendChild(renderSkeleton({ kind: 'shelf', count: 5 }));
      content.appendChild(renderSkeleton({ kind: 'shelf', count: 5 }));
    }
    try {
      const data = await read.getHome();
      if (disposed || seq !== loadSeq) return;
      ledger.cacheJson('home:read', data).catch(() => {});
      render(data);
    } catch (err) {
      if (disposed || seq !== loadSeq) return;
      if (read.isOffline() || read.isNetworkError(err)) {
        const cached = await ledger.getJson('home:read').catch(() => null);
        if (cached && !disposed && seq === loadSeq) {
          render(cached, { offline: true });
          return;
        }
      }
      renderError(err);
    }
  }

  function scheduleReload(delay = 500) {
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => {
      refreshTimer = 0;
      if (!disposed) load({ silent: true });
    }, delay);
  }

  try {
    const events = ctx.api || null;
    if (events && typeof events.on === 'function') {
      const offLibrary = events.on('library:updated', (payload) => {
        if (payload && payload.space && payload.space !== 'read') return;
        scheduleReload();
      });
      if (typeof offLibrary === 'function') unsubscribers.push(offLibrary);
      const offConnectivity = events.on('connectivity', (state) => {
        const value = typeof state === 'string' ? state : state && state.state;
        if (value === 'online') scheduleReload(200);
      });
      if (typeof offConnectivity === 'function') unsubscribers.push(offConnectivity);
    }
  } catch {
    /* event bus unavailable: home still loads */
  }

  await load();

  ctx.onDispose(() => {
    disposed = true;
    loadSeq += 1;
    if (refreshTimer) clearTimeout(refreshTimer);
    for (const off of unsubscribers) {
      try {
        if (typeof off === 'function') off();
      } catch {
        /* ignore */
      }
    }
    unsubscribers.length = 0;
  });
}

export default { mount };
