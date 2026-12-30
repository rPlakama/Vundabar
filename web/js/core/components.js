// Vundabar — shared Material 3 DOM primitives (web-contract §4). Every view
// imports dialogs, menus, snackbars, cards, buttons, tabs, skeletons and
// empty/error states from here. Strict CSP: DOM APIs only, no innerHTML with
// data, no inline style attributes authored in markup (CSSOM vars for geometry).
//
// Implementation is split for modularity: dom.js (el/icon/buttons), overlays.js
// (dialog/menu/snackbar), virtual_grid.js (virtualGrid); this file re-exports
// them and defines cards, shelves, chips, tabs, fields, states and formatters.
import { el, icon, button, linkButton, setButtonBusy, runAction, nextId, warn } from './dom.js';
import { openDialog, closeOpenDialogs, confirmDialog, openMenu, closeOpenMenu, showSnackbar } from './overlays.js';
import { virtualGrid } from './virtual_grid.js';

export { el, icon, button, linkButton, setButtonBusy } from './dom.js';
export { openDialog, closeOpenDialogs, confirmDialog, openMenu, closeOpenMenu, showSnackbar } from './overlays.js';
export { virtualGrid } from './virtual_grid.js';

function wrapSplit(
  main,
  { variant = 'filled', menuItems = [], menuLabel = 'More actions', disabled = false, mainOpensMenu = false } = {},
) {
  const toggle = el(
    'button',
    {
      type: 'button',
      class: `btn btn--${variant} split-btn-toggle`,
      'aria-haspopup': 'menu',
      'aria-expanded': 'false',
      'aria-label': menuLabel,
      title: menuLabel,
      disabled: disabled || undefined,
    },
    icon('chevron-down', { size: 18 }),
  );
  let wrap = null;
  function setExpanded(open) {
    toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
    if (mainOpensMenu) main.setAttribute('aria-expanded', open ? 'true' : 'false');
  }
  function openSplitMenu(event) {
    if (event) {
      event.preventDefault();
      event.stopPropagation();
    }
    const items = typeof menuItems === 'function' ? menuItems() : menuItems;
    if (!Array.isArray(items) || !items.length) return;
    setExpanded(true);
    openMenu(toggle, items, {
      align: 'end',
      label: menuLabel,
      // Only menu-only splits need the whole container treated as the trigger;
      // link/action leaders keep the old click-outside-close behavior.
      anchorContainer: mainOpensMenu ? wrap : undefined,
      onClose: () => setExpanded(false),
    });
  }
  toggle.addEventListener('click', openSplitMenu);
  if (mainOpensMenu) {
    // Menu-only split (e.g. Read detail's Actions): the leading button opens
    // the same menu as the trailing chevron and mirrors its ARIA state.
    main.setAttribute('aria-haspopup', 'menu');
    main.setAttribute('aria-expanded', 'false');
    main.addEventListener('click', openSplitMenu);
  }
  wrap = el('div', { class: 'split-btn' }, main, toggle);
  wrap.mainLink = main;
  wrap.mainBtn = main;
  wrap.toggleBtn = toggle;
  return wrap;
}

/** Material 3 Expressive split link button (primary link + chevron menu). */
export function splitLinkButton({
  href = '#',
  label = '',
  icon: iconName,
  variant = 'filled',
  id,
  className = '',
  ariaLabel,
  menuItems = [],
  menuLabel = 'More actions',
} = {}) {
  const main = linkButton({ href, label, icon: iconName, variant, id, className: `split-btn-main ${className}`.trim() });
  if (ariaLabel) main.setAttribute('aria-label', ariaLabel);
  return wrapSplit(main, { variant, menuItems, menuLabel });
}

/**
 * Material 3 Expressive split button (primary button + chevron menu).
 * `mainOpensMenu: true` makes the leading button open the same menu as the
 * trailing chevron (for menu-only splits); it replaces `onClick` and both
 * triggers share `aria-haspopup`/`aria-expanded` state.
 */
