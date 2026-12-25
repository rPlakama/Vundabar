// Vundabar Web Shell — Watch Space API module.
//
// Thin typed wrappers over `core/api.js` for every Watch endpoint consumed by
// the Watch views, the immersive player, and shared user collections
// (`/api/v1/collections`). No UI, no state — transport only.
//
// Endpoints (see docs/impl-contract.md §Watch):
//   GET  /api/v1/watch/home
//   GET  /api/v1/watch/libraries
//   GET  /api/v1/watch/libraries/:id/items
//   GET  /api/v1/watch/libraries/:id/facets
//   GET  /api/v1/watch/items/:id
//   GET  /api/v1/watch/series/:id
//   POST /api/v1/watch/items/:id/progress | played | favorite
//   POST /api/v1/watch/series/:id/favorite
//   GET  /api/v1/watch/likes | history | continue
//   GET  /api/v1/watch/items/:id/trickplay
//   POST /api/v1/watch/items/:id/playback-info
//   GET  /api/v1/watch/playback/sessions
//   DELETE /api/v1/watch/playback/sessions/:sessionId
//   GET  /api/v1/collections?space=watch, POST /api/v1/collections, ...
//   GET  /api/v1/search?space=watch&q=...

import { api } from '../../core/api.js';

const WATCH = '/api/v1/watch';
const COLLECTIONS = '/api/v1/collections';
const SEARCH = '/api/v1/search';

/** Serialize a plain object into a query string, skipping empty values. */
export function toQuery(params = {}) {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params || {})) {
    if (value === undefined || value === null || value === '') continue;
    search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : '';
}

function seg(id) {
  return encodeURIComponent(String(id));
}

/** Read a cookie value; returns '' outside the browser or when absent. */
export function readCookie(name) {
  if (typeof document === 'undefined' || typeof document.cookie !== 'string') return '';
  const prefix = `${name}=`;
  for (const part of document.cookie.split(';')) {
    const trimmed = part.trim();
    if (trimmed.startsWith(prefix)) {
      try {
        return decodeURIComponent(trimmed.slice(prefix.length));
      } catch {
        return trimmed.slice(prefix.length);
      }
    }
  }
  return '';
}

/** CSRF token for cookie sessions (core api also resolves it automatically). */
function csrfToken() {
  return readCookie('vundabar_csrf') || '';
}

// --- Home & libraries -------------------------------------------------------

/** `GET /watch/home` → WatchHomeDto `{libraries, continue_watching, next_up, recently_added}`. */
export function getHome() {
  return api.get(`${WATCH}/home`);
}

/** `GET /watch/libraries` → `LibraryDto[]` (ACL-filtered Watch libraries). */
export function getLibraries() {
  return api.get(`${WATCH}/libraries`);
}

/**
 * `GET /watch/libraries/:id/items` → WatchItemsPage.
 * `query`: `{sort, order, unwatched, genre, year, studio, person, tag, q, limit, cursor}`.
 */
export function getLibraryItems(libraryId, query = {}) {
  return api.get(`${WATCH}/libraries/${seg(libraryId)}/items${toQuery(query)}`);
}

/** `GET /watch/libraries/:id/facets` → WatchFacetsDto `{genres, years, studios, people, tags}`. */
export function getFacets(libraryId) {
  return api.get(`${WATCH}/libraries/${seg(libraryId)}/facets`);
}

// --- Item & series detail ---------------------------------------------------

/** `GET /watch/items/:id` → WatchItemDetail (item, streams, chapters, segments, palette, collections, next_episode). */
export function getItem(itemId) {
  return api.get(`${WATCH}/items/${seg(itemId)}`);
}

/** `GET /watch/series/:id` → WatchSeriesDetail `{series, seasons, palette, favorite, next_up, similar, collections}`. */
export function getSeries(seriesId) {
  return api.get(`${WATCH}/series/${seg(seriesId)}`);
}

// --- User state mutations (write scope + CSRF via core api) ------------------

/** `POST /watch/items/:id/progress` → WatchProgressDto. Payload: `{position_ms, duration_ms?, watched?}`. */
export function updateProgress(itemId, payload) {
  return api.post(`${WATCH}/items/${seg(itemId)}/progress`, payload);
}

/** `POST /watch/items/:id/played` → WatchProgressDto. Mark watched/unwatched. */
export function setPlayed(itemId, watched) {
  return api.post(`${WATCH}/items/${seg(itemId)}/played`, { watched: !!watched });
}

/** `POST /watch/items/:id/favorite` → `{ok:true}`. */
export function setFavorite(itemId, favorite) {
  return api.post(`${WATCH}/items/${seg(itemId)}/favorite`, { favorite: !!favorite });
}

/** `POST /watch/series/:id/favorite` → `{ok:true}` (series-level likes row). */
export function setSeriesFavorite(seriesId, favorite) {
  return api.post(`${WATCH}/series/${seg(seriesId)}/favorite`, { favorite: !!favorite });
}

// --- User lists -------------------------------------------------------------

/** `GET /watch/likes` → WatchListDto `{items, page}`. Supports `{limit, cursor}`. */
export function getLikes(params = {}) {
  return api.get(`${WATCH}/likes${toQuery(params)}`);
}

/** `GET /watch/history` → WatchListDto `{items, page}`. Supports `{limit, cursor}`. */
export function getHistory(params = {}) {
  return api.get(`${WATCH}/history${toQuery(params)}`);
}

/** `GET /watch/continue` → WatchListDto `{items, page}`. */
export function getContinue(params = {}) {
  return api.get(`${WATCH}/continue${toQuery(params)}`);
}

// --- Trickplay --------------------------------------------------------------

/** `GET /watch/items/:id/trickplay` → TrickplayManifestDto. */
export function getTrickplay(itemId) {
  return api.get(`${WATCH}/items/${seg(itemId)}/trickplay`);
}

