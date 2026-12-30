// Vundabar Web Shell — Auth views: `/setup` (first-run admin bootstrap) and
// `/login` (cookie session sign-in).
//
// Exports: `mountSetup(root, ctx)`, `mountLogin(root, ctx)`.
// Form field/alert helpers + constructable styles live in `auth_form.js`.
// Both views: inline errors in `role="alert"` regions, duplicate-submit guard,
// safe internal `next` redirect (never off-site / protocol-relative), focus to
// the first field after mount.

import { api } from './api.js';
import { el, button, errorState, setButtonBusy, clearChildren } from './components.js';
import {
  ensureAuthStyles,
  setDocumentTitle,
  navigateTo,
  nextPathFrom,
  errorMessage,
  focusElement,
  createFormAlert,
  createFormField,
  authBrand,
} from './auth_form.js';
import { createQrLoginPanel } from './auth_qr.js';

function readAuth(ctx) {
  try {
    const fromApi = typeof api.getAuthState === 'function' ? api.getAuthState() : null;
    if (fromApi && typeof fromApi === 'object') return fromApi;
  } catch {
    /* fall back to router state */
  }
  return ctx && ctx.auth && typeof ctx.auth === 'object' ? ctx.auth : {};
}

// Refresh auth state from `/auth/me`, falling back to the mutation response,
// then notify the shell and navigate to a safe destination.
async function finishAuth(ctx, state, me) {
  let refreshed = null;
  try {
    if (typeof api.refreshAuth === 'function') refreshed = await api.refreshAuth();
  } catch {
    refreshed = null;
  }
  if (state.disposed) return;
  const authenticated = Boolean(refreshed && refreshed.authenticated === true);
  if (!authenticated && me && me.account && typeof api.setAuthState === 'function') {
    try {
      api.setAuthState({
        authenticated: true,
        needs_setup: false,
        account: me.account,
        role: me.account.role || 'member',
        scopes: Array.isArray(me.scopes) ? me.scopes : [],
        csrf_token: typeof me.csrf_token === 'string' ? me.csrf_token : '',
      });
    } catch {
      /* navigation will re-check auth on the target route */
    }
  }
  try {
    if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
  } catch {
    /* shell refresh is best effort */
  }
  navigateTo(ctx, nextPathFrom(ctx), { replace: true });
}

function setupCardSkeleton() {
  return el(
    'div',
    { class: 'auth-loading', role: 'status' },
    el('span', { class: 'spinner', 'aria-hidden': 'true' }),
    el('span', {}, 'Checking setup status…'),
  );
}

// --- Setup form -------------------------------------------------------------

function buildSetupForm(ctx, state) {
  const username = createFormField({
    id: 'setup-username',
    name: 'username',
    label: 'Username',
    type: 'text',
    autocomplete: 'username',
    placeholder: 'admin',
    hint: "1–32 characters: letters, digits, '.', '_' or '-'.",
    maxlength: 32,
  });
  const password = createFormField({
    id: 'setup-password',
    name: 'password',
    label: 'Password',
    type: 'password',
    autocomplete: 'new-password',
    hint: 'At least 8 characters. Use a unique passphrase.',
    maxlength: 256,
  });
  const confirm = createFormField({
    id: 'setup-confirm',
    name: 'confirm_password',
    label: 'Confirm password',
    type: 'password',
    autocomplete: 'new-password',
    maxlength: 256,
  });
  const alert = createFormAlert('setup-form-error');
  const submitBtn = button({
    label: 'Create administrator account',
    type: 'submit',
    variant: 'filled',
    icon: 'lock',
    id: 'setup-submit',
    className: 'auth-submit',
  });
  const form = el(
    'form',
    { class: 'form auth-form', id: 'setup-form', 'aria-labelledby': 'auth-title' },
    username.wrapper,
    password.wrapper,
    confirm.wrapper,
    alert.node,
    submitBtn,
  );
  form.noValidate = true;
  const controls = [username, password, confirm];

  function validate() {
    let firstInvalid = null;
    const fail = (control, message) => {
      control.setError(message);
      if (!firstInvalid) firstInvalid = control;
    };
    const u = username.input.value.trim();
    if (!u) fail(username, 'Enter a username.');
    else if (u.length > 32 || !/^[A-Za-z0-9_.-]+$/.test(u)) {
      fail(username, "Use 1–32 characters: letters, digits, '.', '_' or '-'.");
    }
    const p = password.input.value;
    const plen = [...p].length;
    if (!p) fail(password, 'Enter a password.');
    else if (plen < 8) fail(password, 'Password must be at least 8 characters.');
    else if (plen > 256) fail(password, 'Password must be at most 256 characters.');
    else if (!p.trim()) fail(password, 'Password must not be blank.');
    const c = confirm.input.value;
    if (!c) fail(confirm, 'Confirm your password.');
    else if (c !== p) fail(confirm, 'Passwords do not match.');
    return firstInvalid;
  }

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (state.submitting || state.disposed) return;
    alert.clear();
    for (const control of controls) control.clear();
    const firstInvalid = validate();
    if (firstInvalid) {
      firstInvalid.focus();
      return;
    }
    state.submitting = true;
    setButtonBusy(submitBtn, true, 'Creating account…');
    try {
      const me = await api.post('/api/v1/auth/setup', {
        username: username.input.value.trim(),
        password: password.input.value,
      });
      if (state.disposed) return;
      password.input.value = '';
      confirm.input.value = '';
      await finishAuth(ctx, state, me);
    } catch (err) {
      if (state.disposed) return;
      alert.show(errorMessage(err, "Couldn't create your account. Please try again."));
    } finally {
      if (!state.disposed) {
        state.submitting = false;
        setButtonBusy(submitBtn, false);
      }
    }
  });

  const node = el(
    'div',
    { class: 'auth-body' },
    form,
    el('p', { class: 'auth-links' }, 'Already set up? ', el('a', { href: '/login' }, 'Sign in')),
  );
  return { node, focusTarget: username.input };
}

