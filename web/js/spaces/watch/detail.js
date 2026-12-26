// Vundabar Web Shell — Watch item detail (`/watch/item/:id`).
//
// Renders the detail hero with a scoped cover-derived HCT palette
// (`applyCoverPalette(#watch-hero, detail.palette)`; cleared on dispose):
//   backdrop strip (or tonal gradient) → opaque `.watch-hero-panel` holding the
//   poster/monogram, `<h1>` title, meta row (kind, series/season context,
//   SxxEyy, year, duration, rating, studios, genres, tags), overview, stream
//   badges (video codec/resolution, audio codecs, subtitle count) and actions:
//   `#watch-play` (Play / Resume · time / Play again → `/watch/play/:id`),
//   `#watch-played` (mark played/unplayed, optimistic), `#watch-favorite`
//   (heart toggle, optimistic, aria-pressed), `#watch-collection` (dialog with
//   the user's Watch collections: checkboxes add/remove + inline "New
//   collection" create-and-add). Collection chips link to `/watch/collections/:id`.
// For episodes the hero links to `/watch/series/:series_id` and shows a Next
// Episode card (`#watch-next-episode`) when `next_episode` is present.
// Films show their chapter list; all async paths have loading skeleton,
// empty/not-playable handling, and an error state with Retry (404/403 aware).

import {
  button,
  chip,
  clearChildren,
  el,
  emptyState,
  errorState,
  formatDuration,
  icon,
  openDialog,
  renderSkeleton,
  showSnackbar,
  splitLinkButton,
} from '../../core/components.js';
import { openIdentifyDialog } from '../../core/identify_dialog.js';
import { clearCoverPalette, applyCoverPalette } from '../../core/theme.js';
import {
  addToCollection,
  createCollection,
  getItem,
  listCollections,
  removeFromCollection,
  setFavorite,
  setPlayed,
} from './api_watch.js';
import { initials, episodeLabel, toggleFavorite, watchCard } from './home.js';

function fmt(ms) {
  const value = Number(ms);
  return formatDuration(Number.isFinite(value) && value > 0 ? value : 0);
}

function itemCountLabel(count) {
  const n = Math.max(0, Number(count) || 0);
  return `${n} ${n === 1 ? 'item' : 'items'}`;
}

function streamBadges(streams) {
  const list = Array.isArray(streams) ? streams : [];
  const badges = [];
  const video = list.find((stream) => stream && stream.kind === 'video');
  if (video) {
    const parts = ['Video', String(video.codec || '').toUpperCase()];
    if (video.width && video.height) parts.push(`${video.width}×${video.height}`);
    if (video.hdr_format) parts.push(String(video.hdr_format).toUpperCase());
    badges.push({ icon: 'watch', text: parts.filter(Boolean).join(' · ') });
  }
  const audio = list.filter((stream) => stream && stream.kind === 'audio');
  if (audio.length) {
    const codecs = [...new Set(audio.map((stream) => String(stream.codec || '').toUpperCase()).filter(Boolean))];
    const channels = audio[0].channels ? (Number(audio[0].channels) === 2 ? 'Stereo' : Number(audio[0].channels) === 6 ? '5.1' : `${audio[0].channels} ch`) : '';
    badges.push({ icon: 'volume', text: ['Audio', codecs.join('/'), channels, audio.length > 1 ? `${audio.length} tracks` : ''].filter(Boolean).join(' · ') });
  }
  const subtitles = list.filter((stream) => stream && stream.kind === 'subtitle');
  if (subtitles.length) {
    const langs = [...new Set(subtitles.map((stream) => String(stream.language || '').toUpperCase()).filter(Boolean))];
    badges.push({ icon: 'subtitles', text: ['Subtitles', `${subtitles.length} track${subtitles.length === 1 ? '' : 's'}`, langs.join('/')].filter(Boolean).join(' · ') });
  }
  return badges;
}

function itemKindText(kind) {
  if (kind === 'film') return 'Film';
  if (kind === 'episode') return 'Episode';
  if (kind === 'extra') return 'Extra';
  return 'Title';
}

function detailErrorMessage(error) {
  const status = Number(error && error.status) || 0;
  if (status === 404) return 'This title does not exist or may have been removed from your library.';
  if (status === 403) return 'Your account does not have access to this title.';
  if (status === 401) return 'Your session expired. Sign in again to continue.';
  return error && error.message ? String(error.message) : 'We could not load this title. Check your connection and try again.';
}

