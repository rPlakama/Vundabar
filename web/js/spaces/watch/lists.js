// Vundabar Web Shell — Watch user lists: `/watch/collections` (+ `/:id`),
// `/watch/likes`, `/watch/history` (all exported from this module for the
// route table). Collections use the shared `/api/v1/collections` API scoped to
// `space=watch`; likes are favorited cards (unfavoriting removes the card);
// history lists watched/in-progress titles with progress, badges, timestamps
// and Resume/Play links. Every view has loading skeletons, empty states with a
// recovery action, and error states with Retry.

import {
  button,
  clearChildren,
  confirmDialog,
  el,
  emptyState,
  errorState,
  formatDuration,
  icon,
  linkButton,
  progressBar,
  renderSkeleton,
  showSnackbar,
} from '../../core/components.js';
import {
  countLabel,
  fmtListDate as fmtDate,
  listErrorMessage,
  listPageHeader,
  openCreateCollectionDialog as openSharedCreateCollectionDialog,
} from '../../core/lists_shared.js';
import {
  deleteCollection,
  getCollection,
  getHistory,
  getLikes,
  listCollections,
  removeFromCollection,
} from './api_watch.js';
import { episodeLabel, initials, toggleFavorite, watchCard } from './home.js';

function fmt(ms) {
  const value = Number(ms);
  return formatDuration(Number.isFinite(value) && value > 0 ? value : 0);
}

function itemCountLabel(count) {
  return countLabel(count, 'item');
}

function pageHeader(opts) {
  return listPageHeader({ ...opts, className: 'watch-list-header' });
}

// --- Collections index (`/watch/collections`) ---------------------------------------

function openCreateCollectionDialog({ onCreated, onCancel } = {}) {
  return openSharedCreateCollectionDialog({
    space: 'watch',
    dialogId: 'watch-collection-create-dialog',
    inputId: 'watch-new-collection-name',
    inputClass: 'watch-new-collection-input',
    bodyClass: 'watch-collection-create',
    labelClass: 'watch-new-collection-label',
    formClass: 'watch-new-collection-form',
    errorId: 'watch-collection-create-error',
    errorClass: 'field-error watch-collection-error',
    hintId: 'watch-collection-create-hint',
    placeholder: 'e.g. Friday night films',
    submitId: 'watch-create-collection-submit',
    submitLabel: 'Create',
    cancelId: 'watch-collection-create-cancel',
    confirmId: 'watch-collection-create-confirm',
    confirmLabel: 'Create collection',
    onCreated,
    onCancel,
  });
}

function collectionCard(collection) {
  const name = collection.name || 'Collection';
  const meta = [itemCountLabel(collection.entry_count), collection.updated_at ? `Updated ${fmtDate(collection.updated_at)}` : '']
    .filter(Boolean)
    .join(' · ');
  return el(
    'a',
    { class: 'watch-collection-card', href: `/watch/collections/${collection.id}`, 'data-collection-id': String(collection.id) },
    el('span', { class: 'watch-collection-card-icon', 'aria-hidden': 'true' }, icon('collections', { size: 28 })),
    el(
      'span',
      { class: 'watch-collection-card-body' },
      el('span', { class: 'watch-collection-card-name' }, name),
      el('span', { class: 'watch-collection-card-meta' }, meta),
    ),
    el('span', { class: 'watch-collection-card-chevron', 'aria-hidden': 'true' }, icon('chevron-right', { size: 20 })),
  );
}

