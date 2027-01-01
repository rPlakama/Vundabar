// Vundabar — Web Shell entrypoint. Boots the theme before first paint, loads
// auth + branding + WASM in parallel (each non-fatal), mounts the adaptive
// shell + History router, starts the SSE bus / health probe and silently
// replays the offline progress ledger once online.

import { initTheme } from './core/theme.js';
import { initI18n } from './core/i18n.js';
import { api } from './core/api.js';
import {
  flushPreferences,
  onPreferencesSignOut,
  pullPreferences,
} from './core/preferences_sync.js';
import { loadWasm } from './core/wasm.js';
import { createRouter } from './core/router.js';
import { initShell } from './core/shell.js';
import { routes } from './core/space_registry.js';
import { safeNextPath } from './core/auth_form.js';

// Resolve + apply locale and dark/light/auto before anything awaits network work.
initI18n();
initTheme();

const AUTH_ROUTES = new Set(['/login', '/setup']);

let ledger = null;
let ledgerLoading = null;

/** Lazily import the offline ledger owned by web-auth; null if unavailable. */
async function getLedger() {
  if (ledger) return ledger;
  if (ledgerLoading) return ledgerLoading;
  ledgerLoading = (async () => {
    try {
      const mod = await import('./core/offline_ledger.js');
      ledger = mod && mod.ledger ? mod.ledger : null;
      return ledger;
    } catch {
      return null;
    } finally {
      ledgerLoading = null;
    }
  })();
  return ledgerLoading;
}

/** Replay queued offline progress silently (no toast spam, never throws). */
async function replayLedger() {
  if (api.getConnectionState() !== 'online') return;
  try {
    const store = await getLedger();
    if (!store || typeof store.replayProgress !== 'function') return;
    if (typeof store.pendingProgress === 'function') {
      const pending = await store.pendingProgress();
      if (!Array.isArray(pending) || pending.length === 0) return;
    }
    await store.replayProgress();
  } catch {
    /* silent: local-first resilience must never spam the user */
  }
}

async function boot() {
  // Auth status + branding (so the first view knows role/needs_setup/brand) and
  // the WASM module load in parallel; failures are non-fatal and never block.
  const results = await Promise.allSettled([
    api.refreshAuth(),
    api.getServerMeta(),
    loadWasm(),
  ]);
  // Errors are expected when booting offline: api marks connectivity offline
  // and starts the 5s health probe; the shell renders the calm Offline chip.
  for (const result of results) {
    if (result.status === 'rejected') {
      // Never let a boot failure surface as an uncaught page error.
      console.warn('[vundabar] boot step degraded:', result.reason && result.reason.message ? result.reason.message : result.reason);
    }
  }

  // Sync per-account preferences asynchronously once auth is confirmed.
  const accountIdOf = (state) =>
    state && state.authenticated && state.account && state.account.id !== null && state.account.id !== undefined
      ? String(state.account.id)
      : null;
  let lastAccountId = accountIdOf(api.getAuthState());
  if (lastAccountId !== null) {
    void pullPreferences();
  }
  api.on('auth:changed', (auth) => {
    const nextAccountId = accountIdOf(auth);
    if (nextAccountId === lastAccountId) return;
    const prevAccountId = lastAccountId;
    lastAccountId = nextAccountId;
    if (prevAccountId !== null && nextAccountId !== prevAccountId) {
      onPreferencesSignOut();
    }
    if (nextAccountId !== null) {
      void pullPreferences();
    }
  });

  const router = createRouter({ routes, api });
  const shell = initShell({ api, router });
  router.setShell(shell);

  // Live SSE bus + silent health probing (single EventSource; reconnects on
  // auth changes/connectivity). Scan/job HUD listeners are already attached.
  try {
    api.subscribeEvents();
  } catch (err) {
    console.warn('[vundabar] live events unavailable:', err && err.message ? err.message : err);
  }

  // Page lifecycle: always tear down the SSE stream when leaving the document
  // (bfcache / full navigation) so old pages never pin Chromium's per-origin
  // connection pool; re-arm on a persisted bfcache restore.
  window.addEventListener('pagehide', () => {
    try {
      api.stopEvents();
      api.stopHealthProbe?.();
    } catch {
      /* ignore */
    }
  });
  window.addEventListener('pageshow', (event) => {
    if (!event || !event.persisted) return;
    try {
      api.subscribeEvents();
      if (api.getConnectionState() === 'offline') api.startHealthProbe?.();
      api.refreshAuth?.().catch(() => {});
    } catch {
      /* ignore */
    }
  });

  // Connectivity transitions: replay the silent ledger queue and flush queued
  // preference patches on reconnect, and recover a boot-time offline session.
  window.addEventListener('online', () => {
    void flushPreferences();
  });
  api.on('connectivity', (state) => {
    if (state !== 'online') return;
    void replayLedger();
    void flushPreferences();
    const pathname = window.location.pathname || '/';
    if (AUTH_ROUTES.has(pathname) && !api.getAuthState().authenticated) {
      api
        .refreshAuth()
        .then((auth) => {
          if (!auth) return;
          if (auth.needs_setup) {
            if (window.location.pathname !== '/setup') router.navigate('/setup', { replace: true });
            return;
          }
          if (auth.authenticated && window.location.pathname === '/login') {
            const next = safeNextPath(new URLSearchParams(window.location.search).get('next'));
            router.navigate(next, { replace: true });
          }
        })
        .catch(() => {
          /* still offline; the health probe keeps retrying */
        });
    }
  });

  try {
    await router.start();
  } catch (err) {
    console.warn('[vundabar] router start failed:', err && err.message ? err.message : err);
  }
  // Replay any queued offline progress once the first view is up.
  void replayLedger();
}

boot().catch((err) => {
  console.warn('[vundabar] boot failed:', err && err.message ? err.message : err);
  try {
    // Last-resort visible fallback so a boot failure is never a blank page.
    const root = document.getElementById('view-root');
    const main = document.getElementById('main-content');
    if (main) main.removeAttribute('aria-busy');
    if (root && !root.childElementCount) {
      const wrap = document.createElement('div');
      wrap.className = 'page';
      const h1 = document.createElement('h1');
      h1.className = 'page-title';
      h1.textContent = 'Something went wrong';
      const p = document.createElement('p');
      p.className = 'page-subtitle';
      p.setAttribute('role', 'alert');
      p.textContent = 'The app could not start. Reload the page to try again.';
      wrap.append(h1, p);
      root.appendChild(wrap);
    }
  } catch {
    /* ignore */
  }
});
