// Vundabar Web Shell — shared form/view helpers and constructable stylesheets
// for the Auth & Settings views (views_auth.js, views_settings.js).
//
// The views live in `web/js/core/` and are not allowed to edit CSS files, so
// their area-prefixed styles (`auth-*`, `settings-*`, `api-key-*`, `account-*`)
// are applied via constructable stylesheets (`adoptedStyleSheets`) — strict
// CSP-safe, no inline `style=""` attributes. Shared M3 utilities (`.page`,
// `.card`, `.form`, `.field`, `.btn`, `.alert`, `.badge`, ...) come from
// web-shell's stylesheets.
//
// Exports are internal to web-auth's views; no DOM/global access happens at
// module load, so the module is safe to import in tests.

import { el, icon, formField, confirmDialog, setButtonBusy, showSnackbar } from './components.js';
import { errorMessage as baseErrorMessage } from './api.js';

// --- Auth view stylesheet (`.auth-*` only) ----------------------------------

const AUTH_CSS = `
.auth-page {
  display: flex;
  justify-content: center;
  align-items: flex-start;
  box-sizing: border-box;
  width: 100%;
  min-height: 60vh;
  padding: clamp(16px, 6vw, 56px) 12px;
}
.auth-card {
  box-sizing: border-box;
  width: 100%;
  max-width: 420px;
  margin: 0 auto;
  padding: clamp(20px, 5vw, 32px);
  border: 1px solid var(--md-sys-color-outline-variant, #49454f);
  border-radius: 24px;
  background: var(--md-sys-color-surface-container, #211f26);
  color: var(--md-sys-color-on-surface, #e6e1e5);
  overflow-wrap: anywhere;
}
.auth-brand {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0 0 12px;
  color: var(--md-sys-color-primary, #d0bcff);
  font-weight: 600;
  letter-spacing: 0.02em;
}
.auth-title {
  margin: 0 0 8px;
  font-size: clamp(1.5rem, 5vw, 1.875rem);
  line-height: 1.25;
}
.auth-subtitle {
  margin: 0 0 20px;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
  line-height: 1.5;
}
.auth-body { min-width: 0; }
.auth-form {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
}
.auth-form .field {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
  margin: 0;
}
.auth-form .field-label {
  font-size: 0.875rem;
  font-weight: 600;
  color: var(--md-sys-color-on-surface, #e6e1e5);
}
.auth-form input {
  box-sizing: border-box;
  width: 100%;
  min-height: 48px;
  padding: 10px 14px;
  font: inherit;
  color: var(--md-sys-color-on-surface, #e6e1e5);
  background: var(--md-sys-color-surface-container-lowest, #0f0d13);
  border: 1px solid var(--md-sys-color-outline, #938f99);
  border-radius: 12px;
}
.auth-form input:focus-visible {
  outline: 2px solid var(--md-sys-color-primary, #d0bcff);
  outline-offset: 2px;
}
.auth-form input[aria-invalid="true"] {
  border-color: var(--md-sys-color-error, #f2b8b5);
}
.auth-form .field-hint {
  margin: 0;
  font-size: 0.8125rem;
  line-height: 1.4;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.auth-form .field-error {
  margin: 0;
  font-size: 0.8125rem;
  line-height: 1.4;
  color: var(--md-sys-color-error, #f2b8b5);
}
.auth-form .form-alert { margin: 0; }
.auth-form .auth-submit {
  width: 100%;
  min-height: 48px;
  justify-content: center;
}
.auth-hint {
  margin: 16px 0 0;
  font-size: 0.875rem;
  line-height: 1.5;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.auth-links {
  margin: 12px 0 0;
  font-size: 0.875rem;
  line-height: 1.5;
}
.auth-links a {
  color: var(--md-sys-color-primary, #d0bcff);
  text-underline-offset: 2px;
}
.auth-loading {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 0;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.auth-loading .spinner { flex: none; }
.auth-qr-divider {
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 16px 0 12px;
  font-size: 0.8125rem;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.auth-qr-divider::before,
.auth-qr-divider::after {
  content: "";
  flex: 1 1 auto;
  height: 1px;
  background: var(--md-sys-color-outline-variant, #49454f);
}
.auth-qr-trigger {
  width: 100%;
  min-height: 48px;
  justify-content: center;
}
.qr-login-panel {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 14px;
  text-align: center;
  min-width: 0;
}
.qr-login-stage {
  width: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 14px;
  min-width: 0;
}
.qr-login-instructions {
  margin: 0;
  font-size: 0.9rem;
  line-height: 1.5;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.qr-login-frame {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  padding: 12px;
  border-radius: 16px;
  background: #ffffff;
  border: 1px solid var(--md-sys-color-outline-variant, #49454f);
  max-width: 100%;
}
.qr-login-svg {
  display: block;
  width: 100%;
  max-width: 220px;
  height: auto;
  aspect-ratio: 1 / 1;
  forced-color-adjust: none;
}
.qr-login-code-wrap {
  display: flex;
  flex-direction: column;
  gap: 4px;
  align-items: center;
}
.qr-login-code-label {
  font-size: 0.75rem;
  letter-spacing: 0.05em;
  text-transform: uppercase;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.qr-login-code {
  margin: 0;
  padding: 6px 14px;
  border-radius: 12px;
  background: var(--md-sys-color-surface-container-high, #2b2930);
  color: var(--md-sys-color-on-surface, #e6e1e5);
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: clamp(1rem, 5vw, 1.375rem);
  font-weight: 700;
  letter-spacing: clamp(0.06em, 2vw, 0.16em);
  white-space: nowrap;
  max-width: 100%;
  box-sizing: border-box;
}
.qr-login-status {
  margin: 0;
  font-size: 0.875rem;
  line-height: 1.45;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
}
.qr-login-countdown {
  margin: 0;
  font-size: 0.8125rem;
  color: var(--md-sys-color-on-surface-variant, #cac4d0);
  font-variant-numeric: tabular-nums;
}
.qr-login-alert {
  width: 100%;
  box-sizing: border-box;
  margin: 0;
  text-align: left;
}
.qr-login-actions {
  display: flex;
  flex-direction: column;
  gap: 8px;
  width: 100%;
}
.qr-login-actions .btn {
  width: 100%;
  min-height: 48px;
  justify-content: center;
}
`;

