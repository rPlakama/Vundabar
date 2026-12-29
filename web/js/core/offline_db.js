// Vundabar Web Shell — low-level IndexedDB plumbing for offline_ledger.js.
//
// Database `vundabar-ledger` (version 1) with four key-value stores:
//   permanent      explicit offline downloads (never evicted by cache cleanup).
//   cache          purgeable JSON/chapter/manifest/page snapshots.
//   progress_queue one latest pending progress mutation per entry.
//   meta           small bookkeeping records.
//
// Every helper degrades gracefully: IndexedDB unavailable (Node, private mode,
// disabled storage) or a failed transaction falls back to an in-memory
// write-through overlay; failed deletes leave tombstones so stale IDB values
// are hidden. Helpers never throw and warn at most once via console.warn.

const DB_NAME = 'vundabar-ledger';
const DB_VERSION = 1;
const STORES = ['permanent', 'cache', 'progress_queue', 'meta'];
const TOMBSTONE = Symbol('offline-ledger-tombstone');
const OVERLAY_MAX_ENTRIES = {
  permanent: 64,
  cache: 64,
  progress_queue: 256,
  meta: 128,
};
const OVERLAY_MAX_BYTES = {
  permanent: 32 * 1024 * 1024,
  cache: 32 * 1024 * 1024,
  progress_queue: 2 * 1024 * 1024,
  meta: 1024 * 1024,
};

let dbPromise = null;
let warned = false;

// Write-through fallback: bounded LRU overlay holding intended values (or
// tombstones for failed deletes) for when IndexedDB is absent or fails.
const overlay = {
  permanent: new Map(),
  cache: new Map(),
  progress_queue: new Map(),
  meta: new Map(),
};
const overlayBytes = {
  permanent: 0,
  cache: 0,
  progress_queue: 0,
  meta: 0,
};

function estimateEntryBytes(entry) {
  if (entry === TOMBSTONE || entry === null || entry === undefined) return 0;
  if (typeof entry === 'string') return entry.length * 2;
  if (typeof Blob !== 'undefined' && entry instanceof Blob) return entry.size || 0;
  if (entry instanceof ArrayBuffer || ArrayBuffer.isView(entry)) return entry.byteLength || 0;
  if (typeof entry === 'object' && entry.value !== undefined) {
    return 256 + estimateEntryBytes(entry.value);
  }
  return 256;
}

function overlayDelete(storeName, key) {
  const ov = overlay[storeName];
  if (!ov || !ov.has(key)) return;
  const prev = ov.get(key);
  ov.delete(key);
  overlayBytes[storeName] = Math.max(0, overlayBytes[storeName] - estimateEntryBytes(prev));
}

function overlayTouch(storeName, key) {
  const ov = overlay[storeName];
  if (!ov || !ov.has(key)) return;
  const held = ov.get(key);
  ov.delete(key);
  ov.set(key, held);
}

function overlayClear(storeName) {
  const ov = overlay[storeName];
  if (ov) ov.clear();
  overlayBytes[storeName] = 0;
}

function overlaySet(storeName, key, value) {
  const ov = overlay[storeName];
  if (!ov) return;
  overlayDelete(storeName, key);
  ov.set(key, value);
  overlayBytes[storeName] += estimateEntryBytes(value);
  const maxEntries = OVERLAY_MAX_ENTRIES[storeName] || 64;
  const maxBytes = OVERLAY_MAX_BYTES[storeName] || 32 * 1024 * 1024;
  while (ov.size > maxEntries || (ov.size > 1 && overlayBytes[storeName] > maxBytes)) {
    // Prefer evicting the oldest non-tombstone entry first so failed deletes
    // do not resurrect stale IDB records under memory pressure.
    let victim;
    let found = false;
    for (const [k, v] of ov) {
      if (v !== TOMBSTONE) {
        victim = k;
        found = true;
        break;
      }
    }
    if (!found) victim = ov.keys().next().value;
    overlayDelete(storeName, victim);
  }
}

export function warnOnce(message, err) {
  if (warned) return;
  warned = true;
  try {
    const detail = err && err.message ? ` (${err.message})` : typeof err === 'string' && err ? ` (${err})` : '';
    console.warn(`[offline_ledger] ${message}${detail}`);
  } catch {
    /* logging must never break a storage call */
  }
}

