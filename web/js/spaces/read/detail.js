// Vundabar Read Space — Work detail (`/read/work/:id`).
//
// Hero with scoped cover-derived HCT palette (`theme.applyCoverPalette` on the
// hero boundary; cleared on dispose), Read/Resume CTA → `/read/open/:id`, Like
// heart toggle, Translate action (queues a translation job + snackbar link),
// Add to collection dialog, Download-for-offline toggle (manifest + chapters /
// pages cached in the ledger), chapter/page list, bookmark & annotation counts
// and a bookmark jump list.

import {
  el,
  button,
  chip,
  errorState,
  formatDate,
  formatPct,
  icon,
  linkButton,
  openDialog,
  renderSkeleton,
  showSnackbar,
  splitLinkButton,
} from '../../core/components.js';
import { openIdentifyDialog } from '../../core/identify_dialog.js';
import { ledger } from '../../core/offline_ledger.js';
import * as theme from '../../core/theme.js';
import * as read from './api_read.js';
import { isChapterRead, isWorkRead, markReadUpToChapter, markWorkRead, markWorkUnread } from './read_actions.js';

function initials(title) {
  const words = String(title || '')
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (!words.length) return 'Read';
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
}

function setButtonLabel(btn, text) {
  if (!btn) return;
  const label = btn.querySelector('.btn-label');
  if (label) label.textContent = text;
  else btn.textContent = text;
}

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
    heroEl = el('header', { class: 'hero hero-palette read-hero' });
    const poster = el('div', { class: 'hero-poster read-hero-poster' });
    if (work.cover_url) {
      poster.appendChild(el('img', { src: work.cover_url, alt: `Cover of ${title}`, loading: 'eager', decoding: 'async' }));
    } else {
      poster.appendChild(el('div', { class: 'read-hero-monogram', 'aria-hidden': 'true' }, initials(title)));
    }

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
    if (liked) badges.appendChild(el('span', { class: 'read-pill' }, 'Liked'));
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

    const resumeHref = read.openRoute(workId);
    const resumeLabel = hasProgress ? 'Resume' : 'Read';
    const identifyQuery = (detail.series && detail.series.title) || title;
    const openManualIdentify = () => openIdentifyDialog({
      kind: 'read_work',
      id: workId,
      title,
      initialQuery: identifyQuery,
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
      label: completed ? 'Read again' : resumeLabel,
      icon: 'read',
      variant: 'filled',
      id: 'read-resume',
      className: 'read-cta',
      menuLabel: 'Reading & metadata actions',
      menuItems: () => [
        { label: 'Mark as Read', icon: 'check', onSelect: () => { void runProgressAction(() => markWorkRead(work), 'Marked as read.'); } },
        { label: completed ? 'Mark as Unread' : 'Reset Progress', icon: 'refresh', onSelect: () => { void runProgressAction(() => markWorkUnread(work), completed ? 'Marked as unread.' : 'Reading progress cleared.'); } },
        { separator: true },
        {
          label: 'Review / match metadata',
          icon: 'search',
          onSelect: () => {
            if (ctx.auth && ctx.auth.role === 'admin' && typeof ctx.navigate === 'function') ctx.navigate('/admin/metadata');
            else openManualIdentify();
          },
        },
        { label: 'Manual identify / lock…', icon: 'edit', onSelect: openManualIdentify },
      ],
    });
    actions.appendChild(resumeBtn);

    actions.appendChild(
      button({
        label: completed ? 'Mark unread' : 'Mark as Read',
        icon: completed ? 'refresh' : 'check',
        variant: 'outlined',
        id: 'read-mark-read',
        onClick: () => {
          void runProgressAction(
            () => (completed ? markWorkUnread(work) : markWorkRead(work)),
            completed ? 'Marked as unread.' : 'Marked as read.',
          );
        },
      }),
    );

    const likeBtn = button({
      label: liked ? 'Liked' : 'Like',
      icon: liked ? 'heart-filled' : 'heart',
      variant: liked ? 'tonal' : 'outlined',
      id: 'read-like',
      onClick: () => toggleLike(),
    });
    likeBtn.setAttribute('aria-pressed', liked ? 'true' : 'false');
    actions.appendChild(likeBtn);

    const translateBtn = button({
      label: 'Translate',
      icon: 'translate',
      variant: 'outlined',
      id: 'read-translate',
      onClick: () => openTranslateDialog(),
    });
    actions.appendChild(translateBtn);

    const collectionBtn = button({
      label: 'Add to collection',
      icon: 'collections',
      variant: 'outlined',
      id: 'read-collection',
      onClick: () => openCollectionDialog(),
    });
    actions.appendChild(collectionBtn);

    const downloadBtn = button({
      label: 'Download for offline',
      icon: 'download',
      variant: 'outlined',
      id: 'read-download',
      onClick: () => toggleDownload(),
    });
    actions.appendChild(downloadBtn);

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
      section.appendChild(el('div', { class: 'read-actions' }, linkButton({ href: resumeHref, label: hasProgress ? 'Resume reading' : 'Read now', icon: 'read', variant: 'tonal' })));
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
      likeBtn.setAttribute('aria-pressed', liked ? 'true' : 'false');
      likeBtn.setAttribute('aria-label', liked ? 'Remove this work from your likes' : 'Like this work');
      likeBtn.classList.toggle('btn--tonal', liked);
      likeBtn.classList.toggle('btn--outlined', !liked);
      setButtonLabel(likeBtn, liked ? 'Liked' : 'Like');
      const use = likeBtn.querySelector('use');
      if (use) use.setAttribute('href', liked ? '#icon-heart-filled' : '#icon-heart');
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
        paintLike();
      } catch (err) {
        liked = previous;
        paintLike();
        showSnackbar(read.errorMessage(err, 'Could not update your like.'), { variant: 'error' });
      } finally {
        likeBusy = false;
      }
    }

    function paintDownload() {
      const label = downloadBusy
        ? downloaded
          ? 'Removing…'
          : 'Downloading…'
        : downloaded
          ? 'Remove download'
          : 'Download for offline';
      setButtonLabel(downloadBtn, label);
      const use = downloadBtn.querySelector('use');
      if (use) use.setAttribute('href', downloaded ? '#icon-check' : '#icon-download');
      downloadBtn.dataset.downloaded = downloaded ? 'true' : 'false';
      downloadBtn.setAttribute('aria-pressed', downloaded ? 'true' : 'false');
      downloadBtn.disabled = downloadBusy;
      downloadBtn.classList.toggle('is-busy', downloadBusy);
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
      let failedChapters = 0;
      try {
        const manifest = await read.getPages(workId);
        const meta = {
          space: 'read',
          workId: work.id,
          title,
          author: work.author || '',
          format,
          kind: work.kind || 'manga',
          reader_kind: work.reader_kind || manifest?.reader_kind || (fixed ? 'fixed_page' : 'reflowable'),
          chapter_count: chapters.length || Number(work.chapter_count) || 0,
          page_count: Number(work.page_count) || 0,
          cover_url: work.cover_url || null,
          palette_seed: work.palette_seed ?? null,
          series_title: work.series_title || null,
        };
        const markedOk = await ledger.markDownloaded(workId, meta);
        if (markedOk === false) throw new Error('Offline storage is unavailable in this browser.');
        marked = true;
        await ledger.cacheManifest(workId, manifest).catch(() => {});
        if (fixed) {
          const pages = Array.isArray(manifest?.pages) ? manifest.pages : [];
          if (pages.length) {
            const around = new Set([0]);
            const resumeIdx = progress && Number.isFinite(Number(progress.page_idx)) ? Number(progress.page_idx) : 0;
            for (const offset of [0, 1, -1]) {
              around.add(Math.max(0, Math.min(pages.length - 1, resumeIdx + offset)));
            }
            const results = await Promise.allSettled(
              [...around].map(async (idx) => {
                const blob = await read.fetchPageBlob(workId, idx);
                await ledger.putPage(workId, idx, blob);
              }),
            );
            if (results.every((result) => result.status === 'rejected')) {
              throw new Error('The first pages could not be downloaded.');
            }
          }
        } else {
          const list = chapters.length ? chapters.map((chapter) => Number(chapter.index)) : [0];
          const targetLang = await read.resolveTargetLanguage();
          const failures = [];
          for (let start = 0; start < list.length; start += 4) {
            const chunk = list.slice(start, start + 4);
            const results = await Promise.allSettled(
              chunk.map(async (idx) => {
                const chapter = await read.getChapter(workId, idx, { lang: targetLang, original: true });
                await ledger.cacheChapter(workId, idx, chapter);
              }),
            );
            results.forEach((result) => {
              if (result.status === 'rejected') failures.push(chunk[0]);
            });
          }
          failedChapters = failures.length;
          if (list.length && failedChapters >= list.length) {
            throw new Error('The chapters could not be downloaded.');
          }
        }
        downloaded = await ledger.isDownloaded(workId).catch(() => true);
        if (failedChapters > 0) {
          showSnackbar(`Downloaded for offline (${failedChapters} ${failedChapters === 1 ? 'chapter was' : 'chapters were'} unavailable).`, {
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
