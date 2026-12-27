// Vundabar Reader — shared reader shell DOM (HUD, notice, offline chip,
// announcer) + small DOM focus/selection helpers.
//
// Stable ids expected by tests/audit:
//   #reader-stage, #reader-back, #reader-title, #reader-toc,
//   #reader-typography, #reader-mode, #reader-bookmark, #reader-annotations,
//   #reader-translate-toggle, #reader-zoom-in, #reader-zoom-out,
//   #reader-prev, #reader-next, #reader-page-indicator, #reader-progress,
//   #reader-pct, #reader-notice, #reader-offline-chip, #reader-announcer.
// The edge-pull overlay (#reader-edge) is created by `reader_edge_surface.js`.

import { el, icon } from '../core/components.js';

/** True when the document has a non-collapsed selection (text highlighted). */
export function hasActiveSelection() {
  try {
    const selection = window.getSelection();
    return Boolean(selection && selection.rangeCount && !selection.isCollapsed);
  } catch {
    return false;
  }
}

/** True when `target` is an editable control (keyboard shortcuts must ignore it). */
export function isEditableTarget(target) {
  if (!target || typeof target.closest !== 'function') return false;
  try {
    return Boolean(target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]'));
  } catch {
    return false;
  }
}

/** True while a native `<dialog>` is open (menus/dialogs own the keyboard). */
export function isDialogOpen() {
  try {
    return Boolean(document.querySelector('dialog[open]'));
  } catch {
    return false;
  }
}

function hudIconButton({ id, iconName, label, onClick }) {
  return el(
    'button',
    {
      type: 'button',
      id,
      class: 'reader-icon-btn',
      'aria-label': label,
      title: label,
      onClick,
    },
    icon(iconName, { size: 22 }),
  );
}

/**
 * Build the reader shell inside a fresh `#reader-stage` element (not yet
 * attached to the document; the host appends `stage` to `#view-root`).
 */
