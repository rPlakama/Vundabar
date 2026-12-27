// Vundabar Web Shell — Stats-for-Nerds overlay content for the player.
//
// Builds the `<dl>` rows from live engine facts + PlaybackInfo + item detail:
// tier/reason, playback mode, container, video/audio codecs, HLS codec/segment
// info, resolution, buffer ahead, position/duration, rate, state, selected
// tracks and the HLS session id. Values are rendered as text nodes only.

import { el, formatDuration } from '../core/components.js';

const MODE_LABELS = {
  direct: 'Direct Play',
  'hls-native': 'HLS (native)',
  'hls-js': 'HLS (hls.js)',
  'hls-mse': 'HLS (MSE fMP4)',
};

const STATE_LABELS = {
  idle: 'Idle',
  loading: 'Loading',
  paused: 'Paused',
  playing: 'Playing',
  buffering: 'Buffering',
  ended: 'Ended',
  error: 'Error',
};

function streamText(stream) {
  if (!stream) return '—';
  const parts = [];
  if (stream.codec) parts.push(String(stream.codec).toUpperCase());
  if (stream.audio_profile) parts.push(String(stream.audio_profile).replace(/_/g, ' ').toUpperCase());
  else if (stream.profile) parts.push(String(stream.profile));
  if (stream.hdr_kind) parts.push(String(stream.hdr_kind).replace(/_/g, ' ').toUpperCase());
  else if (stream.hdr_format) parts.push(String(stream.hdr_format).toUpperCase());
  if (stream.bit_depth) parts.push(`${stream.bit_depth}-bit`);
  if (stream.width && stream.height) parts.push(`${stream.width}×${stream.height}`);
  if (stream.channel_layout) parts.push(String(stream.channel_layout));
  else if (stream.channels) parts.push(`${stream.channels} ch`);
  return parts.length ? parts.join(' · ') : '—';
}

function languageText(stream) {
  if (!stream) return '';
  return stream.title || stream.language || '';
}

/**
 * Render the stats list. `engine` provides `getStats()`, `info`; `detail` is the
 * WatchItemDetail (container); `trackState` the current track selection.
 */
export function renderPlayerStats({ listEl, engine, detail, trackState } = {}) {
  if (!listEl) return;
  const stats = engine && typeof engine.getStats === 'function' ? engine.getStats() : {};
  const info = (engine && engine.info) || {};
  const videoStreams = Array.isArray(info.video_streams) ? info.video_streams : [];
  const audioStreams = Array.isArray(info.audio_streams) ? info.audio_streams : [];
  const video = videoStreams[0] || null;
  const audio =
    audioStreams.find((stream) => stream && Number(stream.index) === Number(trackState && trackState.selectedAudio)) ||
    audioStreams.find((stream) => stream && stream.is_default) ||
    audioStreams[0] ||
    null;
  const tracks = Array.isArray(info.subtitle_tracks) ? info.subtitle_tracks : [];
  const subtitle =
    trackState && trackState.selectedSubtitle !== null && trackState.selectedSubtitle !== undefined
      ? tracks.find((track) => track && Number(track.index) === Number(trackState.selectedSubtitle))
      : null;
  const subtitleLabel = subtitle
    ? `${subtitle.title || subtitle.language || 'Track'} (${subtitle.codec || 'vtt'})`
    : 'Off';
  const container = info.container || (detail && detail.media_file ? detail.media_file.container : '');
  const pipeline = info.pipeline || {};
  const hdrLine = pipeline.effective_hdr_format
    ? `${pipeline.effective_hdr_format}${pipeline.requires_tone_mapping ? ' (tone-mapped)' : ''}`
    : '—';
  const deliveryLine = [pipeline.video_delivery, pipeline.audio_delivery].filter(Boolean).join(' / ') || '—';
  const compatActions = Array.isArray(pipeline.compat_actions) && pipeline.compat_actions.length
    ? pipeline.compat_actions.join(', ')
    : '—';
  const mode = MODE_LABELS[stats.mode] || stats.mode || '—';
  const position = Number(stats.positionMs) || 0;
  const duration = Number(stats.durationMs) || 0;
  const bufferedAhead = Number(stats.bufferedAheadMs) || 0;
  const output =
    Number(stats.outputWidth) > 0 && Number(stats.outputHeight) > 0
      ? `${stats.outputWidth}×${stats.outputHeight}`
      : '—';
  const qualityCap = stats.qualityCap ? `Up to ${stats.qualityCap}p` : 'Original';
  const audioMeta = audio ? [languageText(audio), streamText(audio)].filter(Boolean).join(' · ') : '—';

  const rows = [
    ['Playback', `${stats.tier || '—'} · ${mode}`],
    ['Reason', stats.reason || '—'],
    ['Container', container || '—'],
    ['Video', streamText(video)],
    ['HDR / Delivery', `${hdrLine} · ${deliveryLine}`],
    ['Compat', compatActions],
    ['Output', output],
    ['Quality cap', qualityCap],
    ['Audio', audioMeta],
    ['HLS codecs', stats.codecs || '—'],
    ['Segments', stats.segmentFormat || '—'],
    ['Subtitles', subtitleLabel],
    ['Position', `${formatDuration(position)} / ${formatDuration(duration)}`],
    ['Buffer ahead', `+${formatDuration(bufferedAhead)}`],
    ['Rate', `${stats.rate || 1}×`],
    ['State', STATE_LABELS[stats.state] || stats.state || '—'],
    ['Session', stats.sessionId ? String(stats.sessionId).slice(0, 18) : '—'],
  ];

  const existing = listEl.querySelectorAll('[data-player-stat]');
  if (existing.length === rows.length) {
    for (let i = 0; i < rows.length; i += 1) {
      if (existing[i].textContent !== rows[i][1]) existing[i].textContent = rows[i][1];
    }
    return;
  }
  listEl.replaceChildren();
  for (const [label, value] of rows) {
    listEl.append(
      el(
        'div',
        { class: 'player-stats-row' },
        el('dt', { class: 'player-stats-key' }, label),
        el('dd', { class: 'player-stats-value', 'data-player-stat': label }, value),
      ),
    );
  }
}

export default renderPlayerStats;
