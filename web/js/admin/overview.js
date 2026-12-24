// Admin · Overview — server identity/health, counts, storage & database stats,
// live scans/jobs (overview snapshot + SSE), and active sessions/devices.

import {
  el,
  icon,
  showSnackbar,
  confirmDialog,
  formatBytes,
} from '../core/components.js';
import {
  getOverview,
  listSessions,
  revokeSession,
  cancelScans,
  errorMessage,
  onAdminEvent,
} from './api_admin.js';
import {
  adminButton,
  badge,
  panel,
  progressBar,
  fmtDateTime,
  fmtUptime,
  scanPhaseLabel,
  scanPhaseTone,
  jobStatusLabel,
  jobStatusTone,
  spaceLabel,
  deviceLabel,
  adminLoading,
  adminError,
  alertRegion,
  setAlert,
  shortRev,
} from './admin_shell.js';

const REFRESH_THROTTLE_MS = 550;

function scanPct(scan) {
  const total = Number(scan && scan.files_total) || 0;
  const done = Number(scan && scan.files_done) || 0;
  if (total <= 0) return null;
  return Math.max(0, Math.min(100, Math.round((done / total) * 100)));
}

function scanCountsText(scan) {
  const parts = [`${Number(scan.files_done) || 0} / ${Number(scan.files_total) || 0} files`];
  if (Number(scan.items_created)) parts.push(`${scan.items_created} created`);
  if (Number(scan.items_updated)) parts.push(`${scan.items_updated} updated`);
  if (Number(scan.items_skipped)) parts.push(`${scan.items_skipped} skipped`);
  if (Number(scan.errors)) parts.push(`${scan.errors} error${Number(scan.errors) === 1 ? '' : 's'}`);
  return parts.join(' · ');
}

function kvRow(label, valueNode) {
  return el('div', { class: 'admin-kv-row' },
    el('dt', { class: 'admin-kv-label' }, label),
    el('dd', { class: 'admin-kv-value' }, valueNode));
}

