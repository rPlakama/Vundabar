// Vundabar Web Shell — Up Next controller for the Watch player.
//
// Shows a non-modal Up Next card near the end of an episode (credits/outro
// segment, ending chapter, or final 30 s fallback) and, when the episode ends
// with auto-play-next enabled, a cancelable countdown that navigates to the
// next episode. The ended-state actions (Next episode / Replay / Details) are
// built here too, so the player view only orchestrates lifecycle and handoff.

import { el, icon } from '../core/components.js';
import { t } from '../core/i18n.js';

const COUNTDOWN_SECONDS = 10;
const PRE_END_MAX_LEAD_MS = 180_000;
const PRE_END_FALLBACK_LEAD_MS = 30_000;
const MIN_PRE_END_RUNTIME_MS = 60_000;

function isEndingChapterTitle(title) {
  if (typeof title !== 'string') return false;
  const lower = title.trim().toLowerCase();
  if (!lower) return false;
  return (
    lower.includes('ending') ||
    lower.includes('closing') ||
    lower.includes('outro') ||
    lower.includes('end credits') ||
    lower.includes('credits') ||
    lower === 'ed' ||
    lower.startsWith('ed ')
  );
}

function episodeTag(item) {
  const season = item && item.season_number;
  const episode = item && item.episode_number;
  if (season !== null && season !== undefined && episode !== null && episode !== undefined) {
    return `S${String(season).padStart(2, '0')}E${String(episode).padStart(2, '0')}`;
  }
  return episode !== null && episode !== undefined ? `E${String(episode).padStart(2, '0')}` : '';
}

function nextLabel(item) {
  const fallback = t('player.nextEpisode');
  if (!item) return fallback;
  const tag = episodeTag(item);
  return tag ? `${tag} · ${item.title || fallback}` : item.title || fallback;
}

