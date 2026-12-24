// Vundabar Fixed-Page Reader — OffscreenCanvas module worker.
//
// Draws single pages and dual-page spreads onto the OffscreenCanvas
// transferred from `manga.js`, keeping decoded `ImageBitmap`s in a strict
// LRU ring (`worker_ring.js`, 128 MiB / 24 entries) keyed by
// `<workId>:<pageIdx>`.
//
// Messages in:
//   { type: 'init', canvas }                        transfer an OffscreenCanvas
//   { type: 'show', workId, requestId, pages, layout }
//       pages: [{ key, idx, slot: 'full'|'left'|'right', bitmap?, url? }]
//       layout: { mode, fit: 'contain'|'cover', zoom, panX, panY, gap,
//                 canvasWidth, canvasHeight, dpr, background }
//   { type: 'prefetch', workId, items: [{ idx, url }] }   best-effort decode
//   { type: 'clear' }                               drop all bitmaps
//   { type: 'stats' }
// Messages out:
//   { type: 'ready' } / { type: 'drawn', requestId, workId, keys, missing, stats }
//   { type: 'stats', stats } / { type: 'page-error', key, message }
//   { type: 'error', message } / { type: 'prefetch-error', key }
//
// This worker never calls console.*; every failure is reported to the main
// thread (which shows a calm inline notice) instead of polluting the console.

import { createBitmapRing } from './worker_ring.js';

const ring = createBitmapRing({ maxBytes: 128 * 1024 * 1024, maxEntries: 24 });
/** @type {Map<string, ImageBitmap>} mirrored bitmaps so evictions can be closed */
const bitmaps = new Map();
let canvas = null;
let ctx = null;
let lastLayout = null;
/** @type {{key:string, idx:number, slot:string, bitmap:ImageBitmap}[]} */
let lastDrawn = [];
let queue = Promise.resolve();

function post(message) {
  try {
    self.postMessage(message);
  } catch {
    /* channel closed */
  }
}

function stats() {
  return ring.stats();
}

function byteSize(bitmap) {
  try {
    const width = Math.max(1, Number(bitmap.width) || 1);
    const height = Math.max(1, Number(bitmap.height) || 1);
    return Math.max(1, width * height * 4);
  } catch {
    return 4 * 1024 * 1024;
  }
}

function closeBitmap(bitmap) {
  if (!bitmap) return;
  try {
    if (typeof bitmap.close === 'function') bitmap.close();
  } catch {
    /* already detached */
  }
}

function syncEvictions(previousKeys) {
  if (!previousKeys) return;
  for (const key of previousKeys) {
    if (!ring.has(key)) {
      const bitmap = bitmaps.get(key);
      if (bitmap) {
        bitmaps.delete(key);
        closeBitmap(bitmap);
      }
    }
  }
}

/** Store a decoded bitmap in the ring, closing whatever it replaces/evicts. */
function store(key, bitmap) {
  const before = ring.keys();
  const old = bitmaps.get(key);
  if (old && old !== bitmap) {
    bitmaps.delete(key);
    closeBitmap(old);
  }
  const ok = ring.put(key, { bytes: byteSize(bitmap), bitmap });
  syncEvictions(before);
  if (ok) {
    bitmaps.set(key, bitmap);
  } else {
    bitmaps.delete(key);
    closeBitmap(bitmap);
  }
  return ok;
}

async function fetchBitmap(url) {
  const response = await fetch(url, { credentials: 'same-origin' });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  const blob = await response.blob();
  return await createImageBitmap(blob);
}

async function resolvePage(page) {
  const key = String(page.key || '');
  if (page.bitmap) {
    store(key, page.bitmap);
    return page.bitmap;
  }
  if (ring.has(key)) {
    const record = ring.get(key);
    if (record && record.bitmap) return record.bitmap;
  }
  if (page.url) {
    const bitmap = await fetchBitmap(page.url);
    store(key, bitmap);
    return bitmap;
  }
  return null;
}

function slotRect(slot, width, height, gap) {
  const g = Math.max(0, Number(gap) || 0);
  if (slot === 'left') return { x: 0, y: 0, w: Math.max(1, (width - g) / 2), h: height };
  if (slot === 'right') return { x: (width + g) / 2, y: 0, w: Math.max(1, (width - g) / 2), h: height };
  return { x: 0, y: 0, w: width, h: height };
}

