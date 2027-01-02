// Admin · Metadata Providers editor — responsive M3 tonal list with space
// filter chips (All / Watch / Read / Listen), API key configuration & clear
// toggle, and zero horizontal overflow down to 320px.

import { el, icon } from '../core/components.js';
import { badge } from './admin_shell.js';

const URL_RE = /^https?:\/\//i;
const OPTIONAL_API_KEY_PROVIDERS = new Set(['theaudiodb']);
const WATCH_KINDS = new Set(['films', 'series', 'anime']);
const READ_KINDS = new Set(['manga', 'comic', 'novel', 'book']);
const LISTEN_KINDS = new Set(['music']);

const SPACE_FILTERS = [
  { id: 'all', label: 'All' },
  { id: 'watch', label: 'Watch' },
  { id: 'read', label: 'Read' },
  { id: 'listen', label: 'Listen' },
];

function providerMatchesSpace(provider, space) {
  if (space === 'all') return true;
  const kinds = Array.isArray(provider.supported_kinds) ? provider.supported_kinds : [];
  if (space === 'watch') return kinds.some((k) => WATCH_KINDS.has(k));
  if (space === 'read') return kinds.some((k) => READ_KINDS.has(k));
  if (space === 'listen') return kinds.some((k) => LISTEN_KINDS.has(k));
  return true;
}

function keyBadgeFor(provider, hasKeyInput) {
  if (!hasKeyInput) return null;
  if (provider.api_key_configured) return badge('Key configured', 'success');
  if (provider.requires_api_key) return badge('Key required', 'warning');
  return badge('Optional key', 'neutral');
}

function providerRow(provider, refsMap) {
  const id = String(provider.id);
  const name = provider.name || id;
  const optionalKey = OPTIONAL_API_KEY_PROVIDERS.has(id);
  const hasKeyInput = Boolean(provider.requires_api_key || optionalKey);

  const enabled = el('input', {
    type: 'checkbox',
    id: `settings-provider-${id}`,
    class: 'admin-provider-switch',
    dataset: { providerId: id },
    'aria-label': `Enable ${name}`,
  });
  enabled.checked = Boolean(provider.enabled);

  const url = el('input', {
    class: 'admin-input admin-input--mono',
    type: 'text',
    id: `settings-provider-${id}-url`,
    dataset: { providerUrl: id },
    autocomplete: 'off',
    spellcheck: 'false',
    placeholder: 'https://…',
    value: provider.base_url || '',
  });

  let apiKey = null;
  let clearKey = null;
  if (hasKeyInput) {
    apiKey = el('input', {
      class: 'admin-input admin-input--mono',
      type: 'password',
      id: `settings-provider-${id}-key`,
      dataset: { providerKey: id },
      autocomplete: 'new-password',
      placeholder: provider.api_key_configured
        ? 'Configured (leave blank to keep)'
        : optionalKey
          ? 'Optional (defaults to public key)'
          : 'Enter API key',
    });
    if (provider.api_key_configured) {
      clearKey = el('input', {
        type: 'checkbox',
        id: `settings-provider-${id}-clear-key`,
        dataset: { providerClearKey: id },
      });
    }
  }

  const keyBadgeHost = el('span', { class: 'admin-provider-key-badge' }, keyBadgeFor(provider, hasKeyInput));
  const kinds = Array.isArray(provider.supported_kinds) ? provider.supported_kinds : [];

  const clearRow = clearKey
    ? el('label', { class: 'admin-provider-clear-key', htmlFor: `settings-provider-${id}-clear-key` },
      clearKey,
      el('span', {}, 'Remove saved key'))
    : null;

  const item = el('li', {
    class: `admin-provider-item${provider.enabled ? ' is-enabled' : ''}`,
    dataset: {
      providerRow: id,
      spaces: SPACE_FILTERS
        .filter((f) => f.id !== 'all' && providerMatchesSpace(provider, f.id))
        .map((f) => f.id)
        .join(' '),
    },
  },
  el('div', { class: 'admin-provider-head' },
    el('div', { class: 'admin-provider-identity' },
      el('div', { class: 'admin-provider-title-row' },
        el('strong', { class: 'admin-strong' }, name),
        el('code', { class: 'admin-code muted' }, id),
        keyBadgeHost),
      kinds.length
        ? el('div', { class: 'admin-scope-chips', 'aria-label': `Supported media kinds for ${name}` },
          ...kinds.map((kind) => el('span', { class: 'admin-scope-chip' }, kind)))
        : null),
    el('label', { class: 'admin-provider-toggle', htmlFor: `settings-provider-${id}` },
      enabled,
      el('span', { class: 'admin-provider-toggle-label' }, 'Enabled'))),
  el('div', { class: 'admin-provider-fields' },
    el('div', { class: 'field admin-field' },
      el('label', { class: 'field-label', htmlFor: `settings-provider-${id}-url` }, 'Base URL'),
      url),
    hasKeyInput
      ? el('div', { class: 'field admin-field' },
        el('label', { class: 'field-label', htmlFor: `settings-provider-${id}-key` },
          optionalKey ? 'API key (optional)' : 'API key'),
        apiKey,
        clearRow)
      : null));

  enabled.addEventListener('change', () => {
    item.classList.toggle('is-enabled', Boolean(enabled.checked));
  });
  if (apiKey && clearKey) {
    apiKey.addEventListener('input', () => {
      if (apiKey.value.trim()) clearKey.checked = false;
    });
    clearKey.addEventListener('change', () => {
      apiKey.disabled = Boolean(clearKey.checked);
    });
  }

  refsMap.set(id, { enabled, url, apiKey, clearKey, keyBadgeHost, item, provider, optionalKey, hasKeyInput });
  return item;
}

