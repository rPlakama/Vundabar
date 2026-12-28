// Isolated Admin Dashboard sub-shell (`/admin/*`).
//
// Renders inside `#view-root` as `#admin-shell`: a header with the single
// visible `<h1>` for the active section, server/account meta, the "Back to
// Media" exit link, M3 primary tabs (`#admin-tabs`) and the `#admin-view`
// container into which the active tab module mounts. The shell never touches
// Watch/Read navigation: admin tabs are contextual and never leak into the
// media spaces.
//
// This module also exports the small shared admin UI/format helpers consumed by
// the six tab views (views are dynamically imported, so there is no import
// cycle and each section is only loaded when opened).

import { api } from '../core/api.js';
import {
  button,
  el,
  errorState,
  formField,
  icon,
  linkButton,
  progressBar as coreProgressBar,
  renderSkeleton,
  setButtonBusy,
  tabs,
} from '../core/components.js';
import { PHASE_LABEL, STATUS_LABEL } from '../core/scan_hud.js';
import { errorMessage, getServerMeta } from './api_admin.js';

const ADMIN_TABS = [
  {
    id: 'overview',
    label: 'Overview',
    description: 'Server health, storage, active scans and sessions.',
    load: () => import('./overview.js'),
  },
  {
    id: 'libraries',
    label: 'Libraries & Scans',
    description: 'Create and validate libraries, run scans and follow progress.',
    load: () => import('./libraries.js'),
  },
  {
    id: 'users',
    label: 'Users & ACLs',
    description: 'Accounts, roles, library access, sessions and API keys.',
    load: () => import('./users.js'),
  },
  {
    id: 'tasks',
    label: 'Scheduled Tasks',
    description: 'Task schedule, manual runs and persisted run history.',
    load: () => import('./tasks.js'),
  },
  {
    id: 'activity',
    label: 'Activity & Logs',
    description: 'Audit trail of scans, auth, admin actions and jobs.',
    load: () => import('./activity.js'),
  },
  {
    id: 'settings',
    label: 'Settings & Branding',
    description: 'Branding, search, transcoding, providers, AO3 and backups.',
    load: () => import('./settings.js'),
  },
];

const TAB_BY_ID = new Map(ADMIN_TABS.map((tab) => [tab.id, tab]));

// --- route/auth helpers ------------------------------------------------------

function tabIdFromPath(pathname) {
  const match = /^\/admin(?:\/([a-z0-9-]+))?\/?$/i.exec(String(pathname || ''));
  const id = match && match[1] ? match[1].toLowerCase() : '';
  return id && TAB_BY_ID.has(id) ? id : '';
}

function roleOf(auth) {
  if (!auth || typeof auth !== 'object') return '';
  return auth.role || (auth.account && auth.account.role) || '';
}

async function resolveAdminAuth(ctx) {
  let auth = ctx && ctx.auth ? ctx.auth : null;
  if (!auth) {
    try {
      auth = typeof api.getAuthState === 'function' ? api.getAuthState() : null;
    } catch {
      auth = null;
    }
  }
  if (roleOf(auth) === 'admin') return auth;
  // Router normally supplies ctx.auth. If it is missing/empty, verify once
  // against /auth/me (never for an explicit non-admin session).
  if (!roleOf(auth)) {
    try {
      if (typeof api.get === 'function') {
        const me = await api.get('/api/v1/auth/me');
        if (me && me.account) {
          return {
            authenticated: true,
            account: me.account,
            role: me.account.role,
            scopes: Array.isArray(me.scopes) ? me.scopes : [],
            csrf_token: me.csrf_token || '',
          };
        }
      }
    } catch {
      // Fall through: treat as non-admin.
    }
  }
  return auth;
}

function redirectHome(ctx) {
  if (ctx && typeof ctx.navigate === 'function') {
    ctx.navigate('/watch/home', { replace: true });
    return;
  }
  if (typeof window !== 'undefined' && window.location) {
    window.location.replace('/watch/home');
  }
}

// --- mountAdmin --------------------------------------------------------------

/**
 * Mount the admin sub-shell into `root` for `/admin` and `/admin/<tab>`.
 * Non-admins are redirected to `/watch/home` with `replace: true` and nothing
 * is rendered. `/admin` redirects to `/admin/overview`.
 */
