// Vundabar Read Space — user lists: `/read/collections` (+ `/:id`),
// `/read/likes` and `/read/history` (all wired in the route table). Collections
// use the shared `/api/v1/collections` API scoped to `space=read`; the index
// creates through an accessible native dialog (`#collections-new` →
// `#collection-name` → Create) and deletes behind a danger confirm; the detail
// page lists entries as `.read-list` rows (title link, Open → `/read/open/:id`,
// Remove). Likes is a `mediaCard` grid over `read.getLikes().works`; history is
// a `.read-list` over `read.getHistory().works` with `--vnd-progress` bars and
// `Last read …` subtitles. Every view has loading, empty and error + Retry
// states and keeps its single visible `<h1>` in the page header.

import {
  button,
  clearChildren,
  confirmDialog,
  el,
  emptyState,
  errorState,
  formatPct,
  initials,
  linkButton,
  mediaCard,
  progressBar as sharedProgressBar,
  renderSkeleton,
  showSnackbar,
} from '../../core/components.js';
import {
  countLabel,
  fmtListDate as fmtDate,
  listErrorMessage,
  listPageHeader as pageHeader,
  openCreateCollectionDialog as openSharedCreateCollectionDialog,
} from '../../core/lists_shared.js';
import * as read from './api_read.js';

const READ_SPACE = 'read';
const workPct = read.workPct;

function workCountLabel(count) {
  return countLabel(count, 'work');
}

/** Progress bar using the read.css `--vnd-progress` fill (`.read-progress-bar`). */
function progressBar(pct, title) {
  return sharedProgressBar(pct, {
    label: `Reading progress for ${title}`,
    barClass: 'read-progress-bar',
    fillClass: 'read-progress-bar-fill',
    decimals: 1,
  });
}

/* ------------------------------------------------------------------ */
/* Collections — create dialog                                         */
/* ------------------------------------------------------------------ */

/**
 * Open the "New collection" dialog. `Create` calls
 * `read.createCollection(name, 'read')` (the shared `POST /api/v1/collections`
 * wrapper takes positional `(name, space)`), then closes and calls `onCreated`.
 */
function openCreateCollectionDialog({ onCreated, onCancel } = {}) {
  return openSharedCreateCollectionDialog({
    space: READ_SPACE,
    dialogId: 'read-collection-create-dialog',
    inputId: 'collection-name',
    inputClass: 'read-input',
    bodyClass: 'field read-collection-create',
    labelClass: 'field-label',
    formClass: 'read-collection-create-form',
    errorId: 'collection-create-error',
    errorClass: 'field-error',
    hintId: 'collection-create-hint',
    placeholder: 'e.g. Favourite fantasy',
    submitLabel: 'Create collection',
    cancelId: 'collection-create-cancel',
    confirmId: 'collection-create-confirm',
    confirmLabel: 'Create',
    onCreated,
    onCancel,
  });
}

/* ------------------------------------------------------------------ */
/* Collections — index (`/read/collections`)                           */
/* ------------------------------------------------------------------ */