export function splitButton({
  label = '',
  icon: iconName,
  variant = 'tonal',
  id,
  className = '',
  ariaLabel,
  title,
  disabled = false,
  onClick,
  menuItems = [],
  menuLabel = 'More actions',
  mainOpensMenu = false,
} = {}) {
  const main = button({
    label,
    icon: iconName,
    variant,
    id,
    className: `split-btn-main ${className}`.trim(),
    disabled,
    onClick: mainOpensMenu ? undefined : onClick,
  });
  if (ariaLabel) main.setAttribute('aria-label', ariaLabel);
  if (title) main.setAttribute('title', title);
  return wrapSplit(main, { variant, menuItems, menuLabel, disabled, mainOpensMenu });
}

/** Skeleton block (`grid | shelf | detail | table | text`), aria-hidden. */
export function renderSkeleton({ kind = 'grid', count = 6 } = {}) {
  const safeKind = ['grid', 'shelf', 'detail', 'table', 'text'].includes(kind) ? kind : 'grid';
  const n = Number.isFinite(Number(count)) ? Math.min(24, Math.max(1, Math.trunc(Number(count)))) : 6;
  const root = el('div', { class: `skeleton skeleton--${safeKind}`, 'aria-hidden': 'true', role: 'presentation' });
  if (safeKind === 'grid') {
    for (let i = 0; i < n; i += 1) {
      root.appendChild(el('div', { class: 'skeleton-card' },
        el('div', { class: 'skeleton skeleton-poster' }),
        el('div', { class: 'skeleton skeleton-line' }),
        el('div', { class: 'skeleton skeleton-line skeleton-line--short' }),
      ));
    }
  } else if (safeKind === 'shelf') {
    root.appendChild(el('div', { class: 'skeleton skeleton-title' }));
    const row = el('div', { class: 'skeleton-row' });
    for (let i = 0; i < n; i += 1) {
      row.appendChild(el('div', { class: 'skeleton-card' },
        el('div', { class: 'skeleton skeleton-poster' }),
        el('div', { class: 'skeleton skeleton-line' }),
        el('div', { class: 'skeleton skeleton-line skeleton-line--short' }),
      ));
    }
    root.appendChild(row);
  } else if (safeKind === 'detail') {
    root.appendChild(el('div', { class: 'skeleton skeleton-hero' }));
    root.appendChild(el('div', { class: 'skeleton skeleton-title' }));
    for (let i = 0; i < Math.min(n, 5); i += 1) root.appendChild(el('div', { class: 'skeleton skeleton-line' }));
  } else if (safeKind === 'table') {
    for (let i = 0; i < n; i += 1) root.appendChild(el('div', { class: 'skeleton skeleton-row-line' }));
  } else {
    for (let i = 0; i < n; i += 1) root.appendChild(el('div', { class: `skeleton skeleton-line${i === n - 1 ? ' skeleton-line--short' : ''}` }));
  }
  return root;
}

/** Empty-state block (role=status) with optional icon, copy and actions. */
export function emptyState({ icon: iconName = 'info', title, message, actionLabel, onAction, secondaryLabel, onSecondary, level = 2 } = {}) {
  const root = el('div', { class: 'empty-state', role: 'status' });
  root.appendChild(el('span', { class: 'empty-state-icon', 'aria-hidden': 'true' }, icon(iconName, { size: 28 })));
  const headingTag = level === 1 ? 'h1' : 'h2';
  if (title) root.appendChild(el(headingTag, { class: 'empty-state-title' }, String(title)));
  if (message) root.appendChild(el('p', { class: 'empty-state-message' }, String(message)));
  const actions = [];
  if (actionLabel) {
    actions.push(button({ label: actionLabel, variant: 'filled', onClick: () => runAction(onAction) }));
  }
  if (secondaryLabel) {
    actions.push(button({ label: secondaryLabel, variant: 'outlined', onClick: () => runAction(onSecondary) }));
  }
  if (actions.length) root.appendChild(el('div', { class: 'empty-state-actions' }, ...actions));
  return root;
}

