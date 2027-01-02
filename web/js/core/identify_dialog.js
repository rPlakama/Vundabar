// Vundabar — Shared Manual Identify / Metadata Match dialog for Read works,
// Watch items, and Watch series. Uses the core M3 <dialog> primitive.

import { api, encodeSeg, toQuery } from './api.js';
import { el, button, openDialog, showSnackbar } from './components.js';

function endpointFor(kind, id) {
  const seg = encodeSeg(id);
  if (kind === 'watch_item') return `/api/v1/watch/items/${seg}/identify`;
  if (kind === 'watch_series') return `/api/v1/watch/series/${seg}/identify`;
  if (kind === 'read_series') return `/api/v1/read/series/${seg}/identify`;
  if (kind === 'listen_album') return `/api/v1/listen/albums/${seg}/identify`;
  if (kind === 'listen_artist') return `/api/v1/listen/artists/${seg}/identify`;
  return `/api/v1/read/works/${seg}/identify`;
}

/**
 * Open the Manual Identify dialog.
 * @param {object} opts
 * @param {'read_work'|'read_series'|'watch_item'|'watch_series'} opts.kind
 * @param {number|string} opts.id
 * @param {string} opts.title
 * @param {string} [opts.initialQuery]
 * @param {function} [opts.search]
 * @param {function} [opts.onApplied]
 */
