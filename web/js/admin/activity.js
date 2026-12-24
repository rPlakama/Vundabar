// Admin · Activity & Logs — filterable, keyset-paginated audit table with
// retention pruning.

import { el, showSnackbar, confirmDialog, emptyState } from '../core/components.js';
import { listActivity, listLibraries, pruneActivity, errorMessage } from './api_admin.js';
import {
  adminButton, badge, fmtDateTime, adminLoading, adminError, alertRegion, setAlert,
  captureFocus, restoreFocus,
} from './admin_shell.js';

const PAGE_SIZE = 50;
const PRUNE_DAYS = 90;

const KIND_OPTIONS = [
  { value: '', label: 'All kinds' },
  { value: 'scan', label: 'Scans' },
  { value: 'auth', label: 'Authentication' },
  { value: 'admin', label: 'Admin actions' },
  { value: 'library', label: 'Libraries' },
  { value: 'metadata', label: 'Metadata' },
  { value: 'translation', label: 'Translations' },
  { value: 'backup', label: 'Backups' },
  { value: 'task', label: 'Tasks' },
];

const LEVEL_OPTIONS = [
  { value: '', label: 'All levels' },
  { value: 'info', label: 'Info' },
  { value: 'warn', label: 'Warning' },
  { value: 'error', label: 'Error' },
];

function levelLabel(level) {
  switch (level) {
    case 'info':
      return 'Info';
    case 'warn':
      return 'Warning';
    case 'error':
      return 'Error';
    default:
      return level ? String(level) : '—';
  }
}

function levelTone(level) {
  switch (level) {
    case 'error':
      return 'error';
    case 'warn':
      return 'warning';
    case 'info':
      return 'info';
    default:
      return 'neutral';
  }
}