async function mountCollectionsIndex(root, ctx) {
  ctx.setTitle?.('Collections');
  let disposed = false;
  let createDialog = null;
  const content = el('div', { class: 'watch-collections-content', id: 'watch-collections-content', 'aria-busy': 'true' });
  const newBtn = button({
    id: 'watch-new-collection',
    label: 'New collection',
    variant: 'filled',
    icon: 'plus',
    onClick: () => {
      if (createDialog) return;
      createDialog = openCreateCollectionDialog({
        onCreated: (created) => {
          createDialog = null;
          if (disposed) return;
          ctx.navigate?.(`/watch/collections/${created.id}`);
        },
        onCancel: () => {
          createDialog = null;
        },
      });
    },
  });
  const page = el(
    'div',
    { class: 'page watch-collections-page', id: 'watch-collections' },
    pageHeader({
      title: 'Collections',
      subtitle: 'Curated groups of films and series — private to your account.',
      actions: [newBtn],
    }),
    content,
  );
  root.append(page);
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
      if (createDialog) {
        try {
          createDialog.close();
        } catch {
          /* ignore */
        }
        createDialog = null;
      }
    });
  }

  async function load() {
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton({ kind: 'grid', count: 6 }));
    try {
      const rows = await listCollections('watch');
      if (disposed) return;
      const collections = Array.isArray(rows) ? rows : [];
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      if (!collections.length) {
        content.append(
          emptyState({
            icon: 'collections',
            title: 'No collections yet',
            message: 'Group films and series into collections to plan a marathon or keep a watchlist.',
            actionLabel: 'New collection',
            onAction: () => {
              if (!createDialog) newBtn.click();
            },
          }),
        );
        return;
      }
      content.append(el('div', { class: 'watch-collection-grid', id: 'watch-collection-grid' }, ...collections.map((collection) => collectionCard(collection))));
    } catch (error) {
      if (disposed) return;
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      content.append(
        errorState({
          title: 'Could not load collections',
          message: listErrorMessage(error, 'collection'),
          retry: () => {
            void load();
          },
        }),
      );
    }
  }
  await load();
}
// --- Collection detail (`/watch/collections/:id`) -------------------------------------

function collectionEntryRow(entry, collection, onRemoved) {
  const route = typeof entry.route === 'string' && entry.route.startsWith('/') ? entry.route : `/watch/item/${entry.entry_id}`;
  const isSeries = route.startsWith('/watch/series/');
  const isItem = route.startsWith('/watch/item/');
  const title = entry.title || 'Untitled';
  const metaParts = [];
  if (entry.subtitle) metaParts.push(entry.subtitle);
  if (entry.year) metaParts.push(String(entry.year));
  if (isSeries) metaParts.push('Series');
  const added = fmtDate(entry.added_at);
  if (added) metaParts.push(`Added ${added}`);

  let busy = false;
  const removeBtn = el(
    'button',
    {
      type: 'button',
      class: 'watch-collection-remove',
      'aria-label': `Remove ${title} from ${collection.name || 'collection'}`,
      title: 'Remove from collection',
      onClick: async () => {
        if (busy) return;
        busy = true;
        removeBtn.disabled = true;
        removeBtn.setAttribute('aria-busy', 'true');
        try {
          await removeFromCollection(collection.id, entry.entry_id);
          if (typeof onRemoved === 'function') onRemoved(entry);
        } catch {
          busy = false;
          removeBtn.disabled = false;
          removeBtn.removeAttribute('aria-busy');
          showSnackbar('Could not remove this title from the collection. Please try again.', { variant: 'error' });
        }
      },
    },
    icon('trash', { size: 18 }),
    el('span', { class: 'visually-hidden' }, 'Remove'),
  );

  const actions = el('div', { class: 'watch-collection-entry-actions' });
  if (isItem) {
    actions.append(
      linkButton({
        href: `/watch/play/${entry.entry_id}`,
        label: 'Play',
        icon: 'play',
        variant: 'filled',
        className: 'watch-collection-play',
        ariaLabel: `Play ${title}`,
      }),
    );
  }
  actions.append(removeBtn);

  return el(
    'article',
    { class: 'watch-collection-entry', 'data-entry-id': String(entry.entry_id), 'data-entry-route': route },
    el('div', { class: 'watch-collection-entry-thumb', 'aria-hidden': 'true' }, initials(title)),
    el(
      'div',
      { class: 'watch-collection-entry-main' },
      el('a', { class: 'watch-collection-entry-title', href: route }, title),
      el('p', { class: 'watch-collection-entry-meta muted' }, metaParts.join(' · ') || 'Saved title'),
    ),
    actions,
  );
}

