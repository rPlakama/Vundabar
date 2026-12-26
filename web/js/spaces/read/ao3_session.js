// Vundabar Read Extended — AO3 session card + 1:1 Luthesca guided session
// connection dialog (Browser Handoff cURL/JSON/Header, Cookie File upload,
// Username/Password login, Ping verification, CSRF token refresh, 5-state badge).

import { el, button, formatDate, icon, openDialog, showSnackbar, splitButton } from '../../core/components.js';
import * as read from './api_read.js';

const ATTRIBUTE_NAMES = new Set([
  'path',
  'domain',
  'expires',
  'max-age',
  'samesite',
  'secure',
  'httponly',
  'priority',
  'partitioned',
  'comment',
  'version',
]);

function cleanValue(raw) {
  let value = String(raw ?? '').trim();
  if ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'"))) {
    value = value.slice(1, -1);
  }
  return value;
}

/**
 * Parse pasted AO3 cookies into `Ao3Cookie[]` (`{name, value, domain?}`).
 * Kept exported for unit tests; the server's `/session/handoff` parser also
 * accepts raw Copy as cURL, Cookie-Editor JSON, Netscape cookies.txt, and headers.
 */
export function parseCookies(text) {
  const source = String(text ?? '');
  if (!source.trim()) return [];
  const byName = new Map();
  const lines = source.split(/\r?\n/);
  for (const rawLine of lines) {
    let line = rawLine.trim();
    if (!line) continue;
    if (line.startsWith('#HttpOnly_')) line = line.slice('#HttpOnly_'.length);
    else if (line.startsWith('#')) continue;
    if (/^cookie\s*:/i.test(line)) line = line.replace(/^cookie\s*:/i, '').trim();
    if (!line) continue;

    if (line.includes('\t')) {
      const parts = line.split('\t');
      if (parts.length >= 7) {
        const domain = parts[0].trim();
        const name = parts[5].trim();
        const value = cleanValue(parts.slice(6).join('\t'));
        if (name && !ATTRIBUTE_NAMES.has(name.toLowerCase())) {
          const cookie = { name, value };
          if (domain && domain.startsWith('.')) cookie.domain = domain;
          byName.set(name, cookie);
        }
        continue;
      }
    }

    for (const segment of line.split(';')) {
      const part = segment.trim();
      if (!part) continue;
      const eq = part.indexOf('=');
      if (eq <= 0) continue;
      const name = part.slice(0, eq).trim();
      const value = cleanValue(part.slice(eq + 1));
      if (!name || !value) continue;
      if (ATTRIBUTE_NAMES.has(name.toLowerCase())) continue;
      byName.set(name, { name, value });
    }
  }
  return [...byName.values()];
}

function statusView(status) {
  const hasSession = Boolean(status && status.has_session);
  const state = String((status && status.state) || (status && status.authenticated ? 'active' : 'logged_out'));
  const userLabel = status && status.username ? `@${status.username}` : null;
  if (!hasSession) {
    return {
      label: 'Not connected',
      cls: 'ao3-status--off',
      meta: 'No AO3 session yet. Connect via browser handoff, cookie file, or sign-in.',
    };
  }
  switch (state) {
    case 'active':
      return {
        label: 'Active',
        cls: 'ao3-status--on',
        meta: userLabel ? `Signed in as ${userLabel}.` : 'AO3 session verified and active.',
      };
    case 'imported':
      return {
        label: 'Imported',
        cls: 'ao3-status--on',
        meta: userLabel
          ? `Session imported for ${userLabel} — click Ping account to verify live.`
          : 'Session imported — click Ping account to verify live.',
      };
    case 'session_incomplete':
      return {
        label: 'Incomplete',
        cls: 'ao3-status--warn',
        meta: 'Missing _otwarchive_session or user_credentials cookie — re-import from AO3.',
      };
    case 'blocked':
      return {
        label: 'Blocked',
        cls: 'ao3-status--error',
        meta: 'AO3 edge returned a Cloudflare challenge — try Copy as cURL from your browser.',
      };
    default:
      return {
        label: 'Signed out',
        cls: 'ao3-status--warn',
        meta: 'Stored AO3 session has expired — reconnect or sign in again.',
      };
  }
}

