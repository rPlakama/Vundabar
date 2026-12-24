// Vundabar visual audit — API authentication and fixture/state seeding.
//
// Everything goes through the real `/api/v1/*` HTTP surface with cookie +
// CSRF double-submit (never direct DB access). Best-effort: each independent
// step records an issue instead of aborting so the browser audit can still
// report every visible failure; required prerequisites (auth) throw.

import {
  AuditFail,
  HttpClient,
  expectOk,
  sleep,
  truncate,
  waitFor,
} from './audit-common.mjs';

const COLLECTION_WATCH = 'Audit Watch Picks';
const COLLECTION_READ = 'Audit Read Picks';
const SEEDED_KEY = 'audit-seeded-key';

function pushIssue(issues, step, error) {
  const message = typeof error === 'string' ? error : error?.message || String(error);
  issues.push({ step, error: truncate(message, 400) });
}

/** Probe auth state / log in as the seeded admin. */
export async function probeAdmin({ baseUrl, config, log }) {
  const client = new HttpClient(baseUrl, { label: 'admin' });
  const statusRes = await client.get('/api/v1/auth/status');
  if (!statusRes.ok || !statusRes.json) {
    throw new AuditFail(`GET /api/v1/auth/status failed: HTTP ${statusRes.status} ${truncate(statusRes.text, 200)}`);
  }
  if (statusRes.json.needs_setup) {
    log?.info('server is fresh (needs_setup=true): /setup will be audited before admin creation');
    return { client, needsSetup: true, status: statusRes.json };
  }
  const loginRes = await client.post('/api/v1/auth/login', config.server.admin);
  if (!loginRes.ok) {
    throw new AuditFail(
      `server is already initialized and admin login (${config.server.admin.username}) failed: HTTP ${loginRes.status} ` +
        `${truncate(loginRes.text, 200)} — point the audit at a fresh server or reset its data dir`,
    );
  }
  log?.info(`logged in as existing admin '${config.server.admin.username}'`);
  return { client, needsSetup: false, status: statusRes.json, admin: loginRes.json };
}

/** Complete first-run setup (creates the admin account + session cookies). */
export async function completeSetup({ client, config, log }) {
  const res = await client.post('/api/v1/auth/setup', config.server.admin);
  if (!res.ok) {
    throw new AuditFail(`POST /api/v1/auth/setup failed: HTTP ${res.status} ${truncate(res.text, 300)}`);
  }
  log?.info(`created initial admin '${config.server.admin.username}'`);
  return res.json;
}

async function listLibraries(client, issues) {
  try {
    const res = await client.get('/api/v1/admin/libraries');
    expectOk(res, 'GET /api/v1/admin/libraries');
    return Array.isArray(res.json) ? res.json : [];
  } catch (error) {
    pushIssue(issues, 'libraries:list', error);
    return [];
  }
}

function pickLibrary(libs, { space, kind, rootHint }) {
  const candidates = libs.filter((lib) => lib.space === space && (!kind || lib.kind === kind || (kind === 'series' && ['series', 'films', 'anime'].includes(lib.kind))));
  return (
    candidates.find((lib) => rootHint && String(lib.root_path || '').includes(rootHint)) ||
    candidates[0] ||
    null
  );
}

async function ensureLibraries({ client, config, issues, log, fresh }) {
  let libs = await listLibraries(client, issues);
  const fixtures = {
    watch: `${config.__root}/tests/fixtures/watch-library`,
    manga: `${config.__root}/tests/fixtures/read-library/manga`,
    novels: `${config.__root}/tests/fixtures/read-library/novels`,
  };
  let watch = pickLibrary(libs, { space: 'watch', rootHint: 'watch-library' });
  let manga = pickLibrary(libs, { space: 'read', kind: 'manga', rootHint: 'read-library/manga' });
  let novels = pickLibrary(libs, { space: 'read', kind: 'novels', rootHint: 'read-library/novels' });
  const createMissing = async (label, space, kind, rootPath, name) => {
    try {
      const res = await client.post('/api/v1/admin/libraries', { name, space, kind, root_path: rootPath, options: {} });
      if (res.ok && res.json?.id) {
        log?.info(`created ${label} library '${name}' (${rootPath})`);
        return res.json;
      }
      pushIssue(issues, `libraries:create:${label}`, `HTTP ${res.status} ${truncate(res.text, 200)}`);
    } catch (error) {
      pushIssue(issues, `libraries:create:${label}`, error);
    }
    return null;
  };
  if (!watch && !fresh) watch = await createMissing('watch', 'watch', 'series', fixtures.watch, 'Watch Fixtures');
  if (!manga && !fresh) manga = await createMissing('manga', 'read', 'manga', fixtures.manga, 'Manga Fixtures');
  if (!novels && !fresh) novels = await createMissing('novels', 'read', 'novels', fixtures.novels, 'Novel Fixtures');
  if (!watch) pushIssue(issues, 'libraries:watch', 'no Watch library available (declarative or created)');
  if (!manga) pushIssue(issues, 'libraries:manga', 'no Manga library available (declarative or created)');
  if (!novels) pushIssue(issues, 'libraries:novels', 'no Novels library available (declarative or created)');
  return { all: libs, watch, manga, novels };
}

