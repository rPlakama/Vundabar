// Vundabar — core transport: typed JSON fetch, CSRF, auth state, meta/branding,
// SSE live events with exponential reconnect, silent health probe and offline
// connectivity state. Browser ESM, no dependencies, no inline/unsafe DOM.

import { CSRF_COOKIE, CSRF_HEADER, encodeSeg, errorMessage, isAdminAuth, toQuery } from './api_helpers.js';

export { CSRF_COOKIE, CSRF_HEADER, encodeSeg, errorMessage, isAdminAuth, toQuery };

const AUTH_PATH_PREFIX = '/api/v1/auth/';
const EVENTS_URL = '/api/v1/events';
const HEALTH_URL = '/api/v1/health';
const META_URL = '/api/v1/meta';
const STATUS_URL = '/api/v1/auth/status';
const ME_URL = '/api/v1/auth/me';
const HEALTH_INTERVAL_MS = 5000;
const HEALTH_TIMEOUT_MS = 3500;
const RECONNECT_DELAYS_MS = [1000, 2000, 4000, 8000, 15000];

const EVENT_MAP = {
  hello: 'server:hello',
  scan_progress: 'scan:progress',
  job_progress: 'job:progress',
  library_updated: 'library:updated',
  heartbeat: 'server:heartbeat',
};

/** Typed API failure normalized from the `{ error: { code, message, details } }` envelope. */
export class ApiError extends Error {
  constructor({ code = 'internal', message = 'Request failed', details = null, status = 0 } = {}) {
    super(message);
    this.name = 'ApiError';
    this.code = code;
    this.details = details === undefined ? null : details;
    this.status = status;
  }
}

/* ------------------------------------------------------------------ */
/* Tiny event bus                                                      */
/* ------------------------------------------------------------------ */
const listeners = new Map();

/** Subscribe to an api event; returns an unsubscribe function. */
export function on(event, handler) {
  if (typeof handler !== 'function') return () => {};
  let set = listeners.get(event);
  if (!set) {
    set = new Set();
    listeners.set(event, set);
  }
  set.add(handler);
  return () => {
    const current = listeners.get(event);
    if (current) current.delete(handler);
  };
}

/** Emit an api event. A failing handler never breaks the bus or other handlers. */
export function emit(event, payload) {
  const set = listeners.get(event);
  if (!set || set.size === 0) return;
  for (const handler of Array.from(set)) {
    try {
      handler(payload);
    } catch (err) {
      // Keep the bus resilient; never surface as an uncaught page error.
      console.warn('[vundabar] event handler failed:', event, err);
    }
  }
}

/* ------------------------------------------------------------------ */
/* Helpers                                                             */
/* ------------------------------------------------------------------ */
export function readCookie(name) {
  try {
    if (typeof document === 'undefined' || !document.cookie) return null;
    for (const part of document.cookie.split(';')) {
      const trimmed = part.trim();
      if (!trimmed.startsWith(`${name}=`)) continue;
      const raw = trimmed.slice(name.length + 1);
      try {
        return decodeURIComponent(raw);
      } catch {
        return raw;
      }
    }
  } catch {
    /* cookie access can throw in sandboxed contexts */
  }
  return null;
}

function isAuthPath(path) {
  return String(path).startsWith(AUTH_PATH_PREFIX);
}

function isRawBody(body) {
  return (
    (typeof FormData !== 'undefined' && body instanceof FormData) ||
    (typeof Blob !== 'undefined' && body instanceof Blob) ||
    (typeof URLSearchParams !== 'undefined' && body instanceof URLSearchParams) ||
    body instanceof ArrayBuffer ||
    ArrayBuffer.isView(body)
  );
}

function hasHeader(headers, name) {
  const lower = name.toLowerCase();
  return Object.keys(headers).some((key) => key.toLowerCase() === lower);
}

