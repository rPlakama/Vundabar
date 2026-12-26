// Admin · Auto-Library-Scan card + per-library Auto-scan toggle.
// Backed by the unified scheduled_tasks (`kind = 'library_scan'`) API and
// library options (`options.auto_scan`).

import { el, showSnackbar } from '../core/components.js';
import {
  listTasks, updateTask, updateLibraryOptions, errorMessage, onAdminEvent,
} from './api_admin.js';
import {
  adminButton, adminField, badge, panel, setBtnBusy,
  fmtDateTime, fmtInterval, jobStatusLabel, jobStatusTone, alertRegion, setAlert,
} from './admin_shell.js';

const CADENCES = [
  { id: 'daily', label: 'Once a day' },
  { id: 'weekly', label: 'Once a week' },
  { id: 'biweekly', label: 'Biweekly' },
];

const DAYS = [
  { value: 1, short: 'Mon', label: 'Monday' },
  { value: 2, short: 'Tue', label: 'Tuesday' },
  { value: 3, short: 'Wed', label: 'Wednesday' },
  { value: 4, short: 'Thu', label: 'Thursday' },
  { value: 5, short: 'Fri', label: 'Friday' },
  { value: 6, short: 'Sat', label: 'Saturday' },
  { value: 7, short: 'Sun', label: 'Sunday' },
];

const MINUTE_OPTIONS = [0, 15, 30, 45];

function pad2(n) {
  return String(Math.max(0, Number(n) || 0)).padStart(2, '0');
}

function dayEntry(dayOfWeek) {
  return DAYS.find((d) => d.value === Number(dayOfWeek)) || DAYS[6];
}

/** Human-readable schedule label for both Auto-Scan and Scheduled Tasks. */
export function formatTaskSchedule(task) {
  if (!task || typeof task !== 'object') return '—';
  const mode = String(task.schedule_mode || 'interval');
  const hhmm = `${pad2(task.hour)}:${pad2(task.minute)}`;
  const startup = task.run_on_startup ? ' + startup' : '';
  if (mode === 'daily') return `Daily · ${hhmm}${startup}`;
  if (mode === 'weekly') return `Weekly · ${dayEntry(task.day_of_week).short} ${hhmm}${startup}`;
  if (mode === 'biweekly') return `Biweekly · ${dayEntry(task.day_of_week).short} ${hhmm}${startup}`;
  return `${fmtInterval(task.interval_secs)}${startup}`;
}

/** Per-library Auto-scan opt-out toggle for the Libraries table. */
export function createAutoScanToggle(lib, { isDisposed = () => false } = {}) {
  const key = String(lib.id);
  const name = lib.name || `Library ${key}`;
  const opts = lib.options && typeof lib.options === 'object' ? lib.options : {};
  const input = el('input', {
    type: 'checkbox',
    id: `library-autoscan-${key}`,
    class: 'admin-check--bare',
    'aria-label': `Include ${name} in automatic library scans`,
  });
  input.checked = opts.auto_scan !== false;
  input.addEventListener('change', async () => {
    const next = Boolean(input.checked);
    input.disabled = true;
    try {
      const updated = await updateLibraryOptions(lib.id, { auto_scan: next });
      if (isDisposed()) return;
      lib.options = (updated && updated.options) || { ...(lib.options || {}), auto_scan: next };
      showSnackbar(`Auto-scan ${next ? 'enabled' : 'disabled'} for ${name}.`, { variant: 'success' });
    } catch (err) {
      if (isDisposed()) return;
      input.checked = !next;
      showSnackbar(errorMessage(err, `Could not update auto-scan for ${name}.`), { variant: 'error' });
    } finally {
      if (!isDisposed()) input.disabled = false;
    }
  });
  return el('label', { class: 'admin-inline-check', htmlFor: `library-autoscan-${key}` },
    input,
    el('span', {}, 'Auto-scan'));
}

