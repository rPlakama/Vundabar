// Vundabar Web Shell — QR code sign-in panel for `/login`.
// Uses `POST /api/v1/auth/qr/start` and polls `POST /api/v1/auth/qr/redeem`
// every 2 seconds. Never persists secrets to localStorage; on approval calls
// `onApproved(res)` so the caller finishes cookie-backed auth.

import { api } from './api.js';
import { el, button, clearChildren, formatDuration } from './components.js';
import { errorMessage, focusElement, createFormAlert } from './auth_form.js';
import { createQrSvg } from './qr_svg.js';

const QR_POLL_INTERVAL_MS = 2000;
const QR_RATE_LIMIT_BACKOFF_MS = 5000;
const QR_DEFAULT_TTL_SECS = 300;
const QR_TRANSIENT_STATUS_THRESHOLD = 2;
const QR_DEVICE_LABEL = 'Vundabar Web';

function formatPairingCode(raw) {
  const clean = String(raw || '').trim().toUpperCase().replace(/\s+/g, '');
  if (clean.length === 6) return `${clean.slice(0, 3)} ${clean.slice(3)}`;
  return clean;
}

export function buildQrPairUri(pairId, userCode) {
  const origin =
    typeof globalThis.location !== 'undefined' && typeof globalThis.location.origin === 'string'
      ? globalThis.location.origin
      : '';
  if (!/^https?:\/\//i.test(origin)) {
    throw new Error('QR sign-in requires an HTTP or HTTPS origin.');
  }
  return `vundabar-qr://pair?v=1&server=${encodeURIComponent(origin)}&id=${encodeURIComponent(pairId)}&code=${encodeURIComponent(userCode)}`;
}

function resolveQrExpiryMs(res) {
  if (res && Number.isFinite(Number(res.ttl_secs)) && Number(res.ttl_secs) > 0) {
    return Date.now() + Number(res.ttl_secs) * 1000;
  }
  if (res && typeof res.expires_at === 'number' && Number.isFinite(res.expires_at) && res.expires_at > Date.now()) {
    return res.expires_at;
  }
  if (res && typeof res.expires_at === 'string') {
    const parsed = Date.parse(res.expires_at);
    if (Number.isFinite(parsed) && parsed > Date.now()) return parsed;
  }
  return Date.now() + QR_DEFAULT_TTL_SECS * 1000;
}