/** Actionable error block (role=alert) with a Retry button when `retry` is given. */
export function errorState({ title = 'Something went wrong', message = '', retry, retryLabel = 'Retry', level = 2 } = {}) {
  const root = el('div', { class: 'error-state', role: 'alert' });
  root.appendChild(el('span', { class: 'error-state-icon', 'aria-hidden': 'true' }, icon('warning', { size: 28 })));
  const headingTag = level === 1 ? 'h1' : 'h2';
  root.appendChild(el(headingTag, { class: 'error-state-title' }, String(title || 'Something went wrong')));
  if (message) root.appendChild(el('p', { class: 'error-state-message' }, String(message)));
  if (typeof retry === 'function') {
    root.appendChild(el('div', { class: 'error-state-actions' },
      button({ label: retryLabel, icon: 'refresh', variant: 'filled', onClick: () => runAction(retry) }),
    ));
  }
  return root;
}

/* ------------------------------------------------------------------ */
/* Chips and tabs                                                      */
/* ------------------------------------------------------------------ */
/** Filter/toggle chip: `<button class="chip" aria-pressed>` or `<a class="chip" href>`. */
export function chip({ label, selected = false, onClick, removable = false, onRemove, href, icon: iconName } = {}) {
  const labelText = label === undefined || label === null ? '' : String(label);
  const content = [];
  if (iconName) content.push(icon(iconName, { size: 18 }));
  if (labelText) content.push(el('span', { class: 'chip-label-text' }, labelText));
  if (removable) {
    const root = el('span', { class: 'chip chip--removable' });
    if (href) {
      root.appendChild(el('a', { class: 'chip-label', href: String(href), onClick: typeof onClick === 'function' ? onClick : undefined }, ...content));
    } else if (typeof onClick === 'function') {
      root.appendChild(el('button', { class: 'chip-label', type: 'button', 'aria-pressed': selected ? 'true' : 'false', onClick }, ...content));
    } else {
      root.appendChild(el('span', { class: 'chip-label' }, ...content));
    }
    const removeBtn = el('button', { class: 'chip-remove', type: 'button', 'aria-label': `Remove ${labelText || 'filter'}` }, icon('close', { size: 18 }));
    if (typeof onRemove === 'function') removeBtn.addEventListener('click', onRemove);
    root.appendChild(removeBtn);
    return root;
  }
  if (href) {
    return el('a', { class: 'chip', href: String(href), onClick: typeof onClick === 'function' ? onClick : undefined }, ...content);
  }
  return el('button', { class: 'chip', type: 'button', 'aria-pressed': selected ? 'true' : 'false', onClick: typeof onClick === 'function' ? onClick : undefined }, ...content);
}

/**
 * M3 primary tabs: root `<div class="tabs" role="tablist" id="...">` with
 * roving-tabindex `button.tab[role=tab]` children; ArrowLeft/Right/Home/End
 * change focus+selection, Enter/Space select. `onSelect(id, item)`.
 */