/** Trigger scans for the audit libraries and wait until they finish. */
async function runScans({ client, libs, config, issues, log }) {
  const targets = [libs.watch, libs.manga, libs.novels].filter(Boolean);
  if (!targets.length) return { scans: [], errors: 0 };
  const expected = new Map();
  const triggeredAt = Date.now();
  let triggeredAny = false;
  for (const lib of targets) {
    try {
      const res = await client.post(`/api/v1/admin/libraries/${lib.id}/scan`, {});
      if (res.ok && res.json?.scan_id) {
        expected.set(res.json.scan_id, lib.id);
        triggeredAny = true;
      } else if (res.status === 409) {
        log?.debug(`scan already running for '${lib.name}'`);
        triggeredAny = true;
      } else {
        pushIssue(issues, `scan:start:${lib.name}`, `HTTP ${res.status} ${truncate(res.text, 200)}`);
      }
    } catch (error) {
      pushIssue(issues, `scan:start:${lib.name}`, error);
    }
  }
  if (!triggeredAny) return { scans: [], errors: 0 };
  const started = Date.now();
  let finished = false;
  let scans = [];
  let errors = 0;
  let progressSeen = 0;
  while (Date.now() - started < config.server.scanTimeoutMs) {
    let res;
    try {
      res = await client.get('/api/v1/admin/scans');
    } catch (error) {
      pushIssue(issues, 'scan:poll', error);
      break;
    }
    if (!res.ok) {
      pushIssue(issues, 'scan:poll', `HTTP ${res.status} ${truncate(res.text, 160)}`);
      break;
    }
    scans = Array.isArray(res.json) ? res.json : [];
    let allDone = true;
    for (const lib of targets) {
      const candidates = scans.filter((scan) => {
        if (expected.has(scan.scan_id)) return expected.get(scan.scan_id) === lib.id;
        return scan.library_id === lib.id && scan.started_at >= triggeredAt - 1000;
      });
      candidates.sort((a, b) => (b.started_at || 0) - (a.started_at || 0));
      const latest = candidates[0];
      if (!latest || !latest.done) {
        allDone = false;
        continue;
      }
      progressSeen += 1;
      if (latest.errors > 0 || latest.phase === 'failed' || latest.phase === 'cancelled') {
        errors += 1;
        pushIssue(
          issues,
          `scan:${lib.name}`,
          `phase=${latest.phase} errors=${latest.errors}${latest.error ? ` (${truncate(latest.error, 160)})` : ''}`,
        );
      }
    }
    if (allDone) {
      finished = true;
      break;
    }
    await sleep(250);
  }
  if (!finished) {
    pushIssue(issues, 'scan:timeout', `scans did not finish within ${config.server.scanTimeoutMs}ms`);
  }
  log?.info(`scans finished in ${Math.round((Date.now() - started) / 100) / 10}s (${progressSeen} lib reports)`);
  return { scans, errors };
}

async function getJson(client, path, { optional = false } = {}) {
  const res = await client.get(path);
  if (!res.ok) {
    if (optional) return null;
    throw new Error(`GET ${path} → HTTP ${res.status} ${truncate(res.text, 160)}`);
  }
  return res.json;
}

