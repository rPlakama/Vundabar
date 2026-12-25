// Vundabar Web Shell — `/account` view (exported through views_settings.js
// as `mountAccount`): profile summary, admin link, theme quick switch,
// settings shortcuts, and sign-out / sign-out-all controls.

import {
  el,
  icon,
  button,
  linkButton,
  confirmDialog,
  showSnackbar,
  errorState,
  setButtonBusy,
} from './components.js';
import { api } from './api.js';
import {
  ensureSettingsStyles,
  setDocumentTitle,
  errorMessage,
  createFormAlert,
} from './auth_form.js';
import {
  buildThemeSection,
  formatTimestamp,
  finishSignOut,
  readAuthState,
  onDispose,
} from './settings_shared.js';

// --- Mount: /account --------------------------------------------------------

export async function mountAccount(root, ctx = {}) {
  ensureSettingsStyles();
  setDocumentTitle(ctx, 'Account');
  const state = { disposed: false, signingOut: false, signingOutAll: false };
  onDispose(ctx, state);
  const authState = readAuthState(ctx);
  const account =
    authState && authState.account && typeof authState.account === 'object' ? authState.account : null;
  const page = el('div', { class: 'page settings-page account-page' });
  page.append(
    el(
      'header',
      { class: 'page-header' },
      el(
        'div',
        { class: 'page-header-main' },
        el('h1', { class: 'page-title' }, 'Account'),
        el('p', { class: 'page-subtitle' }, 'Your profile, appearance, and sign-out controls.'),
      ),
    ),
  );
  if (!account) {
    page.append(
      errorState({
        title: "Couldn't load your account",
        message: 'Your signed-in profile is not available right now. Try again, or sign in again if the problem continues.',
        retry: async () => {
          try {
            await api.refreshAuth();
          } catch {
            /* keep the error state */
          }
          try {
            if (typeof ctx.rerender === 'function') ctx.rerender();
          } catch {
            /* ignore */
          }
        },
      }),
    );
    root.append(page);
    return;
  }

  const username = typeof account.username === 'string' && account.username ? account.username : 'Unknown user';
  const role = account.role === 'admin' ? 'admin' : 'member';
  const roleLabel = role === 'admin' ? 'Administrator' : 'Member';
  const rawScopes = Array.isArray(authState.scopes) ? authState.scopes : [];
  const scopeChips = rawScopes.length
    ? rawScopes.map((scope) => String(scope))
    : ['No scopes reported'];

  const fact = (label, value) =>
    el('div', { class: 'account-fact' }, el('dt', {}, label), el('dd', {}, value));

  const profile = el(
    'section',
    { class: 'card settings-section account-profile', 'aria-labelledby': 'account-profile-heading' },
    el(
      'div',
      { class: 'account-profile-head' },
      el('div', { class: 'account-avatar', 'aria-hidden': 'true' }, icon('user', { size: 28 })),
      el(
        'div',
        { class: 'account-profile-title' },
        el('h2', { class: 'section-title', id: 'account-profile-heading' }, username),
        el(
          'div',
          { class: 'cluster' },
          el('span', { class: 'badge account-role' }, roleLabel),
          el('span', { class: 'muted' }, 'Signed in as ', el('strong', {}, `@${username}`)),
        ),
      ),
    ),
    el(
      'dl',
      { class: 'account-facts' },
      fact('Username', username),
      fact('Role', roleLabel),
      fact('Member since', formatTimestamp(account.created_at)),
      fact(
        'Scopes',
        el(
          'span',
          { class: 'account-scopes' },
          ...scopeChips.map((scope) => el('span', { class: 'badge account-scope' }, scope)),
        ),
      ),
    ),
    role === 'admin'
      ? el(
          'div',
          { class: 'account-admin-hint' },
          el('span', { class: 'muted' }, 'Administrator tools live in the isolated Admin area.'),
          linkButton({
            href: '/admin/overview',
            label: 'Go to Admin',
            icon: 'admin',
            variant: 'tonal',
            id: 'account-go-admin',
          }),
        )
      : null,
  );

  const actionAlert = createFormAlert('account-action-error');
  const signOutBtn = button({ label: 'Sign out', variant: 'tonal', icon: 'logout', id: 'account-sign-out' });
  const signOutAllBtn = button({
    label: 'Sign out all sessions',
    variant: 'danger',
    icon: 'logout',
    id: 'account-sign-out-all',
  });

  async function signOutThisDevice() {
    if (state.signingOut || state.disposed) return;
    state.signingOut = true;
    actionAlert.clear();
    setButtonBusy(signOutBtn, true, 'Signing out…');
    try {
      await api.post('/api/v1/auth/logout', {});
      if (state.disposed) return;
      finishSignOut(ctx);
    } catch (err) {
      if (state.disposed) return;
      actionAlert.show(errorMessage(err, "Couldn't sign you out. Please try again."));
    } finally {
      if (!state.disposed) {
        state.signingOut = false;
        setButtonBusy(signOutBtn, false);
      }
    }
  }

  async function signOutEverywhere() {
    if (state.signingOutAll || state.disposed) return;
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
    state.signingOutAll = true;
    actionAlert.clear();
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
      actionAlert.show(errorMessage(err, "Couldn't sign out all sessions. Please try again."));
    } finally {
      if (!state.disposed) {
        state.signingOutAll = false;
        setButtonBusy(signOutAllBtn, false);
      }
    }
  }

  signOutBtn.addEventListener('click', () => {
    void signOutThisDevice();
  });
  signOutAllBtn.addEventListener('click', () => {
    void signOutEverywhere();
  });

  const shortcuts = el(
    'section',
    { class: 'card settings-section', 'aria-labelledby': 'account-shortcuts-heading' },
    el('h2', { class: 'section-title', id: 'account-shortcuts-heading' }, 'Settings & security'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Change your password, review active sessions, and manage scoped API keys from Settings.',
    ),
    el(
      'div',
      { class: 'cluster' },
      linkButton({
        href: '/settings',
        label: 'Settings',
        icon: 'settings',
        variant: 'tonal',
        id: 'account-settings-link',
      }),
      linkButton({
        href: '/settings/api-keys',
        label: 'API keys',
        icon: 'key',
        variant: 'tonal',
        id: 'account-api-keys-link',
      }),
    ),
  );

  const signOutSection = el(
    'section',
    { class: 'card settings-section', 'aria-labelledby': 'account-signout-heading' },
    el('h2', { class: 'section-title', id: 'account-signout-heading' }, 'Sign out'),
    el(
      'p',
      { class: 'muted settings-section-desc' },
      'Sign out of this device only, or end every session across all devices. Signing out all sessions also signs out this device.',
    ),
    actionAlert.node,
    el('div', { class: 'account-actions' }, signOutBtn, signOutAllBtn),
  );

  page.append(
    el(
      'div',
      { class: 'settings-stack' },
      profile,
      buildThemeSection({
        idPrefix: 'account-theme',
        headingId: 'account-appearance-heading',
        title: 'Appearance',
        description: 'Quick theme switch for this device. Your preference is saved in this browser.',
      }),
      shortcuts,
      signOutSection,
    ),
  );
  root.append(page);
}
