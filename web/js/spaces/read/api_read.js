// Vundabar Read Space — typed API wrappers, URL helpers and small shared view
// helpers for the Read views, AO3 hub, translations page and both readers.
//
// Transport only: every wrapper delegates to `core/api.js` (which resolves CSRF
// cookies, Bearer keys, the error envelope → `ApiError`, and 401 handling).
// Endpoints follow docs/impl-contract.md §3:
//   GET  /api/v1/read/home
//   GET  /api/v1/read/libraries
//   GET  /api/v1/read/libraries/:id/works | facets
//   GET  /api/v1/read/works/:id | series/:id | works/:id/neighbors
//   GET  /api/v1/read/works/:id/pages | pages/:idx | chapters/:idx
//   POST /api/v1/read/works/:id/progress | like
//   GET  /api/v1/read/likes | history | continue
//   GET/POST /api/v1/read/works/:id/bookmarks, DELETE /api/v1/read/bookmarks/:id
//   GET/POST /api/v1/read/works/:id/annotations, PATCH/DELETE /api/v1/read/annotations/:id
//   GET  /api/v1/read/works/:id/identify, POST .../identify/apply
//   GET/POST/DELETE /api/v1/read/ao3/session, POST .../session/handoff
//   GET  /api/v1/read/ao3/search, GET /api/v1/read/ao3/works/:ao3Id,
//   POST /api/v1/read/ao3/works/:ao3Id/import
//   GET/PUT /api/v1/read/translations/prefs
//   GET/POST /api/v1/read/translations/jobs, POST .../jobs/:id/cancel|retry
//   GET  /api/v1/read/translations/audit
//   GET  /api/v1/read/artwork/:id/:kind
//   GET  /api/v1/read/works/:id/resources/*path
//   shared: /api/v1/collections, /api/v1/search?space=read

import {
  addToCollection as coreAddToCollection,
  api,
  createCollection as coreCreateCollection,
  deleteCollection,
  encodeSeg as seg,
  errorMessage,
  getCollection,
  listCollections as coreListCollections,
  removeFromCollection,
  toQuery,
} from '../../core/api.js';
import { clampPct, el, mediaCard, tabs } from '../../core/components.js';
import { nextId } from '../../core/dom.js';

export { deleteCollection, errorMessage, getCollection, removeFromCollection, toQuery };

export const READ = '/api/v1/read';
export const COLLECTIONS = '/api/v1/collections';
export const SEARCH = '/api/v1/search';

// --- URL helpers ------------------------------------------------------------

/** Same-origin URL for one fixed-page image (`GET /read/works/:id/pages/:idx`). */
export function pageUrl(workId, pageIdx) {
  return `${READ}/works/${seg(workId)}/pages/${seg(pageIdx)}`;
}

/**
 * Append a CSP-safe cover `<img>` with ordered fallback URLs behind a monogram.
 * When every URL fails (or none exist), the monogram remains visible cleanly.
 */
export function appendCoverImage(container, urls, { alt = '', fallbackText = '', loading = 'eager' } = {}) {
  const candidates = [];
  for (const raw of urls) {
    if (typeof raw === 'string' && raw && !candidates.includes(raw)) candidates.push(raw);
  }
  const fallback = el('div', { class: 'read-hero-monogram', 'aria-hidden': 'true' }, fallbackText);
  container.appendChild(fallback);
  if (!candidates.length) return;
  let idx = 0;
  const img = el('img', { src: candidates[0], alt, loading, decoding: 'async' });
  img.addEventListener('load', () => { fallback.hidden = true; });
  img.addEventListener('error', () => {
    idx += 1;
    if (idx < candidates.length) img.src = candidates[idx];
    else { img.hidden = true; fallback.hidden = false; }
  });
  container.appendChild(img);
}

/** Same-origin artwork URL (`GET /read/artwork/:id/:kind`); `kind` = cover|backdrop. */
export function coverUrl(id, kind = 'cover') {
  const k = kind === 'backdrop' ? 'backdrop' : 'cover';
  return `${READ}/artwork/${seg(id)}/${k}`;
}

/** Same-origin URL for an EPUB/FB2 resource, path segments encoded safely. */
export function resourceUrl(workId, path) {
  const clean = String(path ?? '')
    .replace(/^\/+/, '')
    .split('/')
    .filter((part) => part !== '' && part !== '.' && part !== '..')
    .map(seg)
    .join('/');
  return `${READ}/works/${seg(workId)}/resources/${clean}`;
}

