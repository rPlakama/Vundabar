// Vundabar Reflowable Novel Reader — TOC drawer, bookmarks list and typography
// sheet. Built with native `<dialog>` + `components.openDialog` (focus trap and
// focus restore for free), and native labelled controls.

import { el, openDialog } from '../core/components.js';
import {
  DEFAULT_NOVEL_PREFS,
  FONT_SIZE_RANGE,
  LINE_HEIGHT_RANGE,
  normalizeNovelPrefs,
  WIDTH_PRESETS,
} from './novel_measure.js';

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
  const width = choiceControl({
    id: 'novel-typo-width',
    label: 'Page width',
    value: current.width,
    options: [
      { value: 'narrow', label: `Narrow (${WIDTH_PRESETS.narrow}px max)` },
      { value: 'medium', label: `Medium (${WIDTH_PRESETS.medium}px max)` },
      { value: 'wide', label: `Wide (${WIDTH_PRESETS.wide}px max)` },
    ],
    onChange: (value) => apply({ width: value }),
  });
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
    width.wrapper,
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
