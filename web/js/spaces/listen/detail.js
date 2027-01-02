// Vundabar Listen Space — Album, Artist and Track entry detail views.
// Every entry strictly follows the vertical flow:
//   <Cover> -> <Action buttons (Play, Shuffle, Favorite, Download, ...)>
//           -> <Description / Resumé> -> <Tracks / Albums>

import { api } from '../../core/api.js';
import {
  button,
  el,
  emptyState,
  errorState,
  linkButton,
  renderSkeleton,
  showSnackbar,
} from '../../core/components.js';
import { openIdentifyDialog } from '../../core/identify_dialog.js';
import { applyCoverPalette, clearCoverPalette } from '../../core/theme.js';
import { ListenAudioEngine } from '../../listen/audio_engine.js';
import {
  albumMetaLine,
  artistMetaLine,
  audioSummary,
  errorMessage,
  formatListenTime,
  getListenAlbum,
  getListenArtist,
  getListenTrack,
  getTrackLyrics,
  playListenQueue,
  setAlbumLike,
  setTrackLike,
  triggerAudioDownload,
} from './api_listen.js';
import { albumCard, listenCover, trackRow } from './cards.js';

function isAdminUser() {
  const session = api.session;
  return Boolean(session && session.account && session.account.role === 'admin');
}

function buildFactList(rows) {
  const valid = rows.filter((row) => row && row.value);
  if (!valid.length) return null;
  const dl = el('dl', { class: 'listen-facts' });
  for (const row of valid) {
    dl.appendChild(el('div', { class: 'listen-fact-row' }, el('dt', {}, row.label), el('dd', {}, row.value)));
  }
  return dl;
}

function buildResumeCard({ overview, chips = [], facts = [], lyricsControl = null }) {
  const hasOverview = Boolean(overview && String(overview).trim());
  const validChips = chips.filter(Boolean);
  const factList = buildFactList(facts);
  if (!hasOverview && !validChips.length && !factList && !lyricsControl) return null;
  const card = el('section', { class: 'listen-entry-resume', 'aria-label': 'Description and details' });
  if (hasOverview) card.appendChild(el('p', { class: 'listen-entry-overview' }, String(overview).trim()));
  if (validChips.length) {
    const chipRow = el('div', { class: 'listen-chips' });
    for (const label of validChips) chipRow.appendChild(el('span', { class: 'chip chip--static' }, label));
    card.appendChild(chipRow);
  }
  if (factList) card.appendChild(factList);
  if (lyricsControl) card.appendChild(lyricsControl);
  return card;
}

function createTrackList(tracks, { showNumber = false, showCover = false, onChanged } = {}) {
  const snap = ListenAudioEngine.getSnapshot();
  const list = el('div', { class: 'listen-track-list', role: 'list' });
  tracks.forEach((track, idx) => {
    const isCurrent = Boolean(snap.track && snap.track.id === track.id);
    list.appendChild(
      trackRow(track, {
        index: idx,
        showNumber,
        showCover,
        isCurrent,
        isPlaying: isCurrent && snap.isPlaying,
        onPlay: () => playListenQueue(tracks, idx),
        onToggleLike: async (item) => {
          const next = !item.liked;
          item.liked = next;
          onChanged?.();
          try {
            await setTrackLike(item.id, next);
          } catch (err) {
            item.liked = !next;
            showSnackbar(errorMessage(err), { variant: 'error' });
            onChanged?.();
          }
        },
      }),
    );
  });
  return list;
}

