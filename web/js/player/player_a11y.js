// Vundabar Web Shell — accessibility helpers for the Watch player.
//
// One polite live region announces discrete state changes (never timeupdate
// ticks), and focus helpers keep keyboard users inside the active player state
// (error card, ended actions, re-rendered track picker options).

import { el } from '../core/components.js';

/** Create a visually-hidden polite live region attached to `parent`. */
export function createAnnouncer(parent) {
  const node = el('p', {
    class: 'visually-hidden',
    id: 'player-announcer',
    role: 'status',
    'aria-live': 'polite',
    'aria-atomic': 'true',
  });
  if (parent && typeof parent.appendChild === 'function') parent.appendChild(node);
  let last = '';
  return {
    el: node,
    announce(text) {
      const value = String(text || '').trim();
      if (!value) return;
      // Re-setting identical text does not re-announce in most screen readers.
      if (value === last) node.textContent = '';
      node.textContent = value;
      last = value;
    },
    clear() {
      node.textContent = '';
      last = '';
    },
    destroy() {
      last = '';
      try {
        node.remove();
      } catch {
        /* ignore */
      }
    },
  };
}

/** Focus the first focusable descendant, or the container itself. */
export function focusFirst(container, fallback) {
  if (!container) {
    if (fallback && typeof fallback.focus === 'function') fallback.focus({ preventScroll: true });
    return false;
  }
  const target =
    (typeof container.querySelector === 'function' &&
      container.querySelector('button:not([disabled]), a[href], [tabindex="0"]:not([disabled])')) ||
    null;
  const node = target || container;
  try {
    if (typeof node.focus === 'function') {
      node.focus({ preventScroll: true });
      return document.activeElement === node;
    }
  } catch {
    /* ignore */
  }
  return false;
}

export default createAnnouncer;
