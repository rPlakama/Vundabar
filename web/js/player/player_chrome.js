// Vundabar Web Shell — static DOM chrome for the immersive Watch player.
//
// Builds every element the player view wires up (closest to static markup:
// no HTML strings, no inline styles) and returns typed refs. The `<video>`
// element is created imperatively so the `controls` attribute is never set and
// only `playsinline` + `preload="metadata"` are present. All controls use
// theme-independent media tokens (`--vnd-media-scrim*`, `--vnd-media-on-scrim*`)
// so contrast holds over worst-case bright frames in both themes.

import { el, icon } from '../core/components.js';

function iconButton({ id, label, iconName, className = '', pressed = null, controls = null, expanded = null, title = '' }) {
  const attrs = {
    id,
    type: 'button',
    class: `player-icon-btn ${className}`.trim(),
    'aria-label': label,
    onClick: null,
  };
  if (title) attrs.title = title;
  if (pressed !== null) attrs['aria-pressed'] = pressed ? 'true' : 'false';
  if (controls) attrs['aria-controls'] = controls;
  if (expanded !== null) attrs['aria-expanded'] = expanded ? 'true' : 'false';
  return el('button', attrs, icon(iconName, { size: 24 }));
}

/** Build the complete player stage DOM (not yet attached to the document). */
export function buildPlayerChrome() {
  const heading = el('h1', { id: 'player-heading', class: 'visually-hidden' }, 'Watch');

  const video = document.createElement('video');
  video.id = 'video-el';
  video.className = 'player-video';
  video.setAttribute('playsinline', '');
  video.setAttribute('preload', 'metadata');
  video.setAttribute('tabindex', '-1');
  video.setAttribute('aria-label', 'Video playback');
  // NOTE: the native `controls` attribute is intentionally never set.

  const topTitle = el('p', { id: 'player-top-title', class: 'player-title' }, 'Preparing playback…');
  const topSubtitle = el('p', { id: 'player-top-subtitle', class: 'player-subtitle' });
  topSubtitle.hidden = true;
  const backBtn = iconButton({ id: 'player-back', label: 'Back to details', iconName: 'back', className: 'player-back' });
  const topBar = el(
    'div',
    { class: 'player-overlay player-overlay--top' },
    backBtn,
    el('div', { class: 'player-now-playing' }, topTitle, topSubtitle),
  );

  const spinner = el(
    'div',
    { id: 'player-spinner', class: 'player-spinner', role: 'status', 'aria-label': 'Loading playback' },
    el('span', { class: 'player-spinner-ring', 'aria-hidden': 'true' }),
  );
  const loadingStatus = el('p', { id: 'player-loading-status', class: 'player-loading-status' }, '');
  loadingStatus.hidden = true;
  const bigPlayBtn = iconButton({ id: 'player-big-play', label: 'Play', iconName: 'play', className: 'player-big-play' });
  const center = el('div', { class: 'player-center' }, spinner, loadingStatus, bigPlayBtn);

  const skipSlot = el('div', { id: 'player-skip-slot', class: 'player-skip-slot' });

  const endedActions = el('div', { id: 'player-ended-actions', class: 'player-ended-actions' });
  const endedTitle = el('p', { id: 'player-ended-title', class: 'player-ended-title' }, 'Finished');
  const ended = el('div', { id: 'player-ended', class: 'player-ended' }, endedTitle, endedActions);
  ended.hidden = true;

  const errorSlot = el('div', { id: 'player-error-slot', class: 'player-error-slot' });
  errorSlot.hidden = true;

  const trickplayImg = el('img', { id: 'trickplay-img', class: 'player-trickplay-img', alt: '', decoding: 'async' });
  const trickplayTime = el('span', { id: 'trickplay-time', class: 'player-trickplay-time' }, '0:00');
  const trickplayPreview = el(
    'div',
    { id: 'trickplay-preview', class: 'player-trickplay', 'aria-hidden': 'true' },
    el('div', { class: 'player-trickplay-thumb' }, trickplayImg),
    trickplayTime,
  );
  trickplayPreview.hidden = true;

  const bufferEl = el('div', { id: 'player-buffer', class: 'player-timeline-buffer' });
  const progressEl = el('div', { id: 'player-progress', class: 'player-timeline-progress' });
  const ticksEl = el('div', { id: 'player-ticks', class: 'player-timeline-ticks', 'aria-hidden': 'true' });
  const timelineEl = el(
    'div',
    {
      id: 'player-timeline',
      class: 'player-timeline',
      role: 'slider',
      tabindex: '0',
      'aria-label': 'Seek',
      'aria-valuemin': '0',
      'aria-valuemax': '0',
      'aria-valuenow': '0',
      'aria-valuetext': '0:00 of 0:00',
    },
    el('div', { class: 'player-timeline-track', 'aria-hidden': 'true' }, bufferEl, progressEl, ticksEl),
  );
  const timelineWrap = el('div', { class: 'player-timeline-wrap' }, trickplayPreview, timelineEl);

  const playBtn = iconButton({ id: 'player-play', label: 'Play', iconName: 'play' });
  const skipBackBtn = iconButton({ id: 'player-skip-back', label: 'Back 10 seconds', iconName: 'back', title: 'Back 10 seconds' });
  const skipForwardBtn = iconButton({ id: 'player-skip-forward', label: 'Forward 10 seconds', iconName: 'forward', title: 'Forward 10 seconds' });
  const muteBtn = iconButton({ id: 'player-mute', label: 'Mute', iconName: 'volume', pressed: false });
  const volumeSlider = el('input', {
    id: 'player-volume-slider',
    class: 'player-volume-slider',
    type: 'range',
    min: '0',
    max: '100',
    step: '1',
    value: '100',
    'aria-label': 'Volume',
  });
  const volume = el('div', { id: 'player-volume', class: 'player-volume', role: 'group', 'aria-label': 'Volume' }, muteBtn, volumeSlider);
  const timeEl = el('span', { id: 'player-time', class: 'player-time' }, '0:00 / 0:00');

  const speedLabel = el('span', { id: 'player-speed-label', class: 'player-speed-label' }, '1×');
  const speedBtn = el(
    'button',
    {
      id: 'player-speed',
      type: 'button',
      class: 'player-text-btn player-speed-btn',
      'aria-label': 'Playback speed',
      'aria-haspopup': 'menu',
      title: 'Playback speed',
    },
    icon('speed', { size: 20 }),
    speedLabel,
  );
  const trackBtn = iconButton({ id: 'player-track-picker', label: 'Audio and subtitles', iconName: 'subtitles', title: 'Audio & subtitles' });
  trackBtn.setAttribute('aria-haspopup', 'dialog');
  const moreBtn = iconButton({ id: 'player-more', label: 'More playback options', iconName: 'more', title: 'More options' });
  moreBtn.setAttribute('aria-haspopup', 'menu');
  const fullscreenBtn = iconButton({ id: 'player-fullscreen', label: 'Enter fullscreen', iconName: 'fullscreen', pressed: false, title: 'Fullscreen' });

  const controlsLeft = el('div', { class: 'player-controls-group player-controls-left' }, playBtn, skipBackBtn, skipForwardBtn, volume, timeEl);
  const controlsRight = el('div', { class: 'player-controls-group player-controls-right' }, speedBtn, trackBtn, moreBtn, fullscreenBtn);
  const controls = el('div', { class: 'player-controls', role: 'group', 'aria-label': 'Playback controls' }, controlsLeft, controlsRight);
  const bottomBar = el('div', { id: 'player-bottom', class: 'player-overlay player-overlay--bottom' }, timelineWrap, controls);
  const osd = el('p', { id: 'player-osd', class: 'player-osd', role: 'status', 'aria-live': 'polite' });
  osd.hidden = true;

  const statsCloseBtn = iconButton({ id: 'player-stats-close', label: 'Close playback statistics', iconName: 'close', className: 'player-stats-close' });
  const statsList = el('dl', { id: 'player-stats-list', class: 'player-stats-list' });
  const statsEl = el(
    'aside',
    { id: 'player-stats', class: 'player-stats', 'aria-label': 'Playback statistics' },
    el('div', { class: 'player-stats-head' }, el('p', { class: 'player-stats-title' }, 'Stats for nerds'), statsCloseBtn),
    statsList,
  );
  statsEl.hidden = true;

  const stage = el(
    'div',
    { id: 'player-stage', class: 'player-stage', tabindex: '-1', role: 'region', 'aria-label': 'Video player' },
    heading,
    video,
    topBar,
    center,
    skipSlot,
    ended,
    errorSlot,
    bottomBar,
    osd,
    statsEl,
  );
  stage.dataset.state = 'loading';

  return {
    stage,
    heading,
    video,
    topBar,
    topTitle,
    topSubtitle,
    backBtn,
    center,
    spinner,
    loadingStatus,
    bigPlayBtn,
    skipSlot,
    ended,
    endedTitle,
    endedActions,
    errorSlot,
    trickplay: { previewEl: trickplayPreview, imgEl: trickplayImg, timeEl: trickplayTime },
    timelineWrap,
    timelineEl,
    bufferEl,
    progressEl,
    ticksEl,
    bottomBar,
    playBtn,
    skipBackBtn,
    skipForwardBtn,
    volume,
    muteBtn,
    volumeSlider,
    timeEl,
    speedBtn,
    speedLabel,
    trackBtn,
    moreBtn,
    fullscreenBtn,
    statsEl,
    statsCloseBtn,
    statsList,
    osd,
  };
}

export default buildPlayerChrome;
