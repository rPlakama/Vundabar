// Shared Admin Dashboard UI + formatting helpers (extracted from admin_shell.js
// to keep every file well under the 800-LOC cap). Re-exported by admin_shell.js.

import { clampPct, LIBRARY_KIND_LABELS, libraryKindLabel } from '../core/api_helpers.js';
import {
  button,
  el,
  errorState,
  icon,
  progressBar as coreProgressBar,
  renderSkeleton,
  setButtonBusy,
} from '../core/components.js';
import { PHASE_LABEL, STATUS_LABEL } from '../core/scan_hud.js';

export const SPACE_LABELS = Object.freeze({ watch: 'Watch', read: 'Read', listen: 'Listen' });
export const KIND_LABELS = LIBRARY_KIND_LABELS;
export const WATCH_KINDS = Object.freeze(['films', 'series', 'anime']);
export const READ_KINDS = Object.freeze(['manga', 'novels', 'books']);
export const LISTEN_KINDS = Object.freeze(['music']);

export function kindsForSpace(space) {
  if (space === 'read') return READ_KINDS;
  if (space === 'listen') return LISTEN_KINDS;
  return WATCH_KINDS;
}

export function spaceTone(space) {
  if (space === 'read') return 'read';
  if (space === 'listen') return 'listen';
  return 'watch';
}

export function kindLabel(kind) {
  return libraryKindLabel(kind, kind ? String(kind) : '—');
}

export function spaceLabel(space) {
  return SPACE_LABELS[space] || (space ? String(space) : '—');
}

export const SCAN_PHASE_LABELS = PHASE_LABEL;

export function scanPhaseLabel(phase) {
  return SCAN_PHASE_LABELS[phase] || (phase ? String(phase) : 'Queued');
}

export function scanPhaseTone(phase) {
  switch (phase) {
    case 'completed':
      return 'success';
    case 'failed':
      return 'error';
    case 'cancelled':
      return 'neutral';
    default:
      return 'primary';
  }
}

export const JOB_STATUS_LABELS = Object.freeze({
  idle: 'Idle',
  ...STATUS_LABEL,
});

export function jobStatusLabel(status) {
  return JOB_STATUS_LABELS[status] || (status ? String(status) : 'Unknown');
}

export function jobStatusTone(status) {
  switch (status) {
    case 'completed':
      return 'success';
    case 'failed':
      return 'error';
    case 'running':
      return 'primary';
    default:
      return 'neutral';
  }
}

/** `<button class="btn btn--VARIANT admin-action-btn">` with icon/label + data-action. */
export function adminButton({
  label = '',
  iconName = '',
  action = '',
  variant = 'tonal',
  onClick,
  disabled = false,
  title = '',
  ariaLabel = '',
  id = '',
  dataset = {},
  className = '',
  pressed = null,
  type = 'button',
} = {}) {
  return button({
    label,
    icon: iconName,
    variant,
    onClick,
    type,
    ariaLabel: ariaLabel || (!label && iconName ? title || action || iconName : undefined),
    disabled,
    id,
    className: ['admin-action-btn', className].filter(Boolean).join(' '),
    title,
    action,
    dataset,
    pressed,
  });
}

/** Toggle a busy state on an `adminButton` via `core/dom.js` `setButtonBusy`. */
export function setBtnBusy(btn, busy, busyLabel = 'Working…') {
  setButtonBusy(btn, busy, busyLabel);
}

/** Toggle `disabled` + `aria-busy` consistently on an action/toolbar button. */
export function setBusyAttr(btn, busy, { disabled = busy } = {}) {
  if (!btn) return;
  btn.disabled = Boolean(disabled);
  if (busy) btn.setAttribute('aria-busy', 'true');
  else btn.removeAttribute('aria-busy');
}

/** Display a form validation error, mark `node` invalid, and focus it. Returns `null`. */
export function formFail(alertNode, message, node) {
  setAlert(alertNode, message);
  if (node) {
    if (typeof node.setAttribute === 'function') node.setAttribute('aria-invalid', 'true');
    if (typeof node.focus === 'function') node.focus();
  }
  return null;
}

