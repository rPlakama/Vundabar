// Vundabar — shared list helpers for Watch and Read collections, likes, and history.
// Parameterizes class names, IDs, and space-specific copy while keeping WCAG
// attributes, focus behavior, and whitespace normalization consistent.

import {
  el,
  formatDate,
  linkButton,
  openDialog,
} from './components.js';
import { createCollection, errorMessage } from './api.js';

/** Format a positive epoch-ms timestamp, or '' when absent/invalid. */
export function fmtListDate(ms) {
  const value = Number(ms);
  if (!Number.isFinite(value) || value <= 0) return '';
  try {
    return formatDate(value);
  } catch {
    return '';
  }
}

/** Pluralized count label (e.g. `1 item`, `3 works`). */
export function countLabel(count, singular, plural = `${singular}s`) {
  const n = Math.max(0, Number(count) || 0);
  return `${n} ${n === 1 ? singular : plural}`;
}

/** Consistent error message mapping for collections/likes/history requests. */
export function listErrorMessage(error, subject) {
  const status = Number(error && error.status) || 0;
  if (status === 404) return `This ${subject} does not exist or may have been removed.`;
  if (status === 403) return `Your account does not have access to this ${subject}.`;
  if (status === 401) return 'Your session expired. Sign in again to continue.';
  return errorMessage(error, `We could not load this ${subject}. Check your connection and try again.`);
}

/** Shared page header for list views. */
export function listPageHeader({ title, subtitle = '', actions = [], back = null, className = '', headingId = '' }) {
  const nodes = [];
  if (back) nodes.push(linkButton({ href: back.href, label: back.label, icon: 'back', variant: 'text' }));
  for (const node of actions) if (node) nodes.push(node);
  return el(
    'header',
    { class: className ? `page-header ${className}` : 'page-header' },
    el(
      'div',
      { class: 'page-header-main' },
      el('h1', { class: 'page-title', id: headingId || undefined }, title),
      subtitle ? el('p', { class: 'page-subtitle' }, subtitle) : null,
    ),
    nodes.length ? el('div', { class: 'page-actions' }, ...nodes) : null,
  );
}

/**
 * Shared accessible "New collection" dialog. Collapses internal whitespace and
 * trims consistently across both Watch and Read spaces.
 */
export function openCreateCollectionDialog({
  space,
  dialogId,
  inputId,
  inputClass,
  bodyClass,
  labelClass = 'field-label',
  formClass,
  errorId,
  errorClass = 'field-error',
  hintId,
  placeholder,
  submitId,
  submitLabel = 'Create',
  cancelId,
  confirmId,
  confirmLabel = 'Create',
  onCreated,
  onCancel,
} = {}) {
  let closing = false;
  let settled = false;
  let dialogApi = null;

  const errorEl = el('p', { id: errorId, class: errorClass, role: 'alert', hidden: true });
  const input = el('input', {
    id: inputId,
    class: inputClass,
    type: 'text',
    name: 'name',
    maxlength: '64',
    placeholder,
    autocomplete: 'off',
    required: true,
    'aria-describedby': hintId,
  });
  const body = el(
    'div',
    { class: bodyClass },
    el('label', { class: labelClass, htmlFor: inputId }, 'Collection name'),
    input,
    el(
      'p',
      { class: 'field-hint', id: hintId },
      '1–64 characters. Collections are private to your account.',
    ),
    errorEl,
  );

  function showError(message) {
    errorEl.textContent = message || '';
    errorEl.hidden = !message;
    if (message) input.setAttribute('aria-invalid', 'true');
    else input.removeAttribute('aria-invalid');
  }

  function focusInput() {
    try {
      input.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  async function submit() {
    if (closing) return;
    const name = String(input.value || '')
      .replace(/\s+/g, ' ')
      .trim();
    showError('');
    if (!name) {
      showError('Enter a collection name.');
      focusInput();
      return;
    }
    if (name.length > 64) {
      showError('Collection names can be at most 64 characters.');
      focusInput();
      return;
    }
    closing = true;
    try {
      if (dialogApi && typeof dialogApi.setBusy === 'function') dialogApi.setBusy(true);
    } catch {
      /* ignore */
    }
    try {
      const created = await createCollection(name, space);
      if (!created || created.id === undefined || created.id === null) throw new Error('Invalid response');
      settled = true;
      if (dialogApi && typeof dialogApi.close === 'function') dialogApi.close();
      if (typeof onCreated === 'function') onCreated(created);
    } catch (error) {
      closing = false;
      try {
        if (dialogApi && typeof dialogApi.setBusy === 'function') dialogApi.setBusy(false);
      } catch {
        /* ignore */
      }
      const status = Number(error && error.status) || 0;
      if (status === 409) showError('A collection with that name already exists.');
      else showError(errorMessage(error, 'Could not create the collection. Please try again.'));
      focusInput();
    }
  }

  const form = el(
    'form',
    {
      class: formClass,
      novalidate: true,
      onSubmit: (event) => {
        event.preventDefault();
        void submit();
      },
    },
    body,
    el(
      'button',
      {
        type: 'submit',
        id: submitId || undefined,
        class: 'visually-hidden',
        tabindex: '-1',
        'aria-hidden': 'true',
      },
      submitLabel,
    ),
  );

  dialogApi = openDialog({
    id: dialogId,
    title: 'New collection',
    size: 'small',
    body: form,
    actions: [
      { id: cancelId, label: 'Cancel', variant: 'text' },
      {
        id: confirmId,
        label: confirmLabel,
        variant: 'filled',
        closeOnClick: false,
        onClick: () => {
          void submit();
        },
      },
    ],
    onClose: () => {
      if (!settled && typeof onCancel === 'function') onCancel();
    },
  });
  setTimeout(focusInput, 0);
  return dialogApi;
}