function openDb() {
  if (dbPromise) return dbPromise;
  dbPromise = new Promise((resolve) => {
    let settled = false;
    const finish = (db) => {
      if (settled) return;
      settled = true;
      resolve(db);
    };
    let idb = null;
    try {
      idb = typeof globalThis !== 'undefined' ? globalThis.indexedDB : null;
    } catch {
      idb = null;
    }
    if (!idb) {
      finish(null);
      return;
    }
    let request;
    try {
      request = idb.open(DB_NAME, DB_VERSION);
    } catch (err) {
      warnOnce('IndexedDB is unavailable; using the in-memory fallback.', err);
      finish(null);
      return;
    }
    request.onupgradeneeded = () => {
      try {
        const db = request.result;
        for (const name of STORES) {
          if (!db.objectStoreNames.contains(name)) db.createObjectStore(name);
        }
      } catch (err) {
        warnOnce('IndexedDB upgrade failed; using the in-memory fallback.', err);
      }
    };
    request.onsuccess = () => {
      const db = request.result;
      if (settled) {
        try {
          db.close();
        } catch {
          /* ignore */
        }
        return;
      }
      try {
        db.onversionchange = () => {
          try {
            db.close();
          } catch {
            /* already closed */
          }
          dbPromise = null;
        };
        db.onclose = () => {
          dbPromise = null;
        };
      } catch {
        /* non-fatal */
      }
      finish(db);
    };
    request.onerror = () => {
      warnOnce('IndexedDB open failed; using the in-memory fallback.', request.error);
      finish(null);
    };
    request.onblocked = () => {
      warnOnce('IndexedDB open was blocked; using the in-memory fallback.', null);
      finish(null);
    };
  });
  return dbPromise;
}

// --- IndexedDB primitives (promise wrappers; reject on IDB errors) ----------

function idbGet(db, storeName, key) {
  return new Promise((resolve, reject) => {
    let tx;
    try {
      tx = db.transaction(storeName, 'readonly');
      const req = tx.objectStore(storeName).get(key);
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error || new Error('get failed'));
      tx.onabort = () => reject(tx.error || new Error('read aborted'));
    } catch (err) {
      reject(err);
    }
  });
}

function idbGetMany(db, storeName, keys) {
  return new Promise((resolve, reject) => {
    if (!keys.length) {
      resolve([]);
      return;
    }
    let tx;
    try {
      tx = db.transaction(storeName, 'readonly');
      const store = tx.objectStore(storeName);
      const out = new Array(keys.length);
      let remaining = keys.length;
      for (let i = 0; i < keys.length; i += 1) {
        const req = store.get(keys[i]);
        req.onsuccess = () => {
          out[i] = { key: keys[i], value: req.result };
          remaining -= 1;
          if (remaining === 0) resolve(out);
        };
        req.onerror = () => reject(req.error || new Error('batch get failed'));
      }
      tx.onabort = () => reject(tx.error || new Error('batch read aborted'));
    } catch (err) {
      reject(err);
    }
  });
}

function idbGetAll(db, storeName) {
  return new Promise((resolve, reject) => {
    let tx;
    try {
      tx = db.transaction(storeName, 'readonly');
      const store = tx.objectStore(storeName);
      const keysReq = store.getAllKeys();
      const valsReq = store.getAll();
      let keys = null;
      let vals = null;
      const done = () => {
        if (keys === null || vals === null) return;
        const out = [];
        const len = Math.min(keys.length, vals.length);
        for (let i = 0; i < len; i += 1) out.push({ key: keys[i], value: vals[i] });
        resolve(out);
      };
      keysReq.onsuccess = () => {
        keys = keysReq.result || [];
        done();
      };
      valsReq.onsuccess = () => {
        vals = valsReq.result || [];
        done();
      };
      keysReq.onerror = () => reject(keysReq.error || new Error('key scan failed'));
      valsReq.onerror = () => reject(valsReq.error || new Error('value scan failed'));
      tx.onabort = () => reject(tx.error || new Error('scan aborted'));
    } catch (err) {
      reject(err);
    }
  });
}

function idbGetAllKeys(db, storeName) {
  return new Promise((resolve, reject) => {
    let tx;
    try {
      tx = db.transaction(storeName, 'readonly');
      const req = tx.objectStore(storeName).getAllKeys();
      req.onsuccess = () => resolve(req.result || []);
      req.onerror = () => reject(req.error || new Error('key scan failed'));
      tx.onabort = () => reject(tx.error || new Error('key scan aborted'));
    } catch (err) {
      reject(err);
    }
  });
}