export function createNextUpController({
  stage,
  endedActions,
  endedTitle,
  getDetail,
  isAutoPlayNext,
  onReplay,
  onNextEpisode,
  onAnnounce,
  getFallback,
} = {}) {
  const overlayTitle = el('p', { class: 'player-upnext-title' });
  const overlayCount = el('p', { class: 'player-upnext-count' });
  const progressFill = el('div', { class: 'player-upnext-progress-fill' });
  const progressBar = el('div', { class: 'player-upnext-progress', 'aria-hidden': 'true' }, progressFill);
  progressBar.hidden = true;
  const playNowBtn = el(
    'button',
    { id: 'player-upnext-play', type: 'button', class: 'btn btn--filled', onClick: () => navigateNext() },
    icon('next', { size: 18 }),
    el('span', {}, t('player.startEpisode')),
  );
  const dismissBtn = el(
    'button',
    { id: 'player-upnext-dismiss', type: 'button', class: 'btn btn--text', onClick: () => dismiss() },
    el('span', {}, t('common.dismiss')),
  );
  const overlay = el(
    'div',
    { id: 'player-upnext', class: 'player-upnext', role: 'region', 'aria-label': t('player.upNext') },
    el('p', { class: 'player-upnext-kicker' }, t('player.upNext')),
    overlayTitle,
    overlayCount,
    progressBar,
    el('div', { class: 'player-upnext-actions' }, playNowBtn, dismissBtn),
  );
  overlay.hidden = true;
  if (stage) stage.append(overlay);

  let detail = null;
  let next = null;
  let currentState = 'idle';
  let dismissed = false;
  let announced = false;
  let navigating = false;
  let countdownTimer = 0;
  let countdownLeft = 0;

  function stopCountdown() {
    if (countdownTimer) {
      clearInterval(countdownTimer);
      countdownTimer = 0;
    }
    countdownLeft = 0;
  }

  function showOverlay(preEnd) {
    if (!overlay) return;
    overlayTitle.textContent = nextLabel(next);
    overlayCount.textContent = preEnd ? t('player.startsWhenEnded') : '';
    overlayCount.hidden = !preEnd && !countdownTimer;
    progressBar.hidden = !countdownTimer;
    overlay.hidden = false;
  }

  function hideOverlay() {
    if (!overlay) return;
    overlay.hidden = true;
    overlayCount.textContent = '';
    progressBar.hidden = true;
    progressFill.style.width = '0%';
  }

  function navigateNext() {
    if (!next || navigating || typeof onNextEpisode !== 'function') return;
    navigating = true;
    stopCountdown();
    hideOverlay();
    try {
      onNextEpisode(next);
    } catch {
      navigating = false;
    }
  }

  function dismiss() {
    dismissed = true;
    stopCountdown();
    hideOverlay();
    try {
      if (stage && typeof stage.focus === 'function') stage.focus({ preventScroll: true });
    } catch {
      /* ignore */
    }
  }

  function updateCountdownProgress(secondsLeft) {
    const pct = Math.max(0, Math.min(100, ((COUNTDOWN_SECONDS - secondsLeft) / COUNTDOWN_SECONDS) * 100));
    progressFill.style.width = `${pct}%`;
  }

  function startCountdown() {
    if (countdownTimer) return;
    countdownLeft = COUNTDOWN_SECONDS;
    overlayCount.hidden = false;
    progressBar.hidden = false;
    overlayCount.textContent = t('player.startsIn', { seconds: countdownLeft });
    updateCountdownProgress(countdownLeft);
    if (typeof onAnnounce === 'function') onAnnounce(t('player.startsInAnnounce', { seconds: COUNTDOWN_SECONDS }));
    countdownTimer = setInterval(() => {
      countdownLeft -= 1;
      if (countdownLeft <= 0) {
        updateCountdownProgress(0);
        stopCountdown();
        if (currentState === 'ended' && !dismissed && isAutoPlayNext && isAutoPlayNext()) navigateNext();
        return;
      }
      overlayCount.textContent = t('player.startsIn', { seconds: countdownLeft });
      updateCountdownProgress(countdownLeft);
    }, 1000);
  }

  function preEndStartMs(durationHintMs = 0) {
    const item = (detail && detail.item) || {};
    const duration = Math.max(Number(durationHintMs) || 0, Number(item.duration_ms) || 0);
    if (duration < MIN_PRE_END_RUNTIME_MS) return 0;
    const segments = Array.isArray(detail && detail.segments) ? detail.segments : [];
    const outro = segments
      .filter((segment) => segment && segment.kind === 'outro')
      .map((segment) => Number(segment.start_ms))
      .filter((value) => Number.isFinite(value) && value > 0 && value < duration)
      .sort((a, b) => a - b)[0];
    if (Number.isFinite(outro)) {
      const start = Math.max(outro, duration - PRE_END_MAX_LEAD_MS);
      return Math.max(0, Math.min(duration - 1000, start));
    }
    const chapters = Array.isArray(detail && detail.chapters) ? detail.chapters : [];
    const endingChapter = chapters
      .filter((chapter) => chapter && isEndingChapterTitle(chapter.title))
      .map((chapter) => Number(chapter.start_ms))
      .filter((value) => Number.isFinite(value) && value > duration * 0.45 && value < duration)
      .sort((a, b) => a - b)[0];
    if (Number.isFinite(endingChapter)) {
      const start = Math.max(endingChapter, duration - PRE_END_MAX_LEAD_MS);
      return Math.max(0, Math.min(duration - 1000, start));
    }
    return Math.max(0, Math.min(duration - 1000, duration - PRE_END_FALLBACK_LEAD_MS));
  }

  function handleTime(payload) {
    if (!next || currentState === 'ended' || currentState === 'loading' || currentState === 'error') return;
    if (dismissed) {
      if (!overlay.hidden) hideOverlay();
      return;
    }
    const payloadDuration = Number(payload && payload.durationMs) || 0;
    const itemDuration = Number(detail && detail.item && detail.item.duration_ms) || 0;
    const duration = Math.max(payloadDuration, itemDuration);
    const start = preEndStartMs(duration);
    const position = Number(payload && payload.positionMs) || 0;
    const nearEnd = start > 0 && position >= start && position < Math.max(start + 1, duration - 200);
    if (nearEnd) {
      const remainingMs = Math.max(0, duration - position);
      const windowMs = Math.max(1000, duration - start);
      const pct = Math.max(0, Math.min(100, ((windowMs - remainingMs) / windowMs) * 100));
      if (overlay.hidden) {
        showOverlay(true);
        if (!announced) {
          announced = true;
          if (typeof onAnnounce === 'function') onAnnounce(t('player.upNextAnnounce', { title: nextLabel(next) }));
        }
      }
      progressBar.hidden = false;
      progressFill.style.width = `${pct}%`;
    } else if (!overlay.hidden) {
      hideOverlay();
    }
  }

  function handleState(state) {
    currentState = String(state || 'idle');
    if (currentState === 'ended') {
      if (next && !dismissed && isAutoPlayNext && isAutoPlayNext()) {
        showOverlay(false);
        if (!countdownTimer) startCountdown();
      } else {
        stopCountdown();
        hideOverlay();
      }
      return;
    }
    stopCountdown();
    if (currentState === 'loading' || currentState === 'error' || currentState === 'idle') hideOverlay();
  }

  function buildEndedActions() {
    if (!endedActions) return;
    endedActions.replaceChildren();
    const itemId = detail && detail.item ? detail.item.id : null;
    if (next) {
      const nextHref = `/watch/play/${next.id}`;
      const nextLink = el(
        'a',
        {
          id: 'player-next-episode',
          class: 'btn btn--filled',
          href: nextHref,
          onClick: (event) => {
            if (event && (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0)) return;
            event.preventDefault();
            navigateNext();
          },
        },
        icon('next', { size: 18 }),
        el('span', {}, t('player.nextEpisode')),
      );
      endedActions.append(
        nextLink,
        el(
          'button',
          { id: 'player-replay', type: 'button', class: 'btn btn--tonal', onClick: () => onReplay && onReplay() },
          icon('refresh', { size: 18 }),
          el('span', {}, t('common.replay')),
        ),
      );
      if (itemId) {
        endedActions.append(el('a', { class: 'btn btn--text', href: `/watch/item/${itemId}` }, el('span', {}, t('common.details'))));
      }
      return;
    }
    endedActions.append(
      el(
        'button',
        { id: 'player-replay', type: 'button', class: 'btn btn--filled', onClick: () => onReplay && onReplay() },
        icon('refresh', { size: 18 }),
        el('span', {}, t('common.replay')),
      ),
    );
    if (typeof getFallback === 'function') {
      const fallback = getFallback() || {};
      if (fallback.href) {
        endedActions.append(
          el('a', { class: 'btn btn--tonal', href: fallback.href }, el('span', {}, fallback.label || t('common.viewDetails'))),
        );
      }
    }
  }

  function setDetail(data) {
    detail = data || null;
    next = detail && detail.next_episode ? detail.next_episode : null;
    dismissed = false;
    announced = false;
    navigating = false;
    stopCountdown();
    hideOverlay();
    if (endedTitle) {
      endedTitle.textContent = next ? t('player.finishedEpisode') : t('player.finishedTitle');
    }
    buildEndedActions();
  }

  function destroy() {
    stopCountdown();
    if (overlay) {
      try {
        overlay.remove();
      } catch {
        /* ignore */
      }
    }
  }

  return {
    setDetail,
    handleTime,
    handleState,
    destroy,
  };
}

export default createNextUpController;