function codeForStatus(status) {
  switch (status) {
    case 400:
      return 'bad_request';
    case 401:
      return 'unauthorized';
    case 403:
      return 'forbidden';
    case 404:
      return 'not_found';
    case 405:
      return 'method_not_allowed';
    case 409:
      return 'conflict';
    case 413:
      return 'payload_too_large';
    case 422:
      return 'validation_failed';
    case 428:
      return 'setup_required';
    case 429:
      return 'rate_limited';
    case 502:
      return 'upstream_error';
    case 503:
      return 'service_unavailable';
    default:
      return 'internal';
  }
}

/* ------------------------------------------------------------------ */
/* Auth state                                                          */
/* ------------------------------------------------------------------ */
function emptyAuthState() {
  return {
    authenticated: false,
    needs_setup: false,
    account: null,
    role: null,
    scopes: [],
    csrf_token: null,
  };
}

let authState = emptyAuthState();
let authSignature = '';
let expiredNotified = false;

function signatureOf(state) {
  return JSON.stringify([
    state.authenticated,
    state.needs_setup,
    state.account ? state.account.id : null,
    state.account ? state.account.role : null,
    state.account ? state.account.username : null,
    state.role,
    state.scopes,
    state.csrf_token,
  ]);
}

function buildAuthState(patch = {}) {
  const base = authState;
  const has = (key) => Object.prototype.hasOwnProperty.call(patch, key);
  let account = has('account') ? (patch.account ? { ...patch.account } : null) : base.account;
  let authenticated;
  if (has('authenticated')) authenticated = Boolean(patch.authenticated);
  else if (has('account')) authenticated = Boolean(account);
  else authenticated = base.authenticated;

  const needsSetup = has('needs_setup') ? Boolean(patch.needs_setup) : base.needs_setup;
  if (!authenticated) {
    return {
      authenticated: false,
      needs_setup: needsSetup,
      account: null,
      role: null,
      scopes: [],
      csrf_token: null,
    };
  }
  if (!account) account = base.account;
  const role = has('role') && patch.role ? patch.role : (account && account.role) || (has('role') ? null : base.role);
  const scopes = has('scopes') && Array.isArray(patch.scopes) ? [...patch.scopes] : [...base.scopes];
  const csrf = has('csrf_token') ? (patch.csrf_token ?? null) : base.csrf_token;
  return { authenticated: true, needs_setup: false, account, role, scopes, csrf_token: csrf };
}

function commitAuth(next) {
  const signature = signatureOf(next);
  if (signature === authSignature) {
    authState = next;
    return false;
  }
  authState = next;
  authSignature = signature;
  if (next.authenticated) expiredNotified = false;
  emit('auth:changed', getAuthState());
  return true;
}

/** Current auth state snapshot (`{ authenticated, needs_setup, account, role, scopes, csrf_token }`). */
export function getAuthState() {
  return {
    ...authState,
    account: authState.account ? { ...authState.account } : null,
    scopes: [...authState.scopes],
  };
}

/** Replace/merge auth state from a login/setup response and notify listeners. */
export function setAuthState(state = {}) {
  return commitAuth(buildAuthState(state || {}));
}

/** Forget the local auth state (logout / expired session). */
export function clearAuthState() {
  commitAuth(emptyAuthState());
}

export function csrfToken() {
  return readCookie(CSRF_COOKIE) || authState.csrf_token || null;
}

function currentCsrf() {
  return csrfToken();
}

/* ------------------------------------------------------------------ */
/* Connectivity + silent health probe                                  */
/* ------------------------------------------------------------------ */
let connectionState = 'online';
let sseDesired = false;
let sseSource = null;
let sseAuthBound = false;
let reconnectTimer = 0;
let reconnectAttempt = 0;
let healthTimer = 0;
let healthAbort = null;
let healthInFlight = false;

/** 'online' | 'offline' — driven by SSE liveness + the health probe. */
export function getConnectionState() {
  return connectionState;
}

function clearReconnectTimer() {
  if (reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = 0;
  }
}

function stopSseSource() {
  if (sseSource) {
    const source = sseSource;
    sseSource = null;
    try {
      source.close();
    } catch {
      /* ignore */
    }
  }
}

