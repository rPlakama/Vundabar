// Vundabar Reflowable Novel Reader — in-chapter `/` search bar with live
// `[i/N]` counter and CSS Custom Highlight API ranges (Luthesca parity).

import { el, icon } from '../core/components.js';
import { contentBlocks, rangeBetween, utf16UnitToUtf8Byte } from './novel_measure.js';

const SEARCH_DEBOUNCE_MS = 120;
const SEARCH_LIMIT = 500;
const HIGHLIGHT_ALL = 'vundabar-novel-search';
const HIGHLIGHT_CURRENT = 'vundabar-novel-search-current';

function searchBlocks(content, query) {
  const needle = String(query || '').trim().toLowerCase();
  if (!needle) return [];
  const blocks = contentBlocks(content);
  const hits = [];
  for (let blockIdx = 0; blockIdx < blocks.length && hits.length < SEARCH_LIMIT; blockIdx += 1) {
    const text = String(blocks[blockIdx].textContent || '');
    const lower = text.toLowerCase();
    let from = 0;
    while (hits.length < SEARCH_LIMIT) {
      const idx = lower.indexOf(needle, from);
      if (idx < 0) break;
      hits.push({
        blockIdx,
        charStart: idx,
        charEnd: idx + needle.length,
        byteStart: utf16UnitToUtf8Byte(text, idx),
      });
      from = idx + needle.length;
    }
  }
  return hits;
}

function clearHighlights() {
  const registry = globalThis.CSS && globalThis.CSS.highlights;
  if (!registry) return;
  try {
    registry.delete(HIGHLIGHT_ALL);
    registry.delete(HIGHLIGHT_CURRENT);
  } catch {
    /* ignore */
  }
}

function paintHighlights(content, hits, currentIndex) {
  const registry = globalThis.CSS && globalThis.CSS.highlights;
  if (!registry || typeof globalThis.Highlight !== 'function') return;
  const blocks = contentBlocks(content);
  const ranges = [];
  let activeRange = null;
  for (let i = 0; i < hits.length; i += 1) {
    const hit = hits[i];
    const node = blocks[hit.blockIdx];
    if (!node) continue;
    const range = rangeBetween(node, hit.charStart, hit.charEnd);
    if (!range) continue;
    ranges.push(range);
    if (i === currentIndex) activeRange = range;
  }
  try {
    if (ranges.length) registry.set(HIGHLIGHT_ALL, new globalThis.Highlight(...ranges));
    else registry.delete(HIGHLIGHT_ALL);
    if (activeRange) registry.set(HIGHLIGHT_CURRENT, new globalThis.Highlight(activeRange));
    else registry.delete(HIGHLIGHT_CURRENT);
  } catch {
    /* ignore */
  }
}

export function createNovelSearch({ host, getContent, onJumpHit, announce } = {}) {
  let open = false;
  let hits = [];
  let index = -1;
  let timer = 0;

  const input = el('input', {
    class: 'novel-search-input',
    type: 'search',
    placeholder: 'Search this chapter…',
    'aria-label': 'Search this chapter',
    autocomplete: 'off',
    spellcheck: 'false',
  });
  const countEl = el('span', { class: 'novel-search-count', role: 'status', 'aria-live': 'polite' }, '0/0');
  const prevBtn = el('button', { type: 'button', class: 'reader-icon-btn', 'aria-label': 'Previous match', onClick: () => step(-1) }, icon('chevron-left', { size: 20 }));
  const nextBtn = el('button', { type: 'button', class: 'reader-icon-btn', 'aria-label': 'Next match', onClick: () => step(1) }, icon('chevron-right', { size: 20 }));
  const closeBtn = el('button', { type: 'button', class: 'reader-icon-btn', 'aria-label': 'Close search', onClick: () => close() }, icon('close', { size: 20 }));

  const form = el(
    'form',
    {
      class: 'novel-search',
      id: 'novel-search',
      role: 'search',
      'aria-label': 'Search this chapter',
      hidden: true,
      onSubmit: (event) => {
        event.preventDefault();
        step(1);
      },
    },
    icon('search', { size: 20 }),
    input,
    countEl,
    prevBtn,
    nextBtn,
    closeBtn,
  );

  function syncCount() {
    countEl.textContent = `${hits.length ? index + 1 : 0}/${hits.length}`;
  }

  function run(query) {
    const content = typeof getContent === 'function' ? getContent() : null;
    hits = content ? searchBlocks(content, query) : [];
    index = hits.length > 0 ? 0 : -1;
    syncCount();
    if (content) paintHighlights(content, hits, index);
    if (index >= 0 && typeof onJumpHit === 'function') {
      onJumpHit({ blockIdx: hits[index].blockIdx, charOffset: hits[index].byteStart });
    }
    return hits.length;
  }

  function step(delta = 1) {
    if (!hits.length) return;
    index = (index + delta + hits.length) % hits.length;
    syncCount();
    const content = typeof getContent === 'function' ? getContent() : null;
    if (content) paintHighlights(content, hits, index);
    if (typeof onJumpHit === 'function') {
      onJumpHit({ blockIdx: hits[index].blockIdx, charOffset: hits[index].byteStart });
    }
  }

  function openBar() {
    open = true;
    form.hidden = false;
    try {
      input.focus();
      input.select();
    } catch {
      /* ignore */
    }
    if (typeof announce === 'function') announce('Search this chapter');
  }

  function close() {
    if (timer) {
      clearTimeout(timer);
      timer = 0;
    }
    open = false;
    form.hidden = true;
    hits = [];
    index = -1;
    input.value = '';
    syncCount();
    clearHighlights();
  }

  input.addEventListener('input', () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = 0;
      run(input.value);
    }, SEARCH_DEBOUNCE_MS);
  });
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      step(event.shiftKey ? -1 : 1);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      close();
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      step(1);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      step(-1);
    }
  });

  if (host) host.appendChild(form);

  return {
    form,
    open: openBar,
    close,
    isOpen: () => open,
    refresh: () => {
      if (open && input.value.trim()) run(input.value);
    },
    clear: () => {
      hits = [];
      index = -1;
      syncCount();
      clearHighlights();
    },
    destroy: () => {
      close();
      if (form.parentNode) form.parentNode.removeChild(form);
    },
  };
}

export default createNovelSearch;
