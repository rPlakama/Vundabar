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

import { api, isAdminAuth } from '../core/api.js';
import {
  el,
  errorState,
  icon,
  linkButton,
  tabs,
} from '../core/components.js';
import { errorMessage, getServerMeta } from './api_admin.js';
import { badge, shortRev } from './admin_ui.js';

export * from './admin_ui.js';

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

function hasRole(auth) {
  return Boolean(auth && typeof auth === 'object' && (auth.role || (auth.account && auth.account.role)));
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
  if (isAdminAuth(auth)) return auth;
  // Router normally supplies ctx.auth. If it is missing/empty, verify once
  // against /auth/me (never for an explicit non-admin session).
  if (!hasRole(auth)) {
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
  if (!isAdminAuth(auth)) {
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
