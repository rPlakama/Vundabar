// Admin · Scheduled Tasks — schedule table (enable toggle, run now, cancel,
// edit interval/name), SSE job progress and persisted run history.

import { el, icon, showSnackbar, openDialog } from '../core/components.js';
import {
  listTasks, listTaskRuns, updateTask, runTask, cancelTask, errorMessage, onAdminEvent,
} from './api_admin.js';
import {
  adminButton, adminField, badge, panel, progressBar, setBtnBusy,
  fmtDateTime, fmtInterval, fmtDurationMs, jobStatusLabel, jobStatusTone,
  adminLoading, adminError, alertRegion, setAlert, captureFocus, restoreFocus,
} from './admin_shell.js';
import { formatTaskSchedule } from './auto_scan.js';

const RUN_LIMIT = 50;
const MIN_INTERVAL = 60;
const MAX_INTERVAL = 2592000;
const INTERVAL_PRESETS = [
  { label: '15m', secs: 900 },
  { label: '1h', secs: 3600 },
  { label: '6h', secs: 21600 },
  { label: '24h', secs: 86400 },
];

// Compact date/time for the schedule table: omit the current year (the full
// timestamp stays available as the title attribute).
function shortWhen(ms) {
  const d = new Date(Number(ms));
  if (Number.isNaN(d.getTime())) return '—';
  const sameYear = d.getFullYear() === new Date().getFullYear();
  const date = d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', ...(sameYear ? {} : { year: 'numeric' }) });
  const time = d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  return `${date}, ${time}`;
}

function checkRow({ id, input, title, hint = '' }) {
  return el('div', { class: 'admin-check-row-wrap' },
    el('label', { class: 'admin-check-row', htmlFor: id },
      input,
      el('span', { class: 'admin-check-text' },
        el('span', { class: 'admin-check-title' }, title),
        hint ? el('span', { class: 'admin-check-hint muted' }, hint) : null)));
}