/** Drop the SSE stream and pending reconnect (auth lost / teardown). */
export function stopEvents() {
  sseDesired = false;
  clearReconnectTimer();
  reconnectAttempt = 0;
  stopSseSource();
}

/** Stop polling `/api/v1/health` and abort an in-flight probe. */
export function stopHealthProbe() {
  if (healthTimer) {
    clearInterval(healthTimer);
    healthTimer = 0;
  }
  if (healthAbort) {
    const ctrl = healthAbort;
    healthAbort = null;
    try {
      ctrl.abort();
    } catch {
      /* ignore */
    }
  }
  healthInFlight = false;
}

function markOffline() {
  if (connectionState === 'offline') return;
  connectionState = 'offline';
  emit('connectivity', 'offline');
  startHealthProbe();
}

function markOnline() {
  const wasOffline = connectionState !== 'online';
  connectionState = 'online';
  stopHealthProbe();
  clearReconnectTimer();
  reconnectAttempt = 0;
  if (wasOffline) emit('connectivity', 'online');
  if (sseDesired && authState.authenticated && !sseSource) connectSse();
}

/**
 * Poll `GET /api/v1/health` every 5s (3.5s timeout) while offline. The first
 * healthy response flips connectivity online, emits `connectivity`, reconnects
 * SSE with a fresh EventSource and stops the probe. Idempotent.
 */
async function probeHealthOnce() {
  if (healthInFlight || connectionState !== 'offline') return;
  healthInFlight = true;
  const ctrl = new AbortController();
  healthAbort = ctrl;
  const timeout = setTimeout(() => {
    try {
      ctrl.abort();
    } catch {
      /* ignore */
    }
  }, HEALTH_TIMEOUT_MS);
  try {
    const res = await fetch(HEALTH_URL, {
      method: 'GET',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: { Accept: 'application/json' },
      signal: ctrl.signal,
    });
    if (res.ok) markOnline();
  } catch {
    /* still offline; next interval retries */
  } finally {
    clearTimeout(timeout);
    if (healthAbort === ctrl) healthAbort = null;
    healthInFlight = false;
  }
}

export function startHealthProbe() {
  if (healthTimer) return;
  void probeHealthOnce();
  healthTimer = setInterval(() => {
    if (connectionState === 'offline') void probeHealthOnce();
  }, HEALTH_INTERVAL_MS);
}

function scheduleReconnect() {
  if (!sseDesired || reconnectTimer || !authState.authenticated) return;
  const delay = RECONNECT_DELAYS_MS[Math.min(reconnectAttempt, RECONNECT_DELAYS_MS.length - 1)];
  reconnectAttempt += 1;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = 0;
    if (sseDesired && authState.authenticated && !sseSource) connectSse();
  }, delay);
}

async function revalidateSession() {
  try {
    const status = await request('GET', STATUS_URL);
    if (status && status.needs_setup) {
      commitAuth({ authenticated: false, needs_setup: true, account: null, role: null, scopes: [], csrf_token: null });
      return;
    }
    if (status && !status.authenticated && authState.authenticated) {
      commitAuth({ authenticated: false, needs_setup: false, account: null, role: null, scopes: [], csrf_token: null });
      emit('auth:expired', { reason: 'session' });
    }
  } catch {
    /* network failure already marks offline / starts the health probe */
  }
}

function handleSseMessage(event) {
  let payload;
  try {
    payload = JSON.parse(event.data);
  } catch {
    return;
  }
  if (!payload || typeof payload !== 'object') return;
  const mapped = EVENT_MAP[payload.type];
  if (mapped) emit(mapped, payload);
}

function handleSseError(source) {
  if (sseSource !== source) return;
  let httpFailure = false;
  try {
    // EventSource.CLOSED (2) => HTTP-level failure (401/403/5xx), no auto-retry.
    httpFailure = source.readyState === 2;
  } catch {
    httpFailure = false;
  }
  stopSseSource();
  if (httpFailure) {
    // Server answered but rejected the stream: re-check session, retry w/ backoff.
    void revalidateSession();
    scheduleReconnect();
    return;
  }
  markOffline();
  scheduleReconnect();
}

