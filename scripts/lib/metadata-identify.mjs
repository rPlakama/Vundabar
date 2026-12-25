// Vundabar literature metadata audit — Identify search samples + the
// apply → review-queue → approve/reject flow. Read-mostly: mutations only touch
// the throwaway server's DB (review queue + applied metadata); never the
// literature directory.

import { existsSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { ACCEPT_THRESHOLD, AMBIGUITY_MARGIN, normalizeLoose, round, sleep, truncate } from './metadata-common.mjs';
import { rawGet } from './metadata-collect.mjs';
import { readLogSince } from './metadata-server.mjs';

/**
 * Curated Identify sample set: across libraries, formats and languages.
 * `query` is the clean search query; `alsoStored` additionally queries the
 * title as currently stored (noisy fallback titles show the end-to-end effect).
 * `expect` documents the expected outcome so "expected mismatch" is honest.
 */
export const IDENTIFY_SAMPLES = [
  // --- Mangas (CBZ/ComicInfo, CBR/RAR, PDF, EPUB-in-manga-library) ---
  { key: 'vinland-saga', library: 'Mangas', match: /Vinland Saga.*Vol\.01\.pdf$/, query: 'Vinland Saga', alsoStored: true, expect: 'match', note: 'PDF, no /Info, no ComicInfo; filename fallback only' },
  { key: 'vagabond', library: 'Mangas', match: /Vagabond.*Vol\. 01.*\.cbz$/, query: 'Vagabond', alsoStored: true, expect: 'match', note: 'CBZ + ComicInfo (Series/Volume/Writer)' },
  { key: 'golden-kamuy', library: 'Mangas', match: /Golden Kamuy.*Vol\. 11\.cbz$/, query: 'Golden Kamuy', alsoStored: true, expect: 'match', note: 'CBZ + ComicInfo (Series/Volume/Writer/Year)' },
  { key: 'tokyo-ghoul', library: 'Mangas', match: /Tokyo Ghoul.*Cap[ií]tulo 10 \[ShadowCam\]\.cbz$/i, query: 'Tokyo Ghoul', alsoStored: true, expect: 'match', note: 'CBZ + ComicInfo in Spanish (Language=es, Genre)' },
  { key: 'trigun', library: 'Mangas', match: /\/Trigun\/unofficial_Ch\. 0/, query: 'Trigun', alsoStored: false, expect: 'match', note: 'CBZ + ComicInfo (Summary/Genre)' },
  { key: 'trigun-maximum', library: 'Mangas', match: /Trigun Maximum.*Volume 01.*\.cbr$/, query: 'Trigun Maximum', alsoStored: true, expect: 'match', note: 'CBR (no ComicInfo, unrar first-page cover)' },
  { key: 'jojo-part-7', library: 'Mangas', match: /Part 7 Steel Ball Run.*Vol\. 100.*\.cbr$/, query: 'JoJo no Kimyou na Bouken Part 7 Steel Ball Run', alsoStored: true, expect: 'match', note: 'CBR, non-English romaji title; volume numbers 81..100+' },
  { key: 'jojolion', library: 'Mangas', match: /JoJolion.*Vol\. 20.*\.cbr$/, query: 'JoJolion', alsoStored: true, expect: 'match', note: 'CBR, short title' },
  { key: 'mob-psycho', library: 'Mangas', match: /Mob Psycho 100\/Mob Psycho 100 Vol 01\.pdf$/, query: 'Mob Psycho 100', alsoStored: false, expect: 'match', note: 'PDF, no /Info; filename fallback' },
  { key: 'blood-on-the-tracks', library: 'Mangas', match: /Blood on the Tracks v01 .*\.cbz$/, query: 'Blood on the Tracks', alsoStored: true, expect: 'match', note: 'CBZ, no ComicInfo in collection' },
  { key: 'hells-paradise', library: 'Mangas', match: /Hell's Paradise Vol\.01\.cbz$/, query: "Hell's Paradise", alsoStored: false, expect: 'match', note: 'CBZ, no ComicInfo; possessive apostrophe' },
  { key: 'centuria', library: 'Mangas', match: /Centuria\/Chapter 001\.cbz$/, query: 'Centuria', alsoStored: false, expect: 'match', note: 'CBZ, no ComicInfo' },
  { key: 'the-boxer', library: 'Mangas', match: /The Boxer.*001.*\.cbz$/, query: 'The Boxer', alsoStored: true, expect: 'match', note: 'CBZ, no ComicInfo; generic title' },
  { key: 'bugle-call', library: 'Mangas', match: /The Bugle Call.*\/c001.*\.cbz$/, query: 'The Bugle Call: Song of War', alsoStored: true, expect: 'match', note: 'CBZ, no ComicInfo; chapter-style stems + extras' },
  { key: 'greatest-estate-developer', library: 'Mangas', match: /The Greatest Estate Developer.*\/100\.epub$/, query: 'The Greatest Estate Developer', alsoStored: true, expect: 'match', note: '224-EPUB PT-BR web novel split by chapter; title is numeric "100" under fallback' },
  { key: 'kenki-renka', library: 'Mangas', match: /Kenki Renka.*unofficial_Ch\. 0/, query: 'Kenki Renka Re:Zero kara Hajimeru Isekai Seikatsu Shinmeitan', alsoStored: false, expect: 'uncertain', note: 'CBZ + ComicInfo (Re:Zero spin-off, niche)' },
  // --- Novels (EPUB OPF; nested dirs; web-novel singles) ---
  { key: 'konosuba', library: 'Novels', match: /Konosuba.*Volume 01.*\.epub$/, query: 'Konosuba', alsoStored: true, expect: 'match', note: 'EPUB with belongs-to-collection/group-position' },
  { key: 'overlord', library: 'Novels', match: /Overlord.*Volume 01.*\.epub$/, query: 'Overlord', alsoStored: true, expect: 'match', note: 'EPUB in nested Novel [EPUB]/ dir; pt-BR edition' },
  { key: 'mushoku-tensei', library: 'Novels', match: /Mushoku Tensei.*Vol\. 1 -/, query: 'Mushoku Tensei', alsoStored: true, expect: 'match', note: 'EPUB in nested EPUB/ dir; volume suffix in stem' },
  { key: 'lord-of-mysteries', library: 'Novels', match: /Lord of Mysteries\/Lord of Mysteries\.epub$/, query: 'Lord of Mysteries', alsoStored: false, expect: 'match', note: 'single EPUB web novel, pt-BR' },
  { key: 'shadow-slave', library: 'Novels', match: /Shadow Slaves\/Shadow Slave\.epub$/, query: 'Shadow Slave', alsoStored: false, expect: 'match', note: 'single EPUB web novel, pt-BR; folder "Shadow Slaves" vs title singular' },
  { key: 'omniscient-reader', library: 'Novels', match: /Omniscient Reader.*\.epub$/, query: "Omniscient Reader's Viewpoint", alsoStored: false, expect: 'match', note: 'single EPUB web novel; apostrophe' },
  { key: 'coiling-dragon', library: 'Novels', match: /Coiling Dragon\/.*\.epub$/, query: 'Coiling Dragon', alsoStored: false, expect: 'match', note: 'single EPUB web novel' },
  { key: 'release-that-witch', library: 'Novels', match: /Release that Witch\/.*\.epub$/, query: 'Release that Witch', alsoStored: false, expect: 'match', note: 'single EPUB web novel' },
  { key: 'deep-sea-embers', library: 'Novels', match: /Deep Sea Embers\/.*\.epub$/, query: 'Deep Sea Embers', alsoStored: false, expect: 'match', note: 'single EPUB web novel' },
  { key: 'tbate', library: 'Novels', match: /The Beginning After The End\/Arquivo por Volume\/.*\.epub$/, query: 'The Beginning After The End', alsoStored: true, expect: 'match', note: 'EPUB in nested Arquivo por Volume/ dir' },
  { key: 're-zero', library: 'Novels', match: /RE: Zero\/ReZero - v01.*\.epub$/, query: 'Re:Zero', alsoStored: true, expect: 'match', note: 'EPUB, stem "ReZero - v01 (Web Novel Edition)"' },
  { key: 'apotecaria', library: 'Novels', match: /Aportecaria\/Apotecaria Vol 1 /, query: 'Apotecaria', alsoStored: true, expect: 'match', note: 'folder typo "Aportecaria" vs file/OPF "Apotecaria"' },
  // --- Books ---
  { key: 'guerra-dos-chips', library: 'Books', match: /Guerra_dos_Chips\.epub$/, query: 'A guerra dos chips Chris Miller', alsoStored: true, expect: 'uncertain', note: 'pt-BR edition of "Chip War"; OPF title vs English provider entries' },
  { key: 'capella-fanfic', library: 'Books', match: /Capella IF.*\.epub$/, query: 'Capella IF Uma Estrela que Pertence Só a Você', alsoStored: true, expect: 'no_match', note: 'pt-BR Re:Zero fanfiction; expected no external entry' },
  // --- Articles ---
  { key: 'article-hqse', library: 'Articles', match: /HighQualitySoftwareEnginnering\.pdf$/, query: 'HighQualitySoftwareEnginnering', alsoStored: false, expect: 'no_match', note: 'standalone PDF article; no /Info; likely not in providers' },
  // --- Doujinshi (expected no match: nhentai one-shots are not in providers) ---
  { key: 'doujin-nhentai-234744', library: 'Doujinshi', match: /nhentai-234744/, query: 'A29S2B NieR Automata', alsoStored: true, expect: 'no_match', note: 'nhentai one-shot; ComicInfo has Series=nier automata, Writer=aoin; expected no provider entry' },
  { key: 'doujin-nhentai-448244', library: 'Doujinshi', match: /nhentai-448244/, query: 'The Escort and the Flower Girl Final Fantasy 7', alsoStored: false, expect: 'no_match', note: 'nhentai one-shot; expected no provider entry' },
];

export function sampleCandidates(catalog, log) {
  const picked = [];
  for (const spec of IDENTIFY_SAMPLES) {
    const work = catalog.works.find((w) => w.library_name === spec.library && spec.match.test(w.source_path || ''));
    if (!work) {
      log.warn(`identify sample '${spec.key}' not found in catalog (${spec.library} ${spec.match})`);
      picked.push({ ...spec, found: false, work_id: null });
      continue;
    }
    picked.push({ ...spec, found: true, work_id: work.id, stored_title: work.title, work });
  }
  return picked;
}

function failedFromBody(body) {
  if (Array.isArray(body?.failed_providers)) return body.failed_providers.map(String);
  if (Array.isArray(body?.providers)) {
    return body.providers.filter((p) => p && (p.failed || p.error)).map((p) => String(p.id || p.provider));
  }
  return null;
}

/**
 * Run Identify search for every sample: clean query always, plus (for selected
 * samples) the stored/fallback title. Attributes provider failures from the
 * response (`failed_providers` when present) or the server log delta.
 */
export async function runIdentifySearch(client, { catalog, logPath, log, sampleCap = 0, storedCap = 12 }) {
  const started = Date.now();
  const samples = sampleCandidates(catalog, log);
  const selected = sampleCap > 0 ? samples.slice(0, sampleCap) : samples;
  let logOffset = 0;
  if (logPath && existsSync(logPath)) logOffset = statSync(logPath).size;
  const results = [];
  let storedUsed = 0;
  for (const sample of selected) {
    if (!sample.found) {
      results.push({ key: sample.key, library: sample.library, found: false, expect: sample.expect, note: sample.note });
      continue;
    }
    const work = sample.work;
    const stored = sample.stored_title || '';
    // clean: explicit clean title; default: omitted q (final server: series-aware
    // default query); stored: the title currently stored (noisy fallback input).
    const queries = [
      { mode: 'clean', q: sample.query },
      { mode: 'default', q: null },
    ];
    if (sample.alsoStored && storedUsed < storedCap) {
      queries.push({ mode: 'stored', q: stored });
      storedUsed += 1;
    }
    const entry = {
      key: sample.key,
      found: true,
      library: sample.library,
      expect: sample.expect,
      note: sample.note,
      work_id: work.id,
      stored_title: stored,
      author: work.author ?? null,
      format: work.format,
      kind: work.kind,
      series_title: work.series_title ?? null,
      language: work.language ?? null,
      source_path: work.source_path,
      queries: [],
    };
    for (const query of queries) {
      const before = logPath ? await readLogSince(logPath, logOffset) : null;
      if (before) logOffset = before.offset;
      const t0 = Date.now();
      let res;
      try {
        const qs = query.q === null ? 'limit=10' : `q=${encodeURIComponent(query.q)}&limit=10`;
        res = await client.get(`/api/v1/read/works/${work.id}/identify?${qs}`, { timeoutMs: 180000 });
      } catch (error) {
        res = { ok: false, status: 0, text: String(error.message || error), json: null };
      }
      const elapsed = Date.now() - t0;
      const body = res.json || {};
      let logFailures = [];
      let logLines = [];
      if (logPath) {
        const delta = await readLogSince(logPath, logOffset);
        logOffset = delta.offset;
        const seenFailure = new Set();
        for (const f of delta.failures) {
          const key = `${f.provider}\u0000${f.error}`;
          if (seenFailure.has(key)) continue;
          seenFailure.add(key);
          logFailures.push(f);
        }
        logLines = delta.lines.filter((l) => /metadata provider search failed|WARN|ERROR/.test(l)).slice(0, 20);
      }
      const candidates = Array.isArray(body.candidates) ? body.candidates : [];
      const scores = candidates.map((c) => Number(c.score)).filter((n) => Number.isFinite(n));
      const top = candidates[0] || null;
      const runnerUp = candidates[1] || null;
      const topScore = top ? Number(top.score) : 0;
      const runnerUpScore = runnerUp ? Number(runnerUp.score) : null;
      const perProvider = {};
      for (const c of candidates) perProvider[c.provider] = (perProvider[c.provider] || 0) + 1;
      const failedProviders = failedFromBody(body);
      entry.queries.push({
        mode: query.mode,
        q: query.q,
        status: res.status,
        ok: res.ok,
        error: res.ok ? null : truncate(res.text, 200),
        elapsed_ms: elapsed,
        providers_enabled: body.providers_enabled ?? null,
        response_keys: res.json ? Object.keys(res.json) : [],
        provider_status: Array.isArray(body.provider_status) ? body.provider_status : null,
        candidate_count: candidates.length,
        any_candidate: candidates.length > 0,
        top: top
          ? {
              provider: top.provider,
              provider_id: top.provider_id,
              title: top.title,
              authors: top.authors || [],
              year: top.year ?? null,
              score: round(topScore, 4),
              format_hint: top.format_hint ?? null,
              has_overview: Boolean(top.overview),
              has_cover_url: Boolean(top.cover_url),
            }
          : null,
        top_score: candidates.length ? round(topScore, 4) : null,
        runner_up_score: runnerUp ? round(runnerUpScore, 4) : null,
        above_threshold: candidates.length ? topScore >= ACCEPT_THRESHOLD : false,
        above_ambiguity_margin: candidates.length ? topScore >= ACCEPT_THRESHOLD && (runnerUpScore === null || topScore - runnerUpScore >= AMBIGUITY_MARGIN) : false,
        score_distribution: scores.map((s) => round(s, 4)),
        per_provider: perProvider,
        failed_providers: failedProviders,
        log_failures: logFailures,
        log_lines: logLines,
        candidates,
      });
      const topInfo = top ? `top=${top.provider}:${truncate(top.title, 42)} score=${topScore.toFixed(3)} n=${candidates.length}` : 'top=none';
      const failedInfo = [...new Set([...(failedProviders || []), ...logFailures.map((f) => f.provider)])].join(',');
      const statusInfo = Array.isArray(body.provider_status) ? ` ok=${body.provider_status.filter((p) => p && p.ok).length}/${body.provider_status.length}` : '';
      log.info(`identify ${sample.key} [${query.mode}] ${Math.round(elapsed / 1000)}s ${topInfo}${failedInfo ? ` failed=[${failedInfo}]` : ''}${statusInfo}`);
      await sleep(120);
    }
    results.push(entry);
  }
  const duration = round((Date.now() - started) / 1000, 1);
  log.info(`identify search done in ${duration}s (${results.length} samples)`);
  return { generated_at: new Date().toISOString(), duration_s: duration, sample_cap: sampleCap, stored_cap: storedCap, samples: results };
}

// ---------------------------------------------------------------------------
// Magic query forms: provider:id, provider URL, ISBN, title+author/year hints
// ---------------------------------------------------------------------------

/**
 * Probe the documented special query forms against two known works. The
 * baseline server only uses the provider hint to narrow providers; the parsed
 * provider id / URL is not dereferenced (the raw string is searched as text),
 * while ISBN works through OpenLibrary's search. The report records both.
 */
export async function runMagicLookupTests(client, { identify, logPath, log }) {
  const started = Date.now();
  const byKey = new Map((identify.samples || []).filter((s) => s.found !== false).map((s) => [s.key, s]));
  const vagabond = byKey.get('vagabond');
  const golden = byKey.get('golden-kamuy');
  const guerra = byKey.get('guerra-dos-chips');
  const cases = [];
  if (vagabond) {
    cases.push(
      { work_id: vagabond.work_id, label: 'provider:id (AniList)', q: 'anilist:30642', expect: 'direct AniList id 30642 ("Vagabond")' },
      { work_id: vagabond.work_id, label: 'provider URL (AniList)', q: 'https://anilist.co/manga/30642', expect: 'direct AniList URL → id 30642' },
      { work_id: vagabond.work_id, label: 'ISBN on manga-kind work', q: 'isbn:978-0-441-17271-9', expect: 'manga kind has no ISBN-capable provider (anilist/mangadex/mangaupdates) → 0 candidates; expected with kind filter' },
      { work_id: vagabond.work_id, label: 'provider:id (OpenLibrary)', q: 'openlibrary:OL893414W', expect: 'direct OpenLibrary work OL893414W' },
      { work_id: vagabond.work_id, label: 'title + author (plain)', q: 'Vagabond Takehiko Inoue', expect: 'author hint improves/keeps ranking' },
      { work_id: vagabond.work_id, label: 'title - author (hint form)', q: 'Vagabond - Takehiko Inoue', expect: 'author hint parsed by matcher; provider recall may drop' },
      { work_id: vagabond.work_id, label: 'title (year hint)', q: 'Vagabond (1998)', expect: 'year hint nudge; title match retained' },
    );
  }
  if (golden) {
    cases.push(
      { work_id: golden.work_id, label: 'title - author (hint form)', q: 'Golden Kamuy - Satoru Noda', expect: 'author hint parsed; provider recall may drop' },
      { work_id: golden.work_id, label: 'title + author (plain)', q: 'Golden Kamuy Satoru Noda', expect: 'plain author words in query' },
    );
  }
  if (guerra) {
    cases.push(
      { work_id: guerra.work_id, label: 'ISBN (Dune)', q: 'isbn:978-0-441-17271-9', expect: 'book/novel kind → OpenLibrary ISBN lookup → Dune score 1.0' },
      { work_id: guerra.work_id, label: 'title - author (pt-BR book)', q: 'A guerra dos chips - Chris Miller', expect: 'hint stripped from provider query; pt-BR title likely not found' },
    );
  }
  let logOffset = 0;
  if (logPath && existsSync(logPath)) logOffset = statSync(logPath).size;
  const tests = [];
  for (const test of cases) {
    const before = logPath ? await readLogSince(logPath, logOffset) : null;
    if (before) logOffset = before.offset;
    const t0 = Date.now();
    let res;
    try {
      res = await client.get(`/api/v1/read/works/${test.work_id}/identify?q=${encodeURIComponent(test.q)}&limit=5`, { timeoutMs: 180000 });
    } catch (error) {
      res = { ok: false, status: 0, text: String(error.message || error), json: null };
    }
    const elapsed = Date.now() - t0;
    let logFailures = [];
    if (logPath) {
      const delta = await readLogSince(logPath, logOffset);
      logOffset = delta.offset;
      const seen = new Set();
      for (const f of delta.failures) {
        const key = `${f.provider}\u0000${f.error}`;
        if (!seen.has(key)) {
          seen.add(key);
          logFailures.push(f);
        }
      }
    }
    const body = res.json || {};
    const candidates = Array.isArray(body.candidates) ? body.candidates : [];
    tests.push({
      label: test.label,
      q: test.q,
      expect: test.expect,
      work_id: test.work_id,
      status: res.status,
      ok: res.ok,
      elapsed_ms: elapsed,
      query_echo: body.query ?? null,
      providers_enabled: body.providers_enabled ?? null,
      candidate_count: candidates.length,
      top: candidates[0] ? { provider: candidates[0].provider, provider_id: candidates[0].provider_id, title: candidates[0].title, score: round(Number(candidates[0].score), 4), authors: candidates[0].authors || [] } : null,
      top3: candidates.slice(0, 3).map((c) => ({ provider: c.provider, title: truncate(c.title, 60), score: round(Number(c.score), 4) })),
      failed: [...new Set([...(Array.isArray(body.failed_providers) ? body.failed_providers : []), ...logFailures.map((f) => f.provider)])],
      log_failures: logFailures,
      error: res.ok ? null : truncate(res.text, 200),
    });
    log.info(`magic ${test.label} q="${test.q}" → n=${candidates.length}${candidates[0] ? ` top=${candidates[0].provider}:${truncate(candidates[0].title, 36)} ${Number(candidates[0].score).toFixed(3)}` : ''}`);
    await sleep(120);
  }
  return { generated_at: new Date().toISOString(), duration_s: round((Date.now() - started) / 1000, 1), tests };
}

// ---------------------------------------------------------------------------
// Apply → queue → approve/reject flow
// ---------------------------------------------------------------------------

function dbReadWork(dataDir, workId) {
  try {
    const db = new DatabaseSync(join(dataDir, 'library.db'), { readOnly: true });
    try {
      const row = db
        .prepare(
          `SELECT id, library_id, series_id, kind, format, title, sort_title, author, year, overview, language, palette_seed, cover_rel, metadata_json, updated_at FROM read_works WHERE id = ?1`,
        )
        .get(workId);
      if (!row) return null;
      const authors = db.prepare('SELECT a.name AS name FROM read_work_authors wa JOIN read_authors a ON a.id = wa.author_id WHERE wa.work_id = ?1 ORDER BY a.id').all(workId).map((r) => r.name);
      const tags = db.prepare('SELECT t.name AS name FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id WHERE wt.work_id = ?1 ORDER BY t.id').all(workId).map((r) => r.name);
      let metadata = null;
      try {
        metadata = row.metadata_json ? JSON.parse(row.metadata_json) : null;
      } catch {
        metadata = { parse_error: true };
      }
      const { metadata_json: _raw, ...rest } = row;
      return { ...rest, authors, tags, metadata };
    } finally {
      db.close();
    }
  } catch (error) {
    return { error: String(error.message || error) };
  }
}

function applyPayloadFromCandidate(candidate, overrides = {}) {
  const payload = { provider: candidate.provider, provider_id: String(candidate.provider_id) };
  for (const key of ['title', 'overview', 'year', 'cover_url', 'tags']) {
    if (candidate[key] !== undefined && candidate[key] !== null && candidate[key] !== '') payload[key] = candidate[key];
  }
  // Candidate authors are carried by the apply request (final server applies
  // them on approval; baseline ignores the unknown field).
  if (Array.isArray(candidate.authors) && candidate.authors.length) payload.authors = candidate.authors;
  if (overrides.tags) payload.tags = overrides.tags;
  if (overrides.cover_url !== undefined) payload.cover_url = overrides.cover_url;
  if (overrides.title !== undefined) payload.title = overrides.title;
  return payload;
}

function detailSnapshot(detail) {
  if (!detail) return null;
  const w = detail.work || {};
  return {
    title: w.title ?? null,
    author: w.author ?? null,
    year: w.year ?? null,
    overview: w.overview ?? null,
    tags: w.tags ?? [],
    cover_url: w.cover_url ?? null,
    palette_seed: w.palette_seed ?? null,
    metadata_source: detail.metadata_source ?? null,
    language: detail.language ?? null,
  };
}

async function getDetail(client, workId) {
  const res = await client.get(`/api/v1/read/works/${workId}`);
  return { status: res.status, ok: res.ok, detail: res.ok ? res.json : null, error: res.ok ? null : truncate(res.text, 160) };
}

async function activityMetadata(client) {
  const res = await client.get('/api/v1/admin/activity?kind=metadata&limit=50');
  return res.ok ? res.json?.entries || [] : [];
}

/**
 * Pick candidates for the apply flow from the clean-query results:
 *  A) manga with above-threshold top candidate + external cover,
 *  B) novel with above-threshold top candidate,
 *  C) another above-threshold candidate used for an SSRF cover test + tags,
 *  D) any remaining work with a candidate (books/doujinshi preferred) for reject.
 */
export function pickApplyPlan(identify) {
  const clean = identify.samples.filter((s) => s.found !== false).map((s) => ({ sample: s, q: s.queries.find((q) => q.mode === 'clean') })).filter((x) => x.q && x.q.ok);
  const used = new Set();
  const plan = {};
  const take = (predicate, role) => {
    const found = clean.find((x) => !used.has(x.sample.work_id) && x.q.candidates && x.q.candidates.length > 0 && predicate(x));
    if (!found || !found.q.candidates[0]) return null;
    used.add(found.sample.work_id);
    return { role, key: found.sample.key, library: found.sample.library, expect: found.sample.expect, note: found.sample.note, work_id: found.sample.work_id, stored_title: found.sample.stored_title, query: found.q.q, candidate: found.q.candidates[0], top_score: found.q.top_score, cover_url: found.q.candidates[0]?.cover_url || null };
  };
  plan.approveManga = take((x) => x.sample.library === 'Mangas' && x.q.above_threshold && x.q.candidates[0]?.cover_url, 'approve-with-external-cover');
  plan.approveNovel = take((x) => x.sample.library === 'Novels' && x.q.above_threshold, 'approve-with-external-cover');
  plan.ssrfTest = take((x) => x.q.above_threshold, 'approve-with-ssrf-cover-and-tags');
  plan.reject =
    take((x) => x.sample.expect === 'no_match' && x.q.candidates.length > 0, 'reject') ||
    take((x) => !x.q.above_threshold && x.q.candidates.length > 0, 'reject') ||
    take((x) => true, 'reject');
  return plan;
}

/**
 * Execute the review-queue flow:
 *  - approve two candidates (A/B) through POST identify/apply → GET queue →
 *    POST approve; verify work metadata + cover fetch outcome + metadata_source;
 *  - approve one candidate with a loopback cover URL (SSRF must block the
 *    cover fetch while metadata still applies) + explicit tags;
 *  - reject one queued candidate and verify the work is unchanged.
 */
export async function runApplyFlow(client, { catalog, identify, dataDir, log }) {
  const started = Date.now();
  const plan = pickApplyPlan(identify);
  const flow = { generated_at: new Date().toISOString(), plan: Object.fromEntries(Object.entries(plan).map(([k, v]) => [k, v && v.candidate ? { key: v.key, library: v.library, work_id: v.work_id, query: v.query, candidate: { provider: v.candidate.provider, provider_id: v.candidate.provider_id, title: v.candidate.title, score: v.top_score, cover_url: v.candidate.cover_url || null, year: v.candidate.year ?? null } } : null])), steps: [] };
  const before = new Map();
  const steps = [
    ['approveManga', 'approve', {}],
    ['approveNovel', 'approve', {}],
    ['ssrfTest', 'approve', { ssrf: true, tags: ['Action', 'Adventure'] }],
    ['reject', 'reject', {}],
  ];
  for (const [role, action, opts] of steps) {
    const item = plan[role];
    if (!item || !item.candidate) {
      flow.steps.push({ role, action, skipped: true, reason: 'no suitable candidate for this role' });
      log.warn(`apply flow ${role}: skipped (no candidate)`);
      continue;
    }
    const workId = item.work_id;
    const beforeDetail = await getDetail(client, workId);
    before.set(role, beforeDetail.detail);
    const beforeWork = dbReadWork(dataDir, workId);
    const step = {
      role,
      action,
      work_id: workId,
      key: item.key,
      library: item.library,
      query: item.query,
      stored_title_before: item.stored_title,
      candidate: {
        provider: item.candidate.provider,
        provider_id: item.candidate.provider_id,
        title: item.candidate.title,
        authors: item.candidate.authors || [],
        year: item.candidate.year ?? null,
        has_overview: Boolean(item.candidate.overview),
        has_cover_url: Boolean(item.candidate.cover_url),
        cover_url: item.candidate.cover_url || null,
      },
      before: { detail: detailSnapshot(beforeDetail.detail), db: beforeWork },
      events: [],
    };
    const payload = applyPayloadFromCandidate(item.candidate, opts);
    if (opts.ssrf) payload.cover_url = 'http://127.0.0.1:1/ssrf-test-cover.jpg';
    if (opts.tags) payload.tags = opts.tags;
    step.apply_payload = { ...payload, overview: payload.overview ? `${String(payload.overview).slice(0, 80)}…` : undefined };
    // 1) enqueue via POST identify/apply.
    const t0 = Date.now();
    const applyRes = await client.post(`/api/v1/read/works/${workId}/identify/apply`, payload);
    step.events.push({ step: 'apply', status: applyRes.status, ok: applyRes.ok, ms: Date.now() - t0, response: applyRes.ok ? { applied: applyRes.json?.applied, queued_for_review: applyRes.json?.queued_for_review, work: { id: applyRes.json?.work?.id, title: applyRes.json?.work?.title } } : truncate(applyRes.text, 300) });
    if (!applyRes.ok) {
      step.error = `apply failed: HTTP ${applyRes.status} ${truncate(applyRes.text, 200)}`;
      step.after = { detail: detailSnapshot((await getDetail(client, workId)).detail), db: dbReadWork(dataDir, workId) };
      flow.steps.push(step);
      log.warn(`apply flow ${role}: ${step.error}`);
      continue;
    }
    // 2) inspect the pending queue item.
    const q1 = await client.get('/api/v1/admin/metadata/queue?status=pending&limit=200');
    const pending = (q1.json?.items || []).filter((it) => it.work_id === workId);
    const qItem = pending.sort((a, b) => b.id - a.id)[0] || null;
    step.queue_after_apply = {
      status: q1.status,
      pending_total: q1.json?.pending ?? null,
      items_for_work: pending.length,
      item: qItem ? { id: qItem.id, provider: qItem.provider, provider_id: qItem.provider_id, status: qItem.status, work_title: qItem.work_title, candidate: qItem.candidate } : null,
    };
    if (!qItem) {
      step.error = 'apply ok but no pending queue item found';
      flow.steps.push(step);
      log.warn(`apply flow ${role}: ${step.error}`);
      continue;
    }
    // 3) approve or reject.
    const t1 = Date.now();
    const actionRes = await client.post(`/api/v1/admin/metadata/queue/${qItem.id}/${action}`, {});
    step.events.push({ step: action, item_id: qItem.id, status: actionRes.status, ok: actionRes.ok, ms: Date.now() - t1, response: actionRes.ok ? { applied: actionRes.json?.applied, queued_for_review: actionRes.json?.queued_for_review, ok: actionRes.json?.ok, work_title: actionRes.json?.work?.title } : truncate(actionRes.text, 300) });
    if (!actionRes.ok) {
      step.error = `${action} failed: HTTP ${actionRes.status} ${truncate(actionRes.text, 200)}`;
      flow.steps.push(step);
      log.warn(`apply flow ${role}: ${step.error}`);
      continue;
    }
    // 4) queue state + work state after.
    const q2 = await client.get('/api/v1/admin/metadata/queue?limit=200');
    step.queue_after_action = {
      status: q2.status,
      pending: q2.json?.pending ?? null,
      item: (q2.json?.items || []).find((it) => it.id === qItem.id) || null,
    };
    const afterDetail = await getDetail(client, workId);
    const afterWork = dbReadWork(dataDir, workId);
    step.after = { detail: detailSnapshot(afterDetail.detail), db: afterWork };
    // 5) cover bytes via the artwork route (approve caches a fetched external
    //    cover; SSRF-blocked URLs must leave no artwork).
    const afterCoverUrl = afterDetail.detail?.work?.cover_url || null;
    step.artwork_after = afterCoverUrl ? await rawGet(client, afterCoverUrl, { timeoutMs: 30000 }) : { url: null, status: 0, ok: false, note: 'work has no cover_url after action' };
    // 6) metadata activity (cover warnings, applies).
    const activity = await activityMetadata(client);
    step.activity = activity.slice(0, 12).map((e) => ({ kind: e.kind, level: e.level, message: e.message, created_at: e.created_at }));
    // 7) diff summary (before → after).
    const b = step.before.detail || {};
    const a = step.after.detail || {};
    step.diff = {
      title_changed: b.title !== a.title,
      author_changed: b.author !== a.author,
      year_changed: b.year !== a.year,
      overview_changed: b.overview !== a.overview,
      tags_before: b.tags || [],
      tags_after: a.tags || [],
      tags_changed: JSON.stringify(b.tags || []) !== JSON.stringify(a.tags || []),
      cover_url_before: b.cover_url || null,
      cover_url_after: a.cover_url || null,
      palette_before: b.palette_seed ?? null,
      palette_after: a.palette_seed ?? null,
      metadata_source_before: b.metadata_source ?? null,
      metadata_source_after: a.metadata_source ?? null,
      metadata_json_keys_after: step.after.db?.metadata ? Object.keys(step.after.db.metadata) : [],
      metadata_source_db_after: step.after.db?.metadata?.metadata_source ?? null,
    };
    if (action === 'approve') {
      step.cover_outcome = {
        attempted_url: payload.cover_url || null,
        ssrf_test: Boolean(opts.ssrf),
        artwork_status: step.artwork_after.status,
        artwork_bytes: step.artwork_after.bytes ?? 0,
        artwork_magic: step.artwork_after.magic ?? null,
        artwork_content_type: step.artwork_after.content_type ?? null,
        activity_warnings: step.activity.filter((e) => /cover|metadata\.cover/i.test(e.kind) || /cover/i.test(e.message)),
      };
    }
    flow.steps.push(step);
    log.info(`apply flow ${role}: ${action} work#${workId} → title "${truncate(step.diff.title_changed ? a.title : b.title, 48)}" (changed=${step.diff.title_changed}), cover=${step.artwork_after.status}/${step.artwork_after.bytes || 0}B, metadata_source=${step.diff.metadata_source_after || 'null'}`);
    await sleep(150);
  }

  // Final queue state + activity snapshot.
  const qFinal = await client.get('/api/v1/admin/metadata/queue?limit=200');
  flow.queue_final = { status: qFinal.status, pending: qFinal.json?.pending ?? null, items: (qFinal.json?.items || []).map((it) => ({ id: it.id, work_id: it.work_id, work_title: it.work_title, provider: it.provider, provider_id: it.provider_id, status: it.status, created_at: it.created_at, reviewed_at: it.reviewed_at ?? null })) };
  flow.activity_final = (await activityMetadata(client)).slice(0, 30).map((e) => ({ kind: e.kind, level: e.level, message: e.message, created_at: e.created_at }));
  flow.duration_s = round((Date.now() - started) / 1000, 1);
  return flow;
}
