// Vundabar — low-level DOM builders shared by the component modules:
// `el()` (never parses HTML), sprite `icon()`, M3 `button()` / `linkButton()`
// and busy-state toggling. Exported publicly through components.js.

const SVG_NS = 'http://www.w3.org/2000/svg';
let uidCounter = 0;

function nextId(prefix = 'vnd') {
  uidCounter += 1;
  return `${prefix}-${uidCounter}`;
}

function warn(label, err) {
  console.warn(`[vundabar] ${label}:`, err && err.message ? err.message : err);
}

function appendChildren(node, children) {
  for (const child of children) {
    if (child === null || child === undefined || child === false || child === true) continue;
    if (Array.isArray(child)) {
      appendChildren(node, child);
    } else if (typeof child === 'string' || typeof child === 'number') {
      node.appendChild(document.createTextNode(String(child)));
    } else if (child && child.nodeType) {
      node.appendChild(child);
    } else {
      node.appendChild(document.createTextNode(String(child)));
    }
  }
}

function applyAttrs(node, attrs) {
  for (const [key, raw] of Object.entries(attrs || {})) {
    if (raw === null || raw === undefined || raw === false) continue;
    if (key === 'class' || key === 'className') {
      const cls = Array.isArray(raw) ? raw.filter(Boolean).join(' ') : String(raw);
      if (cls) node.setAttribute('class', cls);
      continue;
    }
    if (key === 'dataset' && raw && typeof raw === 'object') {
      for (const [dk, dv] of Object.entries(raw)) {
        if (dv !== null && dv !== undefined) node.dataset[dk] = String(dv);
      }
      continue;
    }
    if (key === 'style' && raw && typeof raw === 'object') {
      for (const [sk, sv] of Object.entries(raw)) {
        if (sv === null || sv === undefined) continue;
        if (sk.startsWith('--') || sk.includes('-')) node.style.setProperty(sk, String(sv));
        else node.style[sk] = String(sv);
      }
      continue;
    }
    if (key === 'children') {
      appendChildren(node, Array.isArray(raw) ? raw : [raw]);
      continue;
    }
    if (/^on[A-Za-z]/.test(key) && typeof raw === 'function') {
      node.addEventListener(key.slice(2).toLowerCase(), raw);
      continue;
    }
    if (key === 'htmlFor' || key === 'for') {
      node.setAttribute('for', String(raw));
      continue;
    }
    if (key === 'tabIndex') {
      node.setAttribute('tabindex', String(raw));
      continue;
    }
    if (key === 'value') {
      if ('value' in node) node.value = raw === null || raw === undefined ? '' : String(raw);
      else node.setAttribute('value', String(raw));
      continue;
    }
    if (key === 'checked' || key === 'disabled' || key === 'selected' || key === 'multiple' || key === 'readOnly' || key === 'required' || key === 'hidden' || key === 'autofocus' || key === 'open') {
      const prop = key === 'readOnly' ? 'readOnly' : key;
      if (prop in node) node[prop] = Boolean(raw);
      else if (raw) node.setAttribute(key.toLowerCase(), '');
      continue;
    }
    if (key === 'textContent') {
      node.textContent = String(raw);
      continue;
    }
    if (typeof raw === 'boolean') {
      if (raw) node.setAttribute(key, '');
      continue;
    }
    node.setAttribute(key, String(raw));
  }
}

/**
 * Create an element: `el(tag, attrs = {}, ...children)`.
 * attrs: class/className, id, dataset, style object (CSSOM only), aria-* / role,
 * on* handlers (`onClick`, `onclick`, `onKeyDown`...), htmlFor, tabIndex,
 * value/checked/disabled/required/hidden/..., href/type/title/placeholder...
 * children: Node | string | number | array | null. Never parses HTML.
 */
export function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  let rest = children;
  let resolved = attrs;
  if (resolved === null || resolved === undefined || typeof resolved !== 'object' || resolved.nodeType || Array.isArray(resolved)) {
    rest = [resolved, ...children];
    resolved = {};
  }
  applyAttrs(node, resolved);
  appendChildren(node, rest);
  return node;
}