export function createQrLoginPanel(state, { onBack, onApproved }) {
  const panel = el('div', {
    class: 'qr-login-panel',
    id: 'qr-login-panel',
    role: 'region',
    'aria-label': 'Sign in with QR code',
  });
  const stage = el('div', { class: 'qr-login-stage' });
  const alert = createFormAlert('qr-login-error', 'qr-login-alert');
  const statusText = el('p', {
    class: 'qr-login-status',
    role: 'status',
    'aria-live': 'polite',
  });
  const countdownText = el('p', { class: 'qr-login-countdown' });
  const retryBtn = button({
    label: 'Generate new code',
    variant: 'filled',
    icon: 'refresh',
    id: 'qr-login-retry',
    onClick: () => {
      void startSession();
    },
  });
  retryBtn.hidden = true;
  const backBtn = button({
    label: 'Back to password sign-in',
    variant: 'text',
    icon: 'back',
    id: 'qr-login-back',
    onClick: () => {
      cleanup();
      onBack();
    },
  });
  const actions = el('div', { class: 'qr-login-actions' }, retryBtn, backBtn);

  panel.append(
    el(
      'p',
      { class: 'qr-login-instructions' },
      'Open Vundabar on your signed-in phone, scan this code, or enter the pairing code below.',
    ),
    stage,
    statusText,
    countdownText,
    alert.node,
    actions,
  );

  let generation = 0;
  let pollTimer = 0;
  let countdownTimer = 0;
  let requestAbort = null;
  let active = true;
  let expiresAtMs = 0;
  let pairId = '';
  let pollSecret = '';
  let transientFailures = 0;

  function setStatus(msg) {
    if (statusText.textContent !== msg) statusText.textContent = msg;
  }

  function abortPendingRequest() {
    if (!requestAbort) return;
    const ctrl = requestAbort;
    requestAbort = null;
    try {
      ctrl.abort();
    } catch {
      /* ignore */
    }
  }

  function createRequestController() {
    abortPendingRequest();
    if (typeof AbortController !== 'function') return null;
    const ctrl = new AbortController();
    requestAbort = ctrl;
    return ctrl;
  }

  function clearTimers() {
    if (pollTimer) {
      clearTimeout(pollTimer);
      pollTimer = 0;
    }
    if (countdownTimer) {
      clearInterval(countdownTimer);
      countdownTimer = 0;
    }
  }

  function handleKeyDown(event) {
    if (!active || state.disposed || state.submitting) return;
    if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey) return;
    if (
      typeof document !== 'undefined' &&
      typeof document.querySelector === 'function' &&
      document.querySelector('dialog[open], .menu[role="menu"]')
    ) {
      return;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      cleanup();
      onBack();
    }
  }

  if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
    document.addEventListener('keydown', handleKeyDown);
  }

  function cleanup() {
    if (!active) return;
    active = false;
    generation += 1;
    clearTimers();
    abortPendingRequest();
    pairId = '';
    pollSecret = '';
    transientFailures = 0;
    stage.removeAttribute('aria-busy');
    if (typeof document !== 'undefined' && typeof document.removeEventListener === 'function') {
      document.removeEventListener('keydown', handleKeyDown);
    }
  }

  function isCurrent(gen) {
    return active && !state.disposed && gen === generation;
  }

  function showTerminal(message, { isError = false, showRetry = true } = {}) {
    clearTimers();
    abortPendingRequest();
    pairId = '';
    pollSecret = '';
    transientFailures = 0;
    stage.removeAttribute('aria-busy');
    clearChildren(stage);
    setStatus('');
    countdownText.textContent = '';
    if (isError) {
      alert.show(message, false);
    } else {
      alert.clear();
      setStatus(message);
    }
    retryBtn.hidden = !showRetry;
    if (showRetry && typeof document !== 'undefined') {
      const focused = document.activeElement;
      const focusLost = !focused || focused === document.body || focused.isConnected === false;
      if (focusLost) {
        focusElement(retryBtn);
      }
    }
  }

  function updateCountdown(gen) {
    if (!isCurrent(gen)) return false;
    const remaining = expiresAtMs - Date.now();
    if (remaining <= 0) {
      showTerminal('This QR code has expired. Generate a new code to try again.');
      return false;
    }
    countdownText.textContent = `Expires in ${formatDuration(Math.ceil(remaining / 1000) * 1000)}`;
    return true;
  }

  function schedulePoll(gen, delayMs = QR_POLL_INTERVAL_MS) {
    if (!isCurrent(gen)) return;
    pollTimer = setTimeout(() => {
      pollTimer = 0;
      void pollOnce(gen);
    }, delayMs);
  }

  async function pollOnce(gen) {
    if (!isCurrent(gen)) return;
    if (Date.now() >= expiresAtMs) {
      showTerminal('This QR code has expired. Generate a new code to try again.');
      return;
    }
    const ctrl = createRequestController();
    let res;
    try {
      res = await api.post(
        '/api/v1/auth/qr/redeem',
        {
          pair_id: pairId,
          poll_secret: pollSecret,
        },
        ctrl ? { signal: ctrl.signal } : undefined,
      );
    } catch (err) {
      if (!isCurrent(gen) || (err && err.code === 'aborted')) return;
      if (err && (err.code === 'expired' || err.status === 410)) {
        showTerminal('This QR code has expired. Generate a new code to try again.');
        return;
      }
      if (err && (err.status === 429 || err.code === 'rate_limited')) {
        setStatus('Too many requests. Waiting to retry…');
        schedulePoll(gen, QR_RATE_LIMIT_BACKOFF_MS);
        return;
      }
      if (err && (err.status === 404 || err.status === 401 || err.status === 403 || err.status >= 500)) {
        showTerminal(errorMessage(err, "Couldn't check QR sign-in status. Generate a new code to try again."), {
          isError: true,
        });
        return;
      }
      // Transient network hiccup: keep polling; only update the live region
      // after repeated consecutive failures to avoid oscillating announcements.
      transientFailures += 1;
      if (transientFailures >= QR_TRANSIENT_STATUS_THRESHOLD) {
        setStatus('Connection interrupted. Retrying…');
      }
      schedulePoll(gen);
      return;
    } finally {
      if (ctrl && requestAbort === ctrl) requestAbort = null;
    }
    if (!isCurrent(gen)) return;
    transientFailures = 0;
    const status = res && typeof res.status === 'string' ? res.status : '';
    if (status === 'approved') {
      clearTimers();
      state.submitting = true;
      setStatus('Signed in! Redirecting…');
      countdownText.textContent = '';
      retryBtn.hidden = true;
      backBtn.disabled = true;
      cleanup();
      await onApproved(res);
      return;
    }
    if (status === 'expired') {
      showTerminal('This QR code has expired. Generate a new code to try again.');
      return;
    }
    if (status === 'redeemed') {
      showTerminal('This QR code has already been used. Generate a new code to sign in.');
      return;
    }
    setStatus('Waiting for approval on your device…');
    schedulePoll(gen);
  }

  async function startSession() {
    if (!active || state.disposed) return;
    generation += 1;
    const gen = generation;
    clearTimers();
    const ctrl = createRequestController();
    transientFailures = 0;
    alert.clear();
    retryBtn.hidden = true;
    countdownText.textContent = '';
    setStatus('Starting QR sign-in…');
    stage.setAttribute('aria-busy', 'true');
    clearChildren(stage);
    stage.append(
      el(
        'div',
        { class: 'auth-loading' },
        el('span', { class: 'spinner', 'aria-hidden': 'true' }),
        el('span', {}, 'Generating QR code…'),
      ),
    );

    let res;
    try {
      res = await api.post(
        '/api/v1/auth/qr/start',
        {
          client_kind: 'web',
          device_label: QR_DEVICE_LABEL,
        },
        ctrl ? { signal: ctrl.signal } : undefined,
      );
    } catch (err) {
      if (!isCurrent(gen) || (err && err.code === 'aborted')) return;
      showTerminal(errorMessage(err, "Couldn't start QR sign-in. Please try again."), {
        isError: true,
      });
      return;
    } finally {
      if (ctrl && requestAbort === ctrl) requestAbort = null;
    }
    if (!isCurrent(gen)) return;

    const nextPairId = res && typeof res.pair_id === 'string' ? res.pair_id : '';
    const userCode = res && typeof res.user_code === 'string' ? res.user_code : '';
    const nextPollSecret = res && typeof res.poll_secret === 'string' ? res.poll_secret : '';
    if (!nextPairId || !userCode || !nextPollSecret) {
      showTerminal('The server returned an invalid QR sign-in response.', { isError: true });
      return;
    }

    pairId = nextPairId;
    pollSecret = nextPollSecret;
    expiresAtMs = resolveQrExpiryMs(res);

    let qrSvg;
    try {
      const pairUri = buildQrPairUri(pairId, userCode);
      try {
        qrSvg = createQrSvg(pairUri, {
          size: 220,
          label: 'QR code for quick sign-in',
        });
      } catch (err) {
        if (!(err instanceof RangeError)) throw err;
        qrSvg = createQrSvg(pairUri, {
          size: 220,
          label: 'QR code for quick sign-in',
          ecLevel: 'L',
        });
      }
    } catch {
      showTerminal("Couldn't render the QR code. Use password sign-in instead.", { isError: true, showRetry: false });
      return;
    }

    const formattedCode = formatPairingCode(userCode);
    const spokenCode = formattedCode.replace(/\s+/g, '').split('').join(' ');
    stage.removeAttribute('aria-busy');
    clearChildren(stage);
    stage.append(
      el('div', { class: 'qr-login-frame' }, qrSvg),
      el(
        'div',
        { class: 'qr-login-code-wrap' },
        el('span', { class: 'qr-login-code-label' }, 'Pairing code'),
        el(
          'p',
          { class: 'qr-login-code' },
          el('span', { 'aria-hidden': 'true' }, formattedCode),
          el('span', { class: 'visually-hidden' }, `Pairing code ${spokenCode}`),
        ),
      ),
    );
    setStatus('Waiting for approval on your device…');
    if (updateCountdown(gen)) {
      countdownTimer = setInterval(() => {
        void updateCountdown(gen);
      }, 1000);
      schedulePoll(gen);
    }
  }

  void startSession();
  return { node: panel, cleanup, focusTarget: backBtn };
}
