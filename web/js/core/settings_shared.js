// Vundabar Web Shell — shared building blocks for the Settings, API keys,
// and Account views: scope metadata, theme radio group, device summaries,
// API-key create form, one-time secret dialog, and small page helpers.
//
// Internal to web-auth views; no DOM/global access at module load.

import { el, icon, button, formField, formatDate, openDialog, showSnackbar } from './components.js';
import { api } from './api.js';
import { HEX_COLOR_RE } from './api_helpers.js';
import { SUPPORTED_LOCALES, getLocale, onLocaleChange, setLocale, t } from './i18n.js';
import { onPreferencesSignOut } from './preferences_sync.js';
import {
  getAccentColor,
  getAmoledDark,
  getThemePreference,
  onChange as onThemeChange,
  setAccentColor,
  setAmoledDark,
  setThemePreference,
} from './theme.js';
import {
  navigateTo,
  focusElement,
  createFormAlert,
  createFormField,
} from './auth_form.js';

const ACCENT_PRESETS = [
  { id: 'default', label: 'Default Violet', hex: null },
  { id: 'ocean', label: 'Ocean Blue', hex: '#2563eb' },
  { id: 'teal', label: 'Teal', hex: '#0d9488' },
  { id: 'forest', label: 'Forest Green', hex: '#2e7d32' },
  { id: 'amber', label: 'Amber', hex: '#d97706' },
  { id: 'terracotta', label: 'Terracotta', hex: '#c2410c' },
  { id: 'rose', label: 'Rose', hex: '#e11d48' },
];

// --- Shared metadata --------------------------------------------------------

const THEME_OPTIONS = [
  { value: 'dark', labelKey: 'settings.theme.dark', icon: 'moon' },
  { value: 'light', labelKey: 'settings.theme.light', icon: 'sun' },
  { value: 'auto', labelKey: 'settings.theme.auto', icon: 'auto' },
];

const API_SCOPES = [
  {
    id: 'read:watch',
    label: 'Watch library (read)',
    description: 'Read the Watch catalog, shelves, item details, playback info, and search.',
    defaultOn: true,
  },
  {
    id: 'read:read',
    label: 'Read library (read)',
    description: 'Read the Read catalog, works, chapters, the AO3 hub, and search.',
    defaultOn: true,
  },
  {
    id: 'read:listen',
    label: 'Listen library (read)',
    description: 'Read the Listen catalog, tracks, albums, artists, playlists, and search.',
    defaultOn: true,
  },
  {
    id: 'write:progress',
    label: 'Save progress (write)',
    description: 'Record playback progress, reading progress, favorites, likes, and bookmarks.',
    defaultOn: false,
  },
  {
    id: 'admin',
    label: 'Admin (full control)',
    description: 'Manage libraries, users, ACLs, tasks, settings, and backups. Grant only to trusted automation.',
    defaultOn: false,
  },
];
const API_SCOPE_IDS = API_SCOPES.map((scope) => scope.id);

// --- Shared helpers ---------------------------------------------------------

function currentThemePreference() {
  try {
    const pref = getThemePreference();
    if (pref === 'dark' || pref === 'light' || pref === 'auto') return pref;
  } catch {
    /* fall through */
  }
  return 'auto';
}

function formatTimestamp(value) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return 'Unknown';
  try {
    const formatted = formatDate(value);
    if (typeof formatted === 'string' && formatted) return formatted;
  } catch {
    /* fall through */
  }
  try {
    return new Date(value).toLocaleDateString();
  } catch {
    return 'Unknown';
  }
}

