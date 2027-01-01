// Shared per-language translation routing rules editor (used by both Read
// account preferences and Admin server defaults). Pure `el()` DOM — zero
// inline styles, zero `innerHTML`, write-only API key inputs.

import { button, el } from '../../core/components.js';

const MAX_ROUTES = 64;
const URL_RE = /^https?:\/\//i;

/** Normalize a BCP-47 tag (`zh_CN` -> `zh-cn`); `*`/`auto` -> `*` when allowed. */
export function normalizeLanguageTag(raw, allowWildcard = false) {
  const s = String(raw ?? '').trim().toLowerCase().replace(/_/g, '-');
  if (!s || s.length > 35) return null;
  if (s === '*' || s === 'auto') return allowWildcard ? '*' : null;
  const parts = s.split('-');
  for (let i = 0; i < parts.length; i += 1) {
    const part = parts[i];
    if (!part || part.length > 8) return null;
    const valid = i === 0 ? /^[a-z]+$/.test(part) : /^[a-z0-9]+$/.test(part);
    if (!valid) return null;
  }
  return s;
}

function hasUrlUserinfo(raw) {
  const sep = raw.indexOf('://');
  if (sep < 0) return false;
  const rest = raw.slice(sep + 3);
  const authority = rest.split(/[/?#]/, 1)[0] || '';
  return authority.includes('@') || authority.includes('\\');
}

function createRowState(route = {}, fallbackProvider = 'libre_translate') {
  return {
    source_language: route.source_language ? String(route.source_language) : '*',
    target_language: route.target_language ? String(route.target_language) : '',
    provider: route.provider ? String(route.provider) : fallbackProvider,
    endpoint: route.endpoint ? String(route.endpoint) : '',
    model: route.model ? String(route.model) : '',
    enabled: route.enabled === undefined ? true : Boolean(route.enabled),
    api_key_configured: Boolean(route.api_key_configured),
    api_key: '',
    clear_api_key: false,
  };
}

/**
 * Create a reusable editor for `TranslationRouteDto[]`.
 * Returns `{ element, setRoutes(list), getRoutes(), validate() }`.
 */
export function createTranslationRoutesEditor({
  idPrefix = 'tr-route',
  providers = [],
  languages = [],
  title = 'Language routing rules',
  description = 'Override provider, endpoint, model, or API key for specific language pairs (source → target).',
  onChange = null,
} = {}) {
  const defaultProvider = providers[0]?.value || 'libre_translate';
  let rows = [];
  let refs = [];

  const sourceListId = `${idPrefix}-source-list`;
  const targetListId = `${idPrefix}-target-list`;
  const sourceList = el(
    'datalist',
    { id: sourceListId },
    el('option', { value: '*' }, 'Any source (*)'),
    ...languages
      .filter((opt) => opt.value && opt.value !== 'auto')
      .map((opt) => el('option', { value: opt.value }, opt.label)),
  );
  const targetList = el(
    'datalist',
    { id: targetListId },
    ...languages
      .filter((opt) => opt.value && opt.value !== 'auto' && opt.value !== '*')
      .map((opt) => el('option', { value: opt.value }, opt.label)),
  );

  const errorEl = el('p', {
    class: 'read-inline-error',
    id: `${idPrefix}-error`,
    role: 'alert',
    hidden: true,
  });
  const tbody = el('tbody', { id: `${idPrefix}-body` });
  const emptyNote = el(
    'p',
    { class: 'field-hint', id: `${idPrefix}-empty` },
    'No language-specific rules configured. Jobs use the default provider and endpoint.',
  );
  const tableWrap = el(
    'div',
    { class: 'table-wrap' },
    el(
      'table',
      { class: 'data-table', id: `${idPrefix}-table` },
      el('caption', { class: 'visually-hidden' }, title),
      el(
        'thead',
        {},
        el(
          'tr',
          {},
          el('th', { scope: 'col' }, 'Source'),
          el('th', { scope: 'col' }, 'Target'),
          el('th', { scope: 'col' }, 'Provider'),
          el('th', { scope: 'col' }, 'Endpoint'),
          el('th', { scope: 'col' }, 'Model'),
          el('th', { scope: 'col' }, 'API key'),
          el('th', { scope: 'col' }, 'On'),
          el('th', { scope: 'col' }, 'Action'),
        ),
      ),
      tbody,
    ),
  );

  function notify() {
    errorEl.hidden = true;
    errorEl.textContent = '';
    if (typeof onChange === 'function') onChange();
  }

  function addRow() {
    if (rows.length >= MAX_ROUTES) {
      errorEl.textContent = `At most ${MAX_ROUTES} language routing rules are allowed.`;
      errorEl.hidden = false;
      return;
    }
    rows.push(createRowState({}, defaultProvider));
    render();
    notify();
    const last = refs[refs.length - 1];
    if (last && last.target) last.target.focus();
  }

  function removeRow(index) {
    rows.splice(index, 1);
    render();
    notify();
  }

  function render() {
    refs = [];
    tbody.textContent = '';
    const hasRows = rows.length > 0;
    tableWrap.hidden = !hasRows;
    emptyNote.hidden = hasRows;

    rows.forEach((row, index) => {
      const rowNum = index + 1;
      const source = el('input', {
        class: 'read-input',
        type: 'text',
        value: row.source_language,
        placeholder: '*',
        maxlength: 35,
        list: sourceListId,
        autocomplete: 'off',
        'aria-label': `Rule ${rowNum} source language`,
      });
      const target = el('input', {
        class: 'read-input',
        type: 'text',
        value: row.target_language,
        placeholder: 'e.g. zh-hans',
        maxlength: 35,
        list: targetListId,
        autocomplete: 'off',
        'aria-label': `Rule ${rowNum} target language`,
      });
      const provider = el(
        'select',
        {
          class: 'read-select',
          'aria-label': `Rule ${rowNum} provider`,
        },
        ...providers.map((opt) =>
          el('option', { value: opt.value, selected: opt.value === row.provider }, opt.label),
        ),
      );
      provider.value = row.provider;
      const endpoint = el('input', {
        class: 'read-input',
        type: 'url',
        value: row.endpoint,
        placeholder: 'Inherit default or https://…',
        maxlength: 512,
        autocomplete: 'off',
        'aria-label': `Rule ${rowNum} endpoint URL`,
      });
      const model = el('input', {
        class: 'read-input',
        type: 'text',
        value: row.model,
        placeholder: 'Optional model',
        maxlength: 128,
        autocomplete: 'off',
        'aria-label': `Rule ${rowNum} model`,
      });
      const apiKey = el('input', {
        class: 'read-input',
        type: 'password',
        value: '',
        placeholder: row.api_key_configured ? 'Saved (blank keeps)' : 'Optional',
        maxlength: 4096,
        autocomplete: 'new-password',
        'aria-label': `Rule ${rowNum} API key`,
      });
      const clearKey = row.api_key_configured
        ? el('input', {
            type: 'checkbox',
            checked: row.clear_api_key,
            'aria-label': `Clear saved API key for rule ${rowNum}`,
          })
        : null;
      const enabled = el('input', {
        type: 'checkbox',
        checked: row.enabled,
        'aria-label': `Enable rule ${rowNum}`,
      });
      const removeBtn = button({
        label: 'Remove',
        icon: 'trash',
        variant: 'text',
        ariaLabel: `Remove rule ${rowNum}`,
        onClick: () => removeRow(index),
      });

      const syncRow = () => {
        row.source_language = source.value;
        row.target_language = target.value;
        row.provider = provider.value;
        row.endpoint = endpoint.value;
        row.model = model.value;
        row.api_key = apiKey.value;
        row.clear_api_key = Boolean(clearKey && clearKey.checked);
        row.enabled = enabled.checked;
        notify();
      };
      for (const control of [source, target, provider, endpoint, model, apiKey, enabled]) {
        control.addEventListener('input', syncRow);
        control.addEventListener('change', syncRow);
      }
      if (clearKey) clearKey.addEventListener('change', syncRow);

      const keyCell = clearKey
        ? el(
            'div',
            { class: 'stack' },
            apiKey,
            el('label', { class: 'read-check-row' }, clearKey, el('span', {}, 'Clear')),
          )
        : apiKey;

      refs.push({ source, target, provider, endpoint, model, apiKey, clearKey, enabled });
      tbody.appendChild(
        el(
          'tr',
          { dataset: { routeIndex: String(index) } },
          el('td', {}, source),
          el('td', {}, target),
          el('td', {}, provider),
          el('td', {}, endpoint),
          el('td', {}, model),
          el('td', {}, keyCell),
          el('td', {}, enabled),
          el('td', {}, removeBtn),
        ),
      );
    });
  }

  function getRoutes() {
    return rows.map((row) => {
      const entry = {
        source_language: String(row.source_language ?? '').trim() || '*',
        target_language: String(row.target_language ?? '').trim(),
        provider: String(row.provider || defaultProvider),
        endpoint: String(row.endpoint ?? '').trim(),
        model: String(row.model ?? '').trim(),
        enabled: Boolean(row.enabled),
        api_key_configured: Boolean(row.api_key_configured),
      };
      const rawKey = String(row.api_key ?? '').trim();
      if (row.clear_api_key) {
        entry.clear_api_key = true;
      } else if (rawKey) {
        entry.api_key = rawKey;
      }
      return entry;
    });
  }

  function validate() {
    errorEl.hidden = true;
    errorEl.textContent = '';
    if (rows.length > MAX_ROUTES) {
      const message = `At most ${MAX_ROUTES} language routing rules are allowed.`;
      errorEl.textContent = message;
      errorEl.hidden = false;
      return { ok: false, error: message, focus: null };
    }
    const seen = new Set();
    const out = [];
    for (let i = 0; i < rows.length; i += 1) {
      const row = rows[i];
      const ref = refs[i] || {};
      const srcRaw = String(row.source_language ?? '').trim() || '*';
      const source = normalizeLanguageTag(srcRaw, true);
      if (!source) {
        const message = `Rule ${i + 1}: source language must be a valid BCP-47 tag or *.`;
        errorEl.textContent = message;
        errorEl.hidden = false;
        return { ok: false, error: message, focus: ref.source || null };
      }
      const target = normalizeLanguageTag(row.target_language, false);
      if (!target) {
        const message = `Rule ${i + 1}: target language must be a valid BCP-47 tag (not * or auto).`;
        errorEl.textContent = message;
        errorEl.hidden = false;
        return { ok: false, error: message, focus: ref.target || null };
      }
      const pairKey = `${source}->${target}`;
      if (seen.has(pairKey)) {
        const message = `Duplicate routing rule for ${source} → ${target}.`;
        errorEl.textContent = message;
        errorEl.hidden = false;
        return { ok: false, error: message, focus: ref.target || null };
      }
      seen.add(pairKey);
      const endpoint = String(row.endpoint ?? '').trim();
      if (endpoint && (!URL_RE.test(endpoint) || hasUrlUserinfo(endpoint))) {
        const message = `Rule ${i + 1}: endpoint must be a valid http(s) URL without userinfo.`;
        errorEl.textContent = message;
        errorEl.hidden = false;
        return { ok: false, error: message, focus: ref.endpoint || null };
      }
      const entry = {
        source_language: source,
        target_language: target,
        provider: String(row.provider || defaultProvider),
        endpoint,
        model: String(row.model ?? '').trim(),
        enabled: Boolean(row.enabled),
        api_key_configured: Boolean(row.api_key_configured),
      };
      const rawKey = String(row.api_key ?? '').trim();
      if (row.clear_api_key) {
        entry.clear_api_key = true;
      } else if (rawKey) {
        entry.api_key = rawKey;
      }
      out.push(entry);
    }
    return { ok: true, routes: out };
  }

  function setRoutes(next) {
    rows = Array.isArray(next) ? next.map((item) => createRowState(item, defaultProvider)) : [];
    errorEl.hidden = true;
    errorEl.textContent = '';
    render();
  }

  const addBtn = button({
    label: 'Add rule',
    icon: 'plus',
    variant: 'outlined',
    id: `${idPrefix}-add`,
    onClick: addRow,
  });

  const element = el(
    'div',
    { class: 'stack', id: `${idPrefix}-editor` },
    el(
      'div',
      { class: 'read-panel-head' },
      el(
        'div',
        {},
        el('h3', { class: 'read-panel-title' }, title),
        el('p', { class: 'read-panel-subtitle' }, description),
      ),
      addBtn,
    ),
    sourceList,
    targetList,
    emptyNote,
    tableWrap,
    errorEl,
  );

  render();
  return { element, setRoutes, getRoutes, validate };
}