async function mountCollectionDetail(root, ctx, collectionId) {
  const validId = Number.isInteger(collectionId) && collectionId > 0;
  ctx.setTitle?.('Collection');
  let disposed = false;
  let collection = null;
  let entries = [];
  let deleting = false;

  const page = el('div', { class: 'page watch-collection-page', id: 'watch-collection' });
  root.append(page);
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
    });
  }

  function renderLoading() {
    clearChildren(page);
    page.append(
      el(
        'div',
        { class: 'watch-collection-loading', 'aria-busy': 'true' },
        el('h1', { class: 'page-title' }, 'Loading collection…'),
        renderSkeleton({ kind: 'detail' }),
      ),
    );
  }

  function renderError(error) {
    clearChildren(page);
    const status = Number(error && error.status) || 0;
    const heading = status === 404 || !validId ? 'Collection not found' : 'Could not load collection';
    ctx.setTitle?.(heading);
    page.append(
      pageHeader({
        title: heading,
        back: { href: '/watch/collections', label: 'Collections' },
      }),
      errorState({
        title: heading,
        message: validId ? listErrorMessage(error, 'collection') : 'This collection link is not valid. Open Collections to pick one.',
        retry: () => {
          if (!validId && typeof ctx.rerender === 'function') ctx.rerender();
          else void load();
        },
      }),
    );
  }

  function renderDetail() {
    clearChildren(page);
    const name = collection.name || 'Collection';
    ctx.setTitle?.(name);
    const updated = fmtDate(collection.updated_at);
    const subtitle = [itemCountLabel(entries.length), updated ? `Updated ${updated}` : ''].filter(Boolean).join(' · ');
    const deleteBtn = button({
      id: 'watch-delete-collection',
      label: 'Delete collection',
      variant: 'danger',
      icon: 'trash',
      onClick: () => {
        void onDelete();
      },
    });
    page.append(
      pageHeader({
        title: name,
        subtitle,
        back: { href: '/watch/collections', label: 'Collections' },
        actions: [deleteBtn],
      }),
    );
    if (!entries.length) {
      page.append(
        el(
          'div',
          { class: 'watch-collection-empty', id: 'watch-collection-empty' },
          emptyState({
            icon: 'collections',
            title: 'This collection is empty',
            message: 'Add films and series from a title’s detail page — open any title and choose “Add to collection”.',
            actionLabel: 'Browse libraries',
            onAction: () => ctx.navigate?.('/watch/libraries'),
          }),
        ),
      );
      return;
    }
    const list = el('div', { class: 'watch-collection-entries', id: 'watch-collection-entries' });
    for (const entry of entries) {
      list.append(
        collectionEntryRow(entry, collection, (removed) => {
          entries = entries.filter((candidate) => Number(candidate.entry_id) !== Number(removed.entry_id));
          if (collection) collection.entry_count = entries.length;
          renderDetail();
        }),
      );
    }
    page.append(list);
  }

  async function onDelete() {
    if (deleting || !collection) return;
    let confirmed = false;
    try {
      confirmed = await confirmDialog({
        title: 'Delete collection?',
        message: `“${collection.name || 'This collection'}” will be removed. The titles themselves are not deleted.`,
        confirmLabel: 'Delete collection',
        cancelLabel: 'Cancel',
        danger: true,
      });
    } catch {
      confirmed = false;
    }
    if (!confirmed || disposed) return;
    deleting = true;
    try {
      await deleteCollection(collection.id);
      if (disposed) return;
      showSnackbar('Collection deleted.', { variant: 'success' });
      ctx.navigate?.('/watch/collections', { replace: true });
    } catch (error) {
      deleting = false;
      if (disposed) return;
      showSnackbar('Could not delete the collection. Please try again.', { variant: 'error' });
      void error;
    }
  }

  async function load() {
    if (disposed || !validId) return;
    renderLoading();
    try {
      const data = await getCollection(collectionId);
      if (disposed) return;
      collection = (data && data.collection) || null;
      entries = Array.isArray(data && data.entries) ? data.entries : [];
      if (!collection) throw { status: 404, message: 'collection not found' };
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

/**
 * Mount `/watch/collections` (index) or `/watch/collections/:id` (detail).
 * The route table maps both paths to this export; the presence of
 * `ctx.params.id` selects the detail view.
 */
export async function mountCollections(root, ctx = {}) {
  const rawId = ctx.params && ctx.params.id;
  if (rawId !== undefined && rawId !== null && rawId !== '') {
    await mountCollectionDetail(root, ctx, Number(rawId));
    return;
  }
  await mountCollectionsIndex(root, ctx);
}
// --- Likes (`/watch/likes`) -----------------------------------------------------------------

const LIKES_EMPTY = {
  icon: 'heart',
  title: 'No favorites yet',
  message: 'Tap the heart on a film or episode to keep it here for later.',
  actionLabel: 'Browse libraries',
};

async function mountListCards(root, ctx, { title, subtitle, fetcher, empty, cardOptions }) {
  ctx.setTitle?.(title);
  const page = el('div', { class: 'page watch-list-page', id: `watch-${title.toLowerCase()}` }, pageHeader({ title, subtitle }));
  const content = el('div', { class: 'watch-list-content', id: 'watch-list-content', 'aria-busy': 'true' });
  page.append(content);
  root.append(page);

  let disposed = false;
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
    });
  }

  async function load() {
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton({ kind: 'grid', count: 6 }));
    try {
      const data = await fetcher();
      if (disposed) return;
      const items = Array.isArray(data && data.items) ? data.items : [];
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      if (!items.length) {
        content.append(
          emptyState({
            ...empty,
            onAction: () => ctx.navigate?.('/watch/libraries'),
          }),
        );
        return;
      }
      const grid = el('div', { class: 'watch-card-grid', id: 'watch-list-grid' });
      for (const item of items) {
        const card = cardOptions.render(item, grid);
        if (card) grid.append(card);
      }
      content.append(
        el('p', { class: 'watch-result-count muted', id: 'watch-list-count', 'aria-live': 'polite' }, `${items.length} ${items.length === 1 ? 'title' : 'titles'}`),
        grid,
      );
    } catch (error) {
      if (disposed) return;
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      content.append(
        errorState({
          title: `Could not load ${title.toLowerCase()}`,
          message: listErrorMessage(error, 'list'),
          retry: () => {
            void load();
          },
        }),
      );
    }
  }

  await load();
}