/**
 * Mount the `#ao3-session` card. Returns `{element, refresh(), destroy()}`.
 */
export function createSessionCard({ onChange } = {}) {
  let disposed = false;
  let status = {
    configured: false,
    authenticated: false,
    has_session: false,
    state: 'logged_out',
    username: null,
    pseuds: [],
    verified_at: null,
    source: null,
    has_user_agent: false,
    updated_at: null,
  };
  let loading = false;
  let busyAction = '';
  let loadError = '';
  let connectOpen = false;

  const root = el('section', {
    class: 'ao3-session',
    id: 'ao3-session',
    'aria-label': 'AO3 session',
    dataset: { configured: 'false', authenticated: 'false', hasSession: 'false', state: 'logged_out' },
  });

  function applyStatus(next) {
    status = {
      configured: Boolean(next && next.configured),
      authenticated: Boolean(next && next.authenticated),
      has_session: Boolean(next && (next.has_session ?? next.authenticated)),
      state: String((next && next.state) || (next && next.authenticated ? 'active' : 'logged_out')),
      username: (next && next.username) || null,
      pseuds: Array.isArray(next && next.pseuds) ? next.pseuds : [],
      verified_at: (next && next.verified_at) || null,
      source: (next && next.source) || null,
      has_user_agent: Boolean(next && next.has_user_agent),
      updated_at: (next && next.updated_at) || null,
    };
  }

  function notify() {
    if (typeof onChange !== 'function') return;
    try {
      onChange({ ...status, error: loadError });
    } catch {
      /* ignore listener errors */
    }
  }

  function render() {
    if (disposed) return;
    root.dataset.configured = status.configured ? 'true' : 'false';
    root.dataset.authenticated = status.authenticated ? 'true' : 'false';
    root.dataset.hasSession = status.has_session ? 'true' : 'false';
    root.dataset.state = status.state;
    root.dataset.error = loadError ? 'true' : 'false';

    const view = statusView(status);
    const metaParts = [];
    if (status.verified_at) metaParts.push(`Verified ${formatDate(status.verified_at)}`);
    else if (status.updated_at) metaParts.push(`Updated ${formatDate(status.updated_at)}`);
    if (status.has_user_agent) metaParts.push('Browser UA bound');
    if (loading) metaParts.push(busyAction || 'Checking session…');
    if (loadError) metaParts.push('Session status is unavailable right now.');
    const metaText = metaParts.length ? `${view.meta} · ${metaParts.join(' · ')}` : view.meta;

    const actions = [];
    if (status.has_session) {
      actions.push(
        splitButton({
          label: 'Verify live',
          icon: 'refresh',
          variant: status.authenticated ? 'tonal' : 'filled',
          id: 'ao3-ping',
          disabled: loading,
          onClick: () => runPing(),
          menuLabel: 'AO3 session actions',
          menuItems: [
            { label: 'Refresh token', icon: 'key', onSelect: () => runRefreshToken() },
            { label: 'Switch account / Update session', icon: 'lock', onSelect: () => openConnectDialog() },
            { separator: true },
            { label: 'Clear session', icon: 'logout', danger: true, onSelect: () => disconnect() },
          ],
        }),
      );
    } else {
      actions.push(
        button({
          label: 'Connect AO3 session',
          icon: 'key',
          variant: 'filled',
          id: 'ao3-connect',
          disabled: loading,
          onClick: () => openConnectDialog(),
        }),
      );
    }

    const mainChildren = [
      el(
        'h2',
        { class: 'ao3-session-title' },
        icon('lock', { size: 16 }),
        'AO3 session',
        el('span', { class: `ao3-status ${view.cls}`, id: 'ao3-session-status' }, view.label),
      ),
      el('p', { class: 'ao3-session-meta', id: 'ao3-session-meta' }, metaText),
    ];
    const extraPseuds = status.pseuds.filter((pseud) => {
      const clean = String(pseud || '').trim();
      if (!clean) return false;
      if (status.username && clean.toLowerCase() === String(status.username).toLowerCase()) return false;
      if (/^edit\s+/i.test(clean)) return false;
      if (/^\d+\s+(works?|bookmarks?|series|gifts?)$/i.test(clean)) return false;
      return true;
    });
    if (extraPseuds.length) {
      mainChildren.push(
        el(
          'div',
          { class: 'ao3-pseud-row', 'aria-label': 'AO3 pseuds' },
          ...extraPseuds.map((pseud) => el('span', { class: 'ao3-tag' }, pseud)),
        ),
      );
    }

    root.replaceChildren(
      el('span', { class: 'ao3-session-icon', 'aria-hidden': 'true' }, icon('ao3', { size: 24 })),
      el('div', { class: 'ao3-session-main' }, ...mainChildren),
      el('div', { class: 'ao3-session-actions' }, ...actions),
    );
  }

  async function refresh() {
    if (disposed) return status;
    loading = true;
    busyAction = 'Checking session…';
    loadError = '';
    render();
    try {
      const next = await read.getAo3Session();
      if (disposed) return status;
      applyStatus(next);
      loadError = '';
    } catch (err) {
      if (disposed) return status;
      status = { ...status, authenticated: false };
      loadError = read.errorMessage(err, 'Could not check the AO3 session.');
    } finally {
      loading = false;
      busyAction = '';
      if (!disposed) {
        render();
        notify();
      }
    }
    return status;
  }

  async function runPing() {
    if (loading) return;
    loading = true;
    busyAction = 'Pinging AO3…';
    render();
    try {
      const res = await read.pingAo3Session();
      if (disposed) return;
      if (res && res.status) applyStatus(res.status);
      const ms = typeof res?.latency_ms === 'number' ? ` (${res.latency_ms} ms)` : '';
      showSnackbar(`${res?.message || 'AO3 ping complete.'}${ms}`, {
        variant: status.state === 'active' ? 'success' : 'error',
      });
    } catch (err) {
      if (disposed) return;
      showSnackbar(read.errorMessage(err, 'Could not ping AO3 right now.'), { variant: 'error' });
    } finally {
      loading = false;
      busyAction = '';
      if (!disposed) {
        render();
        notify();
      }
    }
  }

  async function runRefreshToken() {
    if (loading) return;
    loading = true;
    busyAction = 'Refreshing CSRF token…';
    render();
    try {
      const res = await read.refreshAo3Token();
      if (disposed) return;
      if (res && res.status) applyStatus(res.status);
      showSnackbar(res?.refreshed ? 'AO3 CSRF token refreshed.' : 'AO3 did not return a new CSRF token.', {
        variant: res?.refreshed ? 'success' : 'error',
      });
    } catch (err) {
      if (disposed) return;
      showSnackbar(read.errorMessage(err, 'Could not refresh the AO3 token.'), { variant: 'error' });
    } finally {
      loading = false;
      busyAction = '';
      if (!disposed) {
        render();
        notify();
      }
    }
  }

  async function disconnect() {
    if (loading) return;
    loading = true;
    busyAction = 'Disconnecting…';
    render();
    try {
      const next = await read.deleteAo3Session();
      if (disposed) return;
      applyStatus(next || { configured: status.configured, authenticated: false, has_session: false, state: 'logged_out' });
      loadError = '';
      showSnackbar('AO3 session disconnected.', { variant: 'success' });
    } catch (err) {
      if (disposed) return;
      showSnackbar(read.errorMessage(err, 'Could not disconnect the AO3 session.'), { variant: 'error' });
    } finally {
      loading = false;
      busyAction = '';
      if (!disposed) {
        render();
        notify();
      }
    }
  }

  function openConnectDialog() {
    if (connectOpen) return;
    connectOpen = true;
    let activeMode = 'handoff'; // 'handoff' | 'cookie_file' | 'login'
    try {
      const errorEl = el('p', { class: 'ao3-dialog-error', id: 'ao3-cookie-error', role: 'alert', hidden: true });
      const modePanel = el('div', { class: 'ao3-dialog-stack' });

      // Mode 1: Browser Handoff (cURL / Cookie header / WebView JSON)
      const handoffInput = el('textarea', {
        class: 'read-textarea ao3-cookie-input',
        id: 'ao3-cookie-input',
        name: 'ao3_cookies',
        placeholder: "curl 'https://archiveofourown.org/' -H 'User-Agent: ...' -H 'Cookie: _otwarchive_session=...; user_credentials=1'",
        spellcheck: 'false',
        autocomplete: 'off',
      });
      handoffInput.rows = 6;
      const usernameHintInput = el('input', {
        class: 'field-input',
        id: 'ao3-username-hint',
        type: 'text',
        placeholder: 'Optional — skips live probe to avoid rate limits',
        autocomplete: 'off',
      });

      // Mode 2: Cookie File (Netscape cookies.txt / Cookie-Editor JSON)
      const fileInput = el('input', {
        class: 'ao3-file-input',
        id: 'ao3-cookie-file',
        type: 'file',
        accept: '.txt,.json,text/plain,application/json',
      });
      const fileTextInput = el('textarea', {
        class: 'read-textarea ao3-cookie-input',
        id: 'ao3-cookie-file-text',
        placeholder: 'Choose a cookies.txt / Cookie-Editor JSON file above, or paste its contents here…',
        spellcheck: 'false',
        autocomplete: 'off',
      });
      fileTextInput.rows = 5;
      fileInput.addEventListener('change', async () => {
        const file = fileInput.files && fileInput.files[0];
        if (!file) return;
        try {
          fileTextInput.value = await file.text();
        } catch {
          errorEl.textContent = 'Could not read the selected file.';
          errorEl.hidden = false;
        }
      });

      // Mode 3: Username & Password Login
      const loginUser = el('input', {
        class: 'field-input',
        id: 'ao3-login-user',
        type: 'text',
        placeholder: 'AO3 username or email',
        autocomplete: 'username',
      });
      const loginPass = el('input', {
        class: 'field-input',
        id: 'ao3-login-pass',
        type: 'password',
        placeholder: 'AO3 password',
        autocomplete: 'current-password',
      });

      const tabButtons = [
        { id: 'handoff', label: 'Browser handoff' },
        { id: 'cookie_file', label: 'Cookie file' },
        { id: 'login', label: 'Sign in' },
      ];
      const tabEls = new Map();
      const tabBar = el(
        'div',
        { class: 'ao3-mode-tabs', role: 'tablist', 'aria-label': 'AO3 connection method' },
        ...tabButtons.map((tab) => {
          const btn = el(
            'button',
            {
              type: 'button',
              role: 'tab',
              class: 'ao3-mode-tab',
              'aria-selected': tab.id === activeMode ? 'true' : 'false',
              onClick: () => {
                activeMode = tab.id;
                errorEl.hidden = true;
                renderMode();
              },
            },
            tab.label,
          );
          tabEls.set(tab.id, btn);
          return btn;
        }),
      );

      function renderMode() {
        for (const [id, btn] of tabEls.entries()) {
          btn.setAttribute('aria-selected', id === activeMode ? 'true' : 'false');
        }
        if (activeMode === 'handoff') {
          modePanel.replaceChildren(
            el(
              'p',
              {},
              'In a browser signed in to archiveofourown.org, open DevTools → Network, right-click any AO3 request and choose ',
              el('code', {}, 'Copy as cURL'),
              ' (preserves your User-Agent & Cloudflare clearance), or paste a ',
              el('code', {}, 'Cookie:'),
              ' header / WebView JSON.',
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-cookie-input' }, 'cURL, JSON, or Cookie header'),
              handoffInput,
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-username-hint' }, 'AO3 username hint (optional)'),
              usernameHintInput,
            ),
          );
        } else if (activeMode === 'cookie_file') {
          modePanel.replaceChildren(
            el(
              'p',
              {},
              'Import a Netscape ',
              el('code', {}, 'cookies.txt'),
              ' or Cookie-Editor ',
              el('code', {}, '.json'),
              ' export for archiveofourown.org. Volatile Cloudflare cookies are stripped automatically.',
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-cookie-file' }, 'Select cookie file'),
              fileInput,
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-cookie-file-text' }, 'File contents'),
              fileTextInput,
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-username-hint' }, 'AO3 username hint (optional)'),
              usernameHintInput,
            ),
          );
        } else {
          modePanel.replaceChildren(
            el(
              'p',
              {},
              'Sign in directly with your AO3 credentials. Only the resulting session cookies are encrypted on the server (AES-256-GCM bound to your account) and erased when you disconnect.',
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-login-user' }, 'Username or email'),
              loginUser,
            ),
            el(
              'div',
              { class: 'field read-field' },
              el('label', { class: 'field-label', htmlFor: 'ao3-login-pass' }, 'Password'),
              loginPass,
            ),
          );
        }
      }

      renderMode();
      const body = el('div', { class: 'ao3-dialog-stack' }, tabBar, modePanel, errorEl);
      const showError = (message) => {
        errorEl.textContent = message;
        errorEl.hidden = false;
      };

      const dialogApi = openDialog({
        title: 'Connect AO3 session',
        body,
        size: 'medium',
        actions: [
          { label: 'Cancel', variant: 'tonal' },
          {
            label: 'Save session',
            variant: 'filled',
            id: 'ao3-cookie-save',
            closeOnClick: false,
            onClick: async (api) => {
              const dlg = api || dialogApi;
              errorEl.hidden = true;
              try {
                if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(true);
                let nextStatus = null;
                if (activeMode === 'handoff') {
                  const raw = handoffInput.value.trim();
                  if (!raw) {
                    showError('Paste a Copy as cURL snippet, JSON export, or Cookie header first.');
                    return;
                  }
                  const hint = usernameHintInput.value.trim() || undefined;
                  nextStatus = await read.handoffAo3Session({ payload: raw, mode: 'handoff', username_hint: hint });
                } else if (activeMode === 'cookie_file') {
                  const raw = fileTextInput.value.trim();
                  if (!raw) {
                    showError('Choose a cookie file or paste its contents first.');
                    return;
                  }
                  const hint = usernameHintInput.value.trim() || undefined;
                  nextStatus = await read.importAo3CookieFile(raw, hint);
                } else {
                  const u = loginUser.value.trim();
                  const p = loginPass.value;
                  if (!u || !p) {
                    showError('Enter both your AO3 username/email and password.');
                    return;
                  }
                  nextStatus = await read.loginAo3Session(u, p);
                  loginPass.value = '';
                }
                if (dlg && typeof dlg.close === 'function') dlg.close();
                if (nextStatus) applyStatus(nextStatus);
                showSnackbar(
                  status.state === 'session_incomplete'
                    ? 'Session saved, but _otwarchive_session or user_credentials is missing.'
                    : 'AO3 session saved.',
                  { variant: status.state === 'session_incomplete' ? 'error' : 'success' },
                );
                loading = false;
                render();
                notify();
              } catch (err) {
                const msg = read.errorMessage(err, 'Could not connect the AO3 session.');
                showError(msg);
                showSnackbar(msg, { variant: 'error' });
              } finally {
                if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(false);
              }
            },
          },
        ],
        onClose: () => {
          connectOpen = false;
        },
      });
      try {
        handoffInput.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
      return dialogApi;
    } catch (err) {
      connectOpen = false;
      throw err;
    }
  }

  render();
  return {
    element: root,
    refresh,
    destroy() {
      disposed = true;
    },
    getStatus: () => ({ ...status }),
  };
}

export default { createSessionCard, parseCookies };
