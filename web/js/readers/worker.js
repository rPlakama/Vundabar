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
import { closeBitmap } from './reader_math.js';

const MAX_RING_BYTES = 128 * 1024 * 1024;
const MAX_RING_ENTRIES = 24;
// Per-page decoded RGBA target so dual-page spreads and prefetches stay under
// the 128 MiB ring cap (strictly below the 150 MiB reader budget).
const MAX_PAGE_BYTES = 64 * 1024 * 1024;
// Reject extreme decompression bombs before calling createImageBitmap().
const MAX_SOURCE_PIXELS = 256 * 1024 * 1024;
const MAX_COMPRESSED_BYTES = MAX_RING_BYTES;
const HEADER_PROBE_BYTES = 64 * 1024;

const ring = createBitmapRing({ maxBytes: MAX_RING_BYTES, maxEntries: MAX_RING_ENTRIES });
/** @type {Map<string, ImageBitmap>} mirrored ring bitmaps so evictions can be closed */
const bitmaps = new Map();
/** @type {Set<ImageBitmap>} bitmaps resolved during the active `show` call */
const activeShow = new Set();
/** @type {Set<ImageBitmap>} evicted/replaced bitmaps kept open until unpinned */
const deferredClose = new Set();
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

function isPinned(bitmap) {
  if (!bitmap) return false;
  if (activeShow.has(bitmap)) return true;
  for (const item of lastDrawn) {
    if (item.bitmap === bitmap) return true;
  }
  return false;
}

function retireBitmap(bitmap) {
  if (!bitmap) return;
  if (isPinned(bitmap)) {
    deferredClose.add(bitmap);
    return;
  }
  deferredClose.delete(bitmap);
  closeBitmap(bitmap);
}

function flushDeferredCloses() {
  if (!deferredClose.size) return;
  for (const bitmap of Array.from(deferredClose)) {
    if (!isPinned(bitmap)) {
      deferredClose.delete(bitmap);
      closeBitmap(bitmap);
    }
  }
}

function deferredBytes() {
  let total = 0;
  for (const bitmap of deferredClose) total += byteSize(bitmap);
  return total;
}

function trimForPinnedBudget(protectedKey) {
  let extra = deferredBytes();
  if (extra <= 0) return;
  for (const k of ring.keys()) {
    if (ring.stats().bytes + extra <= MAX_RING_BYTES) break;
    if (k === protectedKey) continue;
    const candidate = bitmaps.get(k);
    if (candidate && isPinned(candidate)) continue;
    ring.delete(k);
    if (candidate) {
      bitmaps.delete(k);
      retireBitmap(candidate);
      extra = deferredBytes();
    }
  }
}

function syncEvictions(previousKeys) {
  if (!previousKeys) return;
  for (const key of previousKeys) {
    if (!ring.has(key)) {
      const bitmap = bitmaps.get(key);
      if (bitmap) {
        bitmaps.delete(key);
        retireBitmap(bitmap);
      }
    }
  }
}

function pinnedBytes() {
  const seen = new Set();
  let total = 0;
  for (const bitmap of activeShow) {
    if (bitmap && !seen.has(bitmap)) {
      seen.add(bitmap);
      total += byteSize(bitmap);
    }
  }
  for (const item of lastDrawn) {
    if (item && item.bitmap && !seen.has(item.bitmap)) {
      seen.add(item.bitmap);
      total += byteSize(item.bitmap);
    }
  }
  return total;
}

/** Store a decoded bitmap in the ring, deferring close for pinned bitmaps. */
function store(key, bitmap, { bestEffort = false } = {}) {
  if (!bitmap) return false;
  const bytes = byteSize(bitmap);
  if (bytes > MAX_RING_BYTES) {
    retireBitmap(bitmap);
    return false;
  }
  if (bestEffort && !isPinned(bitmap) && pinnedBytes() + bytes > MAX_RING_BYTES) {
    retireBitmap(bitmap);
    return false;
  }
  const before = ring.keys();
  const old = bitmaps.get(key);
  if (old && old !== bitmap) {
    bitmaps.delete(key);
    retireBitmap(old);
  }
  deferredClose.delete(bitmap);
  const ok = ring.put(key, { bytes, bitmap });
  syncEvictions(before);
  if (ok) {
    bitmaps.set(key, bitmap);
    trimForPinnedBudget(key);
  } else {
    bitmaps.delete(key);
    retireBitmap(bitmap);
  }
  return ok;
}

