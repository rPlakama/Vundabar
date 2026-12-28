// Vundabar — live scan/job HUD in the app bar. Subscribes to `scan:progress`
// and `job:progress` SSE events through core/api.js, shows a compact pill
// (label + mini progress bar + percent) and an expandable details popover.
// Finished entries linger briefly (2s) then clear; the HUD hides when idle.
// Safe when #scan-hud elements are absent (no-ops). No layout-shifting toast.

import { api } from './api.js';
import { el, clampPct as clampPctBase, clearChildren, formatPct } from './components.js';

const FINISHED_PHASES = new Set(['completed', 'failed', 'cancelled']);
export const PHASE_LABEL = Object.freeze({
  queued: 'Queued',
  discovering: 'Discovering',
  probing: 'Probing',
  persisting: 'Saving',
  pruning: 'Pruning',
  completed: 'Completed',
  failed: 'Failed',
  cancelled: 'Cancelled',
});
export const STATUS_LABEL = Object.freeze({
  queued: 'Queued',
  running: 'Running',
  completed: 'Completed',
  failed: 'Failed',
  cancelled: 'Cancelled',
});
const LINGER_MS = 2000;

/** @type {Map<string, {key:string, kind:string, label:string, sub:string, pct:number|null, done:boolean}>} */
const entries = new Map();
const removalTimers = new Map();
let initialized = false;
let expanded = false;
let unsubscribers = [];
let els = { root: null, button: null, label: null, pct: null, fill: null, details: null };

function ensureEls() {
  els = {
    root: document.getElementById('scan-hud'),
    button: document.getElementById('scan-hud-button'),
    label: document.getElementById('scan-hud-label'),
    pct: document.getElementById('scan-hud-pct'),
    fill: document.getElementById('scan-hud-bar-fill'),
    details: document.getElementById('scan-hud-details'),
  };
  return els;
}

function clampPct(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return null;
  return clampPctBase(n);
}

function scanProgress(evt) {
  const total = Number(evt.files_total) || 0;
  const done = Number(evt.files_done) || 0;
  if (evt.done || FINISHED_PHASES.has(evt.phase)) return 100;
  if (total > 0) return clampPct((done / total) * 100);
  return 0;
}

function scanEntry(evt) {
  const key = `scan:${evt.library_id ?? 0}`;
  const name = evt.library_name ? String(evt.library_name) : 'Library';
  const phase = PHASE_LABEL[evt.phase] || 'Scanning';
  const done = Boolean(evt.done) || FINISHED_PHASES.has(evt.phase);
  const pct = scanProgress(evt);
  const parts = [];
  const total = Number(evt.files_total) || 0;
  const filesDone = Number(evt.files_done) || 0;
  if (total > 0) parts.push(`${filesDone}/${total} files`);
  else if (filesDone > 0) parts.push(`${filesDone} files`);
  if (Number(evt.items_created) > 0) parts.push(`${Number(evt.items_created)} new`);
  if (Number(evt.items_updated) > 0) parts.push(`${Number(evt.items_updated)} updated`);
  if (Number(evt.errors) > 0) parts.push(`${Number(evt.errors)} errors`);
  return {
    key,
    kind: 'scan',
    label: done ? `${name} scan` : `Scanning ${name}`,
    sub: parts.length ? `${phase} · ${parts.join(' · ')}` : phase,
    pct,
    done,
  };
}

function jobEntry(evt) {
  const id = evt.job_id ?? evt.id ?? `${evt.kind || 'job'}`;
  const key = `job:${id}`;
  const status = STATUS_LABEL[evt.status] || String(evt.status || 'running');
  const done = Boolean(evt.done) || FINISHED_PHASES.has(evt.status);
  const pct = done ? 100 : clampPct(evt.pct);
  let label = evt.label ? String(evt.label) : '';
  if (!label) label = evt.kind ? `${String(evt.kind)} task` : 'Background task';
  const subParts = [status];
  if (evt.message) subParts.push(String(evt.message));
  return {
    key,
    kind: 'job',
    label,
    sub: subParts.join(' · '),
    pct,
    done,
  };
}

function upsert(entry) {
  const existingTimer = removalTimers.get(entry.key);
  if (existingTimer) {
    clearTimeout(existingTimer);
    removalTimers.delete(entry.key);
  }
  if (entry.done) {
    entries.set(entry.key, { ...entry, pct: 100 });
    const timer = setTimeout(() => {
      removalTimers.delete(entry.key);
      entries.delete(entry.key);
      render();
    }, LINGER_MS);
    removalTimers.set(entry.key, timer);
  } else {
    entries.set(entry.key, entry);
  }
  render();
}

function summaryText(list) {
  return list
    .map((entry) => {
      const pct = entry.pct === null || entry.pct === undefined ? '' : ` ${formatPct(entry.pct)}`;
      const sub = entry.sub ? ` (${entry.sub})` : '';
      return `${entry.label}${pct}${sub}`;
    })
    .join('; ');
}