function firstWord(text) {
  const match = String(text || '')
    .replace(/\([^)]*\)/g, ' ')
    .match(/[A-Za-z0-9]{3,}/);
  return match ? match[0] : 'Test';
}

async function discoverWatch({ client, lib, issues, log }) {
  const result = { lib, film: null, series: null, episode: null, searchQ: 'Test', titles: {} };
  try {
    const home = await getJson(client, '/api/v1/watch/home');
    const shelfCards = [
      ...(home.continue_watching || []),
      ...(home.next_up || []),
      ...(home.recently_added || []),
    ];
    const page = await getJson(client, `/api/v1/watch/libraries/${lib.id}/items?limit=100`);
    const items = Array.isArray(page.items) ? page.items : [];
    const all = [...items, ...shelfCards];
    const film = items.find((i) => i.kind === 'film') || all.find((i) => i.kind === 'film');
    const episodes = all.filter((i) => i.kind === 'episode');
    let seriesId = episodes.find((i) => i.series_id)?.series_id || null;
    let seriesTitle = null;
    if (!seriesId) {
      try {
        const search = await getJson(client, `/api/v1/search?space=watch&q=${encodeURIComponent(firstWord(film?.title || 'Test'))}`);
        const hit = (search.results || []).find((h) => h.kind === 'series');
        if (hit) {
          seriesId = hit.entry_id;
          seriesTitle = hit.title;
        }
      } catch (error) {
        log?.debug(`watch search discovery fallback failed: ${error.message}`);
      }
    }
    let seriesDetail = null;
    if (seriesId) {
      try {
        seriesDetail = await getJson(client, `/api/v1/watch/series/${seriesId}`);
      } catch (error) {
        pushIssue(issues, 'discover:watch-series', error);
      }
    }
    if (seriesDetail) {
      seriesTitle = seriesDetail.series?.title || seriesTitle;
      const firstEpisode = (seriesDetail.seasons || []).flatMap((s) => s.episodes || [])[0];
      result.episode = firstEpisode || episodes[0] || null;
      result.series = { id: seriesId, title: seriesTitle || 'Series', detail: seriesDetail };
    } else if (seriesId) {
      result.series = { id: seriesId, title: seriesTitle || 'Series', detail: null };
      result.episode = episodes[0] || null;
    }
    if (film) result.film = film;
    if (!film) pushIssue(issues, 'discover:watch-film', 'no film item found in watch library');
    if (!result.series) pushIssue(issues, 'discover:watch-series', 'no series id found (episodes/search)');
    result.searchQ = firstWord(film?.title || result.series?.title || 'Test');
    result.titles = { film: film?.title || '', series: result.series?.title || '' };
    log?.info(
      `watch ids: film=${film?.id ?? '?'} (${film?.title ?? '?'}), series=${result.series?.id ?? '?'} (${result.series?.title ?? '?'}), episode=${result.episode?.id ?? '?'}`,
    );
  } catch (error) {
    pushIssue(issues, 'discover:watch', error);
  }
  return result;
}

async function discoverRead({ client, manga, novels, issues, log }) {
  const result = {
    manga: null,
    novels: null,
    cbz: null,
    solo: null,
    epub: null,
    readSeries: null,
    searchQ: 'Test',
    titles: {},
  };
  try {
    const mangaPage = await getJson(client, `/api/v1/read/libraries/${manga.id}/works?limit=100`);
    const mangaWorks = Array.isArray(mangaPage.works) ? mangaPage.works : [];
    const novelPage = await getJson(client, `/api/v1/read/libraries/${novels.id}/works?limit=100`);
    const novelWorks = Array.isArray(novelPage.works) ? novelPage.works : [];
    const cbzWorks = mangaWorks.filter((w) => w.format === 'cbz');
    const cbz = cbzWorks.find((w) => /vol\.?\s*1\b|ch\.?\s*1\b/i.test(w.title || '')) || cbzWorks[0] || null;
    const solo = cbzWorks.find((w) => w.id !== cbz?.id) || null;
    const epub = novelWorks.find((w) => w.format === 'epub') || null;
    let seriesId = cbz?.series_id || null;
    let seriesTitle = cbz?.series_title || null;
    let seriesDetail = null;
    if (seriesId) {
      try {
        seriesDetail = await getJson(client, `/api/v1/read/series/${seriesId}`);
        seriesTitle = seriesDetail.series?.title || seriesTitle;
      } catch (error) {
        pushIssue(issues, 'discover:read-series', error);
      }
    }
    result.cbz = cbz;
    result.solo = solo;
    result.epub = epub;
    result.readSeries = seriesId ? { id: seriesId, title: seriesTitle || 'Series', detail: seriesDetail } : null;
    result.titles = {
      manga: seriesTitle || cbz?.title || '',
      cbz: cbz?.title || '',
      solo: solo?.title || '',
      epub: epub?.title || '',
    };
    result.searchQ = firstWord(seriesTitle || cbz?.title || 'Test');
    if (!cbz) pushIssue(issues, 'discover:read-cbz', 'no CBZ work found in manga library');
    if (!epub) pushIssue(issues, 'discover:read-epub', 'no EPUB work found in novels library');
    if (!seriesId) pushIssue(issues, 'discover:read-series', 'no manga series id found');
    log?.info(
      `read ids: cbz=${cbz?.id ?? '?'} (${cbz?.title ?? '?'}), epub=${epub?.id ?? '?'} (${epub?.title ?? '?'}), series=${seriesId ?? '?'} (${seriesTitle ?? '?'})`,
    );
  } catch (error) {
    pushIssue(issues, 'discover:read', error);
  }
  return result;
}

