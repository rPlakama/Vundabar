// Vundabar literature metadata audit — auto-match, field locks ("Do Not
// Match"), review aliases/dismiss and warm re-scan preservation checks.
//
// Final-server capabilities (metadata_review.rs, added by the metadata
// teammate): POST /admin/metadata/match (opt-in background sweep),
// GET /admin/metadata/match/{job_id}, GET/PATCH /admin/metadata/locks,
// GET /admin/metadata/review[/{work_id}], POST /admin/metadata/review/{work_id}/dismiss.
// All mutations touch the throwaway server DB only.

import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { sha256Hex, sleep, truncate } from './metadata-common.mjs';
import { rawGet } from './metadata-collect.mjs';

async function getDetail(client, workId) {
  const res = await client.get(`/api/v1/read/works/${workId}`);
  return res.ok ? res.json : null;
}

function detailSnap(detail) {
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
  };
}

function dbRow(dataDir, workId) {
  try {
    const db = new DatabaseSync(join(dataDir, 'library.db'), { readOnly: true });
    try {
      const row = db
        .prepare('SELECT id, title, sort_title, author, year, overview, language, palette_seed, cover_rel, metadata_json, updated_at FROM read_works WHERE id = ?1')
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

async function artworkInfo(client, workId) {
  const res = await rawGet(client, `/api/v1/read/artwork/work/${workId}/cover`, { timeoutMs: 30000 });
  return {
    status: res.status,
    bytes: res.bytes ?? 0,
    magic: res.magic ?? null,
    content_type: res.content_type ?? null,
    sha256: res.bytes ? sha256Hex(Buffer.from(res.raw ?? [])) : null,
    url: res.url,
  };
}

/**
 * Fetch artwork bytes with a hash (rawGet keeps bytes only in local scope, so
 * re-fetch through the same session cookie and hash here).
 */
async function artworkHash(client, workId) {
  try {
    const res = await fetch(`${client.baseUrl}/api/v1/read/artwork/work/${workId}/cover`, {
      headers: { Cookie: client.cookieHeader(), Accept: '*/*' },
      signal: AbortSignal.timeout(30000),
      redirect: 'manual',
    });
    const buf = Buffer.from(await res.arrayBuffer());
    return { status: res.status, bytes: buf.length, content_type: res.headers.get('content-type'), sha256: sha256Hex(buf) };
  } catch (error) {
    return { status: 0, bytes: 0, error: String(error.message || error) };
  }
}

async function snapshot(client, dataDir, workId) {
  const detail = await getDetail(client, workId);
  const art = await artworkHash(client, workId);
  return { detail: detailSnap(detail), db: dbRow(dataDir, workId), artwork: art };
}

function diffSnap(before, after) {
  const b = before.detail || {};
  const a = after.detail || {};
  const bm = before.db?.metadata || {};
  const am = after.db?.metadata || {};
  const keysB = Object.keys(bm).sort();
  const keysA = Object.keys(am).sort();
  return {
    title_changed: b.title !== a.title,
    author_changed: b.author !== a.author,
    year_changed: b.year !== a.year,
    overview_changed: b.overview !== a.overview,
    tags_changed: JSON.stringify(b.tags || []) !== JSON.stringify(a.tags || []),
    metadata_source_before: b.metadata_source ?? null,
    metadata_source_after: a.metadata_source ?? null,
    palette_before: b.palette_seed ?? null,
    palette_after: a.palette_seed ?? null,
    artwork_before: before.artwork,
    artwork_after: after.artwork,
    artwork_changed: before.artwork?.sha256 !== after.artwork?.sha256,
    metadata_keys_before: keysB,
    metadata_keys_after: keysA,
    auto_matched: am.auto_matched === true,
    auto_matched_provider: am.auto_matched_provider ?? null,
    auto_matched_provider_id: am.auto_matched_provider_id ?? null,
    auto_matched_score: am.auto_matched_score ?? null,
    auto_matched_title: am.auto_matched_title ?? null,
    auto_matched_query: am.auto_matched_query ?? null,
    cover_source_after: am.cover_source ?? null,
    do_not_match_after: am.do_not_match ?? null,
  };
}

async function pollMatch(client, jobId, { timeoutMs = 150000, log } = {}) {
  const started = Date.now();
  const updates = [];
  let last = null;
  for (;;) {
    const res = await client.get(`/api/v1/admin/metadata/match/${encodeURIComponent(jobId)}`);
    if (!res.ok) {
      return { ok: false, status: res.status, error: truncate(res.text, 200), updates, final: null };
    }
    const body = res.json || {};
    last = body;
    updates.push({ t_ms: Date.now() - started, status: body.status, pct: body.pct ?? null, message: body.message ?? null, done: body.done ?? null });
    if (body.done === true || ['completed', 'failed', 'cancelled'].includes(body.status)) {
      return { ok: true, status: res.status, updates, final: body, duration_ms: Date.now() - started };
    }
    if (Date.now() - started > timeoutMs) {
      return { ok: false, timed_out: true, updates, final: body };
    }
    await sleep(700);
  }
}

async function startMatch(client, body, { log, timeoutMs = 150000 } = {}) {
  const t0 = Date.now();
  const res = await client.post('/api/v1/admin/metadata/match', body);
  const entry = { request: body, start_status: res.status, start_ok: res.ok, start_ms: Date.now() - t0, response: res.ok ? res.json : truncate(res.text, 300), updates: [], final: null, duration_ms: null };
  if (!res.ok) return entry;
  const jobId = res.json?.job_id;
  if (!jobId) {
    entry.error = 'match response missing job_id';
    return entry;
  }
  const polled = await pollMatch(client, jobId, { timeoutMs, log });
  entry.job_id = jobId;
  entry.updates = polled.updates;
  entry.final = polled.final;
  entry.duration_ms = polled.duration_ms ?? null;
  entry.ok = polled.ok;
  if (polled.error) entry.error = polled.error;
  if (polled.timed_out) entry.timed_out = true;
  return entry;
}

function candidatePayload(candidate, workTitle) {
  const payload = { provider: candidate.provider, provider_id: String(candidate.provider_id), title: workTitle };
  if (candidate.overview) payload.overview = candidate.overview;
  if (candidate.year !== null && candidate.year !== undefined) payload.year = candidate.year;
  if (candidate.cover_url) payload.cover_url = candidate.cover_url;
  if (Array.isArray(candidate.authors) && candidate.authors.length) payload.authors = candidate.authors;
  return payload;
}

/**
 * Run locks → auto-match (match / fill / skip) → review aliases/dismiss →
 * warm rescan preservation. Returns a review.json-shaped object.
 */
export async function runReviewFlow(client, { catalog, identify, dataDir, log }) {
  const started = Date.now();
  const worksByKey = new Map((identify?.samples || []).filter((s) => s.found !== false).map((s) => [s.key, s]));
  const workIdOf = (key) => worksByKey.get(key)?.work_id ?? null;
  const titleOf = (key) => worksByKey.get(key)?.stored_title ?? null;
  const review = {
    generated_at: new Date().toISOString(),
    availability: {},
    locks: {},
    auto_match: [],
    review_alias: {},
    rescan: {},
    activity: [],
  };

  // --- capability probe -----------------------------------------------------
  const locks0 = await client.get('/api/v1/admin/metadata/locks');
  const review0 = await client.get('/api/v1/admin/metadata/review?limit=5');
  review.availability = {
    locks: { status: locks0.status, ok: locks0.ok },
    review: { status: review0.status, ok: review0.ok },
    match_route: null,
  };
  if (!locks0.ok || !review0.ok) {
    review.note = 'auto-match/locks/review routes not available on this server build (baseline)';
    review.duration_s = 0.1;
    log.info('review flow: auto-match/locks/review routes unavailable — skipped');
    return review;
  }
  log.info(`review flow: locks=${JSON.stringify(locks0.json?.work_ids || [])}, pending=${review0.json?.pending ?? '?'}`);

  // --- 1) locks: GET → lock → locked work is ineligible → unlock -------------
  const lockKey = 'tokyo-ghoul';
  const lockId = workIdOf(lockKey);
  if (lockId) {
    const before = await snapshot(client, dataDir, lockId);
    const lockRes = await client.patch('/api/v1/admin/metadata/locks', { work_ids: [lockId], locked: true });
    const afterLock = await client.get('/api/v1/admin/metadata/locks');
    const lockedDb = dbRow(dataDir, lockId);
    const matchRes = await client.post('/api/v1/admin/metadata/match', { work_id: lockId });
    const afterUnlock = await (async () => {
      const un = await client.patch('/api/v1/admin/metadata/locks', { work_ids: [lockId], locked: false });
      const ls = await client.get('/api/v1/admin/metadata/locks');
      return { unlock_status: un.status, unlock_ok: un.ok, work_ids: ls.json?.work_ids || [] };
    })();
    review.locks = {
      work_id: lockId,
      key: lockKey,
      title: before.detail?.title ?? null,
      patch_status: lockRes.status,
      patch_ok: lockRes.ok,
      locked_list_after: afterLock.json?.work_ids || [],
      do_not_match_in_db: lockedDb?.metadata?.do_not_match ?? null,
      locked_work_match_status: matchRes.status,
      locked_work_match_ok: matchRes.ok,
      locked_work_match_body: matchRes.ok ? matchRes.json : truncate(matchRes.text, 200),
      locked_work_ineligible: matchRes.status === 409 || (matchRes.ok && (matchRes.json?.works ?? 0) === 0),
      unlock: afterUnlock,
      unlocked_clean: afterUnlock.unlock_ok && !(afterUnlock.work_ids || []).includes(lockId),
      work_unchanged_after_lock: !(await snapshot(client, dataDir, lockId)).db?.metadata?.do_not_match,
    };
    log.info(`review flow locks: lock#${lockId} patch=${lockRes.status}; match on locked work → ${matchRes.status} (ineligible=${review.locks.locked_work_ineligible}); unlock ok=${afterUnlock.unlock_ok}`);
  } else {
    review.locks = { skipped: true, reason: 'tokyo-ghoul sample missing' };
  }

  // --- 2) auto-match: confident match, fill-missing, and skip -----------------
  const autoCases = [
    { role: 'match-existing-metadata', key: 'golden-kamuy', note: 'series "Golden Kamuy"; ComicInfo already fills author/year; expect overview/cover added, title preserved' },
    { role: 'fill-missing-fields', key: 'the-boxer', note: 'no ComicInfo; author/year/overview empty; expect author/year/overview/cover filled, title preserved' },
    { role: 'skip-ambiguous', key: 'deep-sea-embers', note: 'top candidate is the unrelated OpenLibrary "Deep Sea" (0.907); conservative policy should skip (or risk a wrong auto-accept)' },
  ];
  for (const c of autoCases) {
    const workId = workIdOf(c.key);
    if (!workId) {
      review.auto_match.push({ role: c.role, key: c.key, skipped: true, reason: 'sample missing' });
      continue;
    }
    const before = await snapshot(client, dataDir, workId);
    const started = Date.now();
    const match = await startMatch(client, { work_id: workId }, { log, timeoutMs: 180000 });
    const after = await snapshot(client, dataDir, workId);
    const diff = diffSnap(before, after);
    const finalMessage = match.final?.message || '';
    const matched = /matched 1/i.test(finalMessage);
    const skipped = /matched 0, skipped 1/i.test(finalMessage);
    const entry = {
      role: c.role,
      key: c.key,
      note: c.note,
      work_id: workId,
      title_before: before.detail?.title ?? null,
      title_after: after.detail?.title ?? null,
      start_status: match.start_status,
      start_ok: match.start_ok,
      start_response: match.response,
      job_id: match.job_id || null,
      updates: match.updates,
      duration_ms: match.duration_ms ?? Date.now() - started,
      final: match.final ? { status: match.final.status, done: match.final.done, pct: match.final.pct, message: match.final.message } : null,
      matched,
      skipped,
      before: { detail: before.detail, artwork: before.artwork, metadata_keys: before.db?.metadata ? Object.keys(before.db.metadata).sort() : [] },
      after: { detail: after.detail, artwork: after.artwork, metadata_keys: after.db?.metadata ? Object.keys(after.db.metadata).sort() : [] },
      diff,
      error: match.error || null,
    };
    review.auto_match.push(entry);
    log.info(`review flow auto-match ${c.role} (${c.key} #${workId}): start=${match.start_status} job=${match.job_id || '-'} final="${truncate(finalMessage, 60)}" title ${entry.title_before === entry.title_after ? 'unchanged' : 'CHANGED'} author ${diff.author_changed ? 'changed' : 'same'} overview ${diff.overview_changed ? 'changed' : 'same'} source=${diff.metadata_source_after || 'null'} auto=${diff.auto_matched}`);
    await sleep(150);
  }

  // --- 3) review aliases + dismiss -------------------------------------------
  const dismissKey = 'centuria';
  const dismissId = workIdOf(dismissKey);
  const dismissSample = identify?.samples?.find((s) => s.key === dismissKey);
  const dismissClean = dismissSample?.queries?.find((q) => q.mode === 'clean');
  const dismissCandidate = dismissClean?.candidates?.[0];
  if (dismissId && dismissCandidate) {
    const before = await snapshot(client, dataDir, dismissId);
    const payload = candidatePayload(dismissCandidate, before.detail?.title || titleOf(dismissKey) || 'Centuria');
    const applyRes = await client.post(`/api/v1/read/works/${dismissId}/identify/apply`, payload);
    const list = await client.get('/api/v1/admin/metadata/review?limit=50');
    const forWork = await client.get(`/api/v1/admin/metadata/review/${dismissId}?limit=20`);
    const dismissRes = await client.post(`/api/v1/admin/metadata/review/${dismissId}/dismiss`, {});
    const afterList = await client.get('/api/v1/admin/metadata/review?limit=50');
    const afterForWork = await client.get(`/api/v1/admin/metadata/review/${dismissId}?limit=20`);
    const after = await snapshot(client, dataDir, dismissId);
    review.review_alias = {
      work_id: dismissId,
      key: dismissKey,
      candidate: { provider: dismissCandidate.provider, provider_id: dismissCandidate.provider_id, title: truncate(dismissCandidate.title, 70), score: dismissCandidate.score },
      apply_status: applyRes.status,
      apply_ok: applyRes.ok,
      review_list_status: list.status,
      pending_after_apply: list.json?.pending ?? null,
      for_work_after_apply: { pending: forWork.json?.pending ?? null, items: (forWork.json?.items || []).map((i) => ({ id: i.id, status: i.status, work_id: i.work_id })) },
      dismiss_status: dismissRes.status,
      dismiss_ok: dismissRes.ok,
      pending_after_dismiss: afterList.json?.pending ?? null,
      for_work_after_dismiss: { pending: afterForWork.json?.pending ?? null, items: (afterForWork.json?.items || []).map((i) => ({ id: i.id, status: i.status })) },
      work_unchanged: before.detail?.title === after.detail?.title && before.detail?.overview === after.detail?.overview && (before.detail?.tags || []).join('|') === (after.detail?.tags || []).join('|'),
      title_before: before.detail?.title ?? null,
      title_after: after.detail?.title ?? null,
    };
    log.info(`review flow review-alias (${dismissKey} #${dismissId}): apply=${applyRes.status} pending=${list.json?.pending ?? '?'} → dismiss=${dismissRes.status} pending=${afterList.json?.pending ?? '?'} unchanged=${review.review_alias.work_unchanged}`);
  } else {
    review.review_alias = { skipped: true, reason: 'centuria sample/candidate missing' };
  }

  // --- 4) warm rescan preservation (external metadata / cover / auto-match) ---
  const preserveKeys = ['vinland-saga', 'konosuba', 'vagabond', 'golden-kamuy', 'the-boxer'];
  const preserveIds = preserveKeys.map((key) => ({ key, id: workIdOf(key) })).filter((x) => x.id);
  const beforeScan = {};
  for (const { key, id } of preserveIds) beforeScan[id] = await snapshot(client, dataDir, id);
  const scanRes = await client.post('/api/v1/admin/scan', {});
  const scanStart = Date.now();
  let scansFinal = [];
  for (;;) {
    const sres = await client.get('/api/v1/admin/scans');
    const scans = (sres.ok && Array.isArray(sres.json) ? sres.json : []).filter((s) => s.scan_id && s.started_at >= scanStart - 5000);
    scansFinal = scans;
    if (scans.length && scans.every((s) => s.done)) break;
    if (Date.now() - scanStart > 180000) break;
    await sleep(800);
  }
  const scanWall = Date.now() - scanStart;
  const afterScan = {};
  for (const { key, id } of preserveIds) afterScan[id] = await snapshot(client, dataDir, id);
  const preserve = preserveIds.map(({ key, id }) => {
    const b = beforeScan[id];
    const a = afterScan[id];
    const d = diffSnap(b, a);
    const bm = b.db?.metadata || {};
    const am = a.db?.metadata || {};
    const persistentKeys = ['metadata_source', 'provider_id', 'identified_at', 'cover_source', 'auto_matched', 'auto_matched_provider', 'auto_matched_title', 'auto_matched_query', 'source', 'sources'];
    const missing = persistentKeys.filter((k) => bm[k] !== undefined && JSON.stringify(bm[k]) !== JSON.stringify(am[k]));
    return {
      key,
      work_id: id,
      title: a.detail?.title ?? null,
      detail_unchanged: JSON.stringify(b.detail) === JSON.stringify(a.detail),
      artwork_sha256_same: b.artwork?.sha256 === a.artwork?.sha256,
      artwork_bytes_before: b.artwork?.bytes ?? null,
      artwork_bytes_after: a.artwork?.bytes ?? null,
      metadata_source_after: d.metadata_source_after,
      auto_matched_after: d.auto_matched,
      cover_source_after: d.cover_source_after,
      persistent_keys_missing_or_changed: missing,
      diff: { title_changed: d.title_changed, author_changed: d.author_changed, year_changed: d.year_changed, overview_changed: d.overview_changed, tags_changed: d.tags_changed, palette_changed: d.palette_before !== d.palette_after },
    };
  });
  review.rescan = {
    mode: 'warm rescan after apply/auto-match (unchanged files are stat-gated; a forced re-extract cannot be triggered without modifying library files)',
    scans: scansFinal.map((s) => ({ library: s.library_name, phase: s.phase, done: s.done, files_total: s.files_total, files_done: s.files_done, items_created: s.items_created, items_updated: s.items_updated, items_skipped: s.items_skipped, errors: s.errors })),
    wall_ms: scanWall,
    preserved: preserve,
    all_preserved: preserve.every((p) => p.detail_unchanged && p.artwork_sha256_same && p.persistent_keys_missing_or_changed.length === 0),
  };
  log.info(`review flow rescan: ${scanWall}ms, preserved ${preserve.filter((p) => p.detail_unchanged && p.artwork_sha256_same && p.persistent_keys_missing_or_changed.length === 0).length}/${preserve.length} works`);

  // --- activity tail ----------------------------------------------------------
  const act = await client.get('/api/v1/admin/activity?kind=metadata&limit=60');
  review.activity = (act.ok ? act.json?.entries || [] : []).slice(0, 40).map((e) => ({ kind: e.kind, level: e.level, message: truncate(e.message, 150), created_at: e.created_at }));
  review.duration_s = Math.round((Date.now() - started) / 100) / 10;
  return review;
}