function renderDetails(list) {
  const { details } = els;
  if (!details) return;
  clearChildren(details);
  if (!list.length) {
    details.appendChild(el('div', { class: 'scan-hud-empty' }, 'No active scans or jobs.'));
    return;
  }
  for (const entry of list) {
    const row = el('div', { class: 'scan-hud-row' });
    row.appendChild(
      el('div', { class: 'scan-hud-row-head' },
        el('span', { class: 'scan-hud-row-name' }, entry.label),
        el('span', { class: 'scan-hud-row-pct' }, entry.pct === null || entry.pct === undefined ? '…' : formatPct(entry.pct)),
      ),
    );
    if (entry.sub) row.appendChild(el('div', { class: 'scan-hud-row-sub' }, entry.sub));
    if (entry.pct !== null && entry.pct !== undefined) {
      const clamped = clampPct(entry.pct) ?? 0;
      const bar = el('div', {
        class: 'progress',
        role: 'progressbar',
        'aria-valuemin': '0',
        'aria-valuemax': '100',
        'aria-valuenow': String(Math.round(clamped)),
        'aria-label': `${entry.label} progress`,
      });
      const fill = el('span', { class: 'progress-bar' });
      fill.style.setProperty('--vnd-progress', `${clamped}%`);
      bar.appendChild(fill);
      row.appendChild(bar);
    }
    details.appendChild(row);
  }
}

function render() {
  const { root, button, label, pct, fill, details } = ensureEls();
  if (!root || !button) return;
  const list = Array.from(entries.values());
  if (!list.length) {
    root.hidden = true;
    root.setAttribute('aria-hidden', 'true');
    expanded = false;
    button.setAttribute('aria-expanded', 'false');
    if (details) {
      details.hidden = true;
      details.setAttribute('aria-hidden', 'true');
      clearChildren(details);
    }
    return;
  }
  root.hidden = false;
  root.removeAttribute('aria-hidden');
  const active = list.filter((entry) => !entry.done);
  const lead = active[0] || list[0];
  const extra = list.length - 1;
  if (label) label.textContent = `${lead.label}${extra > 0 ? ` +${extra}` : ''}`;
  const value = lead.pct;
  if (pct) pct.textContent = value === null || value === undefined ? '…' : formatPct(value);
  if (fill) fill.style.setProperty('--vnd-progress', value === null || value === undefined ? '35%' : `${clampPct(value) ?? 0}%`);
  button.setAttribute('aria-label', `Active scans and jobs (${list.length}): ${summaryText(list)}`);
  button.setAttribute('aria-expanded', expanded ? 'true' : 'false');
  if (details) {
    details.hidden = !expanded;
    if (expanded) {
      details.removeAttribute('aria-hidden');
      renderDetails(list);
    } else {
      details.setAttribute('aria-hidden', 'true');
    }
  }
}

function closeDetails() {
  if (!expanded) return;
  expanded = false;
  const { button, details } = ensureEls();
  if (button) button.setAttribute('aria-expanded', 'false');
  if (details) {
    details.hidden = true;
    details.setAttribute('aria-hidden', 'true');
  }
}

function onPointerDown(event) {
  if (!expanded) return;
  const { root } = ensureEls();
  if (!root) return;
  if (event.target && root.contains(event.target)) return;
  closeDetails();
}

function onKeyDown(event) {
  if (!expanded) return;
  if (event.key !== 'Escape') return;
  event.preventDefault();
  event.stopPropagation();
  closeDetails();
  const { button } = ensureEls();
  if (button) {
    try {
      button.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }
}

function handleEvent(type, payload) {
  if (!payload || typeof payload !== 'object') return;
  if (type === 'scan:progress' || payload.type === 'scan_progress') {
    upsert(scanEntry(payload));
  } else if (type === 'job:progress' || payload.type === 'job_progress') {
    upsert(jobEntry(payload));
  }
}

function destroy() {
  for (const timer of removalTimers.values()) clearTimeout(timer);
  removalTimers.clear();
  entries.clear();
  for (const off of unsubscribers) {
    try {
      if (typeof off === 'function') off();
    } catch {
      /* ignore */
    }
  }
  unsubscribers = [];
  if (typeof document !== 'undefined') {
    document.removeEventListener('pointerdown', onPointerDown, true);
  }
  if (typeof window !== 'undefined') {
    window.removeEventListener('keydown', onKeyDown, true);
  }
  initialized = false;
  expanded = false;
  render();
}

/** Initialize the scan HUD (idempotent). Subscribes to live scan/job events. */
export function initScanHud() {
  ensureEls();
  if (initialized) {
    render();
    return scanHud;
  }
  initialized = true;
  const { root, button } = els;
  if (button) {
    button.addEventListener('click', () => {
      if (!entries.size) return;
      expanded = !expanded;
      render();
    });
  }
  document.addEventListener('pointerdown', onPointerDown, true);
  window.addEventListener('keydown', onKeyDown, true);
  unsubscribers.push(api.on('scan:progress', (payload) => handleEvent('scan:progress', payload)));
  unsubscribers.push(api.on('job:progress', (payload) => handleEvent('job:progress', payload)));
  if (root) {
    root.hidden = true;
  }
  render();
  return scanHud;
}

/** Convenience handle object (also accepts direct events via `onEvent`). */
export const scanHud = {
  init: initScanHud,
  onEvent: handleEvent,
  refresh: render,
  close: closeDetails,
  destroy,
};

export default scanHud;
