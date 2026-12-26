// Admin · Libraries & Scans — library CRUD (Watch/Read), read-only path
// validation, scan-one / scan-all / cancel, and live SSE scan progress.

import { el, icon, showSnackbar, confirmDialog, openDialog, emptyState, splitButton } from '../core/components.js';
import {
  listLibraries, listScans, createLibrary, updateLibrary, updateLibraryOptions,
  deleteLibrary, validateLibraryPath, startScan, startScanAll, cancelScans,
  startMetadataMatch, errorMessage, onAdminEvent,
} from './api_admin.js';
import {
  adminButton, adminField, badge, panel, progressBar, setBtnBusy,
  scanPhaseLabel, scanPhaseTone, spaceLabel, kindLabel, kindsForSpace,
  adminLoading, adminError, alertRegion, setAlert, captureFocus, restoreFocus,
} from './admin_shell.js';
import { createAutoScanCard, createAutoScanToggle } from './auto_scan.js';

const REFRESH_THROTTLE_MS = 500;

function scanPct(scan) {
  const total = Number(scan && scan.files_total) || 0;
  const done = Number(scan && scan.files_done) || 0;
  return total > 0 ? Math.max(0, Math.min(100, Math.round((done / total) * 100))) : null;
}

function scanCountsText(scan) {
  const parts = [`${Number(scan.files_done) || 0} / ${Number(scan.files_total) || 0} files`];
  if (Number(scan.items_created)) parts.push(`${scan.items_created} created`);
  if (Number(scan.items_updated)) parts.push(`${scan.items_updated} updated`);
  if (Number(scan.items_skipped)) parts.push(`${scan.items_skipped} skipped`);
  if (Number(scan.errors)) parts.push(`${scan.errors} error${Number(scan.errors) === 1 ? '' : 's'}`);
  return parts.join(' · ');
}

