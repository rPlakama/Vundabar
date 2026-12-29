// Vundabar Fixed-Page Reader — canvas/worker renderer + main-thread fallback.
//
// Owns the `<canvas id="manga-canvas">` (OffscreenCanvas transferred to
// `worker.js`), the worker message protocol (`show` / `prefetch` / stats) and
// the pure-main-thread 2D fallback used when OffscreenCanvas/Worker or the
// worker module is unavailable. `manga.js` keeps page state, loading/caching,
// zoom and HUD; this module only draws what it is given.

import { el } from '../core/components.js';
import { closeBitmap } from './reader_math.js';

const PAGE_GAP = 8;

function stageBackground(root) {
  try {
    const color = getComputedStyle(root).getPropertyValue('--md-sys-color-surface-container-lowest').trim();
    if (color) return color;
  } catch {
    /* fall through */
  }
  return '#141218';
}

/**
 * @param {{
 *   workId: number|string,
 *   title: string,
 *   body: HTMLElement,
 *   root: HTMLElement,
 *   getZoom: () => number,
 *   getPan: () => {x: number, y: number},
 *   getLayoutMode: () => 'single'|'dual',
 *   onMissing: (key: string|null) => void,
 *   onFallback: () => void,
 * }} options
 */
export function createMangaRenderer({ workId, title, body, root, getZoom, getPan, getLayoutMode, onMissing, onFallback } = {}) {
  let canvas = null;
  let canvasWrap = null;
  let worker = null;
  let fallbackMain = false;
  let requestSeq = 0;
  let destroyed = false;
  let lastMainBitmaps = [];

  function buildLayout() {
    let width = 0;
    let height = 0;
    try {
      const rect = canvasWrap ? canvasWrap.getBoundingClientRect() : null;
      if (rect && rect.width > 0 && rect.height > 0) {
        width = Math.round(rect.width);
        height = Math.round(rect.height);
      }
    } catch {
      /* fall through */
    }
    if (!width) width = Math.max(1, body?.clientWidth || root?.clientWidth || 640);
    if (!height) height = Math.max(1, body?.clientHeight || root?.clientHeight || 480);
    const pan = typeof getPan === 'function' ? getPan() : { x: 0, y: 0 };
    return {
      mode: typeof getLayoutMode === 'function' ? getLayoutMode() : 'single',
      fit: 'contain',
      zoom: typeof getZoom === 'function' ? Number(getZoom()) || 1 : 1,
      panX: Number(pan && pan.x) || 0,
      panY: Number(pan && pan.y) || 0,
      gap: PAGE_GAP,
      canvasWidth: width,
      canvasHeight: height,
      dpr: Math.min(2, Math.max(1, (typeof window !== 'undefined' && window.devicePixelRatio) || 1)),
      background: stageBackground(root),
    };
  }

  function drawMainFallback(loaded, layout) {
    if (!canvas) return;
    const cssWidth = layout.canvasWidth;
    const cssHeight = layout.canvasHeight;
    const dpr = layout.dpr || 1;
    canvas.width = Math.max(1, Math.round(cssWidth * dpr));
    canvas.height = Math.max(1, Math.round(cssHeight * dpr));
    const context = canvas.getContext('2d');
    if (!context) return;
    context.setTransform(dpr, 0, 0, dpr, 0, 0);
    context.fillStyle = layout.background || '#141218';
    context.fillRect(0, 0, cssWidth, cssHeight);
    const gap = layout.gap || 0;
    for (const item of loaded) {
      const bitmap = item.bitmap;
      if (!bitmap) continue;
      const slot =
        item.slot === 'left'
          ? { x: 0, y: 0, w: Math.max(1, (cssWidth - gap) / 2), h: cssHeight }
          : item.slot === 'right'
            ? { x: (cssWidth + gap) / 2, y: 0, w: Math.max(1, (cssWidth - gap) / 2), h: cssHeight }
            : { x: 0, y: 0, w: cssWidth, h: cssHeight };
      const bw = Math.max(1, bitmap.width || 1);
      const bh = Math.max(1, bitmap.height || 1);
      const base = Math.min(slot.w / bw, slot.h / bh);
      const scale = base * layout.zoom;
      const dw = bw * scale;
      const dh = bh * scale;
      const dx = slot.x + (slot.w - dw) / 2 + layout.panX;
      const dy = slot.y + (slot.h - dh) / 2 + layout.panY;
      try {
        context.drawImage(bitmap, dx, dy, dw, dh);
      } catch {
        /* skip corrupt frame */
      }
    }
  }

  function updateRingAttrs(stats) {
    if (!stats || !root) return;
    try {
      root.dataset.ringBytes = String(stats.bytes ?? 0);
      root.dataset.ringEntries = String(stats.entries ?? 0);
      root.dataset.ringEvicted = String(stats.evicted ?? 0);
    } catch {
      /* ignore */
    }
  }

  function onWorkerMessage(event) {
    const message = event && event.data;
    if (!message || destroyed) return;
    if (message.type === 'drawn') {
      updateRingAttrs(message.stats);
      if (Array.isArray(message.missing) && message.missing.length) {
        if (typeof onMissing === 'function') onMissing(String(message.missing[0] || ''));
      }
    } else if (message.type === 'stats') {
      updateRingAttrs(message.stats);
    } else if (message.type === 'error') {
      if (typeof onMissing === 'function') onMissing(null);
    }
  }

  function switchToMainFallback() {
    if (fallbackMain || destroyed) return;
    fallbackMain = true;
    try {
      if (worker) worker.terminate();
    } catch {
      /* ignore */
    }
    worker = null;
    // The old canvas is bound to the OffscreenCanvas; replace it with a fresh
    // element that can be drawn on the main thread.
    if (canvas && canvas.parentNode) {
      const fresh = el('canvas', {
        id: 'manga-canvas',
        class: 'manga-canvas',
        role: 'img',
        'aria-label': `Page image for ${title || 'this work'}`,
      });
      canvas.parentNode.replaceChild(fresh, canvas);
      canvas = fresh;
    }
    if (typeof onFallback === 'function') {
      try {
        onFallback();
      } catch {
        /* ignore */
      }
    }
  }

  function initWorker() {
    try {
      if (canvas && typeof canvas.transferControlToOffscreen === 'function' && typeof Worker === 'function') {
        const offscreen = canvas.transferControlToOffscreen();
        worker = new Worker('/js/readers/worker.js', { type: 'module' });
        worker.addEventListener('message', onWorkerMessage);
        worker.addEventListener('error', (event) => {
          if (event && typeof event.preventDefault === 'function') event.preventDefault();
          switchToMainFallback();
        });
        worker.postMessage({ type: 'init', canvas: offscreen }, [offscreen]);
        return;
      }
    } catch {
      /* fall through to the main-thread renderer */
    }
    switchToMainFallback();
  }

  /** Create the canvas + wrapper, append to the reader body and start the worker. */
  function init() {
    canvas = el('canvas', {
      id: 'manga-canvas',
      class: 'manga-canvas',
      role: 'img',
      'aria-label': `Page image for ${title || 'this work'}`,
    });
    canvasWrap = el('div', { class: 'manga-stage', id: 'manga-stage' }, canvas);
    body.appendChild(canvasWrap);
    initWorker();
    return canvasWrap;
  }

  function closeLoadedBitmaps(loaded) {
    if (!Array.isArray(loaded)) return;
    for (const item of loaded) {
      if (item && item.bitmap) closeBitmap(item.bitmap);
    }
  }

  /**
   * Show loaded page bitmaps (`[{key, idx, slot, bitmap}]`).
   * Returns `'worker' | 'fallback' | 'retry'`; `'retry'` asks the engine to
   * re-render after a worker transfer failure (the renderer switched to the
   * main-thread fallback).
   */
  function show(loaded, layout) {
    if (destroyed) {
      closeLoadedBitmaps(loaded);
      return 'fallback';
    }
    if (fallbackMain || !worker) {
      const keep = new Set(loaded.map((item) => item.bitmap));
      for (const item of lastMainBitmaps) {
        if (!keep.has(item.bitmap)) closeBitmap(item.bitmap);
      }
      lastMainBitmaps = loaded;
      drawMainFallback(loaded, layout);
      return 'fallback';
    }
    requestSeq += 1;
    try {
      worker.postMessage(
        {
          type: 'show',
          workId,
          requestId: requestSeq,
          pages: loaded.map((item) => ({ key: item.key, idx: item.idx, slot: item.slot, bitmap: item.bitmap })),
          layout,
        },
        loaded.map((item) => item.bitmap),
      );
      return 'worker';
    } catch {
      closeLoadedBitmaps(loaded);
      switchToMainFallback();
      return 'retry';
    }
  }

  /** Redraw the current visible pages from the ring (zoom/pan/resize). */
  function redraw(visible, layout) {
    if (destroyed || !layout) return;
    if (fallbackMain || !worker) {
      if (lastMainBitmaps.length) drawMainFallback(lastMainBitmaps, layout);
      return;
    }
    requestSeq += 1;
    try {
      worker.postMessage({
        type: 'show',
        workId,
        requestId: requestSeq,
        pages: visible.map((item) => ({ key: `${workId}:${item.idx}`, idx: item.idx, slot: item.slot })),
        layout,
      });
    } catch {
      /* next render switches to the main fallback */
    }
  }

  function prefetchWorker(workIdForPages, items) {
    if (destroyed || fallbackMain || !worker || !items || !items.length) return;
    try {
      worker.postMessage({ type: 'prefetch', workId: workIdForPages, items });
    } catch {
      /* ignore */
    }
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    for (const item of lastMainBitmaps) closeBitmap(item.bitmap);
    lastMainBitmaps = [];
    try {
      if (worker) worker.terminate();
    } catch {
      /* ignore */
    }
    worker = null;
  }

  return {
    get canvasWrap() {
      return canvasWrap;
    },
    get canvas() {
      return canvas;
    },
    get worker() {
      return worker;
    },
    init,
    buildLayout,
    show,
    redraw,
    prefetchWorker,
    isFallback: () => fallbackMain,
    destroy,
  };
}

export default createMangaRenderer;