function idbWrite(db, storeName, mutate) {
  return new Promise((resolve, reject) => {
    let tx;
    try {
      tx = db.transaction(storeName, 'readwrite');
      mutate(tx.objectStore(storeName));
    } catch (err) {
      reject(err);
      return;
    }
    tx.oncomplete = () => resolve(true);
    tx.onerror = () => reject(tx.error || new Error('write failed'));
    tx.onabort = () => reject(tx.error || new Error('write aborted'));
  });
}

// --- Overlay-aware helpers (never throw) -----------------------------------

async function getRecord(storeName, key) {
  let fromIdb;
  const db = await openDb();
  if (db) {
    try {
      fromIdb = await idbGet(db, storeName, key);
    } catch (err) {
      warnOnce('IndexedDB read failed; using the in-memory fallback.', err);
    }
  }
  const ov = overlay[storeName];
  if (ov && ov.has(key)) {
    const held = ov.get(key);
    overlayTouch(storeName, key);
    return held === TOMBSTONE ? null : held;
  }
  return fromIdb === undefined ? null : fromIdb;
}

async function getRecords(storeName, keys) {
  const out = new Map();
  if (!Array.isArray(keys) || !keys.length) return out;
  const db = await openDb();
  if (db) {
    try {
      for (const entry of await idbGetMany(db, storeName, keys)) {
        if (entry.value !== undefined) out.set(entry.key, entry.value);
      }
    } catch (err) {
      warnOnce('IndexedDB batch read failed; using the in-memory fallback.', err);
    }
  }
  const ov = overlay[storeName];
  if (ov) {
    for (const key of keys) {
      if (!ov.has(key)) continue;
      const held = ov.get(key);
      overlayTouch(storeName, key);
      if (held === TOMBSTONE) out.delete(key);
      else out.set(key, held);
    }
  }
  return out;
}

async function putRecord(storeName, key, value) {
  const db = await openDb();
  if (db) {
    try {
      await idbWrite(db, storeName, (store) => store.put(value, key));
      overlayDelete(storeName, key);
      return true;
    } catch (err) {
      warnOnce('IndexedDB write failed; keeping the change in memory instead.', err);
    }
  }
  overlaySet(storeName, key, value);
  return true;
}

async function deleteRecords(storeName, keys) {
  if (!keys || !keys.length) return true;
  const db = await openDb();
  if (db) {
    try {
      await idbWrite(db, storeName, (store) => {
        for (const key of keys) store.delete(key);
      });
      for (const key of keys) overlayDelete(storeName, key);
      return true;
    } catch (err) {
      warnOnce('IndexedDB delete failed; keeping the change in memory instead.', err);
    }
  }
  for (const key of keys) overlaySet(storeName, key, TOMBSTONE);
  return true;
}

function deleteRecord(storeName, key) {
  return deleteRecords(storeName, [key]);
}

async function getAllKeys(storeName) {
  const keys = new Set();
  const db = await openDb();
  if (db) {
    try {
      const raw = await idbGetAllKeys(db, storeName);
      for (const key of raw) keys.add(key);
    } catch (err) {
      warnOnce('IndexedDB key scan failed; using the in-memory fallback.', err);
    }
  }
  const ov = overlay[storeName];
  if (ov) {
    for (const [key, value] of ov) {
      if (value === TOMBSTONE) keys.delete(key);
      else keys.add(key);
    }
  }
  return [...keys];
}

async function getAllRecords(storeName) {
  const out = new Map();
  const db = await openDb();
  if (db) {
    try {
      for (const entry of await idbGetAll(db, storeName)) out.set(entry.key, entry.value);
    } catch (err) {
      warnOnce('IndexedDB scan failed; using the in-memory fallback.', err);
    }
  }
  const ov = overlay[storeName];
  if (ov) {
    for (const [key, value] of ov) {
      if (value === TOMBSTONE) out.delete(key);
      else out.set(key, value);
    }
  }
  return out;
}

async function clearStore(storeName) {
  const db = await openDb();
  if (db) {
    try {
      await idbWrite(db, storeName, (store) => store.clear());
      overlayClear(storeName);
      return true;
    } catch (err) {
      warnOnce('IndexedDB clear failed; clearing the in-memory tier instead.', err);
    }
  }
  overlayClear(storeName);
  return true;
}

export {
  getRecord,
  getRecords,
  putRecord,
  deleteRecord,
  deleteRecords,
  getAllKeys,
  getAllRecords,
  clearStore,
};
