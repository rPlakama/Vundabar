// Vundabar Web Shell — pointer/keyboard-independent control-row wiring for the
// Watch player. Owns direct listeners on the transport controls and the
// auto-hide hover/focus guards; orchestration stays in `player_view.js`.

import { openMenu } from '../core/components.js';
import { t } from '../core/i18n.js';
import { PLAYBACK_SPEEDS } from './player_preferences.js';

function blurOnPointerClick(event) {
  if (event && event.detail > 0 && event.currentTarget && typeof event.currentTarget.blur === 'function') {
    event.currentTarget.blur();
  }
}

export function bindPlayerControls({
  refs,
  getEngine,
  getRate,
  onRateChange,
  getState,
  isOverlayOpen,
  togglePlayback,
  onBack,
  onPrevEpisode,
  onNextEpisode,
  onSeekRelative,
  onOpenTracks,
  onOpenMore,
  onToggleFullscreen,
  revealControls,
  scheduleIdle,
  stopIdle,
} = {}) {
  const ac = new AbortController();
  const { signal } = ac;
  const player = () => (typeof getEngine === 'function' ? getEngine() : null);
  const state = () => (typeof getState === 'function' ? getState() : 'loading');
  const reveal = () => (typeof revealControls === 'function' ? revealControls() : () => {});
  const idle = () => (typeof scheduleIdle === 'function' ? scheduleIdle() : () => {});
  const stop = () => (typeof stopIdle === 'function' ? stopIdle() : () => {});
  let speedMenu = null;
  let lastPointerType = '';
  let lastPointerHidden = false;

  function interact() {
    reveal();
    idle();
  }

  if (refs.prevEpisodeBtn) {
    refs.prevEpisodeBtn.addEventListener('click', (event) => {
      blurOnPointerClick(event);
      if (typeof onPrevEpisode === 'function') onPrevEpisode();
    }, { signal });
  }
  refs.playBtn.addEventListener('click', (event) => {
    blurOnPointerClick(event);
    togglePlayback(event);
  }, { signal });
  if (refs.nextEpisodeBtn) {
    refs.nextEpisodeBtn.addEventListener('click', (event) => {
      blurOnPointerClick(event);
      if (typeof onNextEpisode === 'function') onNextEpisode();
    }, { signal });
  }
  refs.bigPlayBtn.addEventListener('click', (event) => {
    blurOnPointerClick(event);
    togglePlayback(event);
  }, { signal });
  refs.backBtn.addEventListener('click', () => {
    if (typeof onBack === 'function') onBack();
  }, { signal });
  refs.skipBackBtn.addEventListener('click', (event) => {
    blurOnPointerClick(event);
    if (typeof onSeekRelative === 'function') onSeekRelative(-10_000);
    interact();
  }, { signal });
  refs.skipForwardBtn.addEventListener('click', (event) => {
    blurOnPointerClick(event);
    if (typeof onSeekRelative === 'function') onSeekRelative(10_000);
    interact();
  }, { signal });
  refs.muteBtn.addEventListener('click', (event) => {
    blurOnPointerClick(event);
    const engine = player();
    if (engine) engine.toggleMuted();
  }, { signal });
  refs.volumeSlider.addEventListener('input', () => {
    const engine = player();
    if (!engine) return;
    engine.setVolume(Math.min(1, Math.max(0, Number(refs.volumeSlider.value) / 100)));
  }, { signal });
  refs.volumeSlider.addEventListener('pointerup', () => {
    if (typeof refs.volumeSlider.blur === 'function') refs.volumeSlider.blur();
  }, { signal });
  refs.speedBtn.addEventListener('click', () => {
    const rate = typeof getRate === 'function' ? Number(getRate()) : 1;
    speedMenu = openMenu(
      refs.speedBtn,
      PLAYBACK_SPEEDS.map((value) => ({
        label: `${value}×${value === 1 ? ` — ${t('common.normal')}` : ''}`,
        icon: value === rate ? 'check' : undefined,
        onSelect: () => {
          const engine = player();
          if (engine) engine.setRate(value);
          if (typeof onRateChange === 'function') onRateChange(value);
        },
      })),
      { align: 'end', label: t('player.speed') },
    );
  }, { signal });
  refs.trackBtn.addEventListener('click', () => {
    if (typeof onOpenTracks === 'function') onOpenTracks();
  }, { signal });
  if (refs.moreBtn) {
    refs.moreBtn.addEventListener('click', () => {
      if (typeof onOpenMore === 'function') onOpenMore();
    }, { signal });
  }
  refs.fullscreenBtn.addEventListener('click', (event) => {
    blurOnPointerClick(event);
    if (typeof onToggleFullscreen === 'function') onToggleFullscreen();
    interact();
  }, { signal });
  refs.video.addEventListener('pointerdown', (event) => {
    lastPointerType = event && event.pointerType ? String(event.pointerType) : '';
    lastPointerHidden = refs.stage.classList.contains('is-controls-hidden');
  }, { signal });
  refs.video.addEventListener('click', () => {
    if (typeof isOverlayOpen === 'function' && isOverlayOpen()) return;
    if (state() === 'error') return;
    const touchLike = lastPointerType === 'touch' || lastPointerType === 'pen';
    if (touchLike && lastPointerHidden) {
      reveal();
      idle();
      lastPointerType = '';
      lastPointerHidden = false;
      return;
    }
    togglePlayback();
  }, { signal });

  refs.stage.addEventListener('pointermove', () => {
    reveal();
    if (state() === 'playing') idle();
  }, { signal });
  refs.stage.addEventListener('pointerdown', () => {
    reveal();
    if (state() === 'playing') idle();
  }, { signal });

  function bindOverlayIdle(overlay) {
    if (!overlay) return;
    overlay.addEventListener('pointerenter', () => {
      reveal();
      stop();
    }, { signal });
    overlay.addEventListener('pointerleave', () => {
      if (state() === 'playing') idle();
    }, { signal });
    overlay.addEventListener('focusin', () => {
      reveal();
      stop();
    }, { signal });
    overlay.addEventListener('focusout', () => {
      if (state() === 'playing') idle();
    }, { signal });
  }
  bindOverlayIdle(refs.bottomBar);
  bindOverlayIdle(refs.topBar);

  return {
    destroy() {
      try {
        ac.abort();
      } catch {
        /* ignore */
      }
      if (speedMenu) {
        try {
          speedMenu.close();
        } catch {
          /* ignore */
        }
        speedMenu = null;
      }
    },
  };
}

export default bindPlayerControls;
