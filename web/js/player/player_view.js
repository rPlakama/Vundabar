// Vundabar Web Shell — immersive Watch player view (`/watch/play/:id`).
//
// Mounted inside the shell's `<main>` with `#app-shell[data-immersive="true"]`.
// The player owns the full viewport via a fixed `#player-stage`; the shell DOM
// stays mounted underneath so `ctx.goBack(fallback)` restores the previous
// view and its scroll position. Playback itself lives in `playback_engine.js`
// (DirectPlay / native HLS / MSE fMP4), progress sync in `player_progress.js`,
// audio/subtitle selection in `track_picker.js`, and trickplay previews in
// `trickplay.js`.
//
// Keyboard (only when no `<dialog>`/menu is open and focus is not editable):
//   Space / K  play·pause (replay when ended)     ←/→  seek ∓10 s
//   M          mute/unmute                         F    fullscreen (#player-stage)
//   Escape     exit fullscreen → close stats → leave player
//   Timeline:  ←/→ ∓5 s (Shift 30 s), PageUp/PageDown ∓30 s, Home/End start/end.

import {
  clearChildren,
  clamp,
  el,
  errorState,
  formatDuration,
  icon,
  openMenu,
} from '../core/components.js';
import { getItem } from '../spaces/watch/api_watch.js';
import { PlaybackEngine } from './playback_engine.js';
import { buildPlayerChrome } from './player_chrome.js';
import { renderPlayerStats } from './player_stats.js';
import { createTimelineController } from './player_timeline.js';
import { openTrackPicker } from './track_picker.js';
import { createTrickplay } from './trickplay.js';

const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
const IDLE_MS = 3000;

function fmt(ms) {
  const value = Number(ms);
  return formatDuration(Number.isFinite(value) && value > 0 ? value : 0);
}

function pad2(value) {
  return String(Math.max(0, Number(value) || 0)).padStart(2, '0');
}

function episodeTag(item) {
  if (!item) return '';
  const season = item.season_number;
  const episode = item.episode_number;
  if (season !== null && season !== undefined && episode !== null && episode !== undefined) {
    return `S${pad2(season)}E${pad2(episode)}`;
  }
  if (episode !== null && episode !== undefined) return `E${pad2(episode)}`;
  return '';
}

/**
 * Mount the immersive player.
 * @param {HTMLElement} root `#view-root` (already emptied by the router)
 * @param {object} ctx router context
 */
