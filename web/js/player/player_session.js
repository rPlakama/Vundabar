// Vundabar Web Shell — playback session lease + PlaybackInfo transport.
//
// The transcode manager parks an idle FFmpeg child after ~90 s but keeps the
// lightweight session metadata alive for 30 min; heartbeat + segment requests
// refresh that lease. Pausing/unpausing and seeking never stop the session, so
// a parked child respawns transparently on the next segment request. This
// module keeps a lightweight 15 s heartbeat while the page is visible, releases
// the session reliably on exit, and is the single place that knows the
// PlaybackInfo/session API calls.

import {
  getPlaybackInfo,
  heartbeatSession,
  stopSession,
} from '../spaces/watch/api_watch.js';
import { playbackError } from './player_recovery.js';

export const SESSION_HEARTBEAT_MS = 15_000;
export const PLAYBACK_INFO_TIMEOUT_MS = 20_000;

function sessionIdFrom(info) {
  if (!info) return null;
  return (info.hls && info.hls.session_id) || info.session_id || null;
}

export class PlaybackSession {
  /** @param {{ itemId: number, onExpired?: (id: string) => void }} options */
  constructor({ itemId, onExpired } = {}) {
    this.itemId = Number(itemId);
    this.onExpired = typeof onExpired === 'function' ? onExpired : null;
    this._id = null;
    this._timer = 0;
    this._destroyed = false;
    this._onVisibility = () => {
      if (this._visible()) this._beat();
    };
    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
      document.addEventListener('visibilitychange', this._onVisibility);
    }
  }

  get id() {
    return this._id;
  }

  /**
   * Fetch a fresh PlaybackInfo plan (may create a new HLS session record).
   * Bounded by a deadline so a stalled negotiation cannot leave the player in
   * `loading` forever; aborts are reported as recoverable timeout failures.
   */
  async request(body) {
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    const timer = controller ? setTimeout(() => controller.abort(), PLAYBACK_INFO_TIMEOUT_MS) : 0;
    try {
      return await getPlaybackInfo(this.itemId, body, controller ? { signal: controller.signal } : {});
    } catch (error) {
      if (controller && error && (error.code === 'aborted' || error.name === 'AbortError')) {
        throw playbackError('timeout', 'The server took too long to prepare playback.');
      }
      throw error;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  /** Adopt the session returned by a successful PlaybackInfo response. */
  adopt(info) {
    if (this._destroyed) return;
    const next = sessionIdFrom(info);
    if (next === this._id) {
      this._schedule();
      return;
    }
    this._clearTimer();
    this._id = next;
    this._schedule();
  }

  /**
   * Release a session returned by a superseded PlaybackInfo response without
   * disturbing the adopted session (a stale negotiation may still have created
   * a server-side lease that must be freed).
   */
  discard(info) {
    const id = sessionIdFrom(info);
    if (!id) return Promise.resolve(false);
    if (id === this._id) return this.stop({ keepalive: false });
    return stopSession(id, { keepalive: false });
  }

  /**
   * Stop and forget the active session. Uses a keepalive request on explicit
   * exit so refresh/navigation still releases a transcode slot.
   */
  stop({ keepalive = false } = {}) {
    this._clearTimer();
    const id = this._id;
    this._id = null;
    if (!id) return Promise.resolve(false);
    return stopSession(id, { keepalive });
  }

  /** Final player teardown: stop the session in a way that survives unload. */
  prepareExit() {
    return this.stop({ keepalive: true });
  }

  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    if (typeof document !== 'undefined' && typeof document.removeEventListener === 'function') {
      document.removeEventListener('visibilitychange', this._onVisibility);
    }
    this.stop({ keepalive: true });
  }

  _visible() {
    return typeof document === 'undefined' || document.visibilityState !== 'hidden';
  }

  _clearTimer() {
    if (this._timer) {
      clearInterval(this._timer);
      this._timer = 0;
    }
  }

  _schedule() {
    this._clearTimer();
    if (!this._id || this._destroyed) return;
    this._timer = setInterval(() => this._beat(), SESSION_HEARTBEAT_MS);
  }

  _beat() {
    if (!this._id || this._destroyed || !this._visible()) return;
    const id = this._id;
    heartbeatSession(id).catch((error) => {
      if (this._destroyed || id !== this._id) return;
      const status = Number(error && error.status) || 0;
      if (status === 404 && this.onExpired) {
        try {
          this.onExpired(id);
        } catch {
          /* ignore */
        }
      }
    });
  }
}

export default PlaybackSession;
