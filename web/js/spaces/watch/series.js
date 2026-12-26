// Vundabar Web Shell — Watch series detail (`/watch/series/:id`).
//
// Hero: backdrop strip + opaque panel with poster/monogram, `<h1>` series
// title, meta (year, season/episode counts, rating), overview, and actions:
//   - `#watch-series-play` → `/watch/play/{next_up.id}` (or first episode when
//     there is no Next Up yet); label shows "Next Up · S01E02" / "Play · S01E01".
//   - `#watch-series-favorite` → `POST /watch/series/:id/favorite` (optimistic;
//     reverts with a snackbar on failure, including graceful 404/405 fallback).
//   - collections chips (links to `/watch/collections/:id`) when present.
// The cover palette is scoped to the hero (`applyCoverPalette`, cleared on
// dispose). Below: season selector (`#watch-season-tabs`, role=tablist) and the
// selected season's episode list — each row shows the SxxEyy code, title link
// to `/watch/item/:id`, overview, duration, progress bar / watched badge and a
// Play link (`.watch-episode-play` → `/watch/play/:id`); the Next Up episode is
// highlighted. A "More like this" shelf renders `similar` when non-empty.
// Loading skeleton, empty (no episodes), and error+Retry (404/403 aware) states.

import {
  button,
  chip,
  clearChildren,
  el,
  emptyState,
  errorState,
  formatDuration,
  icon,
  renderSkeleton,
  shelf,
  showSnackbar,
  splitLinkButton,
  tabs,
} from '../../core/components.js';
import { openIdentifyDialog } from '../../core/identify_dialog.js';
import { applyCoverPalette, clearCoverPalette } from '../../core/theme.js';
import { getSeries, setPlayed, setSeriesFavorite } from './api_watch.js';
import { episodeLabel, initials, toggleFavorite, watchCard } from './home.js';

function fmt(ms) {
  const value = Number(ms);
  return formatDuration(Number.isFinite(value) && value > 0 ? value : 0);
}

function seasonKey(group, index) {
  const season = group && group.season;
  if (season) {
    if (season.id !== null && season.id !== undefined) return `season-${season.id}`;
    if (season.season_number !== null && season.season_number !== undefined) return `season-${season.season_number}`;
  }
  return `season-index-${index}`;
}

function seasonLabel(group, index) {
  const season = group && group.season;
  const number = season && season.season_number !== null && season.season_number !== undefined ? Number(season.season_number) : index + 1;
  const title = season && season.title ? String(season.title).trim() : '';
  // Normalize generic "Season 01" titles to "Season 1"; keep custom season names.
  if (title && !/^season\s*0*\d+$/i.test(title)) return title;
  return `Season ${number}`;
}

function errorMessage(error) {
  const status = Number(error && error.status) || 0;
  if (status === 404) return 'This series does not exist or may have been removed from your library.';
  if (status === 403) return 'Your account does not have access to this series.';
  if (status === 401) return 'Your session expired. Sign in again to continue.';
  return error && error.message ? String(error.message) : 'We could not load this series. Check your connection and try again.';
}

function buildProgressBar(pct, label) {
  const value = Math.max(0, Math.min(100, Number(pct) || 0));
  const fill = el('span', { class: 'watch-progress-fill', 'aria-hidden': 'true' });
  fill.style.width = `${value}%`;
  return el(
    'div',
    { class: 'watch-progress', role: 'progressbar', 'aria-label': label || 'Watch progress', 'aria-valuemin': '0', 'aria-valuemax': '100', 'aria-valuenow': String(Math.round(value)) },
    fill,
  );
}

/**
 * Mount the Watch series detail view.
 * @param {HTMLElement} root `#view-root`
 * @param {object} ctx router context (`ctx.params.id` = series id)
 */
