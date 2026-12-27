// Vundabar Reader Host — route-backed immersive reader shell (`/read/open/:id`).
//
// Fetches the work detail + page manifest (falling back to the offline ledger),
// picks fixed-page vs reflowable from `manifest.reader_kind`, builds the shared
// reader shell (`reader_hud.js`) + edge-pull surface (`reader_edge_surface.js`),
// mounts `manga.js` or `novel.js` into the body, and owns the cross-engine
// responsibilities: keyboard shortcuts, debounced/queued progress sync, the
// offline chip, `pagehide` beacons, loading/error states and cleanup.

import { el, linkButton, button } from '../core/components.js';
import { api as coreApi } from '../core/api.js';
import { ledger } from '../core/offline_ledger.js';
import * as apiRead from '../spaces/read/api_read.js';
import { createMangaReader } from './manga.js';
import { createNovelReader } from './novel.js';
import { createReaderHud, hasActiveSelection, isEditableTarget, isDialogOpen } from './reader_hud.js';
import { createEdgeSurface } from './reader_edge_surface.js';

const PROGRESS_DEBOUNCE_MS = 1500;
const OFFLINE_QUEUE_DEBOUNCE_MS = 150;

function synthesizeDetail(workId, manifest) {
  return {
    work: {
      id: workId,
      library_id: null,
      series_id: null,
      series_title: null,
      kind: 'manga',
      format: manifest?.format || 'cbz',
      reader_kind: manifest?.reader_kind || 'fixed_page',
      title: 'Cached work',
      author: null,
      year: null,
      overview: null,
      page_count: manifest?.page_count || (Array.isArray(manifest?.pages) ? manifest.pages.length : 0),
      chapter_count: Array.isArray(manifest?.chapters) ? manifest.chapters.length : 0,
      word_count: 0,
      palette_seed: null,
      cover_url: null,
      added_at: 0,
      progress: null,
      progress_pct: 0,
      liked: false,
      tags: [],
    },
    palette: null,
    chapters: Array.isArray(manifest?.chapters) ? manifest.chapters : [],
    neighbors: { prev_work: null, next_work: null, index: 0, total: 1 },
    bookmarks: [],
    annotations: [],
    collections: [],
    series: null,
    language: null,
    source_path: null,
    metadata_source: null,
  };
}