export function openIdentifyDialog({ kind = 'read_work', id, title = '', initialQuery = '', search, onApplied } = {}) {
  const base = endpointFor(kind, id);
  const input = el('input', {
    class: 'field-input',
    id: 'identify-query-input',
    type: 'search',
    value: String(initialQuery || title || ''),
    placeholder: 'Search title, author, or provider:id…',
    autocomplete: 'off',
  });
  const resultsHost = el('div', { class: 'identify-results', id: 'identify-results', role: 'region', 'aria-live': 'polite' });
  const statusEl = el('p', { class: 'identify-row-meta' }, 'Searching enabled metadata providers…');

  let busy = false;
  let dlg = null;

  async function applyCandidate(candidate, applyBtn) {
    if (busy) return;
    busy = true;
    applyBtn.disabled = true;
    try {
      const isRead = kind === 'read_work' || kind === 'read_series';
      const isListen = kind === 'listen_album' || kind === 'listen_artist';
      const payload = isListen
        ? {
            provider: candidate.provider,
            provider_id: candidate.provider_id,
            title: candidate.title,
            year: candidate.year ?? null,
            release_date: candidate.release_date ?? null,
            release_type: candidate.release_type ?? null,
            label: candidate.label ?? null,
            catalog_number: candidate.catalog_number ?? null,
            overview: candidate.overview ?? null,
            cover_url: candidate.cover_url ?? null,
            mb_release_id: candidate.mb_release_id ?? null,
            mb_release_group_id: candidate.mb_release_group_id ?? null,
            mb_artist_id: candidate.mb_artist_id ?? null,
            disambiguation: candidate.disambiguation ?? null,
          }
        : isRead
        ? {
            provider: candidate.provider,
            provider_id: candidate.provider_id,
            title: candidate.title,
            authors: candidate.authors || [],
            tags: candidate.tags || [],
            year: candidate.year ?? null,
            overview: candidate.overview ?? null,
            cover_url: candidate.cover_url ?? null,
            apply_immediately: true,
          }
        : {
            provider: candidate.provider,
            provider_id: candidate.provider_id,
            title: candidate.title,
            year: candidate.year ?? null,
            overview: candidate.overview ?? null,
            poster_url: candidate.poster_url ?? null,
            backdrop_url: candidate.backdrop_url ?? null,
            rating: candidate.rating ?? null,
            genres: candidate.genres || [],
          };
      const res = await api.post(`${base}/apply`, payload);
      const queuedOnly = Boolean(res && res.queued_for_review && !res.applied);
      showSnackbar(
        queuedOnly
          ? `Queued metadata from ${candidate.provider} for admin review.`
          : `Applied metadata from ${candidate.provider}.`,
        { variant: queuedOnly ? 'info' : 'success' },
      );
      try {
        window.dispatchEvent(new CustomEvent('vundabar:catalog-changed'));
      } catch { /* ignore in non-browser tests */ }
      if (dlg && typeof dlg.close === 'function') dlg.close();
      if (typeof onApplied === 'function') onApplied();
    } catch (err) {
      showSnackbar((err && err.message) || 'Could not apply metadata.', { variant: 'error' });
      applyBtn.disabled = false;
    } finally {
      busy = false;
    }
  }

  async function runSearch() {
    const q = input.value.trim();
    if (!q) {
      statusEl.textContent = 'Enter a title to search.';
      return;
    }
    statusEl.textContent = 'Searching enabled metadata providers…';
    resultsHost.replaceChildren();
    try {
      const res = await (typeof search === 'function' ? search(q) : api.get(`${base}${toQuery({ q })}`));
      const candidates = Array.isArray(res && res.candidates) ? res.candidates : [];
      const providers = Array.isArray(res && (res.providers || res.provider_status)) ? (res.providers || res.provider_status) : [];
      if (!providers.length) {
        statusEl.textContent = 'No metadata providers are enabled for this media kind. Enable providers under Admin → Settings.';
        return;
      }
      if (!candidates.length) {
        const errors = providers.filter((p) => !p.ok && p.error).map((p) => `${p.provider}: ${p.error}`);
        statusEl.textContent = errors.length
          ? `No matches (${errors.join(', ')}).`
          : 'No matches found. Try a shorter title or provider:id.';
        return;
      }
      statusEl.textContent = `Found ${candidates.length} ${candidates.length === 1 ? 'candidate' : 'candidates'}.`;
      for (const candidate of candidates) {
        const rawThumb = candidate.cover_url || candidate.poster_url || null;
        const thumbUrl = rawThumb && /^https?:\/\//i.test(rawThumb)
          ? `/api/v1/metadata/cover-proxy?url=${encodeURIComponent(rawThumb)}`
          : rawThumb;
        const metaParts = [
          String(candidate.provider || '').toUpperCase(),
          candidate.year ? String(candidate.year) : null,
          Array.isArray(candidate.authors) && candidate.authors.length ? candidate.authors.slice(0, 2).join(', ') : null,
          candidate.rating ? `★ ${Number(candidate.rating).toFixed(1)}` : null,
        ].filter(Boolean);
        const applyBtn = button({
          label: 'Apply',
          variant: 'tonal',
          onClick: () => applyCandidate(candidate, applyBtn),
        });
        let thumbEl = null;
        if (thumbUrl) {
          thumbEl = el('img', { class: 'identify-thumb', src: thumbUrl, alt: '', loading: 'lazy', decoding: 'async' });
          thumbEl.addEventListener('error', () => { thumbEl.hidden = true; }, { once: true });
        }
        const row = el(
          'div',
          { class: 'identify-row' },
          thumbEl,
          el(
            'div',
            { class: 'identify-row-main' },
            el('div', { class: 'identify-row-title' }, candidate.title || 'Untitled'),
            el('div', { class: 'identify-row-meta' }, metaParts.join(' · ')),
            candidate.overview ? el('div', { class: 'identify-row-overview' }, candidate.overview) : null,
          ),
          applyBtn,
        );
        resultsHost.appendChild(row);
      }
    } catch (err) {
      statusEl.textContent = (err && err.message) || 'Metadata search failed.';
    }
  }

  const form = el(
    'form',
    {
      class: 'identify-search-row',
      onSubmit: (event) => {
        event.preventDefault();
        void runSearch();
      },
    },
    input,
    button({ label: 'Search', icon: 'search', variant: 'filled', type: 'submit' }),
  );

  const body = el('div', { class: 'identify-dialog' }, form, statusEl, resultsHost);
  dlg = openDialog({
    title: `Identify: ${title || 'Item'}`,
    body,
    size: 'large',
    actions: [{ label: 'Close', variant: 'text' }],
  });
  void runSearch();
  return dlg;
}

export default { openIdentifyDialog };
