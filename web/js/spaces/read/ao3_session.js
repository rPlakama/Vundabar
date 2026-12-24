// Vundabar Read Extended — AO3 session card + cookie handoff dialog.
//
// The AO3 session is a server-side encrypted cookie jar (see docs/impl-contract
// §3). The browser never stores the cookies itself: the user pastes their AO3
// browser cookies (`name=value; name2=value2` lines or a Netscape-style export)
// into the handoff dialog, which posts `{cookies: Ao3Cookie[]}` to
// `POST /api/v1/read/ao3/session/handoff`; the server seals them and reports
// `{configured, authenticated, username, updated_at}`.

import { el, button, formatDate, icon, openDialog, showSnackbar, setButtonBusy } from '../../core/components.js';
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
 * Accepts:
 *   - `name=value; name2=value2` on one or more lines (Cookie header format),
 *   - `Cookie: name=value; ...` headers (prefix stripped),
 *   - Netscape cookie-jar lines (`domain\tflag\tpath\tsecure\texpiry\tname\tvalue`),
 *   - `name=value` lines followed by `domain=...`-style attributes (skipped).
 * Empty names, empty values and standard cookie attributes are dropped; a
 * repeated name keeps the last value.
 */
export function parseCookies(text) {
  const source = String(text ?? '');
  if (!source.trim()) return [];
  const byName = new Map();
  const lines = source.split(/\r?\n/);
  for (const rawLine of lines) {
    let line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    if (/^cookie\s*:/i.test(line)) line = line.replace(/^cookie\s*:/i, '').trim();
    if (!line) continue;

    // Netscape cookie jar: 7 tab-separated fields (domain, flag, path, secure, expiry, name, value).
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
  const configured = Boolean(status && status.configured);
  const authenticated = Boolean(status && status.authenticated);
  if (authenticated) {
    return { label: 'Connected', cls: 'ao3-status--on', meta: status && status.username ? `Authenticated as ${status.username}` : 'AO3 session authenticated.' };
  }
  if (configured) {
    return { label: 'Session saved', cls: 'ao3-status--warn', meta: 'A session is stored, but AO3 has not confirmed authentication.' };
  }
  return { label: 'Not connected', cls: 'ao3-status--off', meta: 'No AO3 session yet. Connect one to use authenticated AO3 requests.' };
}

function introText() {
  return [
    'AO3 needs your browser session cookies so Vundabar can request works on your behalf without sharing your password.',
    'In a browser signed in to archiveofourown.org, open DevTools → Application/Storage → Cookies for archiveofourown.org and copy the cookie pairs (at least the session and user_credentials cookies).',
    'Paste them below as `name=value` pairs separated by semicolons or new lines. Cookies are encrypted on the server and never shown again.',
  ];
}

/**
 * Mount the `#ao3-session` card. Returns `{element, refresh(), destroy()}`.
 */
export function createSessionCard({ onChange } = {}) {
  let disposed = false;
  let status = { configured: false, authenticated: false, username: null, updated_at: null };
  let loading = false;
  let loadError = '';
  let connectOpen = false;

  const root = el('section', {
    class: 'ao3-session',
    id: 'ao3-session',
    'aria-label': 'AO3 session',
    dataset: { configured: 'false', authenticated: 'false' },
  });

  function render() {
    if (disposed) return;
    root.dataset.configured = status.configured ? 'true' : 'false';
    root.dataset.authenticated = status.authenticated ? 'true' : 'false';
    root.dataset.error = loadError ? 'true' : 'false';
    const view = statusView(status);
    const metaParts = [];
    if (status.updated_at) metaParts.push(`Updated ${formatDate(status.updated_at)}`);
    if (loading) metaParts.push('Checking session…');
    if (loadError) metaParts.push('Session status is unavailable right now.');
    const metaText = metaParts.length ? `${view.meta} · ${metaParts.join(' · ')}` : view.meta;

    const actions = [];
    if (status.configured || status.authenticated) {
      actions.push(
        button({
          label: 'Disconnect',
          icon: 'logout',
          variant: 'outlined',
          id: 'ao3-disconnect',
          onClick: () => disconnect(),
        }),
      );
    }
    actions.push(
      button({
        label: status.configured ? 'Update AO3 session' : 'Connect AO3 session',
        icon: 'key',
        variant: status.authenticated ? 'tonal' : 'filled',
        id: 'ao3-connect',
        onClick: () => openConnectDialog(),
      }),
    );

    root.replaceChildren(
      el('span', { class: 'ao3-session-icon', 'aria-hidden': 'true' }, icon('ao3', { size: 24 })),
      el(
        'div',
        { class: 'ao3-session-main' },
        el(
          'h2',
          { class: 'ao3-session-title' },
          icon('lock', { size: 16 }),
          'AO3 session',
          el('span', { class: `ao3-status ${view.cls}`, id: 'ao3-session-status' }, view.label),
        ),
        el('p', { class: 'ao3-session-meta', id: 'ao3-session-meta' }, metaText),
      ),
      el('div', { class: 'ao3-session-actions' }, ...actions),
    );
  }

  async function refresh() {
    if (disposed) return status;
    loading = true;
    loadError = '';
    render();
    try {
      const next = await read.getAo3Session();
      if (disposed) return status;
      status = {
        configured: Boolean(next && next.configured),
        authenticated: Boolean(next && next.authenticated),
        username: (next && next.username) || null,
        updated_at: (next && next.updated_at) || null,
      };
      loadError = '';
    } catch (err) {
      if (disposed) return status;
      // Keep whatever we knew; a 503 inside the AO3-disabled state is not fatal.
      status = { ...status, authenticated: false };
      loadError = read.errorMessage(err, 'Could not check the AO3 session.');
    } finally {
      loading = false;
      if (!disposed) {
        render();
        if (typeof onChange === 'function') {
          try {
            onChange({ ...status, error: loadError });
          } catch {
            /* ignore listener errors */
          }
        }
      }
    }
    return status;
  }

  async function disconnect() {
    if (loading) return;
    loading = true;
    render();
    try {
      await read.deleteAo3Session();
      if (disposed) return;
      status = { configured: false, authenticated: false, username: null, updated_at: null };
      loadError = '';
      showSnackbar('AO3 session disconnected.', { variant: 'success' });
    } catch (err) {
      if (disposed) return;
      showSnackbar(read.errorMessage(err, 'Could not disconnect the AO3 session.'), { variant: 'error' });
    } finally {
      loading = false;
      if (!disposed) {
        render();
        if (typeof onChange === 'function') onChange({ ...status, error: loadError });
      }
    }
  }

  function openConnectDialog() {
    if (connectOpen) return;
    connectOpen = true;
    try {
      const errorEl = el('p', { class: 'ao3-dialog-error', id: 'ao3-cookie-error', role: 'alert', hidden: true });
      const textarea = el('textarea', {
        class: 'read-textarea ao3-cookie-input',
        id: 'ao3-cookie-input',
        name: 'ao3_cookies',
        placeholder: '_otwarchive_session=…; user_credentials=…',
        spellcheck: 'false',
        autocomplete: 'off',
      });
      textarea.rows = 6;
      const field = el(
        'div',
        { class: 'field read-field' },
        el('label', { class: 'field-label', htmlFor: 'ao3-cookie-input' }, 'AO3 cookies'),
        textarea,
        el('p', { class: 'field-hint' }, 'Paste `name=value` cookie pairs from archiveofourown.org. They are sent over the same-origin API and encrypted server-side.'),
      );
      const steps = el('ul', { class: 'ao3-session-steps' });
      for (const line of introText()) steps.appendChild(el('li', {}, line));
      const body = el(
        'div',
        { class: 'ao3-dialog-stack' },
        steps,
        field,
        errorEl,
      );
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
              const cookies = parseCookies(textarea.value);
              if (!cookies.length) {
                const message = 'Paste at least one AO3 cookie as `name=value` before saving.';
                showError(message);
                showSnackbar(message, { variant: 'error' });
                return;
              }
              try {
                if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(true);
                await read.handoffAo3Session(cookies);
                if (dlg && typeof dlg.close === 'function') dlg.close();
                showSnackbar(`AO3 session saved (${cookies.length} ${cookies.length === 1 ? 'cookie' : 'cookies'}).`, { variant: 'success' });
                loading = false;
                await refresh();
              } catch (err) {
                showError(read.errorMessage(err, 'Could not save the AO3 session.'));
                showSnackbar(read.errorMessage(err, 'Could not save the AO3 session.'), { variant: 'error' });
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
        textarea.focus({ preventScroll: true });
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
