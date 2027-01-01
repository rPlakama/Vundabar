// Vundabar Read Extended — Translations (`/read/translations`).
//
// Three sections on one page:
//   1. Provider preferences (`#translation-prefs-form`): provider, source/target
//      language, model, endpoint, write-only API key (placeholder reflects
//      `api_key_configured`) + clear-key checkbox → PUT `/read/translations/prefs`.
//   2. Translation jobs (`#translation-jobs`, rows `[data-job-id][data-status]`):
//      create from a library work, live progress from SSE `job:progress`
//      (`job_id` prefixed `translation-`), cancel / retry, polling fallback
//      while jobs are active.
//   3. Audit table (`#translation-audit` → `tr[data-audit-id]`) of provider
//      calls (work, chapter, provider, target, chars, cached, status, time).

import {
  el,
  button,
  clampPct,
  emptyState,
  errorState,
  formatDate,
  linkButton,
  progressBar,
  renderSkeleton,
  setButtonBusy,
  showSnackbar,
} from '../../core/components.js';
import * as read from './api_read.js';
import { createTranslationRoutesEditor } from './translation_routes_ui.js';
import { createNewTranslationOpener } from './translations_dialog.js';

const STATUS_LABELS = {
  queued: 'Queued',
  running: 'Running',
  completed: 'Completed',
  failed: 'Failed',
  cancelled: 'Cancelled',
};

function statusLabel(status) {
  return STATUS_LABELS[String(status || '').toLowerCase()] || String(status || 'Unknown');
}

function jobPercent(job) {
  const total = Number(job && job.total) || 0;
  const progress = Number(job && job.progress) || 0;
  if (job && job.status === 'completed' && total <= 0) return 100;
  if (total > 0) return Math.round(clampPct((progress / total) * 100));
  return 0;
}

function setSelectValue(select, value) {
  if (!select) return;
  const next = value === undefined || value === null ? '' : String(value);
  if (next && !Array.from(select.options).some((option) => option.value === next)) {
    const option = document.createElement('option');
    option.value = next;
    option.textContent = next;
    select.appendChild(option);
  }
  select.value = next;
}