export function createReaderHud({ work = {}, kind = 'fixed_page', format = '', handlers = {} } = {}) {
  const call = (name, ...args) => {
    const fn = handlers[name];
    if (typeof fn === 'function') return fn(...args);
    return undefined;
  };

  const title = work.title || 'Work';
  const stage = el('div', {
    class: 'reader-stage',
    id: 'reader-stage',
    dataset: { readerKind: kind, offline: 'false', hudHidden: 'false' },
    role: 'region',
    'aria-label': `Reader: ${title}`,
  });

  const back = hudIconButton({
    id: 'reader-back',
    iconName: 'back',
    label: 'Back to work',
    onClick: () => call('onBack'),
  });
  const heading = el(
    'div',
    { class: 'reader-heading' },
    el('h1', { class: 'reader-title', id: 'reader-title', title }, title),
    el(
      'p',
      { class: 'reader-byline' },
      [work.author, kind === 'fixed_page' ? 'Fixed-page reader' : 'Reflowable reader', format ? String(format).toUpperCase() : '']
        .filter(Boolean)
        .join(' · '),
    ),
  );
  const offlineChip = el('div', { class: 'reader-offline-chip', id: 'reader-offline-chip', role: 'status', hidden: true }, 'Offline — reading cached copy');

  const build = (id, iconName, label, handler) => hudIconButton({ id, iconName, label, onClick: () => call(handler) });
  const btnSearch = build('reader-search', 'search', 'Search chapter (/)', 'onSearch');
  btnSearch.hidden = true;
  const btnToc = build('reader-toc', 'list', 'Contents', 'onToc');
  const btnTypography = build('reader-typography', 'settings', 'Typography', 'onTypography');
  const btnMode = hudIconButton({
    id: 'reader-mode',
    iconName: 'grid',
    label: 'Reading mode',
    onClick: () => call('onMode', btnMode),
  });
  const btnBookmark = build('reader-bookmark', 'bookmark', 'Bookmark this position', 'onBookmark');
  const btnAnnotations = build('reader-annotations', 'edit', 'Annotations', 'onAnnotations');
  let translateHandler = null;
  const translateBtn = el(
    'button',
    {
      type: 'button',
      id: 'reader-translate-toggle',
      class: 'reader-text-btn',
      'aria-pressed': 'false',
      hidden: true,
      title: 'Switch between original and translated text',
      onClick: () => {
        if (typeof translateHandler === 'function') translateHandler();
      },
    },
    'Original',
  );
  const zoomOut = hudIconButton({ id: 'reader-zoom-out', iconName: 'chevron-left', label: 'Zoom out', onClick: () => call('onZoomOut') });
  zoomOut.replaceChildren(el('span', { 'aria-hidden': 'true' }, '−'));
  zoomOut.classList.add('reader-zoom-btn');
  const zoomIn = hudIconButton({ id: 'reader-zoom-in', iconName: 'chevron-right', label: 'Zoom in', onClick: () => call('onZoomIn') });
  zoomIn.replaceChildren(el('span', { 'aria-hidden': 'true' }, '+'));
  zoomIn.classList.add('reader-zoom-btn');

  const actions = el('div', { class: 'reader-actions' });
  actions.append(btnSearch, btnToc, btnTypography, btnMode, btnBookmark, btnAnnotations, translateBtn, zoomOut, zoomIn);
  const controlNodes = new Map([
    ['search', [btnSearch]],
    ['toc', [btnToc]],
    ['typography', [btnTypography]],
    ['mode', [btnMode]],
    ['bookmark', [btnBookmark]],
    ['annotations', [btnAnnotations]],
    ['zoom', [zoomOut, zoomIn]],
  ]);
  const topHud = el('header', { class: 'reader-hud reader-hud--top' }, back, heading, offlineChip, actions);

  const body = el('div', { class: 'reader-body', id: 'reader-body' });

  const noticeTextEl = el('span', { class: 'reader-notice-text' });
  let noticeActionHandler = null;
  const noticeActionEl = el(
    'button',
    {
      type: 'button',
      class: 'btn btn--tonal btn--sm',
      onClick: () => {
        if (typeof noticeActionHandler === 'function') noticeActionHandler();
      },
    },
    'Retry',
  );
  const noticeEl = el('div', { class: 'reader-notice', id: 'reader-notice', role: 'status', hidden: true }, noticeTextEl, noticeActionEl);

  const prevBtn = hudIconButton({ id: 'reader-prev', iconName: 'chevron-left', label: 'Previous page or chapter', onClick: () => call('onPrev') });
  const nextBtn = hudIconButton({ id: 'reader-next', iconName: 'chevron-right', label: 'Next page or chapter', onClick: () => call('onNext') });
  const indicatorEl = el(
    'button',
    {
      type: 'button',
      class: 'reader-indicator reader-indicator-btn',
      id: 'reader-page-indicator',
      title: 'Jump to page (g)',
      'aria-label': 'Jump to page',
      onClick: () => call('onJumpPage'),
    },
    'Page 1 / 1',
  );
  const pctEl = el('span', { class: 'reader-pct', id: 'reader-pct' }, '0%');
  let scrubberHandler = null;
  const scrubber = el('input', {
    type: 'range',
    id: 'reader-progress',
    class: 'reader-scrubber',
    min: '0',
    max: '100',
    step: '1',
    value: '0',
    'aria-label': 'Reading progress',
  });
  scrubber.addEventListener('input', () => {
    const value = Number(scrubber.value);
    if (typeof scrubberHandler === 'function') scrubberHandler(value);
  });
  const bottomHud = el(
    'footer',
    { class: 'reader-hud reader-hud--bottom' },
    prevBtn,
    el('div', { class: 'reader-indicator-group' }, indicatorEl, pctEl),
    scrubber,
    nextBtn,
  );

  const announcer = el('div', { class: 'visually-hidden', id: 'reader-announcer', 'aria-live': 'polite', 'aria-atomic': 'true' });

  stage.append(topHud, body, noticeEl, bottomHud, announcer);

  let hudHidden = false;
  function setHudHidden(next) {
    const hidden = Boolean(next);
    if (hidden === hudHidden) return;
    hudHidden = hidden;
    stage.dataset.hudHidden = hidden ? 'true' : 'false';
    topHud.inert = hidden;
    bottomHud.inert = hidden;
    topHud.setAttribute('aria-hidden', hidden ? 'true' : 'false');
    bottomHud.setAttribute('aria-hidden', hidden ? 'true' : 'false');
  }
  function toggleHud() {
    setHudHidden(!hudHidden);
  }

  // Clicking or tapping the center band of the reading canvas retracts / restores
  // the floating top and bottom HUD bars without interfering with text selection,
  // pan/swipe gestures, dialogs, or interactive controls.
  let downX = 0;
  let downY = 0;
  let downValid = false;
  body.addEventListener('pointerdown', (event) => {
    if (event.button && event.button !== 0) {
      downValid = false;
      return;
    }
    downX = event.clientX;
    downY = event.clientY;
    downValid = true;
  });
  body.addEventListener('click', (event) => {
    if (!downValid) return;
    downValid = false;
    if (isDialogOpen() || hasActiveSelection()) return;
    const dx = Math.abs(event.clientX - downX);
    const dy = Math.abs(event.clientY - downY);
    if (dx > 10 || dy > 10) return;
    const target = event.target;
    if (
      target &&
      typeof target.closest === 'function' &&
      target.closest('a, button, input, select, textarea, label, summary, [role="button"], .novel-annot-bar, .reader-hud, .reader-notice')
    ) {
      return;
    }
    const rect = body.getBoundingClientRect();
    if (!rect.width) return;
    const relX = (event.clientX - rect.left) / rect.width;
    if (relX >= 0.25 && relX <= 0.75) {
      toggleHud();
    } else if (relX < 0.25) {
      call('onTapSide', 'left');
    } else {
      call('onTapSide', 'right');
    }
  });

  function announce(text) {
    if (!announcer) return;
    announcer.textContent = '';
    if (!text) return;
    const apply = () => {
      announcer.textContent = text;
    };
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(apply);
    else setTimeout(apply, 0);
  }

  return {
    stage,
    body,
    announcer,
    offlineChip,
    noticeEl,
    noticeActionEl,
    announce,
    setTitle(nextTitle) {
      const value = String(nextTitle || 'Work');
      const titleEl = heading.querySelector('#reader-title');
      if (titleEl) {
        titleEl.textContent = value;
        titleEl.title = value;
      }
      stage.setAttribute('aria-label', `Reader: ${value}`);
    },
    setIndicator(text) {
      indicatorEl.textContent = String(text ?? '');
    },
    setPct(value) {
      const pct = Math.max(0, Math.min(100, Math.round(Number(value) || 0)));
      pctEl.textContent = `${pct}%`;
    },
    setPrevEnabled(enabled) {
      const on = Boolean(enabled);
      prevBtn.disabled = !on;
      prevBtn.setAttribute('aria-disabled', String(!on));
    },
    setNextEnabled(enabled) {
      const on = Boolean(enabled);
      nextBtn.disabled = !on;
      nextBtn.setAttribute('aria-disabled', String(!on));
    },
    setScrubber({ max = 100, value = 0, step = 1, label = 'Reading progress', onInput = null } = {}) {
      scrubber.max = String(Math.max(0, Number(max) || 0));
      scrubber.step = String(Number(step) || 1);
      scrubber.value = String(Math.max(0, Math.min(Number(scrubber.max), Number(value) || 0)));
      if (label) scrubber.setAttribute('aria-label', label);
      scrubberHandler = typeof onInput === 'function' ? onInput : null;
    },
    setScrubberValue(value) {
      try {
        if (document.activeElement === scrubber) return;
      } catch {
        /* ignore */
      }
      const next = String(Math.max(0, Math.min(Number(scrubber.max) || 0, Number(value) || 0)));
      if (scrubber.value !== next) scrubber.value = next;
    },
    setControls(partial = {}) {
      for (const [name, visible] of Object.entries(partial || {})) {
        const nodes = controlNodes.get(name);
        if (!nodes) continue;
        for (const node of nodes) node.hidden = !visible;
      }
    },
    setTranslateState({ visible = false, translated = false } = {}) {
      translateBtn.hidden = !visible;
      translateBtn.textContent = translated ? 'Translated' : 'Original';
      translateBtn.setAttribute('aria-pressed', translated ? 'true' : 'false');
      const label = translated ? 'Showing translated text — switch to original' : 'Showing original text — switch to translated';
      translateBtn.setAttribute('aria-label', label);
      translateBtn.title = label;
    },
    onTranslateToggle(fn) {
      translateHandler = typeof fn === 'function' ? fn : null;
    },
    showNotice(message, { actionLabel = 'Retry', onAction = null } = {}) {
      noticeTextEl.textContent = String(message || '');
      noticeActionHandler = typeof onAction === 'function' ? onAction : null;
      noticeActionEl.hidden = !noticeActionHandler;
      if (noticeActionHandler) noticeActionEl.textContent = actionLabel;
      noticeEl.hidden = false;
    },
    hideNotice() {
      noticeEl.hidden = true;
      noticeActionHandler = null;
    },
    setOfflineChip(visible) {
      offlineChip.hidden = !visible;
      stage.dataset.offline = visible ? 'true' : 'false';
    },
    setHudHidden,
    toggleHud,
    isHudHidden: () => hudHidden,
  };
}

export default createReaderHud;