export async function mountAdmin(root, ctx = {}) {
  const auth = await resolveAdminAuth(ctx);
  if (roleOf(auth) !== 'admin') {
    redirectHome(ctx);
    return undefined;
  }

  const pathname = ctx.pathname
    || (typeof window !== 'undefined' && window.location ? window.location.pathname : '/admin');
  if (/^\/admin\/?$/i.test(pathname)) {
    if (typeof ctx.navigate === 'function') {
      ctx.navigate('/admin/overview', { replace: true });
      return undefined;
    }
  }

  const initialTab = tabIdFromPath(pathname) || 'overview';
  const account = (auth && auth.account) || {};
  const username = account.username || 'admin';

  let alive = true;
  let activeId = initialTab;
  let activeDisposers = [];
  let renderSeq = 0;

  const titleEl = el('h1', { class: 'admin-title', id: 'admin-title' }, TAB_BY_ID.get(initialTab).label);
  const subtitleEl = el('p', { class: 'admin-subtitle', id: 'admin-subtitle' }, TAB_BY_ID.get(initialTab).description);
  const versionItem = el('span', { class: 'admin-meta-item admin-meta-version', id: 'admin-meta-version' },
    icon('info', { size: 18 }),
    el('span', {}, 'Server info…'));
  const accountItem = el('span', { class: 'admin-meta-item admin-account', id: 'admin-meta-account' },
    icon('account', { size: 18 }),
    el('span', { class: 'admin-meta-username' }, username),
    badge('Admin', 'primary'));
  const metaEl = el('div', { class: 'admin-header-meta', id: 'admin-header-meta' }, versionItem, accountItem);
  const backLink = linkButton({
    href: '/watch/home',
    label: 'Back to Media',
    icon: 'back',
    variant: 'outlined',
    id: 'admin-back',
    className: 'admin-back',
  });
  const tabsHost = el('div', { class: 'admin-tabs-host' });
  const viewEl = el('div', { class: 'admin-view', id: 'admin-view' });

  const header = el('header', { class: 'admin-header' },
    el('div', { class: 'admin-header-top' },
      el('div', { class: 'admin-heading' },
        el('p', { class: 'admin-eyebrow' },
          icon('admin', { size: 16 }),
          el('span', {}, 'Server administration')),
        titleEl,
        subtitleEl),
      el('div', { class: 'admin-header-aside' }, metaEl, backLink)),
    tabsHost);

  const shell = el('div', { class: 'admin-shell', id: 'admin-shell' }, header, viewEl);

  // --- tabs ------------------------------------------------------------------

  function buildTabs(active) {
    const node = tabs({
      items: ADMIN_TABS.map((tab) => ({ id: tab.id, label: tab.label })),
      active,
      label: 'Admin sections',
      id: 'admin-tabs',
      onSelect: (id) => {
        if (!TAB_BY_ID.has(id)) return;
        if (typeof ctx.navigate === 'function') {
          ctx.navigate(`/admin/${id}`);
        } else {
          renderTab(id);
        }
      },
    });
    // Guarantee the audit-stable id sits on the role=tablist element.
    if (node && node.id !== 'admin-tabs') {
      const tablist = node.matches && node.matches('[role="tablist"]')
        ? node
        : node.querySelector && node.querySelector('[role="tablist"]');
      if (tablist) {
        tablist.id = 'admin-tabs';
        if (node.id === 'admin-tabs') node.removeAttribute('id');
      } else {
        node.id = 'admin-tabs';
      }
    }
    return node;
  }

  // --- lifecycle -------------------------------------------------------------

  function disposeActive() {
    const fns = activeDisposers;
    activeDisposers = [];
    for (let i = fns.length - 1; i >= 0; i -= 1) {
      try {
        fns[i]();
      } catch (err) {
        console.warn('[admin] section cleanup failed', err);
      }
    }
  }

  function revealActiveTab() {
    const tablist = tabsHost.querySelector('[role="tablist"]');
    const activeTab = tablist && tablist.querySelector('[role="tab"][aria-selected="true"]');
    if (!tablist || !activeTab) return;
    try {
      const tabRect = activeTab.getBoundingClientRect();
      const listRect = tablist.getBoundingClientRect();
      if (tabRect.left < listRect.left || tabRect.right > listRect.right) {
        tablist.scrollLeft += (tabRect.left + tabRect.right) / 2 - (listRect.left + listRect.right) / 2;
      }
    } catch {
      /* non-fatal: the tab strip simply keeps its scroll position */
    }
  }

  function applyHeader(id) {
    const spec = TAB_BY_ID.get(id) || ADMIN_TABS[0];
    titleEl.textContent = spec.label;
    subtitleEl.textContent = spec.description;
    if (typeof ctx.setTitle === 'function') ctx.setTitle(`Admin · ${spec.label}`);
    tabsHost.replaceChildren(buildTabs(spec.id));
    revealActiveTab();
  }

  function makeChildCtx(id) {
    return {
      ...ctx,
      path: `/admin/${id}`,
      pathname: `/admin/${id}`,
      space: 'admin',
      auth,
      api,
      onDispose(fn) {
        if (typeof fn === 'function') activeDisposers.push(fn);
      },
      rerender() {
        return renderTab(id);
      },
      refreshShell() {
        if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
      },
    };
  }

  async function renderTab(id, { focus = false } = {}) {
    const target = TAB_BY_ID.has(id) ? id : 'overview';
    const seq = ++renderSeq;
    disposeActive();
    activeId = target;
    applyHeader(target);
    viewEl.replaceChildren();
    viewEl.setAttribute('aria-busy', 'true');
    try {
      const mod = await TAB_BY_ID.get(target).load();
      if (seq !== renderSeq || !alive) return;
      if (!mod || typeof mod.mount !== 'function') {
        throw new Error('This admin section is unavailable.');
      }
      const cleanup = await mod.mount(viewEl, makeChildCtx(target));
      if (seq !== renderSeq || !alive) {
        if (typeof cleanup === 'function') {
          try {
            cleanup();
          } catch {
            // Section already disposed.
          }
        }
        return;
      }
      if (typeof cleanup === 'function') activeDisposers.push(cleanup);
      if (focus) {
        const heading = viewEl.querySelector('h2, [tabindex="-1"]');
        if (heading && typeof heading.focus === 'function') heading.focus();
      }
    } catch (err) {
      if (seq !== renderSeq || !alive) return;
      disposeActive();
      viewEl.replaceChildren(el('div', { class: 'admin-boundary' }, errorState({
        title: 'Could not load this admin section',
        message: errorMessage(err, 'The section failed to load. Please try again.'),
        retry: () => {
          renderTab(target, { focus: true });
        },
      })));
    } finally {
      if (seq === renderSeq && alive) viewEl.setAttribute('aria-busy', 'false');
    }
  }

  // Keep the active tab in view when the viewport (or shell) resizes; on a
  // direct narrow load revealActiveTab() already ran inside applyHeader().
  let tabResizeObserver = typeof ResizeObserver === 'function' ? new ResizeObserver(() => revealActiveTab()) : null;
  if (tabResizeObserver) tabResizeObserver.observe(tabsHost);

  const cleanup = () => {
    alive = false;
    renderSeq += 1;
    if (tabResizeObserver) tabResizeObserver.disconnect();
    tabResizeObserver = null;
    disposeActive();
  };

  root.replaceChildren(shell);
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  // Server identity (version + git rev) for the header; failure is non-fatal.
  Promise.resolve()
    .then(() => getServerMeta())
    .then((meta) => {
      if (!alive) return;
      const version = meta && meta.version ? `v${String(meta.version).replace(/^v/i, '')}` : '';
      const rev = meta && meta.git_rev ? shortRev(meta.git_rev) : '';
      const parts = ['Vundabar', version].filter(Boolean).join(' ');
      versionItem.replaceChildren(
        icon('info', { size: 18 }),
        el('span', {}, rev ? `${parts} · rev ${rev}` : parts));
      if (meta && meta.git_rev) versionItem.title = `Git revision ${meta.git_rev}`;
    })
    .catch(() => {
      if (!alive) return;
      versionItem.replaceChildren(icon('offline', { size: 18 }), el('span', {}, 'Server info unavailable'));
    });

  if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
  await renderTab(initialTab);

  return cleanup;
}