export function tabs({ items = [], active, onSelect, label = 'Sections', id } = {}) {
  const list = (Array.isArray(items) ? items : [])
    .filter(Boolean)
    .map((item, index) => ({
      id: String(item.id ?? item.value ?? index),
      label: item.label ?? item.title ?? '',
      badge: item.badge,
    }));
  const rootId = id || nextId('tabs');
  let activeId = active !== undefined && active !== null ? String(active) : (list[0] ? list[0].id : null);
  if (activeId !== null && !list.some((item) => item.id === activeId)) activeId = list[0] ? list[0].id : null;
  const root = el('div', { class: 'tabs', role: 'tablist', id: rootId, 'aria-label': label || 'Sections' });
  const entries = [];

  function select(nextId, { focus = false, emit = true } = {}) {
    activeId = nextId;
    for (const entry of entries) {
      const isActive = entry.item.id === activeId;
      entry.btn.setAttribute('aria-selected', isActive ? 'true' : 'false');
      entry.btn.setAttribute('tabindex', isActive ? '0' : '-1');
      entry.btn.classList.toggle('is-active', isActive);
      if (isActive && focus) {
        try {
          entry.btn.focus({ preventScroll: true });
        } catch {
          /* ignore */
        }
      }
    }
    if (emit && typeof onSelect === 'function') {
      const item = list.find((entry) => entry.id === activeId);
      runAction(onSelect, activeId, item);
    }
  }

  for (const item of list) {
    const btn = el('button', {
      class: 'tab',
      type: 'button',
      role: 'tab',
      id: `${rootId}-tab-${item.id}`,
      'aria-selected': item.id === activeId ? 'true' : 'false',
      tabindex: item.id === activeId ? '0' : '-1',
      'data-tab': item.id,
    }, el('span', { class: 'tab-label' }, String(item.label ?? item.id)));
    if (item.badge !== undefined && item.badge !== null && item.badge !== '') {
      btn.appendChild(el('span', { class: 'tab-badge' }, String(item.badge)));
    }
    btn.addEventListener('click', () => select(item.id, { emit: true }));
    entries.push({ item, btn });
    root.appendChild(btn);
  }

  root.addEventListener('keydown', (event) => {
    if (!entries.length) return;
    const current = entries.findIndex((entry) => entry.btn === document.activeElement);
    if (current < 0) return;
    let next = current;
    if (event.key === 'ArrowRight') next = (current + 1) % entries.length;
    else if (event.key === 'ArrowLeft') next = (current - 1 + entries.length) % entries.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = entries.length - 1;
    else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      select(entries[current].item.id, { focus: true });
      return;
    } else {
      return;
    }
    event.preventDefault();
    select(entries[next].item.id, { focus: true });
  });

  return root;
}

/* ------------------------------------------------------------------ */
/* Media card, shelf, virtual grid                                     */
/* ------------------------------------------------------------------ */
export function initials(title, fallback = 'Read') {
  const words = String(title || '').trim().split(/\s+/).filter(Boolean);
  if (!words.length) return fallback;
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
}

function monogram(title, fallbackLabel, kind) {
  if (fallbackLabel !== undefined && fallbackLabel !== null && String(fallbackLabel).trim()) {
    return String(fallbackLabel).trim().slice(0, 4);
  }
  return initials(title, kind === 'read' ? 'Read' : 'Watch');
}

/** Synchronize aria/title/class/icon state on a favorite toggle button (American spelling). */
export function setFavoriteButtonState(btn, fav, title = '') {
  if (!btn || typeof btn.setAttribute !== 'function') return;
  const on = Boolean(fav);
  const name = title ? String(title).trim() : '';
  btn.setAttribute('aria-pressed', on ? 'true' : 'false');
  btn.setAttribute(
    'aria-label',
    name
      ? (on ? `Remove ${name} from favorites` : `Add ${name} to favorites`)
      : (on ? 'Remove from favorites' : 'Add to favorites'),
  );
  btn.setAttribute('title', on ? 'Remove from favorites' : 'Add to favorites');
  if (btn.classList && typeof btn.classList.toggle === 'function') {
    btn.classList.toggle('is-favorite', on);
  }
  const use = typeof btn.querySelector === 'function' ? btn.querySelector('use') : null;
  if (use && typeof use.setAttribute === 'function') {
    use.setAttribute('href', on ? '#icon-heart-filled' : '#icon-heart');
  } else if (typeof btn.replaceChildren === 'function') {
    btn.replaceChildren(icon(on ? 'heart-filled' : 'heart', { size: 20 }));
  }
}

/**
 * Media card: `<a class="media-card" href>` with a fixed 2:3 poster area.
 * Never requests artwork when `posterUrl` is falsy; a failing image hides and
 * reveals the monogram fallback. Optional favorite button (stops navigation),
 * progress bar (0 < pct < 100), watched/badge pill.
 */
