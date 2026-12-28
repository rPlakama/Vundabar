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
