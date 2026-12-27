// Vundabar Reflowable Novel Reader — TOC drawer, bookmarks list and typography
// sheet. Built with native `<dialog>` + `components.openDialog` (focus trap and
// focus restore for free), and native labelled controls.

import { el, openDialog, openMenu } from '../core/components.js';
import {
  DEFAULT_NOVEL_PREFS,
  FONT_SIZE_RANGE,
  LINE_HEIGHT_RANGE,
  MEASURE_RANGE,
  normalizeNovelPrefs,
} from './novel_measure.js';
import { measureScroll, scrubberState, scrubberTarget } from './novel_pager.js';

/** Chapter label used in TOC and HUDs. */
export function chapterLabel(chapters, index) {
  const list = Array.isArray(chapters) ? chapters : [];
  const chapter = list.find((item) => Number(item.index) === Number(index)) || list[index];
  const title = chapter && chapter.title ? String(chapter.title).trim() : '';
  if (title) return title;
  return `Chapter ${Number(index) + 1}`;
}

function rangeControl({ id, label, min, max, step, value, format, onInput }) {
  const fieldId = id;
  const output = el('output', { class: 'novel-typo-value', htmlFor: fieldId }, format(value));
  const input = el('input', {
    class: 'novel-typo-range',
    id: fieldId,
    type: 'range',
    min: String(min),
    max: String(max),
    step: String(step),
    value: String(value),
  });
  input.addEventListener('input', () => {
    const next = Number(input.value);
    output.textContent = format(next);
    onInput(next);
  });
  const wrapper = el(
    'div',
    { class: 'field read-field novel-typo-field' },
    el('div', { class: 'novel-typo-label-row' }, el('label', { class: 'field-label', htmlFor: fieldId }, label), output),
    input,
  );
  return { wrapper, input };
}

function choiceControl({ id, label, value, options, onChange }) {
  const fieldId = id;
  const select = el(
    'select',
    { class: 'read-select', id: fieldId, name: fieldId },
    ...options.map((option) =>
      el('option', { value: option.value, selected: option.value === String(value) }, option.label),
    ),
  );
  select.value = String(value);
  select.addEventListener('change', () => onChange(select.value));
  return {
    wrapper: el('div', { class: 'field read-field novel-typo-field' }, el('label', { class: 'field-label', htmlFor: fieldId }, label), select),
    select,
  };
}

/**
 * Typography sheet: font size (16–28), line height (1.4–2.0), family, measure
 * width and paged/scroll mode. Every control applies live via `onChange`; the
 * caller persists and re-measures.
 */