/**
 * Mount the Watch item detail view.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context (`ctx.params.id` = item id)
 */
export async function mount(root, ctx = {}) {
  const itemId = Number(ctx.params && ctx.params.id);
  const validId = Number.isInteger(itemId) && itemId > 0;
  const page = el('div', { class: 'page watch-detail-page', id: 'watch-detail' });
  root.append(page);

  let disposed = false;
  let detail = null;
  let heroEl = null;
  let local = { watched: false, favorite: false, progress: null, collections: [] };
  let busy = { played: false, favorite: false };
  let collectionDialog = null;
  let playLink = null;
  let playedBtn = null;
  let favoriteBtn = null;
  let collectionBtn = null;
  let collectionsRow = null;
  let title = '';

  function cleanup() {
    if (disposed) return;
    disposed = true;
    if (collectionDialog) {
      try {
        collectionDialog.close();
      } catch {
        /* ignore */
      }
      collectionDialog = null;
    }
    if (heroEl) {
      clearCoverPalette(heroEl);
      heroEl = null;
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  // --- Loading / error -----------------------------------------------------------

  function renderLoading() {
    clearChildren(page);
    heroEl = null;
    page.append(
      el(
        'div',
        { class: 'watch-detail-loading', 'aria-busy': 'true' },
        el('h1', { class: 'page-title' }, 'Loading title…'),
        renderSkeleton({ kind: 'detail' }),
      ),
    );
  }

  function renderError(error) {
    clearChildren(page);
    heroEl = null;
    const status = Number(error && error.status) || 0;
    const heading = status === 404 || !validId ? 'Title not found' : status === 403 ? 'Access denied' : 'Could not load this title';
    const message = !validId
      ? 'This title link is not valid. Open your library to pick a film or episode.'
      : detailErrorMessage(error);
    ctx.setTitle?.(heading);
    page.append(
      el(
        'header',
        { class: 'page-header' },
        el(
          'div',
          { class: 'page-header-main' },
          el('p', { class: 'watch-eyebrow' }, el('a', { class: 'watch-breadcrumb-link', href: '/watch/home' }, 'Watch')),
          el('h1', { class: 'page-title' }, heading),
        ),
        el(
          'div',
          { class: 'page-actions' },
          el('a', { class: 'btn btn--tonal', href: '/watch/libraries' }, icon('library', { size: 18 }), el('span', {}, 'Browse libraries')),
        ),
      ),
      errorState({
        title: heading,
        message,
        retry: () => {
          if (!validId && typeof ctx.rerender === 'function') {
            ctx.rerender();
            return;
          }
          void load();
        },
      }),
    );
  }

  // --- Actions (updated in place; the hero is never rebuilt) -----------------------

  function playCta() {
    const pos = local.progress && Number(local.progress.position_ms) > 0 ? Number(local.progress.position_ms) : 0;
    if (local.watched) return 'Play again';
    if (pos > 0) return `Resume · ${fmt(pos)}`;
    return 'Play';
  }

  function refreshActions() {
    if (!playLink) return;
    playLink.replaceChildren(
      icon('play', { size: 20 }),
      el('span', {}, playCta()),
      el('span', { class: 'visually-hidden' }, ` ${title}`),
    );
    if (playedBtn) {
      playedBtn.replaceChildren(icon(local.watched ? 'refresh' : 'check', { size: 20 }), el('span', {}, local.watched ? 'Mark unplayed' : 'Mark played'));
      playedBtn.setAttribute('aria-pressed', local.watched ? 'true' : 'false');
      playedBtn.setAttribute('aria-label', local.watched ? `Mark ${title} as unplayed` : `Mark ${title} as played`);
      if (busy.played) playedBtn.setAttribute('aria-busy', 'true');
      else playedBtn.removeAttribute('aria-busy');
    }
    if (favoriteBtn) {
      favoriteBtn.replaceChildren(
        icon(local.favorite ? 'heart-filled' : 'heart', { size: 20 }),
        el('span', {}, local.favorite ? 'Favorited' : 'Favorite'),
      );
      favoriteBtn.setAttribute('aria-pressed', local.favorite ? 'true' : 'false');
      favoriteBtn.setAttribute('aria-label', local.favorite ? `Remove ${title} from favorites` : `Add ${title} to favorites`);
      if (busy.favorite) favoriteBtn.setAttribute('aria-busy', 'true');
      else favoriteBtn.removeAttribute('aria-busy');
    }
    if (collectionBtn) {
      const n = local.collections.length;
      collectionBtn.replaceChildren(
        icon('collections', { size: 20 }),
        el('span', {}, n > 0 ? `Collections (${n})` : 'Add to collection'),
      );
    }
  }

  function refreshCollections() {
    if (!collectionsRow) return;
    clearChildren(collectionsRow);
    collectionsRow.hidden = local.collections.length === 0;
    if (!local.collections.length) return;
    collectionsRow.append(el('span', { class: 'watch-collections-label muted' }, local.collections.length === 1 ? 'In collection' : 'In collections'));
    for (const collection of local.collections) {
      collectionsRow.append(chip({ label: collection.name, href: `/watch/collections/${collection.id}`, icon: 'collections' }));
    }
  }

  async function setPlayedState(nextWatched) {
    if (busy.played || !detail) return;
    busy.played = true;
    const previous = { progress: local.progress, watched: local.watched };
    local.watched = !!nextWatched;
    local.progress = {
      position_ms: local.watched ? Number(detail.item.duration_ms) || 0 : 0,
      duration_ms: Number((local.progress && local.progress.duration_ms) || detail.item.duration_ms) || 0,
      watched: local.watched,
    };
    refreshActions();
    try {
      const result = await setPlayed(itemId, local.watched);
      if (result && typeof result === 'object' && 'watched' in result) {
        local.progress = result;
        local.watched = !!result.watched;
        if (detail && detail.item) detail.item.progress = result;
      }
      showSnackbar(local.watched ? 'Marked as watched.' : 'Watch progress cleared.', { variant: 'success' });
    } catch {
      local.progress = previous.progress;
      local.watched = previous.watched;
      showSnackbar('Could not update watched status. Please try again.', { variant: 'error' });
    } finally {
      busy.played = false;
      refreshActions();
    }
  }

  function onTogglePlayed() {
    void setPlayedState(!local.watched);
  }

  async function onToggleFavorite() {
    if (busy.favorite || !detail) return;
    busy.favorite = true;
    const previous = local.favorite;
    const next = !previous;
    local.favorite = next;
    refreshActions();
    try {
      await setFavorite(itemId, next);
      if (detail && detail.item) detail.item.favorite = next;
    } catch {
      local.favorite = previous;
      showSnackbar('Could not update favorite. Please try again.', { variant: 'error' });
    } finally {
      busy.favorite = false;
      refreshActions();
    }
  }

  // --- Add-to-collection dialog ------------------------------------------------------

  function openCollectionDialog() {
    if (collectionDialog) return;
    let closed = false;
    let collections = [];
    let members = new Set(local.collections.map((collection) => Number(collection.id)));
    let loading = true;
    let loadError = '';
    let creating = false;
    const toggling = new Set();

    const errorEl = el('p', { id: 'watch-collection-error', class: 'field-error watch-collection-error', role: 'alert' });
    errorEl.hidden = true;
    const body = el('div', { class: 'watch-collection-dialog', id: 'watch-collection-dialog-body' });

    const showError = (message) => {
      errorEl.textContent = message || '';
      errorEl.hidden = !message;
    };

    function syncMembersToHero() {
      local.collections = collections
        .filter((collection) => members.has(Number(collection.id)))
        .map((collection) => ({ id: collection.id, name: collection.name }));
      refreshCollections();
      refreshActions();
    }

    async function loadCollections() {
      loading = true;
      loadError = '';
      renderBody();
      try {
        const rows = await listCollections('watch');
        if (closed) return;
        collections = Array.isArray(rows) ? rows : [];
        loading = false;
        renderBody();
      } catch {
        if (closed) return;
        loading = false;
        loadError = 'Could not load your collections. Please try again.';
        renderBody();
      }
    }

    async function toggleCollection(collection, checkbox) {
      const id = Number(collection.id);
      if (toggling.has(id)) return;
      const next = !!checkbox.checked;
      toggling.add(id);
      checkbox.disabled = true;
      showError('');
      try {
        if (next) await addToCollection(id, itemId, 'watch');
        else await removeFromCollection(id, itemId);
        if (next) members.add(id);
        else members.delete(id);
        if (!next) {
          // Keep the title's collection refs in sync even if the server list is stale.
          members.delete(id);
        }
        const before = Number(collection.entry_count) || 0;
        collection.entry_count = Math.max(0, before + (next ? 1 : -1));
        syncMembersToHero();
        const countEl = body.querySelector(`[data-collection-count="${id}"]`);
        if (countEl) countEl.textContent = itemCountLabel(collection.entry_count);
      } catch {
        checkbox.checked = !next;
        showError(next ? 'Could not add this title to the collection. Please try again.' : 'Could not remove this title from the collection. Please try again.');
      } finally {
        toggling.delete(id);
        if (checkbox.isConnected) checkbox.disabled = false;
      }
    }

    async function createAndAdd(form) {
      if (creating) return;
      const input = form.querySelector('#watch-new-collection-name');
      const submit = form.querySelector('#watch-new-collection-submit');
      const raw = input ? String(input.value || '') : '';
      const name = raw.trim();
      showError('');
      if (!name) {
        showError('Enter a collection name.');
        if (input) input.focus();
        return;
      }
      if (name.length > 64) {
        showError('Collection names can be at most 64 characters.');
        if (input) input.focus();
        return;
      }
      creating = true;
      if (submit) {
        submit.disabled = true;
        submit.setAttribute('aria-busy', 'true');
      }
      try {
        const created = await createCollection(name, 'watch');
        if (closed) return;
        if (!created || created.id === undefined || created.id === null) throw new Error('Invalid response');
        const entry = {
          id: created.id,
          name: created.name || name,
          space: created.space || 'watch',
          entry_count: Number(created.entry_count) || 0,
          created_at: created.created_at || 0,
          updated_at: created.updated_at || 0,
        };
        collections.push(entry);
        let added = true;
        try {
          await addToCollection(entry.id, itemId, 'watch');
          members.add(Number(entry.id));
          entry.entry_count = Math.max(1, Number(entry.entry_count) || 0);
        } catch {
          added = false;
        }
        if (closed) return;
        syncMembersToHero();
        renderBody();
        if (!added) showError('Collection created, but this title could not be added. Tick it above to try again.');
        else {
          const checkbox = body.querySelector(`[data-collection-id="${entry.id}"]`);
          if (checkbox && typeof checkbox.focus === 'function') checkbox.focus({ preventScroll: true });
        }
      } catch (error) {
        if (closed) return;
        showError(error && Number(error.status) === 409 ? 'A collection with that name already exists.' : 'Could not create the collection. Please try again.');
        if (submit && submit.isConnected) {
          submit.disabled = false;
          submit.removeAttribute('aria-busy');
        }
      } finally {
        creating = false;
        if (submit && submit.isConnected) {
          submit.disabled = false;
          submit.removeAttribute('aria-busy');
        }
      }
    }

    function renderBody() {
      if (closed) return;
      clearChildren(body);
      const heading = el('p', { class: 'watch-collection-intro muted' }, `Choose collections for “${title}”. Changes save immediately.`);
      body.append(heading);
      if (loading) {
        body.append(el('div', { class: 'watch-collection-loading', role: 'status', 'aria-busy': 'true' }, el('span', { class: 'spinner', 'aria-hidden': 'true' }), el('span', {}, 'Loading your collections…')));
      } else if (loadError) {
        body.append(
          el(
            'div',
            { class: 'watch-collection-load-error', role: 'alert' },
            el('p', {}, loadError),
            button({ id: 'watch-collections-retry', label: 'Retry', variant: 'tonal', icon: 'refresh', onClick: () => { void loadCollections(); } }),
          ),
        );
      } else if (!collections.length) {
        body.append(el('p', { class: 'watch-collection-empty muted' }, 'No Watch collections yet. Create one below to start curating.'));
      } else {
        const list = el('fieldset', { class: 'watch-collection-list', id: 'watch-collection-list' });
        list.append(el('legend', { class: 'visually-hidden' }, 'Your Watch collections'));
        for (const collection of collections) {
          const id = Number(collection.id);
          const checkbox = el('input', {
            type: 'checkbox',
            id: `watch-collection-check-${id}`,
            class: 'watch-collection-check',
            checked: members.has(id),
            disabled: toggling.has(id),
            onChange: () => {
              void toggleCollection(collection, checkbox);
            },
          });
          checkbox.dataset.collectionId = String(id);
          if (members.has(id)) checkbox.checked = true;
          list.append(
            el(
              'label',
              { class: 'watch-collection-option', htmlFor: `watch-collection-check-${id}` },
              checkbox,
              el('span', { class: 'watch-collection-option-name' }, collection.name || 'Collection'),
              el('span', { class: 'watch-collection-option-count muted', 'data-collection-count': String(id) }, itemCountLabel(collection.entry_count)),
            ),
          );
        }
        body.append(list);
      }
      // Inline "New collection" create-and-add (kept when the list failed too).
      const form = el(
        'form',
        { class: 'watch-new-collection-form', id: 'watch-new-collection-form', novalidate: true },
        el('label', { class: 'watch-new-collection-label', htmlFor: 'watch-new-collection-name' }, 'New collection'),
        el(
          'div',
          { class: 'watch-new-collection-row' },
          el('input', {
            id: 'watch-new-collection-name',
            class: 'watch-new-collection-input',
            type: 'text',
            name: 'name',
            maxlength: '64',
            placeholder: 'e.g. Friday night films',
            autocomplete: 'off',
          }),
          el('button', { id: 'watch-new-collection-submit', type: 'submit', class: 'btn btn--tonal' }, icon('plus', { size: 18 }), el('span', {}, 'Create & add')),
        ),
      );
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        void createAndAdd(form);
      });
      body.append(form, errorEl);
    }

    const dialogApi = openDialog({
      id: 'watch-collection-dialog',
      title: 'Add to collection',
      size: 'medium',
      body,
      actions: [
        {
          id: 'watch-collection-done',
          label: 'Done',
          variant: 'text',
          onClick: (api) => {
            if (api && typeof api.close === 'function') api.close();
          },
        },
      ],
      onClose: () => {
        closed = true;
        collectionDialog = null;
      },
    });
    const dialogEl = dialogApi && dialogApi.dialog ? dialogApi.dialog : null;
    if (dialogEl && !dialogEl.id) dialogEl.id = 'watch-collection-dialog';
    collectionDialog = dialogApi;
    renderBody();
    void loadCollections();
  }

  // --- Detail hero ----------------------------------------------------------------------

  function buildHero() {
    const item = detail.item || {};
    title = item.title || 'Untitled';
    const overview = detail.overview || item.overview || '';
    const isEpisode = item.kind === 'episode';
    const series = detail.series || null;
    const season = detail.season || null;
    const hero = el('section', { id: 'watch-hero', class: 'hero watch-hero hero-palette', 'aria-labelledby': 'watch-title' });

    const backdrop = el('div', { class: 'watch-hero-backdrop', 'aria-hidden': 'true' });
    if (item.backdrop_url) {
      backdrop.append(el('img', { class: 'watch-hero-backdrop-img', src: item.backdrop_url, alt: '', decoding: 'async' }));
    } else {
      backdrop.classList.add('watch-hero-backdrop--tonal');
    }
    // Text never sits on the backdrop image: the panel below it is opaque.
    backdrop.append(el('div', { class: 'watch-hero-backdrop-scrim', 'aria-hidden': 'true' }));

    const poster = el('div', { class: 'watch-hero-poster', 'aria-hidden': 'true' });
    if (item.poster_url) {
      poster.append(el('img', { class: 'watch-hero-poster-img', src: item.poster_url, alt: '', decoding: 'async' }));
    } else {
      poster.classList.add('watch-hero-poster--fallback');
      poster.append(el('span', { class: 'watch-hero-monogram' }, initials(title)));
    }

    // Meta row: kind, series/season context, SxxEyy, year, duration, rating,
    // studios, genres, tags.
    const meta = el('div', { class: 'meta-row watch-meta' });
    meta.append(el('span', { class: 'badge badge--neutral watch-kind-badge' }, itemKindText(item.kind)));
    if (isEpisode && series && series.id) {
      meta.append(el('a', { class: 'watch-meta-link', href: `/watch/series/${series.id}` }, series.title || item.subtitle || 'Series'));
    } else if (isEpisode && item.subtitle) {
      meta.append(el('span', { class: 'watch-meta-text' }, item.subtitle));
    }
    if (season && season.title) meta.append(el('span', { class: 'watch-meta-text' }, season.title));
    const tag = episodeLabel(item);
    if (tag) meta.append(el('span', { class: 'watch-meta-text watch-episode-code' }, tag));
    if (item.year) meta.append(el('span', { class: 'watch-meta-text' }, String(item.year)));
    if (Number(item.duration_ms) > 0) meta.append(el('span', { class: 'watch-meta-text' }, fmt(item.duration_ms)));
    if (detail.rating !== null && detail.rating !== undefined && Number.isFinite(Number(detail.rating))) {
      meta.append(el('span', { class: 'watch-meta-text watch-rating' }, `★ ${Number(detail.rating).toFixed(1)}`));
    }
    for (const studio of Array.isArray(detail.studios) ? detail.studios : []) {
      meta.append(el('span', { class: 'watch-meta-studio' }, `Studio: ${studio}`));
    }
    for (const genre of Array.isArray(detail.genres) ? detail.genres : []) {
      meta.append(el('span', { class: 'watch-tag' }, String(genre)));
    }
    for (const tagValue of Array.isArray(detail.tags) ? detail.tags : []) {
      meta.append(el('span', { class: 'watch-tag watch-tag--tag' }, `#${String(tagValue)}`));
    }

    const body = el(
      'div',
      { class: 'watch-hero-body hero-body' },
      el('p', { class: 'watch-eyebrow' }, el('a', { class: 'watch-breadcrumb-link', href: '/watch/libraries' }, 'Libraries'), el('span', { 'aria-hidden': 'true' }, ' / '), el('span', {}, isEpisode ? 'Episode' : 'Film')),
      el('h1', { class: 'hero-title watch-hero-title', id: 'watch-title' }, title),
      meta,
    );
    if (overview) body.append(el('p', { class: 'hero-overview watch-overview' }, overview));

    const badges = streamBadges(detail.streams);
    if (detail.media_file && detail.media_file.container) {
      badges.unshift({ icon: 'film', text: String(detail.media_file.container).toUpperCase() });
    }
    if (badges.length) {
      body.append(
        el(
          'div',
          { class: 'watch-stream-badges', role: 'list', 'aria-label': 'Media streams' },
          ...badges.map((entry) =>
            el('span', { class: 'watch-stream-badge', role: 'listitem' }, icon(entry.icon, { size: 16 }), el('span', {}, entry.text)),
          ),
        ),
      );
    }

    // Actions
    const playSplit = splitLinkButton({
      href: `/watch/play/${itemId}`,
      label: playCta(),
      icon: 'play',
      variant: 'filled',
      id: 'watch-play',
      className: 'watch-cta',
      menuLabel: 'Watch & metadata actions',
      menuItems: () => [
        { label: 'Mark as Watched', icon: 'check', onSelect: () => { void setPlayedState(true); } },
        { label: local.watched ? 'Mark as Unwatched' : 'Reset Progress', icon: 'refresh', onSelect: () => { void setPlayedState(false); } },
        { separator: true },
        {
          label: 'Review / match metadata',
          icon: 'search',
          onSelect: () => openIdentifyDialog({ kind: 'watch_item', id: itemId, title, onApplied: () => load() }),
        },
        {
          label: 'Manual identify / lock…',
          icon: 'edit',
          onSelect: () => openIdentifyDialog({ kind: 'watch_item', id: itemId, title, onApplied: () => load() }),
        },
      ],
    });
    playLink = playSplit.mainLink;
    playedBtn = el('button', { id: 'watch-played', type: 'button', class: 'btn btn--tonal watch-action-btn', onClick: () => onTogglePlayed() });
    favoriteBtn = el('button', { id: 'watch-favorite', type: 'button', class: 'btn btn--outlined watch-action-btn', onClick: () => onToggleFavorite() });
    collectionBtn = el('button', { id: 'watch-collection', type: 'button', class: 'btn btn--outlined watch-action-btn', onClick: () => openCollectionDialog() });
    collectionBtn.setAttribute('aria-haspopup', 'dialog');
    collectionsRow = el('div', { class: 'watch-collections-row', id: 'watch-collections-row' });
    refreshActions();
    refreshCollections();
    body.append(
      el('div', { class: 'detail-actions watch-hero-actions' }, playSplit, playedBtn, favoriteBtn, collectionBtn),
      collectionsRow,
    );

    hero.append(backdrop, el('div', { class: 'watch-hero-panel' }, poster, body));
    return hero;
  }

  function buildNextEpisode() {
    const next = detail.next_episode;
    if (!next) return null;
    const card = watchCard(next, {
      href: `/watch/play/${next.id}`,
      badge: 'Next episode',
      onFavorite: (isFavorite, event) => toggleFavorite(next, isFavorite, event),
    });
    const row = el(
      'div',
      { class: 'watch-next-row' },
      card,
      el(
        'div',
        { class: 'watch-next-copy' },
        el('h2', { class: 'section-title' }, 'Next episode'),
        el('p', { class: 'muted' }, next.subtitle ? `${next.subtitle} · ${episodeLabel(next) || 'Next'}` : episodeLabel(next) || 'Continue the series'),
        el('a', { id: 'watch-next-episode', class: 'btn btn--filled', href: `/watch/play/${next.id}` }, icon('next', { size: 18 }), el('span', {}, 'Play next episode')),
        detail.series && detail.series.id
          ? el('a', { class: 'btn btn--text', href: `/watch/series/${detail.series.id}` }, icon('tv', { size: 18 }), el('span', {}, 'View series'))
          : null,
      ),
    );
    return el('section', { class: 'section watch-next-section', 'aria-label': 'Next episode' }, row);
  }

  function buildChapters() {
    const chapters = Array.isArray(detail.chapters) ? detail.chapters : [];
    if (!chapters.length || (detail.item && detail.item.kind !== 'film')) return null;
    const list = el('ol', { class: 'watch-chapter-list' });
    chapters.forEach((chapter, index) => {
      const start = Number(chapter.start_ms) || 0;
      const end = chapter.end_ms !== null && chapter.end_ms !== undefined ? Number(chapter.end_ms) : null;
      list.append(
        el(
          'li',
          { class: 'watch-chapter-row' },
          el('span', { class: 'watch-chapter-index muted' }, String(index + 1).padStart(2, '0')),
          el('span', { class: 'watch-chapter-name' }, chapter.title || `Chapter ${index + 1}`),
          el('span', { class: 'watch-chapter-time muted' }, end !== null ? `${fmt(start)} – ${fmt(end)}` : fmt(start)),
        ),
      );
    });
    return el(
      'section',
      { class: 'section watch-chapters', 'aria-labelledby': 'watch-chapters-title' },
      el('h2', { class: 'section-title', id: 'watch-chapters-title' }, 'Chapters'),
      list,
    );
  }

  function renderDetail() {
    clearChildren(page);
    if (heroEl) {
      clearCoverPalette(heroEl);
      heroEl = null;
    }
    const item = detail.item || {};
    title = item.title || 'Untitled';
    local = {
      watched: !!(item.progress && item.progress.watched),
      favorite: !!item.favorite,
      progress: item.progress || null,
      collections: Array.isArray(detail.collections) ? [...detail.collections] : [],
    };
    playLink = null;
    playedBtn = null;
    favoriteBtn = null;
    collectionBtn = null;
    collectionsRow = null;
    ctx.setTitle?.(title);

    const hero = buildHero();
    heroEl = hero;
    page.append(hero);
    // Cover palette scoped to the hero boundary only (cleared on dispose).
    if (detail.palette) applyCoverPalette(hero, detail.palette);

    if (!detail.playable || !detail.media_file) {
      page.append(
        el(
          'div',
          { class: 'watch-not-playable' },
          emptyState({
            icon: 'warning',
            title: 'Not playable yet',
            message: 'No playable media file is attached to this title. It may still be processing or the video file may be missing.',
            ...(detail.series && detail.series.id
              ? { actionLabel: 'View series', onAction: () => ctx.navigate?.(`/watch/series/${detail.series.id}`) }
              : {}),
          }),
        ),
      );
      return;
    }

    const nextSection = buildNextEpisode();
    if (nextSection) page.append(nextSection);
    const chapters = buildChapters();
    if (chapters) page.append(chapters);
  }

  async function load() {
    if (disposed || !validId) return;
    renderLoading();
    try {
      const data = await getItem(itemId);
      if (disposed) return;
      detail = data || {};
      renderDetail();
    } catch (error) {
      if (disposed) return;
      renderError(error);
    }
  }

  if (!validId) {
    renderError(null);
    return;
  }
  await load();
}

export default { mount };