export function mediaCard({
  href,
  coverHref,
  coverLabel,
  title,
  subtitle,
  posterUrl,
  paletteSeed,
  progressPct,
  badge,
  favorite,
  onFavorite,
  kind = 'watch',
  fallbackLabel,
} = {}) {
  const titleText = title === undefined || title === null || title === '' ? (fallbackLabel || 'Untitled') : String(title);
  const splitTarget = Boolean(coverHref && coverHref !== href);
  const card = splitTarget
    ? el('article', { class: `media-card media-card--${kind === 'read' ? 'read' : 'watch'} media-card--split` })
    : el('a', { class: `media-card media-card--${kind === 'read' ? 'read' : 'watch'}`, href: href || '#' });
  if (paletteSeed !== undefined && paletteSeed !== null) card.dataset.paletteSeed = String(paletteSeed);
  const poster = splitTarget
    ? el('a', { class: 'media-card-poster media-card-cover-link', href: String(coverHref), 'aria-label': coverLabel || `Read ${titleText}` })
    : el('span', { class: 'media-card-poster' });
  const fallback = el('span', { class: 'media-card-fallback', 'aria-hidden': 'true' }, monogram(titleText, fallbackLabel, kind));
  poster.appendChild(fallback);
  if (posterUrl) {
    const img = el('img', { src: String(posterUrl), alt: '', loading: 'lazy', decoding: 'async' });
    img.addEventListener('load', () => {
      fallback.hidden = true;
    });
    img.addEventListener('error', () => {
      img.hidden = true;
      fallback.hidden = false;
    });
    poster.appendChild(img);
  }

  const pct = Number(progressPct);
  const pctFinite = progressPct !== null && progressPct !== undefined && Number.isFinite(pct);
  const completedPct = pctFinite && pct >= 99.5;
  const hasProgress = pctFinite && pct > 0 && !completedPct;
  let badgeText = badge !== undefined && badge !== null && badge !== '' ? String(badge) : '';
  if (!badgeText && completedPct) badgeText = kind === 'read' ? 'Read' : 'Watched';
  if (badgeText) {
    const done = /\b(watched|read)\b/i.test(badgeText);
    poster.appendChild(el('span', { class: 'media-card-badge' }, done ? icon('check', { size: 14 }) : null, badgeText));
  }
  if (hasProgress) {
    const clamped = Math.min(100, Math.max(0, pct));
    const track = el('span', {
      class: 'media-card-progress',
      role: 'progressbar',
      'aria-label': `Progress for ${titleText}`,
      'aria-valuemin': '0',
      'aria-valuemax': '100',
      'aria-valuenow': String(Math.round(clamped)),
    });
    const fill = el('span', { class: 'media-card-progress-fill' });
    fill.style.setProperty('--vnd-progress', `${clamped.toFixed(1)}%`);
    track.appendChild(fill);
    poster.appendChild(track);
  }
  let favBtn = null;
  if (typeof onFavorite === 'function') {
    const isFav = Boolean(favorite);
    favBtn = el('button', { class: 'media-card-favorite', type: 'button' }, icon(isFav ? 'heart-filled' : 'heart', { size: 20 }));
    setFavoriteButtonState(favBtn, isFav, titleText);
    let favInFlight = false;
    favBtn.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      if (favInFlight) return;
      const previous = favBtn.getAttribute('aria-pressed') === 'true';
      const next = !previous;
      setFavoriteButtonState(favBtn, next, titleText);
      const revert = () => setFavoriteButtonState(favBtn, previous, titleText);
      let result;
      try {
        result = onFavorite(next, event);
      } catch (err) {
        revert();
        warn('favorite action failed', err);
        return;
      }
      if (result && typeof result.then === 'function') {
        favInFlight = true;
        result.then(
          (val) => {
            if (val === false) revert();
          },
          (err) => {
            revert();
            warn('favorite action failed', err);
          },
        ).finally(() => {
          favInFlight = false;
        });
      }
    });
  }

  const posterNode = splitTarget
    ? el('div', { class: 'media-card-poster-wrap' }, poster, favBtn)
    : (favBtn && poster.appendChild(favBtn), poster);
  const body = splitTarget
    ? el('a', { class: 'media-card-body media-card-title-link', href: href || '#' }, el('span', { class: 'media-card-title' }, titleText))
    : el('span', { class: 'media-card-body' }, el('span', { class: 'media-card-title' }, titleText));
  if (subtitle !== undefined && subtitle !== null && subtitle !== '') {
    body.appendChild(el('span', { class: 'media-card-subtitle' }, String(subtitle)));
  }
  card.append(posterNode, body);
  return card;
}