// --- Login form -------------------------------------------------------------

function buildLoginForm(ctx, state) {
  const username = createFormField({
    id: 'login-username',
    name: 'username',
    label: 'Username',
    type: 'text',
    autocomplete: 'username',
    placeholder: 'username',
    maxlength: 64,
  });
  const password = createFormField({
    id: 'login-password',
    name: 'password',
    label: 'Password',
    type: 'password',
    autocomplete: 'current-password',
    maxlength: 256,
  });
  const alert = createFormAlert('login-form-error');
  const submitBtn = button({
    label: 'Sign in',
    type: 'submit',
    variant: 'filled',
    icon: 'lock',
    id: 'login-submit',
    className: 'auth-submit',
  });
  const form = el(
    'form',
    { class: 'form auth-form', id: 'login-form', 'aria-labelledby': 'auth-title' },
    username.wrapper,
    password.wrapper,
    alert.node,
    submitBtn,
  );
  form.noValidate = true;
  const controls = [username, password];

  function validate() {
    let firstInvalid = null;
    const fail = (control, message) => {
      control.setError(message);
      if (!firstInvalid) firstInvalid = control;
    };
    if (!username.input.value.trim()) fail(username, 'Enter your username.');
    if (!password.input.value) fail(password, 'Enter your password.');
    return firstInvalid;
  }

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (state.submitting || state.disposed) return;
    alert.clear();
    for (const control of controls) control.clear();
    const firstInvalid = validate();
    if (firstInvalid) {
      firstInvalid.focus();
      return;
    }
    state.submitting = true;
    setButtonBusy(submitBtn, true, 'Signing in…');
    try {
      const me = await api.post('/api/v1/auth/login', {
        username: username.input.value.trim(),
        password: password.input.value,
      });
      if (state.disposed) return;
      password.input.value = '';
      await finishAuth(ctx, state, me);
    } catch (err) {
      if (state.disposed) return;
      if (err && err.code === 'setup_required') {
        navigateTo(ctx, '/setup', { replace: true });
        return;
      }
      alert.show(errorMessage(err, "Couldn't sign you in. Please try again."));
    } finally {
      if (!state.disposed) {
        state.submitting = false;
        setButtonBusy(submitBtn, false);
      }
    }
  });

  let activeQr = null;
  const container = el('div', { class: 'auth-body' });
  const qrTrigger = button({
    label: 'Sign in with QR code',
    type: 'button',
    variant: 'outlined',
    icon: 'qr',
    id: 'login-qr-btn',
    className: 'auth-qr-trigger',
  });
  const passwordPanel = el(
    'div',
    {},
    form,
    el('div', { class: 'auth-qr-divider', 'aria-hidden': 'true' }, 'or'),
    qrTrigger,
    el(
      'p',
      { class: 'auth-hint muted' },
      'Forgot your password? Ask an administrator to reset it from Admin → Users.',
    ),
    el(
      'p',
      { class: 'auth-hint muted' },
      'New to this server? Ask an administrator to create an account for you.',
    ),
  );

  function showPasswordPanel({ focus = true } = {}) {
    if (activeQr) {
      activeQr.cleanup();
      activeQr = null;
    }
    clearChildren(container);
    container.append(passwordPanel);
    if (focus) focusElement(qrTrigger);
  }

  function showQrPanel() {
    if (state.submitting || state.disposed) return;
    if (activeQr) activeQr.cleanup();
    clearChildren(container);
    activeQr = createQrLoginPanel(state, {
      onBack: () => showPasswordPanel({ focus: true }),
      onApproved: (res) => finishAuth(ctx, state, res),
    });
    container.append(activeQr.node);
    focusElement(activeQr.focusTarget);
  }

  qrTrigger.addEventListener('click', showQrPanel);
  if (typeof state.addCleanup === 'function') {
    state.addCleanup(() => {
      if (activeQr) {
        activeQr.cleanup();
        activeQr = null;
      }
    });
  }

  container.append(passwordPanel);
  return { node: container, focusTarget: username.input };
}

