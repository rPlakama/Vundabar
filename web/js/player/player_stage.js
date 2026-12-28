// Vundabar Web Shell — player stage presentation: error/loading overlays,
// transport/state labels, ended-focus handoff, live announcements and the
// Stats-for-Nerds panel. Keeps the route view focused on orchestration.

import { el, errorState, icon } from '../core/components.js';
import { t } from '../core/i18n.js';
import { focusFirst } from './player_a11y.js';
import { renderPlayerStats } from './player_stats.js';

export function createPlayerStage({
  refs,
  stage,
  announcer,
  timeline,
  nextUp,
  platform,
  getEngine,
  getDetail,
  getAccountPrefs,
  getTrackState,
  scheduleIdle,
  stopIdle,
  revealControls,
  getFallbackPath,
  getBackLabel,
} = {}) {
  let currentState = 'loading';
  let loadingMessage = '';
  let statsOpen = false;

  function setBackgroundInert(inert) {
    for (const node of [refs.topBar, refs.center, refs.skipSlot, refs.ended, refs.bottomBar]) {
      if (node) node.inert = !!inert;
    }
  }

  function hideError() {
    const focusWasInside = refs.errorSlot.contains(document.activeElement);
    refs.errorSlot.hidden = true;
    refs.errorSlot.replaceChildren();
    stage.classList.remove('has-error');
    setBackgroundInert(false);
    if (focusWasInside) {
      try {
        stage.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    }
  }

  function renderStats() {
    renderPlayerStats({ listEl: refs.statsList, engine: getEngine(), detail: getDetail(), trackState: getTrackState() });
  }

  function setStats(open) {
    statsOpen = typeof open === 'boolean' ? open : !statsOpen;
    refs.statsEl.hidden = !statsOpen;
    if (statsOpen) {
      renderStats();
      stopIdle();
      revealControls();
    } else {
      scheduleIdle();
    }
  }

  function refreshStats() {
    if (statsOpen) renderStats();
  }

  function showErrorState({ title = t('player.unavailable'), message = '', retry = null, backHref = '/watch/home', backLabel: backText = t('player.backToWatch') } = {}) {
    currentState = 'error';
    stage.dataset.state = 'error';
    loadingMessage = '';
    refs.loadingStatus.hidden = true;
    refs.loadingStatus.textContent = '';
    hideError();
    if (statsOpen) setStats(false);
    nextUp.handleState('error');
    platform.syncState('error');
    const retryFn = typeof retry === 'function' ? retry : null;
    const card = el('div', { class: 'player-error-card' });
    card.append(errorState({ title, message, retry: retryFn, retryLabel: t('common.retry') }));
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
    setBackgroundInert(true);
    stopIdle();
    revealControls();
    focusFirst(refs.errorSlot, stage);
  }

  function setLoadingVisual() {
    currentState = 'loading';
    stage.dataset.state = 'loading';
    loadingMessage = '';
    refs.loadingStatus.hidden = true;
    refs.loadingStatus.textContent = '';
    refs.ended.hidden = true;
  }

  function handleLoading(payload) {
    const reason = payload && payload.reason ? String(payload.reason) : '';
    let text = '';
    if (reason === 'reconnect' || reason === 'session-expired') text = t('player.reconnecting');
    else if (reason === 'transcode-fallback' || reason === 'hardware-transcode-failed' || reason === 'hardware-decode-failed') {
      text = t('player.switchingMode');
    }
    loadingMessage = text;
    refs.loadingStatus.textContent = text;
    refs.loadingStatus.hidden = !text;
    if (text) announcer.announce(text);
  }

  function handleEngineError(payload) {
    const message = payload && payload.message ? String(payload.message) : 'Playback failed.';
    const retryable = !payload || payload.retryable !== false;
    if (timeline) timeline.clearSkip();
    showErrorState({
      title: t('player.playbackFailed'),
      message,
      retry: retryable
        ? () => {
            hideError();
            setLoadingVisual();
            const engine = getEngine();
            if (engine) void engine.retry();
          }
        : null,
      backHref: typeof getFallbackPath === 'function' ? getFallbackPath() : '/watch/home',
      backLabel: typeof getBackLabel === 'function' ? getBackLabel() : t('player.backToWatch'),
    });
  }

  function applyState(next, playIntent) {
    const previousState = currentState;
    const wasEnded = !refs.ended.hidden;
    const focusInEnded = refs.ended.contains(document.activeElement);
    currentState = String(next || 'paused');
    stage.dataset.state = currentState;
    const showPause = currentState === 'playing' || ((currentState === 'buffering' || currentState === 'loading') && playIntent === true);
    const endedNow = currentState === 'ended';
    const playLabel = showPause ? t('common.pause') : endedNow ? t('common.replay') : t('common.play');
    refs.playBtn.replaceChildren(icon(showPause ? 'pause' : 'play', { size: 24 }));
    refs.playBtn.setAttribute('aria-label', playLabel);
    refs.playBtn.setAttribute('title', playLabel);
    refs.bigPlayBtn.replaceChildren(icon('play', { size: 32 }));
    refs.bigPlayBtn.setAttribute('aria-label', endedNow ? t('common.replay') : t('common.play'));
    refs.spinner.setAttribute('aria-label', currentState === 'buffering' ? t('player.buffering') : t('player.loading'));
    refs.ended.hidden = !endedNow;
    if (currentState !== 'loading' && loadingMessage) {
      loadingMessage = '';
      refs.loadingStatus.hidden = true;
      refs.loadingStatus.textContent = '';
    } else if (currentState === 'loading' && loadingMessage) {
      refs.loadingStatus.hidden = false;
    }
    timeline.settleForState(currentState);
    nextUp.handleState(currentState);
    platform.syncState(currentState);
    if (currentState === 'playing') scheduleIdle();
    else {
      stopIdle();
      revealControls();
    }
    if (endedNow && !wasEnded) {
      const detail = getDetail();
      const prefs = (typeof getAccountPrefs === 'function' ? getAccountPrefs() : null) || {};
      const next = detail && detail.next_episode;
      const autoNext = next && prefs.auto_play_next !== false;
      if (!autoNext) announcer.announce(t(next ? 'player.episodeFinishedAnnounce' : 'player.playbackFinishedAnnounce'));
      focusFirst(refs.endedActions, refs.ended);
    } else if (!endedNow && focusInEnded) {
      try {
        stage.focus({ preventScroll: true });
      } catch {
        /* ignore */
      }
    }
    if (!endedNow && currentState !== previousState) {
      if (currentState === 'playing') announcer.announce(t('player.playing'));
      else if (currentState === 'paused') announcer.announce(t('player.paused'));
      else if (currentState === 'buffering') announcer.announce(t('player.bufferingState'));
      else if (currentState === 'loading' && !loadingMessage) announcer.announce(t('player.loading'));
    }
    refreshStats();
  }

  return {
    getState: () => currentState,
    isStatsOpen: () => statsOpen,
    hideError,
    showErrorState,
    handleError: handleEngineError,
    setLoadingVisual,
    setStats,
    refreshStats,
    handleLoading,
    applyState,
  };
}

export default createPlayerStage;