/** Same-origin chapter-content URL (`GET /read/works/:id/chapters/:idx`). */
export function chapterUrl(workId, idx, { lang, original } = {}) {
  const query = {};
  if (lang) query.lang = lang;
  if (original) query.original = 1;
  return `${READ}/works/${seg(workId)}/chapters/${seg(idx)}${toQuery(query)}`;
}

export function workRoute(workId) {
  return `/read/work/${seg(workId)}`;
}

export function seriesRoute(seriesId) {
  return `/read/series/${seg(seriesId)}`;
}

export function libraryRoute(libraryId) {
  return `/read/library/${seg(libraryId)}`;
}

/** Reader route: `/read/open/:id` plus optional `?chapter=`, `?page=`, `?pos=` params. */
export function openRoute(workId, params = {}) {
  return `/read/open/${seg(workId)}${toQuery(params)}`;
}

/** `progress_pct` is 0..100; `progress.pct` is a 0..1 fraction (defensive fallback). */
export function workPct(work) {
  if (work && typeof work.progress_pct === 'number' && Number.isFinite(work.progress_pct)) {
    return clampPct(work.progress_pct, { decimals: 1 });
  }
  const progress = work && work.progress;
  if (progress && typeof progress.pct === 'number' && Number.isFinite(progress.pct)) {
    return clampPct(progress.pct <= 1 ? progress.pct * 100 : progress.pct, { decimals: 1 });
  }
  return 0;
}

/** Label for a `ReadWorkKind` wire value. */
export function workKindLabel(kind) {
  switch (String(kind || '').toLowerCase()) {
    case 'manga':
      return 'Manga';
    case 'comic':
      return 'Comic';
    case 'novel':
      return 'Novel';
    case 'book':
      return 'Book';
    case 'ao3':
      return 'AO3';
    default:
      return 'Read';
  }
}

/** Label for a `ReadFormat` wire value. */
export function formatLabel(format) {
  switch (String(format || '').toLowerCase()) {
    case 'cbz':
      return 'CBZ';
    case 'cbr':
      return 'CBR';
    case 'cb7':
      return 'CB7';
    case 'pdf':
      return 'PDF';
    case 'djvu':
      return 'DjVu';
    case 'epub':
      return 'EPUB';
    case 'fb2':
      return 'FB2';
    case 'mobi':
      return 'MOBI';
    case 'html':
      return 'HTML';
    case 'txt':
      return 'TXT';
    case 'docx':
      return 'DOCX';
    case 'rtf':
      return 'RTF';
    case 'ao3':
      return 'AO3';
    default:
      return format ? String(format).toUpperCase() : 'Read';
  }
}

export function isFixedPageKind(work) {
  if (!work) return false;
  if (work.reader_kind) return work.reader_kind === 'fixed_page';
  return ['cbz', 'cbr', 'cb7', 'pdf', 'djvu'].includes(String(work.format || '').toLowerCase());
}

/** Current connection state (`'online' | 'offline'`) from core api, when available. */
export function connectionState() {
  try {
    return typeof api.getConnectionState === 'function' ? api.getConnectionState() : 'online';
  } catch {
    return 'online';
  }
}

/** True when the shell currently considers the server unreachable. */
export function isOffline() {
  return connectionState() === 'offline';
}

/** True when `error` looks like a transport/offline failure rather than an HTTP error. */
export function isNetworkError(error) {
  if (!error) return true;
  if (typeof error.status === 'number' && error.status > 0) return false;
  const code = String(error.code || '');
  return code === 'network_error' || code === 'offline' || code === 'timeout' || !error.status;
}

// --- Home & libraries -------------------------------------------------------

/** `GET /read/home` → ReadHomeDto `{libraries, continue_reading, recently_added}`. */
export function getHome() {
  return api.get(`${READ}/home`);
}

/** `GET /read/libraries` → LibraryDto[] (ACL-filtered Read libraries). */
export function getLibraries() {
  return api.get(`${READ}/libraries`);
}

/**
 * `GET /read/libraries/:id/works` → ReadWorksPage `{library, works, page, next_cursor}`.
 * `query`: `{sort, order, unread, tag, author, kind, q, limit, cursor}`.
 */
export function getLibraryWorks(libraryId, query = {}) {
  return api.get(`${READ}/libraries/${seg(libraryId)}/works${toQuery(query)}`);
}