// --- Constructable stylesheet adoption --------------------------------------

const appliedMarkers = new Set();

export function adoptStyles(marker, css) {
  if (appliedMarkers.has(marker)) return;
  try {
    if (typeof document === 'undefined' || !document.adoptedStyleSheets) return;
    if (typeof CSSStyleSheet !== 'function') return;
    const existing = document.adoptedStyleSheets;
    if (Array.from(existing).some((sheet) => sheet && sheet.vundabarMarker === marker)) {
      appliedMarkers.add(marker);
      return;
    }
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    try {
      sheet.vundabarMarker = marker;
    } catch {
      /* expando is optional; the module-level set still prevents duplicates */
    }
    document.adoptedStyleSheets = [...existing, sheet];
    appliedMarkers.add(marker);
  } catch {
    /* Styling is best effort; shared utility classes still apply. */
  }
}

export function ensureAuthStyles() {
  adoptStyles('vundabar-auth', AUTH_CSS);
}

// --- Settings/account view stylesheet (`settings-*`, `api-key-*`, `account-*`) ---

const SETTINGS_CSS = `
.settings-page { box-sizing: border-box; width: 100%; max-width: 780px; margin: 0 auto; min-width: 0; }
.settings-stack { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
.settings-tabs {
  display: flex; flex-wrap: nowrap; gap: 4px; overflow-x: auto;
  border-bottom: 1px solid var(--md-sys-color-outline-variant, #49454f);
  margin: 0 0 4px; padding: 0 2px;
}
.settings-tab {
  position: relative; flex: 1 1 0; min-width: 0; min-height: 48px; padding: 10px 16px;
  display: inline-flex; align-items: center; justify-content: center; gap: 8px;
  background: transparent; border: none; border-bottom: 2px solid transparent;
  color: var(--md-sys-color-on-surface-variant, #cac4d0); font: inherit; font-weight: 500;
  cursor: pointer; white-space: nowrap;
}
.settings-tab:hover { color: var(--md-sys-color-on-surface, #e6e1e5); background: color-mix(in srgb, var(--md-sys-color-on-surface, #e6e1e5) 6%, transparent); }
.settings-tab[aria-selected="true"] {
  color: var(--md-sys-color-primary, #d0bcff); font-weight: 600;
  border-bottom-color: var(--md-sys-color-primary, #d0bcff);
}
.settings-tab:focus-visible { outline: 2px solid var(--md-sys-color-primary, #d0bcff); outline-offset: -2px; border-radius: 8px 8px 0 0; }
.settings-tabpanel { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
.settings-amoled-row { margin: 14px 0 0; }
.settings-header { display: flex; flex-wrap: wrap; align-items: flex-start; justify-content: space-between; gap: 12px; }
.settings-header > div { min-width: 0; flex: 1 1 220px; }
.settings-section { box-sizing: border-box; min-width: 0; padding: clamp(16px, 4vw, 24px); }
.settings-section .section-title { margin: 0 0 8px; overflow-wrap: anywhere; }
.settings-section-desc { margin: 0 0 12px; line-height: 1.5; }
.settings-page code, .settings-form code { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.9em; overflow-wrap: anywhere; }
.settings-form { display: flex; flex-direction: column; gap: 14px; min-width: 0; margin: 0; }
.settings-form .field { display: flex; flex-direction: column; gap: 6px; min-width: 0; margin: 0; }
.settings-form .field-label { font-size: 0.875rem; font-weight: 600; color: var(--md-sys-color-on-surface, #e6e1e5); }
.settings-form input[type="text"], .settings-form input[type="password"] {
  box-sizing: border-box; width: 100%; min-height: 48px; padding: 10px 14px; font: inherit;
  color: var(--md-sys-color-on-surface, #e6e1e5); background: var(--md-sys-color-surface-container-lowest, #0f0d13);
  border: 1px solid var(--md-sys-color-outline, #938f99); border-radius: 12px;
}
.settings-form input:focus-visible { outline: 2px solid var(--md-sys-color-primary, #d0bcff); outline-offset: 2px; }
.settings-form input[aria-invalid="true"] { border-color: var(--md-sys-color-error, #f2b8b5); }
.settings-form .field-hint { margin: 0; font-size: 0.8125rem; line-height: 1.4; color: var(--md-sys-color-on-surface-variant, #cac4d0); }
.settings-form .field-error { margin: 0; font-size: 0.8125rem; line-height: 1.4; color: var(--md-sys-color-error, #f2b8b5); }
.settings-form .form-alert { margin: 0; }
.settings-theme-label { margin: 0 0 8px; }
.settings-theme-options { display: flex; flex-wrap: wrap; gap: 8px; }
.settings-theme-option {
  display: inline-flex; align-items: center; gap: 8px; box-sizing: border-box; min-height: 44px; padding: 8px 14px;
  border: 1px solid var(--md-sys-color-outline, #938f99); border-radius: 999px; cursor: pointer;
  color: var(--md-sys-color-on-surface, #e6e1e5); background: transparent; overflow-wrap: anywhere;
}
.settings-theme-option:has(input:checked) {
  border-color: var(--md-sys-color-primary, #d0bcff);
  background: var(--md-sys-color-primary-container, #4f378b);
  color: var(--md-sys-color-on-primary-container, #eaddff);
}
.settings-theme-option:has(input:focus-visible) { outline: 2px solid var(--md-sys-color-primary, #d0bcff); outline-offset: 2px; }
.settings-theme-input { flex: none; width: 18px; height: 18px; margin: 0; accent-color: var(--md-sys-color-primary, #d0bcff); }
.settings-theme-option-label { font-size: 0.9rem; font-weight: 600; }
.settings-accent-label { margin: 14px 0 8px; }
.settings-accent-row { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.settings-accent-swatches { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
.settings-accent-swatch {
  width: 44px; height: 44px; padding: 0; border-radius: 999px; cursor: pointer;
  border: 2px solid var(--md-sys-color-outline-variant, #49454f);
  transition: transform 140ms ease, border-color 140ms ease;
}
.settings-accent-swatch[aria-pressed="true"] { border-color: var(--md-sys-color-on-surface, #e6e1e5); transform: scale(1.12); }
.settings-accent-swatch:focus-visible { outline: 2px solid var(--md-sys-color-primary, #d0bcff); outline-offset: 2px; }
.settings-accent-swatch--default { background: #6750a4; }
.settings-accent-swatch--ocean { background: #2563eb; }
.settings-accent-swatch--teal { background: #0d9488; }
.settings-accent-swatch--forest { background: #2e7d32; }
.settings-accent-swatch--amber { background: #d97706; }
.settings-accent-swatch--terracotta { background: #c2410c; }
.settings-accent-swatch--rose { background: #e11d48; }
.settings-accent-picker { width: 44px; height: 44px; padding: 2px; border: 1px solid var(--md-sys-color-outline, #938f99); border-radius: 10px; background: transparent; cursor: pointer; }
.settings-accent-hex { width: 6.5rem; font-family: var(--vnd-font-mono, monospace); }
.settings-session-list, .api-key-list { list-style: none; margin: 0 0 12px; padding: 0; display: flex; flex-direction: column; gap: 10px; }
.settings-session, .api-key-item {
  display: flex; flex-wrap: wrap; align-items: flex-start; justify-content: space-between; gap: 12px;
  box-sizing: border-box; min-width: 0; padding: 14px; border: 1px solid var(--md-sys-color-outline-variant, #49454f); border-radius: 16px;
}
.settings-session.is-current { border-color: var(--md-sys-color-primary, #d0bcff); }
.settings-session-main, .api-key-item-main { flex: 1 1 220px; min-width: 0; display: flex; flex-direction: column; gap: 6px; }
.settings-session-title, .api-key-item-head { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; min-width: 0; }
.settings-session-device, .api-key-name { font-weight: 600; overflow-wrap: anywhere; }
.settings-session-meta, .api-key-meta { margin: 0; font-size: 0.8125rem; line-height: 1.4; overflow-wrap: anywhere; }
.settings-session-action, .api-key-revoke, .api-keys-create { flex: none; }
.settings-sessions-actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
.settings-loading, .settings-sessions-loading { display: flex; flex-direction: column; gap: 8px; }
.api-key-prefix-wrap { font-size: 0.8125rem; overflow-wrap: anywhere; }
.api-key-scopes { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap; gap: 6px; }
.api-key-item-actions { flex: none; display: flex; flex-wrap: wrap; gap: 8px; }
.settings-scope-list { margin: 0; display: flex; flex-direction: column; gap: 8px; }
.settings-scope-row { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 12px; margin: 0; min-width: 0; }
.settings-scope-row dt { margin: 0; flex: none; }
.settings-scope-row dd { margin: 0; flex: 1 1 220px; min-width: 0; line-height: 1.45; color: var(--md-sys-color-on-surface-variant, #cac4d0); overflow-wrap: anywhere; }
.settings-scope-presets { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 8px; }
.settings-scope-options { display: flex; flex-direction: column; gap: 8px; }
.settings-scope-option {
  display: flex; align-items: flex-start; gap: 10px; box-sizing: border-box; min-height: 44px; padding: 10px 12px;
  border: 1px solid var(--md-sys-color-outline-variant, #49454f); border-radius: 12px; cursor: pointer; min-width: 0;
}
.settings-scope-option:has(input:checked) { border-color: var(--md-sys-color-primary, #d0bcff); }
.settings-scope-option:has(input:focus-visible) { outline: 2px solid var(--md-sys-color-primary, #d0bcff); outline-offset: 2px; }
.settings-scope-option input { flex: none; width: 18px; height: 18px; margin: 2px 0 0; accent-color: var(--md-sys-color-primary, #d0bcff); }
.settings-scope-option-text { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.settings-scope-option-name { font-weight: 600; font-size: 0.875rem; overflow-wrap: anywhere; }
.settings-scope-option-label { font-size: 0.875rem; overflow-wrap: anywhere; }
.settings-scope-option-desc { font-size: 0.8125rem; line-height: 1.4; overflow-wrap: anywhere; }
.settings-admin-warning { margin: 4px 0 0; font-size: 0.8125rem; line-height: 1.4; color: var(--md-sys-color-on-surface-variant, #cac4d0); overflow-wrap: anywhere; }
.settings-scope-error { margin: 4px 0 0; }
.settings-secret-warning { display: flex; gap: 8px; align-items: flex-start; line-height: 1.5; margin: 0; }
.settings-secret-warning .icon { flex: none; }
.settings-secret-field input { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.9rem; }
.settings-secret-actions { display: flex; flex-wrap: wrap; gap: 8px; }
.account-profile-head { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; margin-bottom: 14px; }
.account-avatar {
  display: flex; align-items: center; justify-content: center; flex: none; width: 52px; height: 52px; border-radius: 50%;
  background: var(--md-sys-color-primary-container, #4f378b); color: var(--md-sys-color-on-primary-container, #eaddff);
}
.account-profile-title { min-width: 0; flex: 1 1 180px; }
.account-profile-title .section-title { margin: 0 0 4px; overflow-wrap: anywhere; }
.account-facts { display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); gap: 12px; margin: 0; }
.account-fact { min-width: 0; }
.account-fact dt { margin: 0 0 2px; font-size: 0.75rem; letter-spacing: 0.04em; text-transform: uppercase; color: var(--md-sys-color-on-surface-variant, #cac4d0); }
.account-fact dd { margin: 0; overflow-wrap: anywhere; line-height: 1.45; }
.account-scopes { display: flex; flex-wrap: wrap; gap: 6px; }
.account-admin-hint { margin-top: 14px; display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
.account-actions { display: flex; flex-wrap: wrap; gap: 8px; }
`;

