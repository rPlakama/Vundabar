// Vundabar Web Shell — `/settings/api-keys` view (exported through
// views_settings.js as `mountApiKeys`): scoped API-key list, creation dialog
// with one-time secret reveal + copy, and revoke confirmation.

import {
  el,
  button,
  linkButton,
  openDialog,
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
} from './auth_form.js';
import {
  API_SCOPES,
  buildCreateKeyForm,
  showCreatedKeyDialog,
  mergeKeys,
  formatTimestamp,
  onDispose,
} from './settings_shared.js';

// --- Mount: /settings/api-keys ----------------------------------------------

export async function mountApiKeys(root, ctx = {}) {
  ensureSettingsStyles();
  setDocumentTitle(ctx, 'API keys');
  const state = { disposed: false };
  onDispose(ctx, state);
  let keys = null;
  let loadSeq = 0;
  let activeCreateDialog = null;
  const revokingIds = new Set();
  const listHost = el('div', { class: 'api-keys-list-host', id: 'api-keys-list-host' });
  const actionAlert = createFormAlert('api-keys-action-error');
  const createBtn = button({
    label: 'Create API key',
    variant: 'filled',
    icon: 'plus',
    id: 'api-key-create',
    className: 'api-keys-create',
  });
  createBtn.addEventListener('click', () => {
    openCreateDialog();
  });

  function renderKeys() {
    if (state.disposed) return;
    clearChildren(listHost);
    listHost.removeAttribute('aria-busy');
    if (!Array.isArray(keys) || keys.length === 0) {
      listHost.append(
        emptyState({
          icon: 'key',
          title: 'No API keys yet',
          message:
            "Create a scoped key for scripts, CLIs, or integrations. You'll only see the token once, right after creating it.",
          actionLabel: 'Create your first key',
          onAction: () => {
            openCreateDialog();
          },
        }),
      );
      return;
    }
    const list = el('ul', { class: 'api-key-list', id: 'api-key-list', 'aria-label': 'API keys' });
    for (const key of keys) list.append(renderKeyRow(key));
    listHost.append(list);
  }

  function renderKeyRow(key) {
    const k = key && typeof key === 'object' ? key : {};
    const keyName = typeof k.name === 'string' && k.name ? k.name : 'Untitled key';
    const prefix = typeof k.prefix === 'string' ? k.prefix : '';
    const scopes = Array.isArray(k.scopes) ? k.scopes.map(String) : [];
    const revokeBtn = button({
      label: 'Revoke',
      variant: 'danger',
      icon: 'trash',
      id: `api-key-revoke-${k.id}`,
      ariaLabel: `Revoke API key ${keyName}`,
      className: 'api-key-revoke',
    });
    revokeBtn.dataset.action = 'revoke-api-key';
    revokeBtn.dataset.keyId = String(k.id);
    revokeBtn.addEventListener('click', () => {
      void handleRevokeKey(k, revokeBtn);
    });
    const lastUsed =
      k.last_used !== undefined && k.last_used !== null ? formatTimestamp(k.last_used) : 'Never';
    const li = el(
      'li',
      { class: 'api-key-item' },
      el(
        'div',
        { class: 'api-key-item-main' },
        el(
          'div',
          { class: 'api-key-item-head' },
          el('span', { class: 'api-key-name' }, keyName),
          k.allow_external
            ? el('span', { class: 'badge api-key-external' }, 'External')
            : null,
          el(
            'span',
            { class: 'api-key-prefix-wrap muted' },
            'Prefix ',
            el('code', { class: 'api-key-prefix' }, prefix || '—'),
          ),
        ),
        scopes.length
          ? el(
              'ul',
              { class: 'api-key-scopes', 'aria-label': 'Scopes' },
              ...scopes.map((scope) =>
                el('li', { class: 'badge api-key-scope', dataset: { scope } }, scope),
              ),
            )
          : el('p', { class: 'muted api-key-meta' }, 'No scopes'),
        el(
          'p',
          { class: 'api-key-meta muted' },
          `Created ${formatTimestamp(k.created_at)} · Last used: ${lastUsed}`,
        ),
      ),
      revokeBtn,
    );
    li.dataset.keyId = String(k.id);
    return li;
  }

  async function handleRevokeKey(key, btn) {
    if (state.disposed || revokingIds.has(key.id)) return;
    let confirmed = false;
    try {
      confirmed = await confirmDialog({
        title: 'Revoke API key?',
        message: `"${key.name}" will stop working immediately. Any integration using it will be denied. This cannot be undone.`,
        confirmLabel: 'Revoke key',
        cancelLabel: 'Cancel',
        danger: true,
      });
    } catch {
      confirmed = false;
    }
    if (!confirmed || state.disposed) return;
    revokingIds.add(key.id);
    actionAlert.clear();
    setButtonBusy(btn, true, 'Revoking…');
    try {
      await api.del(`/api/v1/auth/api-keys/${encodeURIComponent(String(key.id))}`);
      if (state.disposed) return;
      keys = Array.isArray(keys) ? keys.filter((k) => k && String(k.id) !== String(key.id)) : [];
      renderKeys();
      showSnackbar('API key revoked.', { variant: 'success' });
      try {
        focusElement(createBtn);
      } catch {
        /* focus continuity only */
      }
      void loadKeys({ silent: true });
    } catch (err) {
      if (state.disposed) return;
      if (err && err.code === 'not_found') {
        keys = Array.isArray(keys) ? keys.filter((k) => k && String(k.id) !== String(key.id)) : [];
        renderKeys();
        showSnackbar('API key was already revoked.', { variant: 'info' });
        try {
          focusElement(createBtn);
        } catch {
          /* focus continuity only */
        }
      } else {
        actionAlert.show(errorMessage(err, "Couldn't revoke the API key. Please try again."));
      }
    } finally {
      revokingIds.delete(key.id);
      if (!state.disposed) {
        try {
          setButtonBusy(btn, false);
        } catch {
          /* button may already be detached after a re-render */
        }
      }
    }
  }

  async function loadKeys({ showLoading = false, silent = false } = {}) {
    if (state.disposed) return;
    const mySeq = ++loadSeq;
    if (showLoading || keys === null) {
      clearChildren(listHost);
      listHost.setAttribute('aria-busy', 'true');
      listHost.append(
        el(
          'div',
          { class: 'settings-loading' },
          renderSkeleton({ kind: 'text', count: 3 }),
          el('p', { class: 'visually-hidden', role: 'status' }, 'Loading API keys…'),
        ),
      );
    } else {
      listHost.setAttribute('aria-busy', 'true');
    }
    try {
      const data = await api.get('/api/v1/auth/api-keys');
      if (state.disposed || mySeq !== loadSeq) return;
      keys = Array.isArray(data) ? data : [];
      renderKeys();
    } catch (err) {
      if (state.disposed || mySeq !== loadSeq) return;
      if (silent && Array.isArray(keys)) {
        listHost.removeAttribute('aria-busy');
        return;
      }
      clearChildren(listHost);
      listHost.removeAttribute('aria-busy');
      listHost.append(
        errorState({
          title: "Couldn't load API keys",
          message: errorMessage(err, 'Your API keys could not be loaded.'),
          retry: () => {
            void loadKeys({ showLoading: true });
          },
        }),
      );
    }
  }

  function openCreateDialog() {
    if (state.disposed || activeCreateDialog) return;
    actionAlert.clear();
    const ui = buildCreateKeyForm();
    let dialogRef = null;
    let submitting = false;

    async function submit() {
      if (submitting || state.disposed) return;
      const values = ui.validate();
      if (!values.ok) return;
      submitting = true;
      ui.alert.clear();
      actionAlert.clear();
      try {
        if (dialogRef && typeof dialogRef.setBusy === 'function') dialogRef.setBusy(true);
      } catch {
        /* busy state is best effort */
      }
      try {
        const created = await api.post('/api/v1/auth/api-keys', {
          name: values.name,
          scopes: values.scopes,
          allow_external: Boolean(values.allowExternal),
        });
        if (state.disposed) return;
        activeCreateDialog = null;
        try {
          if (dialogRef && typeof dialogRef.close === 'function') dialogRef.close();
        } catch {
          /* ignore */
        }
        dialogRef = null;
        if (created && created.key) {
          keys = mergeKeys(keys, created.key);
          renderKeys();
        }
        void loadKeys({ silent: true });
        if (created && typeof created.token === 'string' && created.token) {
          showCreatedKeyDialog(created);
        } else {
          showSnackbar('API key created, but the token was not returned. Create a new key to get a token.', {
            variant: 'error',
          });
        }
      } catch (err) {
        if (state.disposed) return;
        const msg = errorMessage(err, "Couldn't create the API key. Please try again.");
        if (err && err.code === 'validation_failed') {
          if (/scope/i.test(msg)) ui.setScopeError(msg);
          else if (/name/i.test(msg)) {
            ui.name.setError(msg);
            focusElement(ui.name.input);
          } else {
            ui.alert.show(msg);
          }
        } else {
          ui.alert.show(msg);
        }
      } finally {
        submitting = false;
        if (dialogRef) {
          try {
            if (typeof dialogRef.setBusy === 'function') dialogRef.setBusy(false);
          } catch {
            /* ignore */
          }
        }
      }
    }

    ui.onEnter = () => {
      void submit();
    };
    try {
      const opened = openDialog({
        title: 'Create API key',
        body: ui.form,
        actions: [
          { label: 'Cancel', variant: 'text', id: 'api-key-create-cancel', closeOnClick: true },
          {
            label: 'Create key',
            variant: 'filled',
            id: 'api-key-create-submit',
            closeOnClick: false,
            onClick: async (dialogApi) => {
              if (dialogApi) dialogRef = dialogApi;
              await submit();
            },
          },
        ],
        size: 'medium',
        id: 'api-key-create-dialog',
        onClose: () => {
          activeCreateDialog = null;
          dialogRef = null;
        },
      });
      activeCreateDialog = opened || null;
      dialogRef = opened || null;
    } catch {
      activeCreateDialog = null;
      dialogRef = null;
    }
    // openDialog focuses the first action (Cancel) by default; move focus to
    // the key-name field so typing can begin immediately.
    queueMicrotask(() => {
      if (state.disposed) return;
      if (!activeCreateDialog || !activeCreateDialog.dialog || !activeCreateDialog.dialog.open) return;
      if (ui.name && ui.name.input && ui.name.input.isConnected) focusElement(ui.name.input);
    });
  }

  const page = el(
    'div',
    { class: 'page settings-page api-keys-page' },
    el(
      'header',
      { class: 'page-header settings-header' },
      el(
        'div',
        {},
        el('h1', { class: 'page-title' }, 'API keys'),
        el(
          'p',
          { class: 'page-subtitle' },
          'Scoped bearer tokens for scripts, CLI tools, and integrations. Treat them like passwords.',
        ),
      ),
      createBtn,
    ),
    el(
      'div',
      { class: 'settings-stack' },
      el(
        'section',
        { class: 'card settings-section', 'aria-labelledby': 'api-keys-scopes-heading' },
        el('h2', { class: 'section-title', id: 'api-keys-scopes-heading' }, 'Available scopes'),
        el(
          'p',
          { class: 'muted settings-section-desc' },
          'Each key can only do what its scopes allow. Choose the smallest set that works for your integration.',
        ),
        el(
          'dl',
          { class: 'settings-scope-list' },
          ...API_SCOPES.map((scope) =>
            el(
              'div',
              { class: 'settings-scope-row' },
              el('dt', {}, el('code', {}, scope.id)),
              el('dd', {}, scope.description),
            ),
          ),
        ),
      ),
      el(
        'section',
        { class: 'card settings-section', 'aria-labelledby': 'api-keys-list-heading' },
        el('h2', { class: 'section-title', id: 'api-keys-list-heading' }, 'Your API keys'),
        el(
          'p',
          { class: 'muted settings-section-desc' },
          'The secret token is shown once at creation and never again. API key management requires a browser sign-in.',
        ),
        actionAlert.node,
        listHost,
      ),
      el(
        'div',
        { class: 'cluster' },
        linkButton({
          href: '/settings',
          label: 'Back to settings',
          icon: 'chevron-left',
          variant: 'text',
          id: 'api-keys-back',
        }),
      ),
    ),
  );
  root.append(page);
  void loadKeys({ showLoading: true });
}