/**
 * Horizontal shelf: heading + optional "See all" link + scroll track of
 * rendered items. `items` empty without `emptyState` => hidden section.
 */
export function shelf({ title, href, items = [], renderItem, emptyState: emptyNode, id } = {}) {
  const list = Array.isArray(items) ? items : [];
  const root = el('section', { class: 'shelf' });
  if (id) root.id = id;
  if (!list.length && !emptyNode) {
    root.hidden = true;
    return root;
  }
  if (title || href) {
    const header = el('div', { class: 'shelf-header' });
    if (title) {
      const heading = el('h2', { class: 'shelf-title' });
      if (href) {
        heading.appendChild(el('a', { class: 'shelf-title-link', href: String(href) }, String(title), icon('chevron-right', { size: 20 })));
      } else {
        heading.textContent = String(title);
      }
      header.appendChild(heading);
    }
    if (href) header.appendChild(el('a', { class: 'shelf-more', href: String(href) }, 'See all', icon('chevron-right', { size: 18 })));
    root.appendChild(header);
  }
  if (list.length) {
    const track = el('div', { class: 'shelf-track' });
    list.forEach((item, index) => {
      let node = null;
      if (typeof renderItem === 'function') {
        try {
          node = renderItem(item, index);
        } catch (err) {
          warn('shelf renderItem failed', err);
          node = null;
        }
      } else if (item && typeof item === 'object' && item.href) {
        node = mediaCard(item);
      } else {
        node = el('span', {}, String(item ?? ''));
      }
      if (node === null || node === undefined || node === false) return;
      track.appendChild(el('div', { class: 'shelf-item' }, node));
    });
    root.appendChild(track);
  } else {
    root.appendChild(el('div', { class: 'shelf-empty' }, emptyNode));
  }
  return root;
}

/* ------------------------------------------------------------------ */
/* Form fields and formatting helpers                                  */
/* ------------------------------------------------------------------ */
function normalizeOptions(options) {
  if (!options) return [];
  if (Array.isArray(options)) {
    return options.map((entry) => {
      if (entry && typeof entry === 'object' && !Array.isArray(entry)) {
        return {
          value: String(entry.value ?? ''),
          label: String(entry.label ?? entry.value ?? ''),
          disabled: Boolean(entry.disabled),
        };
      }
      if (Array.isArray(entry)) {
        return { value: String(entry[0] ?? ''), label: String(entry[1] ?? entry[0] ?? ''), disabled: false };
      }
      return { value: String(entry ?? ''), label: String(entry ?? ''), disabled: false };
    });
  }
  if (typeof options === 'object') {
    return Object.entries(options).map(([value, label]) => ({ value: String(value), label: String(label), disabled: false }));
  }
  return [];
}

/**
 * Accessible labelled field (`text`, `password`, `email`, `search`, `url`,
 * `number`, `textarea`, `select`, `checkbox`, `toggle`, ...).
 * Returns `{ wrapper, input, error, errorEl, hint, label, setError, clear }`;
 * label is bound via for/id; hint/error are wired through aria-describedby and
 * error is role=alert.
 */