export async function mountAlbum(root, ctx = {}) {
  const albumId = ctx.params && ctx.params.id;
  const page = el('div', { class: 'page listen-page' }, renderSkeleton({ kind: 'detail', count: 6 }));
  root.appendChild(page);
  let disposed = false;
  let detail = null;
  let tracksHost = null;

  function refreshTracks() {
    if (!detail || !tracksHost) return;
    const tracks = Array.isArray(detail.tracks) ? detail.tracks : [];
    tracksHost.replaceChildren(
      el('h2', { class: 'listen-section-heading' }, `Tracks (${tracks.length})`),
      tracks.length
        ? createTrackList(tracks, { showNumber: true, showCover: false, onChanged: refreshTracks })
        : emptyState({ icon: 'listen', title: 'No tracks in this album', message: 'Scan the library to index audio tracks.' }),
    );
  }

  function render() {
    if (!detail || disposed) return;
    const album = detail.album;
    const tracks = Array.isArray(detail.tracks) ? detail.tracks : [];
    const firstPlayable = tracks.find((t) => t.audio_file_id);
    const hasPlayable = tracks.some((t) => t.stream_url);
    ctx.setTitle?.(album.title || 'Album');
    if (detail.palette) applyCoverPalette(page, detail.palette);

    const coverBlock = el(
      'header',
      { class: 'listen-entry-cover-block' },
      listenCover({ url: album.cover_url, alt: `Cover for ${album.title}`, title: album.title, variant: 'hero' }),
      el('h1', { class: 'listen-entry-title' }, album.title || 'Untitled Album'),
      el('p', { class: 'listen-entry-subtitle' }, [album.artist_name || 'Unknown Artist', albumMetaLine(album)].filter(Boolean).join(' · ')),
    );

    const actions = el('div', { class: 'listen-entry-actions' });
    actions.appendChild(
      button({
        label: 'Play',
        icon: 'play',
        variant: 'filled',
        disabled: !hasPlayable,
        onClick: () => playListenQueue(tracks, 0),
      }),
    );
    actions.appendChild(
      button({
        label: 'Shuffle',
        icon: 'shuffle',
        variant: 'tonal',
        disabled: !hasPlayable,
        onClick: () => playListenQueue(tracks, 0, { shuffle: true }),
      }),
    );
    actions.appendChild(
      button({
        label: detail.liked ? 'Favorited' : 'Favorite',
        icon: detail.liked ? 'heart-filled' : 'heart',
        variant: detail.liked ? 'filled' : 'tonal',
        onClick: async () => {
          const next = !detail.liked;
          detail.liked = next;
          render();
          try {
            await setAlbumLike(album.id, next);
          } catch (err) {
            detail.liked = !next;
            showSnackbar(errorMessage(err), { variant: 'error' });
            render();
          }
        },
      }),
    );
    if (firstPlayable) {
      actions.appendChild(
        button({
          label: 'Download',
          icon: 'download',
          variant: 'outlined',
          onClick: () => triggerAudioDownload(firstPlayable.audio_file_id, firstPlayable.title || album.title || ''),
        }),
      );
    }
    if (album.artist_id) {
      actions.appendChild(
        linkButton({
          href: `/listen/artist/${encodeURIComponent(String(album.artist_id))}`,
          label: 'Artist',
          icon: 'user',
          variant: 'outlined',
        }),
      );
    }
    if (isAdminUser()) {
      actions.appendChild(
        button({
          label: 'Identify',
          icon: 'edit',
          variant: 'text',
          onClick: () =>
            openIdentifyDialog({
              kind: 'listen_album',
              id: album.id,
              title: album.title || '',
              onApplied: () => void load(),
            }),
        }),
      );
    }

    const resume = buildResumeCard({
      overview: detail.overview,
      chips: Array.isArray(detail.genres) ? detail.genres : [],
      facts: [
        { label: 'Released', value: detail.release_date || (album.year ? String(album.year) : '') },
        { label: 'Type', value: detail.release_type || '' },
        { label: 'Label', value: detail.label || '' },
        { label: 'Catalog #', value: detail.catalog_number || '' },
      ],
    });

    tracksHost = el('section', { class: 'listen-section' });
    refreshTracks();

    const entry = el('article', { class: 'listen-entry' }, coverBlock, actions, resume, tracksHost);
    page.replaceChildren(entry);
  }

  async function load() {
    page.replaceChildren(renderSkeleton({ kind: 'detail', count: 6 }));
    try {
      detail = await getListenAlbum(albumId);
      if (disposed) return;
      render();
    } catch (err) {
      if (disposed) return;
      page.replaceChildren(
        errorState({ title: 'Could not load album', message: errorMessage(err), retry: () => void load() }),
      );
    }
  }

  const unsubscribe = ListenAudioEngine.subscribe(() => {
    if (!disposed && detail) refreshTracks();
  });

  await load();
  return () => {
    disposed = true;
    unsubscribe();
    clearCoverPalette(page);
  };
}