export async function mount(root, ctx) {
  let disposed = false;
  let prefs = { ...read.DEFAULT_TRANSLATION_PREFS };
  let prefsLoaded = false;
  let prefsBusy = false;
  let prefsSeq = 0;
  let jobs = [];
  let jobsLoaded = false;
  let jobsBusy = false;
  let jobsSeq = 0;
  let jobsError = '';
  let audit = [];
  let auditLoaded = false;
  let auditBusy = false;
  let auditSeq = 0;
  let auditError = '';
  let pollTimer = 0;
  let refreshTimer = 0;
  const jobActions = new Set();
  const workTitles = new Map();
  const unsubscribers = [];
  const openNewTranslationDialog = createNewTranslationOpener({
    getPrefs: () => prefs,
    isPrefsLoaded: () => prefsLoaded,
    loadPrefs,
    isDisposed: () => disposed,
    recordWorkTitles: (work) => {
      if (work && work.id !== undefined) workTitles.set(String(work.id), String(work.title || `Work #${work.id}`));
    },
    onQueued: () => {
      void loadJobs();
      void loadAudit({ silent: true });
    },
  });

  // --- page skeleton -------------------------------------------------------------
  const page = el('div', { class: 'page read-page read-translations', id: 'translations-page' });
  const header = el(
    'header',
    { class: 'page-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title' }, 'Translations'),
      el('p', { class: 'page-subtitle' }, 'Choose a translation provider, queue jobs for your Read works, and review provider activity.'),
    ),
  );
  const tabsHost = read.readExtendedTabs({ active: 'translations', navigate: (to) => ctx.navigate(to) });
  page.append(header, tabsHost);
  root.appendChild(page);
  ctx.setTitle('Translations');

  // --- preferences form ------------------------------------------------------------
  const prefsLoadError = el('div', { class: 'read-inline-error', id: 'translation-prefs-load-error', role: 'alert', hidden: true });
  const providerField = read.selectField({ id: 'tr-provider', name: 'provider', label: 'Provider', value: prefs.provider, options: read.TRANSLATION_PROVIDERS });
  const sourceField = read.selectField({ id: 'tr-source', name: 'source_language', label: 'Source language', value: prefs.source_language, options: read.LANGUAGE_OPTIONS });
  const targetField = read.selectField({ id: 'tr-target', name: 'target_language', label: 'Target language', value: prefs.target_language, options: read.LANGUAGE_OPTIONS });
  const modelField = read.textField({
    id: 'tr-model',
    name: 'model',
    label: 'Model',
    value: prefs.model,
    placeholder: 'e.g. gpt-4o-mini or llama3',
    hint: 'Provider-specific model name; optional for LibreTranslate.',
    autocomplete: 'off',
  });
  const endpointField = read.textField({
    id: 'tr-endpoint',
    name: 'endpoint',
    label: 'Endpoint URL',
    type: 'url',
    value: prefs.endpoint,
    placeholder: 'https://…',
    hint: 'Provider base URL (loopback endpoints are allowed when the operator enables private provider endpoints).',
    autocomplete: 'off',
  });
  const apiKeyField = read.textField({
    id: 'tr-api-key',
    name: 'api_key',
    label: 'API key',
    type: 'password',
    value: '',
    placeholder: 'Not set',
    hint: 'Write-only: the key is never returned by the API. Leave blank to keep the stored key.',
    autocomplete: 'off',
  });
  const clearKeyInput = el('input', { type: 'checkbox', id: 'tr-clear-key', name: 'clear_api_key' });
  const apiKeyState = el('p', { class: 'field-hint', id: 'tr-api-key-state' }, 'No API key is stored yet.');
  const clearKeyRow = el(
    'label',
    { class: 'read-check-row', htmlFor: 'tr-clear-key' },
    clearKeyInput,
    el('span', {}, 'Clear the stored API key'),
  );
  const routesEditor = createTranslationRoutesEditor({
    idPrefix: 'tr-route',
    providers: read.TRANSLATION_PROVIDERS,
    languages: read.LANGUAGE_OPTIONS,
    description: 'Override provider, endpoint, model, or API key for specific language pairs (source → target). Matching falls back from account pair → account target (*) → server pair → server target (*) → default.',
  });
  const prefsError = el('p', { class: 'read-inline-error', id: 'translation-prefs-error', role: 'alert', hidden: true });
  const prefsStatus = el('p', { class: 'field-hint', id: 'translation-prefs-status', role: 'status', 'aria-live': 'polite', hidden: true });
  const savePrefsBtn = button({ label: 'Save preferences', icon: 'check', variant: 'filled', type: 'submit', id: 'tr-save' });
  const prefsForm = el(
    'form',
    { class: 'form', id: 'translation-prefs-form', novalidate: '' },
    el(
      'div',
      { class: 'read-form-grid' },
      providerField.wrapper,
      sourceField.wrapper,
      targetField.wrapper,
      modelField.wrapper,
      endpointField.wrapper,
      apiKeyField.wrapper,
    ),
    el('div', { class: 'stack' }, clearKeyRow, apiKeyState),
    routesEditor.element,
    prefsError,
    prefsStatus,
    el('div', { class: 'read-form-actions' }, savePrefsBtn),
  );
  const prefsPanel = el(
    'section',
    { class: 'read-panel', id: 'translation-prefs' },
    el(
      'div',
      { class: 'read-panel-head' },
      el('div', {}, el('h2', { class: 'read-panel-title' }, 'Provider preferences'), el('p', { class: 'read-panel-subtitle' }, 'Defaults for new translation jobs and the reader’s Original / Translated toggle.')),
    ),
    prefsLoadError,
    prefsForm,
  );
  page.appendChild(prefsPanel);

  // --- jobs panel -------------------------------------------------------------------
  const jobsHost = el('div', { class: 'read-jobs', id: 'translation-jobs' });
  const newJobBtn = button({ label: 'New translation', icon: 'plus', variant: 'filled', id: 'translation-new', onClick: () => void openNewTranslationDialog() });
  const refreshJobsBtn = button({ label: 'Refresh', icon: 'refresh', variant: 'text', id: 'translation-refresh', onClick: () => void refreshAll() });
  const jobsPanel = el(
    'section',
    { class: 'read-panel', id: 'translation-jobs-panel' },
    el(
      'div',
      { class: 'read-panel-head' },
      el('div', {}, el('h2', { class: 'read-panel-title' }, 'Translation jobs'), el('p', { class: 'read-panel-subtitle' }, 'Live progress updates as each chapter is translated and cached.')),
      el('div', { class: 'read-form-actions' }, refreshJobsBtn, newJobBtn),
    ),
    jobsHost,
  );
  page.appendChild(jobsPanel);

  // --- audit panel --------------------------------------------------------------------
  const auditErrorEl = el('div', { class: 'read-inline-error', id: 'translation-audit-error', role: 'alert', hidden: true });
  const auditBody = el('tbody', { id: 'translation-audit-body' });
  const auditTable = el(
    'table',
    { class: 'data-table', id: 'translation-audit' },
    el(
      'thead',
      {},
      el(
        'tr',
        {},
        el('th', { scope: 'col' }, 'Work'),
        el('th', { scope: 'col' }, 'Chapter'),
        el('th', { scope: 'col' }, 'Provider'),
        el('th', { scope: 'col' }, 'Target'),
        el('th', { scope: 'col' }, 'Characters'),
        el('th', { scope: 'col' }, 'Cached'),
        el('th', { scope: 'col' }, 'Status'),
        el('th', { scope: 'col' }, 'Time'),
      ),
    ),
    auditBody,
  );
  const auditPanel = el(
    'section',
    { class: 'read-panel', id: 'translation-audit-panel' },
    el(
      'div',
      { class: 'read-panel-head' },
      el('div', {}, el('h2', { class: 'read-panel-title' }, 'Audit log'), el('p', { class: 'read-panel-subtitle' }, 'Every provider call, including cache hits and misses.')),
    ),
    auditErrorEl,
    el('div', { class: 'table-wrap read-audit-wrap' }, auditTable),
  );
  page.appendChild(auditPanel);

  // --- preferences logic ---------------------------------------------------------------
  function applyPrefsToForm(next) {
    prefs = { ...read.DEFAULT_TRANSLATION_PREFS, ...(next || {}) };
    setSelectValue(providerField.select, prefs.provider);
    setSelectValue(sourceField.select, prefs.source_language);
    setSelectValue(targetField.select, prefs.target_language);
    modelField.input.value = prefs.model || '';
    endpointField.input.value = prefs.endpoint || '';
    apiKeyField.input.value = '';
    clearKeyInput.checked = false;
    routesEditor.setRoutes(prefs.language_routes || []);
    if (prefs.api_key_configured) {
      apiKeyField.input.placeholder = '•••• (configured)';
      apiKeyState.textContent = 'An API key is stored for this account. Leave the field blank to keep it.';
    } else {
      apiKeyField.input.placeholder = 'Not set';
      apiKeyState.textContent = 'No API key is stored yet.';
    }
  }

  async function loadPrefs() {
    const token = ++prefsSeq;
    prefsLoadError.hidden = true;
    prefsLoadError.textContent = '';
    prefsForm.setAttribute('aria-busy', 'true');
    try {
      const result = await read.getTranslationPrefs();
      if (disposed || token !== prefsSeq) return;
      prefsLoaded = true;
      applyPrefsToForm(result);
      prefsForm.setAttribute('aria-busy', 'false');
    } catch (err) {
      if (disposed || token !== prefsSeq) return;
      prefsForm.setAttribute('aria-busy', 'false');
      prefsLoadError.hidden = false;
      prefsLoadError.replaceChildren(
        el('span', { class: 'read-inline-error-text' }, read.errorMessage(err, 'Could not load translation preferences.')),
        button({ label: 'Retry', icon: 'refresh', variant: 'tonal', onClick: () => void loadPrefs() }),
      );
    }
  }

  async function savePrefs(event) {
    if (event) event.preventDefault();
    if (prefsBusy) return;
    prefsError.hidden = true;
    prefsStatus.hidden = true;
    const source = sourceField.select.value.trim();
    const target = targetField.select.value.trim();
    if (!source || !target) {
      prefsError.textContent = 'Choose both a source and a target language.';
      prefsError.hidden = false;
      return;
    }
    const routesCheck = routesEditor.validate();
    if (!routesCheck.ok) {
      prefsError.textContent = routesCheck.error;
      prefsError.hidden = false;
      if (routesCheck.focus) routesCheck.focus.focus();
      return;
    }
    const patch = {
      provider: providerField.select.value || prefs.provider,
      source_language: source,
      target_language: target,
      model: modelField.input.value.trim(),
      endpoint: endpointField.input.value.trim(),
      language_routes: routesCheck.routes,
    };
    const apiKey = apiKeyField.input.value.trim();
    if (apiKey) patch.api_key = apiKey;
    if (clearKeyInput.checked) patch.clear_api_key = true;
    prefsBusy = true;
    setButtonBusy(savePrefsBtn, true, 'Saving…');
    try {
      const saved = await read.saveTranslationPrefs(patch);
      if (disposed) return;
      applyPrefsToForm(saved || { ...prefs, ...patch, api_key_configured: patch.api_key ? true : clearKeyInput.checked ? false : prefs.api_key_configured });
      prefsLoaded = true;
      prefsStatus.textContent = 'Preferences saved. New jobs will use these defaults.';
      prefsStatus.hidden = false;
      showSnackbar('Translation preferences saved.', { variant: 'success' });
    } catch (err) {
      if (disposed) return;
      prefsError.textContent = read.errorMessage(err, 'Could not save translation preferences.');
      prefsError.hidden = false;
      showSnackbar(read.errorMessage(err, 'Could not save translation preferences.'), { variant: 'error' });
    } finally {
      prefsBusy = false;
      if (!disposed) setButtonBusy(savePrefsBtn, false);
    }
  }
  prefsForm.addEventListener('submit', savePrefs);

  // --- jobs logic ------------------------------------------------------------------------
  function ensureTitles(list) {
    for (const job of list || []) {
      if (job && job.work_id !== undefined && job.work_title) workTitles.set(String(job.work_id), String(job.work_title));
    }
  }

  function paintJobRow(card, job) {
    if (!card || !job) return;
    const status = String(job.status || 'queued');
    card.dataset.status = status;
    const badge = card.querySelector('.read-status-pill');
    if (badge) {
      badge.dataset.status = status;
      badge.textContent = statusLabel(status);
    }
    const pct = jobPercent(job);
    const bar = card.querySelector('.read-progress');
    const fill = card.querySelector('.read-progress-fill');
    if (bar && fill) {
      const showBar = status === 'queued' || status === 'running' || status === 'completed';
      bar.hidden = !showBar;
      bar.classList.toggle('read-progress--indeterminate', (status === 'queued' || status === 'running') && pct <= 0);
      fill.style.setProperty('--vnd-progress', `${pct}%`);
      bar.setAttribute('aria-valuenow', String(pct));
    }
    const errorEl = card.querySelector('.read-job-error');
    if (errorEl) {
      if (job.error) {
        errorEl.textContent = job.error;
        errorEl.hidden = false;
      } else {
        errorEl.hidden = true;
      }
    }
  }

  function renderJobCard(job) {
    const id = String(job.id);
    const status = String(job.status || 'queued');
    const workId = job.work_id;
    const title = job.work_title || workTitles.get(String(workId)) || `Work #${workId}`;
    const chapter = job.chapter_idx === null || job.chapter_idx === undefined ? 'All chapters' : `Ch. ${Number(job.chapter_idx) + 1}`;
    const pct = jobPercent(job);
    const card = el('article', {
      class: 'read-job',
      dataset: { jobId: id, status },
      'aria-label': `Translation job for ${title}`,
    });
    const top = el('div', { class: 'read-job-top' });
    top.appendChild(el('span', { class: 'read-job-title' }, el('a', { class: 'read-list-row-title', href: read.workRoute(workId) }, title)));
    top.appendChild(el('span', { class: 'read-status-pill', dataset: { status } }, statusLabel(status)));
    card.appendChild(top);
    card.appendChild(
      el(
        'p',
        { class: 'read-job-meta' },
        el('span', {}, chapter),
        el('span', {}, `${job.source_language || '?'} → ${job.target_language || '?'}`),
        el('span', {}, read.providerLabel(job.provider)),
        el('span', {}, `Updated ${formatDate(job.updated_at || job.created_at)}`),
        Number(job.total) > 0 ? el('span', {}, `${Number(job.progress) || 0} / ${Number(job.total)} segments`) : null,
      ),
    );
    const showBar = status === 'queued' || status === 'running' || status === 'completed';
    const isIndeterminate = (status === 'queued' || status === 'running') && pct <= 0;
    const bar = progressBar(pct, {
      label: `Progress for ${title}`,
      barClass: `read-progress${isIndeterminate ? ' read-progress--indeterminate' : ''}`,
      fillClass: 'read-progress-fill',
    });
    bar.hidden = !showBar;
    card.appendChild(bar);
    const errorEl = el('p', { class: 'read-job-error', hidden: !job.error }, job.error || '');
    card.appendChild(errorEl);

    const actions = el('div', { class: 'read-job-actions' });
    if (status === 'queued' || status === 'running') {
      const cancelBtn = button({
        label: 'Cancel',
        icon: 'close',
        variant: 'outlined',
        className: 'read-job-cancel',
        onClick: () => void actOnJob(job, 'cancel', cancelBtn),
      });
      cancelBtn.disabled = jobActions.has(`cancel:${id}`);
      actions.appendChild(cancelBtn);
    } else if (status === 'failed' || status === 'cancelled') {
      const retryBtn = button({
        label: 'Retry',
        icon: 'refresh',
        variant: 'tonal',
        className: 'read-job-retry',
        onClick: () => void actOnJob(job, 'retry', retryBtn),
      });
      retryBtn.disabled = jobActions.has(`retry:${id}`);
      actions.appendChild(retryBtn);
    }
    if (status === 'completed') {
      actions.appendChild(linkButton({ href: read.openRoute(workId), label: 'Read', icon: 'read', variant: 'tonal' }));
    }
    if (actions.childElementCount) card.appendChild(actions);
    return card;
  }

  function renderJobs() {
    jobsHost.setAttribute('aria-busy', 'false');
    jobsHost.textContent = '';
    if (jobsError && !jobs.length) {
      jobsHost.appendChild(
        errorState({
          title: 'Could not load translation jobs',
          message: jobsError,
          retry: () => {
            void loadJobs();
          },
        }),
      );
      return;
    }
    if (!jobs.length) {
      jobsHost.appendChild(
        emptyState({
          icon: 'translate',
          title: 'No translation jobs yet',
          message: 'Queue a translation for any Read work — Vundabar translates chapter by chapter and caches the result for the reader.',
          actionLabel: 'New translation',
          onAction: () => void openNewTranslationDialog(),
        }),
      );
      return;
    }
    for (const job of jobs) jobsHost.appendChild(renderJobCard(job));
  }

  function schedulePoll() {
    if (pollTimer) {
      clearTimeout(pollTimer);
      pollTimer = 0;
    }
    if (disposed) return;
    const active = jobs.some((job) => job && (job.status === 'queued' || job.status === 'running'));
    if (!active) return;
    pollTimer = setTimeout(() => {
      pollTimer = 0;
      if (!disposed) void loadJobs({ silent: true });
    }, 2500);
  }

  async function loadJobs({ silent = false } = {}) {
    const token = ++jobsSeq;
    jobsBusy = true;
    if (!silent && !jobsLoaded) {
      jobsHost.setAttribute('aria-busy', 'true');
      jobsHost.replaceChildren(renderSkeleton({ kind: 'table', count: 3 }));
    }
    try {
      const result = await read.listTranslationJobs();
      if (disposed || token !== jobsSeq) return;
      jobs = Array.isArray(result) ? result : [];
      ensureTitles(jobs);
      jobsLoaded = true;
      jobsError = '';
      jobsBusy = false;
      renderJobs();
      schedulePoll();
    } catch (err) {
      if (disposed || token !== jobsSeq) return;
      jobsBusy = false;
      jobsError = read.errorMessage(err, 'Could not load translation jobs.');
      if (silent && jobs.length) {
        showSnackbar(jobsError, { variant: 'error' });
      } else {
        renderJobs();
      }
      schedulePoll();
    }
  }

  async function actOnJob(job, action, btn) {
    const id = String(job.id);
    const key = `${action}:${id}`;
    if (jobActions.has(key)) return;
    jobActions.add(key);
    setButtonBusy(btn, true, action === 'cancel' ? 'Cancelling…' : 'Retrying…');
    try {
      if (action === 'cancel') await read.cancelTranslationJob(id);
      else await read.retryTranslationJob(id);
      showSnackbar(action === 'cancel' ? 'Translation job cancelled.' : 'Translation job re-queued.', { variant: 'success' });
      await loadJobs();
      void loadAudit({ silent: true });
    } catch (err) {
      showSnackbar(read.errorMessage(err, action === 'cancel' ? 'Could not cancel this job.' : 'Could not retry this job.'), { variant: 'error' });
      jobActions.delete(key);
      if (!disposed) setButtonBusy(btn, false);
    }
  }

  function scheduleJobsRefresh(delay = 250) {
    if (refreshTimer) clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => {
      refreshTimer = 0;
      if (!disposed) {
        void loadJobs({ silent: true });
        void loadAudit({ silent: true });
      }
    }, delay);
  }

  function onJobProgress(event) {
    if (disposed || !event || typeof event !== 'object') return;
    const jobId = String(event.job_id || '');
    if (!jobId.startsWith('translation-')) return;
    // DTO id and SSE job_id are both `translation-<uuid>`; tolerate a bare uuid too.
    const shortId = jobId.slice('translation-'.length);
    const job = jobs.find((item) => String(item.id) === jobId) || jobs.find((item) => String(item.id) === shortId);
    const terminal = event.done || ['completed', 'failed', 'cancelled'].includes(String(event.status || ''));
    if (!job) {
      scheduleJobsRefresh(200);
      return;
    }
    if (event.status) job.status = String(event.status);
    if (event.message) job.error = String(event.message);
    // SSE `pct` is an integer 0..100 (JobProgressDto.pct: Option<u32>).
    if (Number.isFinite(Number(event.pct)) && job.total > 0) {
      const raw = clampPct(event.pct);
      job.progress = Math.max(0, Math.min(job.total, Math.round((raw / 100) * job.total)));
    }
    let card = null;
    for (const node of jobsHost.querySelectorAll('[data-job-id]')) {
      if (node.dataset.jobId === String(job.id)) {
        card = node;
        break;
      }
    }
    if (card) paintJobRow(card, job);
    if (terminal) scheduleJobsRefresh(250);
  }

  // --- audit logic -------------------------------------------------------------------------
  function renderAudit() {
    auditBody.textContent = '';
    if (auditBusy && !auditLoaded) {
      auditBody.appendChild(el('tr', {}, el('td', { colspan: '8', class: 'read-audit-empty' }, 'Loading translation activity…')));
      return;
    }
    if (auditError && !audit.length) {
      auditBody.appendChild(
        el(
          'tr',
          {},
          el(
            'td',
            { colspan: '8', class: 'read-audit-empty' },
            el('span', {}, auditError),
            ' ',
            button({ label: 'Retry', icon: 'refresh', variant: 'tonal', onClick: () => void loadAudit() }),
          ),
        ),
      );
      return;
    }
    if (!audit.length) {
      auditBody.appendChild(el('tr', {}, el('td', { colspan: '8', class: 'read-audit-empty' }, 'No translation activity yet. Provider calls and cache hits will appear here.')));
      return;
    }
    const sorted = [...audit].sort((a, b) => (Number(b.created_at) || 0) - (Number(a.created_at) || 0));
    for (const entry of sorted) {
      const workId = entry.work_id;
      const title = workTitles.get(String(workId)) || (workId === null || workId === undefined ? '—' : `Work #${workId}`);
      const workCell = workId === null || workId === undefined
        ? el('span', {}, title)
        : el('a', { class: 'read-list-row-title', href: read.workRoute(workId) }, title);
      const chapter = entry.chapter_idx === null || entry.chapter_idx === undefined ? 'All' : `Ch. ${Number(entry.chapter_idx) + 1}`;
      const row = el(
        'tr',
        { dataset: { auditId: String(entry.id) } },
        el('td', {}, workCell),
        el('td', {}, chapter),
        el('td', {}, read.providerLabel(entry.provider)),
        el('td', {}, String(entry.target_language || '—')),
        el('td', {}, String(Number(entry.chars) || 0)),
        el('td', {}, entry.cached ? 'Cached' : 'Live'),
        el('td', {}, el('span', { class: 'read-status-pill', dataset: { status: String(entry.status || '') } }, statusLabel(entry.status))),
        el('td', {}, formatDate(entry.created_at)),
      );
      auditBody.appendChild(row);
    }
  }

  async function loadAudit({ silent = false } = {}) {
    const token = ++auditSeq;
    auditBusy = true;
    auditError = '';
    auditErrorEl.hidden = true;
    if (!silent && !auditLoaded) renderAudit();
    try {
      const result = await read.listTranslationAudit();
      if (disposed || token !== auditSeq) return;
      audit = Array.isArray(result) ? result : [];
      auditLoaded = true;
      auditBusy = false;
      auditError = '';
      renderAudit();
    } catch (err) {
      if (disposed || token !== auditSeq) return;
      auditBusy = false;
      auditError = read.errorMessage(err, 'Could not load the translation audit log.');
      if (silent && audit.length) {
        showSnackbar(auditError, { variant: 'error' });
      } else {
        auditErrorEl.textContent = auditError;
        auditErrorEl.hidden = false;
        renderAudit();
      }
    }
  }

  async function refreshAll() {
    await Promise.all([loadJobs({ silent: jobsLoaded }), loadAudit({ silent: auditLoaded })]);
    if (!disposed) showSnackbar('Translations refreshed.', { variant: 'info', timeout: 1800 });
  }

  // --- events / cleanup ---------------------------------------------------------------------
  try {
    const events = ctx.api || null;
    if (events && typeof events.on === 'function') {
      const offJob = events.on('job:progress', onJobProgress);
      if (typeof offJob === 'function') unsubscribers.push(offJob);
    }
  } catch {
    /* polling fallback still works */
  }

  applyPrefsToForm(prefs);
  renderAudit();
  renderJobs();
  await Promise.all([loadPrefs(), loadJobs(), loadAudit()]);

  ctx.onDispose(() => {
    disposed = true;
    prefsSeq += 1;
    jobsSeq += 1;
    auditSeq += 1;
    if (pollTimer) clearTimeout(pollTimer);
    if (refreshTimer) clearTimeout(refreshTimer);
    for (const off of unsubscribers) {
      try {
        if (typeof off === 'function') off();
      } catch {
        /* ignore */
      }
    }
    unsubscribers.length = 0;
  });
}

export default { mount };