// ============================================================================
// Shared admin UI + formatting helpers (used by the tab views)
// ============================================================================

export const SPACE_LABELS = Object.freeze({ watch: 'Watch', read: 'Read' });
export const KIND_LABELS = Object.freeze({
  films: 'Films',
  series: 'Series',
  anime: 'Anime',
  manga: 'Manga',
  novels: 'Novels',
  books: 'Books',
});
export const WATCH_KINDS = Object.freeze(['films', 'series', 'anime']);
export const READ_KINDS = Object.freeze(['manga', 'novels', 'books']);

export function kindsForSpace(space) {
  return space === 'read' ? READ_KINDS : WATCH_KINDS;
}

export function kindLabel(kind) {
  return KIND_LABELS[kind] || (kind ? String(kind) : '—');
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
    case 'cancelled':
      return 'neutral';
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

/**
 * Toggle a busy state on an `adminButton` via `core/dom.js` `setButtonBusy`,
 * preserving original disabled state and button content.
 */
export function setBtnBusy(btn, busy, busyLabel = 'Working…') {
  setButtonBusy(btn, busy, busyLabel);
}

/** Labelled checkbox row used across Users, Tasks, and Settings admin tabs. */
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
  return total > 0 ? Math.max(0, Math.min(100, Math.round((done / total) * 100))) : null;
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

/**
 * Remember the id of the focused element inside `scope` (if any) so a
 * re-render can restore keyboard focus to the same control.
 */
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

/** Libraries sorted Watch-first then Read, then by name. */
export function sortLibraries(libraries) {
  const rank = (space) => (space === 'read' ? 1 : 0);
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