export async function mount(container, ctx = {}) {
  const state = {
    data: null,
    sessions: [],
    sessionsError: '',
    scans: new Map(),
    jobs: new Map(),
    updatedAt: null,
    loading: true,
    refreshing: false,
    error: '',
    alert: '',
    revoking: new Set(),
    cancelling: new Set(),
    pendingRefresh: false,
    disposed: false,
  };
  let refreshTimer = null;
  let offScan = () => {};
  let offJob = () => {};
  let offLibrary = () => {};

  const root = el('div', { class: 'admin-tab admin-overview', id: 'admin-overview' });
  const updatedEl = el('span', { class: 'admin-toolbar-meta muted', id: 'admin-overview-updated' }, 'Loading overview…');
  const statusEl = el('p', { class: 'visually-hidden', id: 'admin-overview-status', role: 'status', 'aria-live': 'polite' });
  const refreshBtn = adminButton({
    id: 'admin-overview-refresh',
    label: 'Refresh',
    iconName: 'refresh',
    variant: 'tonal',
    onClick: () => load({ manual: true }),
  });
  const alertNode = alertRegion('admin-overview-alert');
  const body = el('div', { class: 'admin-overview-body', id: 'admin-overview-body' });
  const toolbar = el('div', { class: 'admin-toolbar' },
    el('div', { class: 'admin-toolbar-info' }, updatedEl, statusEl),
    el('div', { class: 'admin-toolbar-actions' }, refreshBtn));
  root.append(toolbar, alertNode, body);
  container.replaceChildren(root);

  // --- focus helpers (keep keyboard focus across re-renders) -----------------

  function captureFocus(scope) {
    const active = document.activeElement;
    if (!active || active === document.body) return '';
    if (scope && scope.contains && !scope.contains(active)) return '';
    return active.id || '';
  }

  function restoreFocus(scope, id) {
    if (!id || !scope || !scope.querySelector) return;
    const node = scope.querySelector(`#${id}`);
    if (node && typeof node.focus === 'function') {
      try {
        node.focus({ preventScroll: true });
      } catch {
        node.focus();
      }
    }
  }

  // --- data ------------------------------------------------------------------

  function applySnapshot(data) {
    const serverScans = Array.isArray(data.scans) ? data.scans : [];
    const serverJobs = Array.isArray(data.jobs) ? data.jobs : [];
    state.scans = new Map(serverScans.filter((s) => s && !s.done).map((s) => [String(s.library_id), s]));
    state.jobs = new Map(serverJobs.filter((j) => j && !j.done).map((j) => [String(j.job_id), j]));
  }

  async function load({ initial = false, silent = false, manual = false } = {}) {
    if (state.disposed) return;
    if (silent && state.refreshing) {
      state.pendingRefresh = true;
      return;
    }
    if (state.refreshing) return;
    if (initial) {
      state.loading = true;
      state.error = '';
      state.alert = '';
      render();
    } else if (!state.data) {
      state.loading = true;
      render();
    }
    state.refreshing = true;
    if (!silent) refreshBtn.setAttribute('aria-busy', 'true');
    renderToolbar();
    try {
      const [overviewRes, sessionsRes] = await Promise.allSettled([getOverview(), listSessions()]);
      if (state.disposed) return;
      if (overviewRes.status === 'rejected') throw overviewRes.reason;
      state.data = overviewRes.value || {};
      state.error = '';
      state.alert = '';
      setAlert(alertNode, '');
      applySnapshot(state.data);
      if (sessionsRes.status === 'fulfilled') {
        const raw = sessionsRes.value && sessionsRes.value.sessions;
        state.sessions = Array.isArray(raw) ? raw : [];
        state.sessionsError = '';
      } else {
        state.sessions = [];
        state.sessionsError = errorMessage(sessionsRes.reason, 'Could not load active sessions.');
      }
      state.updatedAt = Date.now();
      state.loading = false;
      render();
      announce(manual ? 'Overview refreshed.' : '');
    } catch (err) {
      if (state.disposed) return;
      state.loading = false;
      const message = errorMessage(err, 'Could not load the server overview.');
      if (!state.data) {
        state.error = message;
        render();
      } else {
        state.alert = message;
        setAlert(alertNode, message);
        showSnackbar(message, { variant: 'error' });
        renderToolbar();
        renderActivity();
      }
    } finally {
      state.refreshing = false;
      if (!state.disposed) {
        if (!state.loading) renderToolbar();
        if (state.pendingRefresh) {
          state.pendingRefresh = false;
          scheduleRefresh(150);
        }
      }
    }
  }

  function scheduleRefresh(delay = REFRESH_THROTTLE_MS) {
    if (state.disposed || state.loading) return;
    if (refreshTimer !== null) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      load({ silent: true });
    }, delay);
  }

  function announce(message) {
    if (!message) return;
    statusEl.textContent = '';
    statusEl.textContent = message;
  }

  // --- rendering -------------------------------------------------------------

  function renderToolbar() {
    const busy = state.loading || state.refreshing;
    refreshBtn.disabled = busy;
    if (busy) refreshBtn.setAttribute('aria-busy', 'true');
    else refreshBtn.removeAttribute('aria-busy');
    if (state.updatedAt && state.data) {
      updatedEl.textContent = `Last updated ${fmtDateTime(state.updatedAt)}`;
    } else if (state.loading) {
      updatedEl.textContent = 'Loading overview…';
    } else if (state.error) {
      updatedEl.textContent = 'Overview unavailable';
    }
  }

  function statCard({ label, value, iconName }) {
    const count = Number(value);
    return el('div', { class: 'admin-stat', role: 'listitem' },
      el('span', { class: 'admin-stat-icon', 'aria-hidden': 'true' }, icon(iconName, { size: 20 })),
      el('span', { class: 'admin-stat-body' },
        el('span', { class: 'admin-stat-value' }, Number.isFinite(count) ? String(count) : '—'),
        el('span', { class: 'admin-stat-label' }, label)));
  }

  function buildStats(data) {
    const cards = [
      { label: 'Accounts', value: data.accounts, iconName: 'users' },
      { label: 'Admins', value: data.admins, iconName: 'account' },
      { label: 'Watch libraries', value: data.watch_libraries, iconName: 'film' },
      { label: 'Read libraries', value: data.read_libraries, iconName: 'book' },
      { label: 'Watch items', value: data.watch_items, iconName: 'tv' },
      { label: 'Read works', value: data.read_works, iconName: 'menu-book' },
      { label: 'Active sessions', value: data.active_sessions, iconName: 'online' },
      { label: 'Active API keys', value: data.active_api_keys, iconName: 'key' },
    ];
    return el('div', { class: 'admin-stats', role: 'list', 'aria-label': 'Server counts' },
      ...cards.map((card) => statCard(card)));
  }

  function buildServerPanel(data) {
    const bodyNode = el('dl', { class: 'admin-kv' },
      kvRow('Version', el('span', { class: 'admin-kv-strong' }, data.version || '—')),
      kvRow('Git revision', el('code', { class: 'admin-code', title: data.git_rev || 'Unknown revision' }, shortRev(data.git_rev))),
      kvRow('Uptime', el('span', {}, fmtUptime(data.uptime_secs))),
      kvRow('Bind address', el('code', { class: 'admin-code admin-code--wrap' }, data.bind_addr || '—')),
      kvRow('Server time', el('span', {}, fmtDateTime(data.server_time_ms))));
    return panel({
      title: 'Server',
      description: 'Runtime identity and process health.',
      body: bodyNode,
      className: 'admin-panel--server',
    });
  }

  function buildStoragePanel(data) {
    const storage = data.storage || {};
    const db = data.database || {};
    const dirRow = (label, path, bytes) => el('div', { class: 'admin-kv-row' },
      el('dt', { class: 'admin-kv-label' }, label),
      el('dd', { class: 'admin-kv-value' },
        el('span', { class: 'admin-kv-strong' }, formatBytes(Number(bytes) || 0)),
        el('code', { class: 'admin-path admin-path--wrap', title: path || '' }, path || '—')));
    const dbRow = (label, bytes, walBytes) => el('div', { class: 'admin-kv-row' },
      el('dt', { class: 'admin-kv-label' }, label),
      el('dd', { class: 'admin-kv-value' },
        el('span', { class: 'admin-kv-strong' }, formatBytes(Number(bytes) || 0)),
        el('span', { class: 'admin-kv-hint muted' }, `WAL ${formatBytes(Number(walBytes) || 0)}`)));
    const bodyNode = el('div', { class: 'admin-storage' },
      el('h3', { class: 'admin-subhead' }, 'Directories'),
      el('dl', { class: 'admin-kv' },
        dirRow('Data', storage.data_dir, storage.data_dir_bytes),
        dirRow('Cache', storage.cache_dir, storage.cache_dir_bytes),
        dirRow('Transcode', storage.transcode_dir, storage.transcode_dir_bytes)),
      el('h3', { class: 'admin-subhead' }, 'Databases'),
      el('dl', { class: 'admin-kv' },
        dbRow('library.db', db.library_db_bytes, db.library_wal_bytes),
        dbRow('media.db', db.media_db_bytes, db.media_wal_bytes),
        kvRow('Write epoch', el('span', { class: 'admin-kv-strong admin-tabular' }, String(db.write_epoch ?? '—')))));
    return panel({
      title: 'Storage & database',
      description: 'Disk usage for state, caches and SQLite WAL files.',
      body: bodyNode,
      className: 'admin-panel--storage',
    });
  }

  // --- scans & jobs ----------------------------------------------------------

  function scanCard(scan) {
    const key = String(scan.library_id);
    const pct = scanPct(scan);
    const cancelling = state.cancelling.has(key);
    const phase = scan.phase || 'queued';
    return el('div', { class: 'admin-scan-card', dataset: { libraryId: key } },
      el('div', { class: 'admin-scan-head' },
        el('div', { class: 'admin-scan-title' },
          el('strong', { class: 'admin-scan-name' }, scan.library_name || `Library ${key}`),
          badge(spaceLabel(scan.space), scan.space === 'read' ? 'read' : 'watch'),
          badge(scanPhaseLabel(phase), scanPhaseTone(phase))),
        el('div', { class: 'admin-scan-actions' },
          adminButton({
            id: `overview-scan-cancel-${key}`,
            label: 'Cancel scan',
            iconName: 'close',
            variant: 'outlined',
            disabled: cancelling,
            ariaLabel: `Cancel scan for ${scan.library_name || `library ${key}`}`,
            onClick: () => cancelScan(key),
          }))),
      progressBar({
        pct: pct === null ? 0 : pct,
        label: `Scan progress for ${scan.library_name || `library ${key}`}`,
        indeterminate: pct === null,
      }),
      el('p', { class: 'admin-scan-meta muted' }, scanCountsText(scan)));
  }

  function jobCard(job) {
    const pct = job.pct === null || job.pct === undefined ? null : Math.max(0, Math.min(100, Math.round(Number(job.pct))));
    const status = job.status || 'running';
    return el('div', { class: 'admin-job-card', dataset: { jobId: String(job.job_id || '') } },
      el('div', { class: 'admin-scan-head' },
        el('div', { class: 'admin-scan-title' },
          el('strong', { class: 'admin-scan-name' }, job.label || job.kind || 'Background job'),
          badge(jobStatusLabel(status), jobStatusTone(status)),
          job.kind ? el('span', { class: 'admin-job-kind muted' }, job.kind) : null)),
      pct === null
        ? null
        : progressBar({ pct, label: `Progress for ${job.label || job.kind || 'job'}` }),
      job.message ? el('p', { class: 'admin-scan-meta muted' }, job.message) : null);
  }

  function buildActivityContent() {
    const scans = [...state.scans.values()]
      .filter((s) => s && !s.done)
      .sort((a, b) => String(a.library_name || '').localeCompare(String(b.library_name || '')));
    const jobs = [...state.jobs.values()].filter((j) => j && !j.done);

    const scansBlock = el('div', { class: 'admin-activity-group' },
      el('h3', { class: 'admin-subhead' }, `Library scans${scans.length ? ` (${scans.length})` : ''}`),
      scans.length
        ? el('div', { class: 'admin-scan-list' }, ...scans.map((scan) => scanCard(scan)))
        : el('p', { class: 'admin-inline-empty muted' }, 'No library scans are running.'));
    const jobsBlock = el('div', { class: 'admin-activity-group' },
      el('h3', { class: 'admin-subhead' }, `Background jobs${jobs.length ? ` (${jobs.length})` : ''}`),
      jobs.length
        ? el('div', { class: 'admin-scan-list' }, ...jobs.map((job) => jobCard(job)))
        : el('p', { class: 'admin-inline-empty muted' }, 'No background jobs are running.'));
    return [scansBlock, jobsBlock];
  }

  function buildActivitySection() {
    return el('section', { class: 'admin-panel', id: 'admin-overview-activity', 'aria-labelledby': 'admin-overview-activity-title' },
      el('div', { class: 'admin-panel-head' },
        el('div', { class: 'admin-panel-heading' },
          el('h2', { class: 'admin-panel-title', id: 'admin-overview-activity-title' }, 'Active scans & jobs'),
          el('p', { class: 'admin-panel-desc' }, 'Live from the server event stream; refreshes automatically when work finishes.'))),
      el('div', { class: 'admin-panel-body' }, ...buildActivityContent()));
  }

  function renderActivity() {
    const host = body.querySelector('#admin-overview-activity');
    if (!host) return;
    const focusId = captureFocus(host);
    const panelBody = host.querySelector('.admin-panel-body');
    if (!panelBody) return;
    panelBody.replaceChildren(...buildActivityContent());
    restoreFocus(host, focusId);
  }

  // --- sessions --------------------------------------------------------------

  function sessionRow(session, { showUser = true, idPrefix = 'overview' } = {}) {
    const isCurrent = Boolean(session.current);
    const ua = session.user_agent || '';
    const revoking = state.revoking.has(session.id);
    const cells = [];
    if (showUser) {
      cells.push(el('td', { class: 'admin-cell-user' },
        el('span', { class: 'admin-strong' }, session.username || '—')));
    }
    cells.push(el('td', { class: 'admin-cell-device' },
      el('span', { class: 'admin-device', title: ua || 'No user agent recorded' }, deviceLabel(ua))));
    cells.push(el('td', { class: 'admin-cell-when' }, fmtDateTime(session.created_at)));
    cells.push(el('td', { class: 'admin-cell-when' }, session.last_seen_at ? fmtDateTime(session.last_seen_at) : '—'));
    cells.push(el('td', { class: 'admin-cell-status' },
      isCurrent ? badge('Current session', 'primary') : badge('Active', 'neutral')));
    cells.push(el('td', { class: 'admin-cell-actions' },
      adminButton({
        id: `${idPrefix}-session-revoke-${session.id}`,
        label: 'Revoke',
        iconName: 'logout',
        variant: 'outlined',
        className: 'admin-btn-danger',
        disabled: revoking,
        ariaLabel: `Revoke session for ${session.username || 'account'} on ${deviceLabel(ua)}`,
        onClick: () => revokeSessionRow(session),
      })));
    return el('tr', { dataset: { sessionId: String(session.id), current: isCurrent ? 'true' : 'false' } }, ...cells);
  }

  function sessionsTable() {
    const rows = state.sessions.length
      ? state.sessions.map((session) => sessionRow(session))
      : [el('tr', { class: 'admin-empty-row' },
        el('td', { colspan: '6' }, el('p', { class: 'admin-inline-empty muted' }, 'No active sessions.')))];
    return el('table', { class: 'data-table admin-table admin-sessions-table', id: 'admin-sessions' },
      el('caption', { class: 'visually-hidden' }, 'Active sessions and devices'),
      el('thead', {},
        el('tr', {},
          el('th', { scope: 'col' }, 'User'),
          el('th', { scope: 'col' }, 'Device'),
          el('th', { scope: 'col' }, 'Signed in'),
          el('th', { scope: 'col' }, 'Last seen'),
          el('th', { scope: 'col' }, 'Status'),
          el('th', { scope: 'col' }, 'Actions'))),
      el('tbody', {}, ...rows));
  }

  function buildSessionsSection() {
    const parts = [];
    if (state.sessionsError) {
      parts.push(el('div', { class: 'admin-inline-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.sessionsError),
        adminButton({
          label: 'Retry sessions',
          iconName: 'refresh',
          variant: 'outlined',
          onClick: () => load({ manual: true }),
        })));
    }
    parts.push(el('div', { class: 'table-wrap' }, sessionsTable()));
    return panel({
      title: 'Active sessions & devices',
      description: 'Cookie sessions currently signed in across browsers and devices. Revoking a session signs that device out immediately.',
      body: parts,
      className: 'admin-panel--sessions',
    });
  }

  async function revokeSessionRow(session) {
    if (state.revoking.has(session.id)) return;
    const isCurrent = Boolean(session.current);
    const ok = await confirmDialog({
      title: 'Revoke session?',
      message: isCurrent
        ? 'This is your current session. Revoking it signs you out immediately and you will need to sign in again.'
        : `${session.username || 'This account'} will be signed out on ${deviceLabel(session.user_agent)}.`,
      confirmLabel: 'Revoke session',
      cancelLabel: 'Cancel',
      danger: true,
    });
    if (!ok || state.disposed) return;
    state.revoking.add(session.id);
    const focusId = captureFocus(body);
    render();
    restoreFocus(body, focusId);
    try {
      await revokeSession(session.id);
      if (state.disposed) return;
      state.revoking.delete(session.id);
      state.sessions = state.sessions.filter((item) => item.id !== session.id);
      showSnackbar('Session revoked.', { variant: 'success' });
      state.alert = '';
      setAlert(alertNode, '');
      await load({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      state.revoking.delete(session.id);
      const message = errorMessage(err, 'Could not revoke the session.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      render();
    }
  }

  // --- cancel scan -----------------------------------------------------------

  async function cancelScan(libraryId) {
    const key = String(libraryId);
    if (state.cancelling.has(key)) return;
    state.cancelling.add(key);
    renderActivity();
    try {
      await cancelScans(libraryId);
      if (state.disposed) return;
      state.cancelling.delete(key);
      state.alert = '';
      setAlert(alertNode, '');
      showSnackbar('Scan cancellation requested.', { variant: 'info' });
      scheduleRefresh(350);
    } catch (err) {
      if (state.disposed) return;
      state.cancelling.delete(key);
      const message = errorMessage(err, 'Could not cancel the scan.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      renderActivity();
    }
  }

  // --- quick links -----------------------------------------------------------

  function buildQuickLinks() {
    const links = [
      { href: '/admin/libraries', label: 'Libraries & Scans', iconName: 'library', desc: 'Add libraries, validate roots and run scans.' },
      { href: '/admin/users', label: 'Users & ACLs', iconName: 'users', desc: 'Manage accounts, roles, access and sessions.' },
      { href: '/admin/tasks', label: 'Scheduled Tasks', iconName: 'task', desc: 'Review the schedule and run tasks on demand.' },
      { href: '/admin/activity', label: 'Activity & Logs', iconName: 'activity', desc: 'Audit scans, auth events and admin actions.' },
      { href: '/admin/settings', label: 'Settings & Branding', iconName: 'settings', desc: 'Branding, providers, AO3 and backups.' },
    ];
    return el('section', { class: 'admin-quick-links', 'aria-labelledby': 'admin-overview-links-title' },
      el('h2', { class: 'admin-panel-title', id: 'admin-overview-links-title' }, 'Manage'),
      el('div', { class: 'admin-quick-grid' },
        ...links.map((link) => el('a', { class: 'admin-quick-link', href: link.href },
          el('span', { class: 'admin-quick-icon', 'aria-hidden': 'true' }, icon(link.iconName, { size: 22 })),
          el('span', { class: 'admin-quick-body' },
            el('span', { class: 'admin-quick-title' }, link.label),
            el('span', { class: 'admin-quick-desc muted' }, link.desc)),
          icon('chevron-right', { size: 18, className: 'admin-quick-chevron' })))));
  }

  function buildContent(data) {
    return el('div', { class: 'admin-overview-content' },
      buildStats(data),
      el('div', { class: 'admin-overview-grid' }, buildServerPanel(data), buildStoragePanel(data)),
      buildActivitySection(),
      buildSessionsSection(),
      buildQuickLinks());
  }

  function render() {
    const focusId = captureFocus(body);
    renderToolbar();
    if (state.loading && !state.data) {
      body.replaceChildren(adminLoading('Loading server overview…', 'detail', 2));
      return;
    }
    if (state.error && !state.data) {
      body.replaceChildren(adminError({
        title: 'Could not load the overview',
        message: state.error,
        retry: () => load({ initial: true }),
      }));
      return;
    }
    body.replaceChildren(buildContent(state.data || {}));
    restoreFocus(body, focusId);
  }

  // --- live events -----------------------------------------------------------

  offScan = onAdminEvent('scan:progress', (payload) => {
    if (!payload || state.disposed) return;
    const key = String(payload.library_id ?? payload.libraryId ?? '');
    if (!key) return;
    if (payload.done) {
      state.scans.delete(key);
      state.cancelling.delete(key);
      renderActivity();
      scheduleRefresh(450);
    } else {
      state.scans.set(key, { ...payload, done: false });
      renderActivity();
    }
  });
  offJob = onAdminEvent('job:progress', (payload) => {
    if (!payload || state.disposed) return;
    const key = String(payload.job_id ?? payload.jobId ?? '');
    if (!key) return;
    if (payload.done) {
      state.jobs.delete(key);
      renderActivity();
      scheduleRefresh(450);
    } else {
      state.jobs.set(key, { ...payload, done: false });
      renderActivity();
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
    offScan();
    offJob();
    offLibrary();
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  await load({ initial: true });
  return dispose;
}
