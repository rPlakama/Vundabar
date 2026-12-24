// Vundabar Web Shell — local-first offline & cache ledger (public API).
//
// Two-tier IndexedDB ledger (`vundabar-ledger`, version 1; plumbing in
// `offline_db.js`):
//   - permanent: explicit offline downloads (meta, manifests, chapters, pages).
//     Never evicted by cache cleanup.
//   - cache: purgeable JSON snapshots, chapter HTML, manifests and page blobs.
//   - progress_queue: one latest pending progress mutation per
//     (space, entryId); replayed in order when the server is reachable.
//   - meta: bookkeeping (`last_replay`, `last_purge_at`).
//
// Public surface: `import { ledger } from './core/offline_ledger.js'`.
// All methods are safe to call from views: they never throw and degrade to an
// in-memory overlay when IndexedDB is unavailable (Node, private mode, quota).

import {
  getRecord,
  putRecord,
  deleteRecord,
  deleteRecords,
  getAllKeys,
  getAllRecords,
  clearStore,
} from './offline_db.js';

const SPACES = ['watch', 'read'];
const REPLAY_TIMEOUT_MS = 15_000;
// Server will never accept these as-is (deleted target, invalid payload,
// unsupported method/encoding), so drop them instead of wedging the ordered
// queue behind a mutation that can never succeed.
const NON_RETRYABLE = new Set([400, 404, 405, 410, 413, 415, 422]);

let lastQueuedAt = 0;

// --- Key helpers ------------------------------------------------------------

const key = {
  chapter: (workId, idx) => `chapter:${workId}:${idx}`,
  page: (workId, idx) => `page:${workId}:${idx}`,
  manifest: (workId) => `manifest:${workId}`,
  json: (name) => `json:${name}`,
  queue: (space, entryId) => `${space}:${entryId}`,
  meta: (space, workId) => `${space}:${workId}`,
};

function isContentKey(k) {
  return (
    k.startsWith('chapter:') || k.startsWith('page:') || k.startsWith('manifest:') || k.startsWith('json:')
  );
}

function isWorkContentKey(k, id) {
  return k === key.manifest(id) || k.startsWith(`chapter:${id}:`) || k.startsWith(`page:${id}:`);
}

function validId(value) {
  return value !== undefined && value !== null && value !== '';
}

function unwrapRecord(record, kind) {
  if (!record || typeof record !== 'object') return null;
  if (record.kind !== undefined && record.kind !== kind) return null;
  if (!Object.prototype.hasOwnProperty.call(record, 'value')) return null;
  return record.value === undefined ? null : record.value;
}

function nextQueuedAt() {
  const now = Date.now();
  lastQueuedAt = now > lastQueuedAt ? now : lastQueuedAt + 1;
  return lastQueuedAt;
}

// --- Progress queue + replay ------------------------------------------------

async function queueProgress(space, entryId, payload) {
  try {
    const spaceId = typeof space === 'string' ? space.trim() : '';
    if (!spaceId || !validId(entryId)) return false;
    let copy = payload === undefined || payload === null ? {} : payload;
    if (typeof copy === 'object') {
      try {
        copy = { ...copy };
      } catch {
        /* keep original */
      }
    }
    const record = { space: spaceId, entryId, payload: copy, queued_at: nextQueuedAt() };
    return await putRecord('progress_queue', key.queue(spaceId, entryId), record);
  } catch (err) {
    warnOnce('Could not queue progress.', err);
    return false;
  }
}

async function pendingProgress() {
  try {
    const all = await getAllRecords('progress_queue');
    const items = [];
    for (const [k, value] of all) {
      if (!value || typeof value !== 'object') continue;
      const space = typeof value.space === 'string' ? value.space : '';
      if (!space || !validId(value.entryId)) continue;
      items.push({
        space,
        entryId: value.entryId,
        payload: value.payload === undefined ? {} : value.payload,
        queued_at: typeof value.queued_at === 'number' ? value.queued_at : 0,
        sortKey: k,
      });
    }
    items.sort((a, b) => a.queued_at - b.queued_at || (a.sortKey < b.sortKey ? -1 : a.sortKey > b.sortKey ? 1 : 0));
    return items.map(({ space, entryId, payload, queued_at }) => ({ space, entryId, payload, queued_at }));
  } catch (err) {
    warnOnce('Could not read pending progress.', err);
    return [];
  }
}

async function removePending(space, entryId) {
  try {
    const spaceId = typeof space === 'string' ? space.trim() : '';
    if (!spaceId || !validId(entryId)) return false;
    return await deleteRecord('progress_queue', key.queue(spaceId, entryId));
  } catch (err) {
    warnOnce('Could not remove pending progress.', err);
    return false;
  }
}