function connectSse() {
  if (!sseDesired || !authState.authenticated || sseSource) return;
  let source;
  try {
    source = new EventSource(EVENTS_URL, { withCredentials: true });
  } catch {
    scheduleReconnect();
    return;
  }
  sseSource = source;
  source.onopen = () => {
    if (sseSource !== source) return;
    reconnectAttempt = 0;
    markOnline();
  };
  source.onmessage = handleSseMessage;
  source.onerror = () => handleSseError(source);
}

/**
 * Start the single SSE subscription (`/api/v1/events`). Idempotent. When
 * unauthenticated it waits for `auth:changed` instead of opening a 401 stream.
 * Returns a stop function.
 */
export function subscribeEvents() {
  sseDesired = true;
  if (!sseAuthBound) {
    sseAuthBound = true;
    on('auth:changed', (state) => {
      if (state && state.authenticated) {
        if (!sseSource && !reconnectTimer) connectSse();
      } else {
        clearReconnectTimer();
        reconnectAttempt = 0;
        stopSseSource();
      }
    });
    // Browser connectivity signals: CDP/OS offline fires `offline` even while
    // an open SSE socket is still idling (no error until the next heartbeat),
    // so mark offline immediately, close SSE and let the health probe confirm.
    if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
      window.addEventListener('offline', () => {
        if (!sseDesired) return;
        stopSseSource();
        markOffline();
      });
      window.addEventListener('online', () => {
        if (!sseDesired) return;
        if (connectionState === 'offline') {
          if (healthTimer) void probeHealthOnce();
          else startHealthProbe();
        }
      });
    }
  }
  if (authState.authenticated) connectSse();
  return () => {
    stopEvents();
  };
}

/* ------------------------------------------------------------------ */
/* Request core                                                        */
/* ------------------------------------------------------------------ */
function handleUnauthorized() {
  if (expiredNotified) return;
  expiredNotified = true;
  emit('auth:expired', { reason: 'unauthorized' });
}

/**
 * Low-level JSON request. Serializes object bodies, injects `X-CSRF-Token` on
 * non-GET/HEAD, normalizes errors to `ApiError`, returns `null` for 204/empty.
 */
export async function request(method, path, { body, signal, headers, skipOfflineMark = false } = {}) {
  const upper = String(method || 'GET').toUpperCase();
  const url = String(path);
  const finalHeaders = { Accept: 'application/json', ...(headers || {}) };
  let payload;
  const hasBody = body !== undefined && body !== null;
  if (hasBody) {
    if (isRawBody(body)) {
      payload = body;
    } else {
      payload = JSON.stringify(body);
      if (!hasHeader(finalHeaders, 'content-type')) finalHeaders['Content-Type'] = 'application/json';
    }
  }
  if (upper !== 'GET' && upper !== 'HEAD') {
    const token = currentCsrf();
    if (token && !hasHeader(finalHeaders, CSRF_HEADER)) finalHeaders[CSRF_HEADER] = token;
  }

  let res;
  try {
    res = await fetch(url, {
      method: upper,
      credentials: 'same-origin',
      headers: finalHeaders,
      body: payload,
      signal,
    });
  } catch (err) {
    if (err && err.name === 'AbortError') {
      throw new ApiError({ code: 'aborted', message: 'Request was cancelled', status: 0 });
    }
    if (!skipOfflineMark) markOffline();
    throw new ApiError({ code: 'network_error', message: 'Network request failed. Check your connection.', status: 0 });
  }

  if (res.status === 204 || res.status === 205) return null;

  let text = '';
  try {
    text = await res.text();
  } catch {
    text = '';
  }
  let data;
  let parsed = false;
  if (text) {
    try {
      data = JSON.parse(text);
      parsed = true;
    } catch {
      parsed = false;
    }
  }

  if (!res.ok) {
    let code = codeForStatus(res.status);
    let message = res.statusText || `Request failed (${res.status})`;
    let details = null;
    if (parsed && data && typeof data === 'object' && data.error && typeof data.error === 'object') {
      code = typeof data.error.code === 'string' && data.error.code ? data.error.code : code;
      message = typeof data.error.message === 'string' && data.error.message ? data.error.message : message;
      details = data.error.details ?? null;
    } else if (parsed && data && typeof data === 'object' && typeof data.message === 'string') {
      message = data.message;
    } else if (text && !parsed && text.length <= 300) {
      message = text.trim() || message;
    }
    if (res.status === 401 && !isAuthPath(url)) handleUnauthorized();
    throw new ApiError({ code, message, details, status: res.status });
  }

  // Branding/settings mutations may change the shell brand: invalidate cached meta.
  if (upper !== 'GET' && upper !== 'HEAD' && /^\/api\/v1\/admin\/settings(?:\?|$)/.test(url)) {
    metaCache = null;
  }

  if (!parsed) return text || null;
  return data;
}

