// Vundabar Read Extended — “New translation” dialog.
// Pick a library → one of its works → optional chapter index; target language
// and provider default to the saved translation preferences. Queues the job via
// `POST /api/v1/read/translations/jobs` and notifies the caller to refresh.

import { el, openDialog, showSnackbar } from '../../core/components.js';
import * as read from './api_read.js';

export function createNewTranslationOpener({ getPrefs, isPrefsLoaded, loadPrefs, onQueued, recordWorkTitles, isDisposed }) {
  let newDialogOpen = false;
  async function openNewTranslationDialog() {
    if (newDialogOpen) return;
    newDialogOpen = true;
    let dialogApi = null;
    const prefs = getPrefs();
    try {
      if (!isPrefsLoaded()) {
        try {
          await loadPrefs();
        } catch {
          /* defaults are fine */
        }
      }
      let libraries = [];
      try {
        const result = await read.getLibraries();
        libraries = Array.isArray(result) ? result : [];
      } catch (err) {
        newDialogOpen = false;
        showSnackbar(read.errorMessage(err, 'Could not load your libraries.'), { variant: 'error' });
        return;
      }
      if (!libraries.length) {
        newDialogOpen = false;
        showSnackbar('No Read libraries are available for your account.', { variant: 'error' });
        return;
      }
      if (isDisposed()) {
        newDialogOpen = false;
        return;
      }

      const errorEl = el('p', { class: 'read-inline-error', id: 'new-translation-error', role: 'alert', hidden: true });
      // Prefer a library that can hold reflowable works (novels/books) so the
      // dialog opens on a useful work list; manga-only libraries have nothing
      // to translate and are filtered out of the work select below.
      const preferredLibrary =
        libraries.find((library) => library && String(library.kind || '').toLowerCase() !== 'manga') || libraries[0];
      const libraryField = read.selectField({
        id: 'new-translation-library',
        name: 'library_id',
        label: 'Library',
        value: String(preferredLibrary.id),
        options: libraries.map((library) => ({ value: String(library.id), label: library.name || `Library #${library.id}` })),
      });
      const workField = read.selectField({
        id: 'new-translation-work',
        name: 'work_id',
        label: 'Work',
        value: '',
        options: [],
        includeEmpty: 'Select a work…',
        hint: 'Reflowable works from the selected library (first 50, sorted by title); fixed-page manga/comics cannot be translated.',
      });
      const chapterField = read.textField({
        id: 'new-translation-chapter',
        name: 'chapter_idx',
        label: 'Chapter index (optional)',
        type: 'number',
        value: '',
        placeholder: 'All chapters',
        min: 0,
        step: 1,
        hint: 'Leave blank to translate every chapter; 0 is the first chapter.',
      });
      const targetFieldNew = read.selectField({
        id: 'new-translation-target',
        name: 'target_language',
        label: 'Target language',
        value: prefs.target_language || 'en',
        options: read.LANGUAGE_OPTIONS,
      });
      const providerFieldNew = read.selectField({
        id: 'new-translation-provider',
        name: 'provider',
        label: 'Provider override (optional)',
        value: '',
        includeEmpty: 'Auto (use language rules / default)',
        options: read.TRANSLATION_PROVIDERS,
      });

      let worksForLibrary = [];
      let worksSeq = 0;
      let worksLoading = false;

      function showError(message) {
        errorEl.textContent = message;
        errorEl.hidden = false;
      }
      function clearError() {
        errorEl.hidden = true;
        errorEl.textContent = '';
      }

      function fillWorks() {
        workField.select.textContent = '';
        workField.select.appendChild(el('option', { value: '' }, worksLoading ? 'Loading works…' : 'Select a work…'));
        for (const work of worksForLibrary) {
          const label = `${work.title || 'Untitled'}${work.author ? ` · ${work.author}` : ''}`;
          workField.select.appendChild(el('option', { value: String(work.id) }, label));
          recordWorkTitles(work);
        }
        workField.select.disabled = worksLoading || !worksForLibrary.length;
        if (!worksLoading && !worksForLibrary.length) {
          workField.select.appendChild(el('option', { value: '' }, 'No reflowable works in this library — choose another library'));
        }
      }

      async function loadWorksFor(libraryId) {
        const token = ++worksSeq;
        worksLoading = true;
        worksForLibrary = [];
        fillWorks();
        try {
          const page = await read.getLibraryWorks(libraryId, { sort: 'title', order: 'asc', limit: 50 });
          if (isDisposed() || token !== worksSeq) return;
          const allWorks = Array.isArray(page && page.works) ? page.works : [];
          // Only reflowable works have chapters to translate; fixed-page works
          // are rejected by the server (`work has no reflowable chapters`).
          worksForLibrary = allWorks.filter((work) => work && String(work.reader_kind || '') !== 'fixed_page');
          worksLoading = false;
          fillWorks();
        } catch (err) {
          if (isDisposed() || token !== worksSeq) return;
          worksForLibrary = [];
          worksLoading = false;
          fillWorks();
          showError(read.errorMessage(err, 'Could not load works for this library.'));
        }
      }

      libraryField.select.addEventListener('change', () => {
        void loadWorksFor(libraryField.select.value);
      });

      const body = el(
        'div',
        { class: 'stack' },
        el('p', { class: 'field-hint' }, 'Pick a work from an accessible Read library. The job runs in the background and the translated chapters become available in the reader. Defaults come from your provider preferences.'),
        el('div', { class: 'read-form-grid' }, libraryField.wrapper, workField.wrapper),
        el('div', { class: 'read-form-grid' }, chapterField.wrapper, targetFieldNew.wrapper, providerFieldNew.wrapper),
        errorEl,
      );
      dialogApi = openDialog({
        title: 'New translation',
        body,
        size: 'medium',
        actions: [
          { label: 'Cancel', variant: 'tonal' },
          {
            label: 'Queue translation',
            variant: 'filled',
            id: 'new-translation-submit',
            closeOnClick: false,
            onClick: async (api) => {
              const dlg = api || dialogApi;
              clearError();
              const workId = workField.select.value;
              if (!workId) {
                showError('Select a work to translate.');
                return;
              }
              const chapterRaw = chapterField.input.value.trim();
              let chapterIdx;
              if (chapterRaw !== '') {
                const parsed = Number(chapterRaw);
                if (!Number.isInteger(parsed) || parsed < 0) {
                  showError('Chapter index must be a non-negative whole number (0 = first chapter), or leave it blank for all chapters.');
                  return;
                }
                chapterIdx = parsed;
              }
              const payload = {
                work_id: Number(workId),
                target_language: targetFieldNew.select.value || prefs.target_language || 'en',
              };
              if (providerFieldNew.select.value) payload.provider = providerFieldNew.select.value;
              if (chapterIdx !== undefined) payload.chapter_idx = chapterIdx;
              try {
                if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(true);
                await read.createTranslationJob(payload);
                if (dlg && typeof dlg.close === 'function') dlg.close();
                showSnackbar('Translation queued', { variant: 'success' });
                if (typeof onQueued === 'function') onQueued();
              } catch (err) {
                const message = read.errorMessage(err, 'Could not queue the translation job.');
                showError(message);
                showSnackbar(message, { variant: 'error' });
              } finally {
                if (dlg && typeof dlg.setBusy === 'function') dlg.setBusy(false);
              }
            },
          },
        ],
        onClose: () => {
          newDialogOpen = false;
        },
      });
      await loadWorksFor(libraryField.select.value);
    } catch (err) {
      newDialogOpen = false;
      if (dialogApi) {
        try {
          dialogApi.close();
        } catch {
          /* ignore */
        }
      }
      showSnackbar(read.errorMessage(err, 'Could not open the new translation dialog.'), { variant: 'error' });
    }
  }


  return openNewTranslationDialog;
}