/**
 * Inline sprite icon: `<svg class="icon"><use href="#icon-NAME">`. Unknown
 * names fall back to `info`; sized with the `--vnd-icon-size` CSS var (CSSOM).
 */
export function icon(name, { size = 24, label = '', className = '' } = {}) {
  const clean = typeof name === 'string' ? name.replace(/[^a-z0-9-]/gi, '') : 'info';
  const exists = typeof document !== 'undefined' && document.getElementById(`icon-${clean}`);
  const symbol = exists ? clean : 'info';
  const numeric = Number(size);
  const px = Number.isFinite(numeric) && numeric > 0 ? Math.min(96, Math.max(8, numeric)) : 24;
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('class', className ? `icon ${className}` : 'icon');
  svg.style.setProperty('--vnd-icon-size', `${px}px`);
  svg.setAttribute('focusable', 'false');
  if (label) {
    svg.setAttribute('role', 'img');
    svg.setAttribute('aria-label', String(label));
    svg.setAttribute('aria-hidden', 'false');
  } else {
    svg.setAttribute('aria-hidden', 'true');
  }
  const use = document.createElementNS(SVG_NS, 'use');
  use.setAttribute('href', `#icon-${symbol}`);
  svg.appendChild(use);
  return svg;
}

const BUTTON_VARIANTS = new Set(['filled', 'tonal', 'outlined', 'text', 'danger']);

function buttonClass(variant, extra) {
  const cls = ['btn', `btn--${BUTTON_VARIANTS.has(variant) ? variant : 'filled'}`];
  if (extra) cls.push(extra);
  return cls.join(' ');
}

/** M3 button: `{ label, icon, variant='filled'|'tonal'|'outlined'|'text'|'danger', onClick, ... }`. */
export function button({ label, icon: iconName, variant = 'filled', onClick, type = 'button', ariaLabel, disabled = false, id, className, title, action, dataset, pressed = null } = {}) {
  const iconOnly = !label && Boolean(iconName);
  const attrs = { class: buttonClass(variant, [iconOnly ? 'btn--icon' : '', className].filter(Boolean).join(' ')) };
  attrs.type = type || 'button';
  if (id) attrs.id = id;
  if (title) attrs.title = title;
  if (ariaLabel) attrs['aria-label'] = ariaLabel;
  else if (iconOnly) attrs['aria-label'] = title || action || iconName;
  if (disabled) attrs.disabled = true;
  if (pressed !== null && pressed !== undefined) attrs['aria-pressed'] = pressed ? 'true' : 'false';
  const data = dataset && typeof dataset === 'object' ? { ...dataset } : {};
  if (action) data.action = action;
  if (Object.keys(data).length) attrs.dataset = data;
  const content = [];
  if (iconName) content.push(icon(iconName, { size: 18 }));
  if (label !== undefined && label !== null && label !== '') content.push(el('span', { class: 'btn-label' }, label));
  const node = el('button', attrs, ...content);
  if (typeof onClick === 'function') node.addEventListener('click', onClick);
  return node;
}

/** Link styled as an M3 button (`<a class="btn btn--variant">`). */
export function linkButton({ href, label, icon: iconName, variant = 'tonal', className, id, ariaLabel, title } = {}) {
  const iconOnly = !label && Boolean(iconName);
  const attrs = {
    class: buttonClass(variant, [iconOnly ? 'btn--icon' : '', className].filter(Boolean).join(' ')),
    href: href || '#',
  };
  if (id) attrs.id = id;
  if (title) attrs.title = title;
  if (ariaLabel) attrs['aria-label'] = ariaLabel;
  else if (iconOnly) attrs['aria-label'] = title || label || iconName;
  const content = [];
  if (iconName) content.push(icon(iconName, { size: 18 }));
  if (label !== undefined && label !== null && label !== '') content.push(el('span', { class: 'btn-label' }, label));
  return el('a', attrs, ...content);
}