async function ensureCollection({ client, space, name, entryIds, issues, log }) {
  try {
    const existing = await getJson(client, `/api/v1/collections?space=${space}`);
    let collection = (Array.isArray(existing) ? existing : []).find((c) => c.name === name);
    if (!collection) {
      const created = await client.post('/api/v1/collections', { space, name });
      if (!created.ok) {
        pushIssue(issues, `collection:create:${space}`, `HTTP ${created.status} ${truncate(created.text, 160)}`);
        return null;
      }
      collection = created.json;
    }
    for (const entryId of entryIds.filter(Boolean)) {
      const added = await client.post(`/api/v1/collections/${collection.id}/items`, { space, entry_id: entryId });
      if (!added.ok && added.status !== 409) {
        pushIssue(issues, `collection:add:${space}:${entryId}`, `HTTP ${added.status} ${truncate(added.text, 160)}`);
      }
    }
    log?.info(`collection '${name}' (${space}) id=${collection.id} with ${entryIds.filter(Boolean).length} entries`);
    return collection.id;
  } catch (error) {
    pushIssue(issues, `collection:${space}`, error);
    return null;
  }
}

async function seedMember({ client, baseUrl, config, user, role, libraryIds, issues, log }) {
  try {
    const users = await getJson(client, '/api/v1/admin/users');
    let existing = (Array.isArray(users) ? users : []).find((u) => u.username === user.username);
    if (existing) {
      const patched = await client.patch(`/api/v1/admin/users/${existing.id}`, {
        password: user.password,
        role,
        library_ids: libraryIds,
      });
      if (!patched.ok) {
        pushIssue(issues, `member:patch:${user.username}`, `HTTP ${patched.status} ${truncate(patched.text, 160)}`);
      }
    } else {
      const created = await client.post('/api/v1/admin/users', {
        username: user.username,
        password: user.password,
        role,
        library_ids: libraryIds,
      });
      if (!created.ok) {
        pushIssue(issues, `member:create:${user.username}`, `HTTP ${created.status} ${truncate(created.text, 160)}`);
        return null;
      }
    }
    const memberClient = new HttpClient(baseUrl, { label: user.username });
    const login = await memberClient.post('/api/v1/auth/login', { username: user.username, password: user.password });
    if (!login.ok) {
      pushIssue(issues, `member:login:${user.username}`, `HTTP ${login.status} ${truncate(login.text, 160)}`);
      return null;
    }
    log?.info(`member '${user.username}' (${role}) ready with libraries [${libraryIds.join(', ')}]`);
    return memberClient;
  } catch (error) {
    pushIssue(issues, `member:${user.username}`, error);
    return null;
  }
}