export async function mountArtist(root, ctx = {}) {
  const artistId = ctx.params && ctx.params.id;
  const page = el('div', { class: 'page listen-page' }, renderSkeleton({ kind: 'detail', count: 6 }));
  root.appendChild(page);
  let disposed = false;
  let detail = null;
  let tracksHost = null;

  function refreshTracks() {
    if (!detail || !tracksHost) return;
    const tracks = Array.isArray(detail.tracks) ? detail.tracks : [];
    tracksHost.replaceChildren();
    if (!tracks.length) return;
    tracksHost.append(
      el('h2', { class: 'listen-section-heading' }, `Songs (${tracks.length})`),
      createTrackList(tracks, { showNumber: false, showCover: true, onChanged: refreshTracks }),
    );
  }

  function render() {
    if (!detail || disposed) return;
    const artist = detail.artist;
    const albums = Array.isArray(detail.albums) ? detail.albums : [];
    const tracks = Array.isArray(detail.tracks) ? detail.tracks : [];
    const hasPlayable = tracks.some((t) => t.stream_url);
    ctx.setTitle?.(artist.name || 'Artist');
    if (detail.palette) applyCoverPalette(page, detail.palette);

    const coverBlock = el(
      'header',
      { class: 'listen-entry-cover-block' },
      listenCover({
        url: artist.cover_url,
        alt: `Artwork for ${artist.name}`,
        title: artist.name,
        shape: 'circle',
        variant: 'hero',
      }),
      el('h1', { class: 'listen-entry-title' }, artist.name || 'Unknown Artist'),
      el('p', { class: 'listen-entry-subtitle' }, [detail.disambiguation, artistMetaLine(artist)].filter(Boolean).join(' · ')),
    );

    const actions = el('div', { class: 'listen-entry-actions' });
    actions.appendChild(
      button({ label: 'Play', icon: 'play', variant: 'filled', disabled: !hasPlayable, onClick: () => playListenQueue(tracks, 0) }),
    );
    actions.appendChild(
      button({ label: 'Shuffle', icon: 'shuffle', variant: 'tonal', disabled: !hasPlayable, onClick: () => playListenQueue(tracks, 0, { shuffle: true }) }),
    );
    if (isAdminUser()) {
      actions.appendChild(
        button({
          label: 'Identify',
          icon: 'edit',
          variant: 'text',
          onClick: () =>
            openIdentifyDialog({
              kind: 'listen_artist',
              id: artist.id,
              title: artist.name || '',
              onApplied: () => void load(),
            }),
        }),
      );
    }

    const resume = buildResumeCard({
      overview: detail.bio,
      chips: Array.isArray(detail.genres) ? detail.genres : [],
    });

    const albumsSection = albums.length
      ? el(
          'section',
          { class: 'listen-section' },
          el('h2', { class: 'listen-section-heading' }, `Albums (${albums.length})`),
          el('div', { class: 'listen-grid' }, ...albums.map((album) => albumCard(album))),
        )
      : null;

    tracksHost = el('section', { class: 'listen-section' });
    refreshTracks();

    const entry = el('article', { class: 'listen-entry' }, coverBlock, actions, resume, albumsSection, tracksHost);
    page.replaceChildren(entry);
  }

  async function load() {
    page.replaceChildren(renderSkeleton({ kind: 'detail', count: 6 }));
    try {
      detail = await getListenArtist(artistId);
      if (disposed) return;
      render();
    } catch (err) {
      if (disposed) return;
      page.replaceChildren(
        errorState({ title: 'Could not load artist', message: errorMessage(err), retry: () => void load() }),
      );
    }
  }

  const unsubscribe = ListenAudioEngine.subscribe(() => {
    if (!disposed && detail) refreshTracks();
  });

  await load();
  return () => {
    disposed = true;
    unsubscribe();
    clearCoverPalette(page);
  };
}