export function openTypographyDialog({ prefs, onChange } = {}) {
  let current = normalizeNovelPrefs({ ...DEFAULT_NOVEL_PREFS, ...(prefs || {}) });
  const apply = (patch) => {
    current = normalizeNovelPrefs({ ...current, ...patch });
    if (typeof onChange === 'function') onChange(current);
  };

  const preset = choiceControl({
    id: 'novel-typo-preset',
    label: 'Background',
    value: current.preset,
    options: [
      { value: 'default', label: 'App theme' },
      { value: 'warm-paper', label: 'Warm Paper' },
      { value: 'sepia', label: 'Sepia' },
      { value: 'soft-sage', label: 'Soft Sage' },
      { value: 'deep-slate', label: 'Deep Slate' },
      { value: 'oled-black', label: 'OLED Black' },
    ],
    onChange: (value) => apply({ preset: value }),
  });
  const fontSize = rangeControl({
    id: 'novel-typo-font-size',
    label: 'Font size',
    min: FONT_SIZE_RANGE.min,
    max: FONT_SIZE_RANGE.max,
    step: FONT_SIZE_RANGE.step,
    value: current.fontSize,
    format: (value) => `${Math.round(value)} px`,
    onInput: (value) => apply({ fontSize: value }),
  });
  const lineHeight = rangeControl({
    id: 'novel-typo-line-height',
    label: 'Line height',
    min: LINE_HEIGHT_RANGE.min,
    max: LINE_HEIGHT_RANGE.max,
    step: LINE_HEIGHT_RANGE.step,
    value: current.lineHeight,
    format: (value) => Number(value).toFixed(2),
    onInput: (value) => apply({ lineHeight: value }),
  });
  const family = choiceControl({
    id: 'novel-typo-font',
    label: 'Typeface',
    value: current.fontFamily,
    options: [
      { value: 'serif', label: 'Serif (book)' },
      { value: 'sans', label: 'Sans-serif' },
      { value: 'humanist', label: 'Humanist (high legibility)' },
      { value: 'slab', label: 'Literary / Palatino' },
      { value: 'mono', label: 'Monospace' },
      { value: 'dyslexic', label: 'Dyslexia-friendly' },
    ],
    onChange: (value) => apply({ fontFamily: value }),
  });
  const measure = rangeControl({
    id: 'novel-typo-width',
    label: 'Line length',
    min: MEASURE_RANGE.min,
    max: MEASURE_RANGE.max,
    step: MEASURE_RANGE.step,
    value: current.measure,
    format: (value) => `${Math.round(value)} ch`,
    onInput: (value) => apply({ measure: value }),
  });
  const spreadCheckbox = el('input', {
    class: 'novel-typo-checkbox',
    id: 'novel-typo-spread',
    type: 'checkbox',
  });
  spreadCheckbox.checked = current.spread === 2;
  spreadCheckbox.addEventListener('change', () => apply({ spread: spreadCheckbox.checked ? 2 : 1 }));
  const spreadRow = el(
    'label',
    { class: 'novel-typo-toggle', htmlFor: 'novel-typo-spread' },
    el('span', {}, 'Two-column spread (wide screens)'),
    spreadCheckbox,
  );
  const mode = choiceControl({
    id: 'novel-typo-mode',
    label: 'Reading mode',
    value: current.mode,
    options: [
      { value: 'paged', label: 'Paged (turn pages)' },
      { value: 'scroll', label: 'Continuous scroll' },
    ],
    onChange: (value) => apply({ mode: value }),
  });

  const body = el(
    'div',
    { class: 'novel-typography-form' },
    preset.wrapper,
    family.wrapper,
    fontSize.wrapper,
    lineHeight.wrapper,
    measure.wrapper,
    spreadRow,
    mode.wrapper,
    el('p', { class: 'field-hint' }, 'Reader appearance and typography are saved on this device and applied instantly.'),
  );

  return openDialog({
    title: 'Reader settings',
    body,
    size: 'small',
    actions: [{ label: 'Done', variant: 'filled' }],
  });
}

/**
 * Contents drawer: chapter list (current chapter highlighted) + bookmarks
 * (loaded on demand; clicking jumps to the anchored chapter/block).
 */
export function openTocDialog({
  chapters = [],
  currentChapter = 0,
  getBookmarks,
  onSelectChapter,
  onSelectBookmark,
  bookmarks: presetBookmarks,
} = {}) {
  const list = Array.isArray(chapters) ? chapters : [];
  const chapterButtons = list.map((chapter, index) => {
    const idx = Number.isFinite(Number(chapter.index)) ? Number(chapter.index) : index;
    const current = idx === Number(currentChapter);
    const label = chapter.title && String(chapter.title).trim() ? String(chapter.title).trim() : `Chapter ${idx + 1}`;
    return el(
      'button',
      {
        class: `reader-toc-item novel-toc-item${current ? ' is-current' : ''}`,
        type: 'button',
        'aria-current': current ? 'true' : undefined,
        onClick: () => {
          dialogApi.close();
          if (typeof onSelectChapter === 'function') onSelectChapter(idx);
        },
      },
      el('span', { class: 'novel-toc-index' }, `Ch. ${idx + 1}`),
      el('span', { class: 'novel-toc-title' }, label),
    );
  });
  if (!chapterButtons.length) {
    chapterButtons.push(el('p', { class: 'muted' }, 'No chapter list is available for this work.'));
  }

  const bookmarksBody = el('div', { class: 'reader-toc-bookmarks' }, el('p', { class: 'muted' }, 'Loading bookmarks…'));
  const body = el(
    'div',
    { class: 'reader-toc' },
    el('section', { class: 'reader-toc-section' }, el('h2', { class: 'reader-toc-heading' }, 'Chapters'), el('div', { class: 'reader-toc-list' }, ...chapterButtons)),
    el('section', { class: 'reader-toc-section' }, el('h2', { class: 'reader-toc-heading' }, 'Bookmarks'), bookmarksBody),
  );

  const dialogApi = openDialog({
    title: 'Contents',
    body,
    size: 'medium',
    actions: [{ label: 'Close', variant: 'tonal' }],
  });

  function renderBookmarks(rawList) {
    if (!dialogApi.dialog || !dialogApi.dialog.open) return;
    bookmarksBody.textContent = '';
    const bookmarks = Array.isArray(rawList) ? rawList : [];
    if (!bookmarks.length) {
      bookmarksBody.appendChild(el('p', { class: 'muted' }, 'No bookmarks yet. Use the bookmark button to save your place.'));
      return;
    }
    for (const bookmark of bookmarks) {
      const ch = Number(bookmark.chapter_idx) || 0;
      const label = bookmark.label || `Chapter ${ch + 1}`;
      bookmarksBody.appendChild(
        el(
          'button',
          {
            class: 'reader-toc-item reader-toc-bookmark',
            type: 'button',
            onClick: () => {
              dialogApi.close();
              if (typeof onSelectBookmark === 'function') onSelectBookmark(bookmark);
            },
          },
          el('span', { class: 'reader-toc-bookmark-label' }, label),
          el('span', { class: 'reader-toc-bookmark-meta muted' }, `Ch. ${ch + 1}`),
        ),
      );
    }
  }

  if (Array.isArray(presetBookmarks)) {
    renderBookmarks(presetBookmarks);
  } else if (typeof getBookmarks === 'function') {
    Promise.resolve()
      .then(() => getBookmarks())
      .then((bookmarks) => renderBookmarks(bookmarks))
      .catch(() => {
        if (!dialogApi.dialog || !dialogApi.dialog.open) return;
        bookmarksBody.textContent = '';
        bookmarksBody.appendChild(el('p', { class: 'muted' }, 'Bookmarks are unavailable right now.'));
      });
  } else {
    renderBookmarks([]);
  }
  return dialogApi;
}

