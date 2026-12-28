// Vundabar Web Shell — shared user settings views:
//   /settings          → mountSettings (appearance, password, sessions, links)
//   /settings/api-keys → mountApiKeys  (re-exported from views_api_keys.js)
//   /account           → mountAccount  (re-exported from views_account.js)
//
// All dialogs use `components.openDialog` / `confirmDialog` (native <dialog>
// focus trap + invoker focus restore); form fields/alerts come from
// `auth_form.js`; styles are injected as a constructable stylesheet.

import {
  el,
  button,
  linkButton,
  confirmDialog,
  showSnackbar,
  renderSkeleton,
  emptyState,
  errorState,
  setButtonBusy,
  clearChildren,
} from './components.js';
import { api } from './api.js';
import {
  ensureSettingsStyles,
  setDocumentTitle,
  errorMessage,
  focusElement,
  createFormAlert,
  createFormField,
} from './auth_form.js';
import {
  buildThemeSection,
  formatTimestamp,
  summarizeDevice,
  finishSignOut,
  onDispose,
  makePage,
} from './settings_shared.js';
import { buildPlaybackSection } from './settings_playback.js';
import { t } from './i18n.js';

export { mountApiKeys } from './views_api_keys.js';
export { mountAccount } from './views_account.js';

// --- Password change section ------------------------------------------------

function buildPasswordSection(ctx, state, onChanged) {
  const current = createFormField({
    id: 'settings-current-password',
    name: 'current_password',
    label: 'Current password',
    type: 'password',
    autocomplete: 'current-password',
    maxlength: 256,
  });
  const next = createFormField({
    id: 'settings-new-password',
    name: 'new_password',
    label: 'New password',
    type: 'password',
    autocomplete: 'new-password',
    hint: 'At least 8 characters. Changing your password keeps this device signed in and signs out your other sessions.',
    maxlength: 256,
  });
  const confirm = createFormField({
    id: 'settings-confirm-password',
    name: 'confirm_password',
    label: 'Confirm new password',
    type: 'password',
    autocomplete: 'new-password',
    maxlength: 256,
  });
  const alert = createFormAlert('settings-password-error');
  const submitBtn = button({
    label: 'Change password',
    type: 'submit',
    variant: 'filled',
    icon: 'lock',
    id: 'settings-password-submit',
  });
  const form = el(
    'form',
    { class: 'form settings-form', id: 'settings-password-form' },
    current.wrapper,
    next.wrapper,
    confirm.wrapper,
    alert.node,
    el('div', { class: 'form-actions' }, submitBtn),
  );
  form.noValidate = true;
  const controls = [current, next, confirm];

  function validate() {
    let focusTarget = null;
    const fail = (control, message) => {
      control.setError(message);
      if (!focusTarget) focusTarget = control.input;
    };
    if (!current.input.value) fail(current, 'Enter your current password.');
    const n = next.input.value;
    const len = [...n].length;
    if (!n) fail(next, 'Enter a new password.');
    else if (len < 8) fail(next, 'New password must be at least 8 characters.');
    else if (len > 256) fail(next, 'New password must be at most 256 characters.');
    else if (!n.trim()) fail(next, 'New password must not be blank.');
    const c = confirm.input.value;
    if (!c) fail(confirm, 'Confirm your new password.');
    else if (c !== n) fail(confirm, 'New passwords do not match.');
    return focusTarget;
  }

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (state.submittingPassword || state.disposed) return;
    alert.clear();
    for (const control of controls) control.clear();
    const focusTarget = validate();
    if (focusTarget) {
      focusElement(focusTarget);
      return;
    }
    state.submittingPassword = true;
    setButtonBusy(submitBtn, true, 'Changing password…');
    try {
      await api.post('/api/v1/auth/password', {
        current_password: current.input.value,
        new_password: next.input.value,
      });
      if (state.disposed) return;
      for (const control of controls) {
        control.input.value = '';
        control.clear();
      }
      alert.clear();
      showSnackbar('Password changed. Other sessions have been signed out.', { variant: 'success' });
      if (typeof onChanged === 'function') onChanged();
    } catch (err) {
      if (state.disposed) return;
      const msg = errorMessage(err, "Couldn't change your password. Please try again.");
      if (err && err.code === 'invalid_credentials') {
        current.setError('Current password is incorrect.');
        focusElement(current.input);
      } else if (err && err.code === 'validation_failed' && /password/i.test(msg)) {
        next.setError(msg);
        focusElement(next.input);
      } else {
        alert.show(msg);
      }
    } finally {
      if (!state.disposed) {
        state.submittingPassword = false;
        setButtonBusy(submitBtn, false);
      }
    }
  });

  return el(
    'section',
    { class: 'card settings-section', 'aria-labelledby': 'settings-password-heading' },
    el('h2', { class: 'section-title', id: 'settings-password-heading' }, 'Password'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Use a unique passphrase of at least 8 characters. Changing your password keeps this device signed in and signs out your other sessions.',
    ),
    form,
  );
}