export async function mount(container, ctx = {}) {
  const state = {
    tasks: [], runs: [], runsError: '',
    loading: true, refreshing: false, runsLoading: false, runsManualBusy: false,
    error: '', alert: '', updatedAt: null,
    rowBusy: new Set(), activeJobs: new Map(), triggered: new Map(),
    pendingRefresh: false, disposed: false,
  };
  let refreshTimer = null;
  let runsTimer = null;
  let offJob = () => {};

  const root = el('div', { class: 'admin-tab admin-tab--tasks', id: 'admin-tasks' });
  const summaryEl = el('span', { class: 'admin-toolbar-summary', id: 'admin-tasks-summary' }, 'Loading tasks…');
  const updatedEl = el('span', { class: 'admin-toolbar-meta muted', id: 'admin-tasks-updated' });
  const refreshBtn = adminButton({
    id: 'admin-tasks-refresh', label: 'Refresh', iconName: 'refresh', variant: 'text',
    onClick: () => load({ manual: true }),
  });
  const alertNode = alertRegion('admin-tasks-error');
  const content = el('div', { class: 'admin-tasks-content', id: 'admin-tasks-content' });
  root.append(
    el('div', { class: 'admin-toolbar' },
      el('div', { class: 'admin-toolbar-info' }, summaryEl, updatedEl),
      el('div', { class: 'admin-toolbar-actions' }, refreshBtn)),
    alertNode,
    content);
  container.replaceChildren(root);

  function jobTaskId(jobId) {
    const runId = String(jobId || '').replace(/^task-/, '');
    const run = state.runs.find((item) => String(item.id) === runId);
    return run && run.task_id !== null && run.task_id !== undefined ? String(run.task_id) : null;
  }

  function activeJobForTask(taskKey) {
    for (const [jobId, job] of state.activeJobs.entries()) {
      if (!job || job.done) continue;
      const mapped = state.triggered.get(jobId) || jobTaskId(jobId);
      if (mapped === taskKey) return { jobId, job };
    }
    return null;
  }

  function runningTaskIds() {
    const ids = new Set();
    for (const run of state.runs) {
      if (run && run.status === 'running' && run.task_id !== null && run.task_id !== undefined) {
        ids.add(String(run.task_id));
      }
    }
    for (const [jobId, taskKey] of state.triggered.entries()) {
      if (state.activeJobs.has(jobId)) ids.add(String(taskKey));
    }
    for (const jobId of state.activeJobs.keys()) {
      const mapped = jobTaskId(jobId);
      if (mapped) ids.add(mapped);
    }
    return ids;
  }

  function updateToolbar() {
    const total = state.tasks.length;
    const enabled = state.tasks.filter((task) => task.enabled).length;
    const running = runningTaskIds().size;
    const busy = state.loading || state.refreshing;
    summaryEl.textContent = (state.loading && !total)
      ? 'Loading tasks…'
      : `${total} task${total === 1 ? '' : 's'} · ${enabled} enabled${running ? ` · ${running} running` : ''}`;
    updatedEl.textContent = state.updatedAt && !state.loading ? `Updated ${new Date(state.updatedAt).toLocaleTimeString()}` : '';
    refreshBtn.disabled = busy;
    refreshBtn.setAttribute('aria-busy', busy ? 'true' : 'false');
    if (!busy) refreshBtn.removeAttribute('aria-busy');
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

  function applyRuns(runs) {
    state.runs = Array.isArray(runs) ? runs : [];
    for (const jobId of [...state.activeJobs.keys()]) {
      const runId = jobId.replace(/^task-/, '');
      const run = state.runs.find((item) => String(item.id) === runId);
      if (run && run.status !== 'running' && run.status !== 'queued') {
        state.activeJobs.delete(jobId);
        state.triggered.delete(jobId);
      }
    }
    for (const jobId of [...state.triggered.keys()]) {
      if (state.activeJobs.has(jobId)) continue;
      const runId = jobId.replace(/^task-/, '');
      const run = state.runs.find((item) => String(item.id) === runId);
      if (run && run.status !== 'running' && run.status !== 'queued') state.triggered.delete(jobId);
    }
  }

  async function load({ initial = false, silent = false, manual = false } = {}) {
    if (state.disposed) return;
    if (state.refreshing) {
      if (silent || manual) state.pendingRefresh = true;
      return;
    }
    if (!state.tasks.length) {
      state.loading = true;
      state.error = '';
      if (initial) {
        state.alert = '';
        setAlert(alertNode, '');
      }
      render();
    }
    state.refreshing = true;
    updateToolbar();
    try {
      const [tasksRes, runsRes] = await Promise.allSettled([listTasks(), listTaskRuns({ limit: RUN_LIMIT })]);
      if (state.disposed) return;
      if (tasksRes.status === 'rejected') throw tasksRes.reason;
      state.tasks = Array.isArray(tasksRes.value) ? tasksRes.value : [];
      if (runsRes.status === 'fulfilled') {
        applyRuns(runsRes.value);
        state.runsError = '';
      } else {
        state.runsError = errorMessage(runsRes.reason, 'Could not load run history.');
      }
      state.error = '';
      clearAlert();
      state.updatedAt = Date.now();
      state.loading = false;
      render();
      if (manual) showSnackbar('Tasks refreshed.', { variant: 'info', timeout: 2000 });
    } catch (err) {
      if (state.disposed) return;
      state.loading = false;
      const message = errorMessage(err, 'Could not load scheduled tasks.');
      if (!state.tasks.length) {
        state.error = message;
        render();
      } else {
        showActionError(message);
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

  function scheduleRefresh(delay = 400) {
    if (state.disposed || state.loading || refreshTimer !== null) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      load({ silent: true });
    }, delay);
  }

  async function refreshRuns({ manual = false } = {}) {
    if (state.disposed || state.runsLoading) return;
    state.runsLoading = true;
    if (manual) state.runsManualBusy = true;
    render();
    try {
      const runs = await listTaskRuns({ limit: RUN_LIMIT });
      if (state.disposed) return;
      applyRuns(runs);
      state.runsError = '';
      if (manual) showSnackbar('Run history refreshed.', { variant: 'info', timeout: 2000 });
    } catch (err) {
      if (state.disposed) return;
      state.runsError = errorMessage(err, 'Could not load run history.');
    } finally {
      state.runsLoading = false;
      state.runsManualBusy = false;
      if (!state.disposed) render();
    }
  }

  function scheduleRunsRefresh(delay = 300) {
    if (state.disposed || runsTimer !== null) return;
    runsTimer = setTimeout(() => {
      runsTimer = null;
      refreshRuns();
    }, delay);
  }

  // --- actions ----------------------------------------------------------------

  async function triggerTask(task) {
    const key = String(task.id);
    if (state.rowBusy.has(key)) return;
    state.rowBusy.add(key);
    clearAlert();
    render();
    try {
      const res = await runTask(task.id);
      if (state.disposed) return;
      state.rowBusy.delete(key);
      const jobId = res && res.job_id ? String(res.job_id) : '';
      if (jobId) {
        state.activeJobs.set(jobId, {
          job_id: jobId, kind: task.kind, label: task.name, status: 'running',
          pct: null, message: null, done: false,
        });
        state.triggered.set(jobId, key);
      }
      showSnackbar(`Task “${task.name}” started.`, { variant: 'info' });
      render();
      scheduleRunsRefresh(350);
    } catch (err) {
      if (state.disposed) return;
      state.rowBusy.delete(key);
      showActionError(errorMessage(err, `Could not start “${task.name}”.`));
      render();
    }
  }

  async function cancelTaskRow(task) {
    const key = String(task.id);
    if (state.rowBusy.has(key)) return;
    state.rowBusy.add(key);
    clearAlert();
    render();
    try {
      await cancelTask(task.id);
      if (state.disposed) return;
      state.rowBusy.delete(key);
      for (const [jobId, taskKey] of [...state.triggered.entries()]) {
        if (String(taskKey) === key) state.triggered.delete(jobId);
      }
      showSnackbar(`Cancellation requested for “${task.name}”.`, { variant: 'info' });
      render();
      scheduleRunsRefresh(200);
      scheduleRefresh(450);
    } catch (err) {
      if (state.disposed) return;
      state.rowBusy.delete(key);
      showActionError(errorMessage(err, `Could not cancel “${task.name}”.`));
      render();
    }
  }

  async function toggleTaskRow(task) {
    const key = String(task.id);
    if (state.rowBusy.has(key)) return;
    const next = !task.enabled;
    state.rowBusy.add(key);
    clearAlert();
    render();
    try {
      const updated = await updateTask(task.id, { enabled: next });
      if (state.disposed) return;
      state.rowBusy.delete(key);
      state.tasks = state.tasks.map((item) => {
        if (String(item.id) !== key) return item;
        return updated && typeof updated === 'object' && updated.id !== undefined
          ? { ...item, ...updated }
          : { ...item, enabled: next };
      });
      showSnackbar(`Task “${task.name}” ${next ? 'enabled' : 'disabled'}.`, { variant: 'success' });
      render();
      scheduleRefresh(350);
    } catch (err) {
      if (state.disposed) return;
      state.rowBusy.delete(key);
      showActionError(errorMessage(err, `Could not update “${task.name}”.`));
      render();
    }
  }

  function openTaskDialog(task) {
    let dlg = null;
    let saving = false;
    const nameInput = el('input', {
      class: 'admin-input', type: 'text', id: 'task-edit-name', name: 'name', required: true,
      maxlength: 64, autocomplete: 'off', value: task.name || '', autofocus: true,
    });
    const enabledInput = el('input', { type: 'checkbox', id: 'task-edit-enabled', name: 'enabled' });
    enabledInput.checked = Boolean(task.enabled);
    const intervalInput = el('input', {
      class: 'admin-input admin-input--num', type: 'number', id: 'task-edit-interval', name: 'interval_secs',
      required: true, min: String(MIN_INTERVAL), max: String(MAX_INTERVAL), step: '1',
      inputmode: 'numeric', value: String(task.interval_secs ?? ''),
    });
    const intervalHelp = el('p', { class: 'admin-interval-help muted', id: 'task-edit-interval-help', 'aria-live': 'polite' });
    const presetRow = el('div', { class: 'admin-interval-presets', role: 'group', 'aria-label': 'Interval presets' },
      ...INTERVAL_PRESETS.map((preset) => adminButton({
        label: preset.label, variant: 'outlined', className: 'admin-preset-btn',
        ariaLabel: `Set interval to ${preset.label}`,
        onClick: () => {
          intervalInput.value = String(preset.secs);
          updateIntervalHelp();
          setAlert(formError, '');
        },
      })));
    const formError = alertRegion('task-edit-error');
    const cancelBtn = adminButton({ id: 'task-edit-cancel', label: 'Cancel', variant: 'text', onClick: () => { if (dlg) dlg.close(); } });
    const saveBtn = adminButton({ id: 'task-edit-save', label: 'Save changes', iconName: 'check', variant: 'filled', type: 'submit' });

    function updateIntervalHelp() {
      const value = Number(intervalInput.value);
      if (Number.isFinite(value) && value > 0) {
        intervalHelp.textContent = `Runs every ${fmtInterval(value)} (${value} seconds).`;
      } else {
        intervalHelp.textContent = 'Enter a whole number of seconds.';
      }
    }

    function fail(message, node) {
      setAlert(formError, message);
      if (node) {
        if (node.setAttribute) node.setAttribute('aria-invalid', 'true');
        node.focus();
      }
    }

    async function submit() {
      if (saving) return;
      const name = nameInput.value.trim();
      const interval = Number(intervalInput.value);
      nameInput.removeAttribute('aria-invalid');
      intervalInput.removeAttribute('aria-invalid');
      if (!name) return fail('Task name is required.', nameInput);
      if (name.length > 64) return fail('Task name must be at most 64 characters.', nameInput);
      if (!Number.isInteger(interval) || interval < MIN_INTERVAL || interval > MAX_INTERVAL) {
        return fail(`Interval must be a whole number of seconds between ${MIN_INTERVAL} and ${MAX_INTERVAL.toLocaleString('en-US')}.`, intervalInput);
      }
      saving = true;
      setAlert(formError, '');
      setBtnBusy(saveBtn, true, 'Saving…');
      try {
        await updateTask(task.id, { name, interval_secs: interval, enabled: Boolean(enabledInput.checked) });
        saving = false;
        if (dlg) dlg.close();
        if (state.disposed) return;
        showSnackbar(`Task “${name}” updated.`, { variant: 'success' });
        await load({ silent: true });
      } catch (err) {
        saving = false;
        if (state.disposed) return;
        setAlert(formError, errorMessage(err, 'Could not update the task.'));
        setBtnBusy(saveBtn, false);
      }
    }

    intervalInput.addEventListener('input', () => {
      intervalInput.removeAttribute('aria-invalid');
      updateIntervalHelp();
      setAlert(formError, '');
    });
    nameInput.addEventListener('input', () => {
      nameInput.removeAttribute('aria-invalid');
      setAlert(formError, '');
    });
    updateIntervalHelp();

    const form = el('form', {
      id: 'task-edit-form', class: 'admin-form admin-form--dialog', novalidate: true,
      onSubmit: (event) => {
        event.preventDefault();
        submit();
      },
    },
    el('div', { class: 'admin-form-grid' },
      adminField({
        id: 'task-edit-name', label: 'Name', control: nameInput, required: true,
        hint: 'Shown in the schedule and run history (1–64 characters).',
        className: 'admin-field--full',
      }),
      adminField({
        id: 'task-edit-interval', label: 'Interval (seconds)', control: intervalInput, required: true,
        hint: `Seconds between runs (${MIN_INTERVAL}–${MAX_INTERVAL.toLocaleString('en-US')}); e.g. 900 = 15m, 3600 = 1h, 21600 = 6h, 86400 = 24h.`,
        className: 'admin-field--full',
      })),
    el('div', { class: 'admin-interval-row' },
      el('span', { class: 'admin-interval-label muted' }, 'Quick presets:'),
      presetRow),
    intervalHelp,
    el('div', { class: 'admin-form-options' },
      checkRow({
        id: 'task-edit-enabled', input: enabledInput, title: 'Enabled',
        hint: 'Disabled tasks stay in the schedule but are skipped until enabled again.',
      })),
    el('div', { class: 'admin-task-kind-note muted' }, icon('info', { size: 16 }), el('span', {}, `Kind: ${task.kind || 'unknown'} · runs via the server scheduler.`)),
    formError,
    el('div', { class: 'admin-dialog-actions' }, cancelBtn, saveBtn));

    dlg = openDialog({ title: `Edit task${task.name ? ` · ${task.name}` : ''}`, body: form, size: 'medium', id: 'task-edit-dialog' });
    nameInput.focus();
  }

  // --- builders ---------------------------------------------------------------

  function taskRow(task, runningIds) {
    const key = String(task.id);
    const running = runningIds.has(key);
    const busy = state.rowBusy.has(key);
    const active = activeJobForTask(key);
    const lastStatus = task.last_status || '';
    const lastRun = task.last_run_at
      ? el('div', { class: 'admin-run-cell' },
        el('span', { class: 'admin-run-when', title: fmtDateTime(task.last_run_at) }, shortWhen(task.last_run_at)),
        lastStatus ? badge(jobStatusLabel(lastStatus), jobStatusTone(lastStatus)) : null)
      : el('span', { class: 'muted' }, 'Never');
    let nextRun;
    if (task.next_run_at) nextRun = el('span', { class: 'admin-run-when', title: fmtDateTime(task.next_run_at) }, shortWhen(task.next_run_at));
    else if (task.enabled) nextRun = el('span', { class: 'muted' }, 'Pending');
    else nextRun = el('span', { class: 'muted' }, 'Paused');

    let progressNode = null;
    if (running) {
      const job = active ? active.job : null;
      const pct = job && job.pct !== null && job.pct !== undefined ? Math.max(0, Math.min(100, Math.round(Number(job.pct)))) : null;
      progressNode = el('div', { class: 'admin-task-progress', dataset: { taskProgress: key } },
        progressBar({
          pct: pct === null ? 0 : pct,
          label: `Progress for ${task.name || 'task'}`,
          indeterminate: pct === null,
        }),
        el('span', { class: 'admin-task-progress-text muted' }, (job && (job.message || job.label)) || (job ? jobStatusLabel(job.status || 'running') : 'Running…')));
    }

    return el('tr', { dataset: { taskId: key, taskKind: task.kind || '', enabled: task.enabled ? 'true' : 'false' } },
      el('td', { class: 'admin-cell-name' },
        el('div', { class: 'admin-name-wrap' },
          el('strong', { class: 'admin-strong' }, task.name || `Task ${key}`),
          running ? badge('Running', 'primary') : null),
        el('code', { class: 'admin-code admin-kind-code admin-task-kind', title: `Task kind: ${task.kind || 'unknown'}` }, task.kind || 'unknown'),
        progressNode),
      el('td', { class: 'admin-cell-interval' }, el('span', {
        title: task.schedule_mode && task.schedule_mode !== 'interval'
          ? `Server time: ${task.server_timezone || 'local'}`
          : `${task.interval_secs ?? '—'} seconds`,
      }, formatTaskSchedule(task))),
      el('td', { class: 'admin-cell-toggle' },
        adminButton({
          id: `task-toggle-${key}`, action: 'toggle', label: task.enabled ? 'Enabled' : 'Disabled',
          iconName: task.enabled ? 'check' : 'close',
          variant: task.enabled ? 'tonal' : 'outlined',
          className: 'admin-toggle-btn',
          pressed: Boolean(task.enabled), disabled: busy,
          dataset: { taskId: key },
          ariaLabel: `${task.name || 'Task'}: ${task.enabled ? 'Enabled' : 'Disabled'}`,
          title: task.enabled ? `Disable ${task.name}` : `Enable ${task.name}`,
          onClick: () => toggleTaskRow(task),
        })),
      el('td', { class: 'admin-cell-lastrun' }, lastRun),
      el('td', { class: 'admin-cell-nextrun' }, nextRun),
      el('td', { class: 'admin-cell-actions' }, el('div', { class: 'admin-row-actions' },
        adminButton({
          id: `task-run-${key}`, action: 'run', label: '', iconName: 'play', variant: 'tonal',
          disabled: running || busy, dataset: { taskId: key },
          ariaLabel: `Run now: ${task.name || 'task'}`,
          title: running ? `${task.name} is already running.` : `Run ${task.name} now`,
          onClick: () => triggerTask(task),
        }),
        adminButton({
          id: `task-cancel-${key}`, action: 'cancel', label: '', iconName: 'close', variant: 'outlined',
          disabled: !running || busy, dataset: { taskId: key },
          ariaLabel: `Cancel ${task.name || 'task'}`,
          title: running ? `Cancel the running ${task.name}` : 'Cancel is available while this task is running.',
          onClick: () => cancelTaskRow(task),
        }),
        adminButton({
          id: `task-edit-${key}`, action: 'edit', label: '', iconName: 'edit', variant: 'outlined',
          disabled: busy, dataset: { taskId: key },
          ariaLabel: `Edit ${task.name || 'task'}`,
          title: `Edit ${task.name}`,
          onClick: () => openTaskDialog(task),
        }))));
  }

  function buildTasksPanel(runningIds) {
    const bodyNode = state.tasks.length
      ? el('div', { class: 'table-wrap' },
        el('table', { class: 'data-table admin-table admin-tasks-table', id: 'admin-tasks-table' },
          el('caption', { class: 'visually-hidden' }, 'Scheduled tasks'),
          el('thead', {}, el('tr', {},
            el('th', { scope: 'col' }, 'Name'),
            el('th', { scope: 'col' }, 'Schedule'), el('th', { scope: 'col' }, 'Enabled'),
            el('th', { scope: 'col' }, 'Last run'), el('th', { scope: 'col' }, 'Next run'),
            el('th', { scope: 'col' }, 'Actions'))),
          el('tbody', {}, ...state.tasks.map((task) => taskRow(task, runningIds)))))
      : el('p', { class: 'admin-inline-empty muted' }, 'No scheduled tasks are configured.');
    return panel({
      title: 'Scheduled tasks',
      description: 'Periodic library scans, trickplay generation and cache cleanup. Toggle a task or run it on demand; live progress arrives over SSE.',
      body: bodyNode,
      className: 'admin-panel--tasks-table',
    });
  }

  function buildRunsPanel() {
    const refreshRunsBtn = adminButton({
      id: 'admin-runs-refresh', label: 'Refresh runs', iconName: 'refresh', variant: 'outlined',
      disabled: state.runsLoading, ariaLabel: 'Refresh run history',
      onClick: () => {
        if (state.runsLoading) return;
        refreshRuns({ manual: true });
      },
    });
    const rows = state.runs.map((run) => {
      const running = run.status === 'running' || run.status === 'queued';
      return el('tr', { dataset: { runId: String(run.id), status: run.status || '' } },
        el('td', { class: 'admin-cell-name' }, el('span', { class: 'admin-strong' }, run.task_name || `Run ${run.id}`)),
        el('td', { class: 'admin-cell-kind' }, el('code', { class: 'admin-code' }, run.kind || '—')),
        el('td', { class: 'admin-cell-status' }, badge(jobStatusLabel(run.status), jobStatusTone(run.status))),
        el('td', { class: 'admin-cell-when' }, fmtDateTime(run.started_at)),
        el('td', { class: 'admin-cell-when' }, run.finished_at ? fmtDateTime(run.finished_at) : (running ? el('span', { class: 'muted' }, 'In progress') : '—')),
        el('td', { class: 'admin-cell-duration admin-tabular' }, run.finished_at ? fmtDurationMs(run.started_at, run.finished_at) : '—'),
        el('td', { class: 'admin-cell-message' }, run.message ? el('span', { class: 'admin-msg', title: run.message }, run.message) : el('span', { class: 'muted' }, '—')),
        el('td', { class: 'admin-cell-trigger' }, run.triggered_by ? el('span', {}, run.triggered_by) : el('span', { class: 'muted' }, '—')));
    });
    const parts = [];
    if (state.runsError) {
      parts.push(el('div', { class: 'admin-inline-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.runsError),
        adminButton({
          label: 'Retry run history', iconName: 'refresh', variant: 'outlined',
          onClick: () => {
            if (!state.runsLoading) refreshRuns({ manual: true });
          },
        })));
    }
    if (!rows.length) {
      parts.push(el('p', { class: 'admin-inline-empty muted', id: 'admin-runs-empty' },
        'No task runs recorded yet. Trigger a task with “Run now” or wait for the scheduler; history appears here.'));
    }
    parts.push(el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-runs-table', id: 'admin-task-runs' },
        el('caption', { class: 'visually-hidden' }, 'Task run history'),
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'Task'), el('th', { scope: 'col' }, 'Kind'),
          el('th', { scope: 'col' }, 'Status'), el('th', { scope: 'col' }, 'Started'),
          el('th', { scope: 'col' }, 'Finished'), el('th', { scope: 'col' }, 'Duration'),
          el('th', { scope: 'col' }, 'Message'), el('th', { scope: 'col' }, 'Triggered by'))),
        el('tbody', {}, ...rows))));
    return panel({
      title: 'Run history',
      description: `The ${RUN_LIMIT} most recent task runs, newest first, persisted in the library database.`,
      actions: refreshRunsBtn,
      body: parts,
      className: 'admin-panel--runs',
    });
  }

  function render() {
    const focusId = captureFocus(content);
    updateToolbar();
    if (state.loading && !state.tasks.length) {
      content.replaceChildren(adminLoading('Loading scheduled tasks…', 'table', 4));
      return;
    }
    if (state.error && !state.tasks.length) {
      content.replaceChildren(adminError({
        title: 'Could not load scheduled tasks',
        message: state.error,
        retry: () => load({ initial: true }),
      }));
      return;
    }
    const runningIds = runningTaskIds();
    content.replaceChildren(buildTasksPanel(runningIds), buildRunsPanel());
    restoreFocus(content, focusId);
  }

  // --- live SSE ---------------------------------------------------------------

  offJob = onAdminEvent('job:progress', (payload) => {
    if (!payload || state.disposed) return;
    const jobId = String(payload.job_id ?? payload.jobId ?? '');
    if (!jobId.startsWith('task-')) return;
    const mapped = state.triggered.get(jobId) || jobTaskId(jobId);
    if (payload.done) {
      state.activeJobs.delete(jobId);
      state.triggered.delete(jobId);
      render();
      scheduleRunsRefresh(250);
      scheduleRefresh(450);
      return;
    }
    state.activeJobs.set(jobId, { ...payload, done: false });
    if (mapped) state.triggered.set(jobId, mapped);
    render();
    scheduleRunsRefresh(350);
  });

  function dispose() {
    if (state.disposed) return;
    state.disposed = true;
    if (refreshTimer !== null) {
      clearTimeout(refreshTimer);
      refreshTimer = null;
    }
    if (runsTimer !== null) {
      clearTimeout(runsTimer);
      runsTimer = null;
    }
    offJob();
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  await load({ initial: true });
  return dispose;
}
