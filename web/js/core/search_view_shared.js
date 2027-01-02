// Vundabar — shared helpers for global, Watch, and Read search views.
// Centralizes URL sync, error messaging, hit routing/badges, and abortable
// debounced request lifecycle.

import { errorMessage } from './api.js';

/** Keep the browser address bar aligned with the current search query without remounting. */
export function syncSearchUrl(nextUrl, { mirrorGlobalInput = false, query = '' } = {}) {
  try {
    const current = `${window.location.pathname}${window.location.search}`;
    if (current !== nextUrl) {
      window.history.replaceState(window.history.state, '', nextUrl);
    }
  } catch {
    /* history unavailable */
  }
  if (mirrorGlobalInput) {
    try {
      const globalInput = document.getElementById('global-search-input');
      if (globalInput && globalInput.value !== query) globalInput.value = query;
    } catch {
      /* ignore */
    }
  }
}

/** Consistent error copy for search API failures. */
export function searchErrorMessage(error, { forbiddenMessage = 'Your account does not have permission to search.' } = {}) {
  const status = Number(error && error.status) || 0;
  if (status === 401) return 'Your session expired. Sign in again to search.';
  if (status === 403) return forbiddenMessage;
  return errorMessage(error, 'Search is unavailable right now. Check your connection and try again.');
}

/** Fallback route for a search hit when `hit.route` is absent. */
export function searchHitHref(hit, defaultSpace = 'watch') {
  const route = hit && typeof hit.route === 'string' ? hit.route : '';
  if (route.startsWith('/')) return route;
  const space = (hit && hit.space) || defaultSpace;
  const id = encodeURIComponent(hit && hit.entry_id);
  if (space === 'read') {
    return hit && hit.kind === 'series' ? `/read/series/${id}` : `/read/work/${id}`;
  }
  if (space === 'listen') {
    if (hit && hit.kind === 'album') return `/listen/album/${id}`;
    if (hit && hit.kind === 'artist') return `/listen/artist/${id}`;
    return `/listen/track/${id}`;
  }
  return hit && hit.kind === 'series' ? `/watch/series/${id}` : `/watch/item/${id}`;
}

/** Display badge label for a search hit kind. */
export function searchHitBadge(hit, fallbackFn) {
  const kind = String((hit && hit.kind) || '').toLowerCase();
  if (kind === 'series') return 'Series';
  if (kind === 'film') return 'Film';
  if (kind === 'episode') return 'Episode';
  if (kind === 'extra') return 'Extra';
  if (kind === 'manga') return 'Manga';
  if (kind === 'novel') return 'Novel';
  if (kind === 'book') return 'Book';
  if (kind === 'ao3') return 'AO3';
  if (typeof fallbackFn === 'function') return fallbackFn(kind);
  return kind ? kind[0].toUpperCase() + kind.slice(1) : 'Item';
}

/**
 * Abortable, sequence-guarded, debounced request controller for search views.
 */
export function createSearchRunner({ debounceMs = 250 } = {}) {
  let disposed = false;
  let timer = 0;
  let controller = null;
  let seq = 0;

  function abortInFlight() {
    if (controller) {
      try {
        controller.abort();
      } catch {
        /* ignore */
      }
      controller = null;
    }
  }

  function clearDebounce() {
    if (timer) {
      clearTimeout(timer);
      timer = 0;
    }
  }

  return {
    isDisposed: () => disposed,
    nextRequest() {
      clearDebounce();
      abortInFlight();
      seq += 1;
      controller = typeof AbortController === 'function' ? new AbortController() : null;
      const mySeq = seq;
      return {
        signal: controller ? controller.signal : undefined,
        isCurrent: () => !disposed && mySeq === seq,
        finish() {
          if (mySeq === seq) controller = null;
        },
      };
    },
    cancelPending() {
      clearDebounce();
      abortInFlight();
      seq += 1;
    },
    schedule(fn) {
      clearDebounce();
      timer = setTimeout(() => {
        timer = 0;
        if (!disposed) fn();
      }, debounceMs);
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      clearDebounce();
      abortInFlight();
    },
  };
}
