// Vundabar Listen Space — typed API wrappers and small shared helpers.

import { api, encodeSeg as seg, errorMessage, toQuery } from '../../core/api.js';
import { formatDuration } from '../../core/api_helpers.js';
import { ListenAudioEngine } from '../../listen/audio_engine.js';

export { errorMessage, formatDuration, toQuery };

export const LISTEN = '/api/v1/listen';

export function getListenHome() {
  return api.get(`${LISTEN}/home`);
}

export function listListenLibraries() {
  return api.get(`${LISTEN}/libraries`);
}

export function listListenAlbums(libraryId, query = {}) {
  return api.get(`${LISTEN}/libraries/${seg(libraryId)}/albums${toQuery(query)}`);
}

export function listListenTracks(libraryId, query = {}) {
  return api.get(`${LISTEN}/libraries/${seg(libraryId)}/tracks${toQuery(query)}`);
}

export function listListenArtists(libraryId, query = {}) {
  return api.get(`${LISTEN}/libraries/${seg(libraryId)}/artists${toQuery(query)}`);
}

export function getListenGenres(libraryId) {
  return api.get(`${LISTEN}/libraries/${seg(libraryId)}/genres`);
}

export function getListenYears(libraryId) {
  return api.get(`${LISTEN}/libraries/${seg(libraryId)}/years`);
}

export function getListenAlbum(albumId) {
  return api.get(`${LISTEN}/albums/${seg(albumId)}`);
}

export function getListenArtist(artistId) {
  return api.get(`${LISTEN}/artists/${seg(artistId)}`);
}

export function getListenTrack(trackId) {
  return api.get(`${LISTEN}/tracks/${seg(trackId)}`);
}

export function getTrackLyrics(trackId) {
  return api.get(`${LISTEN}/tracks/${seg(trackId)}/lyrics`);
}

export function setTrackLike(trackId, liked) {
  return api.post(`${LISTEN}/tracks/${seg(trackId)}/like`, { liked: Boolean(liked) });
}

export function setAlbumLike(albumId, liked) {
  return api.post(`${LISTEN}/albums/${seg(albumId)}/like`, { liked: Boolean(liked) });
}

export function listListenLikes(query = {}) {
  return api.get(`${LISTEN}/likes${toQuery(query)}`);
}

export function listListenHistory(query = {}) {
  return api.get(`${LISTEN}/history${toQuery(query)}`);
}

/** Direct attachment download URL for an audio file row. */
export function downloadUrlForAudio(audioFileId) {
  if (!audioFileId) return null;
  return `${LISTEN}/stream/direct/${seg(audioFileId)}?download=1`;
}

/** Trigger a browser download for a same-origin attachment URL. */
export function triggerAudioDownload(audioFileId, filename = '') {
  const url = downloadUrlForAudio(audioFileId);
  if (!url || typeof document === 'undefined') return false;
  const link = document.createElement('a');
  link.href = url;
  link.setAttribute('download', filename || '');
  link.hidden = true;
  document.body.appendChild(link);
  link.click();
  link.remove();
  return true;
}

/** Format milliseconds into `m:ss` or `h:mm:ss` for tracks and albums. */
export function formatListenTime(ms) {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return '';
  return formatDuration(n / 1000);
}

/** `Artist · Album` line for compact track rows. */
export function trackSubtitle(track) {
  const artist = String(track && track.artist_name ? track.artist_name : '').trim() || 'Unknown Artist';
  const album = String(track && track.album_title ? track.album_title : '').trim();
  return album && album !== artist ? `${artist} · ${album}` : artist;
}

/** `2024 · 10 tracks · 42:10` line for an album. */
export function albumMetaLine(album) {
  if (!album) return '';
  const parts = [];
  if (album.year) parts.push(String(album.year));
  const count = Number(album.track_count || 0);
  parts.push(`${count} ${count === 1 ? 'track' : 'tracks'}`);
  const dur = formatListenTime(album.duration_ms);
  if (dur) parts.push(dur);
  return parts.join(' · ');
}

/** `3 albums · 24 tracks` line for an artist. */
export function artistMetaLine(artist) {
  if (!artist) return '';
  const albums = Number(artist.album_count || 0);
  const tracks = Number(artist.track_count || 0);
  return `${albums} ${albums === 1 ? 'album' : 'albums'} · ${tracks} ${tracks === 1 ? 'track' : 'tracks'}`;
}

/** `FLAC · 44.1 kHz · 16-bit · Lossless` summary for probed audio. */
export function audioSummary(audio) {
  if (!audio) return '';
  const container = String(audio.container || '').trim().toUpperCase();
  const codec = String(audio.codec || '').trim().toUpperCase();
  const parts = [];
  if (container) parts.push(container);
  if (codec && codec !== container) parts.push(codec);
  if (audio.sample_rate > 0) parts.push(`${(audio.sample_rate / 1000).toFixed(1)} kHz`);
  if (audio.bits_per_sample > 0) parts.push(`${audio.bits_per_sample}-bit`);
  if (audio.bit_rate > 0) parts.push(`${Math.round(audio.bit_rate / 1000)} kbps`);
  if (audio.is_lossless) parts.push('Lossless');
  return parts.join(' · ');
}

/** Replace the persistent queue with playable tracks and start playback. */
export function playListenQueue(tracks, startIndex = 0, { shuffle = false } = {}) {
  const playable = (Array.isArray(tracks) ? tracks : []).filter((track) => track && track.stream_url);
  if (!playable.length) return false;
  let items = playable;
  let index = Math.max(0, Math.min(playable.length - 1, startIndex));
  if (shuffle && playable.length > 1) {
    items = playable.slice();
    for (let i = items.length - 1; i > 0; i -= 1) {
      const j = Math.floor(Math.random() * (i + 1));
      [items[i], items[j]] = [items[j], items[i]];
    }
    index = 0;
  }
  ListenAudioEngine.setQueue(items, index, { autoplay: true });
  return true;
}
