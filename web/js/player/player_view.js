// Vundabar Web Shell — immersive Watch player view (`/watch/play/:id`).
//
// Mounted inside the shell's `<main>` with `#app-shell[data-immersive="true"]`.
// The player owns the full viewport via a fixed `#player-stage`; the shell DOM
// stays mounted underneath so `ctx.goBack(fallback)` restores the previous
// view and its scroll position. Playback lives in `playback_engine.js`;
// timeline/scrubbing in `player_timeline.js`; keyboard shortcuts in
// `player_shortcuts.js`; audio/subtitle selection in `track_picker.js`;
// platform integrations in `player_platform.js`; and Up Next in
// `player_next_up.js`. This file only coordinates those controllers and the
// transport/DOM state.

import {
  clamp,
  formatDuration,
  icon,
  showSnackbar,
} from '../core/components.js';
import { t } from '../core/i18n.js';
import { getItem, getPlaybackInfo, stopSession } from '../spaces/watch/api_watch.js';
import { createPlayerActions } from './player_actions.js';
import { PlaybackEngine } from './playback_engine.js';
import { createAnnouncer } from './player_a11y.js';
import { probePlaybackCapabilities } from './player_capabilities.js';
import { buildPlayerChrome } from './player_chrome.js';
import { bindPlayerControls } from './player_controls.js';
import { buildPlaybackInfoRequest } from './player_negotiation.js';
import { createNextUpController } from './player_next_up.js';
import { createPlaybackPlatform } from './player_platform.js';
import { createPlayerStage } from './player_stage.js';
import { getCachedPlaybackPreferences, loadPlaybackPreferences } from './player_preferences.js';
import { bindPlayerShortcuts } from './player_shortcuts.js';
import { createTimelineController } from './player_timeline.js';
import { createTrickplay } from './trickplay.js';

