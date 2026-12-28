// Vundabar — overlay primitives: native <dialog> modals (focus trap + invoker
// restore), anchored menus, and snackbars. Publicly exported via components.js.
import { el, icon, button, appendChildren, nextId, warn, invokeCallback } from './dom.js';

/* ------------------------------------------------------------------ */
/* Dialogs (native <dialog>, modal focus trap + invoker restore)       */
/* ------------------------------------------------------------------ */
const openDialogClosers = new Set();

/**
 * Open a modal native `<dialog>` appended to `<body>`. Returns
 * `{ dialog, close(), setBusy(busy), body, actions }`.
 * actions: `[{ label, variant='tonal', id, onClick(dialogApi), closeOnClick=true }]`.
 * Async action handlers automatically disable all actions + set aria-busy; a
 * rejection is shown inline above the actions and keeps the dialog open.
 */
export function openDialog({ title, body, actions = [], size = 'medium', id, onClose, dismissible = true } = {}) {
  const dialogId = id || nextId('dialog');
  const titleId = `${dialogId}-title`;
  const invoker = document.activeElement && document.activeElement !== document.body ? document.activeElement : null;
  const sizeClass = ['small', 'medium', 'large'].includes(size) ? size : 'medium';
  const dialog = document.createElement('dialog');
  dialog.className = `dialog dialog--${sizeClass}`;
  dialog.id = dialogId;

  const headingText = title === undefined || title === null ? '' : String(title);
  let header;
  let closeBtn = null;
  if (headingText) {
    dialog.setAttribute('aria-labelledby', titleId);
    const titleEl = el('h2', { class: 'dialog-title', id: titleId }, headingText);
    closeBtn = el('button', { class: 'icon-btn dialog-close', type: 'button', 'aria-label': 'Close dialog' }, icon('close', { size: 22 }));
    header = el('div', { class: 'dialog-header' }, titleEl, closeBtn);
  } else {
    dialog.setAttribute('aria-label', 'Dialog');
    closeBtn = el('button', { class: 'icon-btn dialog-close', type: 'button', 'aria-label': 'Close dialog' }, icon('close', { size: 22 }));
    header = el('div', { class: 'dialog-header' }, closeBtn);
  }
  if (!dismissible) closeBtn.hidden = true;

  const bodyEl = el('div', { class: 'dialog-body' });
  if (body !== undefined && body !== null) appendChildren(bodyEl, [body]);
  const actionsEl = el('div', { class: 'dialog-actions' });

  let busy = false;
  let closed = false;
  let closeReason = 'programmatic';
  let errorEl = null;
  let closer = null;
  const actionRecords = [];

  function clearError() {
    if (errorEl) {
      errorEl.remove();
      errorEl = null;
    }
  }
  function showActionError(err) {
    const message = err && err.message ? String(err.message) : 'Something went wrong. Please try again.';
    clearError();
    errorEl = el(
      'div',
      { class: 'alert alert-error dialog-error', role: 'alert' },
      icon('warning', { size: 18 }),
      el('div', { class: 'alert-body' }, message),
    );
    dialog.insertBefore(errorEl, actionsEl);
    bodyEl.scrollTop = 0;
  }
  function applyBusy(value, busyButton = null) {
    busy = Boolean(value);
    if (busy) dialog.setAttribute('aria-busy', 'true');
    else dialog.removeAttribute('aria-busy');
    for (const record of actionRecords) {
      record.button.disabled = busy ? true : Boolean(record.wasDisabled);
      record.button.classList.toggle('is-busy', busy && record.button === busyButton);
    }
    if (closeBtn) closeBtn.disabled = busy;
  }
  function finalize() {
    if (closed) return;
    closed = true;
    if (closer) {
      openDialogClosers.delete(closer);
      closer = null;
    }
    if (dialog.isConnected) dialog.remove();
    if (invoker && typeof invoker.focus === 'function') {
      try {
        if (invoker.isConnected) invoker.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    }
    if (typeof onClose === 'function') {
      try {
        onClose(closeReason);
      } catch (err) {
        warn('dialog onClose failed', err);
      }
    }
  }
  function requestClose(reason = 'programmatic', { force = false } = {}) {
    if (closed) return;
    if (busy && !force) return;
    closeReason = reason;
    if (dialog.open) {
      try {
        dialog.close(reason);
      } catch {
        dialog.removeAttribute('open');
      }
    }
    finalize();
  }
  const api = {
    dialog,
    body: bodyEl,
    actions: actionsEl,
    close: () => requestClose('programmatic', { force: true }),
    setBusy: (value) => applyBusy(Boolean(value), null),
  };

  function dialogTabbables() {
    const selector = 'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
    return Array.from(dialog.querySelectorAll(selector)).filter((node) => {
      if (node.hidden || node.closest('[hidden]')) return false;
      return node.getClientRects().length > 0;
    });
  }
  dialog.addEventListener('keydown', (event) => {
    if (event.key !== 'Tab') return;
    const list = dialogTabbables();
    if (!list.length) {
      event.preventDefault();
      return;
    }
    const first = list[0];
    const last = list[list.length - 1];
    const active = document.activeElement;
    if (active === dialog || !dialog.contains(active)) {
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
      return;
    }
    if (event.shiftKey && active === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  });

  dialog.addEventListener('cancel', (event) => {
    if (!dismissible || busy) {
      event.preventDefault();
      return;
    }
    closeReason = 'escape';
  });
  dialog.addEventListener('close', () => finalize());
  dialog.addEventListener('click', (event) => {
    if (event.target === dialog && dismissible && !busy) requestClose('backdrop');
  });
  if (closeBtn) {
    closeBtn.addEventListener('click', () => {
      if (!dismissible) return;
      requestClose('close-button');
    });
  }

  const specs = Array.isArray(actions) ? actions.filter(Boolean) : [];
  for (const spec of specs) {
    const btn = button({
      label: spec.label || 'OK',
      variant: spec.variant || 'tonal',
      id: spec.id || undefined,
      className: spec.className || undefined,
      disabled: Boolean(spec.disabled),
    });
    const record = { button: btn, wasDisabled: Boolean(spec.disabled) };
    actionRecords.push(record);
    btn.addEventListener('click', () => {
      if (busy || closed) return;
      clearError();
      if (typeof spec.onClick !== 'function') {
        if (spec.closeOnClick !== false) requestClose('action');
        return;
      }
      let result;
      try {
        result = spec.onClick(api);
      } catch (err) {
        showActionError(err);
        return;
      }
      if (result && typeof result.then === 'function') {
        applyBusy(true, btn);
        Promise.resolve(result)
          .then(() => {
            if (closed) return;
            if (spec.closeOnClick === false) applyBusy(false);
            else requestClose('action', { force: true });
          })
          .catch((err) => {
            if (closed) return;
            applyBusy(false);
            showActionError(err);
          });
      } else if (spec.closeOnClick !== false) {
        requestClose('action');
      }
    });
    actionsEl.appendChild(btn);
  }

  dialog.append(header, bodyEl, actionsEl);
  document.body.appendChild(dialog);
  closer = () => requestClose('route-change', { force: true });
  openDialogClosers.add(closer);
  try {
    if (typeof dialog.showModal === 'function') dialog.showModal();
    else dialog.setAttribute('open', '');
  } catch {
    dialog.setAttribute('open', '');
  }
  try {
    const first = actionsEl.querySelector('button:not([disabled])') || (closeBtn && !closeBtn.hidden ? closeBtn : null);
    if (first) first.focus({ preventScroll: true });
  } catch {
    /* native autofocus handles it */
  }
  return api;
}

/** Close every dialog opened through `openDialog` (used on route changes). */
export function closeOpenDialogs() {
  for (const closer of Array.from(openDialogClosers)) {
    try {
      closer();
    } catch (err) {
      warn('dialog close failed', err);
    }
  }
  for (const dialog of Array.from(document.querySelectorAll('dialog.dialog'))) {
    if (dialog.isConnected && !dialog.open) dialog.remove();
  }
}

/** Promise-based confirm dialog (`confirmLabel` resolves true, cancel/Escape false). */
export function confirmDialog({ title = 'Are you sure?', message = '', confirmLabel = 'Confirm', cancelLabel = 'Cancel', danger = false } = {}) {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      resolve(Boolean(value));
    };
    const dialogApi = openDialog({
      title,
      body: message ? el('p', {}, String(message)) : undefined,
      size: 'small',
      onClose: () => finish(false),
      actions: [
        { id: 'dialog-cancel', label: cancelLabel, variant: 'text', onClick: () => finish(false) },
        { id: 'dialog-confirm', label: confirmLabel, variant: danger ? 'danger' : 'filled', onClick: () => finish(true) },
      ],
    });
    try {
      const target = dialogApi.dialog.querySelector(danger ? '#dialog-cancel' : '#dialog-confirm');
      if (target) target.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  });
}