export function formField({ label, name, type = 'text', value = '', required = false, hint, error, errorClass = 'field-error', options, placeholder, autocomplete, id } = {}) {
  const fallbackId = `field-${String(name || nextId('f')).replace(/[^a-zA-Z0-9_-]/g, '-')}`;
  const inputId = id || fallbackId;
  const hintId = hint ? `${inputId}-hint` : null;
  const errorId = `${inputId}-error`;
  const describedBy = [hintId, error ? errorId : null].filter(Boolean).join(' ');
  const isCheck = type === 'checkbox' || type === 'toggle';
  const attrs = { id: inputId, class: isCheck ? 'field-check' : 'field-control' };
  if (name) attrs.name = name;
  if (required) {
    attrs.required = true;
    attrs['aria-required'] = 'true';
  }
  if (describedBy) attrs['aria-describedby'] = describedBy;
  if (error) attrs['aria-invalid'] = 'true';
  if (autocomplete) attrs.autocomplete = autocomplete;

  let input;
  if (type === 'textarea') {
    if (placeholder !== undefined && placeholder !== null) attrs.placeholder = placeholder;
    attrs.rows = 4;
    input = el('textarea', attrs);
    input.value = value === undefined || value === null ? '' : String(value);
  } else if (type === 'select') {
    input = el('select', attrs);
    const normalized = normalizeOptions(options);
    if (placeholder !== undefined && placeholder !== null && placeholder !== false && !normalized.some((opt) => opt.value === '')) {
      input.appendChild(el('option', { value: '', disabled: required ? true : undefined, selected: value === '' || value === null || value === undefined ? true : undefined }, String(placeholder)));
    }
    for (const opt of normalized) {
      input.appendChild(el('option', { value: opt.value, disabled: opt.disabled || undefined }, opt.label));
    }
    input.value = value === undefined || value === null ? '' : String(value);
  } else if (isCheck) {
    attrs.type = 'checkbox';
    if (type === 'toggle') {
      attrs.role = 'switch';
      attrs.class = 'toggle';
    }
    if (value === true || value === 'true' || value === 1 || value === '1') attrs.checked = true;
    input = el('input', attrs);
  } else {
    attrs.type = type || 'text';
    if (placeholder !== undefined && placeholder !== null) attrs.placeholder = placeholder;
    input = el('input', attrs);
    if (value !== undefined && value !== null) input.value = String(value);
  }

  const labelNode = el('label', { class: 'field-label', htmlFor: inputId }, label === undefined || label === null ? (name || 'Field') : String(label));
  if (required) labelNode.appendChild(el('span', { class: 'field-required', 'aria-hidden': 'true' }, ' *'));
  const hintNode = hint ? el('p', { class: 'field-hint', id: hintId }, String(hint)) : null;
  const errorNode = el('p', { class: errorClass, id: errorId, role: 'alert', hidden: !error }, error ? String(error) : '');
  if (!error) errorNode.hidden = true;

  function setError(message) {
    if (message) {
      errorNode.textContent = String(message);
      errorNode.hidden = false;
      input.setAttribute('aria-invalid', 'true');
      input.setAttribute('aria-describedby', [hintId, errorId].filter(Boolean).join(' '));
    } else {
      errorNode.textContent = '';
      errorNode.hidden = true;
      input.removeAttribute('aria-invalid');
      if (hintId) input.setAttribute('aria-describedby', hintId);
      else input.removeAttribute('aria-describedby');
    }
  }
  const clear = () => setError('');

  const wrapper = el('div', { class: 'field' });
  if (isCheck && type === 'toggle') {
    wrapper.classList.add('field--toggle');
    wrapper.append(el('div', { class: 'toggle-row' }, el('div', { class: 'toggle-row-label' }, labelNode, hintNode), input), errorNode);
  } else {
    wrapper.append(labelNode, input);
    if (hintNode) wrapper.append(hintNode);
    wrapper.append(errorNode);
  }
  return { wrapper, input, error: errorNode, errorEl: errorNode, hint: hintNode, label: labelNode, setError, clear };
}

