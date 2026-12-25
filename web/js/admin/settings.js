// Admin · Settings & Branding — server settings form (branding, search,
// transcoding, metadata providers, translation defaults, AO3, backup retention)
// plus backup export / download / validated restore.

import { el, icon, showSnackbar, confirmDialog, openDialog, emptyState, formatBytes } from '../core/components.js';
import { getSettings, updateSettings, exportBackup, listBackups, backupDownloadUrl, restoreBackup, getServerMeta, errorMessage } from './api_admin.js';
import { adminButton, adminField, panel, setBtnBusy, fmtDateTime, adminLoading, adminError, alertRegion, setAlert, captureFocus, restoreFocus } from './admin_shell.js';

const PROVIDER_OPTIONS = [
  { value: 'libre_translate', label: 'LibreTranslate' },
  { value: 'ctranslate2', label: 'CTranslate2' },
  { value: 'ollama', label: 'Ollama' },
  { value: 'openai', label: 'OpenAI' },
  { value: 'gemini', label: 'Gemini' },
  { value: 'claude', label: 'Claude' },
];
const HW_OPTIONS = [
  { value: 'auto', label: 'Auto (detect best available)' },
  { value: 'none', label: 'None (software only)' },
  { value: 'vaapi', label: 'VAAPI (Intel / AMD)' },
  { value: 'qsv', label: 'Intel Quick Sync (QSV)' },
  { value: 'nvenc', label: 'NVIDIA NVENC' },
];
const HEX_RE = /^#[0-9a-fA-F]{6}$/;
const URL_RE = /^https?:\/\//i;
function normalizeSettings(raw) {
  const s = raw && typeof raw === 'object' ? raw : {};
  const b = s.branding && typeof s.branding === 'object' ? s.branding : {};
  const t = s.translation && typeof s.translation === 'object' ? s.translation : {};
  const a = s.ao3 && typeof s.ao3 === 'object' ? s.ao3 : {};
  const num = (value, fallback) => (Number.isFinite(Number(value)) ? Number(value) : fallback);
  return {
    branding: {
      title: typeof b.title === 'string' ? b.title : '',
      tagline: typeof b.tagline === 'string' ? b.tagline : '',
      accent: typeof b.accent === 'string' && HEX_RE.test(b.accent) ? b.accent : null,
    },
    search_index_budget_mib: num(s.search_index_budget_mib, 64),
    hw_transcode: ['auto', 'none', 'vaapi', 'qsv', 'nvenc'].includes(s.hw_transcode) ? s.hw_transcode : 'auto',
    metadata_providers: Array.isArray(s.metadata_providers)
      ? s.metadata_providers
        .filter((p) => p && typeof p === 'object' && p.id !== undefined && p.id !== null)
        .map((p) => ({
          id: String(p.id), name: typeof p.name === 'string' && p.name ? p.name : String(p.id),
          enabled: Boolean(p.enabled), base_url: typeof p.base_url === 'string' ? p.base_url : '',
          supported_kinds: Array.isArray(p.supported_kinds) ? p.supported_kinds.map(String) : [],
          requires_api_key: Boolean(p.requires_api_key), api_key_configured: Boolean(p.api_key_configured),
        }))
      : [],
    translation: {
      default_provider: typeof t.default_provider === 'string' ? t.default_provider : 'libre_translate',
      default_source_language: typeof t.default_source_language === 'string' ? t.default_source_language : 'auto',
      default_target_language: typeof t.default_target_language === 'string' ? t.default_target_language : 'en',
      default_model: typeof t.default_model === 'string' ? t.default_model : '',
      default_endpoint: typeof t.default_endpoint === 'string' ? t.default_endpoint : '',
      audit_retention_days: num(t.audit_retention_days, 90),
    },
    ao3: {
      enabled: a.enabled === undefined ? true : Boolean(a.enabled),
      base_url: typeof a.base_url === 'string' ? a.base_url : '',
      rate_limit_rpm: num(a.rate_limit_rpm, 60),
      flaresolverr_url: typeof a.flaresolverr_url === 'string' ? a.flaresolverr_url : '',
    },
    backup_retention: num(s.backup_retention, 7),
  };
}
function checkRow({ id, input, title, hint = '' }) {
  return el('div', { class: 'admin-check-row-wrap' },
    el('label', { class: 'admin-check-row', htmlFor: id },
      input,
      el('span', { class: 'admin-check-text' },
        el('span', { class: 'admin-check-title' }, title),
        hint ? el('span', { class: 'admin-check-hint muted' }, hint) : null)));
}
function kvRow(label, value) {
  return el('div', { class: 'admin-kv-row' },
    el('dt', { class: 'admin-kv-label' }, label),
    el('dd', { class: 'admin-kv-value admin-kv-strong' }, String(value)));
}
function intValue(input) {
  const raw = String(input.value).trim();
  if (!/^-?\d+$/.test(raw)) return null;
  const parsed = Number(raw);
  return Number.isSafeInteger(parsed) ? parsed : null;
}
function setSelectValue(select, value) {
  const target = value === undefined || value === null ? '' : String(value);
  if (![...select.options].some((option) => option.value === target)) {
    select.append(el('option', { value: target }, target || '—'));
  }
  select.value = target;
}