/**
 * Create the responsive M3 Metadata Providers editor for Admin Settings.
 * Returns `{ element, setProviders(list), validate() }`.
 */
export function createMetadataProvidersEditor(initialProviders = []) {
  let providers = Array.isArray(initialProviders) ? initialProviders : [];
  let activeFilter = 'all';
  const refsMap = new Map();

  const filterBar = el('div', {
    class: 'admin-cadence-group admin-providers-filter',
    role: 'radiogroup',
    'aria-label': 'Filter metadata providers by space',
  });
  const musicNote = el('p', { class: 'admin-provider-note muted', id: 'settings-providers-music-note' },
    icon('info', { size: 16 }),
    el('span', {},
      'Music providers: MusicBrainz is rate-limited to 1 req/s with a descriptive User-Agent. Cover Art Archive uses MusicBrainz release IDs for free cover art. LRCLIB provides synced & plain lyrics. All providers are strictly opt-in.'));
  const listEl = el('ul', { class: 'admin-providers-list', id: 'settings-providers-table', 'aria-label': 'Metadata providers' });
  const emptyEl = el('p', { class: 'admin-inline-empty muted' }, 'No metadata providers are available on this server.');
  const root = el('div', { class: 'admin-providers-editor' }, filterBar, musicNote, listEl, emptyEl);

  function applyFilter() {
    let visibleCount = 0;
    for (const entry of refsMap.values()) {
      const visible = providerMatchesSpace(entry.provider, activeFilter);
      entry.item.hidden = !visible;
      if (visible) visibleCount += 1;
    }
    musicNote.hidden = !(activeFilter === 'all' || activeFilter === 'listen') || !providers.some((p) => providerMatchesSpace(p, 'listen'));
    emptyEl.hidden = providers.length > 0 && visibleCount > 0;
    if (!providers.length) {
      emptyEl.textContent = 'No metadata providers are available on this server.';
    } else if (visibleCount === 0) {
      emptyEl.textContent = 'No metadata providers match this space filter.';
    }
  }

  function renderFilterChips() {
    filterBar.replaceChildren(...SPACE_FILTERS.map((filter) => {
      const count = providers.filter((p) => providerMatchesSpace(p, filter.id)).length;
      const selected = activeFilter === filter.id;
      return el('button', {
        type: 'button',
        role: 'radio',
        'aria-checked': selected ? 'true' : 'false',
        class: `admin-cadence-chip${selected ? ' is-selected' : ''}`,
        dataset: { providerFilter: filter.id },
        onClick: () => {
          activeFilter = filter.id;
          renderFilterChips();
          applyFilter();
        },
      }, `${filter.label} (${count})`);
    }));
    filterBar.hidden = providers.length === 0;
  }

  function setProviders(next) {
    const incoming = Array.isArray(next) ? next : [];
    const wantedIds = incoming.map((p) => String(p.id));
    const currentIds = [...refsMap.keys()];
    providers = incoming;
    const structureChanged = wantedIds.length !== currentIds.length
      || wantedIds.some((id) => !refsMap.has(id))
      || incoming.some((p) => {
        const entry = refsMap.get(String(p.id));
        return entry && Boolean(entry.provider.api_key_configured) !== Boolean(p.api_key_configured);
      });

    if (structureChanged) {
      refsMap.clear();
      listEl.replaceChildren(...providers.map((provider) => providerRow(provider, refsMap)));
    } else {
      for (const provider of providers) {
        const entry = refsMap.get(String(provider.id));
        if (!entry) continue;
        entry.provider = provider;
        entry.enabled.checked = Boolean(provider.enabled);
        entry.item.classList.toggle('is-enabled', Boolean(provider.enabled));
        entry.url.value = provider.base_url || '';
        if (entry.apiKey) {
          entry.apiKey.value = '';
          entry.apiKey.disabled = false;
        }
        if (entry.clearKey) entry.clearKey.checked = false;
        if (entry.keyBadgeHost) {
          const nextBadge = keyBadgeFor(provider, entry.hasKeyInput);
          entry.keyBadgeHost.replaceChildren(...(nextBadge ? [nextBadge] : []));
        }
      }
    }
    listEl.hidden = providers.length === 0;
    renderFilterChips();
    applyFilter();
  }

  function validate() {
    const result = [];
    for (const provider of providers) {
      const entry = refsMap.get(String(provider.id));
      const url = entry ? entry.url.value.trim() : (provider.base_url || '');
      if (!URL_RE.test(url)) {
        if (entry && entry.item.hidden) {
          activeFilter = 'all';
          renderFilterChips();
          applyFilter();
        }
        return {
          ok: false,
          error: `Provider ${provider.name || provider.id}: base URL must start with http:// or https://.`,
          focus: entry ? entry.url : null,
        };
      }
      const rawKey = entry && entry.apiKey && !entry.apiKey.disabled ? entry.apiKey.value.trim() : '';
      const shouldClear = Boolean(entry && entry.clearKey && entry.clearKey.checked);
      const dto = {
        id: provider.id,
        name: provider.name,
        enabled: entry ? Boolean(entry.enabled.checked) : Boolean(provider.enabled),
        base_url: url,
        supported_kinds: provider.supported_kinds || [],
      };
      if (shouldClear) dto.clear_api_key = true;
      else if (rawKey) dto.api_key = rawKey;
      result.push(dto);
    }
    return { ok: true, providers: result };
  }

  setProviders(providers);
  return { element: root, setProviders, validate };
}