/**
 * `GET /read/libraries/:id/series` → ReadSeriesPage `{library, series}`.
 * `query`: `{q, tag}`.
 */
export function getLibrarySeries(libraryId, query = {}) {
  return api.get(`${READ}/libraries/${seg(libraryId)}/series${toQuery(query)}`);
}

/** `GET /read/libraries/:id/facets` → ReadFacetsDto `{tags, years, authors, kinds}`. */
export function getFacets(libraryId) {
  return api.get(`${READ}/libraries/${seg(libraryId)}/facets`);
}

// --- Work & series detail ---------------------------------------------------

/** `GET /read/works/:id` → ReadWorkDetail. */
export function getWork(workId) {
  return api.get(`${READ}/works/${seg(workId)}`);
}

/** `GET /read/series/:id` → ReadSeriesDetail. */
export function getSeries(seriesId) {
  return api.get(`${READ}/series/${seg(seriesId)}`);
}

/** `GET /read/works/:id/neighbors` → NeighborsDto `{prev_work, next_work, index, total}`. */
export function getNeighbors(workId) {
  return api.get(`${READ}/works/${seg(workId)}/neighbors`);
}

// --- User state mutations (write scope + CSRF handled by core api) -----------

/** `POST /read/works/:id/progress` `{chapter_idx?, block_idx?, char_offset?, pct?, page_idx?}` → ReadProgressDto. */
export function updateProgress(workId, payload) {
  return api.post(`${READ}/works/${seg(workId)}/progress`, payload);
}

/** `DELETE /read/works/:id/progress` → `{ok:true}` (clears progress / marks unread). */
export function clearProgress(workId) {
  return api.del(`${READ}/works/${seg(workId)}/progress`);
}

/** `POST /read/works/:id/like` `{liked}` → `{liked}` (or `{ok:true}`; caller keeps intended state). */
export async function setLike(workId, liked) {
  const wanted = Boolean(liked);
  const result = await api.post(`${READ}/works/${seg(workId)}/like`, { liked: wanted });
  if (result && typeof result.liked === 'boolean') return { liked: result.liked };
  return { liked: wanted };
}

/**
 * Toggle a work's liked state and mirror the server's answer onto the card
 * object (`work.liked`). Throws on API failure so views can surface a snackbar.
 */
export async function likeWork(work, next) {
  const result = await setLike(work.id, next);
  if (work && typeof work === 'object') work.liked = Boolean(result.liked);
  return Boolean(result.liked);
}

/** `GET /read/likes` → ReadListDto `{works, page}`. */
export function getLikes(params = {}) {
  return api.get(`${READ}/likes${toQuery(params)}`);
}

/** `GET /read/history` → ReadListDto `{works, page}`. */
export function getHistory(params = {}) {
  return api.get(`${READ}/history${toQuery(params)}`);
}

/** `GET /read/continue` → ReadListDto `{works, page}`. */
export function getContinue(params = {}) {
  return api.get(`${READ}/continue${toQuery(params)}`);
}

// --- Bookmarks --------------------------------------------------------------

/** `GET /read/works/:id/bookmarks` → BookmarkDto[]. */
export function getBookmarks(workId) {
  return api.get(`${READ}/works/${seg(workId)}/bookmarks`);
}

/** `POST /read/works/:id/bookmarks` `{chapter_idx?, block_idx?, char_offset?, pct?, label?}` → BookmarkDto. */
export function addBookmark(workId, payload) {
  return api.post(`${READ}/works/${seg(workId)}/bookmarks`, payload);
}

/** `DELETE /read/bookmarks/:id` → `{ok:true}`. */
export function deleteBookmark(bookmarkId) {
  return api.del(`${READ}/bookmarks/${seg(bookmarkId)}`);
}

// --- Annotations / highlights ------------------------------------------------

/** `GET /read/works/:id/annotations` → AnnotationDto[]. */
export function getAnnotations(workId) {
  return api.get(`${READ}/works/${seg(workId)}/annotations`);
}

/** `POST /read/works/:id/annotations` → AnnotationDto. */
export function addAnnotation(workId, payload) {
  return api.post(`${READ}/works/${seg(workId)}/annotations`, payload);
}

/** `PATCH /read/annotations/:id` `{note?, color?}` → AnnotationDto. */
export function updateAnnotation(annotationId, payload) {
  return api.patch(`${READ}/annotations/${seg(annotationId)}`, payload);
}