export async function mount(root, ctx = {}) {
  const itemId = Number(ctx.params && ctx.params.id);
  const validId = Number.isInteger(itemId) && itemId > 0;
  const refs = buildPlayerChrome();
  const { stage, video } = refs;
  root.append(stage);
  try {
    stage.focus({ preventScroll: true });
  } catch {
    /* ignore */
  }

  // --- Local state -----------------------------------------------------------
  let disposed = false;
  let detail = null;
  let engine = null;
  let timeline = null;
  let currentState = 'loading';
  let rate = 1;
  let volumeLevel = 1;
  let muted = false;
  let statsOpen = false;
  let speedMenu = null;
  let trackPicker = null;
  let idleTimer = 0;
  let reducedMotion = false;
  let trackState = {
    audioStreams: [],
    subtitleTracks: [],
    selectedAudio: null,
    selectedSubtitle: null,
    switching: false,
  };

  try {
    reducedMotion = typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  } catch {
    reducedMotion = false;
  }

  // Trickplay manifest + hover preview (safe when unavailable).
  const trickplay = createTrickplay({
    itemId: validId ? itemId : 0,
    previewEl: refs.trickplay.previewEl,
    imgEl: refs.trickplay.imgEl,
    timeEl: refs.trickplay.timeEl,
    getTimelineRect: () => refs.timelineEl.getBoundingClientRect(),
    getDurationMs: () => (timeline ? timeline.getDurationMs() : 0),
  });

  timeline = createTimelineController({
    refs,
    trickplay,
    onSeek: (ms) => {
      if (engine) void engine.seek(ms);
    },
    onInteract: () => {
      revealControls();
      scheduleIdle();
    },
  });

  // --- Small helpers ---------------------------------------------------------
  function fallbackPath() {
    if (detail && detail.series && detail.series.id) return `/watch/series/${detail.series.id}`;
    if (detail) return `/watch/item/${itemId}`;
    return '/watch/home';
  }

  function backLabel() {
    if (detail && detail.series && detail.series.id) return 'Back to series';
    if (detail) return 'Back to details';
    return 'Back to Watch';
  }

  function overlayOpen() {
    return !!document.querySelector('dialog[open], .menu[role="menu"]');
  }

  function revealControls() {
    stage.classList.remove('is-controls-hidden');
  }

  function stopIdle() {
    if (idleTimer) {
      clearTimeout(idleTimer);
      idleTimer = 0;
    }
  }

  function scheduleIdle() {
    stopIdle();
    revealControls();
    if (reducedMotion || currentState !== 'playing') return;
    idleTimer = window.setTimeout(() => {
      idleTimer = 0;
      if (disposed || currentState !== 'playing' || statsOpen) return;
      if (overlayOpen()) return;
      if (document.activeElement && refs.bottomBar.contains(document.activeElement)) return;
      if (refs.bottomBar.matches(':hover')) return;
      stage.classList.add('is-controls-hidden');
    }, IDLE_MS);
  }

  // --- Error / not-playable states -------------------------------------------
  function hideError() {
    refs.errorSlot.hidden = true;
    refs.errorSlot.replaceChildren();
    stage.classList.remove('has-error');
  }

  function showErrorState({ title = 'Playback unavailable', message = '', retry = null, backHref = '/watch/home', backLabel: backText = 'Back to Watch' } = {}) {
    hideError();
    const retryFn = typeof retry === 'function'
      ? retry
      : () => {
          if (typeof ctx.rerender === 'function') ctx.rerender();
        };
    const card = el('div', { class: 'player-error-card' });
    card.append(errorState({ title, message, retry: retryFn, retryLabel: 'Retry' }));
    if (backHref) {
      card.append(
        el(
          'div',
          { class: 'player-error-actions' },
          el('a', { class: 'btn btn--tonal', href: backHref, id: 'player-error-back' }, icon('back', { size: 18 }), el('span', {}, backText)),
        ),
      );
    }
    refs.errorSlot.append(card);
    refs.errorSlot.hidden = false;
    stage.classList.add('has-error');
    stopIdle();
    revealControls();
  }

  function handleEngineError(payload) {
    const raw = payload && payload.message ? String(payload.message) : 'Playback failed.';
    if (timeline) timeline.clearSkip();
    showErrorState({
      title: 'Playback failed',
      message: `${raw} Check your connection, then retry.`,
      retry: () => {
        hideError();
        setLoadingVisual();
        if (engine) void engine.retry();
      },
      backHref: fallbackPath(),
      backLabel: backLabel(),
    });
  }

  function setLoadingVisual() {
    currentState = 'loading';
    stage.dataset.state = 'loading';
    refs.ended.hidden = true;
  }

  // --- Playback state presentation -------------------------------------------
  function applyState(next) {
    currentState = String(next || 'paused');
    stage.dataset.state = currentState;
    const playing = currentState === 'playing' || currentState === 'buffering';
    const endedNow = currentState === 'ended';
    const playLabel = playing ? 'Pause' : endedNow ? 'Replay' : 'Play';
    refs.playBtn.replaceChildren(icon(playing ? 'pause' : 'play', { size: 24 }));
    refs.playBtn.setAttribute('aria-label', playLabel);
    refs.playBtn.setAttribute('title', playLabel);
    refs.bigPlayBtn.replaceChildren(icon('play', { size: 32 }));
    refs.bigPlayBtn.setAttribute('aria-label', endedNow ? 'Replay' : 'Play');
    refs.ended.hidden = !endedNow;
    timeline.settleForState(currentState);
    if (currentState === 'playing') scheduleIdle();
    else {
      stopIdle();
      revealControls();
    }
    if (statsOpen) renderStats();
  }

  function renderStats() {
    renderPlayerStats({ listEl: refs.statsList, engine, detail, trackState });
  }

  function setStats(open) {
    statsOpen = typeof open === 'boolean' ? open : !statsOpen;
    refs.statsEl.hidden = !statsOpen;
    refs.statsBtn.setAttribute('aria-expanded', statsOpen ? 'true' : 'false');
    if (statsOpen) {
      renderStats();
      stopIdle();
      revealControls();
    } else {
      scheduleIdle();
    }
  }

  // --- Engine events -----------------------------------------------------------
  function handleMeta(payload) {
    const info = (payload && payload.info) || {};
    stage.dataset.tier = info.tier ? String(info.tier) : '';
    stage.dataset.mode = payload && payload.mode ? String(payload.mode) : '';
    timeline.handleMeta(info);
    if (statsOpen) renderStats();
  }

  function handleTracks(payload) {
    const next = payload || {};
    trackState = {
      audioStreams: Array.isArray(next.audioStreams) ? next.audioStreams : trackState.audioStreams,
      subtitleTracks: Array.isArray(next.subtitleTracks) ? next.subtitleTracks : trackState.subtitleTracks,
      selectedAudio: next.selectedAudio !== undefined ? next.selectedAudio : trackState.selectedAudio,
      selectedSubtitle: next.selectedSubtitle !== undefined ? next.selectedSubtitle : trackState.selectedSubtitle,
      switching: !!next.switching,
    };
    if (trackPicker) trackPicker.refresh();
    if (statsOpen) renderStats();
  }

  function applyVolume(payload) {
    const data = payload || {};
    const raw = Number.isFinite(Number(data.rawVolume)) ? Number(data.rawVolume) : Number(data.volume) || 0;
    volumeLevel = clamp(raw, 0, 1);
    muted = !!data.muted;
    const pct = Math.round((muted ? 0 : volumeLevel) * 100);
    refs.volumeSlider.value = String(pct);
    refs.volumeSlider.setAttribute('aria-valuetext', `${pct}%`);
    const silent = muted || volumeLevel === 0;
    refs.muteBtn.replaceChildren(icon(silent ? 'mute' : 'volume', { size: 24 }));
    refs.muteBtn.setAttribute('aria-label', muted ? 'Unmute' : 'Mute');
    refs.muteBtn.setAttribute('aria-pressed', muted ? 'true' : 'false');
    refs.muteBtn.setAttribute('title', muted ? 'Unmute' : 'Mute');
  }

  function applyRate(next) {
    const value = Number(next);
    if (!Number.isFinite(value)) return;
    rate = value;
    const label = `${value}×`;
    refs.speedLabel.textContent = label;
    refs.speedBtn.setAttribute('aria-label', `Playback speed (${label})`);
    if (statsOpen) renderStats();
  }

  function onEngineEvent(type, payload) {
    if (disposed) return;
    switch (type) {
      case 'meta':
        handleMeta(payload);
        break;
      case 'tracks':
        handleTracks(payload);
        break;
      case 'state':
        applyState(payload && payload.state);
        break;
      case 'time':
        timeline.handleTime(payload);
        if (statsOpen) renderStats();
        break;
      case 'buffer':
        timeline.handleBuffer(payload);
        break;
      case 'volume':
        applyVolume(payload);
        break;
      case 'rate':
        applyRate(payload.rate);
        break;
      case 'error':
        handleEngineError(payload);
        break;
      default:
        break;
    }
  }

  // --- Detail loading & engine start --------------------------------------------
  function detailSubtitle() {
    if (!detail || !detail.item) return '';
    const item = detail.item;
    if (item.kind === 'episode') {
      const seriesTitle = (detail.series && detail.series.title) || item.subtitle || '';
      const tag = episodeTag(item);
      return [seriesTitle, tag].filter(Boolean).join(' · ');
    }
    return [item.year ? String(item.year) : '', fmt(item.duration_ms)].filter(Boolean).join(' · ');
  }

  function computeStartMs() {
    const item = (detail && detail.item) || {};
    const progress = item.progress;
    if (!progress || progress.watched) return 0;
    const pos = Number(progress.position_ms) || 0;
    const dur = Number(item.duration_ms) || 0;
    if (pos <= 0) return 0;
    // Resume only when the stored position is consistent with the media and
    // not in the final moments; otherwise start from the beginning.
    if (dur > 0 && pos >= dur - 1500) return 0;
    return pos;
  }

  function buildEndedActions() {
    clearChildren(refs.endedActions);
    const next = detail && detail.next_episode;
    if (next) {
      refs.endedActions.append(
        el('a', { id: 'player-next-episode', class: 'btn btn--filled', href: `/watch/play/${next.id}` }, icon('next', { size: 18 }), el('span', {}, 'Next episode')),
        el(
          'button',
          { id: 'player-replay', type: 'button', class: 'btn btn--tonal', onClick: () => replay() },
          icon('refresh', { size: 18 }),
          el('span', {}, 'Replay'),
        ),
        el('a', { class: 'btn btn--text', href: `/watch/item/${itemId}` }, el('span', {}, 'Details')),
      );
      return;
    }
    refs.endedActions.append(
      el(
        'button',
        { id: 'player-replay', type: 'button', class: 'btn btn--filled', onClick: () => replay() },
        icon('refresh', { size: 18 }),
        el('span', {}, 'Replay'),
      ),
      el('a', { class: 'btn btn--tonal', href: fallbackPath() }, el('span', {}, detail && detail.series ? 'Back to series' : 'View details')),
    );
  }

  function replay() {
    if (!engine) return;
    revealControls();
    scheduleIdle();
    void engine.replay();
  }

  function applyDetail() {
    const item = (detail && detail.item) || {};
    const title = item.title || 'Untitled';
    refs.heading.textContent = title;
    refs.topTitle.textContent = title;
    const sub = detailSubtitle();
    refs.topSubtitle.textContent = sub;
    refs.topSubtitle.hidden = !sub;
    ctx.setTitle?.(`${title} — Watch`);
    timeline.reset(Number(item.duration_ms) || 0);
    refs.endedTitle.textContent = detail && detail.next_episode ? "You've finished this episode" : "You've finished this title";
    buildEndedActions();
    timeline.renderTicks(detail && detail.chapters);
    if (!detail.playable || !detail.media_file) {
      ctx.setTitle?.('Not playable — Watch');
      showErrorState({
        title: 'Not playable',
        message: 'No playable media file was found for this title. It may still be processing, or the video file is missing.',
        retry: () => {
          void load();
        },
        backHref: fallbackPath(),
        backLabel: backLabel(),
      });
      return;
    }
    startEngine();
  }

  function startEngine() {
    if (engine) {
      try {
        engine.destroy();
      } catch {
        /* ignore */
      }
      engine = null;
    }
    hideError();
    setLoadingVisual();
    const startMs = computeStartMs();
    engine = new PlaybackEngine({ itemId, video, onEvent: onEngineEvent });
    engine.setRate(rate);
    void engine.init({ startPositionMs: startMs, play: true });
  }

  async function load() {
    if (disposed || !validId) return;
    hideError();
    setLoadingVisual();
    refs.topTitle.textContent = 'Preparing playback…';
    refs.topSubtitle.hidden = true;
    try {
      const data = await getItem(itemId);
      if (disposed) return;
      detail = data;
      applyDetail();
    } catch (error) {
      if (disposed) return;
      const status = Number(error && error.status) || 0;
      const message = status === 404 || status === 403
        ? 'This title is not available for playback. It may have been removed, or you may not have access to its library.'
        : (error && error.message ? String(error.message) : 'Could not load this title.');
      refs.heading.textContent = 'Playback unavailable';
      refs.topTitle.textContent = 'Playback unavailable';
      refs.topSubtitle.hidden = true;
      ctx.setTitle?.('Playback unavailable');
      showErrorState({
        title: status === 404 ? 'Title not found' : 'Could not start playback',
        message,
        retry: () => {
          void load();
        },
        backHref: '/watch/home',
        backLabel: 'Back to Watch',
      });
    }
  }

  // --- Leaving / fullscreen ------------------------------------------------------
  function leave() {
    if (disposed) return;
    try {
      if (engine) engine.prepareExit();
    } catch {
      /* ignore */
    }
    if (document.fullscreenElement && typeof document.exitFullscreen === 'function') {
      try {
        const pending = document.exitFullscreen();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
      } catch {
        /* ignore */
      }
    }
    ctx.goBack(fallbackPath());
  }

  function applyFullscreenUi() {
    const active = document.fullscreenElement === stage;
    refs.fullscreenBtn.setAttribute('aria-pressed', active ? 'true' : 'false');
    refs.fullscreenBtn.setAttribute('aria-label', active ? 'Exit fullscreen' : 'Enter fullscreen');
    refs.fullscreenBtn.setAttribute('title', active ? 'Exit fullscreen' : 'Fullscreen');
  }

  function toggleFullscreen() {
    try {
      if (document.fullscreenElement) {
        if (typeof document.exitFullscreen === 'function' && document.fullscreenElement === stage) {
          const pending = document.exitFullscreen();
          if (pending && typeof pending.catch === 'function') pending.catch(() => {});
        }
        return;
      }
      if (typeof stage.requestFullscreen === 'function') {
        const pending = stage.requestFullscreen();
        if (pending && typeof pending.catch === 'function') pending.catch(() => {});
      }
    } catch {
      /* fullscreen unavailable or denied — never an unhandled error */
    }
  }

  function onPageHide() {
    try {
      if (engine) engine.prepareExit();
    } catch {
      /* ignore */
    }
  }

  // --- Global keyboard shortcuts ---------------------------------------------------
  function onWindowKeydown(event) {
    if (disposed || event.defaultPrevented) return;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const target = event.target && typeof event.target.closest === 'function' ? event.target : null;
    if (target && target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]')) return;
    if (document.querySelector('dialog[open]')) return;
    const key = event.key;

    if (key === 'Escape') {
      if (document.querySelector('.menu[role="menu"]')) return;
      if (document.fullscreenElement) {
        event.preventDefault();
        toggleFullscreen();
        return;
      }
      if (statsOpen) {
        event.preventDefault();
        event.stopPropagation();
        setStats(false);
        refs.statsBtn.focus({ preventScroll: true });
        return;
      }
      event.preventDefault();
      leave();
      return;
    }
    if (document.querySelector('.menu[role="menu"]')) return;
    if (currentState === 'error') return;

    if (key === ' ' || key === 'Spacebar') {
      if (target && target.closest('button, a, input, select, textarea, [role="slider"], [contenteditable]')) return;
      event.preventDefault();
      if (event.repeat || !engine) return;
      revealControls();
      scheduleIdle();
      void engine.toggle();
      return;
    }
    if (key === 'k' || key === 'K') {
      event.preventDefault();
      if (event.repeat || !engine) return;
      revealControls();
      scheduleIdle();
      void engine.toggle();
      return;
    }
    if (key === 'ArrowLeft' || key === 'ArrowRight') {
      if (target && target.closest('button, a, input, select, textarea, [role="slider"], [contenteditable]')) return;
      event.preventDefault();
      if (!engine) return;
      revealControls();
      scheduleIdle();
      void engine.seekBy(key === 'ArrowLeft' ? -10000 : 10000);
      return;
    }
    if (key === 'm' || key === 'M') {
      if (event.repeat || !engine) return;
      event.preventDefault();
      engine.toggleMuted();
      revealControls();
      scheduleIdle();
      return;
    }
    if (key === 'f' || key === 'F') {
      if (event.repeat) return;
      event.preventDefault();
      toggleFullscreen();
      revealControls();
      scheduleIdle();
    }
  }

  // --- Control wiring ---------------------------------------------------------------
  function togglePlayback() {
    if (!engine) return;
    revealControls();
    scheduleIdle();
    void engine.toggle();
  }

  refs.playBtn.addEventListener('click', togglePlayback);
  refs.bigPlayBtn.addEventListener('click', togglePlayback);
  refs.backBtn.addEventListener('click', leave);
  refs.skipBackBtn.addEventListener('click', () => {
    if (engine) void engine.seekBy(-10000);
    revealControls();
    scheduleIdle();
  });
  refs.skipForwardBtn.addEventListener('click', () => {
    if (engine) void engine.seekBy(10000);
    revealControls();
    scheduleIdle();
  });
  refs.muteBtn.addEventListener('click', () => {
    if (engine) engine.toggleMuted();
  });
  refs.volumeSlider.addEventListener('input', () => {
    if (!engine) return;
    engine.setVolume(clamp(Number(refs.volumeSlider.value) / 100, 0, 1));
  });
  refs.speedBtn.addEventListener('click', () => {
    speedMenu = openMenu(
      refs.speedBtn,
      SPEEDS.map((value) => ({
        label: `${value}×${value === 1 ? ' — Normal' : ''}`,
        icon: value === rate ? 'check' : undefined,
        onSelect: () => {
          if (engine) engine.setRate(value);
          applyRate(value);
        },
      })),
      { align: 'end', label: 'Playback speed' },
    );
  });
  refs.trackBtn.addEventListener('click', () => {
    if (trackPicker) {
      trackPicker.refresh();
      return;
    }
    trackPicker = openTrackPicker({
      getState: () => ({
        audioStreams: trackState.audioStreams,
        subtitleTracks: trackState.subtitleTracks,
        selectedAudio: trackState.selectedAudio,
        selectedSubtitle: trackState.selectedSubtitle,
        switching: trackState.switching,
      }),
      onSelectAudio: async (index) => {
        if (engine) await engine.selectAudio(index);
      },
      onSelectSubtitle: (index) => {
        if (engine) engine.selectSubtitle(index);
      },
      onClose: () => {
        trackPicker = null;
      },
    });
  });
  refs.statsBtn.addEventListener('click', () => setStats());
  refs.statsCloseBtn.addEventListener('click', () => {
    setStats(false);
    refs.statsBtn.focus({ preventScroll: true });
  });
  refs.fullscreenBtn.addEventListener('click', () => {
    toggleFullscreen();
    revealControls();
    scheduleIdle();
  });
  refs.video.addEventListener('click', () => {
    if (overlayOpen() || currentState === 'error') return;
    togglePlayback();
  });

  // --- Auto-hide controls while playing ---------------------------------------------
  stage.addEventListener('pointermove', () => {
    revealControls();
    if (currentState === 'playing') scheduleIdle();
  });
  stage.addEventListener('pointerdown', () => {
    revealControls();
    if (currentState === 'playing') scheduleIdle();
  });
  refs.bottomBar.addEventListener('pointerenter', () => {
    revealControls();
    stopIdle();
  });
  refs.bottomBar.addEventListener('pointerleave', () => {
    if (currentState === 'playing') scheduleIdle();
  });
  refs.bottomBar.addEventListener('focusin', () => {
    revealControls();
    stopIdle();
  });
  refs.bottomBar.addEventListener('focusout', () => {
    if (currentState === 'playing') scheduleIdle();
  });

  // --- Global listeners + cleanup -----------------------------------------------------
  window.addEventListener('keydown', onWindowKeydown);
  window.addEventListener('pagehide', onPageHide);
  document.addEventListener('fullscreenchange', applyFullscreenUi);

  function cleanup() {
    if (disposed) return;
    disposed = true;
    window.removeEventListener('keydown', onWindowKeydown);
    window.removeEventListener('pagehide', onPageHide);
    document.removeEventListener('fullscreenchange', applyFullscreenUi);
    stopIdle();
    if (speedMenu) {
      try {
        speedMenu.close();
      } catch {
        /* ignore */
      }
      speedMenu = null;
    }
    if (trackPicker) {
      try {
        trackPicker.close();
      } catch {
        /* ignore */
      }
      trackPicker = null;
    }
    try {
      if (timeline) timeline.destroy();
    } catch {
      /* ignore */
    }
    try {
      trickplay.destroy();
    } catch {
      /* ignore */
    }
    try {
      if (engine) engine.destroy();
    } catch {
      /* ignore */
    }
    engine = null;
    try {
      stage.remove();
    } catch {
      /* ignore */
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  // --- Initial state + load ------------------------------------------------------------
  applyFullscreenUi();
  applyVolume({ volume: 1, muted: false, rawVolume: 1 });
  applyRate(1);
  applyState('loading');

  if (!validId) {
    refs.heading.textContent = 'Playback unavailable';
    refs.topTitle.textContent = 'Playback unavailable';
    ctx.setTitle?.('Playback unavailable');
    showErrorState({
      title: 'Invalid playback link',
      message: 'This playback link does not point to a valid title. Pick something from your library.',
      retry: () => {
        if (typeof ctx.rerender === 'function') ctx.rerender();
      },
      backHref: '/watch/home',
      backLabel: 'Back to Watch',
    });
    return;
  }

  void trickplay.load();
  await load();
}

export default { mount };