/* ------------------------------------------------------------------ */
/* Anchored menus                                                      */
/* ------------------------------------------------------------------ */
let activeMenu = null;

/** Close the currently open anchored menu (if any). */
export function closeOpenMenu({ restoreFocus = false } = {}) {
  if (activeMenu) activeMenu.close({ restoreFocus });
}

/**
 * Open an anchored M3 menu next to `anchor`. Root: `<div class="menu" role="menu">`
 * appended to body; items `{ label, icon?, href?, onSelect?, danger?, disabled?, id?, heading?, separator? }`.
 * ArrowUp/Down/Home/End/Escape/Tab, click-outside, viewport clamping, focus
 * restore. Clicking the same anchor while open toggles it closed.
 * Options: `align` (`start`|`end`), `label`, `onClose()` (called once after the
 * menu closes, on every close path) and `anchorContainer` (an element wrapping
 * composite triggers such as split buttons; pointer presses inside it count as
 * anchor presses rather than outside clicks).
 * Returns `{ close(), menu, anchor }`.
 */
export function openMenu(anchor, items = [], { align = 'end', label = 'Menu', onClose, anchorContainer } = {}) {
  if (!anchor || typeof anchor.getBoundingClientRect !== 'function') return { close() {}, menu: null, anchor: null };
  const list = Array.isArray(items) ? items.filter(Boolean) : [];
  if (activeMenu) {
    const same = activeMenu.anchor === anchor;
    activeMenu.close({ restoreFocus: false });
    if (same) return { close() {}, menu: null, anchor, toggled: true };
  }

  const menu = el('div', { class: 'menu', role: 'menu', 'aria-label': label || 'Menu', tabindex: '-1' });
  const itemNodes = [];
  const anchorHadExpanded = anchor.hasAttribute('aria-expanded');
  const anchorPrevExpanded = anchor.getAttribute('aria-expanded');
  anchor.setAttribute('aria-expanded', 'true');

  let closed = false;
  let handle = null;

  function enabledItems() {
    return itemNodes.filter((node) => !node.disabled && node.getAttribute('aria-disabled') !== 'true');
  }
  function focusItem(index) {
    const enabled = enabledItems();
    if (!enabled.length) {
      try {
        menu.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
      return;
    }
    const target = enabled[((index % enabled.length) + enabled.length) % enabled.length];
    try {
      target.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }
  function position() {
    const rect = anchor.getBoundingClientRect();
    const menuRect = menu.getBoundingClientRect();
    const width = menuRect.width || menu.offsetWidth || 200;
    const height = menuRect.height || menu.offsetHeight || 0;
    const gap = 6;
    const margin = 8;
    const viewportW = window.innerWidth || document.documentElement.clientWidth || 1024;
    const viewportH = window.innerHeight || document.documentElement.clientHeight || 768;
    let left = align === 'start' ? rect.left : rect.right - width;
    left = Math.min(Math.max(margin, left), Math.max(margin, viewportW - width - margin));
    let top = rect.bottom + gap;
    if (top + height > viewportH - margin) {
      const above = rect.top - gap - height;
      top = above >= margin ? above : Math.max(margin, viewportH - height - margin);
    }
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
  }
  function onPointerDown(event) {
    if (closed) return;
    const target = event.target;
    const trigger = anchorContainer || anchor;
    if (target && (menu.contains(target) || trigger.contains(target))) return;
    close({ restoreFocus: false });
  }
  function onKeyDown(event) {
    if (closed) return;
    const key = event.key;
    if (key === 'Escape' || key === 'Tab') {
      event.preventDefault();
      event.stopPropagation();
      if (typeof event.stopImmediatePropagation === 'function') event.stopImmediatePropagation();
      close({ restoreFocus: true });
      return;
    }
    if (key === 'ArrowDown' || key === 'ArrowUp' || key === 'Home' || key === 'End') {
      event.preventDefault();
      event.stopPropagation();
      if (typeof event.stopImmediatePropagation === 'function') event.stopImmediatePropagation();
      const enabled = enabledItems();
      if (!enabled.length) return;
      const current = enabled.indexOf(document.activeElement);
      let next = 0;
      if (key === 'Home') next = 0;
      else if (key === 'End') next = enabled.length - 1;
      else if (key === 'ArrowDown') next = current < 0 ? 0 : (current + 1) % enabled.length;
      else next = current <= 0 ? enabled.length - 1 : current - 1;
      focusItem(next);
    }
  }
  let repositionRaf = 0;
  function onReposition() {
    if (closed || repositionRaf) return;
    repositionRaf = requestAnimationFrame(() => {
      repositionRaf = 0;
      if (!closed) position();
    });
  }
  function close({ restoreFocus = false } = {}) {
    if (closed) return;
    closed = true;
    if (repositionRaf) {
      cancelAnimationFrame(repositionRaf);
      repositionRaf = 0;
    }
    document.removeEventListener('pointerdown', onPointerDown, true);
    document.removeEventListener('mousedown', onPointerDown, true);
    window.removeEventListener('keydown', onKeyDown, true);
    window.removeEventListener('resize', onReposition);
    window.removeEventListener('scroll', onReposition, true);
    if (menu.isConnected) menu.remove();
    if (activeMenu === handle) activeMenu = null;
    if (anchorHadExpanded) anchor.setAttribute('aria-expanded', anchorPrevExpanded === null ? 'false' : anchorPrevExpanded);
    else anchor.removeAttribute('aria-expanded');
    if (restoreFocus) {
      try {
        anchor.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    }
    if (typeof onClose === 'function') {
      try {
        onClose();
      } catch (err) {
        warn('menu onClose failed', err);
      }
    }
  }

  for (const item of list) {
    if (item.separator) {
      menu.appendChild(el('div', { class: 'menu-separator', role: 'separator' }));
      continue;
    }
    if (item.heading) {
      menu.appendChild(el('div', { class: 'menu-heading' }, String(item.label ?? '')));
      continue;
    }
    const disabled = Boolean(item.disabled);
    const cls = ['menu-item'];
    if (item.danger) cls.push('menu-item--danger');
    if (item.className) cls.push(item.className);
    const content = [];
    if (item.icon) content.push(icon(item.icon, { size: 20 }));
    content.push(el('span', { class: 'menu-item-label' }, String(item.label ?? '')));
    let node;
    if (item.href && !disabled) {
      node = el('a', { class: cls.join(' '), role: 'menuitem', href: String(item.href), tabindex: '-1' }, ...content);
      if (item.id) node.id = item.id;
      node.addEventListener('click', (event) => {
        if (closed) return;
        close({ restoreFocus: false });
        if (typeof item.onSelect === 'function') invokeCallback(item.onSelect, event);
      });
    } else {
      node = el('button', { class: cls.join(' '), type: 'button', role: 'menuitem', tabindex: '-1' }, ...content);
      if (item.id) node.id = item.id;
      if (disabled) {
        node.disabled = true;
        node.setAttribute('aria-disabled', 'true');
      }
      node.addEventListener('click', () => {
        if (disabled || closed) return;
        close({ restoreFocus: true });
        if (typeof item.onSelect === 'function') invokeCallback(item.onSelect);
      });
    }
    itemNodes.push(node);
    menu.appendChild(node);
  }

  document.body.appendChild(menu);
  handle = { anchor, close, menu };
  activeMenu = handle;
  position();
  document.addEventListener('pointerdown', onPointerDown, true);
  document.addEventListener('mousedown', onPointerDown, true);
  window.addEventListener('keydown', onKeyDown, true);
  window.addEventListener('resize', onReposition, { passive: true });
  window.addEventListener('scroll', onReposition, { passive: true, capture: true });
  focusItem(0);
  return handle;
}

/* ------------------------------------------------------------------ */
/* Snackbars                                                           */
/* ------------------------------------------------------------------ */
/** Show a snackbar in `#toast-region`; auto-dismisses after `timeout` ms. */
export function showSnackbar(message, { variant = 'info', timeout = 4000, actionLabel, onAction } = {}) {
  let region = document.getElementById('toast-region');
  if (!region) {
    region = el('div', { id: 'toast-region', class: 'toast-region', role: 'status', 'aria-live': 'polite' });
    document.body.appendChild(region);
  }
  const kind = ['info', 'success', 'error'].includes(variant) ? variant : 'info';
  const iconName = kind === 'error' ? 'warning' : kind === 'success' ? 'check' : 'info';
  const node = el('div', { class: `snackbar snackbar--${kind}`, role: kind === 'error' ? 'alert' : 'status' });
  node.append(
    el('span', { class: 'snackbar-icon', 'aria-hidden': 'true' }, icon(iconName, { size: 20 })),
    el('span', { class: 'snackbar-message' }, String(message ?? '')),
  );
  let timer = 0;
  let dismissed = false;
  function dismiss() {
    if (dismissed) return;
    dismissed = true;
    if (timer) {
      clearTimeout(timer);
      timer = 0;
    }
    if (node.isConnected) node.remove();
  }
  if (actionLabel && typeof onAction === 'function') {
    node.appendChild(
      el('button', { class: 'snackbar-action', type: 'button', onClick: () => {
        dismiss();
        invokeCallback(onAction);
      } }, String(actionLabel)),
    );
  }
  const closeBtn = el('button', { class: 'icon-btn snackbar-close', type: 'button', 'aria-label': 'Dismiss notification' }, icon('close', { size: 18 }));
  closeBtn.addEventListener('click', dismiss);
  node.appendChild(closeBtn);
  region.appendChild(node);
  const ms = Number(timeout);
  if (Number.isFinite(ms) && ms > 0) timer = setTimeout(dismiss, ms);
  return { dismiss, element: node };
}

export default {
  openDialog,
  closeOpenDialogs,
  confirmDialog,
  closeOpenMenu,
  openMenu,
  showSnackbar,
};