export async function mount(root, ctx = {}) {
  const seriesId = Number(ctx.params && ctx.params.id);
  const validId = Number.isInteger(seriesId) && seriesId > 0;
  const page = el('div', { class: 'page watch-series-page', id: 'watch-series' });
  root.append(page);

  let disposed = false;
  let detail = null;
  let heroEl = null;
  let title = '';
  let selectedSeason = '';
  let favorite = false;
  let busyFavorite = false;
  let favoriteBtn = null;
  let heroPlayLink = null;
  let nextEpisode = null;
  let seasonHost = null;
  let episodesHost = null;
  let bulkBarHost = null;
  let episodesSubtitleEl = null;
  const selectedIds = new Set();
  let bulkBusy = false;

  function cleanup() {
    if (disposed) return;
    disposed = true;
    if (heroEl) {
      clearCoverPalette(heroEl);
      heroEl = null;
    }
  }
  if (typeof ctx.onDispose === 'function') ctx.onDispose(cleanup);

  // --- Loading / error ------------------------------------------------------------------

  function renderLoading() {
    clearChildren(page);
    heroEl = null;
    page.append(
      el(
        'div',
        { class: 'watch-series-loading', 'aria-busy': 'true' },
        el('h1', { class: 'page-title' }, 'Loading series…'),
        renderSkeleton({ kind: 'detail' }),
      ),
    );
  }

  function renderError(error) {
    clearChildren(page);
    heroEl = null;
    const status = Number(error && error.status) || 0;
    const heading = status === 404 || !validId ? 'Series not found' : status === 403 ? 'Access denied' : 'Could not load this series';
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
        message: !validId ? 'This series link is not valid. Open your library to pick a show.' : errorMessage(error),
        retry: () => {
          if (!validId && typeof ctx.rerender === 'function') ctx.rerender();
          else void load();
        },
      }),
    );
  }

  // --- Favorite ----------------------------------------------------------------------------

  function refreshFavorite() {
    if (!favoriteBtn) return;
    favoriteBtn.replaceChildren(icon(favorite ? 'heart-filled' : 'heart', { size: 20 }), el('span', {}, favorite ? 'Favorited' : 'Favorite'));
    favoriteBtn.setAttribute('aria-pressed', favorite ? 'true' : 'false');
    favoriteBtn.setAttribute('aria-label', favorite ? `Remove ${title} from favorites` : `Add ${title} to favorites`);
    if (busyFavorite) favoriteBtn.setAttribute('aria-busy', 'true');
    else favoriteBtn.removeAttribute('aria-busy');
  }

  async function onToggleFavorite() {
    if (busyFavorite || !detail) return;
    busyFavorite = true;
    const previous = favorite;
    const next = !previous;
    favorite = next;
    refreshFavorite();
    try {
      await setSeriesFavorite(seriesId, next);
      if (detail) detail.favorite = next;
    } catch (error) {
      favorite = previous;
      const status = Number(error && error.status) || 0;
      showSnackbar(
        status === 404 || status === 405
          ? 'Series favorites are not available on this server yet.'
          : 'Could not update favorite. Please try again.',
        { variant: 'error' },
      );
    } finally {
      busyFavorite = false;
      refreshFavorite();
    }
  }

  // --- Season tabs + episode rows ------------------------------------------------------------

  function findSelectedGroup() {
    const seasons = Array.isArray(detail && detail.seasons) ? detail.seasons : [];
    if (!seasons.length) return { group: null, index: -1, seasons };
    let index = seasons.findIndex((group, i) => seasonKey(group, i) === selectedSeason);
    if (index < 0) index = 0;
    return { group: seasons[index], index, seasons };
  }

  function renderSeasonTabs() {
    if (!seasonHost) return;
    const seasons = Array.isArray(detail && detail.seasons) ? detail.seasons : [];
    if (!seasons.length) {
      clearChildren(seasonHost);
      return;
    }
    const hadFocus = seasonHost.contains(document.activeElement);
    const items = seasons.map((group, index) => ({
      id: seasonKey(group, index),
      label: seasonLabel(group, index),
      badge: Array.isArray(group.episodes) ? group.episodes.length : 0,
    }));
    clearChildren(seasonHost);
    seasonHost.append(
      tabs({
        id: 'watch-season-tabs',
        label: 'Seasons',
        items,
        active: selectedSeason,
        onSelect: (value) => {
          const key = typeof value === 'string' ? value : value && value.id;
          selectSeason(key);
        },
      }),
    );
    if (hadFocus) {
      const active = [...seasonHost.querySelectorAll('[role="tab"]')].find((node) => node.getAttribute('aria-selected') === 'true');
      if (active && typeof active.focus === 'function') active.focus({ preventScroll: true });
    }
  }

  function currentSeasonEpisodes() {
    const { group } = findSelectedGroup();
    return group && Array.isArray(group.episodes) ? group.episodes : [];
  }

  function allSeriesEpisodes() {
    const seasons = Array.isArray(detail && detail.seasons) ? detail.seasons : [];
    const list = [];
    for (const group of seasons) {
      for (const ep of Array.isArray(group && group.episodes) ? group.episodes : []) {
        if (ep && ep.id !== undefined && ep.id !== null) list.push(ep);
      }
    }
    return list;
  }

  function episodesUpTo(targetId) {
    const all = allSeriesEpisodes();
    const idx = all.findIndex((ep) => Number(ep.id) === Number(targetId));
    return idx >= 0 ? all.slice(0, idx + 1) : [];
  }

  function refreshHeroPlay() {
    if (!heroPlayLink) return;
    const target = playTarget();
    if (!target) return;
    const targetCode = episodeLabel(target);
    const label = nextEpisode ? `Next Up${targetCode ? ` · ${targetCode}` : ''}` : `Play${targetCode ? ` · ${targetCode}` : ''}`;
    heroPlayLink.setAttribute('href', `/watch/play/${target.id}`);
    heroPlayLink.setAttribute('aria-label', `${label} ${title}`);
    heroPlayLink.replaceChildren(icon('play', { size: 20 }), el('span', {}, label));
  }

  function recomputeNextEpisode() {
    const seasons = Array.isArray(detail && detail.seasons) ? detail.seasons : [];
    let firstInProgress = null;
    let firstUnwatched = null;
    for (const group of seasons) {
      for (const ep of Array.isArray(group && group.episodes) ? group.episodes : []) {
        const watched = !!(ep && ep.progress && ep.progress.watched);
        if (watched) continue;
        if (!firstUnwatched) firstUnwatched = ep;
        const pos = ep && ep.progress ? Number(ep.progress.position_ms) || 0 : 0;
        const pct = Number(ep && ep.progress_pct) || 0;
        if (!firstInProgress && (pos > 0 || pct > 0)) firstInProgress = ep;
      }
    }
    nextEpisode = firstInProgress || firstUnwatched || null;
    if (detail) detail.next_up = nextEpisode;
    refreshHeroPlay();
    if (episodesSubtitleEl) {
      episodesSubtitleEl.textContent = nextEpisode
        ? `Up next: ${nextEpisode.title || 'the next episode'}.`
        : 'All caught up — pick any episode to rewatch.';
    }
  }

  async function markEpisodes(episodes, watched) {
    const list = (Array.isArray(episodes) ? episodes : []).filter((ep) => ep && ep.id !== undefined && ep.id !== null);
    if (!list.length || bulkBusy) return;
    bulkBusy = true;
    renderBulkBar();
    let succeeded = 0;
    let failed = 0;
    const batchSize = 6;
    try {
      for (let i = 0; i < list.length; i += batchSize) {
        const chunk = list.slice(i, i + batchSize);
        const results = await Promise.allSettled(
          chunk.map(async (ep) => {
            const dto = await setPlayed(ep.id, watched);
            const duration = Number(dto && dto.duration_ms) || Number(ep.duration_ms) || 0;
            ep.progress = dto || { position_ms: watched ? duration : 0, duration_ms: duration, watched: !!watched };
            ep.progress_pct = watched ? 100 : 0;
          }),
        );
        for (const result of results) {
          if (result.status === 'fulfilled') succeeded += 1;
          else failed += 1;
        }
        if (disposed) return;
      }
      selectedIds.clear();
      recomputeNextEpisode();
      renderEpisodes();
      renderBulkBar();
      if (succeeded > 0 && failed === 0) {
        const label = list.length === 1 ? episodeLabel(list[0]) || list[0].title || 'episode' : `${succeeded} episodes`;
        showSnackbar(watched ? `Marked ${label} as watched.` : `Reset progress for ${label}.`, { variant: 'success' });
      } else if (succeeded > 0) {
        showSnackbar(`Updated ${succeeded} of ${list.length} episodes (${failed} failed).`, { variant: 'error' });
      } else {
        showSnackbar('Could not update episode progress. Please try again.', { variant: 'error' });
      }
    } finally {
      bulkBusy = false;
      if (!disposed) renderBulkBar();
    }
  }

  function renderBulkBar() {
    if (!bulkBarHost) return;
    clearChildren(bulkBarHost);
    const episodes = currentSeasonEpisodes();
    if (!episodes.length) return;
    const seasonIds = episodes.map((ep) => Number(ep.id));
    const selectedInSeason = seasonIds.filter((id) => selectedIds.has(id));
    const allSelected = selectedInSeason.length > 0 && selectedInSeason.length === seasonIds.length;
    bulkBarHost.append(
      button({
        id: 'watch-episodes-select-all',
        label: allSelected ? 'Deselect all' : 'Select all',
        icon: 'check',
        variant: allSelected ? 'tonal' : 'outlined',
        disabled: bulkBusy,
        onClick: () => {
          if (allSelected) selectedIds.clear();
          else {
            selectedIds.clear();
            for (const id of seasonIds) selectedIds.add(id);
          }
          renderBulkBar();
          renderEpisodes();
        },
      }),
    );
    if (selectedInSeason.length > 0) {
      const chosen = episodes.filter((ep) => selectedIds.has(Number(ep.id)));
      bulkBarHost.append(
        button({
          id: 'watch-episodes-mark-watched',
          label: `Mark as Watched (${selectedInSeason.length})`,
          icon: 'check',
          variant: 'tonal',
          disabled: bulkBusy,
          onClick: () => {
            void markEpisodes(chosen, true);
          },
        }),
        button({
          id: 'watch-episodes-reset-progress',
          label: `Reset Progress (${selectedInSeason.length})`,
          icon: 'refresh',
          variant: 'outlined',
          disabled: bulkBusy,
          onClick: () => {
            void markEpisodes(chosen, false);
          },
        }),
      );
    }
  }

  function buildEpisodeRow(card, seriesTitle, nextUpId) {
    const watched = !!(card.progress && card.progress.watched);
    const pct = watched ? 100 : Math.max(0, Math.min(100, Number(card.progress_pct) || 0));
    const isNextUp = nextUpId !== null && nextUpId !== undefined && Number(card.id) === Number(nextUpId);
    const isSelected = selectedIds.has(Number(card.id));
    const code = episodeLabel(card);
    const row = el('article', {
      class: `watch-episode-row${isNextUp ? ' is-next-up' : ''}${watched ? ' is-watched' : ''}${isSelected ? ' is-selected' : ''}`,
      'data-episode-id': String(card.id),
      'aria-labelledby': `watch-episode-title-${card.id}`,
    });

    const checkbox = el('input', {
      type: 'checkbox',
      class: 'watch-episode-checkbox',
      'aria-label': `Select ${code ? `${code} ` : ''}${card.title || 'episode'}`,
    });
    checkbox.checked = isSelected;
    checkbox.disabled = bulkBusy;
    checkbox.addEventListener('change', () => {
      const id = Number(card.id);
      if (checkbox.checked) selectedIds.add(id);
      else selectedIds.delete(id);
      row.classList.toggle('is-selected', checkbox.checked);
      renderBulkBar();
    });
    const selectWrap = el('label', { class: 'watch-episode-select' }, checkbox);

    const numberTile = el(
      'div',
      { class: 'watch-episode-number', 'aria-hidden': 'true' },
      el('span', { class: 'watch-episode-number-code' }, code || String(card.episode_number || card.id)),
      isNextUp ? el('span', { class: 'watch-episode-number-flag' }, 'Up next') : null,
    );

    const head = el(
      'div',
      { class: 'watch-episode-head' },
      el('a', { class: 'watch-episode-title', id: `watch-episode-title-${card.id}`, href: `/watch/item/${card.id}` }, card.title || `Episode ${card.episode_number || ''}`.trim()),
      code ? el('span', { class: 'watch-episode-code muted' }, code) : null,
      watched ? el('span', { class: 'badge badge--success watch-episode-watched' }, icon('check', { size: 14 }), el('span', {}, 'Watched')) : null,
      isNextUp ? el('span', { class: 'badge watch-episode-next-badge', id: `watch-next-badge-${card.id}` }, 'Next up') : null,
    );

    const parts = [];
    if (Number(card.duration_ms) > 0) parts.push(fmt(card.duration_ms));
    if (!watched && card.progress && Number(card.progress.position_ms) > 0) {
      parts.push(`Resume at ${fmt(card.progress.position_ms)}`);
    } else if (!watched && pct > 0) {
      parts.push(`${Math.round(pct)}% watched`);
    }
    const meta = el('p', { class: 'watch-episode-meta muted' }, parts.join(' · ') || 'Not started');

    const copy = el('div', { class: 'watch-episode-copy' }, head);
    if (card.overview) copy.append(el('p', { class: 'watch-episode-overview muted' }, card.overview));
    copy.append(meta);
    if (!watched && pct > 0) {
      copy.append(buildProgressBar(pct, `Watch progress for ${card.title || 'episode'}`));
    } else if (watched) {
      copy.append(buildProgressBar(100, `Watch progress for ${card.title || 'episode'}`));
    }

    const upToLabel = code ? `Mark watched up to ${code}` : 'Mark watched up to here';
    const playSplit = splitLinkButton({
      href: `/watch/play/${card.id}`,
      label: 'Play',
      icon: 'play',
      variant: 'filled',
      className: 'watch-episode-play',
      ariaLabel: `Play ${code ? `${code} ` : ''}${card.title || 'episode'} (${seriesTitle})`,
      menuLabel: `Actions for ${code ? `${code} ` : ''}${card.title || 'episode'}`,
      menuItems: () => [
        {
          label: 'Mark as Watched',
          icon: 'check',
          onSelect: () => {
            void markEpisodes([card], true);
          },
        },
        {
          label: upToLabel,
          icon: 'check',
          onSelect: () => {
            void markEpisodes(episodesUpTo(card.id), true);
          },
        },
        {
          label: watched ? 'Mark as Unwatched' : 'Reset Progress',
          icon: 'refresh',
          onSelect: () => {
            void markEpisodes([card], false);
          },
        },
      ],
    });

    row.append(selectWrap, numberTile, el('div', { class: 'watch-episode-main' }, copy), el('div', { class: 'watch-episode-actions' }, playSplit));
    return row;
  }

  function renderEpisodes() {
    if (!episodesHost) return;
    clearChildren(episodesHost);
    const { group } = findSelectedGroup();
    const episodes = group && Array.isArray(group.episodes) ? group.episodes : [];
    if (!episodes.length) {
      episodesHost.append(
        emptyState({
          icon: 'tv',
          title: 'No episodes in this season',
          message: 'Episodes appear here once they are scanned into this series.',
        }),
      );
      return;
    }
    const seriesTitle = (detail && detail.series && detail.series.title) || title || 'Series';
    const nextUpId = nextEpisode && nextEpisode.id !== undefined ? nextEpisode.id : null;
    const list = el('div', { class: 'watch-episode-list', id: 'watch-episode-list' });
    for (const episode of episodes) list.append(buildEpisodeRow(episode, seriesTitle, nextUpId));
    episodesHost.append(list);
  }

  function selectSeason(key) {
    if (typeof key !== 'string' || !key) {
      renderSeasonTabs();
      return;
    }
    if (key === selectedSeason) {
      renderSeasonTabs();
      return;
    }
    selectedSeason = key;
    selectedIds.clear();
    renderSeasonTabs();
    renderBulkBar();
    renderEpisodes();
  }

  // --- Hero ----------------------------------------------------------------------------------

  function playTarget() {
    if (nextEpisode) return nextEpisode;
    const seasons = Array.isArray(detail && detail.seasons) ? detail.seasons : [];
    for (const group of seasons) {
      if (group && Array.isArray(group.episodes) && group.episodes.length) return group.episodes[0];
    }
    return null;
  }

  function buildHero() {
    const series = detail.series || {};
    title = series.title || 'Series';
    const overview = series.overview || '';
    const seasons = Array.isArray(detail.seasons) ? detail.seasons : [];
    let episodeCount = 0;
    for (const group of seasons) episodeCount += Array.isArray(group && group.episodes) ? group.episodes.length : 0;
    const seasonCount = Number(series.season_count) || seasons.length;

    const hero = el('section', { id: 'watch-series-hero', class: 'hero watch-hero watch-series-hero hero-palette', 'aria-labelledby': 'watch-series-title' });

    const backdrop = el('div', { class: 'watch-hero-backdrop', 'aria-hidden': 'true' });
    if (series.backdrop_url) {
      backdrop.append(el('img', { class: 'watch-hero-backdrop-img', src: series.backdrop_url, alt: '', decoding: 'async' }));
    } else {
      backdrop.classList.add('watch-hero-backdrop--tonal');
    }
    backdrop.append(el('div', { class: 'watch-hero-backdrop-scrim', 'aria-hidden': 'true' }));

    const poster = el('div', { class: 'watch-hero-poster', 'aria-hidden': 'true' });
    if (series.poster_url) {
      poster.append(el('img', { class: 'watch-hero-poster-img', src: series.poster_url, alt: '', decoding: 'async' }));
    } else {
      poster.classList.add('watch-hero-poster--fallback');
      poster.append(el('span', { class: 'watch-hero-monogram' }, initials(title)));
    }

    const meta = el('div', { class: 'meta-row watch-meta' });
    meta.append(el('span', { class: 'badge badge--neutral watch-kind-badge' }, 'Series'));
    if (series.year) meta.append(el('span', { class: 'watch-meta-text' }, String(series.year)));
    meta.append(el('span', { class: 'watch-meta-text' }, `${seasonCount} ${seasonCount === 1 ? 'season' : 'seasons'}`));
    meta.append(el('span', { class: 'watch-meta-text' }, `${episodeCount} ${episodeCount === 1 ? 'episode' : 'episodes'}`));
    if (series.rating !== null && series.rating !== undefined && Number.isFinite(Number(series.rating))) {
      meta.append(el('span', { class: 'watch-meta-text watch-rating' }, `★ ${Number(series.rating).toFixed(1)}`));
    }

    favorite = !!detail.favorite;
    favoriteBtn = el('button', { id: 'watch-series-favorite', type: 'button', class: 'btn btn--outlined watch-action-btn', onClick: () => onToggleFavorite() });
    refreshFavorite();

    const target = playTarget();
    const header = el(
      'div',
      { class: 'watch-hero-body hero-body' },
      el('p', { class: 'watch-eyebrow' }, el('a', { class: 'watch-breadcrumb-link', href: '/watch/libraries' }, 'Libraries'), el('span', { 'aria-hidden': 'true' }, ' / '), el('span', {}, 'Series')),
      el('h1', { class: 'hero-title watch-hero-title', id: 'watch-series-title' }, title),
      meta,
    );
    if (overview) header.append(el('p', { class: 'hero-overview watch-overview' }, overview));

    const actions = el('div', { class: 'detail-actions watch-hero-actions' });
    heroPlayLink = null;
    if (target) {
      const targetCode = episodeLabel(target);
      const label = nextEpisode ? `Next Up${targetCode ? ` · ${targetCode}` : ''}` : `Play${targetCode ? ` · ${targetCode}` : ''}`;
      const heroSplit = splitLinkButton({
        href: `/watch/play/${target.id}`,
        label,
        icon: 'play',
        variant: 'filled',
        id: 'watch-series-play',
        className: 'watch-cta',
        ariaLabel: `${label} ${title}`,
        menuLabel: 'Watch & metadata actions',
        menuItems: () => {
          const items = [];
          if (seasons.length > 1) {
            const { group, index } = findSelectedGroup();
            const currentLabel = group ? seasonLabel(group, index) : 'season';
            items.push({
              label: `Mark ${currentLabel} watched`,
              icon: 'check',
              onSelect: () => { void markEpisodes(currentSeasonEpisodes(), true); },
            });
          }
          items.push(
            { label: 'Mark all watched', icon: 'check', onSelect: () => { void markEpisodes(allSeriesEpisodes(), true); } },
            { label: 'Reset all progress', icon: 'refresh', onSelect: () => { void markEpisodes(allSeriesEpisodes(), false); } },
            { separator: true },
            {
              label: 'Review / match metadata',
              icon: 'search',
              onSelect: () => openIdentifyDialog({ kind: 'watch_series', id: seriesId, title, onApplied: () => load() }),
            },
            {
              label: 'Manual identify / lock…',
              icon: 'edit',
              onSelect: () => openIdentifyDialog({ kind: 'watch_series', id: seriesId, title, onApplied: () => load() }),
            },
          );
          return items;
        },
      });
      heroPlayLink = heroSplit.mainLink;
      actions.append(heroSplit);
    }
    actions.append(favoriteBtn);
    header.append(actions);

    if (Array.isArray(detail.collections) && detail.collections.length) {
      const row = el('div', { class: 'watch-collections-row', id: 'watch-series-collections' }, el('span', { class: 'watch-collections-label muted' }, 'In collections'));
      for (const collection of detail.collections) {
        row.append(chip({ label: collection.name, href: `/watch/collections/${collection.id}`, icon: 'collections' }));
      }
      header.append(row);
    }

    hero.append(backdrop, el('div', { class: 'watch-hero-panel' }, poster, header));
    return hero;
  }

  // --- Main render -----------------------------------------------------------------------------

  function renderDetail() {
    clearChildren(page);
    heroEl = null;
    const series = detail.series || {};
    title = series.title || 'Series';
    ctx.setTitle?.(title);
    nextEpisode = detail.next_up || null;
    const seasons = Array.isArray(detail.seasons) ? detail.seasons : [];

    // Default season: the season containing Next Up (if any), else the first.
    selectedSeason = '';
    if (seasons.length) {
      let index = 0;
      if (nextEpisode && nextEpisode.season_number !== null && nextEpisode.season_number !== undefined) {
        const match = seasons.findIndex((group) => group && group.season && Number(group.season.season_number) === Number(nextEpisode.season_number));
        if (match >= 0) index = match;
      }
      selectedSeason = seasonKey(seasons[index], index);
    }

    const hero = buildHero();
    heroEl = hero;
    page.append(hero);
    if (detail.palette) applyCoverPalette(hero, detail.palette);

    selectedIds.clear();
    seasonHost = el('div', { class: 'watch-season-tabs-host', id: 'watch-season-tabs-host' });
    episodesHost = el('div', { class: 'watch-episodes-host', id: 'watch-episodes-host' });
    bulkBarHost = el('div', { class: 'watch-episodes-bulk', id: 'watch-episodes-bulk' });
    episodesSubtitleEl = el('p', { class: 'muted' }, nextEpisode ? `Up next: ${nextEpisode.title || 'the next episode'}.` : 'Pick an episode to start watching.');
    const episodesSection = el(
      'section',
      { class: 'section watch-episodes-section', 'aria-label': 'Episodes' },
      el(
        'div',
        { class: 'watch-episodes-header' },
        el(
          'div',
          { class: 'watch-section-intro' },
          el('h2', { class: 'section-title' }, 'Episodes'),
          episodesSubtitleEl,
        ),
        bulkBarHost,
      ),
      seasons.length ? seasonHost : null,
      episodesHost,
    );
    page.append(episodesSection);
    if (seasons.length) renderSeasonTabs();
    renderBulkBar();
    renderEpisodes();

    if (Array.isArray(detail.similar) && detail.similar.length) {
      const similar = shelf({
        id: 'watch-similar-shelf',
        title: 'More like this',
        items: detail.similar,
        renderItem: (card) => watchCard(card, { onFavorite: (next, event) => toggleFavorite(card, next, event) }),
      });
      if (similar) page.append(similar);
    }
  }

  async function load() {
    if (disposed || !validId) return;
    renderLoading();
    try {
      const data = await getSeries(seriesId);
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