/** Auto-Library-Scan configuration card mounted in Admin → Libraries & Scans. */
export function createAutoScanCard({ isDisposed = () => false } = {}) {
  const state = {
    task: null,
    loading: true,
    saving: false,
    error: '',
    draft: {
      enabled: false,
      schedule_mode: 'daily',
      day_of_week: 7,
      hour: 3,
      minute: 0,
      run_on_startup: false,
    },
  };

  const host = el('div', { class: 'admin-auto-scan-host', id: 'admin-auto-scan' });
  const alertNode = alertRegion('admin-auto-scan-error');
  let offJob = () => {};

  function syncDraftFromTask(task) {
    const mode = ['daily', 'weekly', 'biweekly'].includes(task.schedule_mode)
      ? task.schedule_mode
      : 'daily';
    state.draft = {
      enabled: Boolean(task.enabled),
      schedule_mode: mode,
      day_of_week: Number(task.day_of_week) || 7,
      hour: Number.isInteger(Number(task.hour)) ? Number(task.hour) : 3,
      minute: Number.isInteger(Number(task.minute)) ? Number(task.minute) : 0,
      run_on_startup: Boolean(task.run_on_startup),
    };
  }

  function isDirty() {
    const t = state.task;
    if (!t) return false;
    return Boolean(t.enabled) !== state.draft.enabled
      || String(t.schedule_mode || 'interval') !== state.draft.schedule_mode
      || Number(t.day_of_week || 7) !== state.draft.day_of_week
      || Number(t.hour ?? 3) !== state.draft.hour
      || Number(t.minute ?? 0) !== state.draft.minute
      || Boolean(t.run_on_startup) !== state.draft.run_on_startup;
  }

  function summarySentence() {
    const d = state.draft;
    const hhmm = `${pad2(d.hour)}:${pad2(d.minute)}`;
    const startupNote = d.run_on_startup ? ' Also runs shortly after server startup.' : '';
    if (!d.enabled) {
      return 'Automatic scanning is off. You can still run scans manually anytime.';
    }
    if (d.schedule_mode === 'daily') {
      return `Runs daily at ${hhmm} (server time).${startupNote}`;
    }
    const dayName = dayEntry(d.day_of_week).label;
    if (d.schedule_mode === 'weekly') {
      return `Runs weekly on ${dayName} at ${hhmm} (server time).${startupNote}`;
    }
    return `Runs every two weeks on ${dayName} at ${hhmm} (server time).${startupNote}`;
  }

  async function load() {
    if (isDisposed()) return;
    state.loading = !state.task;
    render();
    try {
      const tasks = await listTasks();
      if (isDisposed()) return;
      const scanTask = Array.isArray(tasks)
        ? tasks.find((t) => t && t.kind === 'library_scan')
        : null;
      state.task = scanTask || null;
      if (scanTask) syncDraftFromTask(scanTask);
      state.error = '';
    } catch (err) {
      if (isDisposed()) return;
      state.error = errorMessage(err, 'Could not load auto-scan schedule.');
    } finally {
      state.loading = false;
      if (!isDisposed()) render();
    }
  }

  async function save() {
    if (state.saving || !state.task || isDisposed()) return;
    state.saving = true;
    setAlert(alertNode, '');
    render();
    try {
      const updated = await updateTask(state.task.id, {
        enabled: state.draft.enabled,
        schedule_mode: state.draft.schedule_mode,
        day_of_week: state.draft.day_of_week,
        hour: state.draft.hour,
        minute: state.draft.minute,
        run_on_startup: state.draft.run_on_startup,
      });
      if (isDisposed()) return;
      state.task = updated || state.task;
      if (state.task) syncDraftFromTask(state.task);
      showSnackbar(
        state.draft.enabled ? 'Auto-Library-Scan schedule saved.' : 'Auto-Library-Scan turned off.',
        { variant: 'success' },
      );
    } catch (err) {
      if (isDisposed()) return;
      const msg = errorMessage(err, 'Could not save auto-scan schedule.');
      setAlert(alertNode, msg);
      showSnackbar(msg, { variant: 'error' });
    } finally {
      state.saving = false;
      if (!isDisposed()) render();
    }
  }

  function render() {
    if (state.loading && !state.task) {
      host.replaceChildren();
      return;
    }
    if (!state.task) {
      host.replaceChildren();
      return;
    }

    const t = state.task;
    const d = state.draft;
    const dirty = isDirty();
    const showDay = d.schedule_mode === 'weekly' || d.schedule_mode === 'biweekly';

    const enabledInput = el('input', {
      type: 'checkbox',
      id: 'auto-scan-enabled',
      name: 'auto_scan_enabled',
    });
    enabledInput.checked = d.enabled;
    enabledInput.disabled = state.saving;
    enabledInput.addEventListener('change', () => {
      state.draft.enabled = Boolean(enabledInput.checked);
      render();
    });

    const cadenceGroup = el('div', {
      class: 'admin-cadence-group',
      role: 'radiogroup',
      'aria-label': 'Auto-scan frequency',
    }, ...CADENCES.map((c) => {
      const selected = d.schedule_mode === c.id;
      return el('button', {
        type: 'button',
        role: 'radio',
        'aria-checked': selected ? 'true' : 'false',
        class: `admin-cadence-chip${selected ? ' is-selected' : ''}`,
        disabled: state.saving || !d.enabled,
        onClick: () => {
          state.draft.schedule_mode = c.id;
          render();
        },
      }, c.label);
    }));

    const daySelect = el('select', {
      class: 'admin-input admin-select',
      id: 'auto-scan-day',
      disabled: state.saving || !d.enabled,
    }, ...DAYS.map((day) => el('option', { value: String(day.value) }, day.label)));
    daySelect.value = String(d.day_of_week);
    daySelect.addEventListener('change', () => {
      state.draft.day_of_week = Number(daySelect.value) || 7;
      render();
    });

    const hourSelect = el('select', {
      class: 'admin-input admin-select admin-tabular',
      id: 'auto-scan-hour',
      'aria-label': 'Hour',
      disabled: state.saving || !d.enabled,
    }, ...Array.from({ length: 24 }, (_, h) => el('option', { value: String(h) }, pad2(h))));
    hourSelect.value = String(d.hour);
    hourSelect.addEventListener('change', () => {
      state.draft.hour = Number(hourSelect.value) || 0;
      render();
    });

    const minuteChoices = MINUTE_OPTIONS.includes(d.minute)
      ? MINUTE_OPTIONS
      : [...MINUTE_OPTIONS, d.minute].sort((a, b) => a - b);
    const minuteSelect = el('select', {
      class: 'admin-input admin-select admin-tabular',
      id: 'auto-scan-minute',
      'aria-label': 'Minute',
      disabled: state.saving || !d.enabled,
    }, ...minuteChoices.map((m) => el('option', { value: String(m) }, pad2(m))));
    minuteSelect.value = String(d.minute);
    minuteSelect.addEventListener('change', () => {
      state.draft.minute = Number(minuteSelect.value) || 0;
      render();
    });

    const startupInput = el('input', {
      type: 'checkbox',
      id: 'auto-scan-startup',
      name: 'auto_scan_startup',
    });
    startupInput.checked = d.run_on_startup;
    startupInput.disabled = state.saving || !d.enabled;
    startupInput.addEventListener('change', () => {
      state.draft.run_on_startup = Boolean(startupInput.checked);
      render();
    });

    const saveBtn = adminButton({
      id: 'auto-scan-save',
      label: 'Save schedule',
      iconName: 'check',
      variant: 'filled',
      disabled: state.saving || !dirty,
      onClick: () => { void save(); },
    });
    if (state.saving) setBtnBusy(saveBtn, true, 'Saving…');

    const statusBadge = badge(t.enabled ? 'Active' : 'Off', t.enabled ? 'success' : 'neutral');
    const tzLabel = t.server_timezone || 'Server local time';
    const nextRunText = t.enabled && t.next_run_at ? fmtDateTime(t.next_run_at) : (t.enabled ? 'Pending' : 'Paused');
    const lastRunNode = t.last_run_at
      ? el('span', { class: 'admin-auto-scan-last' },
        fmtDateTime(t.last_run_at),
        t.last_status ? badge(jobStatusLabel(t.last_status), jobStatusTone(t.last_status)) : null)
      : el('span', { class: 'muted' }, 'Never');

    const body = el('div', { class: 'admin-auto-scan-body' },
      alertNode,
      el('label', { class: 'admin-check-row', htmlFor: 'auto-scan-enabled' },
        enabledInput,
        el('span', { class: 'admin-check-text' },
          el('span', { class: 'admin-check-title' }, 'Enable automatic library scanning'),
          el('span', { class: 'admin-check-hint muted' },
            'Scans all opted-in Watch and Read libraries automatically. Toggle Auto-scan per library below to opt out.'))),
      el('div', { class: `admin-auto-scan-controls${d.enabled ? '' : ' is-disabled'}` },
        el('div', { class: 'admin-auto-scan-row' },
          el('div', { class: 'admin-field' },
            el('span', { class: 'admin-label' }, 'Frequency'),
            cadenceGroup),
          showDay ? adminField({ id: 'auto-scan-day', label: 'Day of week', control: daySelect }) : null,
          adminField({
            id: 'auto-scan-hour',
            label: 'Time',
            control: el('div', { class: 'admin-time-pair' }, hourSelect, el('span', { class: 'muted' }, ':'), minuteSelect),
            hint: `Server time: ${tzLabel}`,
          })),
        el('label', { class: 'admin-check-row', htmlFor: 'auto-scan-startup' },
          startupInput,
          el('span', { class: 'admin-check-text' },
            el('span', { class: 'admin-check-title' }, 'Also scan on server startup'),
            el('span', { class: 'admin-check-hint muted' }, 'Runs one automatic scan shortly after the server starts.')))),
      el('div', { class: 'admin-auto-scan-footer' },
        el('div', { class: 'admin-auto-scan-meta' },
          el('p', { class: 'admin-auto-scan-summary' }, summarySentence()),
          el('div', { class: 'admin-auto-scan-times muted' },
            el('span', {}, 'Next run: ', el('strong', { class: 'admin-strong' }, nextRunText)),
            el('span', {}, 'Last run: ', lastRunNode))),
        saveBtn));

    host.replaceChildren(panel({
      title: 'Auto-Library-Scan',
      description: 'Schedule unattended scans on a server-local wall-clock cadence.',
      actions: statusBadge,
      body,
      className: 'admin-panel--auto-scan',
    }));
  }

  offJob = onAdminEvent('job:progress', (payload) => {
    if (!payload || isDisposed()) return;
    if (payload.kind === 'library_scan' && payload.done && !isDirty()) {
      void load();
    }
  });

  void load();

  return {
    node: host,
    refresh: load,
    dispose: () => { offJob(); },
  };
}