// --- Active sessions panel --------------------------------------------------

function createSessionsPanel(ctx, state) {
  const host = el('div', { class: 'settings-sessions-host', id: 'settings-sessions-host' });
  const alert = createFormAlert('settings-sessions-error');
  const signOutAllBtn = button({
    label: 'Sign out all sessions',
    icon: 'logout',
    variant: 'danger',
    id: 'settings-sign-out-all',
  });
  let sessions = null;
  let seq = 0;
  let signingOutAll = false;
  const pendingIds = new Set();

  function renderLoading() {
    clearChildren(host);
    host.setAttribute('aria-busy', 'true');
    host.append(
      el(
        'div',
        { class: 'settings-sessions-loading' },
        renderSkeleton({ kind: 'text', count: 3 }),
        el('p', { class: 'visually-hidden', role: 'status' }, 'Loading active sessions…'),
      ),
    );
  }

  function renderEmpty() {
    clearChildren(host);
    host.removeAttribute('aria-busy');
    host.append(
      emptyState({
        icon: 'lock',
        title: 'No active sessions',
        message: 'No signed-in devices are recorded for your account right now.',
      }),
    );
  }

  function renderError(err) {
    clearChildren(host);
    host.removeAttribute('aria-busy');
    host.append(
      errorState({
        title: "Couldn't load sessions",
        message: errorMessage(err, 'Your active sessions could not be loaded.'),
        retry: () => {
          void load({ showLoading: true });
        },
      }),
    );
  }

  function renderList(list) {
    clearChildren(host);
    host.removeAttribute('aria-busy');
    if (!list.length) {
      renderEmpty();
      return;
    }
    const ul = el('ul', {
      class: 'settings-session-list',
      id: 'settings-session-list',
      'aria-label': 'Active sessions',
    });
    for (const session of list) ul.append(buildSessionRow(session));
    host.append(ul);
  }

  function buildSessionRow(session) {
    const s = session && typeof session === 'object' ? session : {};
    const current = s.current === true;
    const device = summarizeDevice(s.user_agent);
    const lastActive =
      typeof s.last_seen_at === 'number' ? formatTimestamp(s.last_seen_at) : current ? 'Active now' : 'Not recorded';
    const btn = button({
      label: current ? 'Sign out' : 'Revoke',
      variant: current ? 'tonal' : 'danger',
      icon: 'logout',
      id: `session-action-${s.id}`,
      ariaLabel: current ? 'Sign out this device' : `Revoke session ${device}`,
    });
    btn.dataset.action = 'revoke-session';
    btn.dataset.sessionId = String(s.id);
    btn.dataset.current = current ? 'true' : 'false';
    btn.addEventListener('click', () => {
      void handleRevoke(s, btn);
    });
    const li = el(
      'li',
      { class: `settings-session${current ? ' is-current' : ''}` },
      el(
        'div',
        { class: 'settings-session-main' },
        el(
          'div',
          { class: 'settings-session-title' },
          el('span', { class: 'settings-session-device' }, device),
          current ? el('span', { class: 'badge settings-session-current' }, 'This device') : null,
        ),
        el(
          'p',
          { class: 'settings-session-meta muted' },
          `Signed in ${formatTimestamp(s.created_at)} · Last active: ${lastActive}`,
        ),
      ),
      btn,
    );
    li.dataset.sessionId = String(s.id);
    li.dataset.current = current ? 'true' : 'false';
    return li;
  }

  async function handleRevoke(session, btn) {
    if (state.disposed || pendingIds.has(session.id)) return;
    const current = session.current === true;
    const device = summarizeDevice(session.user_agent);
    let confirmed = false;
    try {
      confirmed = await confirmDialog({
        title: current ? 'Sign out this device?' : 'Revoke session?',
        message: current
          ? 'You will be signed out of Vundabar on this device and returned to the sign-in screen.'
          : `The session for ${device} will be signed out immediately. That device will need to sign in again.`,
        confirmLabel: current ? 'Sign out this device' : 'Revoke session',
        cancelLabel: 'Cancel',
        danger: true,
      });
    } catch {
      confirmed = false;
    }
    if (!confirmed || state.disposed) return;
    pendingIds.add(session.id);
    alert.clear();
    setButtonBusy(btn, true, current ? 'Signing out…' : 'Revoking…');
    try {
      await api.del(`/api/v1/auth/sessions/${encodeURIComponent(String(session.id))}`);
      if (state.disposed) return;
      if (current) {
        finishSignOut(ctx);
        return;
      }
      showSnackbar('Session revoked.', { variant: 'success' });
      await load({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      if (err && err.code === 'not_found') {
        showSnackbar('Session was already signed out.', { variant: 'info' });
        await load({ silent: true });
      } else {
        alert.show(errorMessage(err, "Couldn't revoke that session. Please try again."));
      }
    } finally {
      pendingIds.delete(session.id);
      if (!state.disposed) setButtonBusy(btn, false);
    }
  }

  async function load({ showLoading = false, silent = false } = {}) {
    if (state.disposed) return;
    const mySeq = ++seq;
    if (showLoading || sessions === null) renderLoading();
    else host.setAttribute('aria-busy', 'true');
    try {
      const data = await api.get('/api/v1/auth/sessions');
      if (state.disposed || mySeq !== seq) return;
      sessions = Array.isArray(data) ? data : [];
      renderList(sessions);
    } catch (err) {
      if (state.disposed || mySeq !== seq) return;
      if (silent && Array.isArray(sessions)) {
        host.removeAttribute('aria-busy');
        return;
      }
      renderError(err);
    }
  }

  signOutAllBtn.addEventListener('click', async () => {
    if (signingOutAll || state.disposed) return;
    let confirmed = false;
    try {
      confirmed = await confirmDialog({
        title: 'Sign out all sessions?',
        message: 'This signs out every device, including this one. You will need to sign in again.',
        confirmLabel: 'Sign out all sessions',
        cancelLabel: 'Cancel',
        danger: true,
      });
    } catch {
      confirmed = false;
    }
    if (!confirmed || state.disposed) return;
    signingOutAll = true;
    alert.clear();
    setButtonBusy(signOutAllBtn, true, 'Signing out…');
    try {
      const result = await api.post('/api/v1/auth/sign-out-all', {});
      if (state.disposed) return;
      finishSignOut(ctx);
      const revoked = result && typeof result.revoked === 'number' ? result.revoked : 0;
      try {
        showSnackbar(
          revoked > 0 ? `Signed out of ${revoked} session${revoked === 1 ? '' : 's'}.` : 'Signed out of all sessions.',
          { variant: 'success' },
        );
      } catch {
        /* snackbar is best effort */
      }
    } catch (err) {
      if (state.disposed) return;
      alert.show(errorMessage(err, "Couldn't sign out all sessions. Please try again."));
    } finally {
      if (!state.disposed) {
        signingOutAll = false;
        setButtonBusy(signOutAllBtn, false);
      }
    }
  });

  const node = el(
    'section',
    {
      class: 'card settings-section',
      id: 'settings-sessions-section',
      'aria-labelledby': 'settings-sessions-heading',
    },
    el('h2', { class: 'section-title', id: 'settings-sessions-heading' }, 'Sessions & security'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Devices currently signed in to your account. Revoke any session you do not recognize, or sign out everywhere at once.',
    ),
    alert.node,
    host,
    el('div', { class: 'form-actions settings-sessions-actions' }, signOutAllBtn),
  );
  return { node, load, refresh: () => load({ silent: true }) };
}

// --- Mount: /settings -------------------------------------------------------

export async function mountSettings(root, ctx = {}) {
  ensureSettingsStyles();
  setDocumentTitle(ctx, 'Settings');
  const state = { disposed: false, submittingPassword: false };
  onDispose(ctx, state);
  const playbackSection = buildPlaybackSection();
  if (typeof ctx.onDispose === 'function') ctx.onDispose(() => playbackSection.destroy());
  const sessionsPanel = createSessionsPanel(ctx, state);
  const shortcuts = el(
    'section',
    { class: 'card settings-section', 'aria-labelledby': 'settings-shortcuts-heading' },
    el('h2', { class: 'section-title', id: 'settings-shortcuts-heading' }, 'API keys & account'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Create scoped API keys for scripts and integrations, or review your account details.',
    ),
    el(
      'div',
      { class: 'cluster' },
      linkButton({
        href: '/settings/api-keys',
        label: 'Manage API keys',
        icon: 'key',
        variant: 'tonal',
        id: 'settings-link-api-keys',
      }),
      linkButton({
        href: '/account',
        label: 'Account',
        icon: 'account',
        variant: 'tonal',
        id: 'settings-link-account',
      }),
    ),
  );

  const tabSpecs = [
    {
      id: 'appearance',
      label: t('settings.tab.appearance'),
      nodes: [
        buildThemeSection({
          idPrefix: 'settings-theme',
          headingId: 'settings-appearance-heading',
          title: t('settings.appearance.title'),
          description: t('settings.appearance.description'),
          onLocaleChanged: () => {
            if (typeof ctx.rerender === 'function') ctx.rerender();
          },
        }),
      ],
    },
    {
      id: 'playback',
      label: t('settings.tab.playback'),
      nodes: [playbackSection.node],
    },
    {
      id: 'account',
      label: t('settings.tab.account'),
      nodes: [
        buildPasswordSection(ctx, state, () => {
          void sessionsPanel.refresh();
        }),
        sessionsPanel.node,
        shortcuts,
      ],
    },
  ];

  let sessionsLoaded = false;
  const requestedTab = String(ctx?.query?.get?.('tab') || '').toLowerCase();
  let activeTab = tabSpecs.some((t) => t.id === requestedTab) ? requestedTab : 'appearance';
  const tabButtons = new Map();
  const tabPanels = new Map();

  function selectTab(tabId, { focus = false } = {}) {
    activeTab = tabId;
    for (const spec of tabSpecs) {
      const selected = spec.id === activeTab;
      const btn = tabButtons.get(spec.id);
      const panel = tabPanels.get(spec.id);
      if (btn) {
        btn.setAttribute('aria-selected', selected ? 'true' : 'false');
        btn.tabIndex = selected ? 0 : -1;
        if (selected && focus) btn.focus();
      }
      if (panel) panel.hidden = !selected;
    }
    if (activeTab === 'account' && !sessionsLoaded) {
      sessionsLoaded = true;
      void sessionsPanel.load({ showLoading: true });
    }
  }

  const tablist = el('div', { class: 'settings-tabs', role: 'tablist', 'aria-label': t('settings.tabs.label') });
  const panels = [];
  for (let i = 0; i < tabSpecs.length; i += 1) {
    const spec = tabSpecs[i];
    const tabId = `settings-tab-${spec.id}`;
    const panelId = `settings-panel-${spec.id}`;
    const btn = el(
      'button',
      {
        class: 'settings-tab',
        id: tabId,
        type: 'button',
        role: 'tab',
        'aria-selected': 'false',
        'aria-controls': panelId,
        tabindex: '-1',
      },
      spec.label,
    );
    btn.addEventListener('click', () => selectTab(spec.id));
    btn.addEventListener('keydown', (event) => {
      if (event.key === 'ArrowRight') {
        event.preventDefault();
        selectTab(tabSpecs[(i + 1) % tabSpecs.length].id, { focus: true });
      } else if (event.key === 'ArrowLeft') {
        event.preventDefault();
        selectTab(tabSpecs[(i - 1 + tabSpecs.length) % tabSpecs.length].id, { focus: true });
      } else if (event.key === 'Home') {
        event.preventDefault();
        selectTab(tabSpecs[0].id, { focus: true });
      } else if (event.key === 'End') {
        event.preventDefault();
        selectTab(tabSpecs[tabSpecs.length - 1].id, { focus: true });
      }
    });
    tabButtons.set(spec.id, btn);
    tablist.append(btn);

    const panel = el(
      'div',
      {
        class: 'settings-tabpanel',
        id: panelId,
        role: 'tabpanel',
        'aria-labelledby': tabId,
        hidden: true,
      },
      ...spec.nodes,
    );
    tabPanels.set(spec.id, panel);
    panels.push(panel);
  }

  selectTab(activeTab);
  root.append(
    makePage(
      t('settings.title'),
      t('settings.subtitle'),
      tablist,
      ...panels,
    ),
  );
}