export async function mount(container, ctx = {}) {
  const state = {
    libraries: [], scans: new Map(), loading: true, refreshing: false, error: '', alert: '',
    updatedAt: null, rowBusy: new Set(), scanAllBusy: false, cancelBusy: false,
    pendingRefresh: false, disposed: false,
  };
  let refreshTimer = null;
  let scansTimer = null;
  let offScan = () => {};
  let offLibrary = () => {};

  const root = el('div', { class: 'admin-tab admin-tab--libraries', id: 'admin-libraries' });
  const summaryEl = el('span', { class: 'admin-toolbar-summary', id: 'admin-libraries-summary' }, 'Loading libraries…');
  const updatedEl = el('span', { class: 'admin-toolbar-meta muted', id: 'admin-libraries-updated' });
  const addBtn = adminButton({
    id: 'admin-add-library', label: 'Add library', iconName: 'plus', variant: 'filled',
    onClick: () => openLibraryDialog(null),
  });
  const scanAllBtn = adminButton({
    id: 'admin-scan-all', label: 'Scan all libraries', iconName: 'refresh', variant: 'tonal',
    disabled: true, onClick: () => scanAll(),
  });
  const cancelBtn = adminButton({
    id: 'admin-scan-cancel', label: 'Cancel scans', iconName: 'close', variant: 'outlined',
    disabled: true, onClick: () => cancelAll(),
  });
  const refreshBtn = adminButton({
    id: 'admin-libraries-refresh', label: 'Refresh', iconName: 'refresh', variant: 'text',
    onClick: () => load({ manual: true }),
  });
  const alertNode = alertRegion('admin-libraries-error');
  const autoScan = createAutoScanCard({ isDisposed: () => state.disposed });
  const body = el('div', { class: 'admin-libraries-body', id: 'admin-libraries-body' });
  const toolbar = el('div', { class: 'admin-toolbar' },
    el('div', { class: 'admin-toolbar-info' }, summaryEl, updatedEl),
    el('div', { class: 'admin-toolbar-actions' }, addBtn, scanAllBtn, cancelBtn, refreshBtn));
  root.append(toolbar, alertNode, body);
  container.replaceChildren(root);

  function updateToolbar() {
    const libs = state.libraries.length;
    const scanning = state.scans.size;
    const busy = state.loading || state.refreshing;
    summaryEl.textContent = (state.loading && !libs)
      ? 'Loading libraries…'
      : `${libs} librar${libs === 1 ? 'y' : 'ies'}${scanning ? ` · ${scanning} scanning` : ''}`;
    updatedEl.textContent = state.updatedAt && !state.loading ? `Updated ${new Date(state.updatedAt).toLocaleTimeString()}` : '';
    refreshBtn.disabled = busy;
    refreshBtn.setAttribute('aria-busy', busy ? 'true' : 'false');
    if (!busy) refreshBtn.removeAttribute('aria-busy');
    scanAllBtn.disabled = state.scanAllBusy || busy || libs === 0;
    scanAllBtn.setAttribute('aria-busy', state.scanAllBusy ? 'true' : 'false');
    if (!state.scanAllBusy) scanAllBtn.removeAttribute('aria-busy');
    scanAllBtn.title = libs === 0 ? 'Add a library before scanning.' : 'Start a scan for every library.';
    cancelBtn.disabled = state.cancelBusy || !scanning;
    cancelBtn.setAttribute('aria-busy', state.cancelBusy ? 'true' : 'false');
    if (!state.cancelBusy) cancelBtn.removeAttribute('aria-busy');
    cancelBtn.title = scanning ? 'Cancel all active scans.' : 'No scans are running.';
  }

  function syncRow(id) {
    const key = String(id);
    const row = body.querySelector(`tr[data-library-id="${key}"]`);
    const lib = state.libraries.find((item) => String(item.id) === key);
    if (!row || !lib) return;
    const declarative = Boolean(lib.declarative);
    const scanning = state.scans.has(key);
    const busy = state.rowBusy.has(key);
    row.classList.toggle('is-scanning', scanning);
    const badgeHost = row.querySelector(`[data-scan-badge="${key}"]`);
    if (badgeHost) badgeHost.replaceChildren(...(scanning ? [badge('Scanning', 'primary')] : []));
    const scanBtn = row.querySelector('[data-action="scan"]');
    if (scanBtn) {
      scanBtn.disabled = scanning || busy;
      scanBtn.title = scanning ? 'A scan is already running for this library.'
        : busy ? 'Starting scan…' : `Scan ${lib.name} now`;
    }
    const editBtn = row.querySelector('[data-action="edit"]');
    if (editBtn) editBtn.disabled = declarative || busy;
    const delBtn = row.querySelector('[data-action="delete"]');
    if (delBtn) delBtn.disabled = declarative || busy;
  }

  function syncAllRows() {
    state.libraries.forEach((lib) => syncRow(lib.id));
  }

  function scanCard(scan) {
    const pct = scanPct(scan);
    const phase = scan.phase || 'queued';
    return el('div', { class: 'admin-scan-card', dataset: { libraryId: String(scan.library_id) } },
      el('div', { class: 'admin-scan-head' },
        el('div', { class: 'admin-scan-title' },
          el('strong', { class: 'admin-scan-name' }, scan.library_name || `Library ${scan.library_id}`),
          badge(spaceLabel(scan.space), scan.space === 'read' ? 'read' : 'watch'),
          badge(scanPhaseLabel(phase), scanPhaseTone(phase))),
        el('span', { class: 'admin-scan-percent admin-tabular' }, pct === null ? '…' : `${pct}%`)),
      progressBar({
        pct: pct === null ? 0 : pct,
        label: `Scan progress for ${scan.library_name || `library ${scan.library_id}`}`,
        indeterminate: pct === null,
      }),
      el('p', { class: 'admin-scan-meta muted' }, scanCountsText(scan)));
  }

  function buildScanCards() {
    return [...state.scans.values()].filter((scan) => scan && !scan.done)
      .sort((a, b) => String(a.library_name || '').localeCompare(String(b.library_name || '')))
      .map((scan) => scanCard(scan));
  }

  function updateScanProgress() {
    const host = body.querySelector('#admin-scan-progress');
    if (host) host.replaceChildren(...buildScanCards());
  }

  function applyScans(list) {
    const scans = Array.isArray(list) ? list : [];
    state.scans = new Map(scans.filter((s) => s && !s.done).map((s) => [String(s.library_id), s]));
  }

  async function load({ initial = false, silent = false, manual = false } = {}) {
    if (state.disposed) return;
    if (state.refreshing) {
      if (silent || manual) state.pendingRefresh = true;
      return;
    }
    if (initial || !state.libraries.length) {
      state.loading = true;
      if (initial) {
        state.error = '';
        state.alert = '';
        setAlert(alertNode, '');
      }
    }
    state.refreshing = true;
    updateToolbar();
    try {
      const [libsRes, scansRes] = await Promise.allSettled([listLibraries(), listScans()]);
      if (state.disposed) return;
      if (libsRes.status === 'rejected') throw libsRes.reason;
      state.libraries = Array.isArray(libsRes.value) ? libsRes.value : [];
      if (scansRes.status === 'fulfilled') applyScans(scansRes.value);
      state.error = '';
      state.alert = '';
      setAlert(alertNode, '');
      state.updatedAt = Date.now();
      state.loading = false;
      render();
      if (manual) showSnackbar('Libraries refreshed.', { variant: 'info', timeout: 2000 });
    } catch (err) {
      if (state.disposed) return;
      state.loading = false;
      const message = errorMessage(err, 'Could not load libraries.');
      if (!state.libraries.length) {
        state.error = message;
        render();
      } else {
        state.alert = message;
        setAlert(alertNode, message);
        if (manual) showSnackbar(message, { variant: 'error' });
        updateToolbar();
      }
    } finally {
      state.refreshing = false;
      if (!state.disposed) {
        updateToolbar();
        if (state.pendingRefresh) {
          state.pendingRefresh = false;
          scheduleRefresh(120);
        }
      }
    }
  }

  function scheduleRefresh(delay = REFRESH_THROTTLE_MS) {
    if (state.disposed || state.loading || refreshTimer !== null) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      load({ silent: true });
    }, delay);
  }

  async function syncScans() {
    if (state.disposed) return;
    try {
      const scans = await listScans();
      if (state.disposed) return;
      applyScans(scans);
      updateToolbar();
      updateScanProgress();
      syncAllRows();
    } catch {
      // Non-fatal: SSE + the next full load keep scan state fresh.
    }
  }

  function scheduleScansSync(delay = 200) {
    if (state.disposed || scansTimer !== null) return;
    scansTimer = setTimeout(() => {
      scansTimer = null;
      syncScans();
    }, delay);
  }

  function buildEmpty() {
    return el('div', { class: 'admin-empty-wrap' },
      emptyState({
        icon: 'library',
        title: 'No libraries yet',
        message: 'Add your first library to start scanning your Watch or Read media.',
        actionLabel: 'Add library',
        onAction: () => openLibraryDialog(null),
      }));
  }

  function libraryRow(lib) {
    const key = String(lib.id);
    const declarative = Boolean(lib.declarative);
    const opts = lib.options && typeof lib.options === 'object' ? lib.options : {};
    const name = lib.name || `Library ${key}`;
    const autoMatchInput = el('input', {
      type: 'checkbox',
      id: `library-automatch-${key}`,
      class: 'admin-check--bare',
      'aria-label': `Auto-match metadata for ${name}`,
    });
    autoMatchInput.checked = Boolean(opts.auto_match_metadata);
    autoMatchInput.addEventListener('change', () => { void toggleAutoMatch(lib, autoMatchInput); });
    const autoMatchToggle = el('label', { class: 'admin-inline-check', htmlFor: `library-automatch-${key}` },
      autoMatchInput,
      el('span', {}, 'Auto-match metadata'));
    return el('tr', {
      dataset: { libraryId: key, declarative: declarative ? 'true' : 'false', space: lib.space || '', kind: lib.kind || '' },
    },
    el('td', { class: 'admin-cell-name' },
      el('div', { class: 'admin-name-wrap' },
        el('strong', { class: 'admin-strong' }, name),
        el('span', { class: 'admin-row-scan-badge', dataset: { scanBadge: key } })),
      opts.trickplay_enabled ? el('span', { class: 'admin-sub muted' }, 'Trickplay previews on') : null,
      el('div', { class: 'admin-inline-checks' },
        createAutoScanToggle(lib, { isDisposed: () => state.disposed }),
        autoMatchToggle)),
    el('td', { class: 'admin-cell-space' }, badge(spaceLabel(lib.space), lib.space === 'read' ? 'read' : 'watch')),
    el('td', { class: 'admin-cell-kind' }, kindLabel(lib.kind)),
    el('td', { class: 'admin-cell-path' }, el('code', { class: 'admin-path', title: lib.root_path || '' }, lib.root_path || '—')),
    el('td', { class: 'admin-cell-num admin-tabular' }, lib.entry_count === null || lib.entry_count === undefined ? '—' : String(lib.entry_count)),
    el('td', { class: 'admin-cell-source' },
      declarative
        ? badge('Read-only config', 'neutral', 'Defined in server configuration; edit the server config to change it.')
        : el('span', { class: 'muted' }, 'Admin managed')),
    el('td', { class: 'admin-cell-actions' }, el('div', { class: 'admin-row-actions' },
      splitButton({
        label: '', icon: 'search', variant: 'tonal',
        ariaLabel: `Match unmatched metadata for ${name}`,
        title: `Match unmatched metadata for ${name}`,
        onClick: (ev) => { void matchUnmatched(lib, ev.currentTarget, false); },
        menuLabel: `More metadata match actions for ${name}`,
        menuItems: [
          {
            label: 'Rematch',
            icon: 'refresh',
            onSelect: () => { void matchUnmatched(lib, null, true); },
          },
        ],
      }),
      adminButton({
        action: 'scan', label: '', iconName: 'refresh', variant: 'tonal',
        dataset: { libraryId: key }, ariaLabel: `Scan ${name}`, title: `Scan ${name}`,
        onClick: () => scanOne(lib),
      }),
      adminButton({
        action: 'edit', label: '', iconName: 'edit', variant: 'outlined',
        disabled: declarative, dataset: { libraryId: key }, ariaLabel: `Edit ${name}`,
        title: declarative ? 'Declarative libraries are read-only in Admin; edit the server configuration instead.' : `Edit ${name}`,
        onClick: () => openLibraryDialog(lib),
      }),
      adminButton({
        action: 'delete', label: '', iconName: 'trash', variant: 'outlined',
        className: 'admin-btn-danger', disabled: declarative, dataset: { libraryId: key },
        ariaLabel: `Delete ${name}`,
        title: declarative ? 'Declarative libraries cannot be deleted from Admin.' : `Delete ${name}`,
        onClick: () => deleteLibraryRow(lib),
      }))));
  }

  function buildTable() {
    return el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-libraries-table', id: 'admin-libraries-table' },
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'Name'), el('th', { scope: 'col' }, 'Space'),
          el('th', { scope: 'col' }, 'Kind'), el('th', { scope: 'col' }, 'Root path'),
          el('th', { scope: 'col' }, 'Entries'), el('th', { scope: 'col' }, 'Source'),
          el('th', { scope: 'col' }, 'Actions'))),
        el('tbody', {}, ...state.libraries.map((lib) => libraryRow(lib)))));
  }

  function buildMain() {
    const description = 'Configured Watch and Read libraries. Declarative libraries come from server configuration and are read-only here.';
    return panel({
      title: 'Libraries',
      description,
      body: state.libraries.length ? buildTable() : buildEmpty(),
      className: 'admin-panel--libraries',
    });
  }

  function render() {
    const focusId = captureFocus(body);
    updateToolbar();
    if (state.loading && !state.libraries.length) {
      body.replaceChildren(adminLoading('Loading libraries…', 'table', 4));
      return;
    }
    if (state.error && !state.libraries.length) {
      body.replaceChildren(adminError({
        title: 'Could not load libraries',
        message: state.error,
        retry: () => load({ initial: true }),
      }));
      return;
    }
    body.replaceChildren(
      el('div', { class: 'admin-scan-progress', id: 'admin-scan-progress', role: 'region', 'aria-label': 'Active scan progress' }, ...buildScanCards()),
      autoScan.node,
      buildMain());
    syncAllRows();
    restoreFocus(body, focusId);
  }

  // --- actions ----------------------------------------------------------------

  async function toggleAutoMatch(lib, input) {
    const next = Boolean(input.checked);
    input.disabled = true;
    try {
      const updated = await updateLibraryOptions(lib.id, { auto_match_metadata: next });
      if (state.disposed) return;
      lib.options = (updated && updated.options) || { ...(lib.options || {}), auto_match_metadata: next };
      showSnackbar(`Auto-match metadata ${next ? 'enabled' : 'disabled'} for ${lib.name}.`, { variant: 'success' });
    } catch (err) {
      if (state.disposed) return;
      input.checked = !next;
      showSnackbar(errorMessage(err, `Could not update auto-match for ${lib.name}.`), { variant: 'error' });
    } finally {
      if (!state.disposed) input.disabled = false;
    }
  }

  async function matchUnmatched(lib, btn, rematch = false) {
    if (btn) setBtnBusy(btn, true, rematch ? 'Rematching…' : 'Matching…');
    try {
      const res = await startMetadataMatch(lib.id, { rematch });
      if (state.disposed) return;
      const count = Number(res && res.works) || 0;
      const verb = rematch ? 'rematch' : 'auto-match';
      showSnackbar(
        count ? `Metadata ${verb} started for ${count} item${count === 1 ? '' : 's'} in ${lib.name}.`
          : `Metadata ${verb} started for ${lib.name}.`,
        { variant: 'success' },
      );
    } catch (err) {
      if (state.disposed) return;
      showSnackbar(errorMessage(err, `Could not start metadata ${rematch ? 'rematch' : 'match'} for ${lib.name}.`), { variant: 'error' });
    } finally {
      if (btn && !state.disposed) setBtnBusy(btn, false);
    }
  }

  async function scanOne(lib) {
    const key = String(lib.id);
    if (state.rowBusy.has(key) || state.scans.has(key)) return;
    state.rowBusy.add(key);
    state.alert = '';
    setAlert(alertNode, '');
    syncRow(key);
    try {
      await startScan(lib.id);
      if (state.disposed) return;
      showSnackbar(`Scan started for ${lib.name}.`, { variant: 'info' });
      if (!state.scans.has(key)) {
        state.scans.set(key, {
          library_id: lib.id, library_name: lib.name, space: lib.space,
          phase: 'queued', files_total: 0, files_done: 0, done: false,
        });
      }
      state.rowBusy.delete(key);
      updateScanProgress();
      updateToolbar();
      syncRow(key);
      scheduleScansSync(250);
    } catch (err) {
      if (state.disposed) return;
      state.rowBusy.delete(key);
      const message = errorMessage(err, `Could not start a scan for ${lib.name}.`);
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      syncRow(key);
    }
  }

  async function scanAll() {
    if (state.scanAllBusy || state.disposed) return;
    if (!state.libraries.length) {
      setAlert(alertNode, 'Add a library before scanning.');
      return;
    }
    state.scanAllBusy = true;
    state.alert = '';
    setAlert(alertNode, '');
    updateToolbar();
    try {
      await startScanAll();
      if (state.disposed) return;
      state.scanAllBusy = false;
      showSnackbar('Scan started for all libraries.', { variant: 'info' });
      updateToolbar();
      await syncScans();
      scheduleRefresh(400);
    } catch (err) {
      if (state.disposed) return;
      state.scanAllBusy = false;
      const message = errorMessage(err, 'Could not start the scan.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      updateToolbar();
    }
  }

  async function cancelAll() {
    if (state.cancelBusy || state.disposed || state.scans.size === 0) return;
    state.cancelBusy = true;
    state.alert = '';
    setAlert(alertNode, '');
    updateToolbar();
    try {
      await cancelScans();
      if (state.disposed) return;
      state.cancelBusy = false;
      showSnackbar('Scan cancellation requested.', { variant: 'info' });
      updateToolbar();
      await syncScans();
    } catch (err) {
      if (state.disposed) return;
      state.cancelBusy = false;
      const message = errorMessage(err, 'Could not cancel the running scans.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      updateToolbar();
    }
  }

  async function deleteLibraryRow(lib) {
    const key = String(lib.id);
    if (lib.declarative || state.rowBusy.has(key)) return;
    const ok = await confirmDialog({
      title: 'Delete library?',
      message: `Delete “${lib.name}”? The library is removed from Vundabar and its catalog entries are cleaned up. Files on disk are never touched.`,
      confirmLabel: 'Delete library',
      cancelLabel: 'Cancel',
      danger: true,
    });
    if (!ok || state.disposed) return;
    state.rowBusy.add(key);
    state.alert = '';
    setAlert(alertNode, '');
    syncRow(key);
    try {
      await deleteLibrary(lib.id);
      if (state.disposed) return;
      state.libraries = state.libraries.filter((item) => String(item.id) !== key);
      state.scans.delete(key);
      state.rowBusy.delete(key);
      showSnackbar(`Library “${lib.name}” deleted.`, { variant: 'success' });
      render();
      await load({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      state.rowBusy.delete(key);
      const message = errorMessage(err, 'Could not delete the library.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      syncRow(key);
    }
  }

  // --- add / edit dialog --------------------------------------------------------

  function openLibraryDialog(library) {
    if (library && library.declarative) return;
    const editing = Boolean(library);
    const existingOptions = library && library.options && typeof library.options === 'object' && !Array.isArray(library.options)
      ? { ...library.options } : {};
    let dlg = null;
    let saving = false;
    let validating = false;

    const nameInput = el('input', {
      class: 'admin-input', type: 'text', id: 'library-name', name: 'name', required: true,
      maxlength: 64, autocomplete: 'off', placeholder: 'e.g. Films', autofocus: true,
      value: library ? library.name || '' : '',
    });
    const spaceSelect = el('select', { class: 'admin-input admin-select', id: 'library-space', name: 'space', required: true },
      el('option', { value: 'watch' }, 'Watch'), el('option', { value: 'read' }, 'Read'));
    spaceSelect.value = library && library.space === 'read' ? 'read' : 'watch';
    const kindSelect = el('select', { class: 'admin-input admin-select', id: 'library-kind', name: 'kind', required: true });
    const rootInput = el('input', {
      class: 'admin-input admin-input--mono', type: 'text', id: 'library-root-path', name: 'root_path',
      required: true, autocomplete: 'off', spellcheck: 'false', placeholder: '/media/movies',
      value: library ? library.root_path || '' : '',
    });
    const validateBtn = adminButton({
      id: 'library-validate', label: 'Validate path', iconName: 'check', variant: 'outlined',
      onClick: () => runValidation(),
    });
    const autoMatchDialogInput = el('input', { type: 'checkbox', id: 'library-auto-match', name: 'auto_match_metadata' });
    autoMatchDialogInput.checked = Boolean(existingOptions.auto_match_metadata);
    const trickplayInput = el('input', { type: 'checkbox', id: 'library-trickplay', name: 'trickplay_enabled' });
    trickplayInput.checked = Boolean(existingOptions.trickplay_enabled);
    const trickplayRow = el('div', { class: 'admin-form-options', id: 'library-trickplay-row' },
      el('label', { class: 'admin-check-row', htmlFor: 'library-trickplay' },
        trickplayInput,
        el('span', { class: 'admin-check-text' },
          el('span', { class: 'admin-check-title' }, 'Generate trickplay previews'),
          el('span', { class: 'admin-check-hint muted' }, 'Builds thumbnail sprite sheets for the video player timeline when watch items are scanned. Uses extra CPU and cache space.'))));
    const autoMatchRow = el('div', { class: 'admin-form-options', id: 'library-automatch-row' },
      el('label', { class: 'admin-check-row', htmlFor: 'library-auto-match' },
        autoMatchDialogInput,
        el('span', { class: 'admin-check-text' },
          el('span', { class: 'admin-check-title' }, 'Auto-match metadata'),
          el('span', { class: 'admin-check-hint muted' }, 'Automatically match unmatched items against enabled metadata providers.'))));
    const validationHost = el('div', { class: 'admin-validation', id: 'library-validation-result', role: 'status', 'aria-live': 'polite' });
    const formError = alertRegion('library-form-error');
    const cancelBtn = adminButton({ id: 'library-cancel', label: 'Cancel', variant: 'text', onClick: () => { if (dlg) dlg.close(); } });
    const saveBtn = adminButton({
      id: 'library-save', label: editing ? 'Save changes' : 'Add library', iconName: 'check', variant: 'filled', type: 'submit',
    });

    function fillKinds(space, preferred) {
      const kinds = kindsForSpace(space);
      const current = preferred || kindSelect.value;
      kindSelect.replaceChildren(...kinds.map((kind) => el('option', { value: kind }, kindLabel(kind))));
      kindSelect.value = kinds.includes(current) ? current : kinds[0];
    }

    function syncSpaceUi() {
      const isWatch = spaceSelect.value !== 'read';
      trickplayRow.hidden = !isWatch;
      trickplayInput.disabled = !isWatch;
    }

    function clearValidation() {
      validationHost.setAttribute('role', 'status');
      validationHost.replaceChildren();
    }

    function renderValidation(result) {
      if (!result || typeof result !== 'object') {
        clearValidation();
        return;
      }
      const valid = Boolean(result.valid);
      validationHost.setAttribute('role', valid ? 'status' : 'alert');
      const facts = [];
      if (result.readable !== undefined && result.readable !== null) facts.push(`Readable: ${result.readable ? 'yes' : 'no'}`);
      if (result.writable !== undefined && result.writable !== null) facts.push(`Writable: ${result.writable ? 'yes' : 'no'}`);
      if (result.detected_files !== null && result.detected_files !== undefined) facts.push(`Media files detected: ${result.detected_files}`);
      if (result.code) facts.push(`Code: ${result.code}`);
      const warnings = Array.isArray(result.warnings) ? result.warnings.filter(Boolean) : [];
      validationHost.replaceChildren(el('div', {
        class: `admin-validation-box ${valid ? 'admin-validation-box--valid' : 'admin-validation-box--invalid'}`,
      },
      el('div', { class: 'admin-validation-head' },
        badge(valid ? 'Valid path' : 'Invalid path', valid ? 'success' : 'error'),
        el('span', { class: 'admin-validation-msg' }, result.message || (valid ? 'The path can be used for this library.' : 'The path cannot be used.'))),
      facts.length ? el('ul', { class: 'admin-validation-facts' }, ...facts.map((fact) => el('li', {}, fact))) : null,
      warnings.length
        ? el('div', { class: 'admin-validation-warnings' },
          el('p', { class: 'admin-validation-warn-title' }, icon('warning', { size: 16 }), el('span', {}, 'Warnings')),
          el('ul', { class: 'admin-warn-list' }, ...warnings.map((warning) => el('li', {}, warning))))
        : null));
    }

    async function runValidation() {
      if (validating || saving) return;
      const rootPath = rootInput.value.trim();
      const space = spaceSelect.value;
      if (!rootPath) {
        renderValidation({ valid: false, code: 'empty_path', message: 'Enter a root path to validate.', readable: false, warnings: [] });
        rootInput.focus();
        return;
      }
      validating = true;
      validateBtn.disabled = true;
      validateBtn.setAttribute('aria-busy', 'true');
      validationHost.setAttribute('role', 'status');
      validationHost.replaceChildren(el('p', { class: 'admin-validation-pending muted' }, 'Validating path…'));
      try {
        const body = { root_path: rootPath, space };
        if (editing && library && library.id !== undefined) body.exclude_library_id = library.id;
        renderValidation(await validateLibraryPath(body));
      } catch (err) {
        renderValidation({
          valid: false,
          code: err && err.code ? err.code : 'validation_failed',
          message: errorMessage(err, 'Could not validate the path.'),
          readable: false,
          warnings: [],
        });
      } finally {
        validating = false;
        validateBtn.disabled = false;
        validateBtn.removeAttribute('aria-busy');
      }
    }

    function buildOptionsPayload() {
      const options = { ...existingOptions, auto_match_metadata: Boolean(autoMatchDialogInput.checked) };
      if (spaceSelect.value === 'watch') options.trickplay_enabled = Boolean(trickplayInput.checked);
      else delete options.trickplay_enabled;
      return options;
    }

    async function submit() {
      if (saving) return;
      const name = nameInput.value.trim();
      const rootPath = rootInput.value.trim();
      const space = spaceSelect.value;
      const kind = kindSelect.value;
      nameInput.removeAttribute('aria-invalid');
      rootInput.removeAttribute('aria-invalid');
      const fail = (message, node) => {
        setAlert(formError, message);
        if (node) {
          if (node.setAttribute) node.setAttribute('aria-invalid', 'true');
          node.focus();
        }
      };
      if (!name) return fail('Library name is required.', nameInput);
      if (name.length > 64) return fail('Library name must be at most 64 characters.', nameInput);
      if (!rootPath) return fail('Root path is required.', rootInput);
      if (space !== 'watch' && space !== 'read') return fail('Choose a valid space (Watch or Read).', spaceSelect);
      if (!kindsForSpace(space).includes(kind)) return fail('Choose a kind that matches the selected space.', kindSelect);
      saving = true;
      setAlert(formError, '');
      setBtnBusy(saveBtn, true, editing ? 'Saving…' : 'Adding…');
      try {
        const payload = { name, space, kind, root_path: rootPath, options: buildOptionsPayload() };
        if (editing) await updateLibrary(library.id, payload);
        else await createLibrary(payload);
        saving = false;
        if (dlg) dlg.close();
        if (state.disposed) return;
        showSnackbar(editing ? 'Library updated.' : 'Library added.', { variant: 'success' });
        await load({ silent: true });
      } catch (err) {
        saving = false;
        if (state.disposed) return;
        setAlert(formError, errorMessage(err, editing ? 'Could not update the library.' : 'Could not add the library.'));
        setBtnBusy(saveBtn, false);
      }
    }

    fillKinds(spaceSelect.value, library ? library.kind : undefined);
    syncSpaceUi();
    nameInput.addEventListener('input', () => setAlert(formError, ''));
    rootInput.addEventListener('input', () => {
      setAlert(formError, '');
      clearValidation();
    });
    spaceSelect.addEventListener('change', () => {
      fillKinds(spaceSelect.value);
      syncSpaceUi();
      clearValidation();
      setAlert(formError, '');
    });
    kindSelect.addEventListener('change', () => setAlert(formError, ''));

    const form = el('form', {
      id: 'library-form', class: 'admin-form admin-form--dialog', novalidate: true,
      onSubmit: (event) => {
        event.preventDefault();
        submit();
      },
    },
    el('div', { class: 'admin-form-grid' },
      adminField({ id: 'library-name', label: 'Name', control: nameInput, required: true, hint: 'Shown in Watch/Read and the admin table (1–64 characters).' }),
      adminField({ id: 'library-space', label: 'Space', control: spaceSelect, required: true, hint: 'Watch and Read libraries stay isolated.' }),
      adminField({ id: 'library-kind', label: 'Kind', control: kindSelect, required: true, hint: 'Media type handled by this library.' }),
      adminField({
        id: 'library-root-path', label: 'Root path', required: true, className: 'admin-field--full',
        control: el('div', { class: 'admin-input-row' }, rootInput, validateBtn),
        hint: 'Absolute path on the server. Read-only: Vundabar never writes inside library roots.',
      })),
    trickplayRow,
    autoMatchRow,
    validationHost,
    formError,
    el('div', { class: 'admin-dialog-actions' }, cancelBtn, saveBtn));

    dlg = openDialog({
      title: editing ? `Edit library${library && library.name ? ` · ${library.name}` : ''}` : 'Add library',
      body: form,
      size: 'medium',
      id: 'library-dialog',
    });
    nameInput.focus();
  }

  // --- live SSE ------------------------------------------------------------------

  offScan = onAdminEvent('scan:progress', (payload) => {
    if (!payload || state.disposed) return;
    const key = String(payload.library_id ?? payload.libraryId ?? '');
    if (!key) return;
    if (payload.done) {
      state.scans.delete(key);
      updateScanProgress();
      updateToolbar();
      syncRow(key);
      scheduleRefresh(450);
    } else {
      state.scans.set(key, { ...payload, done: false });
      updateScanProgress();
      updateToolbar();
      syncRow(key);
    }
  });
  offLibrary = onAdminEvent('library:updated', () => {
    if (!state.disposed) scheduleRefresh(500);
  });

  function dispose() {
    if (state.disposed) return;
    state.disposed = true;
    if (refreshTimer !== null) {
      clearTimeout(refreshTimer);
      refreshTimer = null;
    }
    if (scansTimer !== null) {
      clearTimeout(scansTimer);
      scansTimer = null;
    }
    offScan();
    offLibrary();
    autoScan.dispose();
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  await load({ initial: true });
  return dispose;
}