async function seedWatchState({ client, ids, issues }) {
  const film = ids.watch.film;
  const episode = ids.watch.episode;
  const steps = [];
  if (film) {
    steps.push(['watch:progress:film', `/api/v1/watch/items/${film.id}/progress`, { position_ms: 20000, duration_ms: 90000 }]);
    steps.push(['watch:favorite:film', `/api/v1/watch/items/${film.id}/favorite`, { favorite: true }]);
  }
  if (episode) {
    steps.push(['watch:progress:episode', `/api/v1/watch/items/${episode.id}/progress`, { position_ms: 400000, duration_ms: 1400000 }]);
  }
  for (const [label, path, body] of steps) {
    try {
      const res = await client.post(path, body);
      if (!res.ok) pushIssue(issues, label, `HTTP ${res.status} ${truncate(res.text, 160)}`);
    } catch (error) {
      pushIssue(issues, label, error);
    }
  }
}

async function seedReadState({ client, ids, issues }) {
  const { cbz, epub } = ids.read;
  const steps = [];
  if (cbz) {
    steps.push(['read:progress:cbz', `/api/v1/read/works/${cbz.id}/progress`, { chapter_idx: 0, block_idx: 0, char_offset: 0, pct: 0.3, page_idx: 1 }]);
  }
  if (epub) {
    steps.push(['read:progress:epub', `/api/v1/read/works/${epub.id}/progress`, { chapter_idx: 0, block_idx: 1, char_offset: 12, pct: 0.25, page_idx: 0 }]);
    steps.push(['read:bookmark:epub', `/api/v1/read/works/${epub.id}/bookmarks`, { chapter_idx: 0, block_idx: 0, char_offset: 0, pct: 0.05, label: 'Chapter 1' }]);
    steps.push([
      'read:annotation:epub',
      `/api/v1/read/works/${epub.id}/annotations`,
      { chapter_idx: 0, start_block: 0, start_char: 0, end_block: 0, end_char: 8, quote: 'Chapter 1', note: 'Audit note', color: '#ffcc00' },
    ]);
    steps.push(['read:like:epub', `/api/v1/read/works/${epub.id}/like`, { liked: true }]);
  }
  for (const [label, path, body] of steps) {
    try {
      const res = await client.post(path, body);
      if (!res.ok) pushIssue(issues, label, `HTTP ${res.status} ${truncate(res.text, 160)}`);
    } catch (error) {
      pushIssue(issues, label, error);
    }
  }
}

async function seedAo3({ client, config, issues, log }) {
  const ao3 = { remoteId: '12345', localWorkId: null, title: 'Mock AO3 Work' };
  try {
    const handoff = await client.post('/api/v1/read/ao3/session/handoff', {
      cookies: [
        { name: '_otwarchive_session', value: 'audit-dummy-session-value', domain: 'archiveofourown.org' },
        { name: 'user_credentials', value: '1', domain: 'archiveofourown.org' },
      ],
    });
    if (!handoff.ok) {
      pushIssue(issues, 'ao3:handoff', `HTTP ${handoff.status} ${truncate(handoff.text, 200)}`);
    }
    const session = await client.get('/api/v1/read/ao3/session');
    if (!session.ok || !session.json?.authenticated) {
      pushIssue(issues, 'ao3:session', `authenticated=${session.json?.authenticated} HTTP ${session.status}`);
    }
    const search = await client.get('/api/v1/read/ao3/search?q=Mock');
    if (!search.ok) {
      pushIssue(issues, 'ao3:search', `HTTP ${search.status} ${truncate(search.text, 200)}`);
    } else {
      const results = search.json?.results || [];
      if (!results.some((r) => String(r.ao3_id) === ao3.remoteId)) {
        pushIssue(issues, 'ao3:search-results', `expected work ${ao3.remoteId} in ${results.length} result(s)`);
      }
    }
    const detail = await client.get(`/api/v1/read/ao3/works/${ao3.remoteId}`);
    if (!detail.ok) {
      pushIssue(issues, 'ao3:work-detail', `HTTP ${detail.status} ${truncate(detail.text, 200)}`);
    } else if (detail.json?.work?.title) {
      ao3.title = detail.json.work.title;
    }
    const imported = await client.post(`/api/v1/read/ao3/works/${ao3.remoteId}/import`, {});
    if (!imported.ok) {
      pushIssue(issues, 'ao3:import', `HTTP ${imported.status} ${truncate(imported.text, 200)}`);
    } else {
      ao3.localWorkId = imported.json?.local_work_id ?? null;
      ao3.title = imported.json?.title || ao3.title;
      log?.info(`AO3 mock work ${ao3.remoteId} imported locally as work ${ao3.localWorkId}`);
    }
  } catch (error) {
    pushIssue(issues, 'ao3:seed', error);
  }
  return ao3;
}