export function syncNovelHud({ shell, mode, scroller, chapterIdx, chapterCount, page, pageCount, pct, hasPrevWork, hasNextWork }) {
  shell.setPct(Math.round(pct * 100));
  const chapterPos = `Ch. ${chapterIdx + 1} / ${chapterCount}`;
  if (mode === 'scroll') {
    const info = measureScroll({ scroller });
    shell.setIndicator(`${chapterPos} · ${Math.round(info.progress * 100)}%`);
    shell.setScrubberValue(Math.round(info.progress * 1000));
    shell.setPrevEnabled(!info.atTop || chapterIdx > 0 || hasPrevWork);
    shell.setNextEnabled(!info.atBottom || chapterIdx < chapterCount - 1 || hasNextWork);
  } else {
    shell.setIndicator(`${chapterPos} · Page ${page + 1} / ${pageCount}`);
    shell.setScrubberValue(page);
    shell.setPrevEnabled(page > 0 || chapterIdx > 0 || hasPrevWork);
    shell.setNextEnabled(page < pageCount - 1 || chapterIdx < chapterCount - 1 || hasNextWork);
  }
}

export function syncNovelScrubber({ shell, mode, scroller, page, pageCount, onScrollRatio, onPage }) {
  if (mode === 'scroll') {
    const state = scrubberState({ mode: 'scroll', scrollProgress: measureScroll({ scroller }).progress });
    shell.setScrubber({
      max: state.max,
      value: state.value,
      step: 1,
      label: 'Scroll position',
      onInput: (value) => onScrollRatio(scrubberTarget({ mode: 'scroll', value })),
    });
    return;
  }
  const state = scrubberState({ mode: 'paged', page, pageCount });
  shell.setScrubber({
    max: state.max,
    value: state.value,
    step: 1,
    label: 'Page',
    onInput: (value) => onPage(scrubberTarget({ mode: 'paged', value, pageCount })),
  });
}

export function openNovelModeMenu(anchor, { mode, onMode, onTypography }) {
  const check = (active) => (active ? '✓ ' : '');
  openMenu(
    anchor,
    [
      { label: `${check(mode === 'paged')}Paged`, icon: 'book', onSelect: () => onMode('paged') },
      { label: `${check(mode === 'scroll')}Continuous scroll`, icon: 'list', onSelect: () => onMode('scroll') },
      { label: 'Typography…', icon: 'settings', onSelect: () => onTypography() },
    ],
    { align: 'end', label: 'Reader mode' },
  );
}

/**
 * Shared "Jump to page" modal dialog for both fixed-page and reflowable paged
 * readers (Luthesca parity). Accepts 1-based `currentPage` and invokes
 * `onJump(zeroBasedPageIdx)`.
 */