export function ensureSettingsStyles() {
  adoptStyles('vundabar-settings', SETTINGS_CSS);
}

// --- Generic view helpers ---------------------------------------------------

export function setDocumentTitle(ctx, title) {
  try {
    if (ctx && typeof ctx.setTitle === 'function') ctx.setTitle(title);
  } catch {
    /* title is best effort */
  }
  try {
    if (typeof document !== 'undefined') {
      const branded = `${title} · Vundabar`;
      if (!document.title || !document.title.includes(title)) document.title = branded;
    }
  } catch {
    /* ignore */
  }
}

export function navigateTo(ctx, target, options = { replace: true }) {
  try {
    if (ctx && typeof ctx.navigate === 'function') {
      ctx.navigate(target, options);
      return true;
    }
  } catch {
    /* fall through to location */
  }
  try {
    if (typeof globalThis.location !== 'undefined' && typeof globalThis.location.assign === 'function') {
      globalThis.location.assign(target);
      return true;
    }
  } catch {
    /* ignore */
  }
  return false;
}

// Only same-origin absolute paths are accepted; protocol-relative (`//host`),
// backslash tricks, control characters and auth loops fall back to Watch home.
export function safeNextPath(raw) {
  const fallback = '/watch/home';
  if (typeof raw !== 'string' || !raw) return fallback;
  if (raw.length > 2048) return fallback;
  if (!raw.startsWith('/') || raw.startsWith('//') || raw.startsWith('/\\')) return fallback;
  if (/[\u0000-\u001f\u007f]/.test(raw)) return fallback;
  if (raw === '/login' || raw.startsWith('/login?') || raw === '/setup' || raw.startsWith('/setup?')) {
    return fallback;
  }
  return raw;
}