function authCard(title, subtitle, bodyNode) {
  return el(
    'div',
    { class: 'auth-page' },
    el(
      'section',
      { class: 'auth-card', 'aria-labelledby': 'auth-title' },
      authBrand(),
      el('h1', { id: 'auth-title', class: 'page-title auth-title' }, title),
      el('p', { class: 'auth-subtitle page-subtitle' }, subtitle),
      bodyNode,
    ),
  );
}

function setupState(ctx) {
  const cleanups = [];
  const state = {
    disposed: false,
    addCleanup(fn) {
      if (typeof fn === 'function') cleanups.push(fn);
    },
  };
  try {
    if (typeof ctx.onDispose === 'function') {
      ctx.onDispose(() => {
        state.disposed = true;
        while (cleanups.length) {
          const fn = cleanups.pop();
          try {
            fn();
          } catch {
            /* disposer cleanup is best effort */
          }
        }
      });
    }
  } catch {
    /* disposer registration is best effort */
  }
  return state;
}

// --- Mount: /setup ----------------------------------------------------------

export async function mountSetup(root, ctx = {}) {
  ensureAuthStyles();
  setDocumentTitle(ctx, 'Set up Vundabar');
  const state = setupState(ctx);
  const body = el('div', { class: 'auth-body' });
  root.append(
    authCard(
      'Set up Vundabar',
      'Create the first administrator account. This account manages libraries, users, and server settings.',
      body,
    ),
  );

  async function load() {
    clearChildren(body);
    body.append(setupCardSkeleton());
    let status;
    try {
      status = await api.get('/api/v1/auth/status');
    } catch (err) {
      if (state.disposed) return;
      clearChildren(body);
      body.append(
        errorState({
          title: "Couldn't check setup status",
          message: errorMessage(err, 'The server did not respond. Try again in a moment.'),
          retry: () => {
            if (!state.disposed) void load();
          },
        }),
      );
      return;
    }
    if (state.disposed) return;
    clearChildren(body);
    if (!status || status.needs_setup !== true) {
      navigateTo(ctx, '/login', { replace: true });
      return;
    }
    const built = buildSetupForm(ctx, state);
    body.append(built.node);
    queueMicrotask(() => {
      if (state.disposed) return;
      if (built.focusTarget && built.focusTarget.isConnected) focusElement(built.focusTarget);
    });
  }

  await load();
}

// --- Mount: /login ----------------------------------------------------------

export async function mountLogin(root, ctx = {}) {
  ensureAuthStyles();
  setDocumentTitle(ctx, 'Sign in');
  const state = setupState(ctx);

  // Fast path: a valid session state already exists (or setup is pending).
  const initial = readAuth(ctx);
  if (initial.needs_setup === true) {
    navigateTo(ctx, '/setup', { replace: true });
    return;
  }
  if (initial.authenticated === true) {
    try {
      if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
    } catch {
      /* ignore */
    }
    navigateTo(ctx, nextPathFrom(ctx), { replace: true });
    return;
  }

  const built = buildLoginForm(ctx, state);
  root.append(
    authCard(
      'Sign in',
      'Sign in to continue to your Watch and Read libraries.',
      built.node,
    ),
  );

  // Confirm bootstrap state from the server (also handles a session created in
  // another tab while this page was open). Failure is non-fatal: the form stays
  // usable and submission surfaces any connectivity error.
  void (async () => {
    try {
      const status = await api.get('/api/v1/auth/status');
      if (state.disposed || state.submitting) return;
      if (status && status.needs_setup === true) {
        navigateTo(ctx, '/setup', { replace: true });
        return;
      }
      if (status && status.authenticated === true) {
        try {
          await api.refreshAuth();
        } catch {
          /* keep the existing auth state */
        }
        if (state.disposed || state.submitting) return;
        try {
          if (typeof ctx.refreshShell === 'function') ctx.refreshShell();
        } catch {
          /* ignore */
        }
        navigateTo(ctx, nextPathFrom(ctx), { replace: true });
      }
    } catch {
      /* Offline or transient error: leave the form in place. */
    }
  })();

  queueMicrotask(() => {
    if (state.disposed) return;
    if (built.focusTarget && built.focusTarget.isConnected) focusElement(built.focusTarget);
  });
}