/** Inline error banner with a retry button (used inside admin panels/tables). */
export function inlineError(message, { label = 'Retry', onRetry, className = '' } = {}) {
  return el(
    'div',
    { class: `admin-inline-error${className ? ` ${className}` : ''}` },
    el('p', { class: 'admin-inline-error-text', role: 'alert' }, message),
    typeof onRetry === 'function'
      ? adminButton({ label, iconName: 'refresh', variant: 'outlined', onClick: onRetry })
      : null,
  );
}

/** Coalesced timeout scheduler for debounced/throttled admin refreshes. */
export function createRefresher(fn, { defaultDelay = 400, isDisposed = () => false } = {}) {
  let timer = null;
  return {
    schedule(delay = defaultDelay) {
      if (isDisposed() || timer !== null) return;
      timer = setTimeout(() => {
        timer = null;
        if (!isDisposed()) fn();
      }, delay);
    },
    cancel() {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    },
  };
}

/** Labelled checkbox row used across Libraries, Auto-scan, Users, Tasks, and Settings. */
export function checkRow({ id, input, title, hint = '' }) {
  return el('div', { class: 'admin-check-row-wrap' },
    el('label', { class: 'admin-check-row', htmlFor: id },
      input,
      el('span', { class: 'admin-check-text' },
        el('span', { class: 'admin-check-title' }, title),
        hint ? el('span', { class: 'admin-check-hint muted' }, hint) : null)));
}

/** Key/value description-list row used in Overview and Settings admin tabs. */
export function kvRow(label, valueNode, { strong = false } = {}) {
  return el('div', { class: 'admin-kv-row' },
    el('dt', { class: 'admin-kv-label' }, label),
    el('dd', { class: strong ? 'admin-kv-value admin-kv-strong' : 'admin-kv-value' }, valueNode));
}

/** Percentage (0..100 integer) for a scan progress payload, or null when total is 0. */
export function scanPct(scan) {
  const total = Number(scan && scan.files_total) || 0;
  const done = Number(scan && scan.files_done) || 0;
  return total > 0 ? Math.round(clampPct((done / total) * 100)) : null;
}

/** Concise count summary for a scan progress payload. */
export function scanCountsText(scan) {
  const parts = [`${Number(scan.files_done) || 0} / ${Number(scan.files_total) || 0} files`];
  if (Number(scan.items_created)) parts.push(`${scan.items_created} created`);
  if (Number(scan.items_updated)) parts.push(`${scan.items_updated} updated`);
  if (Number(scan.items_skipped)) parts.push(`${scan.items_skipped} skipped`);
  if (Number(scan.errors)) parts.push(`${scan.errors} error${Number(scan.errors) === 1 ? '' : 's'}`);
  return parts.join(' · ');
}

/** Shared live scan progress card (Overview passes Cancel action; Libraries passes percent). */
export function scanCard(scan, { trailing = null } = {}) {
  const key = String(scan.library_id);
  const pct = scanPct(scan);
  const phase = scan.phase || 'queued';
  return el('div', { class: 'admin-scan-card', dataset: { libraryId: key } },
    el('div', { class: 'admin-scan-head' },
      el('div', { class: 'admin-scan-title' },
        el('strong', { class: 'admin-scan-name' }, scan.library_name || `Library ${key}`),
        badge(spaceLabel(scan.space), spaceTone(scan.space)),
        badge(scanPhaseLabel(phase), scanPhaseTone(phase))),
      trailing !== null ? trailing : el('span', { class: 'admin-scan-percent admin-tabular' }, pct === null ? '…' : `${pct}%`)),
    progressBar({
      pct: pct === null ? 0 : pct,
      label: `Scan progress for ${scan.library_name || `library ${key}`}`,
      indeterminate: pct === null,
    }),
    el('p', { class: 'admin-scan-meta muted' }, scanCountsText(scan)));
}

