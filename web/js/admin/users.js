// Admin · Users & ACLs — accounts, roles, per-library access, access-matrix
// summary, active sessions and API keys.

import { el, icon, showSnackbar, confirmDialog, openDialog, emptyState } from '../core/components.js';
import {
  listUsers, listLibraries, getAccessMatrix, listSessions, revokeSession,
  listApiKeys, revokeApiKey, createUser, updateUser, deleteUser, errorMessage,
} from './api_admin.js';
import {
  adminButton, adminField, badge, panel, setBtnBusy, kindLabel, spaceLabel,
  fmtDateTime, deviceLabel, sortLibraries, aclChecklist,
  adminLoading, adminError, alertRegion, setAlert, captureFocus, restoreFocus,
} from './admin_shell.js';

const USERNAME_RE = /^[A-Za-z0-9_.-]{1,32}$/;
const MIN_PASSWORD_LEN = 8;
const MAX_PASSWORD_LEN = 256;

function checkRow({ id, input, title, hint = '' }) {
  return el('div', { class: 'admin-check-row-wrap' },
    el('label', { class: 'admin-check-row', htmlFor: id },
      input,
      el('span', { class: 'admin-check-text' },
        el('span', { class: 'admin-check-title' }, title),
        hint ? el('span', { class: 'admin-check-hint muted' }, hint) : null)));
}