/* ------------------------------------------------------------------ */
/* Verb helpers                                                        */
/* ------------------------------------------------------------------ */
export function get(path, options = {}) {
  return request('GET', path, options);
}

export function post(path, body, options = {}) {
  return request('POST', path, { ...options, body });
}

export function put(path, body, options = {}) {
  return request('PUT', path, { ...options, body });
}

export function patch(path, body, options = {}) {
  return request('PATCH', path, { ...options, body });
}

export function del(path, options = {}) {
  return request('DELETE', path, options);
}

/* ------------------------------------------------------------------ */
/* Auth refresh + meta/branding                                        */
/* ------------------------------------------------------------------ */
/**
 * Fetch `/api/v1/auth/status` (+ `/auth/me` when authenticated), update the
 * cached auth state and emit `auth:changed` on any change.
 */
export async function refreshAuth() {
  const status = await request('GET', STATUS_URL, { skipOfflineMark: true });
  if (status && status.needs_setup) {
    commitAuth({ authenticated: false, needs_setup: true, account: null, role: null, scopes: [], csrf_token: null });
    return getAuthState();
  }
  if (status && status.authenticated) {
    let me = null;
    try {
      me = await request('GET', ME_URL, { skipOfflineMark: true });
    } catch (err) {
      if (!(err instanceof ApiError) || err.status !== 401) throw err;
      me = null;
    }
    if (me && me.account) {
      commitAuth({
        authenticated: true,
        needs_setup: false,
        account: me.account,
        role: me.account.role || status.role || null,
        scopes: Array.isArray(me.scopes) ? me.scopes : (Array.isArray(status.scopes) ? status.scopes : []),
        csrf_token: me.csrf_token || status.csrf_token || null,
      });
      return getAuthState();
    }
    commitAuth({ authenticated: false, needs_setup: false, account: null, role: null, scopes: [], csrf_token: null });
    return getAuthState();
  }
  commitAuth({ authenticated: false, needs_setup: Boolean(status && status.needs_setup), account: null, role: null, scopes: [], csrf_token: null });
  return getAuthState();
}

let metaCache = null;
let brandingCache = null;

function defaultBranding() {
  return { title: 'Vundabar', tagline: 'Watch, Read & Listen', accent: null };
}

/** Cached `/api/v1/meta` (server identity + branding). Pass `{ force: true }` to refetch. */
export async function getServerMeta({ force = false } = {}) {
  if (metaCache && !force) return metaCache;
  const meta = await request('GET', META_URL);
  if (meta && typeof meta === 'object') {
    metaCache = meta;
    if (meta.branding && typeof meta.branding === 'object') {
      brandingCache = {
        title: String(meta.branding.title || 'Vundabar'),
        tagline: String(meta.branding.tagline || ''),
        accent: meta.branding.accent ?? null,
      };
    }
    emit('meta:changed', meta);
  }
  return meta;
}

