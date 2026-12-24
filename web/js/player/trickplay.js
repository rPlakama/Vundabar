// Vundabar Web Shell — trickplay hover preview for the player timeline.
//
// Loads `GET /watch/items/:id/trickplay` once per player mount. When
// `available` is true, hovering/dragging the timeline computes the sprite sheet
// and tile:
//   sheet  = min(count-1, floor(seconds / (interval_secs * cols * rows)))
//   tile   = floor(seconds / interval_secs) % (cols * rows)
//   row    = floor(tile / cols); col = tile % cols
// and offsets the sprite `<img>` by `(-col * tile_width, -row * tile_height)`
// inside the fixed-size preview frame. The preview box is clamped within the
// timeline width and the time label reflects the hovered position.
// If the manifest is unavailable (`available: false`) or fails to load, preview
// is skipped gracefully — the player still shows its own scrub time label.

import { formatDuration } from '../core/components.js';
import { getTrickplay } from '../spaces/watch/api_watch.js';

export function createTrickplay({ itemId, previewEl, imgEl, timeEl, getTimelineRect, getDurationMs } = {}) {
  let manifest = null;
  let destroyed = false;
  let currentSrc = '';

  async function load() {
    try {
      const data = await getTrickplay(itemId);
      if (destroyed) return false;
      const tiles = Array.isArray(data && data.tiles) ? data.tiles : [];
      const usable =
        data &&
        data.available !== false &&
        tiles.length > 0 &&
        Number(data.cols) > 0 &&
        Number(data.rows) > 0 &&
        Number(data.interval_secs) > 0;
      manifest = usable ? data : null;
      return usable;
    } catch {
      manifest = null;
      return false;
    }
  }

  function available() {
    return !!manifest;
  }

  function hide() {
    if (!previewEl || previewEl.hidden) return;
    previewEl.hidden = true;
    previewEl.classList.remove('is-visible');
  }

  /**
   * Show the preview for `timeMs`, positioned around `clientX` (px, viewport).
   * Hides itself when the manifest is unavailable or lacks a tile.
   */
  function show(timeMs, clientX) {
    if (destroyed || !manifest || !previewEl || !imgEl || !timeEl) {
      hide();
      return;
    }
    const rect = typeof getTimelineRect === 'function' ? getTimelineRect() : null;
    if (!rect || rect.width <= 0) {
      hide();
      return;
    }
    const totalMs = Math.max(0, Number(typeof getDurationMs === 'function' ? getDurationMs() : 0) || 0);
    const clamped = Math.max(0, Math.min(Number(timeMs) || 0, totalMs > 0 ? totalMs : Number(timeMs) || 0));
    const interval = Math.max(0.001, Number(manifest.interval_secs) || 5);
    const cols = Math.max(1, Number(manifest.cols) || 1);
    const rows = Math.max(1, Number(manifest.rows) || 1);
    const perSheet = cols * rows;
    const tiles = manifest.tiles;
    const sheetCount = Math.max(1, Math.min(tiles.length, Number(manifest.count) || tiles.length));
    const seconds = clamped / 1000;
    const sheetIndex = Math.min(sheetCount - 1, Math.max(0, Math.floor(seconds / (interval * perSheet))));
    const tile = tiles[sheetIndex] || tiles[tiles.length - 1];
    if (!tile || !tile.url) {
      hide();
      return;
    }
    const tileInSheet = Math.floor(seconds / interval) % perSheet;
    const row = Math.floor(tileInSheet / cols) % rows;
    const col = tileInSheet % cols;
    const tileWidth = Math.max(1, Number(manifest.tile_width) || 160);
    const tileHeight = Math.max(1, Number(manifest.tile_height) || 90);

    if (currentSrc !== tile.url) {
      currentSrc = tile.url;
      imgEl.src = tile.url;
    }
    imgEl.alt = '';
    imgEl.style.transform = `translate(${-col * tileWidth}px, ${-row * tileHeight}px)`;
    previewEl.style.setProperty('--trickplay-w', `${tileWidth}px`);
    previewEl.style.setProperty('--trickplay-h', `${tileHeight}px`);
    timeEl.textContent = formatDuration(clamped);

    const rawX = typeof clientX === 'number' ? clientX - rect.left : rect.width * (totalMs > 0 ? clamped / totalMs : 0);
    const half = Math.min(tileWidth / 2 + 8, rect.width / 2);
    const x = Math.max(half, Math.min(rect.width - half, rawX));
    previewEl.style.left = `${Math.round(x)}px`;
    previewEl.hidden = false;
    previewEl.classList.add('is-visible');
  }

  function destroy() {
    destroyed = true;
    manifest = null;
    hide();
  }

  return { load, available, show, hide, destroy };
}

export default createTrickplay;
