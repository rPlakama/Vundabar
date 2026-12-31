// Vundabar Read Space — Work detail (`/read/work/:id`).
//
// Hero with scoped cover-derived HCT palette (`theme.applyCoverPalette` on the
// hero boundary; cleared on dispose), Read/Resume split CTA → `/read/open/:id`,
// an Actions split menu (Like/Liked, Translate, Download for offline — manifest +
// chapters/pages cached in the ledger — and Add to collection), chapter/page list,
// bookmark & annotation counts and a bookmark jump list.

import {
  el,
  button,
  chip,
  errorState,
  formatPct,
  icon,
  initials,
  linkButton,
  openDialog,
  renderSkeleton,
  showSnackbar,
  splitButton,
  splitLinkButton,
} from '../../core/components.js';
import { isAdminAuth } from '../../core/api.js';
import { openIdentifyDialog } from '../../core/identify_dialog.js';
import { ledger } from '../../core/offline_ledger.js';
import * as theme from '../../core/theme.js';
import * as read from './api_read.js';
import { isChapterRead, isWorkRead, markReadUpToChapter, markWorkRead, markWorkUnread } from './read_actions.js';

export async function mount(root, ctx) {
  const workId = ctx.params.id;
  const page = el('div', { class: 'page read-page read-detail-page' });
  root.appendChild(page);
  ctx.setTitle('Work');

  let disposed = false;
  let heroEl = null;
  let guard = null;

  function clearHero() {
    if (!heroEl) return;
    try { theme.clearCoverPalette(heroEl); } catch { /* ignore */ }
    heroEl = null;
  }

  function renderLoading() {
    page.textContent = '';
    page.appendChild(el('h1', { class: 'page-title' }, 'Opening work…'));
    page.appendChild(el('div', { class: 'read-detail-loading' }, renderSkeleton({ kind: 'detail', count: 5 })));
  }

  function renderError(err) {
    page.textContent = '';
    const status = err && typeof err.status === 'number' ? err.status : 0;
    const notFound = status === 404;
    const heading = notFound ? 'Work not found' : 'Could not load this work';
    page.appendChild(el('h1', { class: 'page-title' }, heading));
    page.appendChild(
      el(
        'div',
        { class: 'stack' },
        errorState({
          title: notFound ? 'This work is unavailable' : 'Something went wrong',
          message: notFound
            ? 'The work may have been removed, or your account may not have access to its library.'
            : read.errorMessage(err, 'The work could not be loaded right now. Please try again.'),
          retry: () => load(),
        }),
        el(
          'div',
          { class: 'read-actions' },
          linkButton({ href: '/read/libraries', label: 'Browse libraries', icon: 'library', variant: 'tonal' }),
          linkButton({ href: '/read/home', label: 'Read home', icon: 'home', variant: 'text' }),
        ),
      ),
    );
    ctx.setTitle(heading);
  }

  async function load() {
    renderLoading();
    let detail;
    try {
      detail = await read.getWork(workId);
    } catch (err) {
      if (disposed) return;
      if (err && err.status === 404) {
        renderError(err);
        return;
      }
      const cached = await ledger.getJson(`work:${workId}`).catch(() => null);
      if (cached && read.isOffline()) {
        detail = cached;
      } else {
        renderError(err);
        return;
      }
    }
    if (disposed || !detail || !detail.work) return;
    await renderDetail(detail);
  }

  async function renderDetail(detail) {
    const work = detail.work || {};
    const title = work.title || 'Untitled';
    const format = work.format || '';
    const kindLabel = read.workKindLabel(work.kind);
    const fixed = read.isFixedPageKind(work);
    const progress = work.progress || null;
    const progressPct = Math.max(0, Math.min(100, Number(work.progress_pct) || 0));
    const hasProgress = Boolean(progress) || progressPct > 0;
    const tags = Array.isArray(work.tags) ? work.tags : [];
    const chapters = Array.isArray(detail.chapters) ? detail.chapters : [];
    const bookmarks = Array.isArray(detail.bookmarks) ? detail.bookmarks : [];
    const annotations = Array.isArray(detail.annotations) ? detail.annotations : [];
    let collections = Array.isArray(detail.collections) ? detail.collections.map((item) => ({ ...item })) : [];

    let liked = Boolean(work.liked);
    let likeBusy = false;
    let bookmarkBusy = false;
    let downloadBusy = false;
    let downloaded = false;
    let translateOpen = false;

    page.textContent = '';
    const article = el('article', { class: 'read-detail' });

    // --- hero ------------------------------------------------------------------
    const resumeHref = read.openRoute(workId);
    heroEl = el('header', { class: 'hero hero-palette read-hero' });
    const poster = el('a', { class: 'hero-poster read-hero-poster', href: resumeHref, 'aria-label': `Read ${title}` });
    const currentPageIdx = Math.max(0, Math.floor(Number(progress?.page_idx) || 0));
    const coverCandidates = fixed
      ? hasProgress && currentPageIdx > 0
        ? [read.pageUrl(workId, currentPageIdx), work.cover_url, read.pageUrl(workId, 0)]
        : [work.cover_url, read.pageUrl(workId, 0)]
      : [work.cover_url];
    read.appendCoverImage(poster, coverCandidates, { alt: `Cover of ${title}`, fallbackText: initials(title) });

    const eyebrow = el('div', { class: 'read-hero-eyebrow' });
    eyebrow.appendChild(el('span', { class: 'read-pill read-pill--accent' }, kindLabel));
    eyebrow.appendChild(el('span', { class: 'read-pill' }, read.formatLabel(format)));
    eyebrow.appendChild(el('span', { class: 'read-pill' }, fixed ? 'Fixed-page reader' : 'Reflowable reader'));
    if (detail.series && detail.series.id !== undefined) {
      eyebrow.appendChild(
        el(
          'a',
          { class: 'read-pill read-pill--link', href: read.seriesRoute(detail.series.id) },
          icon('book', { size: 14 }),
          detail.series.title || 'Series',
        ),
      );
    }

    const metaParts = [];
    if (work.author) metaParts.push(work.author);
    if (work.year) metaParts.push(String(work.year));
    if (work.language) metaParts.push(String(work.language).toUpperCase());
    if (fixed && work.page_count) metaParts.push(`${work.page_count} pages`);
    if (!fixed && work.chapter_count) metaParts.push(`${work.chapter_count} chapters`);
    if (work.word_count) metaParts.push(`${Number(work.word_count).toLocaleString()} words`);

    const titleEl = el('h1', { class: 'hero-title read-hero-title' }, title);
    const subtitleEl = el('p', { class: 'hero-subtitle read-hero-subtitle' }, metaParts.join(' · ') || 'Read work');
    const bodyEl = el('div', { class: 'hero-body read-hero-main' }, eyebrow, titleEl, subtitleEl);

    const badges = el('div', { class: 'read-badge-row' });
    const completed = isWorkRead(work);
    if (completed) badges.appendChild(el('span', { class: 'read-pill read-pill--accent' }, icon('check', { size: 14 }), 'Read'));
    else if (progressPct > 0) badges.appendChild(el('span', { class: 'read-pill' }, `${formatPct(progressPct)} read`));
    if (liked) badges.appendChild(el('span', { class: 'read-pill read-pill--liked' }, 'Liked'));
    const downloadedPill = el('span', { class: 'read-pill read-pill--offline', id: 'read-downloaded-pill', hidden: true }, 'Downloaded');
    badges.appendChild(downloadedPill);
    if (badges.childElementCount) bodyEl.appendChild(badges);

    if (work.overview) bodyEl.appendChild(el('p', { class: 'hero-overview read-hero-overview' }, work.overview));

    if (tags.length) {
      const tagRow = el('div', { class: 'chip-row read-hero-tags' });
      for (const tag of tags.slice(0, 24)) {
        tagRow.appendChild(el('a', { class: 'chip', href: `/read/search?q=${encodeURIComponent(`@${tag}`)}` }, `@${tag}`));
      }
      bodyEl.appendChild(tagRow);
    }

    // --- actions -----------------------------------------------------------------
    const actions = el('div', { class: 'detail-actions read-hero-actions' });

    const resumeLabel = completed
      ? 'Read again'
      : hasProgress && progressPct > 0
        ? fixed
          ? `Continue P. ${(Number(progress?.page_idx) || 0) + 1} · ${Math.round(progressPct)}%`
          : `Continue Ch. ${(Number(progress?.chapter_idx) || 0) + 1} · ${Math.round(progressPct)}%`
        : hasProgress
          ? 'Resume'
          : 'Start reading';
    const identifyQuery = (detail.series && detail.series.title) || title;
    const openManualIdentify = () => openIdentifyDialog({
      kind: 'read_work',
      id: workId,
      title,
      initialQuery: identifyQuery,
      search: (q) => read.searchIdentify(workId, q),
      onApplied: () => load(),
    });
    let progressBusy = false;
    async function runProgressAction(action, successMsg) {
      if (progressBusy) return;
      progressBusy = true;
      try {
        await action();
        if (disposed) return;
        showSnackbar(successMsg, { variant: 'success' });
        clearHero();
        await renderDetail(detail);
      } catch (err) {
        if (!disposed) showSnackbar(read.errorMessage(err, 'Could not update reading progress.'), { variant: 'error' });
      } finally {
        progressBusy = false;
      }
    }

    const resumeBtn = splitLinkButton({
      href: resumeHref,
      label: resumeLabel,
      icon: 'read',
      variant: 'filled',
      id: 'read-resume',
      className: 'read-cta',
      menuLabel: 'Reading & metadata actions',
      menuItems: () => [
        {
          label: fixed ? 'Start from Page 1' : 'Start from Chapter 1',
          icon: 'read',
          onSelect: () => ctx.navigate(fixed ? read.openRoute(workId, { page: 0 }) : read.openRoute(workId, { chapter: 0 })),
        },
        ...(!completed && hasProgress
          ? [{ label: 'Reset Progress', icon: 'refresh', onSelect: () => { void runProgressAction(() => markWorkUnread(work), 'Reading progress cleared.'); } }]
          : []),
        { separator: true },
        { label: 'Identify / match metadata…', icon: 'edit', onSelect: openManualIdentify },
        ...(isAdminAuth(ctx)
          ? [{
              label: 'Metadata review queue',
              icon: 'search',
              onSelect: () => { if (typeof ctx.navigate === 'function') ctx.navigate('/admin/metadata'); },
            }]
          : []),
      ],
    });
    actions.appendChild(resumeBtn);

    const markReadBtn = button({
      id: 'read-mark-toggle',
      label: completed ? 'Read' : 'Mark read',
      icon: 'check',
      variant: completed ? 'tonal' : 'outlined',
      ariaLabel: completed ? `Mark ${title} as unread` : `Mark ${title} as read`,
      onClick: () => {
        void runProgressAction(
          () => (completed ? markWorkUnread(work) : markWorkRead(work)),
          completed ? 'Marked as unread.' : 'Marked as read.',
        );
      },
    });
    markReadBtn.setAttribute('aria-pressed', completed ? 'true' : 'false');
    actions.appendChild(markReadBtn);

    // Like/Liked is the leading action on the secondary split button; the
    // trailing chevron opens Translate, Download for offline, and Add to
    // collection. `menuItems` is re-evaluated on every open so labels/icons
    // reflect the latest `downloaded` / `downloadBusy` state.
    function downloadLabel() {
      if (downloadBusy) return downloaded ? 'Removing…' : 'Downloading…';
      return downloaded ? 'Remove download' : 'Download for offline';
    }

    const likeSplit = splitButton({
      label: liked ? 'Liked' : 'Like',
      icon: liked ? 'heart-filled' : 'heart',
      variant: 'outlined',
      id: 'read-like',
      menuLabel: 'More actions',
      onClick: () => { void toggleLike(); },
      menuItems: () => [
        { label: 'Translate', icon: 'translate', id: 'read-translate', onSelect: () => openTranslateDialog() },
        {
          label: downloadLabel(),
          icon: downloaded ? 'check' : 'download',
          id: 'read-download',
          disabled: downloadBusy,
          onSelect: () => { void toggleDownload(); },
        },
        { label: 'Add to collection', icon: 'collections', id: 'read-collection', onSelect: () => openCollectionDialog() },
      ],
    });
    likeSplit.mainBtn.setAttribute('aria-pressed', liked ? 'true' : 'false');
    actions.appendChild(likeSplit);

    bodyEl.appendChild(actions);

    const collectionChips = el('div', { class: 'chip-row read-hero-collections', id: 'read-hero-collections' });
    function renderCollectionChips() {
      collectionChips.textContent = '';
      if (!collections.length) {
        collectionChips.hidden = true;
        return;
      }
      collectionChips.hidden = false;
      collectionChips.appendChild(el('span', { class: 'read-filter-text' }, 'In collections:'));
      for (const collection of collections) {
        collectionChips.appendChild(el('a', { class: 'chip', href: `/read/collections/${encodeURIComponent(collection.id)}` }, collection.name || 'Collection'));
      }
    }
    renderCollectionChips();
    bodyEl.appendChild(collectionChips);

    heroEl.append(poster, bodyEl);
    article.appendChild(heroEl);

    // --- sections ------------------------------------------------------------------
    if (fixed) {
      const section = el('section', { class: 'read-detail-section', id: 'read-pages' });
      section.appendChild(el('h2', { class: 'read-detail-section-title' }, 'Pages'));
      const pages = Math.max(0, Number(work.page_count) || 0);
      section.appendChild(el('p', { class: 'read-subtle' }, `${pages} ${pages === 1 ? 'page' : 'pages'} · ${read.formatLabel(format)} fixed-page images. Use the reader’s zoom, spread and webtoon modes.`));
      article.appendChild(section);
    } else if (chapters.length) {
      const section = el('section', { class: 'read-detail-section', id: 'read-chapters' });
      section.appendChild(el('h2', { class: 'read-detail-section-title' }, 'Chapters'));
      const list = el('ol', { class: 'read-chapter-list' });
      for (const chapter of chapters) {
        const idx = Number.isFinite(Number(chapter.index)) ? Number(chapter.index) : 0;
        const current = !completed && progress && Number(progress.chapter_idx) === idx;
        const chRead = isChapterRead(work, idx);
        const words = Number(chapter.word_count) || 0;
        const link = el(
          'a',
          { class: `read-chapter-link${chRead ? ' is-read' : ''}`, href: read.openRoute(workId, { chapter: idx }), 'aria-current': current ? 'true' : undefined },
          el('span', { class: 'read-chapter-num' }, `Ch. ${idx + 1}`),
          el('span', { class: 'read-chapter-title' }, chapter.title || `Chapter ${idx + 1}`),
          chRead ? el('span', { class: 'read-pill' }, icon('check', { size: 12 }), 'Read') : null,
          chapter.has_translation ? el('span', { class: 'read-pill read-pill--accent' }, 'Translated') : null,
          words > 0 ? el('span', { class: 'read-chapter-meta' }, `${words.toLocaleString()} words`) : null,
        );
        const markUpToBtn = el(
          'button',
          {
            type: 'button',
            class: 'icon-btn read-chapter-mark',
            title: `Mark read up to chapter ${idx + 1}`,
            'aria-label': `Mark read up to chapter ${idx + 1}`,
            onClick: () => { void runProgressAction(() => markReadUpToChapter(work, idx, chapters.length), `Marked read up to chapter ${idx + 1}.`); },
          },
          icon('check', { size: 18 }),
        );
        list.appendChild(el('li', { class: 'read-chapter-row' }, link, markUpToBtn));
      }
      section.appendChild(list);
      article.appendChild(section);
    }

    // --- marks: bookmarks + annotations counts -----------------------------------------
    const marksSection = el('section', { class: 'read-detail-section', id: 'read-marks' });
    marksSection.appendChild(el('h2', { class: 'read-detail-section-title' }, 'Your marks'));
    marksSection.appendChild(
      el(
        'div',
        { class: 'read-marks-summary' },
        el('span', { class: 'read-pill' }, icon('bookmark', { size: 14 }), `Bookmarks: ${bookmarks.length}`),
        el('span', { class: 'read-pill' }, icon('edit', { size: 14 }), `Highlights & notes: ${annotations.length}`),
      ),
    );
    if (bookmarks.length) {
      const list = el('ul', { class: 'read-bookmark-mini-list' });
      for (const bookmark of bookmarks.slice(0, 6)) {
        const ch = Number(bookmark.chapter_idx) || 0;
        list.appendChild(
          el(
            'li',
            { class: 'read-bookmark-mini' },
            el('a', { class: 'read-bookmark-mini-label', href: read.openRoute(workId, { chapter: ch }) }, bookmark.label || `Chapter ${ch + 1}`),
            el('span', { class: 'read-bookmark-mini-meta' }, `Ch. ${ch + 1}${bookmark.pct ? ` · ${formatPct((Number(bookmark.pct) || 0) * 100)}` : ''}`),
          ),
        );
      }
      marksSection.appendChild(list);
    } else {
      marksSection.appendChild(el('p', { class: 'read-subtle' }, 'Bookmarks and highlights you add in the reader appear here.'));
    }
    article.appendChild(marksSection);

    if (detail.palette && typeof theme.applyCoverPalette === 'function') {
      try {
        theme.applyCoverPalette(heroEl, detail.palette);
      } catch {
        /* palette is decorative */
      }
    }

    page.appendChild(article);
    ctx.setTitle(title);

    // --- behaviour ----------------------------------------------------------------------
    function paintLike() {
      if (likeSplit && likeSplit.mainBtn) {
        likeSplit.mainBtn.replaceChildren(
          icon(liked ? 'heart-filled' : 'heart', { size: 18 }),
          el('span', {}, liked ? 'Liked' : 'Like'),
        );
        likeSplit.mainBtn.setAttribute('aria-pressed', liked ? 'true' : 'false');
        likeSplit.mainBtn.setAttribute('aria-label', liked ? `Remove like from ${title}` : `Like ${title}`);
      }
      const existing = badges.querySelector('.read-pill--liked');
      if (liked && !existing) badges.appendChild(el('span', { class: 'read-pill read-pill--liked' }, 'Liked'));
      if (!liked && existing) existing.remove();
    }

    async function toggleLike() {
      if (likeBusy) return;
      likeBusy = true;
      const previous = liked;
      liked = !liked;
      paintLike();
      try {
        const result = await read.setLike(workId, liked);
        liked = Boolean(result.liked);
        work.liked = liked;
        paintLike();
      } catch (err) {
        liked = previous;
        work.liked = liked;
        paintLike();
        showSnackbar(read.errorMessage(err, 'Could not update your like.'), { variant: 'error' });
      } finally {
        likeBusy = false;
      }
    }

    function paintDownload() {
      // The Actions menu reads `downloaded` / `downloadBusy` live when opened;
      // the hero pill is the persistent status indicator.
      downloadedPill.hidden = !downloaded;
    }

    async function toggleDownload() {
      if (downloadBusy) return;
      if (downloaded) {
        downloadBusy = true;
        paintDownload();
        try {
          await ledger.unmarkDownloaded(workId, 'read');
          downloaded = await ledger.isDownloaded(workId).catch(() => false);
          showSnackbar('Removed the offline download.', { variant: 'success' });
        } catch (err) {
          showSnackbar(read.errorMessage(err, 'Could not remove the offline download.'), { variant: 'error' });
        } finally {
          downloadBusy = false;
          paintDownload();
        }
        return;
      }
      await downloadForOffline();
    }

    async function downloadForOffline() {
      downloadBusy = true;
      paintDownload();
      let marked = false;
      let failedCount = 0;
      try {
        const manifest = await read.getPages(workId);
        const pages = Array.isArray(manifest?.pages) ? manifest.pages : [];
        const meta = {
          space: 'read',
          workId: work.id,
          title,
          author: work.author || '',
          format,
          kind: work.kind || 'manga',
          reader_kind: work.reader_kind || manifest?.reader_kind || (fixed ? 'fixed_page' : 'reflowable'),
          chapter_count: chapters.length || Number(work.chapter_count) || 0,
          page_count: pages.length || Number(work.page_count) || 0,
          cover_url: work.cover_url || null,
          palette_seed: work.palette_seed ?? null,
          series_title: work.series_title || null,
        };
        await ledger.cacheManifest(workId, manifest).catch(() => {});
        const downloadChunks = async (list, worker) => {
          const failures = [];
          for (let start = 0; start < list.length; start += 4) {
            const chunk = list.slice(start, start + 4);
            const results = await Promise.allSettled(chunk.map(worker));
            results.forEach((result, i) => {
              if (result.status === 'rejected') failures.push(chunk[i]);
            });
          }
          return failures;
        };
        if (fixed) {
          const indices = pages.map((_, idx) => idx);
          const failures = await downloadChunks(indices, async (idx) => {
            const blob = await read.fetchPageBlob(workId, idx);
            await ledger.putPage(workId, idx, blob);
          });
          failedCount = failures.length;
          if (indices.length && failedCount >= indices.length) {
            throw new Error('The pages could not be downloaded.');
          }
          if (failedCount > 0) {
            downloaded = await ledger.isDownloaded(workId).catch(() => false);
            showSnackbar(`Cached ${indices.length - failedCount}/${indices.length} pages; not marked as downloaded.`, { variant: 'info' });
            return;
          }
        } else {
          const list = chapters.length ? chapters.map((chapter) => Number(chapter.index)) : [0];
          const targetLang = await read.resolveTargetLanguage();
          const failures = await downloadChunks(list, async (idx) => {
            const chapter = await read.getChapter(workId, idx, { lang: targetLang, original: true });
            await ledger.cacheChapter(workId, idx, chapter);
          });
          failedCount = failures.length;
          if (list.length && failedCount >= list.length) {
            throw new Error('The chapters could not be downloaded.');
          }
        }
        const markedOk = await ledger.markDownloaded(workId, meta);
        if (markedOk === false) throw new Error('Offline storage is unavailable in this browser.');
        marked = true;
        downloaded = await ledger.isDownloaded(workId).catch(() => true);
        if (failedCount > 0) {
          showSnackbar(`Downloaded for offline (${failedCount} ${failedCount === 1 ? 'chapter was' : 'chapters were'} unavailable).`, {
            variant: 'info',
          });
        } else {
          showSnackbar('Downloaded for offline.', { variant: 'success' });
        }
      } catch (err) {
        if (marked) {
          try {
            await ledger.unmarkDownloaded(workId, 'read');
          } catch {
            /* best effort rollback */
          }
        }
        downloaded = await ledger.isDownloaded(workId).catch(() => false);
        showSnackbar(read.errorMessage(err, 'Could not download this work for offline reading.'), { variant: 'error' });
      } finally {
        downloadBusy = false;
        paintDownload();
      }
    }

    async function openTranslateDialog() {
      if (translateOpen) return;
      translateOpen = true;
      try {
        const prefs = await read.getTranslationPrefsSafe();
        const target = read.selectField({
          label: 'Target language',
          name: 'target_language',
          id: 'read-translate-target',
          value: prefs.target_language || 'en',
          options: read.LANGUAGE_OPTIONS,
        });
        const body = el(
          'div',
          { class: 'stack read-translate-dialog' },
          el(
            'p',
            { class: 'read-panel-subtitle' },
            `Provider: ${read.providerLabel(prefs.provider)}${prefs.endpoint ? ` · ${prefs.endpoint}` : ' · default endpoint'}`,
          ),
          el('p', { class: 'field-hint' }, 'A background job translates this work into the selected language. Track progress on the Translations page.'),
          target.wrapper,
          el('p', { class: 'field-hint' }, el('a', { href: '/read/translations' }, 'Open translations')),
        );
        const dialogApi = openDialog({
          title: `Translate “${title}”`,
          body,
          size: 'small',
          actions: [
            { label: 'Cancel', variant: 'tonal' },
            {
              label: 'Queue translation',
              variant: 'filled',
              closeOnClick: false,
              onClick: async (api) => {
                const dlg = api || dialogApi;
                try {
                  if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(true);
                  await read.createTranslationJob({
                    work_id: Number(workId),
                    target_language: target.select.value || prefs.target_language || 'en',
                    provider: prefs.provider || undefined,
                  });
                  if (dlg && typeof dlg.close === 'function') dlg.close();
                  showSnackbar('Translation queued', {
                    variant: 'success',
                    actionLabel: 'View jobs',
                    onAction: () => ctx.navigate('/read/translations'),
                  });
                } catch (err) {
                  showSnackbar(read.errorMessage(err, 'Could not queue translation.'), { variant: 'error' });
                } finally {
                  if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(false);
                }
              },
            },
          ],
        });
        return dialogApi;
      } finally {
        translateOpen = false;
      }
    }

    async function openCollectionDialog() {
      let allCollections = [];
      try {
        const result = await read.listCollections('read');
        allCollections = Array.isArray(result) ? result : [];
      } catch (err) {
        showSnackbar(read.errorMessage(err, 'Could not load your collections.'), { variant: 'error' });
        return;
      }
      const member = new Set(collections.map((item) => String(item.id)));
      const listEl = el('div', { class: 'read-collection-picker', id: 'read-collection-picker' });
      const nameField = read.textField({
        label: 'New collection',
        name: 'collection_name',
        id: 'read-collection-name',
        placeholder: 'e.g. Weekend reading',
        hint: 'Creates a new collection and adds this work to it.',
      });
      let busy = false;

      function syncChips() {
        collections = allCollections.filter((item) => member.has(String(item.id))).map((item) => ({ id: item.id, name: item.name }));
        detail.collections = collections;
        renderCollectionChips();
      }

      function renderList() {
        listEl.textContent = '';
        if (!allCollections.length) {
          listEl.appendChild(el('p', { class: 'field-hint' }, 'No collections yet. Create one below.'));
          return;
        }
        for (const collection of allCollections) {
          const isMember = member.has(String(collection.id));
          const count = Number(collection.entry_count) || 0;
          listEl.appendChild(
            el(
              'div',
              { class: 'read-list-row' },
              el(
                'div',
                { class: 'read-list-row-main' },
                el('span', { class: 'read-list-row-title' }, collection.name || 'Collection'),
                el('span', { class: 'read-list-row-sub' }, `${count} ${count === 1 ? 'work' : 'works'}`),
              ),
              el(
                'div',
                { class: 'read-list-row-actions' },
                button({
                  label: isMember ? 'Remove' : 'Add',
                  icon: isMember ? 'check' : 'plus',
                  variant: isMember ? 'tonal' : 'outlined',
                  className: 'read-collection-toggle',
                  ariaLabel: isMember ? `Remove from ${collection.name}` : `Add to ${collection.name}`,
                  onClick: () => toggleMembership(collection),
                }),
              ),
            ),
          );
        }
      }

      async function toggleMembership(collection) {
        if (busy) return;
        busy = true;
        const isMember = member.has(String(collection.id));
        try {
          if (isMember) {
            await read.removeFromCollection(collection.id, workId);
            member.delete(String(collection.id));
            showSnackbar(`Removed from ${collection.name}`, { variant: 'success' });
          } else {
            await read.addToCollection(collection.id, workId);
            member.add(String(collection.id));
            showSnackbar(`Added to ${collection.name}`, { variant: 'success' });
          }
          syncChips();
          renderList();
        } catch (err) {
          showSnackbar(read.errorMessage(err, 'Could not update the collection.'), { variant: 'error' });
        } finally {
          busy = false;
        }
      }

      async function createAndAdd() {
        if (busy) return;
        const name = nameField.input.value.trim();
        if (!name) {
          nameField.input.focus();
          showSnackbar('Enter a name for the new collection.', { variant: 'error' });
          return;
        }
        busy = true;
        try {
          const created = await read.createCollection(name, 'read');
          if (created && created.id !== undefined) {
            allCollections = [...allCollections, created];
            await read.addToCollection(created.id, workId);
            member.add(String(created.id));
            nameField.input.value = '';
            syncChips();
            renderList();
            showSnackbar(`Added to ${created.name || name}`, { variant: 'success' });
          }
        } catch (err) {
          showSnackbar(read.errorMessage(err, 'Could not create the collection.'), { variant: 'error' });
        } finally {
          busy = false;
        }
      }

      renderList();
      const createRow = el(
        'div',
        { class: 'read-collection-create' },
        nameField.wrapper,
        el('div', { class: 'read-form-actions' }, button({ label: 'Create & add', icon: 'plus', variant: 'tonal', id: 'read-collection-create', onClick: () => createAndAdd() })),
      );
      const body = el(
        'div',
        { class: 'stack' },
        el('p', { class: 'field-hint' }, 'Add or remove this work in your Read collections.'),
        listEl,
        createRow,
      );
      const dialogApi = openDialog({
        title: 'Collections',
        body,
        size: 'medium',
        actions: [{ label: 'Done', variant: 'filled' }],
      });
      return dialogApi;
    }

    // Initial offline-download state (preload once).
    downloaded = await ledger.isDownloaded(workId).catch(() => false);
    if (!disposed) {
      paintDownload();
      if (disposed) return;
    }
  }

  await load();

  ctx.onDispose(() => {
    disposed = true;
    clearHero();
    if (guard) {
      try { guard(); } catch { /* ignore */ }
    }
  });
}

export default { mount };