export async function mount(container, ctx = {}) {
  const me = (ctx.auth && ctx.auth.account) || {};
  const currentAccountId = me.id;
  const currentUsername = me.username || '';

  const state = {
    users: [], libraries: [], matrixMembers: [], matrixError: '',
    sessions: [], sessionsError: '', apiKeys: [], keysError: '',
    loading: true, refreshing: false, error: '', alert: '', updatedAt: null,
    rowBusy: new Set(), sessionBusy: new Set(), keyBusy: new Set(),
    pendingRefresh: false, disposed: false,
  };
  let refreshTimer = null;

  const root = el('div', { class: 'admin-tab admin-tab--users', id: 'admin-users' });
  const summaryEl = el('span', { class: 'admin-toolbar-summary', id: 'admin-users-summary' }, 'Loading users…');
  const updatedEl = el('span', { class: 'admin-toolbar-meta muted', id: 'admin-users-updated' });
  const addBtn = adminButton({
    id: 'admin-add-user', label: 'Add user', iconName: 'plus', variant: 'filled',
    onClick: () => openUserCreateDialog(),
  });
  const refreshBtn = adminButton({
    id: 'admin-users-refresh', label: 'Refresh', iconName: 'refresh', variant: 'text',
    onClick: () => load({ manual: true }),
  });
  const alertNode = alertRegion('admin-users-error');
  const content = el('div', { class: 'admin-users-content', id: 'admin-users-content' });
  root.append(
    el('div', { class: 'admin-toolbar' },
      el('div', { class: 'admin-toolbar-info' }, summaryEl, updatedEl),
      el('div', { class: 'admin-toolbar-actions' }, addBtn, refreshBtn)),
    alertNode,
    content);
  container.replaceChildren(root);

  function selfIs(user) {
    return currentAccountId !== undefined && currentAccountId !== null && String(user.id) === String(currentAccountId);
  }

  function updateToolbar() {
    const total = state.users.length;
    const admins = state.users.filter((user) => user.role === 'admin').length;
    const busy = state.loading || state.refreshing;
    summaryEl.textContent = (state.loading && !total)
      ? 'Loading users…'
      : `${total} user${total === 1 ? '' : 's'} · ${admins} admin${admins === 1 ? '' : 's'} · ${state.sessions.length} active session${state.sessions.length === 1 ? '' : 's'}`;
    updatedEl.textContent = state.updatedAt && !state.loading ? `Updated ${new Date(state.updatedAt).toLocaleTimeString()}` : '';
    refreshBtn.disabled = busy;
    refreshBtn.setAttribute('aria-busy', busy ? 'true' : 'false');
    if (!busy) refreshBtn.removeAttribute('aria-busy');
  }

  async function load({ initial = false, silent = false, manual = false } = {}) {
    if (state.disposed) return;
    if (state.refreshing) {
      if (silent || manual) state.pendingRefresh = true;
      return;
    }
    if (!state.users.length) {
      state.loading = true;
      state.error = '';
      if (initial) {
        state.alert = '';
        setAlert(alertNode, '');
      }
      render();
    }
    state.refreshing = true;
    updateToolbar();
    try {
      const [usersRes, matrixRes, libsRes, sessionsRes, keysRes] = await Promise.allSettled([
        listUsers(), getAccessMatrix(), listLibraries(), listSessions(), listApiKeys(),
      ]);
      if (state.disposed) return;
      if (usersRes.status === 'rejected') throw usersRes.reason;
      state.users = Array.isArray(usersRes.value) ? usersRes.value : [];
      if (libsRes.status === 'fulfilled') state.libraries = Array.isArray(libsRes.value) ? libsRes.value : [];
      if (matrixRes.status === 'fulfilled') {
        const matrix = matrixRes.value || {};
        if (Array.isArray(matrix.libraries) && matrix.libraries.length) state.libraries = matrix.libraries;
        state.matrixMembers = Array.isArray(matrix.members) ? matrix.members : [];
        state.matrixError = '';
      } else {
        state.matrixError = errorMessage(matrixRes.reason, 'Could not load the access matrix.');
        state.matrixMembers = [];
      }
      if (sessionsRes.status === 'fulfilled') {
        const raw = sessionsRes.value && sessionsRes.value.sessions;
        state.sessions = Array.isArray(raw) ? raw : [];
        state.sessionsError = '';
      } else {
        state.sessions = [];
        state.sessionsError = errorMessage(sessionsRes.reason, 'Could not load active sessions.');
      }
      if (keysRes.status === 'fulfilled') {
        state.apiKeys = Array.isArray(keysRes.value) ? keysRes.value : [];
        state.keysError = '';
      } else {
        state.apiKeys = [];
        state.keysError = errorMessage(keysRes.reason, 'Could not load API keys.');
      }
      state.error = '';
      state.alert = '';
      setAlert(alertNode, '');
      state.updatedAt = Date.now();
      state.loading = false;
      render();
      if (manual) showSnackbar('Users refreshed.', { variant: 'info', timeout: 2000 });
    } catch (err) {
      if (state.disposed) return;
      state.loading = false;
      const message = errorMessage(err, 'Could not load users.');
      if (!state.users.length) {
        state.error = message;
        render();
      } else {
        state.alert = message;
        setAlert(alertNode, message);
        if (manual) showSnackbar(message, { variant: 'error' });
        updateToolbar();
      }
    } finally {
      state.refreshing = false;
      if (!state.disposed) {
        updateToolbar();
        if (state.pendingRefresh) {
          state.pendingRefresh = false;
          scheduleRefresh(120);
        }
      }
    }
  }

  function scheduleRefresh(delay = 400) {
    if (state.disposed || state.loading || refreshTimer !== null) return;
    refreshTimer = setTimeout(() => {
      refreshTimer = null;
      load({ silent: true });
    }, delay);
  }

  // --- add user dialog ---------------------------------------------------------

  function openUserCreateDialog() {
    let dlg = null;
    let saving = false;
    const usernameInput = el('input', {
      class: 'admin-input', type: 'text', id: 'user-username', name: 'username', required: true,
      maxlength: 32, autocomplete: 'off', spellcheck: 'false', placeholder: 'e.g. bob', autofocus: true,
    });
    const passwordInput = el('input', {
      class: 'admin-input', type: 'password', id: 'user-password', name: 'password', required: true,
      minlength: 8, maxlength: 256, autocomplete: 'new-password',
    });
    const roleSelect = el('select', { class: 'admin-input admin-select', id: 'user-role', name: 'role' },
      el('option', { value: 'member' }, 'Member'), el('option', { value: 'admin' }, 'Admin'));
    roleSelect.value = 'member';
    const acl = aclChecklist({ prefix: 'user-acl', libraries: state.libraries, selectedIds: [], disabled: false });
    const formError = alertRegion('user-form-error');
    const cancelBtn = adminButton({ id: 'user-cancel', label: 'Cancel', variant: 'text', onClick: () => { if (dlg) dlg.close(); } });
    const saveBtn = adminButton({ id: 'user-create', label: 'Create user', iconName: 'check', variant: 'filled', type: 'submit' });

    function fail(message, node) {
      setAlert(formError, message);
      if (node) {
        if (node.setAttribute) node.setAttribute('aria-invalid', 'true');
        node.focus();
      }
    }

    async function submit() {
      if (saving) return;
      const username = usernameInput.value.trim();
      const password = passwordInput.value;
      const role = roleSelect.value === 'admin' ? 'admin' : 'member';
      usernameInput.removeAttribute('aria-invalid');
      passwordInput.removeAttribute('aria-invalid');
      if (!username) return fail('Username is required.', usernameInput);
      if (!USERNAME_RE.test(username)) return fail("Username must be 1–32 characters using letters, digits, '.', '_' or '-'.", usernameInput);
      if (!password.trim()) return fail('Password is required.', passwordInput);
      if ([...password].length < MIN_PASSWORD_LEN) return fail(`Password must be at least ${MIN_PASSWORD_LEN} characters.`, passwordInput);
      if ([...password].length > MAX_PASSWORD_LEN) return fail(`Password must be at most ${MAX_PASSWORD_LEN} characters.`, passwordInput);
      saving = true;
      setAlert(formError, '');
      setBtnBusy(saveBtn, true, 'Creating…');
      try {
        await createUser({ username, password, role, library_ids: role === 'admin' ? [] : acl.getSelected() });
        saving = false;
        if (dlg) dlg.close();
        if (state.disposed) return;
        showSnackbar(`User “${username}” created.`, { variant: 'success' });
        await load({ silent: true });
      } catch (err) {
        saving = false;
        if (state.disposed) return;
        setAlert(formError, errorMessage(err, 'Could not create the user.'));
        setBtnBusy(saveBtn, false);
      }
    }

    roleSelect.addEventListener('change', () => {
      acl.setDisabled(roleSelect.value === 'admin');
      setAlert(formError, '');
    });
    usernameInput.addEventListener('input', () => {
      usernameInput.removeAttribute('aria-invalid');
      setAlert(formError, '');
    });
    passwordInput.addEventListener('input', () => {
      passwordInput.removeAttribute('aria-invalid');
      setAlert(formError, '');
    });
    acl.el.addEventListener('change', () => setAlert(formError, ''));

    const form = el('form', {
      id: 'user-form', class: 'admin-form admin-form--dialog', novalidate: true,
      onSubmit: (event) => {
        event.preventDefault();
        submit();
      },
    },
    el('div', { class: 'admin-form-grid' },
      adminField({ id: 'user-username', label: 'Username', control: usernameInput, required: true, hint: "1–32 characters: letters, digits, '.', '_' or '-'." }),
      adminField({ id: 'user-password', label: 'Password', control: passwordInput, required: true, hint: '8–256 characters. Share it securely; the user can change it later.' }),
      adminField({
        id: 'user-role', label: 'Role', control: roleSelect, required: true, className: 'admin-field--full',
        hint: 'Members only access the libraries granted below. Admins manage the server and every library.',
      })),
    el('div', { class: 'admin-form-section' },
      el('h3', { class: 'admin-form-section-title' }, 'Library access'),
      el('p', { class: 'admin-form-section-hint muted' }, 'Choose which libraries this member can see across Watch, Read, Home and Search.'),
      acl.el),
    formError,
    el('div', { class: 'admin-dialog-actions' }, cancelBtn, saveBtn));

    acl.setDisabled(false);
    dlg = openDialog({ title: 'Add user', body: form, size: 'large', id: 'user-create-dialog' });
    usernameInput.focus();
  }

  // --- edit user dialog --------------------------------------------------------

  function openUserEditDialog(user) {
    const isSelf = selfIs(user);
    let dlg = null;
    let saving = false;
    const roleSelect = el('select', { class: 'admin-input admin-select', id: 'user-edit-role', name: 'role' },
      el('option', { value: 'member' }, 'Member'), el('option', { value: 'admin' }, 'Admin'));
    roleSelect.value = user.role === 'admin' ? 'admin' : 'member';
    if (isSelf) roleSelect.disabled = true;

    const disabledInput = el('input', { type: 'checkbox', id: 'user-edit-disabled', name: 'disabled' });
    disabledInput.checked = Boolean(user.disabled);
    if (isSelf) disabledInput.disabled = true;

    const passwordInput = el('input', {
      class: 'admin-input', type: 'password', id: 'user-edit-password', name: 'password',
      maxlength: 256, autocomplete: 'new-password', placeholder: 'Leave blank to keep the current password',
    });
    if (isSelf) passwordInput.disabled = true;

    const revokeInput = el('input', { type: 'checkbox', id: 'user-edit-revoke', name: 'revoke_credentials' });
    if (isSelf) revokeInput.disabled = true;

    const acl = aclChecklist({
      prefix: 'user-edit-acl', libraries: state.libraries,
      selectedIds: user.library_ids || [], disabled: user.role === 'admin',
    });
    const formError = alertRegion('user-edit-error');
    const cancelBtn = adminButton({ id: 'user-edit-cancel', label: 'Cancel', variant: 'text', onClick: () => { if (dlg) dlg.close(); } });
    const saveBtn = adminButton({ id: 'user-edit-save', label: 'Save changes', iconName: 'check', variant: 'filled', type: 'submit' });

    function fail(message, node) {
      setAlert(formError, message);
      if (node) {
        if (node.setAttribute) node.setAttribute('aria-invalid', 'true');
        node.focus();
      }
    }

    async function submit() {
      if (saving) return;
      const role = roleSelect.value === 'admin' ? 'admin' : 'member';
      passwordInput.removeAttribute('aria-invalid');
      const patch = {};
      if (isSelf) {
        patch.role = 'admin';
      } else {
        patch.role = role;
        patch.disabled = Boolean(disabledInput.checked);
        if (passwordInput.value) {
          const len = [...passwordInput.value].length;
          if (len < MIN_PASSWORD_LEN) return fail(`Password must be at least ${MIN_PASSWORD_LEN} characters.`, passwordInput);
          if (len > MAX_PASSWORD_LEN) return fail(`Password must be at most ${MAX_PASSWORD_LEN} characters.`, passwordInput);
          patch.password = passwordInput.value;
        }
        if (role !== 'admin') patch.library_ids = acl.getSelected();
        if (revokeInput.checked) patch.revoke_credentials = true;
      }
      saving = true;
      setAlert(formError, '');
      setBtnBusy(saveBtn, true, 'Saving…');
      try {
        await updateUser(user.id, patch);
        saving = false;
        if (dlg) dlg.close();
        if (state.disposed) return;
        showSnackbar(`User “${user.username}” updated.`, { variant: 'success' });
        await load({ silent: true });
      } catch (err) {
        saving = false;
        if (state.disposed) return;
        setAlert(formError, errorMessage(err, 'Could not update the user.'));
        setBtnBusy(saveBtn, false);
      }
    }

    roleSelect.addEventListener('change', () => {
      acl.setDisabled(roleSelect.value === 'admin');
      setAlert(formError, '');
    });
    passwordInput.addEventListener('input', () => {
      passwordInput.removeAttribute('aria-invalid');
      setAlert(formError, '');
    });
    acl.el.addEventListener('change', () => setAlert(formError, ''));

    const selfNote = isSelf
      ? el('p', { class: 'admin-form-self-note muted', id: 'user-edit-self-note' },
        icon('info', { size: 16 }),
        el('span', {}, `This is your own account${currentUsername ? ` (${currentUsername})` : ''}. Change your password, role or sessions from Settings → Account.`))
      : null;

    const form = el('form', {
      id: 'user-edit-form', class: 'admin-form admin-form--dialog', novalidate: true,
      onSubmit: (event) => {
        event.preventDefault();
        submit();
      },
    },
    selfNote,
    el('div', { class: 'admin-form-grid' },
      adminField({
        id: 'user-edit-role', label: 'Role', control: roleSelect,
        hint: isSelf ? "You can't change your own role; ask another admin." : 'Admins manage the server and access every library.',
      }),
      adminField({
        id: 'user-edit-password', label: 'New password (optional)', control: passwordInput,
        hint: isSelf ? 'Change your own password from Settings → Account.' : 'Leave blank to keep the current password. 8–256 characters when set.',
      })),
    el('div', { class: 'admin-form-options' },
      checkRow({
        id: 'user-edit-disabled', input: disabledInput, title: 'Disable account',
        hint: isSelf ? "You can't disable your own account." : 'Disabled accounts cannot sign in or use API keys. Their data and progress are kept.',
      }),
      checkRow({
        id: 'user-edit-revoke', input: revokeInput, title: 'Revoke all sessions and API keys',
        hint: isSelf ? 'Use Settings → Account to sign out your own sessions.' : 'Signs this user out everywhere and invalidates their API keys immediately.',
      })),
    el('div', { class: 'admin-form-section' },
      el('h3', { class: 'admin-form-section-title' }, 'Library access'),
      el('p', { class: 'admin-form-section-hint muted' }, 'Choose which libraries this member can see across Watch, Read, Home and Search.'),
      acl.el),
    formError,
    el('div', { class: 'admin-dialog-actions' }, cancelBtn, saveBtn));

    acl.setDisabled(roleSelect.value === 'admin');
    dlg = openDialog({ title: `Edit user · ${user.username || `User ${user.id}`}`, body: form, size: 'large', id: 'user-edit-dialog' });
    const firstEnabled = isSelf ? form.querySelector('input:not([disabled]), select:not([disabled]), button') : roleSelect;
    if (firstEnabled && typeof firstEnabled.focus === 'function') firstEnabled.focus();
  }

  // --- row actions -------------------------------------------------------------

  async function deleteUserRow(user) {
    const key = String(user.id);
    if (selfIs(user) || state.rowBusy.has(key)) return;
    const ok = await confirmDialog({
      title: 'Delete user?',
      message: `Delete “${user.username}”? Their sessions and API keys are revoked and the account is removed. Library files and media are not affected.`,
      confirmLabel: 'Delete user', cancelLabel: 'Cancel', danger: true,
    });
    if (!ok || state.disposed) return;
    state.rowBusy.add(key);
    state.alert = '';
    setAlert(alertNode, '');
    render();
    try {
      await deleteUser(user.id);
      if (state.disposed) return;
      state.rowBusy.delete(key);
      state.users = state.users.filter((item) => String(item.id) !== key);
      state.matrixMembers = state.matrixMembers.filter((item) => String(item.id) !== key);
      showSnackbar(`User “${user.username}” deleted.`, { variant: 'success' });
      render();
      await load({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      state.rowBusy.delete(key);
      const message = errorMessage(err, 'Could not delete the user.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      render();
    }
  }

  async function revokeSessionRow(session) {
    if (state.sessionBusy.has(session.id)) return;
    const ok = await confirmDialog({
      title: 'Revoke session?',
      message: `${session.username || 'This account'} will be signed out on ${deviceLabel(session.user_agent)}.`,
      confirmLabel: 'Revoke session', cancelLabel: 'Cancel', danger: true,
    });
    if (!ok || state.disposed) return;
    state.sessionBusy.add(session.id);
    state.alert = '';
    setAlert(alertNode, '');
    render();
    try {
      await revokeSession(session.id);
      if (state.disposed) return;
      state.sessionBusy.delete(session.id);
      state.sessions = state.sessions.filter((item) => item.id !== session.id);
      showSnackbar('Session revoked.', { variant: 'success' });
      render();
      await load({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      state.sessionBusy.delete(session.id);
      const message = errorMessage(err, 'Could not revoke the session.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      render();
    }
  }

  async function revokeKeyRow(key) {
    if (state.keyBusy.has(key.id)) return;
    const ok = await confirmDialog({
      title: 'Revoke API key?',
      message: `Revoke “${key.name}” for ${key.username || 'this account'}? Requests using this key will start failing immediately.`,
      confirmLabel: 'Revoke key', cancelLabel: 'Cancel', danger: true,
    });
    if (!ok || state.disposed) return;
    state.keyBusy.add(key.id);
    state.alert = '';
    setAlert(alertNode, '');
    render();
    try {
      await revokeApiKey(key.id);
      if (state.disposed) return;
      state.keyBusy.delete(key.id);
      state.apiKeys = state.apiKeys.filter((item) => item.id !== key.id);
      showSnackbar('API key revoked.', { variant: 'success' });
      render();
      await load({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      state.keyBusy.delete(key.id);
      const message = errorMessage(err, 'Could not revoke the API key.');
      state.alert = message;
      setAlert(alertNode, message);
      showSnackbar(message, { variant: 'error' });
      render();
    }
  }

  // --- builders ------------------------------------------------------------------

  function buildUsersTable() {
    const libsById = new Map(state.libraries.map((lib) => [String(lib.id), lib]));
    const rows = state.users.map((user) => {
      const key = String(user.id);
      const isSelf = selfIs(user);
      const isAdmin = user.role === 'admin';
      const busy = state.rowBusy.has(key);
      const libIds = Array.isArray(user.library_ids) ? user.library_ids : [];
      const chips = libIds.length
        ? el('div', { class: 'admin-lib-chips' }, ...libIds.map((id) => {
          const lib = libsById.get(String(id));
          return el('span', { class: 'admin-lib-chip', title: lib ? `${lib.name} · ${spaceLabel(lib.space)}` : `Library ${id}` },
            lib ? lib.name : `Library ${id}`);
        }))
        : el('span', { class: 'muted' }, 'No libraries');
      return el('tr', { dataset: { userId: key, role: user.role || '', disabled: user.disabled ? 'true' : 'false' } },
        el('td', { class: 'admin-cell-name' },
          el('div', { class: 'admin-name-wrap' },
            el('strong', { class: 'admin-strong' }, user.username || `User ${key}`),
            isSelf ? badge('You', 'primary') : null)),
        el('td', { class: 'admin-cell-role' }, badge(isAdmin ? 'Admin' : 'Member', isAdmin ? 'primary' : 'neutral')),
        el('td', { class: 'admin-cell-status' }, user.disabled ? badge('Disabled', 'warning') : badge('Active', 'success')),
        el('td', { class: 'admin-cell-libraries' }, isAdmin ? el('span', { class: 'admin-all-access' }, 'All (admin)') : chips),
        el('td', { class: 'admin-cell-num admin-tabular' }, String(user.active_sessions ?? 0)),
        el('td', { class: 'admin-cell-num admin-tabular' }, String(user.api_keys ?? 0)),
        el('td', { class: 'admin-cell-when' }, fmtDateTime(user.created_at)),
        el('td', { class: 'admin-cell-actions' }, el('div', { class: 'admin-row-actions' },
          adminButton({
            id: `users-edit-${key}`, action: 'edit', label: 'Edit', iconName: 'edit', variant: 'outlined',
            disabled: busy, dataset: { userId: key }, ariaLabel: `Edit ${user.username}`,
            title: `Edit ${user.username}`, onClick: () => openUserEditDialog(user),
          }),
          adminButton({
            id: `users-delete-${key}`, action: 'delete', label: 'Delete', iconName: 'trash', variant: 'outlined',
            className: 'admin-btn-danger', disabled: isSelf || busy, dataset: { userId: key },
            ariaLabel: `Delete ${user.username}`,
            title: isSelf ? 'You cannot delete your own account.' : `Delete ${user.username}`,
            onClick: () => deleteUserRow(user),
          }))));
    });
    return el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-users-table', id: 'admin-users-table' },
        el('caption', { class: 'visually-hidden' }, 'User accounts'),
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'Username'), el('th', { scope: 'col' }, 'Role'),
          el('th', { scope: 'col' }, 'Status'), el('th', { scope: 'col' }, 'Libraries'),
          el('th', { scope: 'col' }, 'Sessions'), el('th', { scope: 'col' }, 'API keys'),
          el('th', { scope: 'col' }, 'Created'), el('th', { scope: 'col' }, 'Actions'))),
        el('tbody', {}, ...rows)));
  }

  function matrixMembers() {
    return state.matrixMembers.length ? state.matrixMembers : state.users.filter((user) => user.role === 'member');
  }

  function buildMatrixTable(members) {
    const head = el('tr', {},
      el('th', { scope: 'col', class: 'admin-matrix-corner' }, 'Library'),
      ...members.map((member) => el('th', { scope: 'col', class: 'admin-matrix-user' }, member.username || `User ${member.id}`)));
    const rows = sortLibraries(state.libraries).map((lib) => el('tr', { dataset: { libraryId: String(lib.id) } },
      el('th', { scope: 'row', class: 'admin-matrix-lib' },
        el('span', { class: 'admin-matrix-lib-name' }, lib.name || `Library ${lib.id}`),
        badge(spaceLabel(lib.space), lib.space === 'read' ? 'read' : 'watch')),
      ...members.map((member) => {
        const grants = Array.isArray(member.library_ids) ? member.library_ids.map(String) : [];
        const granted = grants.includes(String(lib.id));
        return el('td', {
          class: 'admin-matrix-cell', dataset: { granted: granted ? 'true' : 'false' },
          title: `${member.username || `User ${member.id}`}: ${granted ? 'granted' : 'no'} access to ${lib.name || `library ${lib.id}`}`,
        }, granted
          ? el('span', { class: 'admin-grant admin-grant--yes' }, icon('check', { size: 18 }), el('span', { class: 'visually-hidden' }, 'Granted'))
          : el('span', { class: 'admin-grant admin-grant--no' },
            el('span', { 'aria-hidden': 'true' }, '—'), el('span', { class: 'visually-hidden' }, 'Not granted')));
      })));
    return el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-matrix-table', id: 'admin-access-matrix-table' },
        el('caption', { class: 'visually-hidden' }, 'Library access by member'),
        el('thead', {}, head),
        el('tbody', {}, ...rows)));
  }

  function buildMatrixSection() {
    let bodyNode;
    if (state.matrixError) {
      bodyNode = el('div', { class: 'admin-inline-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.matrixError),
        adminButton({ label: 'Retry matrix', iconName: 'refresh', variant: 'outlined', onClick: () => load({ manual: true }) }));
    } else if (!state.libraries.length) {
      bodyNode = el('div', { class: 'admin-empty-wrap' },
        emptyState({
          icon: 'library', title: 'No libraries configured',
          message: 'Add a library to see which members can access it.',
          actionLabel: 'Go to Libraries & Scans',
          onAction: () => {
            if (typeof ctx.navigate === 'function') ctx.navigate('/admin/libraries');
          },
        }));
    } else {
      const members = matrixMembers();
      bodyNode = members.length
        ? buildMatrixTable(members)
        : el('p', { class: 'admin-inline-empty muted' }, 'No member accounts yet. Only admins exist, and admins can access every library.');
    }
    return panel({
      id: 'admin-access-matrix',
      title: 'Access matrix',
      description: 'Read-only overview of which members can access each library. Admins implicitly access everything; edit grants from the Users table.',
      body: bodyNode,
      className: 'admin-panel--matrix',
    });
  }

  function buildSessionsSection() {
    const parts = [];
    if (state.sessionsError) {
      parts.push(el('div', { class: 'admin-inline-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.sessionsError),
        adminButton({ label: 'Retry sessions', iconName: 'refresh', variant: 'outlined', onClick: () => load({ manual: true }) })));
    }
    const rows = state.sessions.map((session) => el('tr', { dataset: { sessionId: String(session.id) } },
      el('td', { class: 'admin-cell-user' }, el('span', { class: 'admin-strong' }, session.username || '—')),
      el('td', { class: 'admin-cell-device' },
        el('span', { class: 'admin-device', title: session.user_agent || 'No user agent recorded' }, deviceLabel(session.user_agent))),
      el('td', { class: 'admin-cell-when' }, fmtDateTime(session.created_at)),
      el('td', { class: 'admin-cell-when' }, session.last_seen_at ? fmtDateTime(session.last_seen_at) : '—'),
      el('td', { class: 'admin-cell-status' }, session.current ? badge('Current', 'primary') : badge('Active', 'neutral')),
      el('td', { class: 'admin-cell-actions' },
        adminButton({
          id: `users-session-revoke-${session.id}`, action: 'revoke-session', label: 'Revoke', iconName: 'logout',
          variant: 'outlined', className: 'admin-btn-danger', disabled: state.sessionBusy.has(session.id),
          dataset: { sessionId: String(session.id) },
          ariaLabel: `Revoke session for ${session.username || 'account'} on ${deviceLabel(session.user_agent)}`,
          onClick: () => revokeSessionRow(session),
        }))));
    const tableRows = rows.length
      ? rows
      : [el('tr', { class: 'admin-empty-row' }, el('td', { colspan: '6' }, el('p', { class: 'admin-inline-empty muted' }, 'No active sessions.')))];
    parts.push(el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-sessions-table', id: 'admin-sessions' },
        el('caption', { class: 'visually-hidden' }, 'Active sessions across all accounts'),
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'User'), el('th', { scope: 'col' }, 'Device'),
          el('th', { scope: 'col' }, 'Signed in'), el('th', { scope: 'col' }, 'Last seen'),
          el('th', { scope: 'col' }, 'Status'), el('th', { scope: 'col' }, 'Actions'))),
        el('tbody', {}, ...tableRows))));
    return panel({
      title: 'Active sessions',
      description: 'Cookie sessions across all accounts. Revoking a session signs that device out immediately.',
      body: parts,
      className: 'admin-panel--sessions',
    });
  }

  function buildKeysSection() {
    const parts = [];
    if (state.keysError) {
      parts.push(el('div', { class: 'admin-inline-error' },
        el('p', { class: 'admin-inline-error-text', role: 'alert' }, state.keysError),
        adminButton({ label: 'Retry API keys', iconName: 'refresh', variant: 'outlined', onClick: () => load({ manual: true }) })));
    }
    const rows = state.apiKeys.map((key) => {
      const scopes = Array.isArray(key.scopes) ? key.scopes : [];
      return el('tr', { dataset: { keyId: String(key.id) } },
        el('td', { class: 'admin-cell-user' }, el('span', { class: 'admin-strong' }, key.username || `Account ${key.account_id}`)),
        el('td', { class: 'admin-cell-name' }, el('span', {}, key.name || '—')),
        el('td', { class: 'admin-cell-prefix' }, el('code', { class: 'admin-code' }, key.prefix || '—')),
        el('td', { class: 'admin-cell-scopes' }, scopes.length
          ? el('div', { class: 'admin-scope-chips' }, ...scopes.map((scope) => el('span', { class: 'admin-scope-chip' }, String(scope))))
          : el('span', { class: 'muted' }, '—')),
        el('td', { class: 'admin-cell-when' }, fmtDateTime(key.created_at)),
        el('td', { class: 'admin-cell-when' }, key.last_used ? fmtDateTime(key.last_used) : 'Never'),
        el('td', { class: 'admin-cell-actions' },
          adminButton({
            id: `users-key-revoke-${key.id}`, action: 'revoke-key', label: 'Revoke', iconName: 'trash',
            variant: 'outlined', className: 'admin-btn-danger', disabled: state.keyBusy.has(key.id),
            dataset: { keyId: String(key.id) },
            ariaLabel: `Revoke API key ${key.name || key.prefix || key.id} for ${key.username || 'account'}`,
            onClick: () => revokeKeyRow(key),
          })));
    });
    const tableRows = rows.length
      ? rows
      : [el('tr', { class: 'admin-empty-row' },
        el('td', { colspan: '7' },
          el('p', { class: 'admin-inline-empty muted' }, 'No API keys yet. ', el('a', { href: '/settings/api-keys' }, 'Create a scoped key in Settings → API keys'), '.')))];
    parts.push(el('div', { class: 'table-wrap' },
      el('table', { class: 'data-table admin-table admin-apikeys-table', id: 'admin-api-keys' },
        el('caption', { class: 'visually-hidden' }, 'API keys across all accounts'),
        el('thead', {}, el('tr', {},
          el('th', { scope: 'col' }, 'Owner'), el('th', { scope: 'col' }, 'Name'),
          el('th', { scope: 'col' }, 'Prefix'), el('th', { scope: 'col' }, 'Scopes'),
          el('th', { scope: 'col' }, 'Created'), el('th', { scope: 'col' }, 'Last used'),
          el('th', { scope: 'col' }, 'Actions'))),
        el('tbody', {}, ...tableRows))));
    return panel({
      title: 'API keys',
      description: 'Scoped bearer keys across all accounts. Tokens are only shown once at creation; revoking takes effect immediately.',
      body: parts,
      className: 'admin-panel--apikeys',
    });
  }

  function render() {
    const focusId = captureFocus(content);
    updateToolbar();
    if (state.loading && !state.users.length) {
      content.replaceChildren(adminLoading('Loading users and access…', 'table', 5));
      return;
    }
    if (state.error && !state.users.length) {
      content.replaceChildren(adminError({
        title: 'Could not load users', message: state.error, retry: () => load({ initial: true }),
      }));
      return;
    }
    const usersPanel = panel({
      title: 'User accounts',
      description: 'Accounts, roles, per-library access and credential status. Admins bypass library ACLs.',
      body: state.users.length ? buildUsersTable() : el('div', { class: 'admin-empty-wrap' },
        emptyState({
          icon: 'users', title: 'No users found', message: 'No accounts exist yet.',
          actionLabel: 'Refresh', onAction: () => load({ manual: true }),
        })),
      className: 'admin-panel--users',
    });
    content.replaceChildren(usersPanel, buildMatrixSection(), buildSessionsSection(), buildKeysSection());
    restoreFocus(content, focusId);
  }

  function dispose() {
    if (state.disposed) return;
    state.disposed = true;
    if (refreshTimer !== null) {
      clearTimeout(refreshTimer);
      refreshTimer = null;
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(dispose);

  await load({ initial: true });
  return dispose;
}