// Turns a raw User-Agent header into a short, safe device summary. Untrusted
// input is only ever assigned through textContent (never HTML).
function summarizeDevice(rawUa) {
  if (typeof rawUa !== 'string' || !rawUa.trim()) return 'Unknown device';
  const ua = rawUa.trim();
  let browser = '';
  if (/Edg\//.test(ua)) browser = 'Edge';
  else if (/OPR\//.test(ua) || /Opera/.test(ua)) browser = 'Opera';
  else if (/Firefox\//.test(ua) || /FxiOS\//.test(ua)) browser = 'Firefox';
  else if (/Chrome\//.test(ua) || /CriOS\//.test(ua)) browser = 'Chrome';
  else if (/Safari\//.test(ua) && /Version\//.test(ua)) browser = 'Safari';
  else if (/curl\//i.test(ua)) browser = 'curl';
  else if (/reqwest|python|httpx|undici|node|go-http|okhttp/i.test(ua)) browser = 'API client';
  let os = '';
  if (/Android/.test(ua)) os = 'Android';
  else if (/iPhone|iPad|iPod/.test(ua)) os = 'iOS';
  else if (/Windows NT/.test(ua)) os = 'Windows';
  else if (/Mac OS X|Macintosh/.test(ua)) os = 'macOS';
  else if (/CrOS/.test(ua)) os = 'ChromeOS';
  else if (/Linux/.test(ua)) os = 'Linux';
  if (browser && os) return `${browser} on ${os}`;
  if (browser) return browser;
  if (os) return os;
  return ua.length > 48 ? `${ua.slice(0, 45)}…` : ua;
}

function readAuthState(ctx) {
  try {
    const fromApi = typeof api.getAuthState === 'function' ? api.getAuthState() : null;
    if (fromApi && typeof fromApi === 'object' && fromApi.account) return fromApi;
  } catch {
    /* fall back to router state */
  }
  try {
    if (ctx && ctx.auth && typeof ctx.auth === 'object') return ctx.auth;
  } catch {
    /* ignore */
  }
  return {};
}

function finishSignOut(ctx) {
  try {
    onPreferencesSignOut();
  } catch {
    /* ignore */
  }
  try {
    if (typeof api.clearAuthState === 'function') api.clearAuthState();
  } catch {
    /* ignore */
  }
  try {
    if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
  } catch {
    /* ignore */
  }
  navigateTo(ctx, '/login', { replace: true });
}

function makePage(title, subtitle, ...children) {
  return el(
    'div',
    { class: 'page settings-page' },
    el(
      'header',
      { class: 'page-header' },
      el(
        'div',
        { class: 'page-header-main' },
        el('h1', { class: 'page-title' }, title),
        el('p', { class: 'page-subtitle' }, subtitle),
      ),
    ),
    el('div', { class: 'settings-stack' }, ...children),
  );
}

function onDispose(ctx, state) {
  try {
    if (ctx && typeof ctx.onDispose === 'function') {
      ctx.onDispose(() => {
        state.disposed = true;
      });
    }
  } catch {
    /* disposer registration is best effort */
  }
}

// --- Appearance (theme radio group; shared by Settings & Account) -----------

function buildThemeSection({ idPrefix, headingId, title, description, onLocaleChanged }) {
  const labelId = `${idPrefix}-label`;
  const status = el('p', {
    class: 'visually-hidden',
    id: `${idPrefix}-status`,
    role: 'status',
    'aria-live': 'polite',
  });
  const group = el('div', {
    class: 'settings-theme-options',
    role: 'radiogroup',
    'aria-labelledby': labelId,
  });
  const current = currentThemePreference();
  const inputsByValue = new Map();
  for (const option of THEME_OPTIONS) {
    const optionLabel = t(option.labelKey);
    const inputId = `${idPrefix}-${option.value}`;
    const input = el('input', {
      class: 'settings-theme-input',
      type: 'radio',
      id: inputId,
      name: 'theme-preference',
      value: option.value,
    });
    input.type = 'radio';
    input.id = inputId;
    input.name = 'theme-preference';
    input.value = option.value;
    input.checked = option.value === current;
    inputsByValue.set(option.value, input);
    input.addEventListener('change', () => {
      if (!input.checked) return;
      try {
        setThemePreference(option.value);
        status.textContent = t('settings.theme.status', { label: optionLabel });
      } catch {
        status.textContent = t('settings.theme.error');
      }
    });
    const label = el(
      'label',
      { class: 'settings-theme-option', htmlFor: inputId },
      input,
      icon(option.icon, { size: 20 }),
      el('span', { class: 'settings-theme-option-label' }, optionLabel),
    );
    group.append(label);
  }
  const languageField = formField({
    id: `${idPrefix}-language`,
    name: 'interface_language',
    label: t('settings.language.label'),
    type: 'select',
    value: getLocale(),
    options: SUPPORTED_LOCALES.map((loc) => ({ value: loc.code, label: loc.nativeLabel })),
    hint: t('settings.language.hint'),
  });
  languageField.input.addEventListener('change', () => {
    const next = setLocale(languageField.input.value);
    const chosen = SUPPORTED_LOCALES.find((loc) => loc.code === next);
    status.textContent = t('settings.language.status', { label: chosen ? chosen.nativeLabel : next });
    if (typeof onLocaleChanged === 'function') onLocaleChanged(next);
  });
  const amoledField = formField({
    id: `${idPrefix}-amoled`,
    name: 'amoled_dark',
    label: t('settings.amoled.label'),
    type: 'toggle',
    value: getAmoledDark(),
    hint: t('settings.amoled.hint'),
  });
  amoledField.input.addEventListener('change', () => {
    const enabled = setAmoledDark(Boolean(amoledField.input.checked));
    status.textContent = enabled ? 'AMOLED black enabled.' : 'AMOLED black disabled.';
  });
  const currentAccent = getAccentColor();
  const accentLabelId = `${idPrefix}-accent-label`;
  const swatches = el('div', { class: 'settings-accent-swatches', role: 'group', 'aria-labelledby': accentLabelId });
  const picker = el('input', {
    class: 'settings-accent-picker',
    type: 'color',
    id: `${idPrefix}-accent-picker`,
    value: currentAccent || '#6750a4',
    'aria-label': 'Pick custom accent color',
  });
  const hexInput = el('input', {
    class: 'field-input settings-accent-hex',
    type: 'text',
    id: `${idPrefix}-accent-hex`,
    value: currentAccent || '',
    maxlength: 7,
    spellcheck: 'false',
    autocomplete: 'off',
    placeholder: '#6750a4',
    'aria-label': 'Accent color hex value',
  });
  const resetBtn = button({
    label: t('common.reset'),
    variant: 'text',
    onClick: () => applyAccent(null),
  });
  const swatchButtons = [];
  function syncAccentUi(activeHex) {
    for (const entry of swatchButtons) {
      const selected = (entry.hex || null) === (activeHex || null);
      entry.btn.setAttribute('aria-pressed', selected ? 'true' : 'false');
    }
    hexInput.value = activeHex || '';
    picker.value = activeHex || '#6750a4';
    resetBtn.disabled = !activeHex;
  }
  function applyAccent(nextHex) {
    const applied = setAccentColor(nextHex);
    syncAccentUi(applied);
    status.textContent = applied ? `Accent color set to ${applied}.` : 'Accent color reset to default.';
  }
  for (const preset of ACCENT_PRESETS) {
    const btn = el('button', {
      type: 'button',
      class: `settings-accent-swatch settings-accent-swatch--${preset.id}`,
      title: preset.label,
      'aria-label': preset.label,
      'aria-pressed': 'false',
      onClick: () => applyAccent(preset.hex),
    });
    swatchButtons.push({ hex: preset.hex, btn });
    swatches.append(btn);
  }
  picker.addEventListener('input', () => applyAccent(picker.value));
  hexInput.addEventListener('change', () => {
    const v = hexInput.value.trim();
    if (!v) applyAccent(null);
    else if (HEX_COLOR_RE.test(v)) applyAccent(v);
  });
  syncAccentUi(currentAccent);
  const accentRow = el('div', { class: 'settings-accent-row' }, swatches, picker, hexInput, resetBtn);
  const section = el(
    'section',
    { class: 'card settings-section settings-appearance', 'aria-labelledby': headingId },
    el('h2', { class: 'section-title', id: headingId }, title),
    el('p', { class: 'muted settings-section-desc' }, description),
    el('p', { class: 'field-label settings-theme-label', id: labelId }, t('settings.theme.label')),
    group,
    el('div', { class: 'settings-language-row' }, languageField.wrapper),
    el('div', { class: 'settings-amoled-row' }, amoledField.wrapper),
    el('p', { class: 'field-label settings-accent-label', id: accentLabelId }, t('settings.accent.label')),
    accentRow,
    status,
  );
  // Keep controls in sync when remote preferences apply while this view is open.
  let seenConnected = false;
  const checkConnected = () => {
    if (section.isConnected) {
      seenConnected = true;
      return true;
    }
    return !seenConnected;
  };
  const offTheme = onThemeChange((detail) => {
    if (!checkConnected()) {
      offTheme();
      return;
    }
    const target = inputsByValue.get(detail.preference);
    if (target) target.checked = true;
    amoledField.input.checked = Boolean(detail.amoled);
    syncAccentUi(detail.accent || null);
  });
  const offLocale = onLocaleChange((nextLocale) => {
    if (!checkConnected()) {
      offLocale();
      return;
    }
    if (languageField.input.value !== nextLocale) {
      languageField.input.value = nextLocale;
    }
  });
  return section;
}

// --- API keys: create form + one-time secret dialog -------------------------

function buildCreateKeyForm() {
  const name = createFormField({
    id: 'api-key-name',
    name: 'name',
    label: 'Key name',
    type: 'text',
    autocomplete: 'off',
    placeholder: 'e.g. Backup script',
    hint: 'A label to recognize this key later (1–64 characters).',
    maxlength: 64,
  });
  name.input.setAttribute('autocomplete', 'off');
  const alert = createFormAlert('api-key-create-error');
  const scopeError = el('p', {
    class: 'field-error settings-scope-error',
    id: 'api-key-scopes-error',
    role: 'alert',
    hidden: true,
  });
  scopeError.hidden = true;
  const checkboxes = [];
  const options = el('div', {
    class: 'settings-scope-options',
    role: 'group',
    'aria-labelledby': 'api-key-scopes-label',
  });
  for (const scope of API_SCOPES) {
    const inputId = `api-key-scope-${scope.id.replace(/[^a-z0-9]+/gi, '-')}`;
    const input = el('input', { type: 'checkbox', id: inputId, name: 'scopes', value: scope.id });
    input.type = 'checkbox';
    input.id = inputId;
    input.name = 'scopes';
    input.value = scope.id;
    input.checked = scope.defaultOn;
    input.dataset.scope = scope.id;
    if (scope.id === 'admin') input.setAttribute('aria-describedby', 'api-key-admin-warning');
    input.addEventListener('change', () => {
      if (scopeError.hidden === false) {
        scopeError.hidden = true;
        scopeError.textContent = '';
      }
    });
    checkboxes.push(input);
    options.append(
      el(
        'label',
        { class: 'settings-scope-option', htmlFor: inputId },
        input,
        el(
          'span',
          { class: 'settings-scope-option-text' },
          el('span', { class: 'settings-scope-option-name' }, el('code', {}, scope.id)),
          el('span', { class: 'settings-scope-option-label' }, scope.label),
          el('span', { class: 'settings-scope-option-desc muted' }, scope.description),
        ),
      ),
    );
  }
  const presets = [
    { label: 'Read-only', values: ['read:watch', 'read:read', 'read:listen'] },
    { label: 'Progress sync', values: ['read:watch', 'read:read', 'read:listen', 'write:progress'] },
    { label: 'Full admin', values: API_SCOPE_IDS },
  ];
  const presetRow = el(
    'div',
    { class: 'settings-scope-presets' },
    el('span', { class: 'field-label', id: 'api-key-presets-label' }, 'Presets'),
  );
  for (const preset of presets) {
    const presetBtn = button({
      label: preset.label,
      variant: 'outlined',
      type: 'button',
      className: 'settings-scope-preset',
    });
    presetBtn.addEventListener('click', () => {
      for (const cb of checkboxes) cb.checked = preset.values.includes(cb.value);
      scopeError.hidden = true;
      scopeError.textContent = '';
    });
    presetRow.append(presetBtn);
  }
  const scopeField = el(
    'div',
    { class: 'field' },
    el('p', { class: 'field-label', id: 'api-key-scopes-label' }, 'Scopes'),
    presetRow,
    options,
    el(
      'p',
      { class: 'field-hint settings-admin-warning', id: 'api-key-admin-warning' },
      'Admin scope grants full control of the server — libraries, users, ACLs, settings, and backups. Only enable it for trusted automation.',
    ),
    scopeError,
  );
  const externalInput = el('input', {
    type: 'checkbox',
    id: 'api-key-allow-external',
    name: 'allow_external',
    value: 'true',
  });
  externalInput.type = 'checkbox';
  externalInput.id = 'api-key-allow-external';
  externalInput.name = 'allow_external';
  externalInput.checked = false;
  const externalField = el(
    'div',
    { class: 'field' },
    el('p', { class: 'field-label', id: 'api-key-external-label' }, 'External access'),
    el(
      'label',
      { class: 'settings-scope-option', htmlFor: 'api-key-allow-external' },
      externalInput,
      el(
        'span',
        { class: 'settings-scope-option-text' },
        el('span', { class: 'settings-scope-option-label' }, 'Allow external bridge access'),
        el(
          'span',
          { class: 'settings-scope-option-desc muted' },
          'Permit this key on the isolated external API bridge (e.g. Cloudflare Tunnel). Admin scope still requires admin bridge access enabled on the server.',
        ),
      ),
    ),
  );
  const form = el(
    'form',
    { class: 'form settings-form', id: 'api-key-create-form' },
    name.wrapper,
    scopeField,
    externalField,
    alert.node,
  );
  form.noValidate = true;
  function clearScopeError() {
    scopeError.hidden = true;
    scopeError.textContent = '';
  }
  function setScopeError(message) {
    scopeError.textContent = message;
    scopeError.hidden = false;
  }
  const ui = {
    form,
    name,
    checkboxes,
    externalInput,
    alert,
    setScopeError,
    clearScopeError,
    onEnter: null,
    validate() {
      alert.clear();
      name.clear();
      clearScopeError();
      let focusTarget = null;
      const keyName = name.input.value.trim();
      const length = [...keyName].length;
      if (!keyName) {
        name.setError('Give this key a name.');
        focusTarget = name.input;
      } else if (length > 64) {
        name.setError('Key name must be at most 64 characters.');
        focusTarget = name.input;
      }
      const chosen = checkboxes.filter((cb) => cb.checked).map((cb) => cb.value);
      if (!chosen.length) {
        setScopeError('Select at least one scope.');
        if (!focusTarget) focusTarget = checkboxes[0];
      }
      if (focusTarget) focusElement(focusTarget);
      return {
        ok: !focusTarget,
        name: keyName,
        scopes: chosen,
        allowExternal: Boolean(externalInput.checked),
      };
    },
  };
  name.input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      if (typeof ui.onEnter === 'function') ui.onEnter();
    }
  });
  return ui;
}

function showCreatedKeyDialog(created) {
  let token = created && typeof created.token === 'string' ? created.token : '';
  const key = created && created.key && typeof created.key === 'object' ? created.key : {};
  const keyName = typeof key.name === 'string' && key.name ? key.name : 'Untitled key';
  const prefix = typeof key.prefix === 'string' ? key.prefix : '';
  const secretInput = el('input', {
    class: 'settings-secret-input',
    type: 'text',
    id: 'api-key-secret',
    readonly: true,
    autocomplete: 'off',
    spellcheck: 'false',
    'aria-describedby': 'api-key-secret-hint',
  });
  secretInput.readOnly = true;
  secretInput.value = token;
  secretInput.setAttribute('autocapitalize', 'off');
  const copyBtn = button({ label: 'Copy', variant: 'tonal', icon: 'copy', id: 'api-key-copy' });
  copyBtn.addEventListener('click', async () => {
    const value = secretInput.value || token;
    let copied = false;
    try {
      if (
        typeof navigator !== 'undefined' &&
        navigator.clipboard &&
        typeof navigator.clipboard.writeText === 'function'
      ) {
        await navigator.clipboard.writeText(value);
        copied = true;
      }
    } catch {
      copied = false;
    }
    if (!copied) {
      try {
        focusElement(secretInput);
        secretInput.select();
        if (typeof secretInput.setSelectionRange === 'function') {
          secretInput.setSelectionRange(0, secretInput.value.length);
        }
        copied =
          typeof document !== 'undefined' &&
          typeof document.execCommand === 'function' &&
          document.execCommand('copy');
      } catch {
        copied = false;
      }
    }
    if (copied) {
      showSnackbar('Copied', { variant: 'success' });
    } else {
      showSnackbar('Copy failed — select and copy manually', { variant: 'error' });
      try {
        focusElement(secretInput);
        secretInput.select();
      } catch {
        /* ignore */
      }
    }
  });
  const body = el(
    'div',
    { class: 'settings-form settings-secret' },
    el(
      'div',
      { class: 'alert alert-info settings-secret-warning', role: 'note' },
      icon('warning', { size: 20 }),
      el('span', {}, "Copy this key now. You won't be able to see it again."),
    ),
    el(
      'p',
      { class: 'muted' },
      'Key ',
      el('strong', {}, keyName),
      prefix ? ' · prefix ' : '',
      prefix ? el('code', {}, prefix) : null,
      key.allow_external ? ' · external bridge enabled' : '',
      '. Send it as ',
      el('code', {}, 'Authorization: Bearer <key>'),
      '.',
    ),
    el(
      'div',
      { class: 'field settings-secret-field' },
      el('label', { class: 'field-label', htmlFor: 'api-key-secret' }, 'Secret token'),
      secretInput,
      el(
        'p',
        { class: 'field-hint', id: 'api-key-secret-hint' },
        'Store it in a password manager or secret store. Treat it like a password.',
      ),
    ),
    el('div', { class: 'settings-secret-actions' }, copyBtn),
  );
  try {
    const opened = openDialog({
      title: 'API key created',
      body,
      actions: [{ label: 'Done', variant: 'filled', id: 'api-key-secret-done' }],
      size: 'medium',
      id: 'api-key-created-dialog',
      onClose: () => {
        token = '';
        try {
          secretInput.value = '';
        } catch {
          /* ignore */
        }
      },
    });
    // Make Copy the initial focus (the primary action of this dialog) rather
    // than the trailing Done button.
    queueMicrotask(() => {
      if (opened && opened.dialog && opened.dialog.open && copyBtn.isConnected) focusElement(copyBtn);
    });
  } catch {
    /* If the dialog cannot open, the key still exists; the list will show it. */
  }
}

function mergeKeys(existing, newKey) {
  const base = Array.isArray(existing) ? existing.slice() : [];
  const id = String(newKey.id);
  const index = base.findIndex((key) => key && String(key.id) === id);
  if (index >= 0) base[index] = newKey;
  else base.push(newKey);
  return base;
}

export {
  API_SCOPES,
  buildThemeSection,
  buildCreateKeyForm,
  showCreatedKeyDialog,
  mergeKeys,
  formatTimestamp,
  summarizeDevice,
  finishSignOut,
  readAuthState,
  onDispose,
  makePage,
};