export function nextPathFrom(ctx) {
  let raw = '';
  try {
    raw = ctx && ctx.query && typeof ctx.query.get === 'function' ? ctx.query.get('next') || '' : '';
  } catch {
    raw = '';
  }
  if (!raw) {
    try {
      if (typeof globalThis.location !== 'undefined' && typeof globalThis.location.search === 'string') {
        raw = new URLSearchParams(globalThis.location.search).get('next') || '';
      }
    } catch {
      raw = '';
    }
  }
  return safeNextPath(raw);
}

export function errorMessage(err, fallback = 'Something went wrong. Please try again.') {
  if (!err) return fallback;
  const code = typeof err.code === 'string' ? err.code : '';
  switch (code) {
    case 'invalid_credentials':
      return 'Incorrect username or password.';
    case 'account_disabled':
      return 'This account is disabled. Contact an administrator.';
    case 'rate_limited':
      return 'Too many attempts. Wait a moment and try again.';
    case 'invalid_csrf':
      return 'Your session expired. Refresh the page and try again.';
    case 'setup_completed':
      return 'Initial setup has already been completed. Sign in instead.';
    case 'setup_required':
      return 'Initial setup is required before signing in.';
    case 'validation_failed':
      return (typeof err.message === 'string' && err.message) || 'Please check the form and try again.';
    case 'payload_too_large':
      return 'That input is too large.';
    case 'forbidden':
      return (typeof err.message === 'string' && err.message) || "You don't have permission to do that.";
    case 'unauthorized':
      return 'Your session expired. Sign in again.';
    case 'not_found':
      return (typeof err.message === 'string' && err.message) || 'That item no longer exists.';
    default:
      break;
  }
  if (typeof err.status === 'number' && err.status >= 500) {
    return 'The server ran into a problem. Please try again.';
  }
  if (
    err.name === 'TypeError' ||
    err.name === 'AbortError' ||
    /fetch|network|load failed|failed to fetch/i.test(String(err.message || ''))
  ) {
    return "Can't reach the server. Check your connection and try again.";
  }
  return baseErrorMessage(err, fallback);
}

