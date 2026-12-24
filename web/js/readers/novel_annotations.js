// Vundabar Reflowable Novel Reader — highlights, notes & bookmarks-adjacent
// text annotations.
//
// Annotations anchor to the chapter's top-level blocks:
//   `start_block`/`end_block` = index among `#novel-content`'s element
//   children, `start_char`/`end_char` = UTF-16 offsets within those blocks'
//   `textContent` (crossing inline elements / existing marks is supported by
//   splitting text nodes and wrapping the selected slice in `<mark>`).
//
// The module owns: mark rendering, the floating selection toolbar
// (Highlight / Add note / Copy), the add-note and edit/delete dialogs and the
// annotations list dialog. Network calls go through `api_read.js`.

import { el, openDialog, showSnackbar } from '../../core/components.js';
import * as apiRead from '../spaces/read/api_read.js';

const MARK_COLORS = ['yellow', 'green', 'blue', 'pink'];

function finite(value, fallback = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function clamp(value, min, max) {
  return Math.max(min, Math.min(max, value));
}

function normalizeColor(color) {
  const value = String(color || '').trim().toLowerCase();
  return MARK_COLORS.includes(value) ? value : 'yellow';
}

function blocksOf(content) {
  if (!content) return [];
  return Array.from(content.children || []);
}

/** Nearest top-level block containing `node`, or null when outside content. */
function closestBlock(content, node) {
  let current = node;
  if (!current) return null;
  if (current.nodeType !== 1) current = current.parentElement;
  while (current && current.parentElement !== content) current = current.parentElement;
  if (!current || current.parentElement !== content) return null;
  return current;
}

/** Character offset of (container, offset) relative to the start of `block`. */
function textOffsetInBlock(block, container, offset) {
  try {
    const range = document.createRange();
    range.selectNodeContents(block);
    range.setEnd(container, offset);
    return range.toString().length;
  } catch {
    return 0;
  }
}

function collectTextNodes(block) {
  const nodes = [];
  try {
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    let node = walker.nextNode();
    while (node) {
      if (node.nodeValue && node.nodeValue.length) nodes.push(node);
      node = walker.nextNode();
    }
  } catch {
    /* ignore */
  }
  return nodes;
}

function clearSelection() {
  try {
    const selection = window.getSelection();
    if (selection && selection.removeAllRanges) selection.removeAllRanges();
  } catch {
    /* ignore */
  }
}

function hasNativeSelection() {
  try {
    const selection = window.getSelection();
    return Boolean(selection && selection.rangeCount && !selection.isCollapsed);
  } catch {
    return false;
  }
}

/**
 * Read the current non-collapsed selection as a content anchor.
 * @returns {{startBlock: number, startChar: number, endBlock: number, endChar: number, quote: string, rect: object}|null}
 */
export function readSelectionAnchor(content) {
  if (!content) return null;
  let selection;
  try {
    selection = window.getSelection();
  } catch {
    return null;
  }
  if (!selection || !selection.rangeCount || selection.isCollapsed) return null;
  const range = selection.getRangeAt(0);
  if (!content.contains(range.commonAncestorContainer)) return null;
  const quote = selection.toString();
  if (!quote || !quote.trim()) return null;
  const startBlockEl = closestBlock(content, range.startContainer);
  const endBlockEl = closestBlock(content, range.endContainer);
  if (!startBlockEl || !endBlockEl) return null;
  const blocks = blocksOf(content);
  let si = blocks.indexOf(startBlockEl);
  let ei = blocks.indexOf(endBlockEl);
  if (si < 0 || ei < 0) return null;
  let startChar = textOffsetInBlock(startBlockEl, range.startContainer, range.startOffset);
  let endChar = textOffsetInBlock(endBlockEl, range.endContainer, range.endOffset);
  if (si > ei || (si === ei && startChar > endChar)) {
    const tmp = si;
    si = ei;
    ei = tmp;
    const tmpChar = startChar;
    startChar = endChar;
    endChar = tmpChar;
  }
  let rect = null;
  try {
    const rects = range.getClientRects();
    rect = rects.length ? rects[rects.length - 1] : range.getBoundingClientRect();
  } catch {
    rect = null;
  }
  const fallback = { left: 0, top: 0, bottom: 0, width: 0, height: 0, right: 0 };
  return {
    startBlock: si,
    startChar,
    endBlock: ei,
    endChar,
    quote: quote.trim() ? quote : '',
    rect: rect || fallback,
  };
}

function unwrapMark(mark) {
  const parent = mark.parentNode;
  if (!parent) return;
  while (mark.firstChild) parent.insertBefore(mark.firstChild, mark);
  parent.removeChild(mark);
  try {
    if (typeof parent.normalize === 'function') parent.normalize();
  } catch {
    /* ignore */
  }
}

function createMark(annotation) {
  const mark = document.createElement('mark');
  mark.className = `annotation novel-mark novel-mark--${normalizeColor(annotation.color)}`;
  mark.dataset.annotationId = String(annotation.id);
  mark.setAttribute('tabindex', '0');
  mark.setAttribute('role', 'button');
  mark.setAttribute('title', annotation.note || annotation.quote || 'Annotation');
  mark.setAttribute('aria-label', `Annotation: ${annotation.quote || ''}${annotation.note ? ` — ${annotation.note}` : ''}`.slice(0, 200));
  return mark;
}

/** Wrap `[from, to)` of a block's text in a `<mark>`, splitting text nodes. */
function wrapBlockRange(block, from, to, annotation) {
  if (!block || to <= from) return;
  const nodes = collectTextNodes(block);
  if (!nodes.length) return;
  const targets = [];
  let offset = 0;
  for (const node of nodes) {
    const length = node.nodeValue ? node.nodeValue.length : 0;
    const nodeStart = offset;
    const nodeEnd = offset + length;
    offset = nodeEnd;
    const overlapStart = Math.max(from, nodeStart);
    const overlapEnd = Math.min(to, nodeEnd);
    if (overlapEnd > overlapStart) {
      targets.push({ node, start: overlapStart - nodeStart, end: overlapEnd - nodeStart });
    }
  }
  for (const target of targets) {
    if (!target.node.parentNode) continue;
    if (target.end <= target.start) continue;
    let middle = target.node;
    try {
      if (target.start > 0) middle = target.node.splitText(target.start);
      const remaining = (middle.nodeValue || '').length;
      if (target.end - target.start < remaining) middle.splitText(target.end - target.start);
    } catch {
      continue;
    }
    if (!middle.nodeValue) continue;
    const mark = createMark(annotation);
    const parent = middle.parentNode;
    if (!parent) continue;
    parent.insertBefore(mark, middle);
    mark.appendChild(middle);
  }
}

/** Wrap one annotation's range in the current DOM (idempotent per annotation). */
export function applyAnnotation(content, annotation) {
  if (!content || !annotation) return;
  let sb = finite(annotation.start_block, 0);
  let eb = finite(annotation.end_block, sb);
  if (sb > eb) {
    const tmp = sb;
    sb = eb;
    eb = tmp;
  }
  const blocks = blocksOf(content);
  if (!blocks.length) return;
  sb = clamp(Math.floor(sb), 0, blocks.length - 1);
  eb = clamp(Math.floor(eb), 0, blocks.length - 1);
  for (let index = sb; index <= eb; index += 1) {
    const block = blocks[index];
    const total = (block.textContent || '').length;
    const from = index === sb ? clamp(Math.floor(finite(annotation.start_char, 0)), 0, total) : 0;
    const to = index === eb ? clamp(Math.floor(finite(annotation.end_char, total)), 0, total) : total;
    if (to > from) wrapBlockRange(block, from, to, annotation);
  }
}

/** Remove all rendered marks (unwrapping their text) and re-apply a chapter's list. */
export function applyAnnotations(content, annotations, chapterIdx) {
  if (!content) return;
  for (const mark of Array.from(content.querySelectorAll('mark.annotation'))) unwrapMark(mark);
  const list = Array.isArray(annotations) ? annotations : [];
  for (const annotation of list) {
    if (Number(annotation.chapter_idx) !== Number(chapterIdx)) continue;
    applyAnnotation(content, annotation);
  }
}

/** Remove the marks belonging to one annotation (used after delete). */
export function removeAnnotationMark(content, annotationId) {
  if (!content) return;
  const id = String(annotationId);
  for (const mark of Array.from(content.querySelectorAll('mark.annotation'))) {
    if (mark.dataset.annotationId === id) unwrapMark(mark);
  }
}

/** Refresh a mark's colour/label after an edit. */
export function updateAnnotationMark(content, annotation) {
  if (!content || !annotation) return;
  const id = String(annotation.id);
  for (const mark of Array.from(content.querySelectorAll('mark.annotation'))) {
    if (mark.dataset.annotationId !== id) continue;
    mark.className = `annotation novel-mark novel-mark--${normalizeColor(annotation.color)}`;
    mark.setAttribute('title', annotation.note || annotation.quote || 'Annotation');
    mark.setAttribute('aria-label', `Annotation: ${annotation.quote || ''}${annotation.note ? ` — ${annotation.note}` : ''}`.slice(0, 200));
  }
}

function quoteBlock(quote) {
  return el('blockquote', { class: 'novel-annotation-quote' }, quote || '');
}

function noteField(value = '') {
  const fieldId = 'annotation-note';
  const textarea = el('textarea', {
    class: 'read-textarea',
    id: fieldId,
    name: fieldId,
    placeholder: 'Write a note about this passage…',
  });
  textarea.value = value || '';
  textarea.rows = 4;
  const wrapper = el('div', { class: 'field read-field' }, el('label', { class: 'field-label', htmlFor: fieldId }, 'Note'), textarea);
  return { wrapper, textarea };
}

/**
 * Create the annotation interaction layer for a mounted novel reader.
 *
 * @param {{
 *   content: HTMLElement,
 *   stage: HTMLElement,
 *   workId: number|string,
 *   getChapterIdx: () => number,
 *   getAnnotations: () => object[],
 *   onAnnotationsChange: (next: object[]) => void,
 *   onJump?: (target: {chapterIdx: number, blockIdx: number}) => void,
 *   announce?: (message: string) => void,
 * }} options
 */
export function createAnnotationLayer({
  content,
  stage,
  workId,
  getChapterIdx,
  getAnnotations,
  onAnnotationsChange,
  onJump,
  announce,
} = {}) {
  const host = stage || (typeof document !== 'undefined' ? document.body : null);
  const cleanup = [];
  let destroyed = false;
  let toolbarRaf = 0;

  const toolbar = el('div', {
    id: 'novel-selection-toolbar',
    class: 'novel-toolbar',
    role: 'toolbar',
    'aria-label': 'Selection actions',
    hidden: true,
  });
  const highlightButton = el('button', { type: 'button', class: 'novel-toolbar-btn', id: 'novel-toolbar-highlight' }, 'Highlight');
  const noteButton = el('button', { type: 'button', class: 'novel-toolbar-btn', id: 'novel-toolbar-note' }, 'Add note');
  const copyButton = el('button', { type: 'button', class: 'novel-toolbar-btn', id: 'novel-toolbar-copy' }, 'Copy');
  toolbar.append(highlightButton, noteButton, copyButton);
  if (host) host.appendChild(toolbar);

  function notify(message, options) {
    try {
      showSnackbar(message, options || {});
    } catch {
      /* snackbar unavailable */
    }
  }

  function say(message) {
    if (typeof announce === 'function') {
      try {
        announce(message);
      } catch {
        /* ignore */
      }
    }
  }

  function list() {
    const value = typeof getAnnotations === 'function' ? getAnnotations() : [];
    return Array.isArray(value) ? value : [];
  }

  function commit(next) {
    if (typeof onAnnotationsChange === 'function') onAnnotationsChange(next);
  }

  function hideToolbar() {
    if (toolbarRaf) {
      cancelAnimationFrame(toolbarRaf);
      toolbarRaf = 0;
    }
    toolbar.hidden = true;
  }

  function positionToolbar(rect) {
    toolbar.hidden = false;
    toolbar.style.visibility = 'hidden';
    const width = toolbar.offsetWidth || 220;
    const height = toolbar.offsetHeight || 44;
    const viewportWidth = typeof window !== 'undefined' ? window.innerWidth || 1024 : 1024;
    const viewportHeight = typeof window !== 'undefined' ? window.innerHeight || 768 : 768;
    const anchorX = rect ? rect.left + rect.width / 2 : viewportWidth / 2;
    const anchorTop = rect ? rect.top : 80;
    const anchorBottom = rect ? rect.bottom : 100;
    let left = anchorX - width / 2;
    left = clamp(left, 8, Math.max(8, viewportWidth - width - 8));
    let top = anchorBottom + 10;
    if (top + height > viewportHeight - 8) top = anchorTop - height - 10;
    top = clamp(top, 8, Math.max(8, viewportHeight - height - 8));
    toolbar.style.left = `${Math.round(left)}px`;
    toolbar.style.top = `${Math.round(top)}px`;
    toolbar.style.visibility = '';
  }

  function dialogOpen() {
    try {
      return Boolean(document.querySelector('dialog[open]'));
    } catch {
      return false;
    }
  }

  function refreshToolbar() {
    toolbarRaf = 0;
    if (destroyed || dialogOpen()) {
      hideToolbar();
      return;
    }
    const anchor = readSelectionAnchor(content);
    if (!anchor) {
      hideToolbar();
      return;
    }
    positionToolbar(anchor.rect);
  }

  function scheduleToolbar(delay = 0) {
    if (destroyed) return;
    if (toolbarRaf) cancelAnimationFrame(toolbarRaf);
    if (delay > 0) {
      toolbarRaf = requestAnimationFrame(() => {
        toolbarRaf = requestAnimationFrame(refreshToolbar);
      });
    } else {
      toolbarRaf = requestAnimationFrame(refreshToolbar);
    }
  }

  function markColor(annotation) {
    return normalizeColor(annotation && annotation.color);
  }

  async function createAnnotation(anchor, note) {
    const payload = {
      chapter_idx: Number(getChapterIdx()) || 0,
      start_block: anchor.startBlock,
      start_char: anchor.startChar,
      end_block: anchor.endBlock,
      end_char: anchor.endChar,
      quote: anchor.quote,
      note: note || '',
      color: 'yellow',
    };
    const created = await apiRead.addAnnotation(workId, payload);
    const annotation = created && typeof created === 'object' ? created : { ...payload, id: `local-${Date.now()}` };
    commit([...list(), annotation]);
    applyAnnotation(content, annotation);
    clearSelection();
    hideToolbar();
    notify(note ? 'Note saved' : 'Highlight saved', { variant: 'success' });
    say(note ? 'Note saved' : 'Highlight saved');
    return annotation;
  }

  function openNewNoteDialog(anchor) {
    hideToolbar();
    const note = noteField('');
    const body = el('div', { class: 'novel-note-form' }, quoteBlock(anchor.quote), note.wrapper);
    const dialogApi = openDialog({
      title: 'Add note',
      body,
      size: 'small',
      actions: [
        { label: 'Cancel', variant: 'tonal' },
        {
          label: 'Save note',
          variant: 'filled',
          closeOnClick: false,
          onClick: async (api) => {
            const target = api || dialogApi;
            try {
              if (target && typeof target.setBusy === 'function') target.setBusy(true);
              await createAnnotation(anchor, note.textarea.value.trim());
              if (target && typeof target.close === 'function') target.close();
            } catch (err) {
              notify(apiRead.errorMessage(err, 'Could not save note.'), { variant: 'error' });
            } finally {
              if (target && typeof target.setBusy === 'function') target.setBusy(false);
            }
          },
        },
      ],
    });
    return dialogApi;
  }

  async function saveExisting(annotation, textarea) {
    const updated = await apiRead.updateAnnotation(annotation.id, { note: textarea.value.trim() });
    const next = list().map((item) =>
      String(item.id) === String(annotation.id) ? { ...item, ...(updated && typeof updated === 'object' ? updated : { note: textarea.value.trim() }) } : item,
    );
    const merged = next.find((item) => String(item.id) === String(annotation.id));
    commit(next);
    if (merged) updateAnnotationMark(content, merged);
    return merged;
  }

  async function deleteExisting(annotation) {
    await apiRead.deleteAnnotation(annotation.id);
    commit(list().filter((item) => String(item.id) !== String(annotation.id)));
    removeAnnotationMark(content, annotation.id);
  }

  function openEditDialog(annotation) {
    hideToolbar();
    const note = noteField(annotation.note || '');
    const body = el(
      'div',
      { class: 'novel-note-form' },
      quoteBlock(annotation.quote || ''),
      note.wrapper,
    );
    const dialogApi = openDialog({
      title: annotation.note ? 'Edit note' : 'Highlight',
      body,
      size: 'small',
      actions: [
        { label: 'Cancel', variant: 'tonal' },
        {
          label: 'Delete',
          variant: 'danger',
          closeOnClick: false,
          onClick: async (api) => {
            const target = api || dialogApi;
            try {
              if (target && typeof target.setBusy === 'function') target.setBusy(true);
              await deleteExisting(annotation);
              if (target && typeof target.close === 'function') target.close();
              notify('Annotation deleted', { variant: 'success' });
              say('Annotation deleted');
            } catch (err) {
              notify(apiRead.errorMessage(err, 'Could not delete annotation.'), { variant: 'error' });
            } finally {
              if (target && typeof target.setBusy === 'function') target.setBusy(false);
            }
          },
        },
        {
          label: 'Save note',
          variant: 'filled',
          closeOnClick: false,
          onClick: async (api) => {
            const target = api || dialogApi;
            try {
              if (target && typeof target.setBusy === 'function') target.setBusy(true);
              await saveExisting(annotation, note.textarea);
              if (target && typeof target.close === 'function') target.close();
              notify('Note saved', { variant: 'success' });
              say('Note saved');
            } catch (err) {
              notify(apiRead.errorMessage(err, 'Could not save note.'), { variant: 'error' });
            } finally {
              if (target && typeof target.setBusy === 'function') target.setBusy(false);
            }
          },
        },
      ],
    });
    return dialogApi;
  }

  async function copyQuote(quote) {
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        await navigator.clipboard.writeText(quote);
        notify('Quote copied', { variant: 'success' });
        return;
      }
    } catch {
      /* fall through */
    }
    notify('Copy is unavailable in this browser.', { variant: 'error' });
  }

  function onContentClick(event) {
    const target = event.target;
    if (!target || typeof target.closest !== 'function') return;
    const mark = target.closest('mark.annotation');
    if (!mark || !content.contains(mark)) return;
    const id = mark.dataset.annotationId;
    const annotation = list().find((item) => String(item.id) === String(id));
    if (!annotation) return;
    event.preventDefault();
    openEditDialog(annotation);
  }

  function onContentKeyDown(event) {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    const target = event.target;
    if (!target || typeof target.closest !== 'function') return;
    const mark = target.closest('mark.annotation');
    if (!mark || !content.contains(mark)) return;
    const id = mark.dataset.annotationId;
    const annotation = list().find((item) => String(item.id) === String(id));
    if (!annotation) return;
    event.preventDefault();
    event.stopPropagation();
    openEditDialog(annotation);
  }

  function onSelectionChange() {
    if (destroyed) return;
    if (!hasNativeSelection()) {
      hideToolbar();
      return;
    }
    scheduleToolbar(1);
  }

  function onPointerUp() {
    if (destroyed) return;
    scheduleToolbar(1);
  }

  function onKeyUp(event) {
    if (destroyed) return;
    if (event.shiftKey || event.key === 'Shift') scheduleToolbar(1);
  }

  function onScrollCapture() {
    if (destroyed) return;
    if (!toolbar.hidden) hideToolbar();
  }

  async function onHighlightClick() {
    const anchor = readSelectionAnchor(content);
    if (!anchor) return;
    try {
      await createAnnotation(anchor, '');
    } catch (err) {
      notify(apiRead.errorMessage(err, 'Could not save highlight.'), { variant: 'error' });
    }
  }

  function onNoteClick() {
    const anchor = readSelectionAnchor(content);
    if (!anchor) return;
    openNewNoteDialog(anchor);
  }

  async function onCopyClick() {
    const anchor = readSelectionAnchor(content);
    if (!anchor) return;
    hideToolbar();
    await copyQuote(anchor.quote);
  }

  // Keep the selection alive while clicking toolbar buttons.
  for (const button of [highlightButton, noteButton, copyButton]) {
    const keep = (event) => event.preventDefault();
    button.addEventListener('mousedown', keep);
    button.addEventListener('pointerdown', keep);
  }
  highlightButton.addEventListener('click', onHighlightClick);
  noteButton.addEventListener('click', onNoteClick);
  copyButton.addEventListener('click', onCopyClick);

  content.addEventListener('click', onContentClick);
  content.addEventListener('keydown', onContentKeyDown);
  content.addEventListener('pointerup', onPointerUp);
  content.addEventListener('keyup', onKeyUp);
  document.addEventListener('selectionchange', onSelectionChange);
  window.addEventListener('scroll', onScrollCapture, { capture: true, passive: true });
  cleanup.push(() => {
    content.removeEventListener('click', onContentClick);
    content.removeEventListener('keydown', onContentKeyDown);
    content.removeEventListener('pointerup', onPointerUp);
    content.removeEventListener('keyup', onKeyUp);
    document.removeEventListener('selectionchange', onSelectionChange);
    window.removeEventListener('scroll', onScrollCapture, { capture: true });
  });

  /** Re-apply marks for the freshly rendered content and hide the toolbar. */
  function refresh(annotations, chapterIdx) {
    clearSelection();
    hideToolbar();
    applyAnnotations(content, annotations, chapterIdx);
  }

  /** “Annotations” dialog: every highlight/note for the work, with jump/delete. */
  function openList() {
    hideToolbar();
    const body = el('div', { class: 'novel-annotations-list' });
    const render = () => {
      body.textContent = '';
      const annotations = [...list()].sort((a, b) => {
        const ca = Number(a.chapter_idx) || 0;
        const cb = Number(b.chapter_idx) || 0;
        if (ca !== cb) return ca - cb;
        return (Number(a.start_block) || 0) - (Number(b.start_block) || 0);
      });
      if (!annotations.length) {
        body.appendChild(el('p', { class: 'muted' }, 'No highlights or notes yet. Select text in the chapter to highlight it or add a note.'));
        return;
      }
      for (const annotation of annotations) {
        const ch = Number(annotation.chapter_idx) || 0;
        const row = el(
          'div',
          { class: 'novel-annotation-row' },
          el(
            'div',
            { class: 'novel-annotation-row-main' },
            el('p', { class: 'novel-annotation-row-quote' }, annotation.quote || ''),
            annotation.note ? el('p', { class: 'novel-annotation-row-note' }, annotation.note) : null,
            el('p', { class: 'novel-annotation-row-meta muted' }, `Ch. ${ch + 1}`),
          ),
          el(
            'div',
            { class: 'novel-annotation-row-actions' },
            el(
              'button',
              {
                type: 'button',
                class: 'btn btn--tonal btn--sm',
                onClick: () => {
                  dialogApi.close();
                  if (typeof onJump === 'function') {
                    onJump({
                      chapterIdx: ch,
                      blockIdx: Number(annotation.start_block) || 0,
                      charOffset: Number(annotation.start_char) || 0,
                    });
                  }
                },
              },
              'Go',
            ),
            el(
              'button',
              {
                type: 'button',
                class: 'btn btn--danger btn--sm',
                onClick: async () => {
                  try {
                    await deleteExisting(annotation);
                    render();
                    notify('Annotation deleted', { variant: 'success' });
                  } catch (err) {
                    notify(apiRead.errorMessage(err, 'Could not delete annotation.'), { variant: 'error' });
                  }
                },
              },
              'Delete',
            ),
          ),
        );
        body.appendChild(row);
      }
    };
    render();
    const dialogApi = openDialog({
      title: 'Annotations',
      body,
      size: 'medium',
      actions: [{ label: 'Close', variant: 'tonal' }],
    });
    return dialogApi;
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    if (toolbarRaf) cancelAnimationFrame(toolbarRaf);
    for (const fn of cleanup) {
      try {
        fn();
      } catch {
        /* ignore */
      }
    }
    cleanup.length = 0;
    if (toolbar.parentNode) toolbar.parentNode.removeChild(toolbar);
  }

  return {
    refresh,
    hideToolbar,
    openList,
    destroy,
    toolbar,
    refreshToolbar,
  };
}

export default createAnnotationLayer;