/** Labelled form field: `<label for>` + control + optional hint + required marker. */
export function adminField({ id, label, control, required = false, hint = '', className = '' }) {
  const hintId = hint ? `${id}-hint` : '';
  if (hint && control && control.setAttribute) control.setAttribute('aria-describedby', hintId);
  return el('div', { class: `field admin-field${className ? ` ${className}` : ''}` },
    el('label', { class: 'field-label', htmlFor: id }, label, required ? el('span', { class: 'admin-req', 'aria-hidden': 'true' }, ' *') : null),
    control,
    hint ? el('p', { class: 'field-hint', id: hintId }, hint) : null);
}

/** Tonal status pill (`badge` + admin tone). */
export function badge(label, tone = 'neutral', title = '') {
  const attrs = { class: `badge admin-badge admin-badge--${tone}` };
  if (title) attrs.title = title;
  return el('span', attrs, label);
}

/** `<section class="admin-panel">` with optional h2 heading/description/actions. */
export function panel({
  title = '',
  description = '',
  actions = null,
  body = null,
  id = '',
  className = '',
  titleId = '',
} = {}) {
  const sectionAttrs = { class: `admin-panel${className ? ` ${className}` : ''}` };
  if (id) sectionAttrs.id = id;
  const headingId = title ? (titleId || (id ? `${id}-heading` : '')) : '';
  if (headingId) sectionAttrs['aria-labelledby'] = headingId;
  let head = null;
  if (title || description || actions) {
    const headingAttrs = { class: 'admin-panel-title' };
    if (headingId) headingAttrs.id = headingId;
    head = el('div', { class: 'admin-panel-head' },
      el('div', { class: 'admin-panel-heading' },
        title ? el('h2', headingAttrs, title) : null,
        description ? el('p', { class: 'admin-panel-desc' }, description) : null),
      actions ? el('div', { class: 'admin-panel-actions' }, actions) : null);
  }
  return el('section', sectionAttrs, head, body ? el('div', { class: 'admin-panel-body' }, body) : null);
}

/** Accessible progress bar; `indeterminate` omits aria-valuenow. */
export function progressBar({ pct = 0, label = 'Progress', indeterminate = false, id = '' } = {}) {
  if (!indeterminate) {
    const node = coreProgressBar(pct, {
      label,
      barClass: 'progress admin-progress',
      fillClass: 'progress-bar admin-progress-bar',
    });
    if (id) node.id = id;
    return node;
  }
  const attrs = {
    class: 'progress admin-progress progress--indeterminate admin-progress--indeterminate',
    role: 'progressbar',
    'aria-label': label,
    'aria-valuemin': '0',
    'aria-valuemax': '100',
  };
  if (id) attrs.id = id;
  const bar = el('div', { class: 'progress-bar admin-progress-bar' });
  bar.style.setProperty('--vnd-progress', '35%');
  return el('div', attrs, bar);
}

/** Inline error region (`role=alert`); stays in the DOM so updates are announced. */
export function alertRegion(id, extraClass = '') {
  return el('div', {
    class: `alert alert-error admin-alert${extraClass ? ` ${extraClass}` : ''}`,
    id,
    role: 'alert',
  });
}

/** Set or clear an `alertRegion` (empty → hidden by `.admin-alert:empty`). */
export function setAlert(node, message) {
  if (!node) return;
  if (!message) {
    node.replaceChildren();
    return;
  }
  node.replaceChildren(icon('warning', { size: 20 }), el('span', { class: 'admin-alert-text' }, message));
}

/** Loading wrapper around the shared skeleton primitive. */
export function adminLoading(label = 'Loading…', kind = 'table', count = 4) {
  let skeleton;
  try {
    skeleton = renderSkeleton({ kind, count });
  } catch {
    skeleton = el('div', { class: 'admin-skeleton-fallback', 'aria-hidden': 'true' },
      el('div', { class: 'admin-skel-line' }),
      el('div', { class: 'admin-skel-line' }),
      el('div', { class: 'admin-skel-line' }));
  }
  return el('div', { class: 'admin-loading', role: 'status', 'aria-live': 'polite' },
    skeleton,
    el('span', { class: 'visually-hidden' }, label));
}