/** `DELETE /read/annotations/:id` → `{ok:true}`. */
export function deleteAnnotation(annotationId) {
  return api.del(`${READ}/annotations/${seg(annotationId)}`);
}

// --- Page manifest & chapter content ----------------------------------------

/** `GET /read/works/:id/pages` → PageManifestDto. */
export function getPages(workId) {
  return api.get(`${READ}/works/${seg(workId)}/pages`);
}

/**
 * `GET /read/works/:id/chapters/:idx` → ReadChapterContent.
 * Pass `{lang, original:true}` to request a cached translation plus the
 * original HTML for the in-reader Original/Translated toggle.
 */
export function getChapter(workId, idx, { lang, original = false, signal } = {}) {
  return api.get(chapterUrl(workId, idx, { lang, original }), signal ? { signal } : {});
}

/** Raw same-origin image bytes for a fixed page (throws on non-2xx). */
export async function fetchPageBlob(workId, pageIdx, { signal } = {}) {
  const response = await fetch(pageUrl(workId, pageIdx), {
    credentials: 'same-origin',
    signal,
  });
  if (!response.ok) {
    const error = new Error(`Page ${pageIdx + 1} could not be loaded (HTTP ${response.status}).`);
    error.status = response.status;
    throw error;
  }
  return response.blob();
}

// --- Manual identify ---------------------------------------------------------

/** `GET /read/works/:id/identify?q=...` → IdentifySearchResponse. */
export function searchIdentify(workId, q) {
  return api.get(`${READ}/works/${seg(workId)}/identify${toQuery({ q })}`);
}

/** `POST /read/works/:id/identify/apply` → ApplyIdentifyResponse. */
export function applyIdentify(workId, payload) {
  return api.post(`${READ}/works/${seg(workId)}/identify/apply`, payload);
}

// --- AO3 ----------------------------------------------------------------------

/** `GET /read/ao3/session` → Ao3SessionStatus. */
export function getAo3Session() {
  return api.get(`${READ}/ao3/session`);
}

/**
 * `POST /read/ao3/session/handoff` → Ao3SessionStatus.
 * Accepts either an `Ao3Cookie[]` array (legacy) or a handoff object
 * `{payload?, mode?, username_hint?, user_agent?, cookies?}`.
 */
export function handoffAo3Session(input) {
  const body = Array.isArray(input) ? { cookies: input } : input || {};
  return api.post(`${READ}/ao3/session/handoff`, body);
}

/** `POST /read/ao3/session/cookies` `{payload, username_hint?}` → Ao3SessionStatus. */
export function importAo3CookieFile(payload, usernameHint) {
  const body = { payload: String(payload ?? ''), mode: 'cookie_file' };
  if (usernameHint) body.username_hint = String(usernameHint).trim();
  return api.post(`${READ}/ao3/session/cookies`, body);
}

/** `POST /read/ao3/session/login` `{login, password}` → Ao3SessionStatus. */
export function loginAo3Session(login, password) {
  return api.post(`${READ}/ao3/session/login`, { login: String(login ?? ''), password: String(password ?? '') });
}

/** `POST /read/ao3/session/ping` → Ao3PingResponse `{status, latency_ms, message}`. */
export function pingAo3Session() {
  return api.post(`${READ}/ao3/session/ping`, {});
}

/** `POST /read/ao3/session/token` → Ao3TokenResponse `{status, refreshed}`. */
export function refreshAo3Token() {
  return api.post(`${READ}/ao3/session/token`, {});
}

/** `DELETE /read/ao3/session` → Ao3SessionStatus. */
export function deleteAo3Session() {
  return api.del(`${READ}/ao3/session`);
}

/** `GET /read/ao3/search` `{q, fandom, tag, rating, sort, page, limit}` → Ao3SearchResponse. */
export function searchAo3(params = {}, { signal } = {}) {
  return api.get(`${READ}/ao3/search${toQuery(params)}`, signal ? { signal } : {});
}

/** `GET /read/ao3/works/:ao3Id` → Ao3WorkDetail. */
export function getAo3Work(ao3Id, { signal } = {}) {
  return api.get(`${READ}/ao3/works/${seg(ao3Id)}`, signal ? { signal } : {});
}