function drawLayout(layout) {
  if (!canvas || !ctx) return;
  const cssWidth = Math.max(1, Number(layout.canvasWidth) || 1);
  const cssHeight = Math.max(1, Number(layout.canvasHeight) || 1);
  const dpr = Math.min(2, Math.max(1, Number(layout.dpr) || 1));
  const pixelWidth = Math.max(1, Math.round(cssWidth * dpr));
  const pixelHeight = Math.max(1, Math.round(cssHeight * dpr));
  if (canvas.width !== pixelWidth) canvas.width = pixelWidth;
  if (canvas.height !== pixelHeight) canvas.height = pixelHeight;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.fillStyle = layout.background || '#141218';
  ctx.fillRect(0, 0, cssWidth, cssHeight);

  const fit = layout.fit === 'cover' ? 'cover' : 'contain';
  const zoom = Math.max(0.1, Number(layout.zoom) || 1);
  const panX = Number(layout.panX) || 0;
  const panY = Number(layout.panY) || 0;
  const gap = Math.max(0, Number(layout.gap) || 0);
  for (const page of lastDrawn) {
    const bitmap = page.bitmap || (ring.has(page.key) ? ring.get(page.key).bitmap : null);
    if (!bitmap) continue;
    const slot = slotRect(page.slot, cssWidth, cssHeight, gap);
    const bw = Math.max(1, Number(bitmap.width) || 1);
    const bh = Math.max(1, Number(bitmap.height) || 1);
    const scaleX = slot.w / bw;
    const scaleY = slot.h / bh;
    const base = fit === 'cover' ? Math.max(scaleX, scaleY) : Math.min(scaleX, scaleY);
    const scale = base * zoom;
    const dw = bw * scale;
    const dh = bh * scale;
    const dx = slot.x + (slot.w - dw) / 2 + panX;
    const dy = slot.y + (slot.h - dh) / 2 + panY;
    try {
      ctx.drawImage(bitmap, dx, dy, dw, dh);
    } catch {
      post({ type: 'page-error', key: page.key, message: 'Could not draw image' });
    }
  }
}

async function handleShow(message) {
  const layout = message.layout || {};
  const pages = Array.isArray(message.pages) ? message.pages : [];
  const workId = message.workId;
  const missing = [];
  const resolved = [];
  for (const page of pages) {
    const key = page.key || `${workId}:${page.idx}`;
    try {
      const bitmap = await resolvePage({ ...page, key });
      if (bitmap) {
        resolved.push({ key, idx: page.idx, slot: page.slot || 'full', bitmap });
      } else {
        missing.push(key);
      }
    } catch (err) {
      missing.push(key);
      post({ type: 'page-error', key, message: err && err.message ? err.message : 'Page decode failed' });
    }
  }
  lastLayout = layout;
  lastDrawn = resolved;
  drawLayout(layout);
  post({
    type: 'drawn',
    requestId: message.requestId,
    workId,
    keys: resolved.map((page) => page.key),
    missing,
    stats: stats(),
  });
}

async function handlePrefetch(message) {
  const workId = message.workId;
  const items = Array.isArray(message.items) ? message.items : [];
  for (const item of items) {
    const key = `${workId}:${item.idx}`;
    if (ring.has(key)) continue;
    try {
      const bitmap = await fetchBitmap(item.url);
      store(key, bitmap);
    } catch {
      post({ type: 'prefetch-error', key });
    }
  }
  post({ type: 'stats', stats: stats() });
}

function handleClear() {
  for (const task of ring.keys()) {
    const bitmap = bitmaps.get(task);
    if (bitmap) closeBitmap(bitmap);
  }
  bitmaps.clear();
  ring.clear();
  lastDrawn = [];
  post({ type: 'stats', stats: stats() });
}

async function handle(message) {
  if (!message || typeof message !== 'object') return;
  switch (message.type) {
    case 'init': {
      canvas = message.canvas || null;
      ctx = canvas ? canvas.getContext('2d') : null;
      post({ type: 'ready', stats: stats() });
      break;
    }
    case 'show':
      await handleShow(message);
      break;
    case 'prefetch':
      await handlePrefetch(message);
      break;
    case 'clear':
      handleClear();
      break;
    case 'stats':
      post({ type: 'stats', stats: stats() });
      break;
    default:
      break;
  }
}

self.onmessage = (event) => {
  // Serialize async work so `show`/`prefetch` never interleave ring mutations.
  queue = queue
    .then(() => handle(event.data))
    .catch((err) => {
      post({ type: 'error', message: err && err.message ? err.message : 'Reader worker failed' });
    });
};