/** Wrapper around the shared error state (role=alert + Retry). */
export function adminError({ title = 'Something went wrong', message = '', retry, retryLabel = 'Retry' } = {}) {
  return el('div', { class: 'admin-error-wrap' }, errorState({ title, message, retry, retryLabel }));
}

export function shortRev(rev) {
  const text = String(rev || '').trim();
  return text ? text.slice(0, 10) : '—';
}

/** Locale date+time (e.g. "Dec 24, 2026, 08:10 PM"), or an em dash for empty. */
export function fmtDateTime(ms) {
  if (ms === null || ms === undefined || ms === '') return '—';
  const value = Number(ms);
  if (!Number.isFinite(value)) return '—';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '—';
  try {
    return date.toLocaleString(undefined, {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch {
    return date.toISOString();
  }
}

/** Human uptime: "2d 3h 4m", "5m 12s", "42s". */
export function fmtUptime(secs) {
  let rest = Math.max(0, Math.floor(Number(secs) || 0));
  const days = Math.floor(rest / 86400); rest -= days * 86400;
  const hours = Math.floor(rest / 3600); rest -= hours * 3600;
  const mins = Math.floor(rest / 60); const sec = rest - mins * 60;
  const parts = [days && `${days}d`, hours && `${hours}h`, mins && `${mins}m`].filter(Boolean);
  if (!parts.length || (!days && sec)) parts.push(`${sec}s`);
  return parts.join(' ');
}

/** Compact interval: 30 → "30s", 900 → "15m", 21600 → "6h", 86400 → "1d". */
export function fmtInterval(secs) {
  let rest = Math.max(0, Math.round(Number(secs) || 0));
  if (!rest) return '—';
  const days = Math.floor(rest / 86400); rest -= days * 86400;
  const hours = Math.floor(rest / 3600); rest -= hours * 3600;
  const mins = Math.floor(rest / 60); const sec = rest - mins * 60;
  return [days && `${days}d`, hours && `${hours}h`, mins && `${mins}m`, sec && `${sec}s`].filter(Boolean).join(' ');
}

/** Elapsed duration from start/finish epoch ms: "820ms", "12s", "1m 5s". */
export function fmtDurationMs(startMs, endMs) {
  if (startMs === null || startMs === undefined || endMs === null || endMs === undefined) return '—';
  const delta = Number(endMs) - Number(startMs);
  if (!Number.isFinite(delta) || delta < 0) return '—';
  if (delta < 1000) return `${Math.round(delta)}ms`;
  return fmtUptime(Math.round(delta / 1000));
}

/** Remember the id of the focused element inside `scope` (if any). */
export function captureFocus(scope) {
  if (typeof document === 'undefined') return '';
  const active = document.activeElement;
  if (!active || active === document.body) return '';
  if (scope && typeof scope.contains === 'function' && !scope.contains(active)) return '';
  return active.id || '';
}

/** Restore focus to `#id` inside `scope` after a re-render; no-op when absent. */
export function restoreFocus(scope, id) {
  if (!id || !scope || typeof scope.querySelector !== 'function') return;
  const node = scope.querySelector(`#${id}`);
  if (node && typeof node.focus === 'function') {
    try {
      node.focus({ preventScroll: true });
    } catch {
      node.focus();
    }
  }
}

/** Compact "Chrome on Linux" style label from a User-Agent string. */
export function deviceLabel(userAgent) {
  const text = String(userAgent || '').trim();
  if (!text) return 'Unknown device';
  let browser = '';
  if (/Edg\//.test(text)) browser = 'Edge';
  else if (/OPR\//.test(text)) browser = 'Opera';
  else if (/Chrome\//.test(text) && !/Chromium/.test(text)) browser = 'Chrome';
  else if (/Chromium\//.test(text)) browser = 'Chromium';
  else if (/Firefox\//.test(text)) browser = 'Firefox';
  else if (/Safari\//.test(text)) browser = 'Safari';
  let os = '';
  if (/Android/.test(text)) os = 'Android';
  else if (/iPhone|iPad|iPod/.test(text)) os = 'iOS';
  else if (/Windows/.test(text)) os = 'Windows';
  else if (/Mac OS X|Macintosh/.test(text)) os = 'macOS';
  else if (/Linux/.test(text)) os = 'Linux';
  if (browser && os) return `${browser} on ${os}`;
  if (browser) return browser;
  if (os) return os;
  return text.length > 36 ? `${text.slice(0, 35)}…` : text;
}

/** Libraries sorted Watch-first, then Read, then Listen, then by name. */
export function sortLibraries(libraries) {
  const rank = (space) => (space === 'read' ? 1 : space === 'listen' ? 2 : 0);
  return [...(libraries || [])].sort((a, b) => {
    const delta = rank(a.space) - rank(b.space);
    if (delta !== 0) return delta;
    return String(a.name || '').localeCompare(String(b.name || ''));
  });
}

/**
 * Per-library ACL checkbox groups grouped by Space.
 * Returns `{ el, getSelected(), setDisabled(flag) }`.
 */
export function aclChecklist({ prefix, libraries = [], selectedIds = [], disabled = false }) {
  const selected = new Set((selectedIds || []).map(String));
  const libs = sortLibraries(libraries);
  const inputs = [];
  const container = el('div', { class: 'acl-groups' });
  const groups = [
    { space: 'watch', label: 'Watch libraries' },
    { space: 'read', label: 'Read libraries' },
    { space: 'listen', label: 'Listen libraries' },
  ];
  for (const group of groups) {
    const groupLibs = libs.filter((lib) => lib.space === group.space);
    const checks = groupLibs.map((lib) => {
      const inputId = `${prefix}-lib-${lib.id}`;
      const input = el('input', {
        type: 'checkbox',
        id: inputId,
        name: 'library_ids',
        value: String(lib.id),
        dataset: { libraryId: String(lib.id) },
      });
      input.checked = selected.has(String(lib.id));
      inputs.push(input);
      return el('label', { class: 'acl-check', htmlFor: inputId },
        input,
        el('span', { class: 'acl-check-body' },
          el('span', { class: 'acl-check-name' }, lib.name || `Library ${lib.id}`),
          el('span', { class: 'acl-check-kind muted' }, kindLabel(lib.kind))));
    });
    const fieldset = el('fieldset', { class: 'acl-group', dataset: { space: group.space } },
      el('legend', { class: 'acl-group-title' }, group.label),
      checks.length
        ? el('div', { class: 'acl-check-grid' }, ...checks)
        : el('p', { class: 'admin-inline-empty muted' }, `No ${group.label.toLowerCase()} configured yet.`));
    fieldset.disabled = Boolean(disabled);
    fieldset.classList.toggle('is-disabled', Boolean(disabled));
    container.append(fieldset);
  }
  const note = el('p', { class: 'admin-acl-note muted' },
    icon('info', { size: 16 }),
    el('span', {}, 'Admins can access every library automatically; per-library grants are not needed.'));
  note.hidden = !disabled;
  const node = el('div', { class: 'acl-fieldset', id: prefix }, container, note);
  return {
    el: node,
    getSelected() {
      return inputs
        .filter((input) => input.checked)
        .map((input) => Number(input.dataset.libraryId))
        .filter((value) => Number.isFinite(value));
    },
    setDisabled(flag) {
      const value = Boolean(flag);
      container.querySelectorAll('fieldset').forEach((fieldset) => {
        fieldset.disabled = value;
        fieldset.classList.toggle('is-disabled', value);
      });
      note.hidden = !value;
    },
  };
}