/** `POST /read/ao3/works/:ao3Id/import` `{target_language?}` → Ao3ImportResponse `{local_work_id, title, chapter_count}`. */
export function importAo3Work(ao3Id, payload = {}) {
  return api.post(`${READ}/ao3/works/${seg(ao3Id)}/import`, payload);
}

// --- Translations -------------------------------------------------------------

/** Providers supported by the translation pipeline (wire value + label). */
export const TRANSLATION_PROVIDERS = Object.freeze([
  { value: 'libre_translate', label: 'LibreTranslate' },
  { value: 'ctranslate2', label: 'CTranslate2' },
  { value: 'ollama', label: 'Ollama' },
  { value: 'openai', label: 'OpenAI-compatible' },
  { value: 'gemini', label: 'Gemini' },
  { value: 'claude', label: 'Claude' },
]);

/** Common language options (BCP-47-ish short codes); unknown current values are preserved. */
export const LANGUAGE_OPTIONS = Object.freeze([
  { value: 'auto', label: 'Auto-detect' },
  { value: 'en', label: 'English (en)' },
  { value: 'es', label: 'Spanish (es)' },
  { value: 'fr', label: 'French (fr)' },
  { value: 'de', label: 'German (de)' },
  { value: 'pt', label: 'Portuguese (pt)' },
  { value: 'pt-br', label: 'Portuguese (Brazil) (pt-br)' },
  { value: 'it', label: 'Italian (it)' },
  { value: 'nl', label: 'Dutch (nl)' },
  { value: 'pl', label: 'Polish (pl)' },
  { value: 'ru', label: 'Russian (ru)' },
  { value: 'uk', label: 'Ukrainian (uk)' },
  { value: 'tr', label: 'Turkish (tr)' },
  { value: 'ar', label: 'Arabic (ar)' },
  { value: 'hi', label: 'Hindi (hi)' },
  { value: 'id', label: 'Indonesian (id)' },
  { value: 'vi', label: 'Vietnamese (vi)' },
  { value: 'ja', label: 'Japanese (ja)' },
  { value: 'ko', label: 'Korean (ko)' },
  { value: 'zh', label: 'Chinese (zh)' },
  { value: 'zh-hans', label: 'Chinese Simplified (zh-hans)' },
  { value: 'zh-hant', label: 'Chinese Traditional (zh-hant)' },
]);

export const DEFAULT_TRANSLATION_PREFS = Object.freeze({
  provider: 'libre_translate',
  source_language: 'auto',
  target_language: 'en',
  model: '',
  endpoint: '',
  api_key_configured: false,
  language_routes: [],
});

/** Human label for a provider wire value. */
export function providerLabel(provider) {
  const found = TRANSLATION_PROVIDERS.find((p) => p.value === provider);
  return found ? found.label : String(provider || 'Provider');
}

/** `GET /read/translations/prefs` → TranslationPrefsDto. */
export function getTranslationPrefs() {
  return api.get(`${READ}/translations/prefs`);
}

/** `PUT /read/translations/prefs` `{provider?, source_language?, target_language?, model?, endpoint?, api_key?, clear_api_key?}` → TranslationPrefsDto. */
export function saveTranslationPrefs(patch) {
  return api.put(`${READ}/translations/prefs`, patch);
}

/**
 * Fetch translation prefs without surfacing transport errors; returns the
 * defaults when the call fails (e.g. offline or unauthenticated preview).
 */
export async function getTranslationPrefsSafe() {
  try {
    const prefs = await getTranslationPrefs();
    if (prefs && typeof prefs === 'object') {
      return { ...DEFAULT_TRANSLATION_PREFS, ...prefs };
    }
  } catch {
    /* fall through to defaults */
  }
  return { ...DEFAULT_TRANSLATION_PREFS };
}

/** Target language for reader chapter requests (`en` fallback). */
export async function resolveTargetLanguage() {
  const prefs = await getTranslationPrefsSafe();
  return prefs.target_language || 'en';
}

/** `POST /read/translations/jobs` → TranslationJobDto. */
export function createTranslationJob(payload) {
  return api.post(`${READ}/translations/jobs`, payload);
}

/** `GET /read/translations/jobs` → TranslationJobDto[]. */
export function listTranslationJobs() {
  return api.get(`${READ}/translations/jobs`);
}

/** `GET /read/translations/jobs/:id` → TranslationJobDto. */
export function getTranslationJob(jobId) {
  return api.get(`${READ}/translations/jobs/${seg(jobId)}`);
}

