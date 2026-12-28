// Vundabar Web Shell — timeline / scrub / skip-pill controller for the player.
//
// Owns the timeline UI state (position, duration, buffer, chapter ticks, skip
// segments, drag state) so `player_view.js` stays focused on orchestration.
// Wires:
//   - `#player-timeline` (`role="slider"`): click-to-seek, pointer drag with
//     live time/progress/trickplay preview, keyboard (←/→ ±5 s, Shift ±30 s,
//     Home/End) and ARIA value updates. PageUp/PageDown bubbles to the global
//     shortcut controller for chapter navigation.
//   - `#player-progress`, `#player-buffer`, `#player-ticks` (chapter marks).
//   - `#player-time` label + `#trickplay-preview` hover preview (via trickplay).
//   - `#player-skip-intro`: a pill present in the DOM only while the playhead
//     is inside an intro/recap/outro segment; clicking seeks to `end_ms`.
// All listeners are registered with an AbortController signal; `destroy()`
// removes them and any pending timers/ghost nodes.

import { clearChildren, clamp, el, formatDuration, icon } from '../core/components.js';
import { t } from '../core/i18n.js';

const SKIP_LABEL_KEYS = {
  intro: 'player.skipIntro',
  recap: 'player.skipRecap',
  outro: 'player.skipOutro',
  preview: 'player.skipPreview',
};

function fmt(ms) {
  const value = Number(ms);
  return formatDuration(Number.isFinite(value) && value > 0 ? value : 0);
}

/**
 * @param {{
 *   refs: object,                    // player_chrome refs (timelineEl, progressEl, bufferEl, ticksEl, timeEl, skipSlot)
 *   trickplay?: { available: () => boolean, show: (ms: number, x: number) => void, hide: () => void },
 *   onSeek: (targetMs: number) => void,
 *   onInteract?: () => void,
 * }} options
 */
