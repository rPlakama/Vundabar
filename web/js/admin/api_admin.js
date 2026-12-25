// Thin, typed wrappers around the core `api` transport for every `/api/v1/admin`
// endpoint, plus two tiny helpers shared by the admin tab views:
//   - `errorMessage(err, fallback)` normalises ApiError/Error/string to text.
//   - `onAdminEvent(event, handler)` subscribes through `api.on` safely.
// No business logic lives here; views own all rendering and state.

import { api } from '../core/api.js';

export const ADMIN_API_BASE = '/api/v1/admin';
const BASE = ADMIN_API_BASE;

function enc(value) {
  return encodeURIComponent(String(value));
}

function query(params) {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params || {})) {
    if (value === undefined || value === null || value === '') continue;
    search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : '';
}

// --- overview / server -------------------------------------------------------

export function getOverview(opts = {}) {
  return api.get(`${BASE}/overview`, opts);
}

/** Server identity + branding (`GET /api/v1/meta`). Pass `{ force: true }` after branding changes. */
export function getServerMeta(opts) {
  return opts === undefined ? api.getServerMeta() : api.getServerMeta(opts);
}

// --- libraries ---------------------------------------------------------------

export function listLibraries(opts = {}) {
  return api.get(`${BASE}/libraries`, opts);
}

export function createLibrary(body, opts = {}) {
  return api.post(`${BASE}/libraries`, body, opts);
}

export function updateLibrary(id, body, opts = {}) {
  return api.patch(`${BASE}/libraries/${enc(id)}`, body, opts);
}

export function deleteLibrary(id, opts = {}) {
  return api.del(`${BASE}/libraries/${enc(id)}`, opts);
}

export function validateLibraryPath(body, opts = {}) {
  return api.post(`${BASE}/libraries/validate`, body, opts);
}

// --- scans -------------------------------------------------------------------

export function listScans(opts = {}) {
  return api.get(`${BASE}/scans`, opts);
}

/** Start a scan for one library, or for every library when `libraryId` is omitted. */
export function startScan(libraryId, opts = {}) {
  if (libraryId === undefined || libraryId === null || libraryId === '') {
    return api.post(`${BASE}/scan`, {}, opts);
  }
  return api.post(`${BASE}/libraries/${enc(libraryId)}/scan`, {}, opts);
}

export function startScanAll(opts = {}) {
  return api.post(`${BASE}/scan`, {}, opts);
}

/** Cancel every running scan when `libraryId` is omitted. */
export function cancelScans(libraryId, opts = {}) {
  const body = libraryId === undefined || libraryId === null || libraryId === ''
    ? {}
    : { library_id: Number(libraryId) };
  return api.post(`${BASE}/scan/cancel`, body, opts);
}

// --- users / ACLs / sessions / API keys --------------------------------------

export function listUsers(opts = {}) {
  return api.get(`${BASE}/users`, opts);
}

export function createUser(body, opts = {}) {
  return api.post(`${BASE}/users`, body, opts);
}

export function updateUser(id, body, opts = {}) {
  return api.patch(`${BASE}/users/${enc(id)}`, body, opts);
}

export function deleteUser(id, opts = {}) {
  return api.del(`${BASE}/users/${enc(id)}`, opts);
}

export function getAccessMatrix(opts = {}) {
  return api.get(`${BASE}/access-matrix`, opts);
}

export function listSessions(opts = {}) {
  return api.get(`${BASE}/sessions`, opts);
}

export function revokeSession(id, opts = {}) {
  return api.del(`${BASE}/sessions/${enc(id)}`, opts);
}

export function listApiKeys(opts = {}) {
  return api.get(`${BASE}/api-keys`, opts);
}

export function revokeApiKey(id, opts = {}) {
  return api.del(`${BASE}/api-keys/${enc(id)}`, opts);
}

// --- scheduled tasks ---------------------------------------------------------

export function listTasks(opts = {}) {
  return api.get(`${BASE}/tasks`, opts);
}

export function updateTask(id, body, opts = {}) {
  return api.patch(`${BASE}/tasks/${enc(id)}`, body, opts);
}

export function runTask(id, opts = {}) {
  return api.post(`${BASE}/tasks/${enc(id)}/run`, {}, opts);
}

export function cancelTask(id, opts = {}) {
  return api.post(`${BASE}/tasks/${enc(id)}/cancel`, {}, opts);
}

/** Run history, newest first. `taskId` optional; `limit` 1..=100 (default 50 here). */
export function listTaskRuns({ taskId, limit = 50 } = {}, opts = {}) {
  return api.get(`${BASE}/tasks/runs${query({ task_id: taskId, limit })}`, opts);
}

// --- activity log ------------------------------------------------------------

/** Keyset-paginated activity: `{ kind, level, limit, cursor }` → ActivityPageDto. */
export function listActivity({ kind, level, limit = 50, cursor } = {}, opts = {}) {
  return api.get(`${BASE}/activity${query({ kind, level, limit, cursor })}`, opts);
}

export function pruneActivity(retentionDays = 90, opts = {}) {
  return api.post(`${BASE}/activity/prune`, { retention_days: Number(retentionDays) }, opts);
}

// --- backups -----------------------------------------------------------------

export function exportBackup(opts = {}) {
  return api.post(`${BASE}/backup/export`, {}, opts);
}

export function listBackups(opts = {}) {
  return api.get(`${BASE}/backup`, opts);
}

/** Same-origin download URL for a backup file name (validated server-side). */
export function backupDownloadUrl(fileName) {
  return `${BASE}/backup/download/${enc(fileName)}`;
}

/** `confirm: false` validates only (dry run); `confirm: true` performs the restore. */
export function restoreBackup(fileName, confirm = false, opts = {}) {
  return api.post(`${BASE}/backup/restore`, { file_name: String(fileName), confirm: Boolean(confirm) }, opts);
}

// --- server settings ---------------------------------------------------------

export function getSettings(opts = {}) {
  return api.get(`${BASE}/settings`, opts);
}

/** PUT accepts a full ServerSettingsDto-shaped object or any subset. */
export function updateSettings(patch, opts = {}) {
  return api.put(`${BASE}/settings`, patch, opts);
}

/** PATCH /api/v1/admin/libraries/:id/options — works on declarative & admin libraries. */
export function updateLibraryOptions(id, patch, opts = {}) {
  return api.patch(`${BASE}/libraries/${enc(id)}/options`, patch, opts);
}

/** POST /api/v1/admin/metadata/match — start background metadata match (or rematch) for a library. */
export function startMetadataMatch(libraryId, { rematch = false, ...opts } = {}) {
  return api.post(`${BASE}/metadata/match`, { library_id: Number(libraryId), rematch: Boolean(rematch) }, opts);
}

// --- shared helpers ----------------------------------------------------------

/** Human-readable message for an ApiError / Error / string, never empty. */
export function errorMessage(err, fallback = 'Something went wrong. Please try again.') {
  if (typeof err === 'string' && err.trim()) return err.trim();
  if (err && typeof err.message === 'string' && err.message.trim()) return err.message.trim();
  if (err && typeof err.code === 'string' && err.code.trim()) {
    return err.code.trim().replace(/_/g, ' ');
  }
  return fallback;
}

/**
 * Subscribe to a live SSE event through the core `api.on` bus.
 * Always returns an unsubscribe function (safe no-op when SSE is unavailable).
 */
export function onAdminEvent(event, handler) {
  if (typeof handler !== 'function' || typeof api.on !== 'function') return () => {};
  const off = api.on(event, handler);
  return typeof off === 'function' ? off : () => {};
}