/** `POST /read/translations/jobs/:id/cancel` → TranslationJobDto. */
export function cancelTranslationJob(jobId) {
  return api.post(`${READ}/translations/jobs/${seg(jobId)}/cancel`, {});
}

/** `POST /read/translations/jobs/:id/retry` → TranslationJobDto. */
export function retryTranslationJob(jobId) {
  return api.post(`${READ}/translations/jobs/${seg(jobId)}/retry`, {});
}

/** `GET /read/translations/audit` → TranslationAuditDto[]. */
export function listTranslationAudit() {
  return api.get(`${READ}/translations/audit`);
}

// --- Shared user collections (Read-scoped) ------------------------------------

/** `GET /api/v1/collections?space=read` → CollectionDto[]. */
export function listCollections(space = 'read') {
  return coreListCollections(space);
}

/** `POST /api/v1/collections` `{space, name}` → CollectionDto. */
export function createCollection(name, space = 'read') {
  return coreCreateCollection(name, space);
}

/** `POST /api/v1/collections/:id/items` `{space, entry_id}` → `{ok:true}`. */
export function addToCollection(collectionId, entryId, space = 'read') {
  return coreAddToCollection(collectionId, entryId, space);
}

// --- Hybrid search ------------------------------------------------------------

/**
 * `GET /api/v1/search?space=read&q=...` → SearchResponse.
 * `query` may contain `@tag` include / `!@tag` exclude tokens.
 */
export function searchRead(query, { limit = 30, signal } = {}) {
  const params = { space: 'read', q: query };
  if (limit) params.limit = limit;
  return api.get(`${SEARCH}${toQuery(params)}`, signal ? { signal } : {});
}

// --- Progress beacon ----------------------------------------------------------

/**
 * Best-effort progress beacon for reader exit / pagehide. Delegates directly to
 * `api.sendBeacon` (keepalive fetch with CSRF header + navigator.sendBeacon
 * fallback). Never throws.
 */
export function sendProgressBeacon(workId, payload) {
  const path = `${READ}/works/${seg(workId)}/progress`;
  if (typeof api.sendBeacon !== 'function') return false;
  try {
    void api.sendBeacon(path, payload);
    return true;
  } catch {
    return false;
  }
}

// --- Shared Read view helpers -------------------------------------------------

/** Contextual `Local | AO3 | Translations` tabs for the Read extended views. */
export const READ_EXTENDED_TABS = Object.freeze([
  { id: 'local', label: 'Local', href: '/read/libraries' },
  { id: 'ao3', label: 'AO3', href: '/read/ao3' },
  { id: 'translations', label: 'Translations', href: '/read/translations' },
]);

/** Normalise a `tabs` selection callback argument to its item id. */
export function selectionId(selection) {
  if (typeof selection === 'string') return selection;
  if (selection && typeof selection === 'object') return selection.id ?? selection.value ?? '';
  return '';
}

/**
 * Build the contextual Read Extended tab strip (`Local | AO3 | Translations`).
 * @param {{ active?: 'local'|'ao3'|'translations', navigate?: (to: string) => void }} options
 */
export function readExtendedTabs({ active = 'local', navigate } = {}) {
  const tabsNode = tabs({
    items: READ_EXTENDED_TABS.map(({ id, label }) => ({ id, label })),
    active,
    label: 'Read sections',
    onSelect: (selection) => {
      const id = selectionId(selection);
      const target = READ_EXTENDED_TABS.find((t) => t.id === id);
      if (target && id !== active && typeof navigate === 'function') navigate(target.href);
    },
  });
  return el('div', { class: 'read-extended-tabs' }, tabsNode);
}

/**
 * Build a Read work card (`components.mediaCard`) with the standard badge,
 * progress bar and liked state. `downloaded` appends an offline badge.
 * `href` defaults to the work detail route; pass `openRoute(id)` for resume.
 */
