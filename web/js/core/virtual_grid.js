// Vundabar — virtualized responsive grid: absolute-positioned cells inside a
// height-sized relative container, driven by wasm.js grid math
// (columnsForWidth / computeGridWindow; identical pure-JS fallbacks).
import { el, warn, appendChildren } from './dom.js';
import { columnsForWidth, computeGridWindow } from './wasm.js';

function normalizeNumber(value, fallback, min = 0) {
  const n = Number(value);
  return Number.isFinite(n) ? Math.max(min, n) : fallback;
}

/**
 * Virtualized responsive grid. `container` is an empty Element created by the
 * caller; `renderItem(item, index)` returns the Element for one cell.
 * Cards are absolutely positioned inside `container` (CSSOM `--vnd-x/y/w` vars,
 * container height = window totalHeight) using wasm.js grid math. Scroll uses
 * the window (scroll events captured from any scrollable ancestor); resize uses
 * ResizeObserver + window resize. Robust when the container starts at width 0.
 * Returns `{ update(items), refresh(), destroy() }`.
 */
export function virtualGrid({
  container,
  items = [],
  renderItem,
  minItemWidth = 180,
  maxColumns = 6,
  rowHeight = 280,
  gap = 16,
  overscan = 2,
} = {}) {
  const noop = { update() {}, refresh() {}, destroy() {}, get items() { return []; } };
  if (!container || typeof container.appendChild !== 'function') return noop;

  const gapPx = normalizeNumber(gap, 16, 0);
  const minW = normalizeNumber(minItemWidth, 180, 1);
  const maxCols = Math.min(6, Math.max(2, Math.trunc(normalizeNumber(maxColumns, 6, 2))));
  const minRow = normalizeNumber(rowHeight, 280, 48);
  const over = Math.min(64, Math.max(0, Math.trunc(normalizeNumber(overscan, 2, 0))));

  const state = {
    items: Array.isArray(items) ? items.slice() : [],
    destroyed: false,
    nodes: new Map(),
    width: 0,
    columns: 2,
    cardWidth: 0,
    itemHeight: minRow,
    raf: 0,
    pending: '',
    lastStart: -1,
    lastEnd: -1,
    lastTotalHeight: -1,
    addedRole: false,
    addedClass: false,
    ro: null,
  };

  if (!container.classList.contains('virtual-grid')) {
    container.classList.add('virtual-grid');
    state.addedClass = true;
  }
  if (!container.hasAttribute('role')) {
    container.setAttribute('role', 'list');
    state.addedRole = true;
  }
  container.replaceChildren();

  function viewportSize() {
    return {
      w: window.innerWidth || document.documentElement.clientWidth || 1024,
      h: window.innerHeight || document.documentElement.clientHeight || 800,
    };
  }

  function measure() {
    const vp = viewportSize();
    let width = container.clientWidth || 0;
    if (width <= 0) {
      const parent = container.parentElement;
      width = parent && parent.clientWidth ? parent.clientWidth : Math.max(240, Math.min(vp.w - 32, 1200));
    }
    state.width = width;
    state.columns = columnsForWidth(width, minW, maxCols);
    const cols = state.columns;
    const rawWidth = (width - gapPx * (cols - 1)) / cols;
    state.cardWidth = Math.max(1, rawWidth);
    state.itemHeight = Math.max(minRow, Math.round(state.cardWidth * 1.5) + 52);
  }

  function clearNodes() {
    for (const node of state.nodes.values()) {
      if (node.isConnected) node.remove();
    }
    state.nodes.clear();
    state.lastStart = -1;
    state.lastEnd = -1;
    if (container.childElementCount > 0) container.replaceChildren();
  }

  function createNode(index) {
    const wrapper = el('div', { class: 'virtual-grid-item', role: 'listitem' });
    let content = null;
    try {
      content = typeof renderItem === 'function' ? renderItem(state.items[index], index) : el('span', {}, String(state.items[index] ?? ''));
    } catch (err) {
      warn('virtualGrid renderItem failed', err);
      content = el('div', { class: 'card' }, 'Unable to render this item.');
    }
    appendChildren(wrapper, [content]);
    return wrapper;
  }

  function positionNode(node, index) {
    const cols = state.columns;
    const row = Math.floor(index / cols);
    const col = index % cols;
    const x = Math.round(col * (state.cardWidth + gapPx));
    const y = Math.round(row * (state.itemHeight + gapPx));
    node.style.setProperty('--vnd-x', `${x}px`);
    node.style.setProperty('--vnd-y', `${y}px`);
    node.style.setProperty('--vnd-w', `${state.cardWidth.toFixed(2)}px`);
  }

  function renderWindow() {
    if (state.destroyed) return;
    if (!(state.cardWidth > 0)) measure();
    const rect = container.getBoundingClientRect();
    const scrollTop = Math.max(0, -rect.top);
    const viewportH = viewportSize().h;
    const count = state.items.length;
    const win = computeGridWindow({
      scrollTop,
      count,
      columns: state.columns,
      itemHeight: state.itemHeight,
      gap: gapPx,
      viewportHeight: viewportH,
      overscan: over,
    });
    const total = Math.ceil(Math.max(0, win.totalHeight));
    if (total !== state.lastTotalHeight) {
      state.lastTotalHeight = total;
      container.style.height = `${total}px`;
    }
    const start = Math.max(0, Math.min(count, win.startIndex));
    const end = Math.max(start, Math.min(count, win.endIndex));
    if (start === state.lastStart && end === state.lastEnd) return;
    state.lastStart = start;
    state.lastEnd = end;
    for (const [index, node] of Array.from(state.nodes.entries())) {
      if (index < start || index >= end) {
        if (node.isConnected) node.remove();
        state.nodes.delete(index);
      }
    }
    for (let index = start; index < end; index += 1) {
      let node = state.nodes.get(index);
      if (!node) {
        node = createNode(index);
        positionNode(node, index);
        state.nodes.set(index, node);
        container.appendChild(node);
      }
    }
  }

  function relayout() {
    if (state.destroyed) return;
    measure();
    for (const [index, node] of state.nodes.entries()) {
      if (index < state.items.length) {
        positionNode(node, index);
      } else {
        if (node.isConnected) node.remove();
        state.nodes.delete(index);
      }
    }
    state.lastStart = -1;
    state.lastEnd = -1;
    renderWindow();
  }

  function schedule(kind = 'window') {
    if (state.destroyed) return;
    if (state.raf) {
      if (kind === 'relayout') state.pending = 'relayout';
      return;
    }
    state.pending = kind;
    state.raf = requestAnimationFrame(() => {
      state.raf = 0;
      const next = state.pending;
      state.pending = '';
      if (state.destroyed) return;
      if (next === 'relayout') relayout();
      else renderWindow();
    });
  }

  const onScroll = (event) => {
    const target = event && event.target;
    if (target && target !== document && target !== window && target.nodeType === 1 && !target.contains(container)) {
      return;
    }
    schedule('window');
  };
  const onResize = () => schedule('relayout');
  window.addEventListener('scroll', onScroll, { passive: true, capture: true });
  window.addEventListener('resize', onResize, { passive: true });
  if (typeof ResizeObserver !== 'undefined') {
    state.ro = new ResizeObserver(() => {
      if (state.destroyed) return;
      const width = container.clientWidth;
      if (width > 0 && Math.abs(width - state.width) > 0.5) schedule('relayout');
    });
    try {
      state.ro.observe(container);
    } catch {
      /* ignore */
    }
  }

  measure();
  renderWindow();

  return {
    get items() {
      return state.items;
    },
    update(nextItems) {
      if (state.destroyed) return;
      const prevItems = state.items;
      const next = Array.isArray(nextItems) ? nextItems.slice() : [];
      state.items = next;
      const prevCols = state.columns;
      const prevWidth = state.cardWidth;
      const prevHeight = state.itemHeight;
      measure();
      const layoutChanged =
        prevCols !== state.columns ||
        Math.abs(prevWidth - state.cardWidth) > 0.01 ||
        prevHeight !== state.itemHeight;
      for (const [index, node] of state.nodes.entries()) {
        if (index >= next.length || prevItems[index] !== next[index]) {
          if (node.isConnected) node.remove();
          state.nodes.delete(index);
        } else if (layoutChanged) {
          positionNode(node, index);
        }
      }
      state.lastStart = -1;
      state.lastEnd = -1;
      renderWindow();
    },
    refresh() {
      if (state.destroyed) return;
      relayout();
    },
    destroy() {
      if (state.destroyed) return;
      state.destroyed = true;
      if (state.raf) {
        cancelAnimationFrame(state.raf);
        state.raf = 0;
      }
      window.removeEventListener('scroll', onScroll, { capture: true });
      window.removeEventListener('resize', onResize);
      if (state.ro) {
        try {
          state.ro.disconnect();
        } catch {
          /* ignore */
        }
        state.ro = null;
      }
      clearNodes();
      container.style.removeProperty('height');
      if (state.addedClass) container.classList.remove('virtual-grid');
      if (state.addedRole) container.removeAttribute('role');
    },
  };
}

export default { virtualGrid };