async function seedTranslation({ client, ids, config, issues, log }) {
  const translation = { jobId: null, status: 'missing', translated: false };
  const epub = ids.read.epub;
  if (!epub) return translation;
  try {
    const jobRes = await client.post('/api/v1/read/translations/jobs', {
      work_id: epub.id,
      chapter_idx: 0,
      target_language: 'pt-BR',
      provider: 'openai',
    });
    if (!jobRes.ok) {
      pushIssue(issues, 'translation:job-create', `HTTP ${jobRes.status} ${truncate(jobRes.text, 200)}`);
      return translation;
    }
    const jobId = jobRes.json?.id || null;
    translation.jobId = jobId;
    const started = Date.now();
    let status = 'queued';
    while (Date.now() - started < config.server.translationTimeoutMs) {
      const jobsRes = await client.get('/api/v1/read/translations/jobs');
      if (jobsRes.ok && Array.isArray(jobsRes.json)) {
        const job = jobsRes.json.find((j) => (jobId ? j.id === jobId : j.work_id === epub.id));
        if (job) {
          status = job.status;
          if (['completed', 'failed', 'cancelled'].includes(status)) break;
        }
      }
      await sleep(300);
    }
    translation.status = status;
    if (status !== 'completed') {
      pushIssue(issues, 'translation:job', `job ${jobId ?? '?'} ended as '${status}'`);
      return translation;
    }
    const chapter = await client.get(`/api/v1/read/works/${epub.id}/chapters/0?lang=pt-BR&original=1`);
    if (!chapter.ok) {
      pushIssue(issues, 'translation:chapter', `HTTP ${chapter.status} ${truncate(chapter.text, 200)}`);
      return translation;
    }
    const html = String(chapter.json?.html || '');
    const original = String(chapter.json?.original_html || '');
    translation.translated = chapter.json?.translated === true && html.includes('[translated]') && original.length > 0;
    if (!translation.translated) {
      pushIssue(
        issues,
        'translation:verify',
        `translated=${chapter.json?.translated} marker=${html.includes('[translated]')} original_html=${original.length}`,
      );
    } else {
      log?.info(`translation job ${jobId} completed; chapter 0 cached translated + original`);
    }
  } catch (error) {
    pushIssue(issues, 'translation:seed', error);
  }
  return translation;
}

async function seedApiKey({ client, issues }) {
  try {
    const list = await getJson(client, '/api/v1/auth/api-keys');
    if ((Array.isArray(list) ? list : []).some((key) => key.name === SEEDED_KEY)) return true;
    const created = await client.post('/api/v1/auth/api-keys', {
      name: SEEDED_KEY,
      scopes: ['read:watch', 'read:read', 'write:progress'],
    });
    if (!created.ok) {
      pushIssue(issues, 'api-key:create', `HTTP ${created.status} ${truncate(created.text, 160)}`);
      return false;
    }
    return true;
  } catch (error) {
    pushIssue(issues, 'api-key:seed', error);
    return false;
  }
}

/**
 * Configure mocks + seed catalog/user state. Returns `{ids, issues, sessions}`.
 * `admin` is the authenticated admin HttpClient from `probeAdmin` (or setup).
 */