export function workCard(work, { href, coverHref, downloaded = false, badge, subtitle, kind = 'read', progressPct, onFavorite } = {}) {
  if (!work || typeof work !== 'object') return el('div', { class: 'read-card-missing' });
  const format = formatLabel(work.format);
  const progress =
    progressPct !== undefined
      ? progressPct
      : typeof work.progress_pct === 'number' && work.progress_pct > 0
        ? work.progress_pct
        : 0;
  const completed = Number(progress) >= 99.5;
  const badgeParts = [badge !== undefined ? badge : completed ? 'Read' : format];
  if (downloaded) badgeParts.push('Downloaded');
  const subtitleText =
    subtitle !== undefined
      ? subtitle
      : [work.author, work.series_title, workKindLabel(work.kind)].filter(Boolean).join(' · ');
  const detailHref = href || workRoute(work.id);
  const readHref = coverHref !== undefined ? coverHref : openRoute(work.id);
  return mediaCard({
    href: detailHref,
    coverHref: readHref,
    coverLabel: `Read ${work.title || 'Untitled'}`,
    title: work.title || 'Untitled',
    subtitle: subtitleText || format,
    posterUrl: work.cover_url || null,
    paletteSeed: work.palette_seed ?? null,
    progressPct: progress,
    badge: badgeParts.filter(Boolean).join(' · '),
    favorite: Boolean(work.liked),
    onFavorite: typeof onFavorite === 'function' ? onFavorite : undefined,
    kind,
    fallbackLabel: workKindLabel(work.kind),
  });
}

/**
 * Build a native labelled text/password/url input without relying on the
 * shared form helper's select option shape. Returns `{wrapper, input, id}`.
 */
export function textField({
  label,
  name,
  type = 'text',
  value = '',
  placeholder = '',
  hint = '',
  required = false,
  autocomplete,
  id,
  min,
  max,
  step,
  inputMode,
} = {}) {
  const fieldId = id || (name ? `read-field-${name}` : nextId('read-field'));
  const hintId = hint ? `${fieldId}-hint` : '';
  const input = el('input', {
    class: 'read-input',
    id: fieldId,
    name: name || fieldId,
    type,
    value: value === undefined || value === null ? '' : String(value),
    placeholder,
    required: Boolean(required),
    autocomplete,
  });
  if (min !== undefined) input.setAttribute('min', String(min));
  if (max !== undefined) input.setAttribute('max', String(max));
  if (step !== undefined) input.setAttribute('step', String(step));
  if (inputMode) input.setAttribute('inputmode', inputMode);
  if (hint) input.setAttribute('aria-describedby', hintId);
  const children = [
    el('label', { class: 'field-label', htmlFor: fieldId }, label),
    input,
  ];
  if (hint) children.push(el('p', { class: 'field-hint', id: hintId }, hint));
  return { wrapper: el('div', { class: 'field read-field' }, ...children), input, id: fieldId };
}

/**
 * Build a native labelled `<select>` with `options: [{value,label}]`.
 * Returns `{wrapper, select, id}`.
 */
export function selectField({
  label,
  name,
  value = '',
  options = [],
  hint = '',
  id,
  required = false,
  includeEmpty = null,
} = {}) {
  const fieldId = id || (name ? `read-select-${name}` : nextId('read-select'));
  const hintId = hint ? `${fieldId}-hint` : '';
  const normalized = options.map((option) =>
    option && typeof option === 'object'
      ? { value: String(option.value ?? ''), label: String(option.label ?? option.value ?? '') }
      : { value: String(option), label: String(option) },
  );
  const current = value === undefined || value === null ? '' : String(value);
  if (current !== '' && !normalized.some((option) => option.value === current)) {
    normalized.unshift({ value: current, label: current });
  }
  const select = el(
    'select',
    {
      class: 'read-select',
      id: fieldId,
      name: name || fieldId,
      required: Boolean(required),
    },
    ...(includeEmpty ? [el('option', { value: '' }, includeEmpty)] : []),
    ...normalized.map((option) =>
      el('option', { value: option.value, selected: option.value === current }, option.label),
    ),
  );
  select.value = current;
  if (hint) select.setAttribute('aria-describedby', hintId);
  const children = [
    el('label', { class: 'field-label', htmlFor: fieldId }, label),
    select,
  ];
  if (hint) children.push(el('p', { class: 'field-hint', id: hintId }, hint));
  return { wrapper: el('div', { class: 'field read-field' }, ...children), select, id: fieldId };
}

/** A calm inline offline banner (“Offline — …”) used across Read views. */
export function offlineNote(message = 'Offline — showing cached content.') {
  return el(
    'div',
    { class: 'read-offline-note', role: 'status' },
    el('span', { class: 'read-offline-dot', 'aria-hidden': 'true' }),
    el('span', {}, message),
  );
}