/**
 * Shared "Sign out all sessions" confirmation + API call + button busy state.
 * Used by both `/account` and `/settings`.
 */
export async function confirmAndSignOutAll({
  api,
  btn,
  alert,
  isDisposed = () => false,
  onSignedOut,
} = {}) {
  let confirmed = false;
  try {
    confirmed = await confirmDialog({
      title: 'Sign out all sessions?',
      message: 'This signs out every device, including this one. You will need to sign in again.',
      confirmLabel: 'Sign out all sessions',
      cancelLabel: 'Cancel',
      danger: true,
    });
  } catch {
    confirmed = false;
  }
  if (!confirmed || isDisposed()) return false;
  alert?.clear();
  setButtonBusy(btn, true, 'Signing out…');
  try {
    const result = await api.post('/api/v1/auth/sign-out-all', {});
    if (isDisposed()) return false;
    onSignedOut?.();
    const revoked = result && typeof result.revoked === 'number' ? result.revoked : 0;
    try {
      showSnackbar(
        revoked > 0 ? `Signed out of ${revoked} session${revoked === 1 ? '' : 's'}.` : 'Signed out of all sessions.',
        { variant: 'success' },
      );
    } catch {
      /* snackbar is best effort */
    }
    return true;
  } catch (err) {
    if (!isDisposed()) {
      alert?.show(errorMessage(err, "Couldn't sign out all sessions. Please try again."));
    }
    return false;
  } finally {
    if (!isDisposed()) setButtonBusy(btn, false);
  }
}