export async function mountTrack(root, ctx = {}) {
  const trackId = ctx.params && ctx.params.id;
  const page = el('div', { class: 'page listen-page' }, renderSkeleton({ kind: 'detail', count: 6 }));
  root.appendChild(page);
  let disposed = false;
  let detail = null;
  let lyricsState = { loaded: false, loading: false, text: '', error: '' };

  function render() {
    if (!detail || disposed) return;
    const track = detail.track;
    const audio = detail.audio;
    ctx.setTitle?.(track.title || 'Track');
    if (detail.palette) applyCoverPalette(page, detail.palette);

    const coverBlock = el(
      'header',
      { class: 'listen-entry-cover-block' },
      listenCover({ url: track.cover_url, alt: `Cover for ${track.title}`, title: track.title, variant: 'hero' }),
      el('h1', { class: 'listen-entry-title' }, track.title || 'Untitled'),
      el('p', { class: 'listen-entry-subtitle' }, [track.artist_name || 'Unknown Artist', track.album_title].filter(Boolean).join(' · ')),
    );

    const actions = el('div', { class: 'listen-entry-actions' });
    actions.appendChild(
      button({
        label: 'Play',
        icon: 'play',
        variant: 'filled',
        disabled: !track.stream_url,
        onClick: () => playListenQueue([track], 0),
      }),
    );
    actions.appendChild(
      button({
        label: track.liked ? 'Favorited' : 'Favorite',
        icon: track.liked ? 'heart-filled' : 'heart',
        variant: track.liked ? 'filled' : 'tonal',
        onClick: async () => {
          const next = !track.liked;
          track.liked = next;
          render();
          try {
            await setTrackLike(track.id, next);
          } catch (err) {
            track.liked = !next;
            showSnackbar(errorMessage(err), { variant: 'error' });
            render();
          }
        },
      }),
    );
    const dlId = (audio && audio.id) || track.audio_file_id;
    if (dlId) {
      actions.appendChild(
        button({
          label: 'Download',
          icon: 'download',
          variant: 'outlined',
          onClick: () => triggerAudioDownload(dlId, track.title || ''),
        }),
      );
    }
    if (track.album_id) {
      actions.appendChild(
        linkButton({
          href: `/listen/album/${encodeURIComponent(String(track.album_id))}`,
          label: 'Album',
          icon: 'listen',
          variant: 'outlined',
        }),
      );
    }
    if (track.artist_id) {
      actions.appendChild(
        linkButton({
          href: `/listen/artist/${encodeURIComponent(String(track.artist_id))}`,
          label: 'Artist',
          icon: 'user',
          variant: 'outlined',
        }),
      );
    }

    const lyricsWrap = el('div', { class: 'listen-section' });
    if (!lyricsState.loaded) {
      lyricsWrap.appendChild(
        button({
          label: lyricsState.loading ? 'Loading lyrics…' : 'Load lyrics',
          variant: 'tonal',
          disabled: lyricsState.loading,
          onClick: async () => {
            lyricsState = { ...lyricsState, loading: true, error: '' };
            render();
            try {
              const res = await getTrackLyrics(track.id);
              const text = (res && (res.plain_lyrics || res.synced_lyrics)) || '';
              lyricsState = { loaded: true, loading: false, text, error: text ? '' : 'No lyrics found.' };
            } catch (err) {
              lyricsState = { loaded: true, loading: false, text: '', error: errorMessage(err) };
            }
            if (!disposed) render();
          },
        }),
      );
    } else if (lyricsState.text) {
      lyricsWrap.append(
        el('h2', { class: 'listen-section-heading' }, 'Lyrics'),
        el('pre', { class: 'listen-lyrics-body' }, lyricsState.text),
      );
    } else {
      lyricsWrap.appendChild(el('p', { class: 'listen-entry-subtitle' }, lyricsState.error || 'No lyrics found.'));
    }

    const resume = buildResumeCard({
      overview: detail.overview,
      chips: Array.isArray(detail.genres) ? detail.genres : [],
      facts: [
        { label: 'Duration', value: formatListenTime(track.duration_ms) },
        { label: 'Audio', value: audioSummary(audio) },
        { label: 'Album artist', value: detail.album_artist_name && detail.album_artist_name !== track.artist_name ? detail.album_artist_name : '' },
        { label: 'Plays', value: `${detail.play_count || 0}` },
      ],
      lyricsControl: lyricsWrap,
    });

    page.replaceChildren(el('article', { class: 'listen-entry' }, coverBlock, actions, resume));
  }

  async function load() {
    page.replaceChildren(renderSkeleton({ kind: 'detail', count: 6 }));
    try {
      detail = await getListenTrack(trackId);
      if (disposed) return;
      render();
    } catch (err) {
      if (disposed) return;
      page.replaceChildren(
        errorState({ title: 'Could not load track', message: errorMessage(err), retry: () => void load() }),
      );
    }
  }

  await load();
  return () => {
    disposed = true;
    clearCoverPalette(page);
  };
}
