// DOM-free numeric and ImageBitmap helpers shared by Watch/Read readers and
// dedicated Web Workers. Safe to import in Node tests and worker contexts.

export function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

export function clamp01(value) {
  return Math.max(0, Math.min(1, finite(value, 0)));
}

export function clampInt(value, min, max) {
  return Math.max(min, Math.min(max, Math.round(finite(value, min))));
}

export function clampPage(page, pageCount) {
  const count = Math.max(0, Math.floor(finite(pageCount, 0)));
  if (count === 0) return 0;
  return Math.max(0, Math.min(count - 1, Math.floor(finite(page, 0))));
}

export function closeBitmap(bitmap) {
  if (!bitmap || typeof bitmap.close !== 'function') return;
  try {
    bitmap.close();
  } catch {
    /* already closed or detached */
  }
}

function snapToDpr(value, dpr) {
  return Math.round(value * dpr) / dpr;
}

/**
 * Compute destination canvas rectangles (CSS pixels) for fixed-page single or
 * dual-page spread layouts. Dual-page spreads are always glued flush at a
 * shared center seam with zero gap, independent of viewport width or zoom.
 */
export function computeSpreadDrawRects(items, layout = {}) {
  const list = Array.isArray(items) ? items : [];
  const cssWidth = Math.max(1, finite(layout.canvasWidth, 1));
  const cssHeight = Math.max(1, finite(layout.canvasHeight, 1));
  const fit = layout.fit === 'cover' ? 'cover' : 'contain';
  const zoom = Math.max(0.1, finite(layout.zoom, 1));
  const panX = finite(layout.panX, 0);
  const panY = finite(layout.panY, 0);
  const dpr = Math.min(2, Math.max(1, finite(layout.dpr, 1)));

  const leftIndex = list.findIndex((item) => item && item.slot === 'left');
  const rightIndex = list.findIndex((item) => item && item.slot === 'right');
  const rects = new Array(list.length);

  if (leftIndex !== -1 && rightIndex !== -1) {
    const left = list[leftIndex];
    const right = list[rightIndex];
    const bwL = Math.max(1, finite(left.width, 1));
    const bhL = Math.max(1, finite(left.height, 1));
    const bwR = Math.max(1, finite(right.width, 1));
    const bhR = Math.max(1, finite(right.height, 1));
    const aspectL = bwL / bhL;
    const aspectR = bwR / bhR;
    const totalAspect = aspectL + aspectR;
    const scaleX = cssWidth / totalAspect;
    const scaleY = cssHeight;
    const baseHeight = fit === 'cover' ? Math.max(scaleX, scaleY) : Math.min(scaleX, scaleY);
    const drawHeight = baseHeight * zoom;
    const dwL = drawHeight * aspectL;
    const dwR = drawHeight * aspectR;
    const totalWidth = dwL + dwR;
    const seam = snapToDpr((cssWidth - totalWidth) / 2 + dwL + panX, dpr);
    const dy = (cssHeight - drawHeight) / 2 + panY;
    rects[leftIndex] = { x: seam - dwL, y: dy, w: dwL, h: drawHeight };
    rects[rightIndex] = { x: seam, y: dy, w: dwR, h: drawHeight };
  }

  for (let i = 0; i < list.length; i += 1) {
    if (rects[i]) continue;
    const item = list[i];
    const bw = Math.max(1, finite(item && item.width, 1));
    const bh = Math.max(1, finite(item && item.height, 1));
    const slot = item && item.slot;
    const isHalf = slot === 'left' || slot === 'right';
    const slotW = isHalf ? Math.max(1, cssWidth / 2) : cssWidth;
    const slotX = slot === 'right' ? cssWidth / 2 : 0;
    const scaleX = slotW / bw;
    const scaleY = cssHeight / bh;
    const base = fit === 'cover' ? Math.max(scaleX, scaleY) : Math.min(scaleX, scaleY);
    const scale = base * zoom;
    const dw = bw * scale;
    const dh = bh * scale;
    const dy = (cssHeight - dh) / 2 + panY;
    let dx;
    if (slot === 'left') {
      const seam = snapToDpr(cssWidth / 2 + panX, dpr);
      dx = seam - dw;
    } else if (slot === 'right') {
      dx = snapToDpr(cssWidth / 2 + panX, dpr);
    } else {
      dx = slotX + (slotW - dw) / 2 + panX;
    }
    rects[i] = { x: dx, y: dy, w: dw, h: dh };
  }

  return rects;
}
