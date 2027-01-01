// Vundabar — History API SPA router (web-contract §3): route matching with
// :params, redirect + auth/admin guards, per-view disposers, immersive/chrome
// toggling, scroll save/restore (incl. leaving immersive), error boundary with
// Retry, and link interception. Renders every view into #view-root.

import { errorState, closeOpenDialogs, closeOpenMenu } from './components.js';
import { SPACES, activeSpaceForPath } from './space_registry.js';

const HASH_ONLY = /^#/;

function normalizePath(pathname) {
  let value = String(pathname || '/');
  const cut = value.search(/[?#]/);
  if (cut >= 0) value = value.slice(0, cut);
  if (!value.startsWith('/')) value = `/${value}`;
  if (value.length > 1) value = value.replace(/\/+$/, '');
  return value || '/';
}

function compileRoute(route) {
  if (!route || typeof route.path !== 'string') return null;
  const path = route.path === '*' ? '*' : normalizePath(route.path);
  if (path === '*') return { ...route, path, keys: [], regex: null };
  const keys = [];
  const pattern = path
    .split('/')
    .map((segment) => {
      if (segment.startsWith(':')) {
        keys.push(segment.slice(1));
        return '([^/]+)';
      }
      return segment.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    })
    .join('/');
  return { ...route, path, keys, regex: new RegExp(`^${pattern}$`) };
}

function safeDecode(value) {
  try {
    return decodeURIComponent(value);
  } catch {
    return null;
  }
}

function warn(label, err) {
  console.warn(`[vundabar] ${label}:`, err && err.message ? err.message : err);
}

function scrollToY(y) {
  try {
    window.scrollTo({ top: Math.max(0, y || 0), left: 0, behavior: 'instant' });
  } catch {
    try {
      window.scrollTo(0, Math.max(0, y || 0));
    } catch {
      /* ignore */
    }
  }
}

/**
 * Restore a saved scroll offset after a popstate. Views may mount before their
 * async data/cards arrive, so the document can still be too short for the
 * target; re-apply briefly until the content is tall enough (or the user takes
 * over scrolling). Gives up after ~2.5s.
 */
function restoreScrollWhenReady(y) {
  const target = Math.max(0, Number(y) || 0);
  if (target <= 0) {
    scrollToY(0);
    return;
  }
  let tries = 0;
  let cancelled = false;
  let firstReachedAt = 0;
  const stop = () => {
    cancelled = true;
    window.removeEventListener('wheel', onUser);
    window.removeEventListener('touchstart', onUser);
    window.removeEventListener('keydown', onUserKey);
  };
  const onUser = () => stop();
  const onUserKey = (event) => {
    if (event && ['PageDown', 'PageUp', 'ArrowDown', 'ArrowUp', 'Home', 'End', ' '].includes(event.key)) stop();
  };
  window.addEventListener('wheel', onUser, { passive: true });
  window.addEventListener('touchstart', onUser, { passive: true });
  window.addEventListener('keydown', onUserKey);
  const apply = () => {
    if (cancelled) return;
    let max = 0;
    try {
      max = Math.max(0, document.documentElement.scrollHeight - window.innerHeight);
    } catch {
      max = 0;
    }
    const want = Math.min(target, max);
    if (Math.abs((window.scrollY || 0) - want) > 1) scrollToY(want);
    tries += 1;
    // Views often mount a skeleton/page header first and re-render async data
    // afterwards (which can clamp the scroll position when the document shrinks);
    // keep re-applying for a short settle window once the target is reachable.
    if (want >= target && firstReachedAt === 0) firstReachedAt = Date.now();
    const settled = firstReachedAt > 0 && Date.now() - firstReachedAt >= 1100;
    if (settled || tries >= 46) {
      stop();
      return;
    }
    setTimeout(apply, 80);
  };
  apply();
}

export function isImmersivePath(pathname) {
  return /^\/(watch\/play|read\/open)\/[^/]+$/.test(pathname) || pathname === '/listen/now' || /^\/listen\/now\/[^/]+$/.test(pathname);
}

const MAX_CACHED_VIEWS = 8;
const CACHEABLE_TAB_RE = new RegExp(`^\\/(${SPACES.map((s) => s.id).join('|')})\\/(home|libraries|collections|playlists|likes|history|ao3|translations|library\\/[^/]+)$`);

function isCacheableTabRoute(route, pathname) {
  if (!route || route.immersive || route.public || route.admin || route.path === '*') return false;
  return CACHEABLE_TAB_RE.test(pathname);
}

/**
 * Create the SPA router. Call `setShell(shell)` then `start()`.
 * Returns `{ start, stop, navigate, replace, goBack, rerender, setShell, getCurrent }`.
 */
export function createRouter({ routes = [], api, shell = null, onRoute = null } = {}) {
  const compiled = (Array.isArray(routes) ? routes : []).map(compileRoute).filter(Boolean);
  const fallbackRoute = compiled.find((route) => route.path === '*') || null;
  const exactRoutes = compiled.filter((route) => route.path !== '*');

  let currentShell = shell;
  let started = false;
  let current = null;
  let currentCtx = null;
  let currentKey = '';
  let currentTitle = null;
  let brandTitle = 'Vundabar';
  let disposers = [];
  let historyIndex = 0;
  let chain = Promise.resolve();
  let rerenderScrollY = 0;
  let unsubscribeFns = [];
  const scrollPositions = new Map();
  const viewCache = new Map();

  function disposeList(list) {
    for (const fn of list) {
      try {
        fn();
      } catch (err) {
        warn('view disposer failed', err);
      }
    }
  }

  function clearViewCache() {
    for (const entry of viewCache.values()) {
      disposeList(entry.disposers);
    }
    viewCache.clear();
    scrollPositions.clear();
  }

  function stashActiveView(root) {
    if (!root || !current || !currentKey) return false;
    if (!isCacheableTabRoute(current, normalizePath(currentKey))) return false;
    if (!root.childNodes.length || root.querySelector('.error-state') || root.querySelector('.route-loading')) {
      return false;
    }
    const existing = viewCache.get(currentKey);
    if (existing) {
      disposeList(existing.disposers);
      viewCache.delete(currentKey);
    }
    while (viewCache.size >= MAX_CACHED_VIEWS) {
      const oldestKey = viewCache.keys().next().value;
      const oldest = viewCache.get(oldestKey);
      viewCache.delete(oldestKey);
      if (oldest) disposeList(oldest.disposers);
    }
    const fragment = document.createDocumentFragment();
    while (root.firstChild) fragment.appendChild(root.firstChild);
    viewCache.set(currentKey, {
      key: currentKey,
      route: current,
      ctx: currentCtx,
      title: currentTitle,
      disposers,
      fragment,
      scrollY: window.scrollY || window.pageYOffset || 0,
    });
    disposers = [];
    return true;
  }

  function refreshEls() {
    return {
      appShell: document.getElementById('app-shell'),
      root: document.getElementById('view-root'),
      main: document.getElementById('main-content'),
    };
  }

  function applyBrand() {
    try {
      const branding = api && typeof api.getBranding === 'function' ? api.getBranding() : null;
      const title = branding && branding.title ? String(branding.title) : 'Vundabar';
      brandTitle = title || 'Vundabar';
    } catch {
      brandTitle = 'Vundabar';
    }
    applyTitle();
  }

  function applyTitle() {
    document.title = currentTitle ? `${currentTitle} · ${brandTitle}` : brandTitle;
  }

  function setImmersive(flag) {
    const { appShell } = refreshEls();
    if (appShell) appShell.dataset.immersive = flag ? 'true' : 'false';
  }

  function saveScroll(key) {
    if (!key) return;
    try {
      scrollPositions.delete(key);
      if (scrollPositions.size >= 64) {
        const oldest = scrollPositions.keys().next().value;
        if (oldest !== undefined) scrollPositions.delete(oldest);
      }
      scrollPositions.set(key, window.scrollY || window.pageYOffset || 0);
    } catch {
      /* ignore */
    }
  }

  function runDisposers() {
    const pending = disposers;
    disposers = [];
    for (const fn of pending) {
      try {
        fn();
      } catch (err) {
        warn('view disposer failed', err);
      }
    }
  }

  function matchRoute(pathname) {
    for (const route of exactRoutes) {
      if (route.path === '/') {
        if (pathname === '/') return { route, params: {} };
        continue;
      }
      if (!route.regex) continue;
      const match = route.regex.exec(pathname);
      if (!match) continue;
      const params = {};
      let valid = true;
      route.keys.forEach((key, index) => {
        const decoded = safeDecode(match[index + 1]);
        if (decoded === null) {
          valid = false;
          return;
        }
        params[key] = decoded;
      });
      if (valid) return { route, params };
    }
    if (fallbackRoute) return { route: fallbackRoute, params: {} };
    return null;
  }

  function replaceUrl(target) {
    try {
      const url = new URL(target, window.location.origin);
      const next = url.pathname + url.search + url.hash;
      window.history.replaceState({ ...(window.history.state || {}), __vndIdx: historyIndex }, '', next);
      return true;
    } catch {
      return false;
    }
  }

  function detailForError(err) {
    const isApi = Boolean(err && err.name === 'ApiError');
    if (isApi && err.status === 404) {
      return { title: 'Not found', message: err.message || 'This page could not be found.' };
    }
    if (isApi) return { title: 'Something went wrong', message: err.message || 'Please try again.' };
    return { title: 'Something went wrong', message: 'This page could not be loaded. Please try again.' };
  }

  function focusMainIfLost(main) {
    try {
      const active = document.activeElement;
      const lost = !active || active === document.body || active === document.documentElement || !active.isConnected;
      if (!lost || !main) return;
      main.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  function renderError(err, { key, route, mode, redirects = 0 }) {
    warn('route error', err);
    closeOpenMenu();
    closeOpenDialogs();
    runDisposers();
    const { root, main } = refreshEls();
    const detail = detailForError(err);
    const immersive = Boolean(route && route.immersive) || isImmersivePath(normalizePath(window.location.pathname));
    setImmersive(immersive);
    const node = errorState({
      title: detail.title,
      message: detail.message,
      retry: () => rerender(),
      level: 1,
    });
    const wrap = document.createElement('div');
    wrap.className = 'page route-error';
    wrap.appendChild(node);
    if (root) {
      root.replaceChildren(wrap);
      root.removeAttribute('aria-busy');
    }
    current = route || null;
    currentCtx = null;
    currentKey = key || (normalizePath(window.location.pathname) + (window.location.search || ''));
    currentTitle = detail.title;
    applyTitle();
    try {
      if (currentShell && typeof currentShell.refresh === 'function') currentShell.refresh();
    } catch (e) {
      warn('shell refresh failed', e);
    }
    if (mode !== 'initial') focusMainIfLost(main);
    if (typeof onRoute === 'function') {
      try {
        onRoute(null, err);
      } catch (e) {
        warn('onRoute callback failed', e);
      }
    }
    return false;
  }

  async function renderOnce(opts = {}) {
    const mode = opts.mode || 'push';
    const redirects = opts.redirects || 0;
    const { root, main } = refreshEls();
    if (!root) return;

    const pathname = normalizePath(window.location.pathname);
    const search = window.location.search || '';
    const key = pathname + search;
    const fullPath = window.location.pathname + search;
    const query = new URLSearchParams(search);
    const matched = matchRoute(pathname);

    if (!matched) {
      renderError(new Error('No matching route'), { key, route: null, mode, redirects });
      return;
    }
    let route = matched.route;
    const params = matched.params || {};

    // --- Redirects (static or auth-aware function) ---
    if (route.redirect) {
      if (redirects >= 6) {
        renderError(new Error('Too many redirects'), { key, route: null, mode, redirects });
        return;
      }
      let target = null;
      try {
        target = typeof route.redirect === 'function'
          ? route.redirect({ auth: api.getAuthState(), path: fullPath, pathname, query, params, api })
          : route.redirect;
      } catch (err) {
        renderError(err, { key, route, mode, redirects });
        return;
      }
      if (!target || typeof target !== 'string') {
        renderError(new Error('Invalid redirect'), { key, route, mode, redirects });
        return;
      }
      if (!replaceUrl(target)) {
        renderError(new Error('Invalid redirect target'), { key, route, mode, redirects });
        return;
      }
      return renderOnce({ ...opts, mode: 'replace', redirects: redirects + 1 });
    }

    // --- Auth + role guards ---
    const auth = api.getAuthState();
    const guardRedirect = (target) => {
      if (redirects >= 8) {
        renderError(new Error('Too many redirects'), { key, route: null, mode, redirects });
        return true;
      }
      if (!replaceUrl(target)) {
        renderError(new Error('Invalid redirect target'), { key, route, mode, redirects });
        return true;
      }
      enqueueRender({ mode: 'replace', redirects: redirects + 1 });
      return true;
    };

    if (auth.needs_setup && pathname !== '/setup') {
      if (guardRedirect('/setup')) return;
    }
    if (!auth.needs_setup && pathname === '/setup') {
      if (guardRedirect(auth.authenticated ? '/watch/home' : '/login')) return;
    }
    if (!api.getAuthState().needs_setup) {
      if (route.admin) {
        if (!auth.authenticated) {
          if (guardRedirect(`/login?next=${encodeURIComponent(fullPath)}`)) return;
        } else if (auth.role !== 'admin') {
          if (guardRedirect('/watch/home')) return;
        }
      } else if (!route.public && !auth.authenticated) {
        if (guardRedirect(`/login?next=${encodeURIComponent(fullPath)}`)) return;
      }
    }

    // --- Tear down or stash previous view ---
    if (mode === 'rerender') {
      rerenderScrollY = window.scrollY || window.pageYOffset || 0;
      const cached = viewCache.get(key);
      if (cached) {
        disposeList(cached.disposers);
        viewCache.delete(key);
      }
    }
    closeOpenMenu();
    closeOpenDialogs();
    const stashed = mode !== 'rerender' && currentKey !== key && stashActiveView(root);
    if (!stashed) runDisposers();

    const immersive = Boolean(route.immersive);
    setImmersive(immersive);

    // --- Fast path: restore cached tab DOM instantaneously ---
    if (mode !== 'rerender' && viewCache.has(key)) {
      const entry = viewCache.get(key);
      viewCache.delete(key);
      current = entry.route;
      currentCtx = entry.ctx;
      currentTitle = entry.title;
      disposers = entry.disposers;
      currentKey = key;
      root.removeAttribute('aria-busy');
      root.replaceChildren(entry.fragment);
      applyTitle();
      try {
        if (currentShell && typeof currentShell.refresh === 'function') currentShell.refresh();
      } catch (err) {
        warn('shell refresh failed', err);
      }
      const targetY = mode === 'pop' ? (scrollPositions.get(key) ?? entry.scrollY) : entry.scrollY;
      scrollToY(targetY || 0);
      if (mode !== 'initial') focusMainIfLost(main);
      if (typeof onRoute === 'function') {
        try {
          onRoute(currentCtx, null);
        } catch (err) {
          warn('onRoute callback failed', err);
        }
      }
      return;
    }

    current = route;
    currentCtx = null;
    currentTitle = null;
    applyTitle();
    root.replaceChildren();
    root.setAttribute('aria-busy', 'true');

    // Slim loading placeholder while the view module + first render resolve.
    const loading = document.createElement('div');
    loading.className = 'route-loading';
    loading.setAttribute('role', 'status');
    loading.textContent = 'Loading…';
    root.appendChild(loading);

    let mountFn;
    try {
      if (typeof route.load !== 'function') throw new Error('Route has no loader');
      mountFn = await route.load();
    } catch (err) {
      renderError(err, { key, route, mode, redirects });
      return;
    }
    if (typeof mountFn !== 'function') {
      renderError(new Error('View module did not export a mount function'), { key, route, mode, redirects });
      return;
    }

    root.replaceChildren();
    currentKey = key;

    const ctx = {
      path: fullPath,
      pathname,
      params: { ...params },
      query,
      space: route.space || activeSpaceForPath(pathname) || null,
      navigate: (to, options) => navigate(to, options),
      goBack: (fallback = '/watch/home') => goBack(fallback),
      onDispose: (fn) => {
        if (typeof fn === 'function') disposers.push(fn);
      },
      setTitle: (title) => {
        currentTitle = title === undefined || title === null || title === '' ? null : String(title);
        applyTitle();
      },
      rerender: () => rerender(),
      refreshShell: () => {
        try {
          if (currentShell && typeof currentShell.refresh === 'function') currentShell.refresh();
        } catch (err) {
          warn('shell refresh failed', err);
        }
      },
      auth: api.getAuthState(),
      api,
    };
    currentCtx = ctx;

    let cleanup = null;
    let mountError = null;
    try {
      cleanup = await mountFn(root, ctx);
    } catch (err) {
      mountError = err;
    }
    if (mountError) {
      renderError(mountError, { key, route, mode, redirects });
      return;
    }
    if (typeof cleanup === 'function') disposers.push(cleanup);
    root.removeAttribute('aria-busy');
    currentKey = key;
    applyTitle();

    try {
      if (currentShell && typeof currentShell.refresh === 'function') currentShell.refresh();
    } catch (err) {
      warn('shell refresh failed', err);
    }

    // --- Scroll + focus restoration ---
    if (mode === 'pop') {
      const y = scrollPositions.get(key);
      if (y !== undefined) restoreScrollWhenReady(y);
      else scrollToY(0);
    } else if (mode === 'push' || mode === 'replace') {
      scrollToY(0);
    } else if (mode === 'rerender') {
      const restore = () => scrollToY(rerenderScrollY);
      restore();
      if (typeof requestAnimationFrame === 'function') requestAnimationFrame(restore);
    }
    if (mode !== 'initial') focusMainIfLost(main);
    if (typeof onRoute === 'function') {
      try {
        onRoute(ctx, null);
      } catch (err) {
        warn('onRoute callback failed', err);
      }
    }
  }

  function enqueueRender(opts) {
    chain = chain.then(() => renderOnce(opts)).catch((err) => {
      warn('render pipeline failed', err);
    });
    return chain;
  }

  /** Push (or replace) a same-origin route and render it. Returns true when handled. */
  function navigate(to, { replace = false } = {}) {
    let url;
    try {
      url = new URL(String(to), window.location.origin);
    } catch {
      return false;
    }
    if (url.origin !== window.location.origin) {
      try {
        window.location.assign(url.href);
      } catch {
        /* ignore */
      }
      return false;
    }
    const target = url.pathname + url.search + url.hash;
    const currentHref = window.location.pathname + window.location.search;
    if (!replace) saveScroll(currentKey || currentHref);
    try {
      if (replace) {
        window.history.replaceState({ ...(window.history.state || {}), __vndIdx: historyIndex }, '', target);
      } else {
        historyIndex += 1;
        window.history.pushState({ __vndIdx: historyIndex }, '', target);
      }
    } catch {
      try {
        window.location.assign(target);
      } catch {
        /* ignore */
      }
      return false;
    }
    enqueueRender({ mode: replace ? 'replace' : 'push' });
    return true;
  }

  function replace(to) {
    return navigate(to, { replace: true });
  }

  /** History back when the app has an in-app entry; otherwise navigate to `fallback`. */
  function goBack(fallback = '/watch/home') {
    if (historyIndex > 0) {
      window.history.back();
      return true;
    }
    return navigate(fallback, { replace: true });
  }

  /** Re-run the current route's mount (retry / refresh). Former disposers run first. */
  function rerender() {
    return enqueueRender({ mode: 'rerender' });
  }

  function handleDocumentClick(event) {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const target = event.target && event.target.nodeType === 1 ? event.target : (event.target && event.target.parentElement) || null;
    if (!target || typeof target.closest !== 'function') return;
    const anchor = target.closest('a[href]');
    if (!anchor) return;
    if (anchor.closest('[data-no-router]')) return;
    if (anchor.hasAttribute('download')) return;
    if (anchor.getAttribute('aria-disabled') === 'true') return;
    const anchorTarget = anchor.getAttribute('target');
    if (anchorTarget && anchorTarget !== '_self') return;
    const hrefAttr = anchor.getAttribute('href') || '';
    if (!hrefAttr || HASH_ONLY.test(hrefAttr)) return;
    if (/^(mailto:|tel:|javascript:|blob:|data:)/i.test(hrefAttr)) return;
    let url;
    try {
      url = new URL(anchor.href, window.location.origin);
    } catch {
      return;
    }
    if (url.origin !== window.location.origin) return;
    const pathname = url.pathname;
    if (pathname.startsWith('/api/') || pathname.startsWith('/wasm/') || pathname.startsWith('/css/') || pathname.startsWith('/js/')) return;
    if (!pathname.startsWith('/read/ao3/tag/') && /\.[a-zA-Z0-9]{1,8}$/.test(pathname)) return;
    event.preventDefault();
    navigate(pathname + url.search + url.hash);
  }

  function handlePopState(event) {
    const state = event && event.state;
    if (state && typeof state.__vndIdx === 'number') historyIndex = state.__vndIdx;
    else historyIndex = Math.max(0, historyIndex - 1);
    saveScroll(currentKey || (window.location.pathname + window.location.search));
    enqueueRender({ mode: 'pop' });
  }

  function handleAuthExpired() {
    clearViewCache();
    try {
      if (api.getAuthState().authenticated) api.clearAuthState();
    } catch {
      /* ignore */
    }
    const pathname = normalizePath(window.location.pathname);
    if (pathname === '/login' || pathname === '/setup') return;
    const next = window.location.pathname + window.location.search;
    const target = `/login?next=${encodeURIComponent(next)}`;
    if (replaceUrl(target)) enqueueRender({ mode: 'replace' });
  }

  function onMetaChanged() {
    applyBrand();
  }

  function start() {
    if (started) return chain;
    started = true;
    applyBrand();
    try {
      if ('scrollRestoration' in window.history) window.history.scrollRestoration = 'manual';
    } catch {
      /* ignore */
    }
    const existingState = window.history.state;
    if (existingState && typeof existingState.__vndIdx === 'number') {
      historyIndex = existingState.__vndIdx;
    } else {
      historyIndex = 0;
      try {
        window.history.replaceState(
          { ...(existingState && typeof existingState === 'object' ? existingState : {}), __vndIdx: 0 },
          '',
          window.location.pathname + window.location.search + window.location.hash,
        );
      } catch {
        /* ignore */
      }
    }
    document.addEventListener('click', handleDocumentClick);
    window.addEventListener('popstate', handlePopState);
    window.addEventListener('vundabar:catalog-changed', clearViewCache);
    if (api && typeof api.on === 'function') {
      unsubscribeFns.push(api.on('auth:expired', handleAuthExpired));
      unsubscribeFns.push(api.on('auth:changed', clearViewCache));
      unsubscribeFns.push(api.on('meta:changed', onMetaChanged));
    }
    return enqueueRender({ mode: 'initial' });
  }

  function stop() {
    if (!started) return;
    started = false;
    document.removeEventListener('click', handleDocumentClick);
    window.removeEventListener('popstate', handlePopState);
    window.removeEventListener('vundabar:catalog-changed', clearViewCache);
    for (const off of unsubscribeFns) {
      try {
        if (typeof off === 'function') off();
      } catch {
        /* ignore */
      }
    }
    unsubscribeFns = [];
    clearViewCache();
    runDisposers();
    closeOpenMenu();
    closeOpenDialogs();
  }

  function setShell(nextShell) {
    currentShell = nextShell || null;
  }

  function getCurrent() {
    return { ctx: currentCtx, route: current, key: currentKey };
  }

  return {
    start,
    stop,
    navigate,
    replace,
    goBack,
    rerender,
    setShell,
    getCurrent,
    get isStarted() {
      return started;
    },
  };
}

export const initRouter = createRouter;

export default { createRouter, initRouter };