export async function mount(container, ctx = {}) {
  const state = {
    settings: null,
    backups: [],
    backupsError: '',
    backupsLoading: false,
    exporting: false,
    validating: false,
    restoring: false,
    saving: false,
    disposed: false,
  };
  const refs = {
    form: null, error: null, saveBtn: null, resetBtn: null, status: null,
    providersTbody: null, providerInputs: new Map(),
  };

  const root = el('div', { class: 'admin-tab admin-tab--settings', id: 'admin-settings' });
  const formHost = el('div', { class: 'admin-settings-form-host', id: 'admin-settings-form-host' });
  const backupHost = el('div', { class: 'admin-backup-host', id: 'admin-backup-host' });
  root.append(formHost, backupHost);
  container.replaceChildren(root);
  // --- shared small helpers ---------------------------------------------------

  function clearFormError() {
    if (refs.error) setAlert(refs.error, '');
  }

  function clearBackupAlert() {
    if (refs.backupAlert) setAlert(refs.backupAlert, '');
  }

  function setBackupAlert(message) {
    if (refs.backupAlert) setAlert(refs.backupAlert, message);
  }
  // ===========================================================================
  // Settings form
  // ===========================================================================

  function renderProviderRows() {
    if (!refs.providersTbody) return;
    const providers = (state.settings && state.settings.metadata_providers) || [];
    refs.providerInputs = new Map();
    refs.providersTbody.replaceChildren(...providers.map((provider) => {
      const id = String(provider.id);
      const name = provider.name || id;
      const enabled = el('input', {
        type: 'checkbox', id: `settings-provider-${id}`, dataset: { providerId: id }, 'aria-label': `Enable ${name}`,
      });
      enabled.checked = Boolean(provider.enabled);
      const url = el('input', {
        class: 'admin-input admin-input--mono', type: 'text', id: `settings-provider-${id}-url`,
        dataset: { providerUrl: id }, 'aria-label': `Base URL for ${name}`, placeholder: 'https://…',
        autocomplete: 'off', spellcheck: 'false', value: provider.base_url || '',
      });
      const apiKey = provider.requires_api_key
        ? el('input', {
          class: 'admin-input admin-input--mono', type: 'password', id: `settings-provider-${id}-key`,
          dataset: { providerKey: id }, 'aria-label': `API key for ${name}`, autocomplete: 'new-password',
          placeholder: provider.api_key_configured ? 'Configured (leave blank to keep)' : 'Enter API key',
        })
        : null;
      refs.providerInputs.set(id, { enabled, url, apiKey, provider });
      return el('tr', { dataset: { providerRow: id } },
        el('td', { class: 'admin-cell-name' }, el('div', { class: 'admin-name-wrap' },
          el('strong', { class: 'admin-strong' }, name), el('code', { class: 'admin-code muted' }, id))),
        el('td', { class: 'admin-cell-toggle' }, el('label', { class: 'admin-check admin-check--bare', htmlFor: `settings-provider-${id}` },
          enabled, el('span', { class: 'visually-hidden' }, `Enable ${name}`))),
        el('td', { class: 'admin-cell-url' }, url),
        el('td', { class: 'admin-cell-key' }, apiKey || el('span', { class: 'muted' }, 'Not required')),
        el('td', { class: 'admin-cell-kinds' }, provider.supported_kinds.length
          ? el('div', { class: 'admin-scope-chips' }, ...provider.supported_kinds.map((kind) => el('span', { class: 'admin-scope-chip' }, kind)))
          : el('span', { class: 'muted' }, '—')));
    }));
  }

  function applySettings(settings) {
    if (!refs.form || !settings) return;
    const r = refs;
    r.title.value = settings.branding.title || '';
    r.tagline.value = settings.branding.tagline || '';
    const accent = settings.branding.accent && HEX_RE.test(settings.branding.accent) ? settings.branding.accent : '';
    r.accent.value = accent;
    r.accentPicker.value = accent || '#6750a4';
    r.budget.value = String(settings.search_index_budget_mib ?? 64);
    setSelectValue(r.hw, settings.hw_transcode || 'auto');
    setSelectValue(r.translationProvider, settings.translation.default_provider || 'libre_translate');
    r.translationSource.value = settings.translation.default_source_language || '';
    r.translationTarget.value = settings.translation.default_target_language || '';
    r.translationModel.value = settings.translation.default_model || '';
    r.translationEndpoint.value = settings.translation.default_endpoint || '';
    r.translationAuditDays.value = String(settings.translation.audit_retention_days ?? 90);
    r.ao3Enabled.checked = Boolean(settings.ao3.enabled);
    r.ao3BaseUrl.value = settings.ao3.base_url || '';
    r.ao3Rate.value = String(settings.ao3.rate_limit_rpm ?? 60);
    r.ao3Flare.value = settings.ao3.flaresolverr_url || '';
    r.backupRetention.value = String(settings.backup_retention ?? 7);
    const wanted = (settings.metadata_providers || []).map((p) => String(p.id));
    const rendered = [...r.providerInputs.keys()];
    if (wanted.length !== rendered.length || wanted.some((id) => !r.providerInputs.has(id))) {
      renderProviderRows();
    } else {
      for (const provider of settings.metadata_providers || []) {
        const row = r.providerInputs.get(String(provider.id));
        if (!row) continue;
        row.enabled.checked = Boolean(provider.enabled);
        row.url.value = provider.base_url || '';
      }
    }
    clearFormError();
    for (const node of r.form.querySelectorAll('[aria-invalid]')) node.removeAttribute('aria-invalid');
  }

  function buildForm() {
    const s = state.settings || normalizeSettings({});
    const title = el('input', {
      class: 'admin-input', type: 'text', id: 'settings-title', name: 'branding.title', required: true,
      maxlength: 48, autocomplete: 'off', placeholder: 'Vundabar',
    });
    const tagline = el('input', {
      class: 'admin-input', type: 'text', id: 'settings-tagline', name: 'branding.tagline',
      maxlength: 96, autocomplete: 'off', placeholder: 'Watch & Read',
    });
    const accent = el('input', {
      class: 'admin-input admin-input--mono', type: 'text', id: 'settings-accent', name: 'branding.accent',
      maxlength: 7, autocomplete: 'off', spellcheck: 'false', placeholder: '#6750a4',
    });
    const accentPicker = el('input', {
      class: 'admin-color', type: 'color', id: 'settings-accent-picker', 'aria-label': 'Pick accent color',
    });
    const accentRow = el('div', { class: 'admin-accent-row' }, accentPicker, accent);
    const budget = el('input', {
      class: 'admin-input admin-input--num', type: 'number', id: 'settings-search-budget',
      name: 'search_index_budget_mib', min: '8', max: '1024', step: '1', inputmode: 'numeric', required: true,
    });
    const hw = el('select', { class: 'admin-input admin-select', id: 'settings-hw-transcode', name: 'hw_transcode' },
      ...HW_OPTIONS.map((opt) => el('option', { value: opt.value }, opt.label)));
    const providersTbody = el('tbody');
    const translationProvider = el('select', {
      class: 'admin-input admin-select', id: 'settings-translation-provider', name: 'translation.default_provider',
    }, ...PROVIDER_OPTIONS.map((opt) => el('option', { value: opt.value }, opt.label)));
    const translationSource = el('input', {
      class: 'admin-input', type: 'text', id: 'settings-translation-source', name: 'translation.default_source_language',
      maxlength: 16, autocomplete: 'off', placeholder: 'auto',
    });
    const translationTarget = el('input', {
      class: 'admin-input', type: 'text', id: 'settings-translation-target', name: 'translation.default_target_language',
      maxlength: 16, autocomplete: 'off', placeholder: 'en', required: true,
    });
    const translationModel = el('input', {
      class: 'admin-input', type: 'text', id: 'settings-translation-model', name: 'translation.default_model',
      maxlength: 128, autocomplete: 'off', placeholder: 'e.g. gpt-4o-mini, qwen2.5',
    });
    const translationEndpoint = el('input', {
      class: 'admin-input admin-input--mono', type: 'text', id: 'settings-translation-endpoint',
      name: 'translation.default_endpoint', maxlength: 512, autocomplete: 'off', spellcheck: 'false',
      placeholder: 'http://127.0.0.1:5000',
    });
    const translationAuditDays = el('input', {
      class: 'admin-input admin-input--num', type: 'number', id: 'settings-translation-audit-days',
      name: 'translation.audit_retention_days', min: '1', max: '3650', step: '1', inputmode: 'numeric',
    });
    const ao3Enabled = el('input', { type: 'checkbox', id: 'settings-ao3-enabled', name: 'ao3.enabled' });
    const ao3BaseUrl = el('input', {
      class: 'admin-input admin-input--mono', type: 'text', id: 'settings-ao3-base-url', name: 'ao3.base_url',
      maxlength: 512, autocomplete: 'off', spellcheck: 'false', placeholder: 'https://archiveofourown.org',
    });
    const ao3Rate = el('input', {
      class: 'admin-input admin-input--num', type: 'number', id: 'settings-ao3-rate', name: 'ao3.rate_limit_rpm',
      min: '1', max: '120', step: '1', inputmode: 'numeric',
    });
    const ao3Flare = el('input', {
      class: 'admin-input admin-input--mono', type: 'text', id: 'settings-ao3-flaresolverr',
      name: 'ao3.flaresolverr_url', maxlength: 512, autocomplete: 'off', spellcheck: 'false',
      placeholder: 'http://127.0.0.1:8191 (optional)',
    });
    const backupRetention = el('input', {
      class: 'admin-input admin-input--num', type: 'number', id: 'settings-backup-retention',
      name: 'backup_retention', min: '1', max: '365', step: '1', inputmode: 'numeric',
    });
    const error = alertRegion('admin-settings-error');
    const status = el('span', { class: 'admin-settings-status muted', id: 'admin-settings-status', role: 'status', 'aria-live': 'polite' });
    const resetBtn = adminButton({
      id: 'admin-settings-reset', label: 'Reset changes', iconName: 'refresh', variant: 'text',
      onClick: () => {
        applySettings(state.settings);
        if (refs.status) refs.status.textContent = 'Reverted unsaved changes.';
        if (refs.title) refs.title.focus();
      },
    });
    const saveBtn = adminButton({
      id: 'admin-settings-save', label: 'Save settings', iconName: 'check', variant: 'filled', type: 'submit',
    });

    const providersBody = (s.metadata_providers || []).length
      ? el('div', { class: 'table-wrap' },
        el('table', { class: 'data-table admin-table admin-providers-table', id: 'settings-providers-table' },
          el('caption', { class: 'visually-hidden' }, 'Metadata providers'),
          el('thead', {}, el('tr', {},
            el('th', { scope: 'col' }, 'Provider'), el('th', { scope: 'col' }, 'Enabled'),
            el('th', { scope: 'col' }, 'Base URL'), el('th', { scope: 'col' }, 'API Key'), el('th', { scope: 'col' }, 'Supported kinds'))),
          providersTbody))
      : el('p', { class: 'admin-inline-empty muted' }, 'No metadata providers are available on this server.');

    const form = el('form', {
      id: 'admin-settings-form', class: 'admin-form admin-settings-form', novalidate: true,
      onSubmit: (event) => {
        event.preventDefault();
        save();
      },
    },
    panel({
      title: 'Branding',
      description: 'Shown in the app bar, login screen and browser title. Saving refreshes /api/v1/meta for every client.',
      body: el('div', { class: 'admin-form-grid' },
        adminField({ id: 'settings-title', label: 'Title', control: title, required: true, hint: '1–48 characters.' }),
        adminField({ id: 'settings-tagline', label: 'Tagline', control: tagline, hint: 'At most 96 characters; shown under the title.' }),
        adminField({
          id: 'settings-accent', label: 'Accent color', control: accentRow, className: 'admin-field--full',
          hint: 'Hex #RRGGBB for the resting accent palette; leave blank for the default. Pick a color or type a hex value.',
        })),
    }),
    panel({
      title: 'Search & transcoding',
      description: 'In-memory search index budget and hardware acceleration preference for playback transcodes.',
      body: el('div', { class: 'admin-form-grid' },
        adminField({
          id: 'settings-search-budget', label: 'Search index budget (MiB)', control: budget, required: true,
          hint: 'Whole number from 8 to 1024 MiB. Higher budgets speed up fuzzy/FTS search at the cost of memory.',
        }),
        adminField({
          id: 'settings-hw-transcode', label: 'Hardware transcoding', control: hw, required: true,
          hint: '“Auto” detects VAAPI/QSV/NVENC at runtime; “None” forces software transcoding.',
        })),
    }),
    panel({
      title: 'Metadata providers',
      description: 'Opt-in external metadata. Identify only queries enabled providers; disabled providers are never contacted.',
      body: providersBody,
    }),
    panel({
      title: 'Translation defaults',
      description: 'Server-level defaults for local translation; per-account preferences in Read override these.',
      body: el('div', { class: 'admin-form-grid' },
        adminField({ id: 'settings-translation-provider', label: 'Provider', control: translationProvider, hint: 'Default backend for the local translation hub.' }),
        adminField({ id: 'settings-translation-source', label: 'Source language', control: translationSource, hint: 'Language code, or “auto” to detect.' }),
        adminField({ id: 'settings-translation-target', label: 'Target language', control: translationTarget, required: true, hint: 'Language code, e.g. en, pt, ja.' }),
        adminField({ id: 'settings-translation-model', label: 'Model', control: translationModel, hint: 'Model name for OpenAI/Ollama/Gemini/Claude providers (optional).' }),
        adminField({ id: 'settings-translation-endpoint', label: 'Endpoint', control: translationEndpoint, hint: 'Base URL for the provider (http/https), or blank for the provider default.', className: 'admin-field--full' }),
        adminField({ id: 'settings-translation-audit-days', label: 'Audit retention (days)', control: translationAuditDays, hint: '1–3650 days. Translation audit rows older than this can be pruned.' })),
    }),
    panel({
      title: 'AO3',
      description: 'Passive, rate-governed Archive of Our Own client. External requests go only to this base URL.',
      body: el('div', { class: 'admin-form-options' },
        checkRow({
          id: 'settings-ao3-enabled', input: ao3Enabled, title: 'Enable AO3 integration',
          hint: 'When disabled, AO3 search and import endpoints report “unavailable”.',
        }),
        el('div', { class: 'admin-form-grid' },
          adminField({ id: 'settings-ao3-base-url', label: 'AO3 base URL', control: ao3BaseUrl, required: true, hint: 'http(s) URL of the AO3 site, e.g. https://archiveofourown.org.', className: 'admin-field--full' }),
          adminField({ id: 'settings-ao3-rate', label: 'Rate limit (requests/min)', control: ao3Rate, hint: '1–120 requests per minute; keep this conservative.' }),
          adminField({ id: 'settings-ao3-flaresolverr', label: 'FlareSolverr URL (optional)', control: ao3Flare, hint: 'http(s) URL of a FlareSolverr instance for Cloudflare challenges; leave blank to disable.', className: 'admin-field--full' }))),
    }),
    panel({
      title: 'Backup retention',
      description: 'Backups older than this are pruned automatically after export and during cache cleanup.',
      body: el('div', { class: 'admin-form-grid' },
        adminField({ id: 'settings-backup-retention', label: 'Backup retention (days)', control: backupRetention, required: true, hint: 'Whole number from 1 to 365 days.' })),
    }),
    error,
    el('div', { class: 'admin-form-actions admin-settings-actions' },
      status,
      el('div', { class: 'admin-settings-actions-buttons' }, resetBtn, saveBtn)));

    Object.assign(refs, {
      form, error, saveBtn, resetBtn, status,
      title, tagline, accent, accentPicker, budget, hw, providersTbody,
      translationProvider, translationSource, translationTarget, translationModel,
      translationEndpoint, translationAuditDays, ao3Enabled, ao3BaseUrl, ao3Rate, ao3Flare,
      backupRetention,
    });

    accent.setAttribute('aria-describedby', 'settings-accent-hint');
    accent.addEventListener('input', () => {
      const value = accent.value.trim();
      if (HEX_RE.test(value)) accentPicker.value = value;
      accent.removeAttribute('aria-invalid');
      clearFormError();
    });
    accentPicker.addEventListener('input', () => {
      accent.value = accentPicker.value;
      accent.removeAttribute('aria-invalid');
      clearFormError();
    });
    form.addEventListener('input', (event) => {
      const target = event.target;
      if (target && typeof target.removeAttribute === 'function') target.removeAttribute('aria-invalid');
      if (refs.error && refs.error.childNodes.length) clearFormError();
      if (refs.status && refs.status.textContent && event.target !== accent && event.target !== accentPicker) {
        refs.status.textContent = '';
      }
    });

    formHost.replaceChildren(form);
    renderProviderRows();
    applySettings(state.settings);
    refs.status.textContent = 'Loaded current settings.';
  }

  function collectPayload() {
    const r = refs;
    for (const node of r.form.querySelectorAll('[aria-invalid]')) node.removeAttribute('aria-invalid');
    const fail = (message, node) => {
      setAlert(r.error, message);
      if (node) {
        if (typeof node.setAttribute === 'function') node.setAttribute('aria-invalid', 'true');
        if (typeof node.focus === 'function') node.focus();
      }
      return null;
    };
    const title = r.title.value.trim();
    if (!title) return fail('Branding title is required (1–48 characters).', r.title);
    if (title.length > 48) return fail('Branding title must be at most 48 characters.', r.title);
    const tagline = r.tagline.value.trim();
    if (tagline.length > 96) return fail('Branding tagline must be at most 96 characters.', r.tagline);
    const accentRaw = r.accent.value.trim();
    let accent = null;
    if (accentRaw) {
      if (!HEX_RE.test(accentRaw)) return fail('Accent must be a hex color like #6750a4, or leave it blank.', r.accent);
      accent = accentRaw.toLowerCase();
    }
    const budget = intValue(r.budget);
    if (budget === null || budget < 8 || budget > 1024) return fail('Search index budget must be a whole number from 8 to 1024 MiB.', r.budget);
    const hw = r.hw.value;
    if (!['auto', 'none', 'vaapi', 'qsv', 'nvenc'].includes(hw)) return fail('Choose a valid hardware transcoding mode.', r.hw);
    const providers = [];
    for (const provider of (state.settings && state.settings.metadata_providers) || []) {
      const row = r.providerInputs.get(String(provider.id));
      const url = row ? row.url.value.trim() : (provider.base_url || '');
      if (!URL_RE.test(url)) {
        return fail(`Provider ${provider.name || provider.id}: base URL must start with http:// or https://.`, row ? row.url : null);
      }
      const rawKey = row && row.apiKey ? row.apiKey.value.trim() : '';
      const entry = {
        id: provider.id, name: provider.name, enabled: row ? row.enabled.checked : Boolean(provider.enabled),
        base_url: url, supported_kinds: provider.supported_kinds || [],
      };
      if (rawKey) entry.api_key = rawKey;
      providers.push(entry);
    }
    const translation = {
      default_provider: r.translationProvider.value || 'libre_translate',
      default_source_language: r.translationSource.value.trim(),
      default_target_language: r.translationTarget.value.trim(),
      default_model: r.translationModel.value.trim(),
      default_endpoint: r.translationEndpoint.value.trim(),
      audit_retention_days: intValue(r.translationAuditDays),
    };
    if (!translation.default_target_language) return fail('Translation target language is required (e.g. en).', r.translationTarget);
    if (translation.default_endpoint && !URL_RE.test(translation.default_endpoint)) {
      return fail('Translation endpoint must start with http:// or https://, or be left blank.', r.translationEndpoint);
    }
    if (translation.audit_retention_days === null || translation.audit_retention_days < 1 || translation.audit_retention_days > 3650) {
      return fail('Translation audit retention must be a whole number of days from 1 to 3650.', r.translationAuditDays);
    }
    const ao3Base = r.ao3BaseUrl.value.trim();
    if (!URL_RE.test(ao3Base)) return fail('AO3 base URL must start with http:// or https://.', r.ao3BaseUrl);
    const rate = intValue(r.ao3Rate);
    if (rate === null || rate < 1 || rate > 120) return fail('AO3 rate limit must be a whole number from 1 to 120 requests per minute.', r.ao3Rate);
    const flare = r.ao3Flare.value.trim();
    if (flare && !URL_RE.test(flare)) return fail('FlareSolverr URL must start with http:// or https://, or be left blank.', r.ao3Flare);
    const retention = intValue(r.backupRetention);
    if (retention === null || retention < 1 || retention > 365) return fail('Backup retention must be a whole number of days from 1 to 365.', r.backupRetention);
    setAlert(r.error, '');
    return {
      branding: { title, tagline, accent },
      search_index_budget_mib: budget,
      hw_transcode: hw,
      metadata_providers: providers,
      translation,
      ao3: { enabled: Boolean(r.ao3Enabled.checked), base_url: ao3Base, rate_limit_rpm: rate, flaresolverr_url: flare || null },
      backup_retention: retention,
    };
  }

  async function save() {
    if (state.saving || !refs.form) return;
    const payload = collectPayload();
    if (!payload) return;
    state.saving = true;
    setAlert(refs.error, '');
    setBtnBusy(refs.saveBtn, true, 'Saving…');
    refs.resetBtn.disabled = true;
    try {
      const res = await updateSettings(payload);
      if (state.disposed) return;
      state.saving = false;
      state.settings = normalizeSettings(res);
      setBtnBusy(refs.saveBtn, false);
      refs.resetBtn.disabled = false;
      applySettings(state.settings);
      if (refs.status) refs.status.textContent = `Saved at ${new Date().toLocaleTimeString()}.`;
      showSnackbar('Settings saved.', { variant: 'success' });
      try {
        await getServerMeta({ force: true });
      } catch {
        // Branding meta refresh is best-effort; the save itself succeeded.
      }
      if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
    } catch (err) {
      if (state.disposed) return;
      state.saving = false;
      setBtnBusy(refs.saveBtn, false);
      refs.resetBtn.disabled = false;
      setAlert(refs.error, errorMessage(err, 'Could not save settings.'));
    }
  }

  async function loadSettings({ initial = false } = {}) {
    if (state.disposed) return;
    if (initial || !refs.form) formHost.replaceChildren(adminLoading('Loading server settings…', 'detail', 2));
    try {
      const raw = await getSettings();
      if (state.disposed) return;
      state.settings = normalizeSettings(raw);
      if (!refs.form) {
        buildForm();
      } else {
        applySettings(state.settings);
        if (refs.status) refs.status.textContent = 'Reloaded from server.';
      }
    } catch (err) {
      if (state.disposed) return;
      const message = errorMessage(err, 'Could not load server settings.');
      if (!refs.form) {
        formHost.replaceChildren(adminError({
          title: 'Could not load settings', message, retry: () => loadSettings({ initial: true }),
        }));
      } else {
        setAlert(refs.error, message);
      }
    }
  }
  // ===========================================================================
  // Backups
  // ===========================================================================

  function buildBackupSection() {
    const exportBtn = adminButton({
      id: 'admin-backup-export', label: 'Export backup', iconName: 'backup', variant: 'tonal',
      onClick: () => exportBackupNow(),
    });
    const backupAlert = alertRegion('admin-backup-error');
    const listHost = el('div', { class: 'admin-backup-list-host', id: 'admin-backup-list-host' });
    const section = el('section', {
      class: 'admin-panel admin-panel--backup', id: 'admin-backup', 'aria-labelledby': 'admin-backup-title',
    },
    el('div', { class: 'admin-panel-head' },
      el('div', { class: 'admin-panel-heading' },
        el('h2', { class: 'admin-panel-title', id: 'admin-backup-title' }, 'Backups'),
        el('p', { class: 'admin-panel-desc' },
          'Export a consistent snapshot of library.db (accounts, libraries, ACLs and settings). Restoring validates the file first, then imports it; current sessions remain signed in and library files are never touched.')),
      el('div', { class: 'admin-panel-actions' }, exportBtn)),
    el('div', { class: 'admin-panel-body' }, backupAlert, listHost));
    refs.exportBtn = exportBtn;
    refs.backupAlert = backupAlert;
    refs.backupListHost = listHost;
    backupHost.replaceChildren(section);
  }

  function updateBackupControls() {
    if (refs.exportBtn) {
      const busy = state.exporting || state.validating || state.restoring;
      refs.exportBtn.disabled = busy;
      refs.exportBtn.setAttribute('aria-busy', state.exporting ? 'true' : 'false');
      if (!state.exporting) refs.exportBtn.removeAttribute('aria-busy');
    }
    if (refs.backupListHost) {
      const disabled = state.validating || state.restoring;
      refs.backupListHost.querySelectorAll('[data-action="restore"]').forEach((btn) => {
        btn.disabled = disabled;
      });
    }
  }

  function backupRow(backup) {
    const file = backup.file_name || '';
    const href = backupDownloadUrl(file);
    const sha = backup.sha256 || '';
    const disabled = state.validating || state.restoring;
    return el('tr', { dataset: { backupFile: file } },
      el('td', { class: 'admin-cell-name' },
        el('code', { class: 'admin-code admin-path--wrap', title: backup.path || file }, file || '—')),
      el('td', { class: 'admin-cell-num admin-tabular' }, formatBytes(Number(backup.bytes) || 0)),
      el('td', { class: 'admin-cell-when' }, fmtDateTime(backup.created_at)),
      el('td', { class: 'admin-cell-sha' }, el('code', { class: 'admin-code', title: sha || 'No checksum' }, sha ? `${sha.slice(0, 12)}…` : '—')),
      el('td', { class: 'admin-cell-actions' }, el('div', { class: 'admin-row-actions' },
        el('a', {
          class: 'btn btn--outlined admin-action-btn admin-download-btn', href,
          download: file || 'backup.db',
          'aria-label': `Download backup ${file}`,
          title: `Download ${file}`,
        }, icon('download', { size: 18 }), el('span', { class: 'admin-action-btn-label' }, 'Download')),
        adminButton({
          action: 'restore', label: 'Restore', iconName: 'backup', variant: 'outlined',
          dataset: { backupFile: file }, disabled,
          ariaLabel: `Restore backup ${file}`,
          title: `Validate and restore ${file}`,
          onClick: () => startRestore(file),
        }))));
  }

  function renderBackupList() {
    const host = refs.backupListHost;
    if (!host) return;
    if (state.backupsError) {
      host.replaceChildren(el('div', { class: 'admin-inline-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.backupsError),
        adminButton({ label: 'Retry backups', iconName: 'refresh', variant: 'outlined', onClick: () => loadBackups() })));
      return;
    }
    if (!state.backups.length) {
      host.replaceChildren(el('div', { class: 'admin-empty-wrap' },
        emptyState({
          icon: 'backup',
          title: 'No backups yet',
          message: 'Export a backup to create a consistent snapshot of accounts, libraries, ACLs and settings.',
          actionLabel: 'Export backup',
          onAction: () => exportBackupNow(),
        })));
      return;
    }
    host.replaceChildren(el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-backup-table', id: 'admin-backup-list' },
        el('caption', { class: 'visually-hidden' }, 'Available backups'),
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'File'), el('th', { scope: 'col' }, 'Size'),
          el('th', { scope: 'col' }, 'Created'), el('th', { scope: 'col' }, 'SHA-256'),
          el('th', { scope: 'col' }, 'Actions'))),
        el('tbody', {}, ...state.backups.map((backup) => backupRow(backup))))));
  }

  async function loadBackups({ initial = false } = {}) {
    if (state.disposed) return;
    state.backupsError = '';
    state.backupsLoading = true;
    if ((initial || !state.backups.length) && refs.backupListHost) {
      refs.backupListHost.replaceChildren(adminLoading('Loading backups…', 'table', 2));
    }
    updateBackupControls();
    try {
      const list = await listBackups();
      if (state.disposed) return;
      state.backups = Array.isArray(list) ? list : [];
      state.backupsLoading = false;
      state.backupsError = '';
      renderBackupList();
    } catch (err) {
      if (state.disposed) return;
      state.backupsLoading = false;
      state.backupsError = errorMessage(err, 'Could not load backups.');
      renderBackupList();
    } finally {
      if (!state.disposed) updateBackupControls();
    }
  }

  async function exportBackupNow() {
    if (state.exporting || state.validating || state.restoring) return;
    state.exporting = true;
    clearBackupAlert();
    updateBackupControls();
    try {
      const res = await exportBackup();
      if (state.disposed) return;
      state.exporting = false;
      const file = res && res.backup && res.backup.file_name ? res.backup.file_name : '';
      showSnackbar(file ? `Backup exported: ${file}` : 'Backup exported.', { variant: 'success' });
      await loadBackups();
    } catch (err) {
      if (state.disposed) return;
      state.exporting = false;
      const message = errorMessage(err, 'Could not export a backup.');
      setBackupAlert(message);
      showSnackbar(message, { variant: 'error' });
      updateBackupControls();
    }
  }

  function openRestoreDialog(fileName, validation) {
    let dlg = null;
    let restoring = false;
    const errorNode = alertRegion('restore-error');
    const cancelBtn = adminButton({
      id: 'admin-restore-cancel', label: 'Cancel', variant: 'text',
      onClick: () => {
        if (!restoring && dlg) dlg.close();
      },
    });
    const confirmBtn = adminButton({
      id: 'admin-restore-confirm', label: 'Restore backup', iconName: 'backup', variant: 'filled',
      onClick: () => confirmRestore(),
    });
    const counts = validation || {};
    const body = el('div', { class: 'admin-restore', id: 'admin-restore-dialog-body' },
      el('p', {}, 'The backup ', el('code', { class: 'admin-code' }, fileName), ' passed validation. Restoring replaces accounts, libraries, ACL grants and server settings with the contents of this backup.'),
      el('p', { class: 'muted' }, 'Current sessions remain signed in. Library files on disk are never modified; rescan libraries afterwards if their paths changed.'),
      el('dl', { class: 'admin-kv admin-restore-counts' },
        kvRow('Accounts', counts.accounts ?? 0),
        kvRow('Libraries', counts.libraries ?? 0),
        kvRow('Access grants', counts.access_grants ?? 0),
        kvRow('Settings', counts.settings ?? 0)),
      counts.message ? el('p', { class: 'muted admin-restore-msg' }, counts.message) : null,
      errorNode,
      el('div', { class: 'admin-dialog-actions' }, cancelBtn, confirmBtn));

    async function confirmRestore() {
      if (restoring || state.disposed) return;
      restoring = true;
      state.restoring = true;
      setAlert(errorNode, '');
      setBtnBusy(confirmBtn, true, 'Restoring…');
      cancelBtn.disabled = true;
      updateBackupControls();
      try {
        const res = await restoreBackup(fileName, true);
        if (state.disposed) return;
        restoring = false;
        state.restoring = false;
        if (dlg) dlg.close();
        const okCounts = res && Number.isFinite(Number(res.accounts));
        const summary = okCounts
          ? ` — ${res.accounts} account${Number(res.accounts) === 1 ? '' : 's'}, ${res.libraries ?? 0} librar${Number(res.libraries) === 1 ? 'y' : 'ies'}, ${res.access_grants ?? 0} access grant${Number(res.access_grants) === 1 ? '' : 's'}, ${res.settings ?? 0} setting${Number(res.settings) === 1 ? '' : 's'}`
          : '';
        showSnackbar(`Backup restored${summary}.`, { variant: 'success' });
        updateBackupControls();
        await Promise.allSettled([loadBackups(), loadSettings()]);
        try {
          await getServerMeta({ force: true });
        } catch {
          // Branding meta refresh is best-effort.
        }
        if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
      } catch (err) {
        if (state.disposed) return;
        restoring = false;
        state.restoring = false;
        setBtnBusy(confirmBtn, false);
        cancelBtn.disabled = false;
        setAlert(errorNode, errorMessage(err, 'Could not restore the backup. No changes were applied.'));
        updateBackupControls();
      }
    }

    dlg = openDialog({ title: 'Restore backup?', body, size: 'medium', id: 'admin-restore-dialog' });
  }

  async function startRestore(fileName) {
    if (state.validating || state.restoring || state.exporting) return;
    const ok = await confirmDialog({
      title: 'Restore backup?',
      message: `Restore “${fileName}”? Vundabar validates the backup first, then asks you to confirm again before importing accounts, libraries, ACLs and settings. Current sessions remain signed in.`,
      confirmLabel: 'Validate backup', cancelLabel: 'Cancel', danger: true,
    });
    if (!ok || state.disposed) return;
    state.validating = true;
    clearBackupAlert();
    updateBackupControls();
    try {
      const res = await restoreBackup(fileName, false);
      if (state.disposed) return;
      state.validating = false;
      updateBackupControls();
      if (!res || res.validated === false) {
        const message = (res && res.message) || 'The backup could not be validated. Nothing was restored.';
        setBackupAlert(message);
        showSnackbar(message, { variant: 'error' });
        return;
      }
      openRestoreDialog(fileName, res);
    } catch (err) {
      if (state.disposed) return;
      state.validating = false;
      const message = errorMessage(err, 'Could not validate the backup. Nothing was restored.');
      setBackupAlert(message);
      showSnackbar(message, { variant: 'error' });
      updateBackupControls();
    }
  }

  function dispose() {
    if (state.disposed) return;
    state.disposed = true;
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  buildBackupSection();
  await Promise.allSettled([loadSettings({ initial: true }), loadBackups({ initial: true })]);
  return dispose;
}