function readCsrfCookie() {
  try {
    if (typeof document === 'undefined' || !document || typeof document.cookie !== 'string') return '';
    for (const part of document.cookie.split(';')) {
      const eq = part.indexOf('=');
      if (eq < 0 || part.slice(0, eq).trim() !== 'vundabar_csrf') continue;
      const raw = part.slice(eq + 1).trim();
      if (!raw) return '';
      try {
        return decodeURIComponent(raw);
      } catch {
        return raw;
      }
    }
  } catch {
    /* sandboxed frames may deny cookie access */
  }
  return '';
}

function resolveBaseUrl(options) {
  if (options && typeof options.baseUrl === 'string' && options.baseUrl) {
    return options.baseUrl.replace(/\/+$/, '');
  }
  try {
    const loc = globalThis.location;
    if (loc && typeof loc.origin === 'string' && loc.origin && loc.origin !== 'null') return loc.origin;
  } catch {
    /* no location (Node / worker) */
  }
  return '';
}

function progressEndpoint(space, entryId) {
  const id = encodeURIComponent(String(entryId));
  if (space === 'watch') return `/api/v1/watch/items/${id}/progress`;
  if (space === 'read') return `/api/v1/read/works/${id}/progress`;
  return null;
}

async function postProgress(url, body, csrfToken) {
  const fetchImpl = typeof globalThis !== 'undefined' ? globalThis.fetch : undefined;
  if (typeof fetchImpl !== 'function') throw new Error('fetch is unavailable');
  const headers = { 'Content-Type': 'application/json', Accept: 'application/json' };
  if (csrfToken) headers['X-CSRF-Token'] = csrfToken;
  const init = { method: 'POST', credentials: 'same-origin', headers, body };
  let timer = null;
  try {
    if (typeof AbortController === 'function') {
      const controller = new AbortController();
      init.signal = controller.signal;
      timer = setTimeout(() => {
        try {
          controller.abort();
        } catch {
          /* ignore */
        }
      }, REPLAY_TIMEOUT_MS);
    }
    return await fetchImpl(url, init);
  } finally {
    if (timer !== null) clearTimeout(timer);
  }
}

async function runReplay(options) {
  let pending;
  try {
    pending = await pendingProgress();
  } catch {
    return { replayed: 0, failed: 0 };
  }
  if (!pending.length) return { replayed: 0, failed: 0 };
  const base = resolveBaseUrl(options);
  const csrf =
    (options && typeof options.csrfToken === 'string' && options.csrfToken) || readCsrfCookie();
  let replayed = 0;
  let failed = 0;
  for (const item of pending) {
    const path = progressEndpoint(item.space, item.entryId);
    let body = null;
    if (path) {
      try {
        body = JSON.stringify(item.payload === undefined ? {} : item.payload);
      } catch {
        body = null;
      }
    }
    if (!path || body === null) {
      // Unknown space or unserializable payload: cannot ever succeed, drop it
      // so it does not block every later mutation.
      await removePending(item.space, item.entryId);
      replayed += 1;
      continue;
    }
    let response;
    try {
      response = await postProgress(`${base}${path}`, body, csrf);
    } catch {
      // Network failure / timeout: keep this and later items in order.
      failed += 1;
      break;
    }
    const status =
      response && typeof response.status === 'number'
        ? response.status
        : response && response.ok === true
          ? 200
          : 0;
    const ok = (response && response.ok === true) || (status >= 200 && status < 300);
    if (ok || NON_RETRYABLE.has(status)) {
      await removePending(item.space, item.entryId);
      replayed += 1;
      continue;
    }
    // 401/403/408/409/425/429/5xx: retryable; keep + stop to preserve order.
    failed += 1;
    break;
  }
  try {
    await putRecord('meta', 'last_replay', {
      at: Date.now(),
      replayed,
      failed,
      remaining: Math.max(0, pending.length - replayed - failed),
    });
  } catch {
    /* bookkeeping only */
  }
  return { replayed, failed };
}

let replayInFlight = null;

function replayProgress(options) {
  if (replayInFlight) return replayInFlight;
  const run = runReplay(options || {})
    .catch((err) => {
      warnOnce('Progress replay failed unexpectedly.', err);
      return { replayed: 0, failed: 0 };
    })
    .finally(() => {
      replayInFlight = null;
    });
  replayInFlight = run;
  return run;
}

