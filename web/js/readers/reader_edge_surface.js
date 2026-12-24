// Vundabar Reader — shared DOM edge-pull surface.
//
// Wires the pure `reader_edge_pull.js` state machine to real input and the
// `#reader-edge` overlay (pill + `--edge-progress`):
//   * horizontal paged readers: pointer drag on the stage (touch + mouse),
//     ignored over buttons/inputs and while a text selection is active,
//   * vertical scrollers (webtoon / scroll-mode novel): touch drag at the
//     top/bottom edge (native scrolling is untouched elsewhere),
//   * wheel/trackpad pull for every reader, gated by a 220 ms edge-arrival
//     dwell (`EDGE_DWELL_MS`) so scrolling into an edge never accidentally
//     starts a transition,
//   * commit when the state machine arms (progress >= 1.0, hysteresis 0.85),
//     muted boundaries show the `Start` / `Finished` cue and never navigate,
//   * rAF spring retract (`springStep`) on cancel; under `prefers-reduced-
//     motion` the pill crossfades in place instead of stretching.
//
// The engine supplies a config via `getConfig()`:
//   { axis: 'x'|'y', rtl: boolean,
//     isBoundary(dir): boolean, canGo(dir): boolean,
//     labelFor(dir): string, onCommit(dir): void }

import { el } from '../../core/components.js';
import { createEdgePullState, springStep, EDGE_DWELL_MS } from './reader_edge_pull.js';
import { hasActiveSelection } from './reader_hud.js';

const EDGE_COMMIT_DISTANCE_X = 140;
const EDGE_COMMIT_DISTANCE_Y = 110;

function isInteractiveTarget(target) {
  if (!target || typeof target.closest !== 'function') return false;
  try {
    return Boolean(target.closest('button, a, input, select, textarea, [role="button"], [role="slider"], dialog, [contenteditable="true"]'));
  } catch {
    return false;
  }
}