/** Cached branding (`{ title, tagline, accent }`) with sensible defaults. */
export function getBranding() {
  return brandingCache ? { ...brandingCache } : defaultBranding();
}

/** Public liveness/identity probe (`GET /api/v1/health`). */
export function getHealth(options = {}) {
  return request('GET', HEALTH_URL, options);
}

/* ------------------------------------------------------------------ */
/* Progress beacons                                                    */
/* ------------------------------------------------------------------ */
function fallbackBeacon(url, body, token) {
  try {
    if (typeof navigator === 'undefined' || typeof navigator.sendBeacon !== 'function') return false;
    const separator = url.includes('?') ? '&' : '?';
    const target = token ? `${url}${separator}csrf=${encodeURIComponent(token)}` : url;
    return navigator.sendBeacon(target, new Blob([body], { type: 'application/json' }));
  } catch {
    return false;
  }
}

/**
 * Fire-and-forget JSON progress beacon. Uses `fetch(..., { keepalive: true })`
 * with the CSRF header (server requires the header; a query token is only a
 * last-resort beacon fallback). Never throws; resolves to a boolean.
 */
export function sendBeacon(path, payload) {
  const url = String(path);
  let body;
  try {
    body = JSON.stringify(payload ?? {});
  } catch {
    body = '{}';
  }
  const token = currentCsrf();
  const headers = { 'Content-Type': 'application/json' };
  if (token) headers[CSRF_HEADER] = token;
  let pending;
  try {
    pending = fetch(url, {
      method: 'POST',
      credentials: 'same-origin',
      keepalive: true,
      headers,
      body,
    });
  } catch {
    return Promise.resolve(fallbackBeacon(url, body, token));
  }
  return Promise.resolve(pending)
    .then((res) => Boolean(res && res.ok))
    .catch(() => fallbackBeacon(url, body, token));
}

/* ------------------------------------------------------------------ */
/* Shared collections CRUD (`/api/v1/collections`)                     */
/* ------------------------------------------------------------------ */
const COLLECTIONS_URL = '/api/v1/collections';

/** `GET /api/v1/collections?space=...` → CollectionDto[]. */
export function listCollections(space = 'watch') {
  return get(`${COLLECTIONS_URL}${toQuery({ space })}`);
}

/** `POST /api/v1/collections` `{space, name}` → CollectionDto. */
export function createCollection(name, space = 'watch') {
  return post(COLLECTIONS_URL, { space, name });
}

/** `GET /api/v1/collections/:id` → CollectionDetailDto `{collection, entries}`. */
export function getCollection(collectionId) {
  return get(`${COLLECTIONS_URL}/${encodeSeg(collectionId)}`);
}

/** `DELETE /api/v1/collections/:id` → `{ok:true}`. */
export function deleteCollection(collectionId) {
  return del(`${COLLECTIONS_URL}/${encodeSeg(collectionId)}`);
}

/** `POST /api/v1/collections/:id/items` `{space, entry_id}` → `{ok:true}`. */
export function addToCollection(collectionId, entryId, space = 'watch') {
  return post(`${COLLECTIONS_URL}/${encodeSeg(collectionId)}/items`, {
    space,
    entry_id: Number(entryId),
  });
}

/** `DELETE /api/v1/collections/:id/items/:entryId` → `{ok:true}`. */
export function removeFromCollection(collectionId, entryId) {
  return del(`${COLLECTIONS_URL}/${encodeSeg(collectionId)}/items/${encodeSeg(entryId)}`);
}

/* ------------------------------------------------------------------ */
/* Public api object (same functions; convenient for `import { api }`)  */
/* ------------------------------------------------------------------ */
export const api = {
  get,
  post,
  put,
  patch,
  del,
  request,
  sendBeacon,
  refreshAuth,
  getAuthState,
  setAuthState,
  clearAuthState,
  getServerMeta,
  getBranding,
  getHealth,
  subscribeEvents,
  stopEvents,
  on,
  emit,
  getConnectionState,
  startHealthProbe,
  stopHealthProbe,
};

export default api;