export function openJumpToPageDialog({ currentPage = 1, pageCount = 1, onJump } = {}) {
  const total = Math.max(1, Math.trunc(Number(pageCount) || 1));
  const initial = Math.min(total, Math.max(1, Math.trunc(Number(currentPage) || 1)));
  const numberInput = el('input', {
    id: 'reader-jump-input',
    class: 'read-input',
    type: 'number',
    inputmode: 'numeric',
    min: '1',
    max: String(total),
    step: '1',
    value: String(initial),
  });
  const slider = el('input', {
    class: 'novel-typo-range',
    type: 'range',
    min: '1',
    max: String(total),
    step: '1',
    value: String(initial),
    'aria-label': 'Page slider',
  });
  slider.addEventListener('input', () => {
    numberInput.value = slider.value;
  });
  numberInput.addEventListener('input', () => {
    const val = Math.min(total, Math.max(1, Math.trunc(Number(numberInput.value) || 1)));
    slider.value = String(val);
  });
  const commit = () => {
    const target = Math.min(total, Math.max(1, Math.trunc(Number(numberInput.value) || initial)));
    dialogApi.close();
    if (typeof onJump === 'function') onJump(target - 1);
  };
  const form = el(
    'form',
    {
      class: 'novel-typography-form',
      onSubmit: (event) => {
        event.preventDefault();
        commit();
      },
    },
    el('label', { class: 'field-label', htmlFor: 'reader-jump-input' }, `Page (1 – ${total})`),
    numberInput,
    slider,
  );
  const dialogApi = openDialog({
    title: 'Jump to page',
    body: form,
    size: 'small',
    actions: [
      { label: 'Cancel', variant: 'text' },
      { label: 'Jump', variant: 'filled', closeOnClick: false, onClick: commit },
    ],
  });
  requestAnimationFrame(() => {
    try {
      numberInput.focus();
      numberInput.select();
    } catch {
      /* ignore */
    }
  });
  return dialogApi;
}

export function syncNovelHud({ shell, mode, scroller, chapterIdx, chapterCount, page, pageCount, pct, hasPrevWork, hasNextWork }) {
  shell.setPct(Math.round(pct * 100));
  const chapterPos = `Ch. ${chapterIdx + 1} / ${chapterCount}`;
  if (mode === 'scroll') {
    const info = measureScroll({ scroller });
    shell.setIndicator(`${chapterPos} · ${Math.round(info.progress * 100)}%`);
    shell.setScrubberValue(Math.round(info.progress * 1000));
    shell.setPrevEnabled(!info.atTop || chapterIdx > 0 || hasPrevWork);
    shell.setNextEnabled(!info.atBottom || chapterIdx < chapterCount - 1 || hasNextWork);
  } else {
    shell.setIndicator(`${chapterPos} · Page ${page + 1} / ${pageCount}`);
    shell.setScrubberValue(page);
    shell.setPrevEnabled(page > 0 || chapterIdx > 0 || hasPrevWork);
    shell.setNextEnabled(page < pageCount - 1 || chapterIdx < chapterCount - 1 || hasNextWork);
  }
}

export function syncNovelScrubber({ shell, mode, scroller, page, pageCount, onScrollRatio, onPage }) {
  if (mode === 'scroll') {
    const state = scrubberState({ mode: 'scroll', scrollProgress: measureScroll({ scroller }).progress });
    shell.setScrubber({
      max: state.max,
      value: state.value,
      step: 1,
      label: 'Scroll position',
      onInput: (value) => onScrollRatio(scrubberTarget({ mode: 'scroll', value })),
    });
    return;
  }
  const state = scrubberState({ mode: 'paged', page, pageCount });
  shell.setScrubber({
    max: state.max,
    value: state.value,
    step: 1,
    label: 'Page',
    onInput: (value) => onPage(scrubberTarget({ mode: 'paged', value, pageCount })),
  });
}

export function openNovelModeMenu(anchor, { mode, onMode, onTypography }) {
  const check = (active) => (active ? '✓ ' : '');
  openMenu(
    anchor,
    [
      { label: `${check(mode === 'paged')}Paged`, icon: 'book', onSelect: () => onMode('paged') },
      { label: `${check(mode === 'scroll')}Continuous scroll`, icon: 'list', onSelect: () => onMode('scroll') },
      { label: 'Typography…', icon: 'settings', onSelect: () => onTypography() },
    ],
    { align: 'end', label: 'Reader mode' },
  );
}