export function createTimelineController({ refs, trickplay, onSeek, onSeekRelative, onInteract } = {}) {
  const ac = new AbortController();
  const signal = ac.signal;
  const seek = typeof onSeek === 'function' ? onSeek : () => {};
  const seekRelative = typeof onSeekRelative === 'function' ? onSeekRelative : null;
  const interact = typeof onInteract === 'function' ? onInteract : () => {};

  let durationMs = 0;
  let positionMs = 0;
  let lastEnginePosMs = 0;
  let bufferedMs = 0;
  let segments = [];
  let skipEl = null;
  let skipKey = '';
  let dragging = false;
  let dragTarget = 0;
  let ignoreNextClick = false;
  let ignoreTimer = 0;
  let disposed = false;

  function currentDuration() {
    return durationMs > 0 ? durationMs : 0;
  }

  function hideTrickplay() {
    if (trickplay && typeof trickplay.hide === 'function') trickplay.hide();
  }

  function clearSkip() {
    const hadFocus = !!(skipEl && document.activeElement && skipEl.contains(document.activeElement));
    if (skipEl) {
      try {
        skipEl.remove();
      } catch {
        /* ignore */
      }
    }
    skipEl = null;
    skipKey = '';
    if (hadFocus) {
      try {
        refs.timelineEl.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    }
  }

  function updateBufferUi() {
    const duration = currentDuration();
    const pct = duration > 0 ? clamp((bufferedMs / duration) * 100, 0, 100) : 0;
    refs.bufferEl.style.width = `${pct}%`;
  }

  function updateSkip(pos) {
    if (pos === undefined && segments.length) pos = positionMs;
    const current = pos === undefined ? positionMs : pos;
    if (!segments.length) {
      clearSkip();
      return;
    }
    const seg = segments.find((entry) => entry && current >= Number(entry.start_ms) && current < Number(entry.end_ms));
    if (!seg) {
      clearSkip();
      return;
    }
    const key = `${seg.kind}:${seg.start_ms}:${seg.end_ms}`;
    if (skipEl && skipKey === key) return;
    clearSkip();
    const label = SKIP_LABEL_KEYS[seg.kind] ? t(SKIP_LABEL_KEYS[seg.kind]) : t('player.skip');
    const button = el(
      'button',
      {
        id: 'player-skip-intro',
        type: 'button',
        class: 'player-skip-pill',
        onClick: () => {
          interact();
          seek(Number(seg.end_ms));
        },
      },
      icon('skip', { size: 20 }),
      el('span', {}, label),
    );
    refs.skipSlot.append(button);
    skipEl = button;
    skipKey = key;
  }

  function updateTimeUi(posMs, durMs, nextBufferedMs) {
    const dur = Number(durMs) > 0 ? Number(durMs) : 0;
    const rawPos = Number(posMs) || 0;
    const pos = clamp(rawPos, 0, dur > 0 ? dur : rawPos);
    if (nextBufferedMs !== undefined) bufferedMs = Number(nextBufferedMs) || 0;
    const pct = dur > 0 ? clamp((pos / dur) * 100, 0, 100) : 0;
    refs.progressEl.style.width = `${pct}%`;
    updateBufferUi();
    refs.timeEl.textContent = `${fmt(pos)} / ${fmt(dur)}`;
    refs.timelineEl.setAttribute('aria-valuemax', String(Math.round(dur)));
    refs.timelineEl.setAttribute('aria-valuenow', String(Math.round(pos)));
    refs.timelineEl.setAttribute('aria-valuetext', `${fmt(pos)} of ${fmt(dur)}`);
    updateSkip(pos);
  }

  // --- Public state updates ---------------------------------------------------

  function reset(nextDurationMs) {
    durationMs = Number(nextDurationMs) > 0 ? Number(nextDurationMs) : 0;
    positionMs = 0;
    lastEnginePosMs = 0;
    bufferedMs = 0;
    segments = [];
    clearSkip();
    updateTimeUi(0, durationMs, 0);
  }

  function setDuration(nextDurationMs) {
    if (Number(nextDurationMs) > 0) durationMs = Number(nextDurationMs);
    updateTimeUi(positionMs, durationMs, bufferedMs);
  }

  function handleMeta(info) {
    const data = info || {};
    if (Number(data.duration_ms) > 0) durationMs = Number(data.duration_ms);
    segments = Array.isArray(data.segments) ? data.segments : [];
    renderTicks(data.chapters);
    updateTimeUi(positionMs, currentDuration(), bufferedMs);
  }

  function handleTime(payload) {
    const data = payload || {};
    if (Number(data.durationMs) > 0) durationMs = Number(data.durationMs);
    lastEnginePosMs = Number(data.positionMs) || 0;
    bufferedMs = Number(data.bufferedMs) || 0;
    if (dragging) {
      updateBufferUi();
      return;
    }
    positionMs = lastEnginePosMs;
    updateTimeUi(positionMs, currentDuration(), bufferedMs);
  }

  function handleBuffer(payload) {
    bufferedMs = Number(payload && payload.bufferedMs) || 0;
    if (dragging) return;
    updateBufferUi();
  }

  function settleForState(state) {
    if (state === 'loading' || state === 'error' || state === 'ended') {
      clearSkip();
      hideTrickplay();
    }
  }

  function renderTicks(chapters) {
    clearChildren(refs.ticksEl);
    const duration = currentDuration();
    if (!Array.isArray(chapters) || duration <= 0) return;
    for (const chapter of chapters) {
      const at = Number(chapter && chapter.start_ms);
      if (!Number.isFinite(at) || at <= 0 || at >= duration) continue;
      const tick = el('span', { class: 'player-chapter-tick', 'aria-hidden': 'true' });
      tick.style.left = `${clamp((at / duration) * 100, 0, 100)}%`;
      if (chapter.title) tick.setAttribute('title', String(chapter.title));
      refs.ticksEl.append(tick);
    }
  }

  // --- Scrubbing --------------------------------------------------------------

  function timeFromClientX(clientX) {
    const rect = refs.timelineEl.getBoundingClientRect();
    const ratio = rect.width > 0 ? clamp((clientX - rect.left) / rect.width, 0, 1) : 0;
    return ratio * currentDuration();
  }

  function seekTo(ms) {
    const dur = currentDuration();
    if (dur <= 0 || disposed) return;
    const target = clamp(Number(ms) || 0, 0, dur);
    positionMs = target;
    updateTimeUi(target, dur, bufferedMs);
    seek(target);
  }

  function scrubTo(clientX) {
    dragTarget = timeFromClientX(clientX);
    positionMs = dragTarget;
    updateTimeUi(dragTarget, currentDuration(), bufferedMs);
    if (trickplay && trickplay.available() && currentDuration() > 0) trickplay.show(dragTarget, clientX);
  }

  // --- Pointer interaction ------------------------------------------------------

  refs.timelineEl.addEventListener(
    'pointerdown',
    (event) => {
      if (event.pointerType === 'mouse' && event.button !== 0) return;
      if (currentDuration() <= 0) return;
      dragging = true;
      dragTarget = timeFromClientX(event.clientX);
      try {
        refs.timelineEl.setPointerCapture(event.pointerId);
      } catch {
        /* ignore */
      }
      refs.timelineEl.classList.add('is-scrubbing');
      interact();
      event.preventDefault();
      scrubTo(event.clientX);
    },
    { signal },
  );

  refs.timelineEl.addEventListener(
    'pointermove',
    (event) => {
      if (dragging) {
        scrubTo(event.clientX);
        return;
      }
      if (trickplay && trickplay.available() && currentDuration() > 0) {
        trickplay.show(timeFromClientX(event.clientX), event.clientX);
      }
    },
    { signal },
  );

  function endScrub(event) {
    if (!dragging) return;
    dragging = false;
    refs.timelineEl.classList.remove('is-scrubbing');
    try {
      refs.timelineEl.releasePointerCapture(event.pointerId);
    } catch {
      /* ignore */
    }
    if (typeof event.clientX === 'number' && Number.isFinite(event.clientX)) {
      dragTarget = timeFromClientX(event.clientX);
    }
    ignoreNextClick = true;
    clearTimeout(ignoreTimer);
    ignoreTimer = window.setTimeout(() => {
      ignoreNextClick = false;
      ignoreTimer = 0;
    }, 300);
    seekTo(dragTarget);
    if (event.pointerType === 'touch') hideTrickplay();
    interact();
  }

  refs.timelineEl.addEventListener('pointerup', endScrub, { signal });
  refs.timelineEl.addEventListener(
    'pointercancel',
    (event) => {
      if (!dragging) return;
      dragging = false;
      refs.timelineEl.classList.remove('is-scrubbing');
      try {
        refs.timelineEl.releasePointerCapture(event.pointerId);
      } catch {
        /* ignore */
      }
      positionMs = lastEnginePosMs;
      updateTimeUi(positionMs, currentDuration(), bufferedMs);
    },
    { signal },
  );
  refs.timelineEl.addEventListener(
    'pointerleave',
    () => {
      if (!dragging) hideTrickplay();
    },
    { signal },
  );
  refs.timelineEl.addEventListener(
    'click',
    (event) => {
      if (ignoreNextClick) {
        ignoreNextClick = false;
        return;
      }
      // Keyboard/assistive synthetic clicks carry no coordinates; ignore them.
      if (event.detail === 0) return;
      seekTo(timeFromClientX(event.clientX));
    },
    { signal },
  );
  refs.timelineEl.addEventListener(
    'keydown',
    (event) => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      const step = event.shiftKey ? 30000 : 5000;
      const duration = currentDuration();
      let delta = null;
      let absolute = null;
      switch (event.key) {
        case 'ArrowLeft':
        case 'ArrowDown':
          delta = -step;
          break;
        case 'ArrowRight':
        case 'ArrowUp':
          delta = step;
          break;
        case 'Home':
          absolute = 0;
          break;
        case 'End':
          absolute = duration;
          break;
        default:
          return;
      }
      event.preventDefault();
      event.stopPropagation();
      interact();
      if (delta !== null && seekRelative) {
        seekRelative(delta);
      } else {
        seekTo(absolute !== null ? absolute : positionMs + (delta || 0));
      }
    },
    { signal },
  );

  function destroy() {
    if (disposed) return;
    disposed = true;
    clearTimeout(ignoreTimer);
    ignoreTimer = 0;
    try {
      ac.abort();
    } catch {
      /* ignore */
    }
    hideTrickplay();
    clearSkip();
  }

  reset(0);

  return {
    getDurationMs: currentDuration,
    getPositionMs: () => positionMs,
    getBufferedMs: () => bufferedMs,
    reset,
    setDuration,
    handleMeta,
    handleTime,
    handleBuffer,
    settleForState,
    renderTicks,
    clearSkip,
    hideTrickplay,
    refresh: () => updateTimeUi(positionMs, currentDuration(), bufferedMs),
    destroy,
  };
}

export default createTimelineController;