function parseImageDimensions(bytes) {
  const len = bytes.length;
  if (len < 10) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, len);

  // PNG: 8-byte signature + IHDR chunk (width/height at 16..24).
  if (
    len >= 24 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47 &&
    bytes[4] === 0x0d &&
    bytes[5] === 0x0a &&
    bytes[6] === 0x1a &&
    bytes[7] === 0x0a
  ) {
    const width = view.getUint32(16, false);
    const height = view.getUint32(20, false);
    return width > 0 && height > 0 ? { width, height } : null;
  }

  // GIF87a / GIF89a.
  if (bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38) {
    const width = view.getUint16(6, true);
    const height = view.getUint16(8, true);
    return width > 0 && height > 0 ? { width, height } : null;
  }

  // WebP: RIFF....WEBP (VP8X / VP8L / VP8 ).
  if (
    len >= 30 &&
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    const c0 = bytes[12];
    const c1 = bytes[13];
    const c2 = bytes[14];
    const c3 = bytes[15];
    if (c0 === 0x56 && c1 === 0x50 && c2 === 0x38 && c3 === 0x58) {
      const width = 1 + (bytes[24] | (bytes[25] << 8) | (bytes[26] << 16));
      const height = 1 + (bytes[27] | (bytes[28] << 8) | (bytes[29] << 16));
      return width > 0 && height > 0 ? { width, height } : null;
    }
    if (c0 === 0x56 && c1 === 0x50 && c2 === 0x38 && c3 === 0x4c && bytes[20] === 0x2f) {
      const b0 = bytes[21];
      const b1 = bytes[22];
      const b2 = bytes[23];
      const b3 = bytes[24];
      const width = 1 + (b0 | ((b1 & 0x3f) << 8));
      const height = 1 + (((b1 & 0xc0) >> 6) | (b2 << 2) | ((b3 & 0x0f) << 10));
      return width > 0 && height > 0 ? { width, height } : null;
    }
    if (
      c0 === 0x56 &&
      c1 === 0x50 &&
      c2 === 0x38 &&
      c3 === 0x20 &&
      bytes[23] === 0x9d &&
      bytes[24] === 0x01 &&
      bytes[25] === 0x2a
    ) {
      const width = view.getUint16(26, true) & 0x3fff;
      const height = view.getUint16(28, true) & 0x3fff;
      return width > 0 && height > 0 ? { width, height } : null;
    }
    return null;
  }

  // BMP.
  if (len >= 26 && bytes[0] === 0x42 && bytes[1] === 0x4d) {
    const dibSize = view.getUint32(14, true);
    if (dibSize >= 40) {
      const width = Math.abs(view.getInt32(18, true));
      const height = Math.abs(view.getInt32(22, true));
      return width > 0 && height > 0 ? { width, height } : null;
    }
    if (dibSize === 12) {
      const width = view.getUint16(18, true);
      const height = view.getUint16(20, true);
      return width > 0 && height > 0 ? { width, height } : null;
    }
    return null;
  }

  // JPEG: walk markers until SOF.
  if (bytes[0] === 0xff && bytes[1] === 0xd8) {
    let offset = 2;
    while (offset < len) {
      if (bytes[offset] !== 0xff) {
        offset += 1;
        continue;
      }
      while (offset < len && bytes[offset] === 0xff) offset += 1;
      if (offset >= len) break;
      const marker = bytes[offset];
      offset += 1;
      if (marker === 0x00 || marker === 0xd9 || marker === 0xda) break;
      if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) continue;
      if (offset + 2 > len) break;
      const segLen = view.getUint16(offset, false);
      if (segLen < 2) break;
      const isSof =
        (marker >= 0xc0 && marker <= 0xc3) ||
        (marker >= 0xc5 && marker <= 0xc7) ||
        (marker >= 0xc9 && marker <= 0xcb) ||
        (marker >= 0xcd && marker <= 0xcf);
      if (isSof && offset + 7 <= len) {
        const height = view.getUint16(offset + 3, false);
        const width = view.getUint16(offset + 5, false);
        return width > 0 && height > 0 ? { width, height } : null;
      }
      offset += segLen;
    }
  }

  return null;
}

async function probeImageDimensions(blob) {
  try {
    const buffer = await blob.slice(0, HEADER_PROBE_BYTES).arrayBuffer();
    return parseImageDimensions(new Uint8Array(buffer));
  } catch {
    return null;
  }
}

function resizePlan(width, height, maxBytes = MAX_PAGE_BYTES) {
  const w = Math.max(0, Math.floor(Number(width) || 0));
  const h = Math.max(0, Math.floor(Number(height) || 0));
  if (!w || !h) return null;
  const pixels = w * h;
  if (!Number.isFinite(pixels) || pixels > MAX_SOURCE_PIXELS) {
    return { reject: true, reason: 'Image dimensions exceed safety limit' };
  }
  const bytes = pixels * 4;
  if (bytes <= maxBytes) return { resize: false, width: w, height: h };
  const scale = Math.sqrt(maxBytes / bytes) * 0.99;
  let targetWidth = Math.max(1, Math.floor(w * scale));
  let targetHeight = Math.max(1, Math.floor(h * scale));
  while (targetWidth * targetHeight * 4 > maxBytes && (targetWidth > 1 || targetHeight > 1)) {
    if (targetWidth >= targetHeight && targetWidth > 1) targetWidth -= 1;
    else if (targetHeight > 1) targetHeight -= 1;
  }
  return { resize: true, width: targetWidth, height: targetHeight };
}