const IDLE_MS = 3000;
const SKIP_DEBOUNCE_MS = 220;
const OSD_MS = 1600;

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
  const announcer = createAnnouncer(stage);

  // --- Local state -----------------------------------------------------------
  let disposed = false;
  let detail = null;
  let engine = null;
  let timeline = null;
  let controls = null;
  let actions = null;
  let rate = 1;
  let volumeLevel = 1;
  let muted = false;
  let idleTimer = 0;
  let osdTimer = 0;
  let reducedMotion = false;
  let trickplayLoadStarted = false;
  let trackState = {
    audioStreams: [],
    subtitleTracks: [],
    subtitleErrors: {},
    subtitleLoading: [],
    selectedAudio: null,
    selectedSubtitle: null,
    switching: false,
  };

  try {
    reducedMotion = typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  } catch {
    reducedMotion = false;
  }

  function ensureTrickplayLoaded() {
    if (disposed || !validId || trickplayLoadStarted) return;
    trickplayLoadStarted = true;
    void trickplay.load();
  }

  function discardPrefetchedInfo(promise) {
    if (!promise) return;
    promise
      .then((info) => {
        const sid = info && ((info.hls && info.hls.session_id) || info.session_id);
        if (sid) void stopSession(sid, { keepalive: false });
      })
      .catch(() => {});
  }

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
    onSeekRelative: (deltaMs) => {
      if (engine) void engine.seekRelative(deltaMs, { debounceMs: SKIP_DEBOUNCE_MS });
    },
    onInteract: () => {
      revealControls();
      scheduleIdle();
    },
  });

  const nextUp = createNextUpController({
    stage,
    endedActions: refs.endedActions,
    endedTitle: refs.endedTitle,
    getDetail: () => detail,
    isAutoPlayNext: () => actions && actions.getAccountPrefs().auto_play_next !== false,
    onReplay: () => replay(),
    onNextEpisode: (next) => actions && actions.goToNextEpisode(next),
    onAnnounce: (text) => announcer.announce(text),
    getFallback: () => {
      const fallback = { href: fallbackPath(), label: detail && detail.series ? t('player.backToSeries') : t('common.viewDetails') };
      return fallback;
    },
  });

  const platform = createPlaybackPlatform({
    video,
    stage,
    fullscreenBtn: refs.fullscreenBtn,
    getEngine: () => engine,
    onPrevEpisode: (prev) => actions && actions.goToEpisode(prev),
    onNextEpisode: (next) => actions && actions.goToNextEpisode(next),
  });

  const presenter = createPlayerStage({
    refs,
    stage,
    announcer,
    timeline,
    nextUp,
    platform,
    getEngine: () => engine,
    getDetail: () => detail,
    getAccountPrefs: () => (actions ? actions.getAccountPrefs() : null),
    getTrackState: () => trackState,
    scheduleIdle: () => scheduleIdle(),
    stopIdle: () => stopIdle(),
    revealControls: () => revealControls(),
    getFallbackPath: () => fallbackPath(),
    getBackLabel: () => backLabel(),
  });

  actions = createPlayerActions({
    stage,
    getEngine: () => engine,
    getDetail: () => detail,
    getTrackState: () => trackState,
    showOsd: (text) => showOsd(text),
    revealControls: () => revealControls(),
    scheduleIdle: () => scheduleIdle(),
    setStats: (open) => presenter.setStats(open),
    pipSupported: () => platform.pipSupported(),
    togglePip: () => platform.togglePip(),
    navigate: (path) => {
      if (typeof ctx.navigate === 'function') ctx.navigate(path, { replace: true });
    },
  });
  actions.applySubtitleStyle();

  // --- Small helpers ---------------------------------------------------------
  function fallbackPath() {
    if (detail && detail.series && detail.series.id) return `/watch/series/${detail.series.id}`;
    if (detail) return `/watch/item/${itemId}`;
    return '/watch/home';
  }

  function backLabel() {
    if (detail && detail.series && detail.series.id) return t('player.backToSeries');
    if (detail) return t('player.backToDetails');
    return t('player.backToWatch');
  }

  function syncEpisodeNavButtons() {
    const item = detail && detail.item;
    const prev = detail && detail.previous_episode;
    const next = detail && detail.next_episode;
    const isEpisode = !!(item && item.kind === 'episode');
    if (refs.prevEpisodeBtn) {
      refs.prevEpisodeBtn.hidden = !isEpisode && !prev;
      refs.prevEpisodeBtn.disabled = !prev;
      const label = prev && prev.title ? t('player.prevEpisodeTitled', { title: prev.title }) : t('player.prevEpisode');
      refs.prevEpisodeBtn.setAttribute('aria-label', label);
      refs.prevEpisodeBtn.setAttribute('title', label);
    }
    if (refs.nextEpisodeBtn) {
      refs.nextEpisodeBtn.hidden = !isEpisode && !next;
      refs.nextEpisodeBtn.disabled = !next;
      const label = next && next.title ? t('player.nextEpisodeTitled', { title: next.title }) : t('player.nextEpisode');
      refs.nextEpisodeBtn.setAttribute('aria-label', label);
      refs.nextEpisodeBtn.setAttribute('title', label);
    }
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
    if (reducedMotion || presenter.getState() !== 'playing') return;
    idleTimer = window.setTimeout(() => {
      idleTimer = 0;
      if (disposed || presenter.getState() !== 'playing' || presenter.isStatsOpen()) return;
      if (overlayOpen()) return;
      if (document.activeElement && (refs.bottomBar.contains(document.activeElement) || refs.topBar.contains(document.activeElement))) return;
      if (refs.bottomBar.matches(':hover') || refs.topBar.matches(':hover')) return;
      stage.classList.add('is-controls-hidden');
    }, IDLE_MS);
  }

  function showOsd(text) {
    if (!refs.osd) return;
    clearTimeout(osdTimer);
    refs.osd.textContent = String(text || '');
    refs.osd.hidden = false;
    osdTimer = window.setTimeout(() => {
      osdTimer = 0;
      refs.osd.hidden = true;
      refs.osd.textContent = '';
    }, OSD_MS);
  }

  // --- Engine events -----------------------------------------------------------
  function handleMeta(payload) {
    const info = (payload && payload.info) || {};
    stage.dataset.tier = info.tier ? String(info.tier) : '';
    stage.dataset.mode = payload && payload.mode ? String(payload.mode) : '';
    timeline.handleMeta(info);
    presenter.refreshStats();
  }

  function handleTracks(payload) {
    const next = payload || {};
    trackState = {
      audioStreams: Array.isArray(next.audioStreams) ? next.audioStreams : trackState.audioStreams,
      subtitleTracks: Array.isArray(next.subtitleTracks) ? next.subtitleTracks : trackState.subtitleTracks,
      subtitleErrors:
        next.subtitleErrors && typeof next.subtitleErrors === 'object' ? next.subtitleErrors : trackState.subtitleErrors,
      subtitleLoading: Array.isArray(next.subtitleLoading) ? next.subtitleLoading : trackState.subtitleLoading,
      selectedAudio: next.selectedAudio !== undefined ? next.selectedAudio : trackState.selectedAudio,
      selectedSubtitle: next.selectedSubtitle !== undefined ? next.selectedSubtitle : trackState.selectedSubtitle,
      switching: !!next.switching,
    };
    actions.noteTracksChanged();
    presenter.refreshStats();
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
    refs.muteBtn.setAttribute('aria-label', muted ? t('player.unmute') : t('player.mute'));
    refs.muteBtn.setAttribute('aria-pressed', muted ? 'true' : 'false');
    refs.muteBtn.setAttribute('title', muted ? t('player.unmute') : t('player.mute'));
    if (!disposed) actions.updateDevicePrefs({ volume: volumeLevel, muted });
  }

  function applyRate(next) {
    const value = Number(next);
    if (!Number.isFinite(value)) return;
    rate = value;
    const label = `${value}×`;
    refs.speedLabel.textContent = label;
    refs.speedBtn.setAttribute('aria-label', t('player.speedValue', { rate: label }));
    presenter.refreshStats();
  }

  function onEngineEvent(type, payload) {
    if (disposed) return;
    switch (type) {
      case 'loading':
        presenter.handleLoading(payload);
        break;
      case 'meta':
        handleMeta(payload);
        break;
      case 'tracks':
        handleTracks(payload);
        break;
      case 'state':
        if (payload && payload.state === 'playing') ensureTrickplayLoaded();
        if (payload && payload.state === 'ended') actions.closeOverlays();
        presenter.applyState(payload && payload.state, payload && payload.playIntent);
        break;
      case 'time':
        nextUp.handleTime(payload);
        timeline.handleTime(payload);
        platform.syncPosition();
        presenter.refreshStats();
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
        actions.closeOverlays();
        presenter.handleError(payload);
        break;
      case 'notice':
        if (payload && payload.message) showSnackbar(String(payload.message), { variant: 'info' });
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
    if (dur > 0 && pos >= dur - 1500) return 0;
    return pos;
  }

  function replay() {
    if (!engine) return;
    revealControls();
    scheduleIdle();
    void engine.replay();
  }

  function applyDetail(prefetchedInfo = null) {
    const item = (detail && detail.item) || {};
    const title = item.title || t('player.untitled');
    refs.heading.textContent = title;
    refs.topTitle.textContent = title;
    const sub = detailSubtitle();
    refs.topSubtitle.textContent = sub;
    refs.topSubtitle.hidden = !sub;
    refs.backBtn.setAttribute('aria-label', backLabel());
    refs.backBtn.setAttribute('title', backLabel());
    ctx.setTitle?.(`${title} — ${t('space.watch')}`);
    syncEpisodeNavButtons();
    timeline.reset(Number(item.duration_ms) || 0);
    nextUp.setDetail(detail);
    timeline.renderTicks(detail && detail.chapters);
    if (!detail.playable || !detail.media_file) {
      discardPrefetchedInfo(prefetchedInfo);
      ctx.setTitle?.(`${t('player.notPlayable')} — ${t('space.watch')}`);
      actions.closeOverlays();
      presenter.showErrorState({
        title: t('player.notPlayable'),
        message: t('player.notPlayableMessage'),
        retry: () => {
          void load();
        },
        backHref: fallbackPath(),
        backLabel: backLabel(),
      });
      return;
    }
    platform.applyMediaSession(detail);
    startEngine(prefetchedInfo);
  }

  function startEngine(prefetchedInfo = null) {
    if (engine) {
      try {
        engine.destroy();
      } catch {
        /* ignore */
      }
      engine = null;
    }
    presenter.hideError();
    presenter.setLoadingVisual();
    actions.resetTrackChoices();
    const device = actions.getDevicePrefs();
    const startMs = computeStartMs();
    engine = new PlaybackEngine({ itemId, video, onEvent: onEngineEvent });
    if (prefetchedInfo) engine._prefetchedInfo = prefetchedInfo;
    engine.setPreferences(actions.getEnginePreferences());
    engine.setSubtitleOffset(device.subtitleOffsetMs);
    engine.setQualityCap(device.qualityCap);
    engine.setVolume(device.volume);
    engine.setMuted(device.muted);
    engine.setRate(rate);
    void engine.init({ startPositionMs: startMs, play: true });
  }

  let loadSeq = 0;
  let earlyInfoAbort = null;
  let earlyInfoTimer = 0;

  function abortEarlyInfo() {
    if (earlyInfoTimer) {
      clearTimeout(earlyInfoTimer);
      earlyInfoTimer = 0;
    }
    if (earlyInfoAbort) {
      try {
        earlyInfoAbort.abort();
      } catch {
        /* ignore */
      }
      earlyInfoAbort = null;
    }
  }

  async function load() {
    if (disposed || !validId) return;
    const seq = ++loadSeq;
    abortEarlyInfo();
    actions.closeOverlays();
    presenter.hideError();
    presenter.setLoadingVisual();
    refs.topTitle.textContent = t('player.preparing');
    refs.topSubtitle.hidden = true;
    const cachedPrefs = getCachedPlaybackPreferences();
    actions.setAccountPreferences(cachedPrefs);
    const earlyReq = buildPlaybackInfoRequest(probePlaybackCapabilities(video), {
      startPositionMs: 0,
      qualityCap: actions.getDevicePrefs().qualityCap,
      preferences: actions.getEnginePreferences(),
    });
    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    earlyInfoAbort = controller;
    if (controller) {
      earlyInfoTimer = setTimeout(() => controller.abort(), 20000);
    }
    const earlyInfoPromise = getPlaybackInfo(
      itemId,
      earlyReq,
      controller ? { signal: controller.signal } : {},
    );
    earlyInfoPromise.catch(() => {});
    try {
      const [data, prefs] = await Promise.all([
        getItem(itemId),
        loadPlaybackPreferences({ timeoutMs: 1500 }),
      ]);
      if (earlyInfoTimer && earlyInfoAbort === controller) {
        clearTimeout(earlyInfoTimer);
        earlyInfoTimer = 0;
      }
      if (disposed || seq !== loadSeq) {
        if (controller) controller.abort();
        discardPrefetchedInfo(earlyInfoPromise);
        return;
      }
      if (earlyInfoAbort === controller) earlyInfoAbort = null;
      actions.setAccountPreferences(prefs);
      const prefsChanged =
        prefs.audio_language !== cachedPrefs.audio_language ||
        prefs.subtitle_language !== cachedPrefs.subtitle_language ||
        prefs.subtitle_mode !== cachedPrefs.subtitle_mode;
      const reusableInfo = prefsChanged ? null : earlyInfoPromise;
      if (prefsChanged) {
        if (controller) controller.abort();
        discardPrefetchedInfo(earlyInfoPromise);
      }
      detail = data;
      applyDetail(reusableInfo);
    } catch (error) {
      if (earlyInfoAbort === controller) abortEarlyInfo();
      discardPrefetchedInfo(earlyInfoPromise);
      if (disposed || seq !== loadSeq) return;
      const status = Number(error && error.status) || 0;
      const message = status === 404 || status === 403
        ? t('player.notAvailableMessage')
        : (error && error.message ? String(error.message) : t('player.loadError'));
      refs.heading.textContent = t('player.unavailable');
      refs.topTitle.textContent = t('player.unavailable');
      refs.topSubtitle.hidden = true;
      ctx.setTitle?.(t('player.unavailable'));
      actions.closeOverlays();
      presenter.showErrorState({
        title: status === 404 ? t('player.titleNotFound') : t('player.startFailed'),
        message,
        retry: () => {
          void load();
        },
        backHref: '/watch/home',
        backLabel: t('player.backToWatch'),
      });
    }
  }

  // --- Leaving / lifecycle --------------------------------------------------------
  function leave() {
    if (disposed) return;
    try {
      if (engine) engine.prepareExit();
    } catch {
      /* ignore */
    }
    try {
      platform.exitFullscreen();
    } catch {
      /* ignore */
    }
    ctx.goBack(fallbackPath());
  }

  function onPageHide() {
    try {
      if (engine) engine.prepareExit();
    } catch {
      /* ignore */
    }
  }

  function onPageShow(event) {
    if (!event || !event.persisted || disposed) return;
    void load();
  }

  // --- Control wiring --------------------------------------------------------------
  function seekRelativeStep(deltaMs) {
    if (engine) void engine.seekRelative(deltaMs, { debounceMs: SKIP_DEBOUNCE_MS });
  }

  function togglePlayback() {
    if (!engine) return;
    revealControls();
    scheduleIdle();
    void engine.toggle();
  }

  refs.statsCloseBtn.addEventListener('click', () => {
    presenter.setStats(false);
    refs.moreBtn.focus({ preventScroll: true });
  });

  controls = bindPlayerControls({
    refs,
    getEngine: () => engine,
    getRate: () => rate,
    onRateChange: applyRate,
    getState: () => presenter.getState(),
    isOverlayOpen: overlayOpen,
    togglePlayback,
    onBack: leave,
    onPrevEpisode: () => {
      const prev = detail && detail.previous_episode;
      if (prev) actions.goToEpisode(prev);
    },
    onNextEpisode: () => {
      const next = detail && detail.next_episode;
      if (next) actions.goToNextEpisode(next);
    },
    onSeekRelative: seekRelativeStep,
    onOpenTracks: () => actions.openTrackPicker(),
    onOpenMore: () => actions.openMoreMenu(),
    onToggleFullscreen: () => platform.toggleFullscreen(),
    revealControls,
    scheduleIdle,
    stopIdle,
  });

  const unbindShortcuts = bindPlayerShortcuts({
    getState: () => presenter.getState(),
    isStatsOpen: () => presenter.isStatsOpen(),
    onToggle: () => {
      if (engine) void engine.toggle();
    },
    onSeekRelative: seekRelativeStep,
    onSeekPercent: (ratio) => {
      if (!engine) return;
      const duration = engine.getDurationMs();
      if (duration > 0) void engine.seek(Math.round(duration * clamp(ratio, 0, 1)));
    },
    onVolumeDelta: (delta) => {
      if (!engine) return;
      const base = muted ? 0 : volumeLevel;
      engine.setVolume(clamp(base + delta, 0, 1));
    },
    onToggleMute: () => {
      if (engine) engine.toggleMuted();
    },
    onToggleFullscreen: () => platform.toggleFullscreen(),
    onToggleSubtitles: () => actions.toggleSubtitles(),
    onSubtitleOffset: (deltaMs) => actions.adjustSubtitleOffset(deltaMs),
    onSpeedStep: (direction) => actions.stepSpeed(direction),
    onTogglePip: () => platform.togglePip(),
    onChapter: (direction) => actions.jumpChapter(direction),
    onPrevEpisode: () => {
      const prev = detail && detail.previous_episode;
      if (prev) actions.goToEpisode(prev);
    },
    onNextEpisode: () => {
      const next = detail && detail.next_episode;
      if (next) actions.goToNextEpisode(next);
    },
    onOpenHelp: () => actions.openShortcuts(),
    onCloseStats: () => {
      presenter.setStats(false);
      refs.moreBtn.focus({ preventScroll: true });
    },
    onLeave: () => leave(),
    onInteract: () => {
      revealControls();
      scheduleIdle();
    },
  });

  window.addEventListener('pagehide', onPageHide);
  window.addEventListener('pageshow', onPageShow);
  video.addEventListener('canplay', ensureTrickplayLoaded, { once: true });
  refs.timelineEl.addEventListener('pointerenter', ensureTrickplayLoaded, { once: true });

  function cleanup() {
    if (disposed) return;
    disposed = true;
    abortEarlyInfo();
    unbindShortcuts();
    window.removeEventListener('pagehide', onPageHide);
    window.removeEventListener('pageshow', onPageShow);
    video.removeEventListener('canplay', ensureTrickplayLoaded);
    refs.timelineEl.removeEventListener('pointerenter', ensureTrickplayLoaded);
    stopIdle();
    clearTimeout(osdTimer);
    osdTimer = 0;
    try {
      if (actions) actions.destroy();
    } catch {
      /* ignore */
    }
    try {
      if (controls) controls.destroy();
    } catch {
      /* ignore */
    }
    try {
      timeline.destroy();
    } catch {
      /* ignore */
    }
    try {
      nextUp.destroy();
    } catch {
      /* ignore */
    }
    try {
      platform.destroy();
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
    announcer.destroy();
    try {
      stage.remove();
    } catch {
      /* ignore */
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  // --- Initial state + load ---------------------------------------------------------
  actions.applySubtitleStyle();
  const initialDevice = actions.getDevicePrefs();
  applyVolume({ volume: initialDevice.volume, muted: initialDevice.muted, rawVolume: initialDevice.volume });
  applyRate(1);
  presenter.applyState('loading', true);

  if (!validId) {
    refs.heading.textContent = t('player.unavailable');
    refs.topTitle.textContent = t('player.unavailable');
    ctx.setTitle?.(t('player.unavailable'));
    presenter.showErrorState({
      title: t('player.invalidLink'),
      message: t('player.invalidLinkMessage'),
      retry: () => {
        if (typeof ctx.rerender === 'function') ctx.rerender();
      },
      backHref: '/watch/home',
      backLabel: t('player.backToWatch'),
    });
    return;
  }

  await load();
}

export default { mount };
