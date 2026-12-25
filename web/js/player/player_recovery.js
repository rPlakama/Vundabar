// Vundabar Web Shell — playback failure classification and bounded recovery
// policy for `PlaybackEngine`.
//
// The engine owns the retry counters; this module is pure so the decision
// matrix can be unit-tested without a DOM or network. Failures are classified
// by the loader/transport that produced them (`kind`, `status`,
// `details.state`) so recovery can distinguish a transient network drop from
// unsupported media, an expired transcode session, or a broken hardware
// encoder.

export const RECOVERY_ACTIONS = Object.freeze({
  IGNORE: 'ignore',
  RENEW: 'renew',
  TRANSCODE: 'transcode',
  SOFTWARE: 'software',
  FAIL: 'fail',
});

/** Build a typed playback failure without leaking transport specifics. */
export function playbackError(kind, message, extra = {}) {
  const error = new Error(message || 'Playback failed.');
  error.kind = kind;
  if (extra.status !== undefined) error.status = extra.status;
  if (extra.details !== undefined) error.details = extra.details;
  if (extra.name) error.name = extra.name;
  return error;
}

/**
 * Normalize a loader/video/transport error into one recovery class.
 * @param {any} error
 * @returns {'abort'|'session'|'auth'|'transcode'|'capacity'|'quota'|'timeout'|'network'|'server'|'media'|'unsupported'|'http'|'unknown'}
 */
export function classifyPlaybackFailure(error) {
  if (!error) return 'unknown';
  if (error.name === 'AbortError' || error.code === 20) return 'abort';
  if (error.code === 'aborted') return 'abort';
  if (error.code === 'network_error') return 'network';
  const kind = typeof error.kind === 'string' ? error.kind : '';
  if (kind === 'abort') return 'abort';
  const status = Number(error.status) || 0;
  const state = String((error.details && error.details.state) || error.state || '');
  if (kind === 'session' || (status === 404 && state === 'expired')) return 'session';
  if (kind === 'auth' || status === 401 || status === 403) return 'auth';
  if (kind === 'transcode' || (status === 503 && state === 'failed')) return 'transcode';
  if (kind === 'capacity' || (status === 503 && (state === 'starting' || state === 'at_capacity'))) return 'capacity';
  if (kind === 'quota' || error.name === 'QuotaExceededError') return 'quota';
  if (kind === 'timeout' || kind === 'startup_timeout') return 'timeout';
  if (kind === 'network') return 'network';
  if (kind === 'media' || error.name === 'MediaError') return 'media';
  if (kind === 'unsupported') return 'unsupported';
  if (kind === 'server' || status >= 500) return 'server';
  if (status >= 400) return 'http';
  if (error.name === 'TypeError') return 'network';
  return 'unknown';
}

/**
 * Decide the next recovery step. Only one action is allowed per class unless
 * the failure itself changed tier (hardware -> software, or copy -> transcode).
 * @param {any} error
 * @param {{ tier?: string, forceTranscode?: boolean, attempts?: object }} context
 * @returns {{ action: string, kind: string, delayMs: number, reason: string }}
 */
export function decideRecovery(error, context = {}) {
  const kind = classifyPlaybackFailure(error);
  const tier = String(context.tier || '');
  const attempts = context.attempts || {};
  const count = (key) => Math.max(0, Number(attempts[key]) || 0);
  const base = { kind, delayMs: 0, reason: '' };
  if (kind === 'abort') return { ...base, action: RECOVERY_ACTIONS.IGNORE };
  if (kind === 'auth' || kind === 'http' || kind === 'capacity') {
    return { ...base, action: RECOVERY_ACTIONS.FAIL };
  }
  if (kind === 'session') {
    if (count('sessionRenewals') < 2) {
      return { ...base, action: RECOVERY_ACTIONS.RENEW, reason: 'session-expired' };
    }
    return { ...base, action: RECOVERY_ACTIONS.FAIL };
  }
  if (kind === 'network' || kind === 'timeout' || kind === 'server' || kind === 'quota') {
    if (count('reconnects') < 1) {
      return {
        ...base,
        action: RECOVERY_ACTIONS.RENEW,
        delayMs: kind === 'server' ? 600 : 350,
        reason: 'reconnect',
      };
    }
    return { ...base, action: RECOVERY_ACTIONS.FAIL };
  }
  if (kind === 'transcode') {
    if (tier === 'hw_transcode' && count('softwareFallbacks') < 1) {
      return { ...base, action: RECOVERY_ACTIONS.SOFTWARE, reason: 'hardware-transcode-failed' };
    }
    return { ...base, action: RECOVERY_ACTIONS.FAIL };
  }
  if (kind === 'media' || kind === 'unsupported') {
    if (kind === 'media' && context.afterBackgroundReturn && count('reconnects') < 1) {
      return { ...base, action: RECOVERY_ACTIONS.RENEW, delayMs: 150, reason: 'reconnect' };
    }
    if (tier === 'hw_transcode' && count('softwareFallbacks') < 1) {
      return { ...base, action: RECOVERY_ACTIONS.SOFTWARE, reason: 'hardware-decode-failed' };
    }
    if (tier && tier !== 'sw_transcode' && !context.forceTranscode && count('transcodeFallbacks') < 1) {
      return { ...base, action: RECOVERY_ACTIONS.TRANSCODE, reason: 'transcode-fallback' };
    }
    return { ...base, action: RECOVERY_ACTIONS.FAIL };
  }
  return { ...base, action: RECOVERY_ACTIONS.FAIL };
}

/** Fresh per-item attempt state. Call on manual retry and after a clean start. */
export function createRecoveryAttempts() {
  return {
    reconnects: 0,
    sessionRenewals: 0,
    transcodeFallbacks: 0,
    softwareFallbacks: 0,
  };
}

/** User-facing copy for a terminal failure class. */
export function failureMessage(kind) {
  switch (kind) {
    case 'auth':
      return 'Your session no longer has access to this title. Sign in again or go back to the library.';
    case 'capacity':
      return 'The server is busy starting a transcode. Wait a moment, then try again.';
    case 'session':
      return 'The playback session expired. Retry to start a fresh stream at this position.';
    case 'transcode':
      return 'The server could not produce a playable stream for this title.';
    case 'quota':
      return 'The browser ran out of buffer space for this video. Retry or lower the quality.';
    case 'network':
    case 'timeout':
    case 'server':
      return 'The connection to the server was interrupted. Retry when the network is stable.';
    case 'media':
    case 'unsupported':
      return 'This browser could not decode the video. Try a lower quality or another browser.';
    case 'http':
      return 'The playback request was rejected by the server.';
    default:
      return 'Playback failed. Retry, or go back and choose another title.';
  }
}