async function decodeResized(blob, width, height) {
  const plan = resizePlan(width, height, MAX_PAGE_BYTES);
  if (!plan || plan.reject) {
    throw new Error(plan && plan.reason ? plan.reason : 'Image exceeds memory budget');
  }
  const bitmap = await createImageBitmap(blob, {
    resizeWidth: plan.width,
    resizeHeight: plan.height,
    resizeQuality: 'high',
  });
  if (byteSize(bitmap) > MAX_PAGE_BYTES) {
    closeBitmap(bitmap);
    throw new Error('Image exceeds memory budget');
  }
  return bitmap;
}

async function decodeBlobWithBudget(blob, hintDims = null) {
  if (!blob || blob.size > MAX_COMPRESSED_BYTES) {
    throw new Error('Image exceeds memory budget');
  }
  const dims = hintDims || (await probeImageDimensions(blob));
  if (dims) {
    const plan = resizePlan(dims.width, dims.height, MAX_PAGE_BYTES);
    if (plan && plan.reject) throw new Error(plan.reason);
    if (plan && plan.resize) return await decodeResized(blob, dims.width, dims.height);
  }
  const bitmap = await createImageBitmap(blob);
  if (byteSize(bitmap) <= MAX_PAGE_BYTES) return bitmap;
  const actualW = bitmap.width;
  const actualH = bitmap.height;
  closeBitmap(bitmap);
  return await decodeResized(blob, actualW, actualH);
}

async function fetchBitmap(url, hintDims = null) {
  const response = await fetch(url, { credentials: 'same-origin' });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  const contentLength = Number(response.headers.get('content-length'));
  if (Number.isFinite(contentLength) && contentLength > MAX_COMPRESSED_BYTES) {
    if (response.body && typeof response.body.cancel === 'function') {
      response.body.cancel().catch(() => {});
    }
    throw new Error('Image exceeds memory budget');
  }
  const blob = await response.blob();
  return await decodeBlobWithBudget(blob, hintDims);
}

function hintDimensions(entry) {
  const width = Number(entry && entry.width);
  const height = Number(entry && entry.height);
  return Number.isFinite(width) && width > 0 && Number.isFinite(height) && height > 0
    ? { width, height }
    : null;
}

async function resolvePage(page) {
  const key = String(page.key || '');
  if (page.bitmap) {
    if (!store(key, page.bitmap)) throw new Error('Image exceeds memory budget');
    return page.bitmap;
  }
  if (ring.has(key)) {
    const record = ring.get(key);
    if (record && record.bitmap) return record.bitmap;
  }
  const drawn = lastDrawn.find((item) => item.key === key && item.bitmap);
  if (drawn) return drawn.bitmap;
  if (page.url) {
    const bitmap = await fetchBitmap(page.url, hintDimensions(page));
    if (!store(key, bitmap)) throw new Error('Image exceeds memory budget');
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
  activeShow.clear();
  try {
    for (const page of pages) {
      const key = page.key || `${workId}:${page.idx}`;
      try {
        const bitmap = await resolvePage({ ...page, key });
        if (bitmap) {
          activeShow.add(bitmap);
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
    activeShow.clear();
    flushDeferredCloses();
    drawLayout(layout);
  } finally {
    activeShow.clear();
    flushDeferredCloses();
  }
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
    if (ring.has(key) || lastDrawn.some((drawn) => drawn.key === key && drawn.bitmap)) continue;
    try {
      const bitmap = await fetchBitmap(item.url, hintDimensions(item));
      store(key, bitmap, { bestEffort: true });
    } catch {
      post({ type: 'prefetch-error', key });
    }
  }
  post({ type: 'stats', stats: stats() });
}

function handleClear() {
  const closed = new Set();
  for (const source of [bitmaps.values(), deferredClose, activeShow, lastDrawn.map((item) => item && item.bitmap)]) {
    for (const bitmap of source) {
      if (bitmap && !closed.has(bitmap)) {
        closed.add(bitmap);
        closeBitmap(bitmap);
      }
    }
  }
  bitmaps.clear();
  deferredClose.clear();
  activeShow.clear();
  ring.clear();
  lastDrawn = [];
  lastLayout = null;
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