// --- Playback ---------------------------------------------------------------

/**
 * `POST /watch/items/:id/playback-info` → PlaybackInfo.
 * Body: `{audio_stream_index?, subtitle_stream_index?, start_position_ms?, max_height?}`.
 */
export function getPlaybackInfo(itemId, body = {}, { signal } = {}) {
  return api.post(`${WATCH}/items/${seg(itemId)}/playback-info`, body, signal ? { signal } : undefined);
}

/**
 * `POST /watch/playback/sessions/:sessionId/heartbeat` — refresh the session's
 * idle lease while the player is open (including long pauses). Best-effort;
 * callers ignore transient failures because HLS requests also touch the lease.
 */
export function heartbeatSession(sessionId) {
  if (!sessionId) return Promise.resolve(null);
  return api.post(`${WATCH}/playback/sessions/${seg(sessionId)}/heartbeat`, {});
}

/** `GET /watch/playback/preferences` → per-account PlaybackPreferencesDto. */
export function getPlaybackPreferences() {
  return api.get(`${WATCH}/playback/preferences`);
}

/** `PUT /watch/playback/preferences` → normalized PlaybackPreferencesDto. */
export function savePlaybackPreferences(preferences) {
  return api.put(`${WATCH}/playback/preferences`, preferences);
}

/** `GET /watch/playback/sessions` → PlaybackSessionDto[]. */
export function listPlaybackSessions() {
  return api.get(`${WATCH}/playback/sessions`);
}

/**
 * `DELETE /watch/playback/sessions/:sessionId` — best-effort, never throws.
 * Uses a keepalive fetch when `keepalive` is set (player exit / pagehide) so
 * the request survives the navigation; the server tolerates 404/expired ids.
 */
export function stopSession(sessionId, { keepalive = false } = {}) {
  if (!sessionId) return Promise.resolve(false);
  const path = `${WATCH}/playback/sessions/${seg(sessionId)}`;
  if (keepalive && typeof fetch === 'function') {
    const headers = {};
    const csrf = csrfToken();
    if (csrf) headers['X-CSRF-Token'] = csrf;
    try {
      return fetch(path, {
        method: 'DELETE',
        credentials: 'same-origin',
        keepalive: true,
        headers,
      })
        .then(() => true)
        .catch(() => false);
    } catch {
      return Promise.resolve(false);
    }
  }
  return api
    .del(path)
    .then(() => true)
    .catch(() => false);
}

/**
 * Progress beacon for player exit / pagehide. Prefers `api.sendBeacon` (which
 * handles CSRF for cookie sessions) and falls back to a keepalive JSON POST.
 * Never throws; returns true when a request was dispatched.
 */
export function sendProgressBeacon(itemId, payload) {
  const path = `${WATCH}/items/${seg(itemId)}/progress`;
  try {
    if (typeof api.sendBeacon === 'function') {
      const result = api.sendBeacon(path, payload);
      if (result !== false) return true;
    }
  } catch {
    /* fall through to keepalive fetch */
  }
  if (typeof fetch !== 'function') return false;
  try {
    const headers = { 'Content-Type': 'application/json' };
    const csrf = csrfToken();
    if (csrf) headers['X-CSRF-Token'] = csrf;
    fetch(path, {
      method: 'POST',
      credentials: 'same-origin',
      keepalive: true,
      headers,
      body: JSON.stringify(payload),
    }).catch(() => {});
    return true;
  } catch {
    return false;
  }
}

// --- Search -----------------------------------------------------------------

/**
 * `GET /api/v1/search?space=watch&q=...` → SearchResponse
 * `{space, query, mode, include_tags, exclude_tags, results, total, fallback, warning}`.
 * `query` may include `@tag` / `!@tag` tokens.
 */
export function searchWatch(query, { limit, signal } = {}) {
  const params = { space: 'watch', q: query };
  if (limit) params.limit = limit;
  return api.get(`${SEARCH}${toQuery(params)}`, signal ? { signal } : {});
}

// --- Shared user collections (Watch-scoped) ---------------------------------

/** `GET /api/v1/collections?space=watch` → CollectionDto[]. */
export function listCollections(space = 'watch') {
  return api.get(`${COLLECTIONS}${toQuery({ space })}`);
}

/** `POST /api/v1/collections` `{space, name}` → CollectionDto. */
export function createCollection(name, space = 'watch') {
  return api.post(COLLECTIONS, { space, name });
}

/** `GET /api/v1/collections/:id` → CollectionDetailDto `{collection, entries}`. */
export function getCollection(collectionId) {
  return api.get(`${COLLECTIONS}/${seg(collectionId)}`);
}

/** `DELETE /api/v1/collections/:id` → `{ok:true}`. */
export function deleteCollection(collectionId) {
  return api.del(`${COLLECTIONS}/${seg(collectionId)}`);
}

/** `POST /api/v1/collections/:id/items` `{space:'watch', entry_id}` → `{ok:true}`. */
export function addToCollection(collectionId, entryId, space = 'watch') {
  return api.post(`${COLLECTIONS}/${seg(collectionId)}/items`, {
    space,
    entry_id: Number(entryId),
  });
}

/** `DELETE /api/v1/collections/:id/items/:entryId` → `{ok:true}`. */
export function removeFromCollection(collectionId, entryId) {
  return api.del(`${COLLECTIONS}/${seg(collectionId)}/items/${seg(entryId)}`);
}

/**
 * Convenience wrappers used by list/detail views. Each returns an array or
 * throws `ApiError` (handled by the calling view).
 */
export async function fetchWatchCollections() {
  const rows = await listCollections('watch');
  return Array.isArray(rows) ? rows : [];
}