export async function seedAll({ client, baseUrl, config, mocks, log, fresh }) {
  const issues = [];
  const ids = {
    admin: { ...config.server.admin },
    bob: { ...config.server.member },
    carol: { ...config.server.restrictedMember },
    libraries: { watch: null, manga: null, novels: null },
    watch: null,
    read: null,
    ao3: null,
    collections: { watchId: null, readId: null, watchName: COLLECTION_WATCH, readName: COLLECTION_READ },
    apiKeyName: SEEDED_KEY,
    search: { watch: 'Test', read: 'Test' },
    translations: null,
    scans: [],
    setupIssues: issues,
  };

  // 1. Provider settings: AO3 base URL + translation defaults through the admin API.
  try {
    const currentRes = await client.get('/api/v1/admin/settings');
    if (!currentRes.ok) {
      pushIssue(issues, 'settings:get', `HTTP ${currentRes.status} ${truncate(currentRes.text, 200)}`);
    } else {
      const current = currentRes.json || {};
      const settings = {
        ...current,
        ao3: {
          ...(current.ao3 || {}),
          enabled: true,
          base_url: mocks.ao3.url,
          rate_limit_rpm: 600,
          flaresolverr_url: null,
        },
        translation: {
          ...(current.translation || {}),
          default_provider: 'openai',
          default_source_language: 'en',
          default_target_language: 'pt-BR',
          default_model: 'mock',
          default_endpoint: mocks.translation.url,
          audit_retention_days: 30,
        },
      };
      const putRes = await client.put('/api/v1/admin/settings', settings);
      if (!putRes.ok) {
        pushIssue(issues, 'settings:put', `HTTP ${putRes.status} ${truncate(putRes.text, 200)}`);
      } else {
        log?.info(`settings: AO3 → ${mocks.ao3.url}, translation → openai @ ${mocks.translation.url} (pt-BR)`);
      }
    }
  } catch (error) {
    pushIssue(issues, 'settings:configure', error);
  }
  try {
    const prefs = await client.put('/api/v1/read/translations/prefs', {
      provider: 'openai',
      source_language: 'en',
      target_language: 'pt-BR',
      model: 'mock',
      endpoint: mocks.translation.url,
    });
    if (!prefs.ok) pushIssue(issues, 'translation:prefs', `HTTP ${prefs.status} ${truncate(prefs.text, 200)}`);
  } catch (error) {
    pushIssue(issues, 'translation:prefs', error);
  }

  // 2. Libraries + scans.
  const libs = await ensureLibraries({ client, config, issues, log, fresh });
  ids.libraries = { watch: libs.watch, manga: libs.manga, novels: libs.novels };
  const scanResult = await runScans({ client, libs, config, issues, log });
  ids.scans = scanResult.scans;

  // 3. Catalog discovery.
  if (libs.watch) ids.watch = await discoverWatch({ client, lib: libs.watch, issues, log });
  if (libs.manga && libs.novels) ids.read = await discoverRead({ client, manga: libs.manga, novels: libs.novels, issues, log });
  ids.search = { watch: ids.watch?.searchQ || 'Test', read: ids.read?.searchQ || 'Test' };

  // 4. User state (only when catalog items were discovered).
  if (ids.watch) await seedWatchState({ client, ids, issues });
  if (ids.read) await seedReadState({ client, ids, issues });

  // 5. AO3 + translation + API key.
  ids.ao3 = await seedAo3({ client, config, issues, log });
  ids.translations = await seedTranslation({ client, ids, config, issues, log });
  await seedApiKey({ client, issues });

  // 6. Collections.
  if (ids.watch) {
    ids.collections.watchId = await ensureCollection({
      client,
      space: 'watch',
      name: COLLECTION_WATCH,
      entryIds: [ids.watch.film?.id, ids.watch.series?.id],
      issues,
      log,
    });
  }
  if (ids.read) {
    ids.collections.readId = await ensureCollection({
      client,
      space: 'read',
      name: COLLECTION_READ,
      entryIds: [ids.read.epub?.id, ids.read.cbz?.id],
      issues,
      log,
    });
  }

  // 7. Members: bob has all three libraries; carol only the Watch library
  // (used to verify strict member library isolation).
  const libraryIds = [libs.watch?.id, libs.manga?.id, libs.novels?.id].filter(Boolean);
  const bobClient = await seedMember({
    client,
    baseUrl,
    config,
    user: config.server.member,
    role: 'member',
    libraryIds,
    issues,
    log,
  });
  const carolClient = await seedMember({
    client,
    baseUrl,
    config,
    user: config.server.restrictedMember,
    role: 'member',
    libraryIds: [libs.watch?.id].filter(Boolean),
    issues,
    log,
  });
  ids.admin.session = client.session();
  ids.bob.session = bobClient ? bobClient.session() : null;
  ids.carol.session = carolClient ? carolClient.session() : null;
  ids.mocks = { ao3Url: mocks.ao3.url, translationUrl: mocks.translation.url };

  return { ids, issues };
}

export { COLLECTION_WATCH, COLLECTION_READ, SEEDED_KEY };
