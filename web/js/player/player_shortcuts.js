// Vundabar Web Shell — global keyboard shortcut controller for the Watch player.
//
// Active only while the player view is mounted and no `<dialog>` or menu is
// open. Ignores editable form controls (`<input>`, `<textarea>`, `<select>`,
// `[contenteditable]`). Intercepts `Space` on both `keydown` and `keyup` so a
// focused `<button>` can never trigger a duplicate click/toggle.
//
// Shortcuts:
//   Space / K        play / pause (replay when ended)
//   ArrowLeft / J    seek back 10 s (accumulates + debounces rapid presses)
//   ArrowRight / L   seek forward 10 s (accumulates + debounces rapid presses)
//   ArrowUp / Down   volume ±5%
//   M                mute / unmute
//   F                fullscreen
//   C                toggle subtitles
//   0–9              seek to 0%–90% of duration
//   Escape           exit fullscreen → close stats → leave player

function isEditable(target) {
  if (!target || typeof target.closest !== 'function') return false;
  return !!target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]');
}

function isSpaceKey(event) {
  return event.key === ' ' || event.key === 'Spacebar' || event.code === 'Space';
}

/**
 * Bind player keyboard shortcuts on `window`. Returns an unbind function.
 * @param {{
 *   getState: () => string,
 *   isStatsOpen: () => boolean,
 *   onToggle: () => void,
 *   onSeekRelative: (deltaMs: number) => void,
 *   onSeekPercent: (ratio: number) => void,
 *   onVolumeDelta: (delta: number) => void,
 *   onToggleMute: () => void,
 *   onToggleFullscreen: () => void,
 *   onToggleSubtitles: () => void,
 *   onCloseStats: () => void,
 *   onLeave: () => void,
 *   onInteract: () => void,
 * }} handlers
 * @returns {() => void}
 */
export function bindPlayerShortcuts(handlers) {
  const ac = new AbortController();
  const signal = ac.signal;

  function onKeydown(event) {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    const target = event.target && typeof event.target.closest === 'function' ? event.target : null;
    if (isEditable(target)) return;
    if (document.querySelector('dialog[open]')) return;

    const key = event.key;
    if (key === 'Escape') {
      if (document.querySelector('.menu[role="menu"]')) return;
      if (document.fullscreenElement) {
        event.preventDefault();
        handlers.onToggleFullscreen();
        return;
      }
      if (handlers.isStatsOpen()) {
        event.preventDefault();
        event.stopPropagation();
        handlers.onCloseStats();
        return;
      }
      event.preventDefault();
      handlers.onLeave();
      return;
    }

    if (document.querySelector('.menu[role="menu"]')) return;
    const state = handlers.getState();
    if (state === 'error') return;

    // Space: prevent native button click on keyup so focused buttons never double-toggle.
    if (isSpaceKey(event)) {
      if (target && target.closest('#player-error-slot, #player-ended, a[href]')) return;
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onToggle();
      return;
    }

    if (key === 'k' || key === 'K') {
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onToggle();
      return;
    }

    if (key === 'j' || key === 'J') {
      event.preventDefault();
      handlers.onInteract();
      handlers.onSeekRelative(-10000);
      return;
    }

    if (key === 'l' || key === 'L') {
      event.preventDefault();
      handlers.onInteract();
      handlers.onSeekRelative(10000);
      return;
    }

    if (key === 'ArrowLeft' || key === 'ArrowRight') {
      if (target && target.closest('[role="slider"]')) return;
      event.preventDefault();
      handlers.onInteract();
      handlers.onSeekRelative(key === 'ArrowLeft' ? -10000 : 10000);
      return;
    }

    if (key === 'ArrowUp' || key === 'ArrowDown') {
      if (target && target.closest('[role="slider"]')) return;
      event.preventDefault();
      handlers.onInteract();
      handlers.onVolumeDelta(key === 'ArrowUp' ? 0.05 : -0.05);
      return;
    }

    if (key === 'm' || key === 'M') {
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onToggleMute();
      return;
    }

    if (key === 'f' || key === 'F') {
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onToggleFullscreen();
      return;
    }

    if (key === 'c' || key === 'C') {
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onToggleSubtitles();
      return;
    }

    if (key.length === 1 && key >= '0' && key <= '9') {
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onSeekPercent(Number(key) / 10);
    }
  }

  // Belt-and-suspenders: also suppress keyup Space on buttons inside the player
  // so no browser fires a synthetic button click after keydown toggled playback.
  function onKeyup(event) {
    if (!isSpaceKey(event)) return;
    const target = event.target && typeof event.target.closest === 'function' ? event.target : null;
    if (!target || isEditable(target)) return;
    if (document.querySelector('dialog[open], .menu[role="menu"]')) return;
    if (handlers.getState() === 'error') return;
    if (target.closest('#player-error-slot, #player-ended, a[href]')) return;
    if (target.closest('button')) event.preventDefault();
  }

  window.addEventListener('keydown', onKeydown, { signal });
  window.addEventListener('keyup', onKeyup, { signal });

  return () => {
    try {
      ac.abort();
    } catch {
      /* ignore */
    }
  };
}

export default bindPlayerShortcuts;