async function mountCollectionsIndex(root, ctx) {
  ctx.setTitle?.('Collections');
  let disposed = false;
  let createDialog = null;

  const content = el('div', {
    class: 'read-collections-content',
    id: 'read-collections-content',
    'aria-busy': 'true',
  });
  const page = el(
    'div',
    { class: 'page read-page read-collections', id: 'read-collections' },
    pageHeader({
      title: 'Collections',
      subtitle: 'Group works you love into private collections.',
      actions: [
        button({
          id: 'collections-new',
          label: 'New collection',
          icon: 'plus',
          variant: 'filled',
          onClick: () => openCreate(),
        }),
      ],
    }),
    content,
  );
  root.append(page);

  function closeCreateDialog() {
    const api = createDialog;
    createDialog = null;
    if (api && typeof api.close === 'function') {
      try {
        api.close();
      } catch {
        /* ignore */
      }
    }
  }

  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
      closeCreateDialog();
    });
  }

  function openCreate() {
    if (disposed || createDialog) return;
    createDialog = openCreateCollectionDialog({
      onCreated: () => {
        createDialog = null;
        if (disposed) return;
        showSnackbar('Collection created.', { variant: 'success' });
        void load();
      },
      onCancel: () => {
        createDialog = null;
      },
    });
  }

  function collectionCard(collection) {
    const id = collection.id;
    const name = collection.name || 'Collection';
    const count = Number.isFinite(Number(collection.entry_count)) ? Number(collection.entry_count) : 0;
    const updated = fmtDate(collection.updated_at);
    const meta = [workCountLabel(count), updated ? `updated ${updated}` : ''].filter(Boolean).join(' · ');
    let deleting = false;
    const deleteBtn = button({
      label: 'Delete',
      icon: 'trash',
      variant: 'text',
      className: 'read-collection-delete',
      ariaLabel: `Delete collection ${name}`,
      onClick: () => {
        void onDelete();
      },
    });

    async function onDelete() {
      if (deleting || disposed) return;
      let confirmed = false;
      try {
        confirmed = await confirmDialog({
          title: 'Delete collection?',
          message: `“${name}” will be removed. The works inside it are not deleted.`,
          confirmLabel: 'Delete collection',
          cancelLabel: 'Cancel',
          danger: true,
        });
      } catch {
        confirmed = false;
      }
      if (!confirmed || disposed) return;
      deleting = true;
      deleteBtn.disabled = true;
      deleteBtn.setAttribute('aria-busy', 'true');
      try {
        await read.deleteCollection(id);
        if (disposed) return;
        showSnackbar('Collection deleted.', { variant: 'success' });
        await load();
      } catch (error) {
        deleting = false;
        deleteBtn.disabled = false;
        deleteBtn.removeAttribute('aria-busy');
        if (disposed) return;
        showSnackbar(read.errorMessage(error, 'Could not delete the collection. Please try again.'), {
          variant: 'error',
        });
      }
    }

    return el(
      'article',
      { class: 'read-collection-card', 'data-collection-id': String(id) },
      el(
        'div',
        { class: 'read-collection-card-top' },
        el('a', { class: 'read-collection-link', href: `/read/collections/${encodeURIComponent(id)}` }, name),
      ),
      el('p', { class: 'read-collection-meta' }, meta),
      el('div', { class: 'read-collection-card-actions' }, deleteBtn),
    );
  }

  async function load() {
    if (disposed) return;
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton({ kind: 'grid', count: 6 }));
    try {
      const rows = await read.listCollections(READ_SPACE);
      if (disposed) return;
      const collections = Array.isArray(rows) ? rows : [];
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      if (!collections.length) {
        content.append(
          el(
            'div',
            { class: 'read-collections-empty', id: 'read-collections-empty' },
            emptyState({
              icon: 'collections',
              title: 'No collections yet',
              message: 'Create a collection to group works you love.',
              actionLabel: 'New collection',
              onAction: () => openCreate(),
            }),
          ),
        );
        return;
      }
      const grid = el('div', { class: 'read-collection-grid', id: 'read-collection-grid' });
      for (const collection of collections) {
        if (!collection || collection.id === undefined || collection.id === null) continue;
        grid.append(collectionCard(collection));
      }
      content.append(grid);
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

/* ------------------------------------------------------------------ */
/* Collections — detail (`/read/collections/:id`)                      */
/* ------------------------------------------------------------------ */

async function mountCollectionDetail(root, ctx, collectionId) {
  const validId = Number.isInteger(collectionId) && collectionId > 0;
  ctx.setTitle?.('Collection');
  let disposed = false;
  let collection = null;
  let entries = [];

  const page = el('div', { class: 'page read-page read-collection', id: 'read-collection' });
  root.append(page);
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
    });
  }

  const back = () => ({ href: '/read/collections', label: 'Back to collections' });

  function renderLoading() {
    clearChildren(page);
    page.setAttribute('aria-busy', 'true');
    page.append(
      pageHeader({ title: 'Collection', subtitle: 'Loading collection…', back: back() }),
      renderSkeleton({ kind: 'detail' }),
    );
  }

  function renderError(error) {
    clearChildren(page);
    page.setAttribute('aria-busy', 'false');
    const notFound = !validId || (Number(error && error.status) || 0) === 404;
    ctx.setTitle?.('Collection');
    page.append(
      pageHeader({ title: 'Collection', back: back() }),
      errorState({
        title: notFound ? 'Collection not found' : 'Could not load collection',
        message: validId
          ? listErrorMessage(error, 'collection')
          : 'This collection link is not valid. Open Collections to pick one.',
        retry: () => {
          if (!validId && typeof ctx.rerender === 'function') ctx.rerender();
          else void load();
        },
      }),
    );
  }

  function entryRow(entry) {
    if (!entry || entry.entry_id === undefined || entry.entry_id === null) return null;
    const title = entry.title || 'Untitled';
    const route =
      typeof entry.route === 'string' && entry.route.startsWith('/')
        ? entry.route
        : read.workRoute(entry.entry_id);
    const added = fmtDate(entry.added_at);
    const meta = [
      entry.subtitle,
      entry.year !== null && entry.year !== undefined ? String(entry.year) : '',
      added ? `Added ${added}` : '',
    ]
      .filter(Boolean)
      .join(' · ');

    let removing = false;
    const removeBtn = button({
      label: 'Remove',
      icon: 'trash',
      variant: 'text',
      className: 'read-collection-remove',
      ariaLabel: `Remove ${title} from ${collection.name || 'collection'}`,
      onClick: () => {
        void onRemove();
      },
    });

    async function onRemove() {
      if (removing || disposed) return;
      removing = true;
      removeBtn.disabled = true;
      removeBtn.setAttribute('aria-busy', 'true');
      try {
        await read.removeFromCollection(collection.id, entry.entry_id);
        if (disposed) return;
        showSnackbar(`Removed ${title} from ${collection.name || 'collection'}.`, { variant: 'info' });
        await load();
      } catch (error) {
        removing = false;
        removeBtn.disabled = false;
        removeBtn.removeAttribute('aria-busy');
        if (disposed) return;
        showSnackbar(read.errorMessage(error, 'Could not remove this work. Please try again.'), {
          variant: 'error',
        });
      }
    }

    return el(
      'li',
      { class: 'read-list-row', 'data-entry-id': String(entry.entry_id) },
      el(
        'div',
        { class: 'read-list-row-main' },
        el('a', { class: 'read-list-row-title', href: route }, title),
        el('p', { class: 'read-list-row-sub' }, meta || 'Saved work'),
      ),
      el(
        'div',
        { class: 'read-list-row-actions' },
        linkButton({
          href: read.openRoute(entry.entry_id),
          label: 'Open',
          icon: 'book',
          variant: 'filled',
          ariaLabel: `Open ${title}`,
        }),
        removeBtn,
      ),
    );
  }

  function renderDetail() {
    clearChildren(page);
    page.setAttribute('aria-busy', 'false');
    const name = collection.name || 'Collection';
    ctx.setTitle?.(name);
    const updated = fmtDate(collection.updated_at);
    const subtitle = [workCountLabel(entries.length), updated ? `updated ${updated}` : '']
      .filter(Boolean)
      .join(' · ');
    page.append(pageHeader({ title: name, subtitle, back: back() }));
    if (!entries.length) {
      page.append(
        el(
          'div',
          { class: 'read-collection-empty', id: 'read-collection-empty' },
          emptyState({
            icon: 'collections',
            title: 'This collection is empty',
            message: 'Open a work and add it to this collection to see it here.',
            actionLabel: 'Browse libraries',
            onAction: () => {
              if (typeof ctx.navigate === 'function') ctx.navigate('/read/libraries');
            },
          }),
        ),
      );
      return;
    }
    const list = el('ol', { class: 'read-list', id: 'read-collection-entries' });
    for (const entry of entries) {
      const row = entryRow(entry);
      if (row) list.append(row);
    }
    page.append(list);
  }

  async function load() {
    if (disposed || !validId) return;
    renderLoading();
    try {
      const data = await read.getCollection(collectionId);
      if (disposed) return;
      collection = (data && data.collection) || null;
      entries = Array.isArray(data && data.entries) ? data.entries : [];
      if (!collection) {
        const missing = new Error('This collection does not exist or may have been removed.');
        missing.status = 404;
        throw missing;
      }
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
 * Mount `/read/collections` (index) or `/read/collections/:id` (detail).
 * The route table maps both paths to this export; `ctx.params.id` selects the
 * detail view.
 */
export async function mountCollections(root, ctx = {}) {
  const rawId = ctx.params && ctx.params.id;
  if (rawId !== undefined && rawId !== null && rawId !== '') {
    await mountCollectionDetail(root, ctx, Number(rawId));
    return;
  }
  await mountCollectionsIndex(root, ctx);
}

/* ------------------------------------------------------------------ */
/* Likes (`/read/likes`) & History (`/read/history`)                   */
/* ------------------------------------------------------------------ */

function likedCard(work) {
  const title = work.title || 'Untitled';
  const subtitle = [work.author, work.series_title, read.workKindLabel(work.kind)].filter(Boolean).join(' · ');
  return mediaCard({
    href: read.workRoute(work.id),
    coverHref: read.openRoute(work.id),
    coverLabel: `Read ${title}`,
    title,
    subtitle: subtitle || read.formatLabel(work.format),
    posterUrl: work.cover_url || undefined,
    paletteSeed: work.palette_seed,
    progressPct: workPct(work),
    badge: read.formatLabel(work.format),
    kind: 'read',
    fallbackLabel: initials(title),
  });
}

function historyRow(work) {
  if (!work || work.id === undefined || work.id === null) return null;
  const title = work.title || 'Untitled';
  const pct = workPct(work);
  const progress = work.progress || null;
  const updated = progress && progress.updated_at ? fmtDate(progress.updated_at) : '';
  const lastRead = updated ? `Last read ${updated}` : 'Last read';
  const subtitle = [work.author, lastRead, pct > 0 ? `${formatPct(pct)} read` : ''].filter(Boolean).join(' · ');
  const hasProgress = pct > 0 || Boolean(progress);
  const openLabel = hasProgress ? 'Resume' : 'Read';
  return el(
    'li',
    { class: 'read-list-row', 'data-work-id': String(work.id) },
    el(
      'div',
      { class: 'read-list-row-main' },
      el('a', { class: 'read-list-row-title', href: read.workRoute(work.id) }, title),
      el('p', { class: 'read-list-row-sub' }, subtitle),
      progressBar(pct, title),
    ),
    el(
      'div',
      { class: 'read-list-row-actions' },
      linkButton({
        href: read.openRoute(work.id),
        label: openLabel,
        icon: 'book',
        variant: 'filled',
        ariaLabel: `${openLabel} ${title}`,
      }),
    ),
  );
}

/** Shared mount for the two `ReadListDto` views (loading/empty/error/retry). */
async function mountWorkList(root, ctx, { title, subtitle, id, fetcher, skeleton, empty, countId, renderItems }) {
  ctx.setTitle?.(title);
  let disposed = false;
  const content = el('div', {
    class: `read-${id}-content stack`,
    id: `read-${id}-content`,
    'aria-busy': 'true',
  });
  const page = el(
    'div',
    { class: `page read-page read-${id}`, id: `read-${id}` },
    pageHeader({ title, subtitle }),
    content,
  );
  root.append(page);
  if (typeof ctx.onDispose === 'function') {
    ctx.onDispose(() => {
      disposed = true;
    });
  }

  async function load() {
    if (disposed) return;
    clearChildren(content);
    content.setAttribute('aria-busy', 'true');
    content.append(renderSkeleton(skeleton));
    try {
      const data = await fetcher();
      if (disposed) return;
      const works = Array.isArray(data && data.works) ? data.works : [];
      content.setAttribute('aria-busy', 'false');
      clearChildren(content);
      if (!works.length) {
        content.append(
          el('div', { class: `read-${id}-empty`, id: `read-${id}-empty` }, emptyState(empty)),
        );
        return;
      }
      content.append(
        el(
          'p',
          { class: 'read-search-summary muted', id: countId, role: 'status' },
          workCountLabel(works.length),
        ),
        renderItems(works),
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

/** Mount `/read/likes` — liked Read works as a `mediaCard` grid. */
export async function mountLikes(root, ctx = {}) {
  await mountWorkList(root, ctx, {
    title: 'Likes',
    subtitle: 'Works you have liked — a private shelf of favourites.',
    id: 'likes',
    fetcher: () => read.getLikes({ limit: 100 }),
    skeleton: { kind: 'grid', count: 6 },
    empty: { icon: 'heart', title: 'No liked works yet', message: 'Tap the heart on a work to save it here.' },
    countId: 'read-likes-count',
    renderItems: (works) => {
      const grid = el('div', { class: 'read-grid', id: 'read-likes-grid' });
      for (const work of works) {
        if (work && work.id !== undefined && work.id !== null) grid.append(likedCard(work));
      }
      return grid;
    },
  });
}

/** Mount `/read/history` — read works with progress bars, newest first. */
export async function mountHistory(root, ctx = {}) {
  await mountWorkList(root, ctx, {
    title: 'History',
    subtitle: 'Works you have opened, newest first — pick up where you left off.',
    id: 'history',
    fetcher: () => read.getHistory({ limit: 100 }),
    skeleton: { kind: 'table', count: 5 },
    empty: { icon: 'history', title: 'Nothing read yet', message: 'Works you open will appear here.' },
    countId: 'read-history-count',
    renderItems: (works) => {
      const list = el('ol', { class: 'read-list', id: 'read-history-list' });
      for (const work of works) {
        const row = historyRow(work);
        if (row) list.append(row);
      }
      return list;
    },
  });
}

export default { mountCollections, mountLikes, mountHistory };