export function createEdgeSurface({ stage, announce = () => {}, isReducedMotion = () => false, getConfig = () => null } = {}) {
  const labelEl = el('span', { class: 'reader-edge-label' });
  const overlay = el(
    'div',
    { class: 'reader-edge', id: 'reader-edge', 'aria-hidden': 'true', hidden: true },
    el('div', { class: 'reader-edge-pill' }, el('span', { class: 'reader-edge-glyph', 'aria-hidden': 'true' }), labelEl),
  );
  stage.appendChild(overlay);

  let destroyed = false;
  let edgeState = null;
  let edgeRaf = 0;
  let edgeHideTimer = 0;
  let edgeWheelTimer = 0;
  let edgeWheel = null;
  let edgeWheelDir = '';
  let edgeEdgeSince = 0;
  let pointer = null;
  let touch = null;
  let lastAnnouncedCue = '';
  let lastAnnouncedArm = false;

  function reduced() {
    try {
      return Boolean(isReducedMotion());
    } catch {
      return false;
    }
  }

  function config() {
    try {
      return getConfig();
    } catch {
      return null;
    }
  }

  function say(text) {
    try {
      announce(text);
    } catch {
      /* ignore */
    }
  }

  function resetTimers() {
    if (edgeHideTimer) {
      clearTimeout(edgeHideTimer);
      edgeHideTimer = 0;
    }
    if (edgeWheelTimer) {
      clearTimeout(edgeWheelTimer);
      edgeWheelTimer = 0;
    }
    if (edgeRaf) {
      cancelAnimationFrame(edgeRaf);
      edgeRaf = 0;
    }
  }

  function labelFor(state, cfg) {
    const cue = state.cue();
    if (cue === 'Start') return 'Start of book';
    if (cue === 'Finished') return 'Finished';
    const dir = state.direction();
    const custom = cfg && typeof cfg.labelFor === 'function' ? cfg.labelFor(dir) : '';
    return custom || (dir === 'forward' ? 'Next' : 'Previous');
  }

  function renderEdge(state, label) {
    const cfg = config();
    const progress = state.progress();
    overlay.hidden = false;
    overlay.dataset.state = state.state();
    overlay.dataset.direction = state.direction() === 'none' ? 'backward' : state.direction();
    overlay.dataset.muted = state.isMuted() ? 'true' : 'false';
    overlay.dataset.armed = state.isArmed() ? 'true' : 'false';
    overlay.classList.toggle('is-reduced', reduced());
    overlay.style.setProperty('--edge-progress', Math.max(0, Math.min(1.2, progress)).toFixed(3));
    labelEl.textContent = label || '';
    const cue = state.cue();
    if (cue && cue !== lastAnnouncedCue) {
      lastAnnouncedCue = cue;
      say(cue === 'Start' ? 'Start of book' : 'Finished');
    } else if (!cue) {
      lastAnnouncedCue = '';
    }
    if (state.isArmed() && !lastAnnouncedArm) {
      lastAnnouncedArm = true;
      if (!cue) say(label ? `Release to open ${label}` : 'Release to continue');
    } else if (!state.isArmed()) {
      lastAnnouncedArm = false;
    }
    void cfg;
  }

  function hideEdge() {
    resetTimers();
    overlay.hidden = true;
    overlay.dataset.state = 'IDLE';
    overlay.dataset.armed = 'false';
    overlay.style.setProperty('--edge-progress', '0');
    edgeState = null;
    edgeWheel = null;
    edgeWheelDir = '';
    edgeEdgeSince = 0;
    lastAnnouncedCue = '';
    lastAnnouncedArm = false;
  }

  function retractEdge(state) {
    if (!state) {
      hideEdge();
      return;
    }
    resetTimers();
    const from = Math.max(0, Math.min(1, state.progress()));
    const result = state.result ? state.result() : null;
    overlay.dataset.state = 'CANCELLING';
    overlay.dataset.muted = state.isMuted() ? 'true' : 'false';
    if (state.finish) state.finish();
    edgeState = null;
    edgeWheel = null;
    edgeWheelDir = '';
    edgeEdgeSince = 0;
    lastAnnouncedCue = '';
    lastAnnouncedArm = false;
    const crossfade = reduced() || (result && result.animation === 'crossfade');
    if (crossfade || from <= 0.001) {
      hideEdge();
      return;
    }
    let anim = { position: from, velocity: 0 };
    const tick = () => {
      const step = springStep({ ...anim, target: 0, stiffness: 260, damping: 26, dt: 1 / 60 });
      anim = { position: step.position, velocity: step.velocity };
      overlay.style.setProperty('--edge-progress', Math.max(0, anim.position).toFixed(3));
      overlay.classList.toggle('is-reduced', reduced());
      if (step.settled || destroyed) {
        hideEdge();
        return;
      }
      edgeRaf = requestAnimationFrame(tick);
    };
    edgeRaf = requestAnimationFrame(tick);
  }

  function commitEdge(state, cfg) {
    const dir = state.direction();
    const result = state.result ? state.result() : { commit: true, animation: reduced() ? 'crossfade' : 'spring' };
    const label = labelFor(state, cfg);
    overlay.hidden = false;
    overlay.dataset.state = 'COMMITTING';
    overlay.dataset.armed = 'true';
    overlay.classList.toggle('is-reduced', reduced() || result.animation === 'crossfade');
    overlay.style.setProperty('--edge-progress', result.animation === 'crossfade' ? '0' : '1');
    labelEl.textContent = label;
    say(label ? `Opening ${label}` : 'Opening');
    edgeState = null;
    edgeWheel = null;
    edgeWheelDir = '';
    edgeEdgeSince = 0;
    lastAnnouncedCue = '';
    lastAnnouncedArm = false;
    resetTimers();
    edgeHideTimer = setTimeout(() => {
      edgeHideTimer = 0;
      if (!destroyed) hideEdge();
    }, result.animation === 'crossfade' ? 140 : 200);
    if (cfg && typeof cfg.onCommit === 'function') cfg.onCommit(dir);
  }

  function createGestureState(dir, commitDistance, cfg) {
    const canBack = cfg && typeof cfg.canGo === 'function' ? Boolean(cfg.canGo('backward')) : false;
    const canForward = cfg && typeof cfg.canGo === 'function' ? Boolean(cfg.canGo('forward')) : false;
    return createEdgePullState({
      reducedMotion: reduced(),
      rtl: false,
      mutedStart: !canBack,
      mutedEnd: !canForward,
      commitDistance,
      axis: cfg && cfg.axis === 'y' ? 'y' : 'x',
    });
  }

  // --- pointer (horizontal paged readers) ---------------------------------------
  function onPointerDown(event) {
    if (destroyed) return;
    const cfg = config();
    if (!cfg || cfg.axis !== 'x') return;
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    if (isInteractiveTarget(event.target)) return;
    if (hasActiveSelection()) return;
    pointer = {
      id: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      state: null,
      dir: null,
      ignored: false,
      lastX: event.clientX,
      lastT: performance.now(),
      velocity: 0,
    };
  }

  function onPointerMove(event) {
    if (!pointer || event.pointerId !== pointer.id || destroyed) return;
    const cfg = config();
    if (!cfg || cfg.axis !== 'x') {
      pointer = null;
      return;
    }
    if (pointer.ignored) return;
    const now = performance.now();
    const dx = event.clientX - pointer.startX;
    const dy = event.clientY - pointer.startY;
    if (!pointer.state) {
      if (Math.abs(dx) < 6 && Math.abs(dy) < 6) return;
      if (hasActiveSelection() || Math.abs(dy) > Math.abs(dx)) {
        pointer.ignored = true;
        return;
      }
      const rtl = Boolean(cfg.rtl);
      const logical = rtl ? -dx : dx;
      const dir = logical > 0 ? 'backward' : 'forward';
      if (typeof cfg.isBoundary !== 'function' || !cfg.isBoundary(dir)) {
        pointer.ignored = true;
        return;
      }
      pointer.state = createGestureState(dir, EDGE_COMMIT_DISTANCE_X, cfg);
      pointer.dir = dir;
      pointer.state.startPull(pointer.startX);
      pointer.state.movePull(event.clientX);
      edgeState = pointer.state;
      pointer.lastX = event.clientX;
      pointer.lastT = now;
      renderEdge(pointer.state, labelFor(pointer.state, cfg));
      if (event.cancelable) event.preventDefault();
      return;
    }
    const state = pointer.state;
    if (state.direction() !== 'none' && state.direction() !== pointer.dir) {
      pointer.ignored = true;
      retractEdge(state);
      return;
    }
    const dt = Math.max(1, now - pointer.lastT);
    pointer.velocity = (event.clientX - pointer.lastX) / dt;
    pointer.lastX = event.clientX;
    pointer.lastT = now;
    state.movePull(event.clientX);
    renderEdge(state, labelFor(state, cfg));
    if (event.cancelable) event.preventDefault();
  }

  function onPointerUp(event) {
    if (!pointer || event.pointerId !== pointer.id) return;
    const active = pointer;
    pointer = null;
    if (!active.state || active.ignored) return;
    const cfg = config();
    const state = active.state;
    const result = state.endPull(active.velocity || 0);
    if (result.commit && cfg) commitEdge(state, cfg);
    else retractEdge(state);
  }

  function onPointerCancel(event) {
    if (!pointer || event.pointerId !== pointer.id) return;
    const active = pointer;
    pointer = null;
    if (active.state && !active.ignored) {
      active.state.cancel();
      retractEdge(active.state);
    }
  }

  // --- touch (vertical scrollers: webtoon / scroll-mode novel) --------------------
  function onTouchStart(event) {
    if (destroyed) return;
    const cfg = config();
    if (!cfg || cfg.axis !== 'y') return;
    if (!event.touches || event.touches.length !== 1) {
      touch = null;
      return;
    }
    if (isInteractiveTarget(event.target) || hasActiveSelection()) {
      touch = null;
      return;
    }
    const t = event.touches[0];
    touch = {
      id: t.identifier,
      startX: t.clientX,
      startY: t.clientY,
      state: null,
      dir: null,
      ignored: false,
      lastY: t.clientY,
      lastT: performance.now(),
      velocity: 0,
    };
  }

  function onTouchMove(event) {
    if (!touch || destroyed) return;
    const cfg = config();
    if (!cfg || cfg.axis !== 'y') return;
    const t = Array.from(event.touches || []).find((item) => item.identifier === touch.id);
    if (!t) return;
    const dy = t.clientY - touch.startY;
    const dx = t.clientX - touch.startX;
    if (!touch.state) {
      if (Math.abs(dy) < 8) return;
      if (Math.abs(dx) > Math.abs(dy) || hasActiveSelection()) {
        touch.ignored = true;
        return;
      }
      const dir = dy > 0 ? 'backward' : 'forward';
      if (typeof cfg.isBoundary !== 'function' || !cfg.isBoundary(dir)) {
        touch.ignored = true;
        return;
      }
      touch.state = createGestureState(dir, EDGE_COMMIT_DISTANCE_Y, cfg);
      touch.dir = dir;
      touch.state.startPull(touch.startY);
      edgeState = touch.state;
      touch.lastY = t.clientY;
      touch.lastT = performance.now();
    }
    const state = touch.state;
    if (state.direction() !== 'none' && state.direction() !== touch.dir) {
      touch.ignored = true;
      retractEdge(state);
      return;
    }
    const now = performance.now();
    const dt = Math.max(1, now - touch.lastT);
    touch.velocity = (t.clientY - touch.lastY) / dt;
    touch.lastY = t.clientY;
    touch.lastT = now;
    state.movePull(t.clientY);
    renderEdge(state, labelFor(state, cfg));
    if (event.cancelable) event.preventDefault();
  }

  function onTouchEnd() {
    if (!touch) return;
    const active = touch;
    touch = null;
    if (!active.state || active.ignored) return;
    const cfg = config();
    const state = active.state;
    const result = state.endPull(active.velocity || 0);
    if (result.commit && cfg) commitEdge(state, cfg);
    else retractEdge(state);
  }

  function onTouchCancel() {
    if (!touch) return;
    const active = touch;
    touch = null;
    if (active.state && !active.ignored) {
      active.state.cancel();
      retractEdge(active.state);
    }
  }

  // --- wheel / trackpad (all readers; 220 ms edge-arrival dwell) ----------------
  function resetWheelWindow() {
    edgeWheelDir = '';
    edgeEdgeSince = 0;
  }

  function finishWheel() {
    edgeWheelTimer = 0;
    if (!edgeWheel || destroyed) return;
    const wheel = edgeWheel;
    edgeWheel = null;
    const cfg = config();
    const state = wheel.state;
    const result = state.endPull(0);
    if (result.commit && cfg) commitEdge(state, cfg);
    else retractEdge(state);
  }

  function onWheel(event) {
    if (destroyed) return;
    const cfg = config();
    if (!cfg) return;
    if (event.ctrlKey || event.metaKey) return; // zoom gestures belong to the engine
    const axisY = cfg.axis === 'y';
    const primary = axisY ? event.deltaY : Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (!primary) return;
    const dir = primary > 0 ? 'forward' : 'backward';
    if (typeof cfg.isBoundary !== 'function' || !cfg.isBoundary(dir)) {
      if (edgeWheel) finishWheel();
      resetWheelWindow();
      return;
    }
    const now = performance.now();
    if (!edgeWheel || edgeWheel.dir !== dir) {
      if (edgeWheel) finishWheel();
      if (edgeWheelDir !== dir) {
        edgeWheelDir = dir;
        edgeEdgeSince = now;
      }
      if (now - edgeEdgeSince < EDGE_DWELL_MS) return; // edge-arrival dwell
      const state = createGestureState(dir, axisY ? EDGE_COMMIT_DISTANCE_Y : EDGE_COMMIT_DISTANCE_X, cfg);
      state.startPull(0);
      edgeWheel = { dir, state, cum: 0 };
      edgeState = state;
    }
    if (event.cancelable) event.preventDefault();
    edgeWheel.cum += Math.abs(primary);
    const signed = edgeWheel.dir === 'backward' ? edgeWheel.cum : -edgeWheel.cum;
    edgeWheel.state.movePull(signed);
    renderEdge(edgeWheel.state, labelFor(edgeWheel.state, cfg));
    if (edgeWheelTimer) clearTimeout(edgeWheelTimer);
    edgeWheelTimer = setTimeout(finishWheel, 170);
  }

  // --- listeners -------------------------------------------------------------------
  stage.addEventListener('pointerdown', onPointerDown);
  window.addEventListener('pointermove', onPointerMove);
  window.addEventListener('pointerup', onPointerUp);
  window.addEventListener('pointercancel', onPointerCancel);
  stage.addEventListener('touchstart', onTouchStart, { passive: true });
  stage.addEventListener('touchmove', onTouchMove, { passive: false });
  stage.addEventListener('touchend', onTouchEnd, { passive: true });
  stage.addEventListener('touchcancel', onTouchCancel, { passive: true });
  stage.addEventListener('wheel', onWheel, { passive: false });

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    pointer = null;
    touch = null;
    resetTimers();
    stage.removeEventListener('pointerdown', onPointerDown);
    window.removeEventListener('pointermove', onPointerMove);
    window.removeEventListener('pointerup', onPointerUp);
    window.removeEventListener('pointercancel', onPointerCancel);
    stage.removeEventListener('touchstart', onTouchStart);
    stage.removeEventListener('touchmove', onTouchMove);
    stage.removeEventListener('touchend', onTouchEnd);
    stage.removeEventListener('touchcancel', onTouchCancel);
    stage.removeEventListener('wheel', onWheel);
    if (overlay.parentNode) overlay.parentNode.removeChild(overlay);
  }

  return { element: overlay, destroy, hide: hideEdge, reset: hideEdge, state: () => edgeState };
}

export default createEdgeSurface;