// --- Purgeable cache: JSON, chapters, manifests, page blobs -----------------

async function readTiered(workId, kind, k) {
  if (!validId(workId)) return null;
  let record = await getRecord('cache', k);
  let value = unwrapRecord(record, kind);
  if (value !== null) return value;
  record = await getRecord('permanent', k);
  return unwrapRecord(record, kind);
}

async function writeTiered(workId, kind, k, value) {
  const record = { kind, value, updated_at: Date.now() };
  await putRecord('cache', k, record);
  let downloaded = false;
  try {
    downloaded = await isDownloaded(workId);
  } catch {
    downloaded = false;
  }
  if (downloaded) {
    try {
      await putRecord('permanent', k, record);
    } catch {
      /* cache copy already durable; permanent mirror is best effort */
    }
  }
  return true;
}

async function cacheJson(name, value) {
  try {
    const id = validId(name) ? String(name) : '';
    if (!id) return false;
    return await putRecord('cache', key.json(id), {
      kind: 'json',
      value: value === undefined ? null : value,
      updated_at: Date.now(),
    });
  } catch (err) {
    warnOnce('Could not cache JSON snapshot.', err);
    return false;
  }
}

async function getJson(name) {
  try {
    const id = validId(name) ? String(name) : '';
    if (!id) return null;
    return unwrapRecord(await getRecord('cache', key.json(id)), 'json');
  } catch (err) {
    warnOnce('Could not read cached JSON snapshot.', err);
    return null;
  }
}

async function removeJson(name) {
  try {
    const id = validId(name) ? String(name) : '';
    if (!id) return false;
    return await deleteRecord('cache', key.json(id));
  } catch (err) {
    warnOnce('Could not remove cached JSON snapshot.', err);
    return false;
  }
}

async function cacheChapter(workId, idx, chapter) {
  try {
    if (!validId(workId) || !validId(idx)) return false;
    return await writeTiered(workId, 'chapter', key.chapter(workId, idx), chapter);
  } catch (err) {
    warnOnce('Could not cache chapter.', err);
    return false;
  }
}

async function getChapter(workId, idx) {
  try {
    if (!validId(workId) || !validId(idx)) return null;
    return await readTiered(workId, 'chapter', key.chapter(workId, idx));
  } catch (err) {
    warnOnce('Could not read cached chapter.', err);
    return null;
  }
}

async function cacheManifest(workId, manifest) {
  try {
    if (!validId(workId)) return false;
    return await writeTiered(workId, 'manifest', key.manifest(workId), manifest);
  } catch (err) {
    warnOnce('Could not cache manifest.', err);
    return false;
  }
}

async function getManifest(workId) {
  try {
    if (!validId(workId)) return null;
    return await readTiered(workId, 'manifest', key.manifest(workId));
  } catch (err) {
    warnOnce('Could not read cached manifest.', err);
    return null;
  }
}

async function putPage(workId, idx, blob) {
  try {
    if (!validId(workId) || !validId(idx) || blob === undefined || blob === null) return false;
    return await writeTiered(workId, 'page', key.page(workId, idx), blob);
  } catch (err) {
    warnOnce('Could not cache page blob.', err);
    return false;
  }
}

async function getPage(workId, idx) {
  try {
    if (!validId(workId) || !validId(idx)) return null;
    return await readTiered(workId, 'page', key.page(workId, idx));
  } catch (err) {
    warnOnce('Could not read cached page blob.', err);
    return null;
  }
}

// --- Explicit offline downloads (permanent tier) ----------------------------

function normalizeDownloadMeta(workId, meta) {
  const source = meta && typeof meta === 'object' ? meta : {};
  const space = SPACES.includes(source.space) ? source.space : 'read';
  const text = (v) => (v === undefined || v === null ? '' : String(v));
  const count = (v) => {
    const n = Number(v);
    return Number.isFinite(n) && n >= 0 ? Math.floor(n) : 0;
  };
  let record;
  try {
    record = { ...source };
  } catch {
    record = {};
  }
  return {
    ...record,
    space,
    workId: validId(source.workId) ? source.workId : workId,
    title: text(source.title),
    author: text(source.author),
    format: text(source.format),
    reader_kind: text(source.reader_kind),
    chapter_count: count(source.chapter_count),
    page_count: count(source.page_count),
    saved_at:
      typeof source.saved_at === 'number' && Number.isFinite(source.saved_at)
        ? source.saved_at
        : Date.now(),
  };
}

