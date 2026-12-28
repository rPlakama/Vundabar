// Vundabar Web Shell — global keyboard shortcut controller for the Watch player.
//
// Active only while the player view is mounted and no `<dialog>` or menu is
// open. Ignores editable form controls (`<input>`, `<textarea>`, `<select>`,
// `[contenteditable]`) and lets native buttons/links/summary controls handle
// Space themselves. Global Space handling only applies when focus is not on an
// interactive control, so a focused Skip Intro/Close/transport button is never
// hijacked into play/pause.
//
// Shortcuts:
//   Space / K        play / pause (replay when ended)
//   ArrowLeft / J    seek back 10 s (accumulates + debounces rapid presses)
//   ArrowRight / L   seek forward 10 s (accumulates + debounces rapid presses)
//   Shift+Left/Right seek ±30 s
//   ArrowUp / Down   volume ±5%
//   M                mute / unmute
//   F                fullscreen
//   C                toggle subtitles
//   G / H            subtitle timing earlier / later by 100 ms
//   < / >            playback speed down / up
//   P                picture-in-picture
//   PageUp/PageDown  previous / next chapter
//   ?                keyboard shortcut help
//   0–9              seek to 0%–90% of duration
//   Escape           exit fullscreen → close stats → leave player

export function isEditableTarget(target) {
  if (!target || typeof target.closest !== 'function') return false;
  return !!target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]');
}

export function isNativeSpaceTarget(target) {
  if (!target || typeof target.closest !== 'function') return false;
  return !!target.closest('button, a[href], summary, [role="button"], [role="link"]');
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
 *   onSubtitleOffset: (deltaMs: number) => void,
 *   onSpeedStep: (direction: number) => void,
 *   onTogglePip: () => void,
 *   onChapter: (direction: number) => void,
 *   onOpenHelp: () => void,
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
    if (isEditableTarget(target)) return;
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

    // Space: only treat it as play/pause when focus is not on a native
    // button/link control (those must receive their own activation).
    if (isSpaceKey(event)) {
      if (isNativeSpaceTarget(target)) return;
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
      const step = event.shiftKey ? 30000 : 10000;
      handlers.onSeekRelative(key === 'ArrowLeft' ? -step : step);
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

    if (key === 'g' || key === 'G') {
      event.preventDefault();
      if (typeof handlers.onSubtitleOffset === 'function') handlers.onSubtitleOffset(-100);
      return;
    }

    if (key === 'h' || key === 'H') {
      event.preventDefault();
      if (typeof handlers.onSubtitleOffset === 'function') handlers.onSubtitleOffset(100);
      return;
    }

    if (key === '<' || key === '>') {
      event.preventDefault();
      if (event.repeat) return;
      if (typeof handlers.onSpeedStep === 'function') handlers.onSpeedStep(key === '<' ? -1 : 1);
      return;
    }

    if (key === 'P' && event.shiftKey) {
      event.preventDefault();
      if (event.repeat) return;
      if (typeof handlers.onPrevEpisode === 'function') handlers.onPrevEpisode();
      return;
    }

    if (key === 'N' && event.shiftKey) {
      event.preventDefault();
      if (event.repeat) return;
      if (typeof handlers.onNextEpisode === 'function') handlers.onNextEpisode();
      return;
    }

    if (key === 'p' || key === 'P') {
      event.preventDefault();
      if (event.repeat) return;
      if (typeof handlers.onTogglePip === 'function') handlers.onTogglePip();
      return;
    }

    if (key === 'PageUp' || key === 'PageDown') {
      event.preventDefault();
      if (typeof handlers.onChapter === 'function') handlers.onChapter(key === 'PageUp' ? -1 : 1);
      return;
    }

    if (key === '?') {
      event.preventDefault();
      if (event.repeat) return;
      if (typeof handlers.onOpenHelp === 'function') handlers.onOpenHelp();
      return;
    }

    if (key.length === 1 && key >= '0' && key <= '9') {
      event.preventDefault();
      if (event.repeat) return;
      handlers.onInteract();
      handlers.onSeekPercent(Number(key) / 10);
    }
  }

  window.addEventListener('keydown', onKeydown, { signal });

  return () => {
    try {
      ac.abort();
    } catch {
      /* ignore */
    }
  };
}

export default bindPlayerShortcuts;
