// Vundabar Listen Space — shared M3 cards, cover artwork and dense track rows.

import { button, el, icon } from '../../core/components.js';
import {
  albumMetaLine,
  artistMetaLine,
  formatListenTime,
  trackSubtitle,
  triggerAudioDownload,
} from './api_listen.js';

function monogram(text) {
  const words = String(text || '').trim().split(/\s+/).filter(Boolean);
  if (!words.length) return '♪';
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return (words[0][0] + words[1][0]).toUpperCase();
}

/** Cover image with CSP-safe monogram fallback. */
export function listenCover({ url = '', title = '', alt = '', shape = 'square', variant = 'card' } = {}) {
  const classes = ['listen-cover'];
  if (shape === 'circle') classes.push('listen-cover--circle');
  if (variant === 'hero') classes.push('listen-cover--hero');
  else if (variant === 'now') classes.push('listen-cover--now');
  else if (variant === 'thumb') classes.push('listen-cover--thumb');
  else if (variant === 'card-artist') classes.push('listen-cover--card-artist');

  const fallback = el('span', { class: 'listen-cover-monogram', 'aria-hidden': 'true' }, monogram(title));
  const box = el('div', { class: classes.join(' ') }, fallback);
  const src = typeof url === 'string' ? url.trim() : '';
  if (src) {
    const img = el('img', {
      class: 'listen-cover-img',
      src,
      alt: alt || '',
      loading: variant === 'hero' || variant === 'now' ? 'eager' : 'lazy',
      decoding: 'async',
    });
    img.addEventListener('load', () => { fallback.hidden = true; });
    img.addEventListener('error', () => {
      img.remove();
      fallback.hidden = false;
    });
    box.appendChild(img);
  }
  return box;
}

/** Album card linking to `/listen/album/:id`. */
export function albumCard(album) {
  const subtitle = [album.artist_name || 'Unknown Artist', album.year ? String(album.year) : '']
    .filter(Boolean)
    .join(' · ');
  return el(
    'a',
    {
      class: 'listen-card',
      href: `/listen/album/${encodeURIComponent(String(album.id))}`,
      'aria-label': `${album.title || 'Album'} — ${albumMetaLine(album)}`,
    },
    listenCover({ url: album.cover_url, title: album.title }),
    el('p', { class: 'listen-card-title' }, album.title || 'Untitled Album'),
    el('p', { class: 'listen-card-meta' }, subtitle),
  );
}

/** Artist card linking to `/listen/artist/:id`. */
export function artistCard(artist) {
  return el(
    'a',
    {
      class: 'listen-card listen-card--artist',
      href: `/listen/artist/${encodeURIComponent(String(artist.id))}`,
      'aria-label': `${artist.name || 'Artist'} — ${artistMetaLine(artist)}`,
    },
    listenCover({ url: artist.cover_url, title: artist.name, shape: 'circle', variant: 'card-artist' }),
    el('p', { class: 'listen-card-title' }, artist.name || 'Unknown Artist'),
    el('p', { class: 'listen-card-meta' }, artistMetaLine(artist)),
  );
}

/** Facet link card used by the Years and Genres Library tabs. */
export function facetCard(facet, { href }) {
  const albums = Number(facet.album_count || 0);
  const tracks = Number(facet.track_count || 0);
  const countText = `${albums} ${albums === 1 ? 'album' : 'albums'} · ${tracks} ${tracks === 1 ? 'song' : 'songs'}`;
  return el(
    'a',
    { class: 'listen-facet-card', href },
    el('span', { class: 'listen-facet-label' }, facet.label || facet.value),
    el('span', { class: 'listen-facet-count' }, countText),
  );
}

/** Dense track row: tapping the main area plays; trailing icons like/download/info. */
export function trackRow(
  track,
  {
    index = 0,
    showNumber = false,
    showCover = true,
    subtitle,
    isCurrent = false,
    isPlaying = false,
    onPlay,
    onToggleLike,
    showDetailsLink = true,
  } = {},
) {
  const leading = showNumber
    ? el('span', { class: 'listen-track-num' }, isCurrent && isPlaying ? icon('play', { size: 16 }) : String(track.track_no || index + 1))
    : null;
  const cover = showCover ? listenCover({ url: track.cover_url, title: track.title, variant: 'thumb' }) : null;
  const subText = subtitle !== undefined ? subtitle : trackSubtitle(track);
  const mainBtn = el(
    'button',
    {
      type: 'button',
      class: 'listen-track-play',
      'aria-label': `Play ${track.title || 'track'}`,
      onClick: () => {
        if (typeof onPlay === 'function') onPlay(track, index);
      },
    },
    leading,
    cover,
    el(
      'span',
      { class: 'listen-track-text' },
      el('span', { class: 'listen-track-title' }, track.title || 'Untitled'),
      subText ? el('span', { class: 'listen-track-sub' }, subText) : null,
    ),
  );
  const dur = formatListenTime(track.duration_ms);
  const likeBtn = typeof onToggleLike === 'function'
    ? button({
        icon: track.liked ? 'heart-filled' : 'heart',
        variant: 'text',
        ariaLabel: track.liked ? `Remove ${track.title} from favorites` : `Favorite ${track.title}`,
        title: track.liked ? 'Remove from favorites' : 'Favorite',
        onClick: () => onToggleLike(track),
      })
    : null;
  const downloadBtn = track.audio_file_id
    ? button({
        icon: 'download',
        variant: 'text',
        ariaLabel: `Download ${track.title}`,
        title: 'Download',
        onClick: () => triggerAudioDownload(track.audio_file_id, track.title || ''),
      })
    : null;
  const detailLink = showDetailsLink
    ? el(
        'a',
        {
          class: 'icon-btn',
          href: `/listen/track/${encodeURIComponent(String(track.id))}`,
          'aria-label': `Details for ${track.title || 'track'}`,
          title: 'Details',
        },
        icon('info', { size: 18 }),
      )
    : null;

  return el(
    'div',
    { class: `listen-track-row${isCurrent ? ' is-current' : ''}`, role: 'listitem' },
    mainBtn,
    dur ? el('span', { class: 'listen-track-duration' }, dur) : null,
    el('div', { class: 'listen-track-actions' }, likeBtn, downloadBtn, detailLink),
  );
}