export async function mount(container, ctx = {}) {
  const state = {
    entries: [],
    libraries: [],
    nextCursor: null,
    total: null,
    kind: '',
    level: '',
    loading: false,
    refreshing: false,
    loadingMore: false,
    pruning: false,
    error: '',
    loadMoreError: '',
    alert: '',
    updatedAt: null,
    disposed: false,
  };

  const root = el('div', { class: 'admin-tab admin-tab--activity', id: 'admin-activity' });
  const kindSelect = el('select', { class: 'admin-input admin-select', id: 'activity-kind', name: 'kind' },
    ...KIND_OPTIONS.map((opt) => el('option', { value: opt.value }, opt.label)));
  const levelSelect = el('select', { class: 'admin-input admin-select', id: 'activity-level', name: 'level' },
    ...LEVEL_OPTIONS.map((opt) => el('option', { value: opt.value }, opt.label)));
  const applyBtn = adminButton({
    id: 'activity-apply', label: 'Apply filters', iconName: 'search', variant: 'tonal', type: 'submit',
  });
  const resetBtn = adminButton({
    id: 'activity-reset', label: 'Reset', iconName: 'close', variant: 'text',
    onClick: () => clearFilters(),
  });
  const refreshBtn = adminButton({
    id: 'admin-activity-refresh', label: 'Refresh', iconName: 'refresh', variant: 'tonal',
    onClick: () => load({ reset: true, keep: true, manual: true }),
  });
  const pruneBtn = adminButton({
    id: 'admin-activity-prune', label: `Prune older than ${PRUNE_DAYS} days`, iconName: 'trash',
    variant: 'outlined', className: 'admin-btn-danger', onClick: () => pruneOld(),
  });
  const alertNode = alertRegion('admin-activity-error');
  const content = el('div', { class: 'admin-activity-content', id: 'admin-activity-content' });

  const filters = el('form', {
    id: 'activity-filters', class: 'admin-filters', 'aria-label': 'Activity filters',
    onSubmit: (event) => {
      event.preventDefault();
      applyFilters();
    },
  },
  el('div', { class: 'admin-filter-field' },
    el('label', { class: 'admin-filter-label', htmlFor: 'activity-kind' }, 'Kind'),
    kindSelect),
  el('div', { class: 'admin-filter-field' },
    el('label', { class: 'admin-filter-label', htmlFor: 'activity-level' }, 'Level'),
    levelSelect),
  el('div', { class: 'admin-filter-actions' }, applyBtn, resetBtn));

  const toolbar = el('div', { class: 'admin-activity-toolbar' },
    filters,
    el('div', { class: 'admin-activity-actions' }, refreshBtn, pruneBtn));

  root.append(toolbar, alertNode, content);
  container.replaceChildren(root);

  function libName(libraryId) {
    if (libraryId === null || libraryId === undefined) return '—';
    const lib = state.libraries.find((item) => String(item.id) === String(libraryId));
    return lib ? lib.name || `Library ${lib.id}` : `Library #${libraryId}`;
  }

  function clearAlert() {
    state.alert = '';
    setAlert(alertNode, '');
  }

  function showActionError(message) {
    state.alert = message;
    setAlert(alertNode, message);
    showSnackbar(message, { variant: 'error' });
  }

  function updateToolbar() {
    const busy = state.loading || state.refreshing;
    applyBtn.disabled = busy;
    resetBtn.disabled = busy || (!state.kind && !state.level);
    refreshBtn.disabled = busy;
    refreshBtn.setAttribute('aria-busy', busy ? 'true' : 'false');
    if (!busy) refreshBtn.removeAttribute('aria-busy');
    pruneBtn.disabled = state.pruning || busy;
    pruneBtn.setAttribute('aria-busy', state.pruning ? 'true' : 'false');
    if (!state.pruning) pruneBtn.removeAttribute('aria-busy');
  }

  function syncSelects() {
    kindSelect.value = state.kind;
    levelSelect.value = state.level;
    if (kindSelect.value !== state.kind) kindSelect.value = '';
    if (levelSelect.value !== state.level) levelSelect.value = '';
  }

  async function load({ reset = true, keep = false, manual = false } = {}) {
    if (state.disposed || state.loading || state.refreshing || state.loadingMore) return;
    if (reset) {
      state.loadMoreError = '';
      clearAlert();
      if (!keep) {
        state.loading = true;
        state.error = '';
        state.entries = [];
        state.nextCursor = null;
        state.total = null;
        render();
      } else {
        state.refreshing = true;
        updateToolbar();
      }
    }
    if (reset && keep) state.refreshing = true;
    try {
      const res = await listActivity({
        kind: state.kind || undefined,
        level: state.level || undefined,
        limit: PAGE_SIZE,
      });
      if (state.disposed) return;
      state.entries = Array.isArray(res && res.entries) ? res.entries : [];
      state.nextCursor = (res && res.next_cursor) || (res && res.page && res.page.next_cursor) || null;
      state.total = res && res.page && Number.isFinite(Number(res.page.total)) ? Number(res.page.total) : null;
      state.error = '';
      state.loading = false;
      state.refreshing = false;
      state.updatedAt = Date.now();
      render();
      if (manual) showSnackbar('Activity refreshed.', { variant: 'info', timeout: 2000 });
    } catch (err) {
      if (state.disposed) return;
      state.loading = false;
      state.refreshing = false;
      const message = errorMessage(err, 'Could not load the activity log.');
      if (keep && state.entries.length) {
        showActionError(message);
        updateToolbar();
      } else {
        state.error = message;
        state.entries = [];
        state.nextCursor = null;
        render();
      }
    }
  }

  async function loadMore() {
    if (state.disposed || state.loading || state.loadingMore || !state.nextCursor) return;
    state.loadingMore = true;
    state.loadMoreError = '';
    render();
    try {
      const res = await listActivity({
        kind: state.kind || undefined,
        level: state.level || undefined,
        limit: PAGE_SIZE,
        cursor: state.nextCursor,
      });
      if (state.disposed) return;
      const fresh = Array.isArray(res && res.entries) ? res.entries : [];
      const seen = new Set(state.entries.map((entry) => String(entry.id)));
      state.entries = state.entries.concat(fresh.filter((entry) => !seen.has(String(entry.id))));
      state.nextCursor = (res && res.next_cursor) || (res && res.page && res.page.next_cursor) || null;
      if (res && res.page && Number.isFinite(Number(res.page.total))) state.total = Number(res.page.total);
      state.loadingMore = false;
      render();
    } catch (err) {
      if (state.disposed) return;
      state.loadingMore = false;
      state.loadMoreError = errorMessage(err, 'Could not load more activity entries.');
      render();
    }
  }

  function applyFilters() {
    state.kind = kindSelect.value || '';
    state.level = levelSelect.value || '';
    load({ reset: true, keep: false });
  }

  function clearFilters() {
    state.kind = '';
    state.level = '';
    syncSelects();
    load({ reset: true, keep: false });
  }

  async function pruneOld() {
    if (state.pruning) return;
    const ok = await confirmDialog({
      title: 'Prune activity log?',
      message: `Delete activity entries older than ${PRUNE_DAYS} days? This cannot be undone. Translation audit rows older than ${PRUNE_DAYS} days are pruned too.`,
      confirmLabel: 'Prune entries',
      cancelLabel: 'Cancel',
      danger: true,
    });
    if (!ok || state.disposed) return;
    state.pruning = true;
    clearAlert();
    updateToolbar();
    try {
      const res = await pruneActivity(PRUNE_DAYS);
      if (state.disposed) return;
      state.pruning = false;
      const pruned = res && Number.isFinite(Number(res.pruned)) ? Number(res.pruned) : null;
      const audit = res && Number.isFinite(Number(res.translation_audit_pruned)) ? Number(res.translation_audit_pruned) : 0;
      let message = `Pruned activity entries older than ${PRUNE_DAYS} days.`;
      if (pruned !== null) message = `Pruned ${pruned} activity entr${pruned === 1 ? 'y' : 'ies'}${audit ? ` and ${audit} translation audit row${audit === 1 ? '' : 's'}` : ''} older than ${PRUNE_DAYS} days.`;
      showSnackbar(message, { variant: 'success' });
      updateToolbar();
      await load({ reset: true, keep: false });
    } catch (err) {
      if (state.disposed) return;
      state.pruning = false;
      updateToolbar();
      showActionError(errorMessage(err, 'Could not prune the activity log.'));
    }
  }

  // --- rendering -------------------------------------------------------------

  function filterSummary() {
    const parts = [];
    if (state.kind) {
      const opt = KIND_OPTIONS.find((item) => item.value === state.kind);
      parts.push(opt ? opt.label : state.kind);
    }
    if (state.level) {
      const opt = LEVEL_OPTIONS.find((item) => item.value === state.level);
      parts.push(opt ? opt.label : state.level);
    }
    return parts.join(' · ');
  }

  function buildRow(entry) {
    return el('tr', { dataset: { activityId: String(entry.id), kind: entry.kind || '', level: entry.level || '' } },
      el('td', { class: 'admin-cell-when' }, fmtDateTime(entry.created_at)),
      el('td', { class: 'admin-cell-level' }, badge(levelLabel(entry.level), levelTone(entry.level))),
      el('td', { class: 'admin-cell-kind' }, el('code', { class: 'admin-code admin-kind-code' }, entry.kind || '—')),
      el('td', { class: 'admin-cell-message' }, el('span', { class: 'admin-msg', title: entry.message || '' }, entry.message || '—')),
      el('td', { class: 'admin-cell-user' }, entry.username
        ? el('span', { class: 'admin-strong' }, entry.username)
        : (entry.account_id !== null && entry.account_id !== undefined ? el('span', { class: 'muted' }, `#${entry.account_id}`) : el('span', { class: 'muted' }, '—'))),
      el('td', { class: 'admin-cell-library' }, libName(entry.library_id)));
  }

  function buildTable() {
    return el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-activity-table', id: 'admin-activity-table' },
        el('caption', { class: 'visually-hidden' }, 'Activity log'),
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'Time'),
          el('th', { scope: 'col' }, 'Level'),
          el('th', { scope: 'col' }, 'Kind'),
          el('th', { scope: 'col' }, 'Message'),
          el('th', { scope: 'col' }, 'User'),
          el('th', { scope: 'col' }, 'Library'))),
        el('tbody', {}, ...state.entries.map((entry) => buildRow(entry)))));
  }

  function buildEmpty() {
    const filtered = Boolean(state.kind || state.level);
    return el('div', { class: 'admin-empty-wrap' },
      emptyState({
        icon: 'activity',
        title: filtered ? 'No activity matches these filters' : 'No activity recorded yet',
        message: filtered
          ? `Nothing matches ${filterSummary()}. Try another kind or level, or clear the filters.`
          : 'Scans, sign-ins, admin changes and background jobs will appear here as they happen.',
        actionLabel: filtered ? 'Clear filters' : 'Refresh',
        onAction: () => {
          if (filtered) clearFilters();
          else load({ reset: true, keep: true, manual: true });
        },
      }));
  }

  function buildFooter() {
    const shown = state.entries.length;
    const totalText = state.total !== null && state.total !== undefined ? ` of ${state.total}` : '';
    const footer = el('div', { class: 'admin-activity-footer' },
      el('p', { class: 'admin-activity-count muted', id: 'admin-activity-count' },
        `Showing ${shown}${totalText} entr${shown === 1 && state.total === null ? 'y' : 'ies'}`,
        state.updatedAt ? ` · updated ${new Date(state.updatedAt).toLocaleTimeString()}` : ''));
    if (state.loadMoreError) {
      footer.append(el('div', { class: 'admin-inline-error admin-loadmore-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.loadMoreError),
        adminButton({
          label: 'Retry load more', iconName: 'refresh', variant: 'outlined',
          onClick: () => loadMore(),
        })));
      return footer;
    }
    if (state.nextCursor) {
      footer.append(el('div', { class: 'admin-load-more' },
        adminButton({
          id: 'activity-more',
          label: state.loadingMore ? 'Loading…' : 'Load more',
          iconName: 'chevron-down',
          variant: 'outlined',
          disabled: state.loadingMore,
          ariaLabel: 'Load more activity entries',
          onClick: () => loadMore(),
        })));
    } else {
      footer.append(el('p', { class: 'muted admin-activity-end' }, 'End of log.'));
    }
    return footer;
  }

  function render() {
    const focusId = captureFocus(content);
    updateToolbar();
    if (state.loading) {
      content.replaceChildren(adminLoading('Loading activity log…', 'table', 5));
      return;
    }
    if (state.error) {
      content.replaceChildren(adminError({
        title: 'Could not load the activity log',
        message: state.error,
        retry: () => load({ reset: true, keep: false }),
      }));
      return;
    }
    if (!state.entries.length) {
      content.replaceChildren(buildEmpty());
      return;
    }
    content.replaceChildren(buildTable(), buildFooter());
    restoreFocus(content, focusId);
  }

  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      state.disposed = true;
    });
  }

  syncSelects();
  const libsPromise = listLibraries().catch(() => []);
  await load({ reset: true, keep: false });
  const libs = await libsPromise;
  if (!state.disposed) {
    state.libraries = Array.isArray(libs) ? libs : [];
    if (state.entries.length) render();
  }
  return () => {
    state.disposed = true;
  };
}
