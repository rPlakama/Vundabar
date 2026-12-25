// Vundabar Web Shell — throttled playback progress sync for the Watch player.
//
// The engine delegates all progress writes here:
//   - Periodic sync while playing (every 10 s, driven by `notePlaying()` on
//     `timeupdate`), debounced sync after pause/seek (`schedule()`).
//   - `flush({ beacon: true })` on exit/pagehide uses `api.sendBeacon` (keepalive
//     fetch + CSRF header in core) so the final position survives navigation.
//   - Offline (or failed transient network writes) are queued through the
//     offline ledger (`ledger.queueProgress('watch', itemId, payload)`) and
//     replayed silently when connectivity returns.
//   - Deduplicates identical payloads; 4xx responses are not queued (invalid
//     writes would only loop).

import { api } from '../core/api.js';
import { sendProgressBeacon, updateProgress } from '../spaces/watch/api_watch.js';

export const PROGRESS_SYNC_MS = 10_000;
export const SEEK_SYNC_DEBOUNCE_MS = 600;

export class ProgressSync {
  /**
   * @param {{
   *   itemId: number,
   *   getPositionMs: () => number,
   *   getDurationMs: () => number,
   *   hasData: () => boolean,
   *   isCompleted: () => boolean,
   *   hasPositioned?: () => boolean,
   * }} options
   */
  constructor({ itemId, getPositionMs, getDurationMs, hasData, isCompleted, hasPositioned } = {}) {
    this.itemId = Number(itemId);
    this.getPositionMs = typeof getPositionMs === 'function' ? getPositionMs : () => 0;
    this.getDurationMs = typeof getDurationMs === 'function' ? getDurationMs : () => 0;
    this.hasData = typeof hasData === 'function' ? hasData : () => true;
    this.isCompleted = typeof isCompleted === 'function' ? isCompleted : () => false;
    this.hasPositioned = typeof hasPositioned === 'function' ? hasPositioned : () => false;
    this._timer = 0;
    this._lastSyncAt = 0;
    this._lastSent = '';
    this._exited = false;
    this._destroyed = false;
  }

  /** Called on `timeupdate` while playing; sends at most once per 10 s. */
  notePlaying() {
    if (this._destroyed || this._exited || this.isCompleted()) return;
    const now = Date.now();
    if (now - this._lastSyncAt < PROGRESS_SYNC_MS) return;
    this._lastSyncAt = now;
    void this.flush({ beacon: false });
  }

  /** Debounced sync after pause/seek/ended-adjacent transitions. */
  schedule(delay = SEEK_SYNC_DEBOUNCE_MS) {
    if (this._destroyed || this._exited || this.isCompleted()) return;
    clearTimeout(this._timer);
    this._timer = setTimeout(() => {
      this._timer = 0;
      void this.flush({ beacon: false });
    }, delay);
  }

  cancelScheduled() {
    clearTimeout(this._timer);
    this._timer = 0;
  }

  /**
   * Write progress now. Never throws.
   * @param {{ positionMs?: number, watched?: boolean|null, beacon?: boolean, force?: boolean }} options
   */
  async flush({ positionMs, watched = null, beacon = false, force = false } = {}) {
    if (this._destroyed && !beacon) return;
    if (!Number.isFinite(this.itemId) || this.itemId <= 0) return;
    const durationMs = Math.round(Number(this.getDurationMs()) || 0);
    let position = positionMs !== undefined ? Number(positionMs) : Number(this.getPositionMs());
    position = Math.max(0, Math.round(Number.isFinite(position) ? position : 0));
    if (durationMs > 0) position = Math.min(position, durationMs);
    const payload = { position_ms: position };
    if (durationMs > 0) payload.duration_ms = durationMs;
    if (watched !== null && watched !== undefined) payload.watched = !!watched;
    const key = JSON.stringify(payload);
    if (!force && key === this._lastSent) return;
    this._lastSent = key;

    const offline = typeof api.getConnectionState === 'function' && api.getConnectionState() === 'offline';
    if (offline) {
      await this._queueOffline(payload);
      return;
    }
    if (beacon) {
      let sent = false;
      try {
        sent = sendProgressBeacon(this.itemId, payload);
      } catch {
        sent = false;
      }
      if (!sent) await this._queueOffline(payload);
      return;
    }
    try {
      await updateProgress(this.itemId, payload);
    } catch (error) {
      const status = error && Number(error.status);
      if (Number.isFinite(status) && status >= 400 && status < 500) return;
      await this._queueOffline(payload);
    }
  }

  /**
   * Flush the final position for exit/pagehide and stop timers.
   * Idempotent; beacon dispatch is synchronous when online.
   */
  prepareExit() {
    if (this._exited) return;
    this._exited = true;
    this.cancelScheduled();
    // Exiting without ever advancing playback (e.g. autoplay blocked by the
    // browser, or the viewer closed the player immediately) must not overwrite
    // a saved resume position with 0. A position > 0 or an explicit seek (even
    // back to 0) is real playback state and must flush; finishing the item
    // flushes its watched reset through `_onEnded` as a beacon.
    const position = Math.round(Number(this.getPositionMs()) || 0);
    if ((position > 0 || this.hasPositioned()) && !this.isCompleted() && this.hasData()) {
      void this.flush({ beacon: true });
    }
  }

  destroy() {
    this.cancelScheduled();
    this._destroyed = true;
  }

  async _queueOffline(payload) {
    try {
      const mod = await import('../core/offline_ledger.js');
      if (mod && mod.ledger && typeof mod.ledger.queueProgress === 'function') {
        await mod.ledger.queueProgress('watch', this.itemId, payload);
      }
    } catch {
      /* offline queue unavailable — the next sync will retry */
    }
  }
}

export default ProgressSync;