/**
 * Mount `/watch/likes` — favorited Watch titles as media cards.
 * Unfavoriting a card (heart toggle) removes it from the grid once persisted.
 */
export async function mountLikes(root, ctx = {}) {
  const updateCount = (grid) => {
    const count = grid ? grid.querySelectorAll('.media-card').length : 0;
    const label = document.querySelector('#watch-list-count');
    if (label) label.textContent = `${count} ${count === 1 ? 'title' : 'titles'}`;
  };
  await mountListCards(root, ctx, {
    title: 'Likes',
    subtitle: 'Watch titles you have favorited — tap the heart to remove one.',
    fetcher: () => getLikes({ limit: 100 }),
    empty: LIKES_EMPTY,
    cardOptions: {
      render: (item, grid) => {
        let cardEl = null;
        cardEl = watchCard(item, {
          onFavorite: async (next, event) => {
            await toggleFavorite(item, next, event);
            // The view may have been disposed while the request was in flight.
            if (!cardEl || !cardEl.parentNode || !grid || !grid.isConnected || item.favorite) return;
            try {
              grid.removeChild(cardEl);
            } catch {
              /* ignore */
            }
            updateCount(grid);
            const content = document.querySelector('#watch-list-content');
            if (content && grid.querySelectorAll('.media-card').length === 0) {
              clearChildren(content);
              content.append(emptyState({ ...LIKES_EMPTY, onAction: () => ctx.navigate?.('/watch/libraries') }));
            }
          },
        });
        return cardEl;
      },
    },
  });
}

// --- History (`/watch/history`) --------------------------------------------------------------