async function promoteWorkToPermanent(workId) {
  const id = String(workId);
  for (const k of await getAllKeys('cache')) {
    if (!isWorkContentKey(k, id)) continue;
    const record = await getRecord('cache', k);
    if (record && typeof record === 'object') await putRecord('permanent', k, record);
  }
}

async function markDownloaded(workId, meta) {
  try {
    const source = meta && typeof meta === 'object' ? meta : {};
    const effectiveId = validId(workId) ? workId : source.workId;
    if (!validId(effectiveId)) return false;
    const record = normalizeDownloadMeta(effectiveId, source);
    const stored = await putRecord('permanent', key.meta(record.space, effectiveId), record);
    // Promote anything already fetched into the purgeable cache so callers can
    // mark a work before or after caching its manifest/chapters/pages.
    try {
      await promoteWorkToPermanent(effectiveId);
    } catch {
      /* best effort; the meta record is already stored */
    }
    return stored;
  } catch (err) {
    warnOnce('Could not mark work as downloaded.', err);
    return false;
  }
}

async function isDownloaded(workId) {
  try {
    if (!validId(workId)) return false;
    const id = String(workId);
    for (const space of SPACES) {
      const record = await getRecord('permanent', key.meta(space, id));
      if (record && typeof record === 'object' && validId(record.workId) && String(record.workId) === id) {
        return true;
      }
    }
    return false;
  } catch (err) {
    warnOnce('Could not check download state.', err);
    return false;
  }
}

async function unmarkDownloaded(workId, space) {
  try {
    if (!validId(workId)) return false;
    const id = String(workId);
    const onlySpace = SPACES.includes(space) ? space : '';
    const victims = [];
    for (const k of await getAllKeys('permanent')) {
      if (isWorkContentKey(k, id)) {
        victims.push(k);
        continue;
      }
      if (isContentKey(k) || !onlySpace) continue;
      if (k === key.meta(onlySpace, id)) victims.push(k);
    }
    if (!onlySpace) {
      // Remove meta records for this work in any space (canonical `${space}:${id}`).
      for (const k of await getAllKeys('permanent')) {
        if (isContentKey(k)) continue;
        if (k === key.meta('watch', id) || k === key.meta('read', id) || k.endsWith(`:${id}`)) {
          victims.push(k);
        }
      }
    }
    const unique = [...new Set(victims)];
    if (!unique.length) return false;
    await deleteRecords('permanent', unique);
    return true;
  } catch (err) {
    warnOnce('Could not remove downloaded work.', err);
    return false;
  }
}

async function listDownloaded(space) {
  try {
    const filter = SPACES.includes(space) ? space : '';
    const metas = [];
    for (const k of await getAllKeys('permanent')) {
      if (isContentKey(k)) continue;
      const value = await getRecord('permanent', k);
      if (!value || typeof value !== 'object' || !validId(value.workId)) continue;
      if (filter && value.space !== filter) continue;
      metas.push(value);
    }
    metas.sort((a, b) => {
      const at = typeof a.saved_at === 'number' ? a.saved_at : 0;
      const bt = typeof b.saved_at === 'number' ? b.saved_at : 0;
      if (at !== bt) return bt - at;
      return String(a.title || '').localeCompare(String(b.title || ''));
    });
    return metas;
  } catch (err) {
    warnOnce('Could not list downloaded works.', err);
    return [];
  }
}

// --- Maintenance / storage estimate -----------------------------------------

async function purgeCache() {
  try {
    const cleared = (await getAllKeys('cache')).length;
    await clearStore('cache');
    try {
      await putRecord('meta', 'last_purge_at', Date.now());
    } catch {
      /* bookkeeping only */
    }
    return cleared;
  } catch (err) {
    warnOnce('Could not purge the cache tier.', err);
    return 0;
  }
}

async function getStorageEstimate() {
  try {
    const storage = typeof navigator !== 'undefined' && navigator ? navigator.storage : null;
    if (!storage || typeof storage.estimate !== 'function') return null;
    const estimate = await storage.estimate();
    if (!estimate || typeof estimate !== 'object') return null;
    return { usage: Number(estimate.usage) || 0, quota: Number(estimate.quota) || 0 };
  } catch {
    return null;
  }
}

export const ledger = {
  queueProgress,
  pendingProgress,
  removePending,
  replayProgress,
  cacheJson,
  getJson,
  removeJson,
  cacheChapter,
  getChapter,
  cacheManifest,
  getManifest,
  putPage,
  getPage,
  markDownloaded,
  unmarkDownloaded,
  isDownloaded,
  listDownloaded,
  purgeCache,
  getStorageEstimate,
};

export default ledger;