/** `reader_host.js::mount(root, ctx)` — route `/read/open/:id`. */
export async function mount(root, ctx) {
  const workId = ctx.params.id;
  let destroyed = false;
  let engine = null;
  let hud = null;
  let edge = null;
  let stage = null;
  let bodyEl = null;
  let edgeConfig = null;
  let offlineForce = false;
  let latestProgress = null;
  let progressTimer = 0;
  let queuedSignature = '';
  let reducedMotion = false;
  let motionQuery = null;
  const unsubscribers = [];
  const cleanupFns = [];

  ctx.setTitle('Reader');

  // --- progress sync -----------------------------------------------------------
  function isOfflineNow() {
    try {
      if (typeof navigator !== 'undefined' && navigator.onLine === false) return true;
    } catch {
      /* ignore */
    }
    try {
      if (typeof coreApi.getConnectionState === 'function' && coreApi.getConnectionState() === 'offline') return true;
    } catch {
      /* ignore */
    }
    return false;
  }

  function queueOffline(payload) {
    if (!payload) return;
    const signature = JSON.stringify(payload);
    if (signature === queuedSignature) return;
    queuedSignature = signature;
    ledger.queueProgress('read', workId, payload).catch(() => {});
  }

  async function sendProgress(payload) {
    if (!payload) return;
    if (isOfflineNow()) {
      queueOffline(payload);
      return;
    }
    try {
      await apiRead.updateProgress(workId, payload);
      queuedSignature = '';
    } catch (err) {
      if (apiRead.isNetworkError(err) || isOfflineNow()) {
        queuedSignature = '';
        queueOffline(payload);
      }
    }
  }

  function queueProgress(payload) {
    if (destroyed || !payload || typeof payload !== 'object') return;
    latestProgress = { ...payload };
    if (progressTimer) {
      clearTimeout(progressTimer);
      progressTimer = 0;
    }
    if (isOfflineNow()) {
      // Trailing debounce keeps scroll-mode queueing to a single IDB write.
      progressTimer = setTimeout(() => {
        progressTimer = 0;
        if (latestProgress) queueOffline(latestProgress);
      }, OFFLINE_QUEUE_DEBOUNCE_MS);
      return;
    }
    progressTimer = setTimeout(() => {
      progressTimer = 0;
      void sendProgress(latestProgress);
    }, PROGRESS_DEBOUNCE_MS);
  }

  function flushProgress({ beacon = true } = {}) {
    if (progressTimer) {
      clearTimeout(progressTimer);
      progressTimer = 0;
    }
    if (!latestProgress) return;
    if (isOfflineNow()) {
      queueOffline(latestProgress);
    } else if (beacon) {
      try {
        apiRead.sendProgressBeacon(workId, latestProgress);
      } catch {
        /* ignore */
      }
    } else {
      void sendProgress(latestProgress);
    }
  }

  // --- offline chip ------------------------------------------------------------
  function syncOfflineChip() {
    if (!hud) return;
    const offline = isOfflineNow();
    // `offlineForce` only matters while offline (cached reader fallback);
    // once connectivity returns, drop it so the chip + stage marker clear.
    if (offlineForce && !offline) offlineForce = false;
    hud.setOfflineChip(offline || offlineForce);
  }

  function setOfflineCopy(force) {
    offlineForce = Boolean(force);
    syncOfflineChip();
  }

  function onConnectivity() {
    if (destroyed) return;
    if (!isOfflineNow()) offlineForce = false;
    syncOfflineChip();
  }

  // --- keyboard (Luthesca desktop parity) ----------------------------------------
  function onKeyDownCapture(event) {
    if (destroyed || !engine || !stage) return;
    const isSearchKey = event.key === '/' || ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k');
    if (!isSearchKey || typeof engine.openSearch !== 'function') return;
    if (isEditableTarget(event.target) || isDialogOpen()) return;
    event.preventDefault();
    event.stopPropagation();
    engine.openSearch();
  }

  function onKeyDown(event) {
    if (destroyed || !engine || !stage) return;
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    if (isDialogOpen()) return;
    const key = event.key;
    if (key === 'Escape' && engine.isSearchOpen && engine.isSearchOpen()) {
      event.preventDefault();
      engine.closeSearch();
      return;
    }
    if (isEditableTarget(event.target)) return;
    if (key === 'Escape') {
      if (hasActiveSelection()) return;
      event.preventDefault();
      ctx.goBack(apiRead.workRoute(workId));
      return;
    }
    if (hasActiveSelection() || (engine.isSearchOpen && engine.isSearchOpen())) return;
    const rtl = Boolean(engine.isRtl && engine.isRtl());
    const run = (fn) => {
      if (typeof fn !== 'function') return false;
      event.preventDefault();
      void fn();
      return true;
    };
    if (key === 'f' || key === 'F') {
      event.preventDefault();
      if (hud) hud.toggleHud();
      return;
    }
    if (key === 'm' || key === 'M') return void run(engine.toggleMode);
    if (key === 'd' || key === 'D') return void run(engine.toggleSpread);
    if (key === 'w' || key === 'W') return void run(engine.toggleWebtoon);
    if (key === 'r' || key === 'R') return void run(engine.toggleRtl);
    if (key === 't' || key === 'T') return void run(engine.toggleNight || engine.openToc);
    if (key === 'g' || key === 'G') return void run(engine.openJumpPage);
    if (key === '+' || key === '=') return void run(engine.zoomIn);
    if (key === '-' || key === '_') return void run(engine.zoomOut);
    if (key === '0') return void run(engine.resetZoom);
    if (key === ']') return void run(engine.nextChapter || engine.next);
    if (key === '[') return void run(engine.prevChapter || engine.prev);
    if (key === 'Home') return void run(() => engine.goBoundary && engine.goBoundary('start'));
    if (key === 'End') return void run(() => engine.goBoundary && engine.goBoundary('end'));
    if (key === ' ') return void run(event.shiftKey ? engine.prev : engine.next);
    if (key === 'PageDown') return void run(engine.next);
    if (key === 'PageUp') return void run(engine.prev);
    if (key === 'ArrowRight') return void run(rtl ? engine.prev : engine.next);
    if (key === 'ArrowLeft') return void run(rtl ? engine.next : engine.prev);
    if (key === 'l') return void run(engine.next);
    if (key === 'h') return void run(engine.prev);
    if (key === 'ArrowDown' || key === 'j') {
      return void run(engine.scrollLines ? () => engine.scrollLines(1) : engine.next);
    }
    if (key === 'ArrowUp' || key === 'k') {
      return void run(engine.scrollLines ? () => engine.scrollLines(-1) : engine.prev);
    }
  }

  function onMotionChange() {
    reducedMotion = Boolean(motionQuery && motionQuery.matches);
  }

  // --- loading / error views -------------------------------------------------------
  function renderLoading() {
    root.textContent = '';
    root.appendChild(
      el(
        'div',
        { class: 'read-page reader-boot' },
        el('h1', { class: 'page-title' }, 'Opening reader…'),
        el('p', { class: 'reader-boot-status', role: 'status', 'aria-live': 'polite' }, el('span', { class: 'spinner', 'aria-hidden': 'true' }), ' Loading your place…'),
      ),
    );
  }

  function renderError(title, message) {
    root.textContent = '';
    root.appendChild(
      el(
        'div',
        { class: 'read-page reader-boot reader-boot--error' },
        el('h1', { class: 'page-title' }, title),
        el('p', { class: 'page-subtitle' }, message),
        el(
          'div',
          { class: 'cluster reader-boot-actions' },
          linkButton({ href: apiRead.workRoute(workId), label: 'Back to work', icon: 'back', variant: 'tonal' }),
          linkButton({ href: '/read/home', label: 'Read home', icon: 'home', variant: 'text' }),
          button({ label: 'Retry', icon: 'refresh', variant: 'filled', onClick: () => ctx.rerender() }),
        ),
      ),
    );
  }

  // --- cleanup -----------------------------------------------------------------------
  function cleanup() {
    if (destroyed) return;
    destroyed = true;
    try {
      flushProgress({ beacon: true });
    } catch {
      /* ignore */
    }
    if (progressTimer) clearTimeout(progressTimer);
    if (edge) {
      try {
        edge.destroy();
      } catch {
        /* ignore */
      }
      edge = null;
    }
    for (const unsubscribe of unsubscribers) {
      try {
        if (typeof unsubscribe === 'function') unsubscribe();
      } catch {
        /* ignore */
      }
    }
    unsubscribers.length = 0;
    for (const fn of cleanupFns) {
      try {
        fn();
      } catch {
        /* ignore */
      }
    }
    cleanupFns.length = 0;
    if (engine) {
      try {
        engine.destroy();
      } catch {
        /* ignore */
      }
      engine = null;
    }
    if (motionQuery && typeof motionQuery.removeEventListener === 'function') {
      motionQuery.removeEventListener('change', onMotionChange);
    }
  }

  ctx.onDispose(cleanup);
  renderLoading();

  try {
    if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
      motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
      reducedMotion = Boolean(motionQuery.matches);
      if (typeof motionQuery.addEventListener === 'function') motionQuery.addEventListener('change', onMotionChange);
    }
  } catch {
    reducedMotion = false;
  }

  // --- load work + manifest (offline fallback to the ledger) --------------------------
  let detail;
  let manifest;
  try {
    const [workResult, manifestResult] = await Promise.all([apiRead.getWork(workId), apiRead.getPages(workId)]);
    detail = workResult;
    manifest = manifestResult;
    ledger.cacheJson(`work:${workId}`, detail).catch(() => {});
    ledger.cacheManifest(workId, manifest).catch(() => {});
  } catch (err) {
    if (destroyed) return;
    const cachedDetail = await ledger.getJson(`work:${workId}`).catch(() => null);
    const cachedManifest = await ledger.getManifest(workId).catch(() => null);
    if (cachedDetail && cachedManifest) {
      detail = cachedDetail;
      manifest = cachedManifest;
      offlineForce = true;
    } else if (cachedManifest) {
      detail = synthesizeDetail(workId, cachedManifest);
      manifest = cachedManifest;
      offlineForce = true;
    } else {
      if (destroyed) return;
      const status = err && typeof err.status === 'number' ? err.status : 0;
      if (status === 404) {
        renderError('Work not found', 'This work may have been removed, or your account may not have access to its library.');
      } else if (isOfflineNow() || apiRead.isNetworkError(err)) {
        renderError('Offline — this work isn’t cached yet', 'Reconnect to load it, or download it for offline reading from the work page first.');
      } else {
        renderError('Could not open this work', apiRead.errorMessage(err, 'The reader could not load this work. Please try again.'));
      }
      return;
    }
  }
  if (destroyed || !detail || !manifest) return;

  if (!detail.neighbors) {
    try {
      detail.neighbors = await apiRead.getNeighbors(workId);
    } catch {
      detail.neighbors = { prev_work: null, next_work: null, index: 0, total: 1 };
    }
  }
  const targetLang = await apiRead.resolveTargetLanguage();
  if (destroyed) return;

  const work = { ...(detail.work || {}) };
  if (detail.language && !work.language) work.language = detail.language;
  const format = manifest.format || work.format || '';
  const readerKind = manifest.reader_kind === 'fixed_page' || manifest.reader_kind === 'reflowable'
    ? manifest.reader_kind
    : ['cbz', 'cbr', 'cb7', 'pdf', 'djvu'].includes(String(format).toLowerCase())
      ? 'fixed_page'
      : 'reflowable';

  // --- shell --------------------------------------------------------------------------
  hud = createReaderHud({
    work,
    kind: readerKind,
    format,
    handlers: {
      onBack: () => ctx.goBack(apiRead.workRoute(workId)),
      onSearch: () => engine && engine.openSearch && engine.openSearch(),
      onToc: () => engine && engine.openToc && engine.openToc(),
      onTypography: () => engine && engine.openTypography && engine.openTypography(),
      onMode: (anchor) => engine && engine.openModeMenu && engine.openModeMenu(anchor),
      onBookmark: () => engine && engine.addBookmark && engine.addBookmark(),
      onAnnotations: () => engine && engine.openAnnotations && engine.openAnnotations(),
      onZoomIn: () => engine && engine.zoomIn && engine.zoomIn(),
      onZoomOut: () => engine && engine.zoomOut && engine.zoomOut(),
      onPrev: () => engine && engine.prev && engine.prev(),
      onNext: () => engine && engine.next && engine.next(),
      onJumpPage: () => engine && engine.openJumpPage && engine.openJumpPage(),
      onTapSide: (side) => {
        if (!engine || (engine.isZoomed && engine.isZoomed())) return;
        const m = engine.getMode && engine.getMode();
        if (m === 'scroll' || m === 'webtoon') return;
        const rtl = Boolean(engine.isRtl && engine.isRtl());
        const forward = (side === 'right') !== rtl;
        if (forward) void engine.next();
        else void engine.prev();
      },
    },
  });
  stage = hud.stage;
  bodyEl = hud.body;
  root.textContent = '';
  root.appendChild(stage);
  ctx.setTitle(work.title || 'Reader');

  const shell = {
    root: stage,
    body: bodyEl,
    ctx,
    api: ctx.api || coreApi,
    work,
    manifest,
    detail,
    neighbors: detail.neighbors || { prev_work: null, next_work: null, index: 0, total: 1 },
    targetLang,
    reducedMotion,
    isOfflineNow,
    announce: hud.announce,
    showNotice: hud.showNotice,
    hideNotice: hud.hideNotice,
    setIndicator: hud.setIndicator,
    setPct: hud.setPct,
    setPrevEnabled: hud.setPrevEnabled,
    setNextEnabled: hud.setNextEnabled,
    setScrubber: hud.setScrubber,
    setScrubberValue: hud.setScrubberValue,
    setControls: hud.setControls,
    setTranslateState: hud.setTranslateState,
    onTranslateToggle: hud.onTranslateToggle,
    setEdge: (config) => {
      edgeConfig = config || null;
    },
    setOfflineCopy,
    queueProgress,
    flushProgress,
    navigate: (to) => ctx.navigate(to),
  };

  edge = createEdgeSurface({
    stage,
    announce: hud.announce,
    isReducedMotion: () => reducedMotion,
    getConfig: () => edgeConfig,
  });

  // Connectivity listeners drive the offline chip.
  try {
    const events = ctx.api || coreApi;
    if (events && typeof events.on === 'function') {
      const off = events.on('connectivity', onConnectivity);
      if (typeof off === 'function') unsubscribers.push(off);
    }
  } catch {
    /* ignore */
  }
  const onOnline = () => onConnectivity();
  const onOffline = () => onConnectivity();
  window.addEventListener('online', onOnline);
  window.addEventListener('offline', onOffline);
  cleanupFns.push(() => {
    window.removeEventListener('online', onOnline);
    window.removeEventListener('offline', onOffline);
  });
  syncOfflineChip();

  // Pagehide / tab hide: send a keepalive progress beacon.
  const onPageHide = () => {
    try {
      flushProgress({ beacon: true });
    } catch {
      /* ignore */
    }
  };
  const onVisibility = () => {
    try {
      if (document.visibilityState === 'hidden') flushProgress({ beacon: true });
    } catch {
      /* ignore */
    }
  };
  window.addEventListener('pagehide', onPageHide);
  document.addEventListener('visibilitychange', onVisibility);
  document.addEventListener('keydown', onKeyDownCapture, { capture: true });
  window.addEventListener('keydown', onKeyDown);
  cleanupFns.push(() => {
    window.removeEventListener('pagehide', onPageHide);
    document.removeEventListener('visibilitychange', onVisibility);
    document.removeEventListener('keydown', onKeyDownCapture, { capture: true });
    window.removeEventListener('keydown', onKeyDown);
  });

  // Mount the engine for this format family.
  try {
    engine = readerKind === 'fixed_page' ? createMangaReader({ shell }) : createNovelReader({ shell });
    await engine.start();
    if (destroyed) return;
    if (work.title) ctx.setTitle(work.title);
  } catch (err) {
    if (destroyed) return;
    renderError('Could not open this work', apiRead.errorMessage(err, 'The reader could not start. Please try again.'));
  }
}

export default { mount };