/* ------------------------------------------------------------------ */
/* Formatting and small utilities                                      */
/* ------------------------------------------------------------------ */
/** 0:01:32 (under an hour) or 1:02:03; invalid/negative => "0:00". */
export function formatDuration(ms) {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return '0:00';
  const totalSeconds = Math.floor(n / 1000);
  const seconds = totalSeconds % 60;
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const hours = Math.floor(totalSeconds / 3600);
  const ss = String(seconds).padStart(2, '0');
  if (hours > 0) return `${hours}:${String(minutes).padStart(2, '0')}:${ss}`;
  return `${Math.floor(totalSeconds / 60)}:${ss}`;
}

let cachedDateFormat = null;
/** Short locale date (e.g. "Dec 24, 2026"); empty string for invalid input. */
export function formatDate(ms) {
  if (ms === null || ms === undefined) return '';
  const n = Number(ms);
  if (!Number.isFinite(n)) return '';
  try {
    if (!cachedDateFormat) cachedDateFormat = new Intl.DateTimeFormat(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
    return cachedDateFormat.format(new Date(n));
  } catch {
    try {
      return new Date(n).toLocaleDateString();
    } catch {
      return '';
    }
  }
}

/** Human byte size (1024 base): "512 B", "1.5 KB", "2.3 MB". */
export function formatBytes(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
  let value = n;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  if (unit === 0) return `${Math.round(value)} B`;
  const digits = value >= 10 ? 0 : 1;
  return `${value.toFixed(digits).replace(/\.0$/, '')} ${units[unit]}`;
}

/** Clamp a percentage into `0..100` (non-finite => `0`); optional rounding decimals. */
export function clampPct(value, { decimals = 0 } = {}) {
  const n = Number(value);
  if (!Number.isFinite(n)) return 0;
  const clamped = Math.min(100, Math.max(0, n));
  if (decimals > 0) {
    const factor = 10 ** decimals;
    return Math.round(clamped * factor) / factor;
  }
  return clamped;
}

/** Accessible M3 linear progress bar driven by the `--vnd-progress` CSS variable. */
export function progressBar(pct, { label = 'Progress', barClass = 'watch-progress', fillClass = 'watch-progress-fill', decimals = 0 } = {}) {
  const value = clampPct(pct, { decimals });
  const fill = el('span', { class: fillClass, 'aria-hidden': 'true' });
  fill.style.setProperty('--vnd-progress', `${value}%`);
  return el(
    'div',
    {
      class: barClass,
      role: 'progressbar',
      'aria-label': label,
      'aria-valuemin': '0',
      'aria-valuemax': '100',
      'aria-valuenow': String(Math.round(value)),
    },
    fill,
  );
}

/** Clamp a 0..100 percentage and format as "42%" (`0%` for invalid). */
export function formatPct(pct) {
  const n = Number(pct);
  if (!Number.isFinite(n)) return '0%';
  return `${Math.round(Math.min(100, Math.max(0, n)))}%`;
}

/** Clamp numeric `n` into `[min, max]` (non-finite => min). */
export function clamp(n, min, max) {
  const value = Number(n);
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, value));
}

/** Remove every child of `node` (no HTML parsing); returns `node`. */
export function clearChildren(node) {
  if (!node) return node;
  while (node.firstChild) node.removeChild(node.firstChild);
  return node;
}

/** Toggle the `hidden` attribute + `aria-hidden` together; returns `node`. */
export function setHidden(node, hidden) {
  if (!node) return node;
  if (hidden) {
    node.hidden = true;
    node.setAttribute('aria-hidden', 'true');
  } else {
    node.hidden = false;
    node.removeAttribute('aria-hidden');
  }
  return node;
}

export default {
  el,
  icon,
  button,
  linkButton,
  setButtonBusy,
  openDialog,
  closeOpenDialogs,
  confirmDialog,
  openMenu,
  closeOpenMenu,
  showSnackbar,
  renderSkeleton,
  emptyState,
  errorState,
  chip,
  tabs,
  setFavoriteButtonState,
  mediaCard,
  shelf,
  virtualGrid,
  formField,
  formatDuration,
  formatDate,
  formatBytes,
  formatPct,
  clampPct,
  progressBar,
  initials,
  clamp,
  clearChildren,
  setHidden,
};
