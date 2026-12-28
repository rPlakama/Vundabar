// Vundabar — adaptive shell controller (web-contract §2/§4): renders identical
// destinations into drawer / rail / bottom bar, space switcher, global search
// (`/` shortcut), account menu (settings/account/admin/sign out), silent
// offline chip, drawer overlay focus management, and branding from /meta.
// Admin routes keep the global chrome (last media space nav, nothing active).

import { api } from './api.js';
import { onLocaleChange, t } from './i18n.js';
import { SPACE_NAV, getSpace, activeSpaceForPath, activeNavForPath } from './space_registry.js';
import { el, icon, clearChildren, openMenu, closeOpenMenu } from './components.js';
import { initScanHud } from './scan_hud.js';

const LAST_SPACE_KEY = 'vundabar.lastSpace';
const lastRouteKey = (space) => `vundabar.lastRoute.${space}`;
const IMMERSIVE_RE = /^\/(watch\/play|read\/open)\/[^/]+$/;

function readSession(key) {
  try {
    return window.sessionStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeSession(key, value) {
  try {
    window.sessionStorage.setItem(key, value);
  } catch {
    /* private mode: in-memory only */
  }
}

function isImmersivePath(pathname) {
  return IMMERSIVE_RE.test(pathname);
}

function isEditableTarget(node) {
  if (!node || node.nodeType !== 1) return false;
  const tag = node.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  if (node.isContentEditable) return true;
  try {
    return Boolean(node.closest('[contenteditable=""], [contenteditable="true"]'));
  } catch {
    return false;
  }
}

function authIsAdmin(auth) {
  if (!auth) return false;
  return auth.role === 'admin' || Boolean(auth.account && auth.account.role === 'admin');
}

/**
 * Initialize the adaptive shell. Idempotent listeners; call before
 * `router.start()` (the router calls `shell.refresh()` after every mount).
 * @returns {{refresh: Function, closeDrawer: Function, destroy: Function}}
 */
export function initShell({ api: apiArg = api, router } = {}) {
  const bus = apiArg || api;
  const els = {
    appShell: document.getElementById('app-shell'),
    brandLink: document.getElementById('brand-link'),
    brandTitle: document.getElementById('brand-title'),
    brandTagline: document.getElementById('brand-tagline'),
    spaceSwitcher: document.getElementById('space-switcher'),
    searchForm: document.getElementById('global-search-form'),
    searchInput: document.getElementById('global-search-input'),
    searchLabel: document.getElementById('global-search-label'),
    offlineChip: document.getElementById('offline-chip'),
    accountButton: document.getElementById('account-menu-button'),
    accountAvatar: document.getElementById('account-avatar'),
    accountName: document.getElementById('account-name'),
    drawerButton: document.getElementById('nav-drawer-button'),
    drawer: document.getElementById('nav-drawer'),
    rail: document.getElementById('nav-rail'),
    bottomBar: document.getElementById('nav-bar'),
    scrim: document.getElementById('nav-scrim'),
    toastRegion: document.getElementById('toast-region'),
  };

  let lastMediaSpace = readSession(LAST_SPACE_KEY) === 'read' ? 'read' : 'watch';
  let drawerOpen = false;
  let wasOnSearch = false;
  let destroyed = false;
  const unsubs = [];

  /* ---------------- branding ---------------- */
  function branding() {
    try {
      const value = bus.getBranding();
      if (value && typeof value === 'object') {
        return {
          title: value.title ? String(value.title) : 'Vundabar',
          tagline: value.tagline ? String(value.tagline) : '',
          accent: value.accent || null,
        };
      }
    } catch {
      /* fall through */
    }
    return { title: 'Vundabar', tagline: '', accent: null };
  }

  function isChromeHiddenPath(pathname) {
    return pathname === '/setup' || pathname === '/login';
  }

  function currentNavSpace(space) {
    return space === 'watch' || space === 'read' ? space : lastMediaSpace;
  }

  function applyBranding() {
    const brand = branding();
    if (els.brandTitle) els.brandTitle.textContent = brand.title;
    if (els.brandTagline) els.brandTagline.textContent = brand.tagline || 'Watch & Read';
    if (els.brandTagline) els.brandTagline.hidden = !brand.tagline;
    if (els.brandLink) {
      const navSpace = currentNavSpace(activeSpaceForPath(window.location.pathname));
      els.brandLink.setAttribute('href', `/${navSpace}/home`);
      els.brandLink.setAttribute('aria-label', `${brand.title} home`);
    }
    const note = document.getElementById('nav-drawer-note');
    if (note) note.textContent = brand.tagline ? `${brand.title} · ${brand.tagline}` : brand.title;
  }

  /* ---------------- connectivity ---------------- */
  function applyConnectivity(state) {
    const offline = state === 'offline';
    if (els.offlineChip) {
      els.offlineChip.hidden = !offline;
      if (offline) els.offlineChip.removeAttribute('aria-hidden');
      else els.offlineChip.setAttribute('aria-hidden', 'true');
    }
    if (els.appShell) {
      els.appShell.classList.toggle('is-offline', offline);
      els.appShell.dataset.connection = offline ? 'offline' : 'online';
      els.appShell.dataset.offline = offline ? 'true' : 'false';
    }
  }

  /* ---------------- drawer ---------------- */
  function drawerFocusables() {
    if (!els.drawer) return [];
    const selector = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
    return Array.from(els.drawer.querySelectorAll(selector)).filter((node) => {
      if (node.hidden || node.closest('[hidden]')) return false;
      return node.getClientRects().length > 0;
    });
  }

  function openDrawer() {
    if (!els.appShell || !els.drawer || window.innerWidth >= 600) return;
    drawerOpen = true;
    els.appShell.dataset.drawer = 'open';
    if (els.scrim) els.scrim.hidden = false;
    if (els.drawerButton) {
      els.drawerButton.setAttribute('aria-expanded', 'true');
      els.drawerButton.setAttribute('aria-label', 'Close navigation');
    }
    if (els.toastRegion) els.toastRegion.setAttribute('data-drawer-open', 'true');
    const closeBtn = els.drawer.querySelector('.nav-drawer-close');
    const firstLink = els.drawer.querySelector('a[href], button');
    const target = closeBtn || firstLink;
    if (target) {
      try {
        target.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    }
  }

  function closeDrawer({ restoreFocus = false } = {}) {
    if (!els.appShell) return;
    const wasOpen = drawerOpen;
    drawerOpen = false;
    els.appShell.dataset.drawer = 'closed';
    if (els.scrim) els.scrim.hidden = true;
    if (els.drawerButton) {
      els.drawerButton.setAttribute('aria-expanded', 'false');
      els.drawerButton.setAttribute('aria-label', 'Open navigation');
      if (restoreFocus && wasOpen) {
        try {
          els.drawerButton.focus({ preventScroll: true });
        } catch {
          /* ignore */
        }
      }
    }
    if (els.toastRegion) els.toastRegion.removeAttribute('data-drawer-open');
  }

  /* ---------------- navigation rendering ---------------- */
  function navLink(item, activeId) {
    const active = item.id === activeId;
    return el(
      'a',
      {
        class: `nav-link${active ? ' is-active' : ''}`,
        href: item.href,
        'data-nav': item.id,
        'aria-current': active ? 'page' : undefined,
      },
      icon(item.icon, { size: 22 }),
      el('span', { class: 'nav-label' }, t(`nav.${item.id}`) || item.label),
    );
  }

  function buildNavList(items, activeId) {
    const list = el('ul', { class: 'nav-list', role: 'list' });
    for (const item of items) {
      list.appendChild(el('li', {}, navLink(item, activeId)));
    }
    return list;
  }

  function renderDrawer(destinations, activeId, auth) {
    if (!els.drawer) return;
    closeOpenMenu();
    clearChildren(els.drawer);
    const closeBtn = el('button', { class: 'icon-btn nav-drawer-close', type: 'button', 'aria-label': t('shell.closeNavigation') }, icon('close', { size: 22 }));
    closeBtn.addEventListener('click', () => closeDrawer({ restoreFocus: true }));
    els.drawer.appendChild(
      el('div', { class: 'nav-drawer-top' },
        el('span', { class: 'nav-drawer-heading' }, t('shell.navigation')),
        closeBtn,
      ),
    );
    els.drawer.appendChild(buildNavList(destinations, activeId));
    const footer = el('div', { class: 'nav-drawer-footer' });
    footer.appendChild(el('a', { class: 'nav-footer-link', href: '/settings' }, icon('settings', { size: 20 }), el('span', { class: 'nav-label' }, t('shell.settings'))));
    footer.appendChild(el('a', { class: 'nav-footer-link', href: '/account' }, icon('account', { size: 20 }), el('span', { class: 'nav-label' }, t('shell.account'))));
    if (authIsAdmin(auth)) {
      footer.appendChild(el('a', { class: 'nav-footer-link nav-footer-link--admin', href: '/admin/overview' }, icon('admin', { size: 20 }), el('span', { class: 'nav-label' }, t('shell.admin'))));
    }
    const note = el('p', { class: 'nav-drawer-note', id: 'nav-drawer-note' }, '');
    footer.appendChild(note);
    els.drawer.appendChild(footer);
  }

  let pillResizeBound = false;

  function syncSpaceIndicator(activeBtn) {
    if (!els.spaceSwitcher) return;
    const indicator = els.spaceSwitcher.querySelector('.space-switcher-indicator');
    if (!indicator) return;
    const target = activeBtn || els.spaceSwitcher.querySelector('.space-switch[aria-pressed="true"]');
    if (!target || target.offsetWidth <= 0) {
      els.spaceSwitcher.dataset.pillReady = 'false';
      return;
    }
    indicator.style.setProperty('--vnd-pill-x', `${target.offsetLeft}px`);
    indicator.style.setProperty('--vnd-pill-w', `${target.offsetWidth}px`);
    const wasReady = els.spaceSwitcher.dataset.pillReady === 'true';
    els.spaceSwitcher.dataset.pillReady = 'true';
    if (!wasReady && typeof requestAnimationFrame === 'function') {
      requestAnimationFrame(() => {
        if (els.spaceSwitcher) els.spaceSwitcher.dataset.pillAnimated = 'true';
      });
    }
    if (!pillResizeBound) {
      pillResizeBound = true;
      window.addEventListener('resize', () => syncSpaceIndicator(null), { passive: true });
    }
  }

  function renderNav() {
    const pathname = window.location.pathname || '/';
    const search = window.location.search || '';
    const space = activeSpaceForPath(pathname);
    const navSpace = currentNavSpace(space);
    if (space === 'watch' || space === 'read') {
      lastMediaSpace = space;
      writeSession(LAST_SPACE_KEY, space);
      if (!isImmersivePath(pathname)) writeSession(lastRouteKey(space), pathname + search);
    }
    const activeId = space === 'watch' || space === 'read' ? activeNavForPath(pathname, space) : null;
    const destinations = SPACE_NAV[navSpace] || SPACE_NAV.watch;
    const core = destinations.filter((item) => item.scope === 'core');
    const auth = bus.getAuthState();

    renderDrawer(destinations, activeId, auth);
    if (els.rail) {
      clearChildren(els.rail);
      els.rail.appendChild(buildNavList(destinations, activeId));
    }
    if (els.bottomBar) {
      clearChildren(els.bottomBar);
      els.bottomBar.appendChild(buildNavList(core, activeId));
    }
    if (els.spaceSwitcher) {
      els.spaceSwitcher.setAttribute('aria-label', t('shell.mediaSpace'));
      let activeBtn = null;
      for (const btn of els.spaceSwitcher.querySelectorAll('[data-space]')) {
        const id = btn.getAttribute('data-space');
        const active = space === id;
        btn.setAttribute('aria-pressed', active ? 'true' : 'false');
        btn.classList.toggle('is-active', active);
        const span = btn.querySelector('span');
        if (span && (id === 'watch' || id === 'read')) span.textContent = t(`space.${id}`);
        if (active) activeBtn = btn;
      }
      syncSpaceIndicator(activeBtn);
    }
    if (els.searchForm) {
      els.searchForm.setAttribute('action', '/search');
    }
    if (els.searchInput) {
      const label = t('shell.search');
      els.searchInput.setAttribute('placeholder', label);
      els.searchInput.setAttribute('aria-label', label);
      if (els.searchLabel) els.searchLabel.textContent = label;
    }
    const skipLink = document.querySelector('.skip-link');
    if (skipLink) skipLink.textContent = t('shell.skipToContent');
    if (els.drawerButton) {
      els.drawerButton.setAttribute('aria-label', drawerOpen ? t('shell.closeNavigation') : t('shell.openNavigation'));
    }
    if (els.drawer) els.drawer.setAttribute('aria-label', t('shell.mainNavigation'));
    if (els.rail) els.rail.setAttribute('aria-label', t('shell.mainNavigation'));
    if (els.bottomBar) els.bottomBar.setAttribute('aria-label', t('shell.mainNavigation'));
    if (els.offlineChip) {
      const offlineSpan = els.offlineChip.querySelector('span');
      if (offlineSpan) offlineSpan.textContent = t('shell.offline');
    }
    // Sync the global search field with /search (and legacy /<space>/search?q=...)
    const onSearchRoute = pathname === '/search' || pathname === '/watch/search' || pathname === '/read/search';
    if (els.searchInput) {
      if (onSearchRoute) {
        const q = new URLSearchParams(search).get('q');
        if (document.activeElement !== els.searchInput) els.searchInput.value = q || '';
        else if (!els.searchInput.value && q) els.searchInput.value = q;
      } else if (wasOnSearch) {
        els.searchInput.value = '';
      }
    }
    wasOnSearch = onSearchRoute;
  }

  /* ---------------- account / auth ---------------- */
  function renderAccount() {
    if (!els.accountButton) return;
    const auth = bus.getAuthState();
    const account = auth && auth.account ? auth.account : null;
    const username = account && account.username ? String(account.username) : '';
    if (els.accountAvatar) {
      clearChildren(els.accountAvatar);
      if (username) els.accountAvatar.textContent = username.slice(0, 1).toUpperCase();
      else els.accountAvatar.appendChild(icon('account', { size: 22 }));
    }
    if (els.accountName) els.accountName.textContent = username || t('shell.signIn');
    els.accountButton.setAttribute('aria-label', username ? t('shell.accountMenuFor', { username }) : t('shell.accountMenu'));
  }

  async function signOut() {
    try {
      await bus.post('/api/v1/auth/logout', {});
    } catch {
      /* offline / already invalid: clear local state regardless */
    }
    bus.clearAuthState();
    if (router && typeof router.navigate === 'function') router.navigate('/login', { replace: true });
    else window.location.assign('/login');
  }

  function openAccountMenu() {
    if (!els.accountButton) return;
    const auth = bus.getAuthState();
    const items = [];
    if (auth && auth.authenticated && auth.account) {
      items.push({ heading: true, label: auth.account.username });
      items.push({ label: t('shell.account'), icon: 'account', href: '/account' });
      items.push({ label: t('shell.settings'), icon: 'settings', href: '/settings' });
      items.push({ label: 'API keys', icon: 'key', href: '/settings/api-keys' });
      if (authIsAdmin(auth)) items.push({ label: t('shell.admin'), icon: 'admin', href: '/admin/overview' });
      items.push({ separator: true });
      items.push({ label: t('shell.signOut'), icon: 'logout', danger: true, onSelect: () => { void signOut(); } });
    } else {
      items.push({ label: t('shell.signIn'), icon: 'account', href: '/login' });
      items.push({ label: t('shell.settings'), icon: 'settings', href: '/settings' });
    }
    openMenu(els.accountButton, items, { align: 'end', label: t('shell.accountMenu') });
  }

  /* ---------------- events ---------------- */
  function onSpaceSwitchClick(event) {
    const target = event.target && event.target.closest ? event.target.closest('[data-space]') : null;
    if (!target) return;
    const spaceId = target.getAttribute('data-space');
    if (spaceId !== 'watch' && spaceId !== 'read') return;
    const current = activeSpaceForPath(window.location.pathname);
    if (current === spaceId) return;
    const space = getSpace(spaceId);
    const fallback = space ? space.rootRoute : `/${spaceId}/home`;
    const saved = readSession(lastRouteKey(spaceId));
    const destination = saved && saved.startsWith(`/${spaceId}/`) && !isImmersivePath(saved.split('?')[0]) ? saved : fallback;
    if (router && typeof router.navigate === 'function') router.navigate(destination);
    else window.location.assign(destination);
  }

  function onSearchSubmit(event) {
    event.preventDefault();
    const input = els.searchInput;
    if (!input) return;
    const q = input.value.trim();
    const target = q ? `/search?q=${encodeURIComponent(q)}` : '/search';
    if (router && typeof router.navigate === 'function') router.navigate(target);
    else window.location.assign(target);
    try {
      input.blur();
    } catch {
      /* ignore */
    }
  }

  function onDrawerButtonClick() {
    if (drawerOpen) closeDrawer({ restoreFocus: true });
    else openDrawer();
  }

  function onScrimClick() {
    closeDrawer({ restoreFocus: true });
  }

  function onDrawerClick(event) {
    const target = event.target && event.target.closest ? event.target.closest('a[href], button') : null;
    if (!target) return;
    if (target.closest('.nav-drawer-close')) return;
    if (target.matches('a[href]')) closeDrawer({ restoreFocus: false });
  }

  function onDocumentKeyDown(event) {
    if (event.defaultPrevented) return;
    // Drawer overlay: Escape closes; Tab is trapped inside the drawer.
    if (drawerOpen) {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        closeDrawer({ restoreFocus: true });
        return;
      }
      if (event.key === 'Tab') {
        const list = drawerFocusables();
        if (!list.length) {
          event.preventDefault();
          return;
        }
        const first = list[0];
        const last = list[list.length - 1];
        const active = document.activeElement;
        if (event.shiftKey) {
          if (active === first || !els.drawer.contains(active)) {
            event.preventDefault();
            last.focus();
          }
        } else if (active === last || !els.drawer.contains(active)) {
          event.preventDefault();
          first.focus();
        }
        return;
      }
    }
    // Global `/` shortcut: focus the space-scoped search field.
    if (event.key !== '/') return;
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (isEditableTarget(event.target) || isEditableTarget(document.activeElement)) return;
    if (document.querySelector('dialog[open]')) return;
    if (document.querySelector('.menu[role="menu"]')) return;
    if (els.appShell && els.appShell.dataset.immersive === 'true') return;
    if (els.appShell && els.appShell.dataset.chrome === 'hidden') return;
    if (drawerOpen || !els.searchInput) return;
    event.preventDefault();
    try {
      els.searchInput.focus();
    } catch {
      /* ignore */
    }
  }

  function onWindowResize() {
    if (drawerOpen && window.innerWidth >= 600) closeDrawer({ restoreFocus: false });
  }

  /* ---------------- lifecycle ---------------- */
  /**
   * Recompute chrome for the current location + auth state: brand, nav
   * (drawer/rail/bar active states), space switcher, search scope, account,
   * offline marker; closes the compact drawer. Safe to call at any time.
   */
  function refresh() {
    if (destroyed) return;
    const pathname = window.location.pathname || '/';
    if (els.appShell) {
      if (isChromeHiddenPath(pathname)) els.appShell.dataset.chrome = 'hidden';
      else els.appShell.removeAttribute('data-chrome');
    }
    applyBranding();
    renderAccount();
    renderNav();
    applyConnectivity(bus.getConnectionState());
    closeDrawer({ restoreFocus: false });
  }

  function destroy() {
    destroyed = true;
    for (const off of unsubs) {
      try {
        if (typeof off === 'function') off();
      } catch {
        /* ignore */
      }
    }
    unsubs.length = 0;
    document.removeEventListener('keydown', onDocumentKeyDown);
    window.removeEventListener('resize', onWindowResize);
    closeDrawer({ restoreFocus: false });
  }

  // Wire static controls.
  if (els.drawerButton) els.drawerButton.addEventListener('click', onDrawerButtonClick);
  if (els.scrim) els.scrim.addEventListener('click', onScrimClick);
  if (els.drawer) {
    els.drawer.addEventListener('click', onDrawerClick);
    els.drawer.hidden = false;
  }
  if (els.spaceSwitcher) els.spaceSwitcher.addEventListener('click', onSpaceSwitchClick);
  if (els.searchForm) els.searchForm.addEventListener('submit', onSearchSubmit);
  if (els.accountButton) els.accountButton.addEventListener('click', openAccountMenu);
  document.addEventListener('keydown', onDocumentKeyDown);
  window.addEventListener('resize', onWindowResize, { passive: true });

  if (els.appShell) els.appShell.dataset.drawer = 'closed';
  unsubs.push(bus.on('connectivity', (state) => applyConnectivity(state)));
  unsubs.push(bus.on('auth:changed', () => refresh()));
  unsubs.push(bus.on('meta:changed', () => {
    applyBranding();
    renderNav();
  }));
  unsubs.push(onLocaleChange(() => {
    applyBranding();
    renderAccount();
    renderNav();
  }));

  try {
    initScanHud();
  } catch {
    /* HUD is non-critical */
  }
  applyConnectivity(bus.getConnectionState());
  refresh();

  const shell = {
    refresh,
    openDrawer,
    closeDrawer,
    isDrawerOpen: () => drawerOpen,
    getLastMediaSpace: () => lastMediaSpace,
    destroy,
  };
  return shell;
}

export default initShell;