export function focusElement(node) {
  if (!node) return;
  try {
    node.focus({ preventScroll: false });
  } catch {
    try {
      node.focus();
    } catch {
      /* ignore */
    }
  }
}

export function authBrand() {
  return el('div', { class: 'auth-brand' }, icon('lock', { size: 20 }), el('span', {}, 'Vundabar'));
}

// Hidden-on-mount form-level alert with `role="alert"`; `show()` reveals it and
// moves focus so screen readers announce it immediately.
export function createFormAlert(id, extraClass = 'form-alert') {
  const node = el('div', { class: `alert alert-error ${extraClass}`.trim(), id, role: 'alert', hidden: true });
  node.hidden = true;
  return {
    node,
    show(message, focus = true) {
      node.textContent = message;
      node.hidden = false;
      if (focus) {
        try {
          node.setAttribute('tabindex', '-1');
        } catch {
          /* ignore */
        }
        focusElement(node);
      }
    },
    clear() {
      node.textContent = '';
      node.hidden = true;
    },
  };
}

// Wraps `components.formField` and adds a dynamically controlled inline error
// (`role="alert"`, `aria-describedby`, `aria-invalid`) without ever touching
// data through HTML strings.
export function createFormField(opts) {
  const {
    id,
    name,
    label,
    type = 'text',
    autocomplete = '',
    hint = '',
    placeholder = '',
    required = true,
    maxlength = 0,
    errorClass = 'field-error',
  } = opts;
  const made = formField({
    label,
    name,
    type,
    required,
    hint: hint || undefined,
    placeholder: placeholder || undefined,
    autocomplete: autocomplete || undefined,
    id,
  });
  const wrapper = made.wrapper;
  const input = made.input;
  input.id = id;
  input.name = name;
  input.type = type;
  input.required = Boolean(required);
  if (autocomplete) input.setAttribute('autocomplete', autocomplete);
  if (placeholder) input.setAttribute('placeholder', placeholder);
  if (maxlength) input.setAttribute('maxlength', String(maxlength));
  input.setAttribute('autocapitalize', 'none');
  if (name === 'username') {
    input.setAttribute('spellcheck', 'false');
    input.setAttribute('autocorrect', 'off');
  }
  const errorId = `${id}-error`;
  const baseDescribedBy = (input.getAttribute('aria-describedby') || '').trim();
  const errorNode = el('p', { class: errorClass, id: errorId, role: 'alert', hidden: true });
  errorNode.hidden = true;
  wrapper.append(errorNode);
  const control = {
    id,
    wrapper,
    input,
    errorNode,
    setError(message) {
      if (message) {
        errorNode.textContent = message;
        errorNode.hidden = false;
        input.setAttribute('aria-invalid', 'true');
        input.setAttribute('aria-describedby', [baseDescribedBy, errorId].filter(Boolean).join(' '));
      } else {
        errorNode.textContent = '';
        errorNode.hidden = true;
        input.removeAttribute('aria-invalid');
        if (baseDescribedBy) input.setAttribute('aria-describedby', baseDescribedBy);
        else input.removeAttribute('aria-describedby');
      }
    },
    clear() {
      control.setError('');
    },
    focus() {
      focusElement(input);
    },
  };
  return control;
}
