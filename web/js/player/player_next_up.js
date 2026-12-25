// Vundabar Web Shell — Up Next controller for the Watch player.
//
// Shows a non-modal Up Next card near the end of an episode (credits/outro or
// final 20 s) and, when the episode ends with auto-play-next enabled, a
// cancelable countdown that navigates to the next episode. The ended-state
// actions (Next episode / Replay / Details) are built here too, so the player
// view only orchestrates lifecycle and track handoff.

import { el, icon } from '../core/components.js';

const COUNTDOWN_SECONDS = 10;
const PRE_END_MAX_LEAD_MS = 60_000;
const PRE_END_FALLBACK_LEAD_MS = 20_000;
const MIN_PRE_END_RUNTIME_MS = 10 * 60_000;

function episodeTag(item) {
  const season = item && item.season_number;
  const episode = item && item.episode_number;
  if (season !== null && season !== undefined && episode !== null && episode !== undefined) {
    return `S${String(season).padStart(2, '0')}E${String(episode).padStart(2, '0')}`;
  }
  return episode !== null && episode !== undefined ? `E${String(episode).padStart(2, '0')}` : '';
}

function nextLabel(item) {
  if (!item) return 'Next episode';
  const tag = episodeTag(item);
  return tag ? `${tag} · ${item.title || 'Next episode'}` : item.title || 'Next episode';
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
  const playNowBtn = el(
    'button',
    { id: 'player-upnext-play', type: 'button', class: 'btn btn--filled', onClick: () => navigateNext() },
    icon('next', { size: 18 }),
    el('span', {}, 'Play now'),
  );
  const dismissBtn = el(
    'button',
    { id: 'player-upnext-dismiss', type: 'button', class: 'btn btn--text', onClick: () => dismiss() },
    el('span', {}, 'Dismiss'),
  );
  const overlay = el(
    'div',
    { id: 'player-upnext', class: 'player-upnext', role: 'region', 'aria-label': 'Up next' },
    el('p', { class: 'player-upnext-kicker' }, 'Up next'),
    overlayTitle,
    overlayCount,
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
    overlayCount.textContent = preEnd ? 'Starts when this episode ends' : '';
    overlayCount.hidden = !preEnd && !countdownTimer;
    overlay.hidden = false;
  }

  function hideOverlay() {
    if (!overlay) return;
    overlay.hidden = true;
    overlayCount.textContent = '';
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

  function startCountdown() {
    if (countdownTimer) return;
    countdownLeft = COUNTDOWN_SECONDS;
    overlayCount.hidden = false;
    overlayCount.textContent = `Starts in ${countdownLeft}s`;
    if (typeof onAnnounce === 'function') onAnnounce(`Next episode starts in ${COUNTDOWN_SECONDS} seconds.`);
    countdownTimer = setInterval(() => {
      countdownLeft -= 1;
      if (countdownLeft <= 0) {
        stopCountdown();
        if (currentState === 'ended' && !dismissed && isAutoPlayNext && isAutoPlayNext()) navigateNext();
        return;
      }
      overlayCount.textContent = `Starts in ${countdownLeft}s`;
    }, 1000);
  }

  function preEndStartMs() {
    const item = (detail && detail.item) || {};
    const duration = Number(item.duration_ms) || 0;
    if (duration < MIN_PRE_END_RUNTIME_MS) return 0;
    const segments = Array.isArray(detail.segments) ? detail.segments : [];
    const outro = segments
      .filter((segment) => segment && segment.kind === 'outro')
      .map((segment) => Number(segment.start_ms))
      .filter((value) => Number.isFinite(value) && value > 0 && value < duration)
      .sort((a, b) => a - b)[0];
    const start = Number.isFinite(outro)
      ? Math.max(outro, duration - PRE_END_MAX_LEAD_MS)
      : duration - PRE_END_FALLBACK_LEAD_MS;
    return Math.max(0, Math.min(duration - 1000, start));
  }

  function handleTime(payload) {
    if (!next || currentState === 'ended' || currentState === 'loading' || currentState === 'error') return;
    if (dismissed) {
      if (!overlay.hidden) hideOverlay();
      return;
    }
    const start = preEndStartMs();
    const position = Number(payload && payload.positionMs) || 0;
    const duration = Number(detail && detail.item && detail.item.duration_ms) || 0;
    const nearEnd = start > 0 && position >= start && position < Math.max(start + 1, duration - 200);
    if (nearEnd) {
      if (overlay.hidden) {
        showOverlay(true);
        if (!announced) {
          announced = true;
          if (typeof onAnnounce === 'function') onAnnounce(`Up next: ${nextLabel(next)}`);
        }
      }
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
        el('span', {}, 'Next episode'),
      );
      endedActions.append(
        nextLink,
        el(
          'button',
          { id: 'player-replay', type: 'button', class: 'btn btn--tonal', onClick: () => onReplay && onReplay() },
          icon('refresh', { size: 18 }),
          el('span', {}, 'Replay'),
        ),
      );
      if (itemId) {
        endedActions.append(el('a', { class: 'btn btn--text', href: `/watch/item/${itemId}` }, el('span', {}, 'Details')));
      }
      return;
    }
    endedActions.append(
      el(
        'button',
        { id: 'player-replay', type: 'button', class: 'btn btn--filled', onClick: () => onReplay && onReplay() },
        icon('refresh', { size: 18 }),
        el('span', {}, 'Replay'),
      ),
    );
    if (typeof getFallback === 'function') {
      const fallback = getFallback() || {};
      if (fallback.href) {
        endedActions.append(
          el('a', { class: 'btn btn--tonal', href: fallback.href }, el('span', {}, fallback.label || 'View details')),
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
      endedTitle.textContent = next ? "You've finished this episode" : "You've finished this title";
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