/** Swap a button into a busy/disabled state while preserving its original content. */
export function setButtonBusy(btn, busy, busyLabel = 'Working…') {
  if (!btn) return;
  if (busy) {
    if (btn.dataset.vndBusy === '1') return;
    btn.dataset.vndBusy = '1';
    btn._vndBusyNodes = Array.from(btn.childNodes).map((node) => node.cloneNode(true));
    btn._vndBusyDisabled = Boolean(btn.disabled);
    btn._vndBusyAria = btn.getAttribute('aria-busy');
    btn.classList.add('is-busy');
    btn.setAttribute('aria-busy', 'true');
    if ('disabled' in btn) btn.disabled = true;
    else btn.setAttribute('aria-disabled', 'true');
    while (btn.firstChild) btn.removeChild(btn.firstChild);
    btn.appendChild(el('span', { class: 'btn-label' }, busyLabel));
  } else {
    if (btn.dataset.vndBusy !== '1') return;
    delete btn.dataset.vndBusy;
    btn.classList.remove('is-busy');
    if (btn._vndBusyAria === null || btn._vndBusyAria === undefined) btn.removeAttribute('aria-busy');
    else btn.setAttribute('aria-busy', btn._vndBusyAria);
    if ('disabled' in btn) btn.disabled = Boolean(btn._vndBusyDisabled);
    else btn.removeAttribute('aria-disabled');
    while (btn.firstChild) btn.removeChild(btn.firstChild);
    for (const node of btn._vndBusyNodes || []) btn.appendChild(node);
    btn._vndBusyNodes = null;
  }
}

function invokeCallback(fn, ...args) {
  if (typeof fn !== 'function') return undefined;
  try {
    const result = fn(...args);
    if (result && typeof result.catch === 'function') result.catch((err) => warn('menu action failed', err));
    return result;
  } catch (err) {
    warn('menu action failed', err);
    return undefined;
  }
}

function runAction(fn, ...args) {
  if (typeof fn !== 'function') return;
  try {
    const result = fn(...args);
    if (result && typeof result.catch === 'function') result.catch((err) => warn('state action failed', err));
  } catch (err) {
    warn('state action failed', err);
  }
}

export function isEditableTarget(target) {
  if (!target) return false;
  if (typeof target.closest === 'function') {
    try {
      if (target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]')) return true;
    } catch {
      /* ignore */
    }
  }
  const tag = target.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  return Boolean(target.isContentEditable);
}

/** True while a native modal `<dialog>` is open. */
export function isDialogOpen() {
  try {
    return typeof document !== 'undefined' && Boolean(document.querySelector('dialog[open]'));
  } catch {
    return false;
  }
}

/** True while a native `<dialog>` or an anchored `.menu[role="menu"]` is open. */
export function isOverlayOpen() {
  try {
    return typeof document !== 'undefined' && Boolean(document.querySelector('dialog[open], .menu[role="menu"]'));
  } catch {
    return false;
  }
}

const FOCUSABLE_SELECTOR =
  'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Visible, enabled, tabbable descendants inside `container`. */
export function getFocusableElements(container) {
  if (!container || typeof container.querySelectorAll !== 'function') return [];
  return Array.from(container.querySelectorAll(FOCUSABLE_SELECTOR)).filter((node) => {
    if (node.hidden || (typeof node.closest === 'function' && node.closest('[hidden]'))) return false;
    return typeof node.getClientRects === 'function' ? node.getClientRects().length > 0 : true;
  });
}

/** Trap `Tab`/`Shift+Tab` inside `container`. Returns true when handled. */
export function trapFocusTab(event, container) {
  if (!event || event.key !== 'Tab' || !container) return false;
  const list = getFocusableElements(container);
  if (!list.length) {
    event.preventDefault();
    return true;
  }
  const first = list[0];
  const last = list[list.length - 1];
  const active = document.activeElement;
  const outside = active === container || !container.contains(active);
  if (event.shiftKey && (active === first || outside)) {
    event.preventDefault();
    last.focus();
    return true;
  }
  if (!event.shiftKey && (active === last || outside)) {
    event.preventDefault();
    first.focus();
    return true;
  }
  return false;
}

export { nextId, warn, appendChildren, invokeCallback, runAction };

export default {
  el,
  icon,
  button,
  linkButton,
  setButtonBusy,
  invokeCallback,
  runAction,
  isEditableTarget,
  isDialogOpen,
  isOverlayOpen,
  getFocusableElements,
  trapFocusTab,
};
