// Admin · Overview — server identity/health, counts, storage & database stats,
// live scans/jobs (overview snapshot + SSE), and active sessions/devices.

import { clampPct } from '../core/api_helpers.js';
import {
  el,
  icon,
  showSnackbar,
  formatBytes,
} from '../core/components.js';
import {
  getOverview,
  listSessions,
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
  kvRow,
  jobStatusLabel,
  jobStatusTone,
  adminLoading,
  adminError,
  alertRegion,
  setAlert,
  shortRev,
  captureFocus,
  restoreFocus,
  scanCard as sharedScanCard,
  inlineError,
  setBusyAttr,
  createRefresher,
} from './admin_shell.js';
import { buildSessionsTable, confirmAndRevokeSession } from './sessions_table.js';

const REFRESH_THROTTLE_MS = 550;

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
  let offScan = () => {};
  let offJob = () => {};
  let offLibrary = () => {};
  const refresher = createRefresher(() => load({ silent: true }), {
    defaultDelay: REFRESH_THROTTLE_MS,
    isDisposed: () => state.disposed || state.loading,
  });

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
    refresher.schedule(delay);
  }

  function announce(message) {
    if (!message) return;
    statusEl.textContent = '';
    statusEl.textContent = message;
  }

  // --- rendering -------------------------------------------------------------

  function renderToolbar() {
    setBusyAttr(refreshBtn, state.loading || state.refreshing);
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
      { label: 'Listen libraries', value: data.listen_libraries, iconName: 'listen' },
      { label: 'Watch items', value: data.watch_items, iconName: 'tv' },
      { label: 'Read works', value: data.read_works, iconName: 'menu-book' },
      { label: 'Listen albums', value: data.listen_albums, iconName: 'listen' },
      { label: 'Listen tracks', value: data.listen_tracks, iconName: 'tracks' },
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
    const cancelling = state.cancelling.has(key);
    return sharedScanCard(scan, {
      trailing: el('div', { class: 'admin-scan-actions' },
        adminButton({
          id: `overview-scan-cancel-${key}`,
          label: 'Cancel scan',
          iconName: 'close',
          variant: 'outlined',
          disabled: cancelling,
          ariaLabel: `Cancel scan for ${scan.library_name || `library ${key}`}`,
          onClick: () => cancelScan(key),
        })),
    });
  }

  function jobCard(job) {
    const pct = job.pct === null || job.pct === undefined ? null : Math.round(clampPct(job.pct));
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

  function buildSessionsSection() {
    const parts = [];
    if (state.sessionsError) {
      parts.push(inlineError(state.sessionsError, { label: 'Retry sessions', onRetry: () => load({ manual: true }) }));
    }
    parts.push(buildSessionsTable({
      sessions: state.sessions,
      busyIds: state.revoking,
      idPrefix: 'overview',
      caption: 'Active sessions and devices',
      currentLabel: 'Current session',
      onRevoke: (session) => revokeSessionRow(session),
    }));
    return panel({
      title: 'Active sessions & devices',
      description: 'Cookie sessions currently signed in across browsers and devices. Revoking a session signs that device out immediately.',
      body: parts,
      className: 'admin-panel--sessions',
    });
  }

  async function revokeSessionRow(session) {
    await confirmAndRevokeSession({
      session,
      busyIds: state.revoking,
      isDisposed: () => state.disposed,
      includeCurrentWarning: true,
      onBefore: () => {
        const focusId = captureFocus(body);
        render();
        restoreFocus(body, focusId);
      },
      onSuccess: async (target) => {
        state.sessions = state.sessions.filter((item) => item.id !== target.id);
        showSnackbar('Session revoked.', { variant: 'success' });
        state.alert = '';
        setAlert(alertNode, '');
        await load({ silent: true });
      },
      onError: (message) => {
        state.alert = message;
        setAlert(alertNode, message);
        showSnackbar(message, { variant: 'error' });
        render();
      },
    });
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
    refresher.cancel();
    offScan();
    offJob();
    offLibrary();
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  await load({ initial: true });
  return dispose;
}