function historyRow(card) {
  const progress = card.progress || null;
  const watched = !!(progress && progress.watched);
  const position = progress ? Number(progress.position_ms) || 0 : 0;
  const duration = progress && Number(progress.duration_ms) > 0 ? Number(progress.duration_ms) : Number(card.duration_ms) || 0;
  const pct = watched ? 100 : duration > 0 ? Math.max(0, Math.min(100, (position / duration) * 100)) : Number(card.progress_pct) || 0;
  const title = card.title || 'Untitled';
  const series = card.kind === 'episode' ? card.subtitle || '' : '';
  const code = card.kind === 'episode' ? episodeLabel(card) : '';

  const metaParts = [];
  if (series) metaParts.push(series);
  if (code) metaParts.push(code);
  if (progress && progress.updated_at) {
    const stamp = fmtDate(progress.updated_at);
    if (stamp) metaParts.push(`Updated ${stamp}`);
  }
  if (watched) metaParts.push('Watched');
  else if (position > 0) metaParts.push(`Resume at ${fmt(position)}`);
  else if (Number(card.duration_ms) > 0) metaParts.push(fmt(card.duration_ms));

  const playLabel = watched ? 'Play again' : position > 0 ? 'Resume' : 'Play';
  return el(
    'article',
    { class: `watch-history-row${watched ? ' is-watched' : ''}`, 'data-item-id': String(card.id) },
    el('div', { class: 'watch-history-thumb', 'aria-hidden': 'true' }, initials(title)),
    el(
      'div',
      { class: 'watch-history-main' },
      el(
        'div',
        { class: 'watch-history-head' },
        el('a', { class: 'watch-history-title', href: `/watch/item/${card.id}` }, title),
        watched ? el('span', { class: 'badge badge--success watch-history-badge' }, icon('check', { size: 14 }), el('span', {}, 'Watched')) : null,
        !watched && position > 0 ? el('span', { class: 'badge badge--neutral watch-history-badge' }, 'In progress') : null,
      ),
      el('p', { class: 'watch-history-meta muted' }, metaParts.join(' · ') || 'No progress recorded'),
      !watched && pct > 0 ? progressBar(pct, { label: `Watch progress for ${title}` }) : null,
    ),
    el(
      'div',
      { class: 'watch-history-actions' },
      linkButton({
        href: `/watch/play/${card.id}`,
        label: playLabel,
        icon: 'play',
        variant: 'filled',
        className: 'watch-history-play',
        ariaLabel: `${playLabel} ${title}`,
      }),
      linkButton({ href: `/watch/item/${card.id}`, label: 'Details', variant: 'tonal' }),
    ),
  );
}

/**
 * Mount `/watch/history` — watched/in-progress titles with progress bars,
 * watched badges, timestamps and Resume/Play links.
 */
export async function mountHistory(root, ctx = {}) {
  ctx.setTitle?.('History');
  const page = el(
    'div',
    { class: 'page watch-list-page', id: 'watch-history' },
    pageHeader({
      title: 'History',
      subtitle: 'Everything you have played or marked as watched, newest first.',
    }),
  );
  const content = el('div', { class: 'watch-history-content', id: 'watch-history-content', 'aria-busy': 'true' });
  page.append(content);
  root.append(page);

  let disposed = false;
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
    });
  }

  async function load() {
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton({ kind: 'table', count: 5 }));
    try {
      const data = await getHistory({ limit: 100 });
      if (disposed) return;
      const items = Array.isArray(data && data.items) ? data.items : [];
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      if (!items.length) {
        content.append(
          emptyState({
            icon: 'history',
            title: 'No watch history yet',
            message: 'Titles you play or mark as watched appear here so you can pick up where you left off.',
            actionLabel: 'Browse libraries',
            onAction: () => ctx.navigate?.('/watch/libraries'),
          }),
        );
        return;
      }
      content.append(
        el('p', { class: 'watch-result-count muted', id: 'watch-history-count', 'aria-live': 'polite' }, `${items.length} ${items.length === 1 ? 'title' : 'titles'}`),
        el('div', { class: 'watch-history-list', id: 'watch-history-list' }, ...items.map((card) => historyRow(card))),
      );
    } catch (error) {
      if (disposed) return;
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      content.append(
        errorState({
          title: 'Could not load history',
          message: listErrorMessage(error, 'history'),
          retry: () => {
            void load();
          },
        }),
      );
    }
  }

  await load();
}

export default { mountCollections, mountLikes, mountHistory };
