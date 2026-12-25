// Vundabar literature metadata audit — external-metadata / external-cover /
// field-lock preservation check across a real re-extract rescan.
//
// Motivation: unchanged files are stat-gated on a warm rescan, so a plain
// rescan never exercises the "Update" merge path. This check uses a tiny
// throwaway server (one small library, e.g. Doujinshi) and forces a re-extract
// of one applied work by removing its rebuildable `archive_entries` cache rows
// from the throwaway `media.db` (the scanner's `needs_cache_refresh` then
// selects Action::Update). The literature directory is never touched.
//
// Reproduce:
//   nix develop .# --command node scripts/metadata-audit.mjs --preserve-check \
//     --server-bin server/target/debug/vundabar-server \
//     --output-dir .nix-state/literature-audit/preserve-check
//
// Run with the post-final binary (metadata 22:53:16 build with
// `purge_work_content_keep_cover`); baseline/pre-fix binaries may lose the
// external cover on this path.

import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { sha256Hex, sleep, truncate, writeJson } from './metadata-common.mjs';
import {
  ensureAdmin,
  enableAllProviders,
  listReadLibraries,
  spawnAuditServer,
  triggerScans,
  waitForScans,
} from './metadata-server.mjs';
import { rawGet } from './metadata-collect.mjs';

const EXTERNAL_COVER = 'https://covers.openlibrary.org/b/id/13619719-M.jpg';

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

function dbWork(dataDir, workId) {
  const db = new DatabaseSync(join(dataDir, 'library.db'), { readOnly: true });
  try {
    const row = db.prepare('SELECT id, title, sort_title, author, year, overview, palette_seed, cover_rel, metadata_json FROM read_works WHERE id = ?1').get(workId);
    const authors = db.prepare('SELECT a.name AS name FROM read_work_authors wa JOIN read_authors a ON a.id = wa.author_id WHERE wa.work_id = ?1 ORDER BY a.id').all(workId).map((r) => r.name);
    const tags = db.prepare('SELECT t.name AS name FROM read_work_tags wt JOIN read_tags t ON t.id = wt.tag_id WHERE wt.work_id = ?1 ORDER BY t.id').all(workId).map((r) => r.name);
    let metadata = null;
    try {
      metadata = row.metadata_json ? JSON.parse(row.metadata_json) : null;
    } catch {
      metadata = { parse_error: true };
    }
    return { ...row, authors, tags, metadata };
  } finally {
    db.close();
  }
}

function mediaCounts(dataDir, workId) {
  const db = new DatabaseSync(join(dataDir, 'media.db'), { readOnly: true });
  try {
    const archive = db.prepare('SELECT COUNT(*) AS c FROM archive_entries WHERE work_id = ?1').get(workId)?.c ?? 0;
    const artwork = db.prepare("SELECT COUNT(*) AS c FROM artwork_cache WHERE entry_kind = 'read_work' AND entry_id = ?1").get(workId)?.c ?? 0;
    return { archive_entries: archive, artwork_rows: artwork };
  } catch (error) {
    return { error: String(error.message || error) };
  } finally {
    db.close();
  }
}

/** Delete one work's rebuildable archive_entries rows so the next scan re-extracts it. */
function dropArchiveCache(dataDir, workId) {
  const db = new DatabaseSync(join(dataDir, 'media.db'));
  try {
    db.exec('PRAGMA busy_timeout = 5000');
    const before = db.prepare('SELECT COUNT(*) AS c FROM archive_entries WHERE work_id = ?1').get(workId)?.c ?? 0;
    db.prepare('DELETE FROM archive_entries WHERE work_id = ?1').run(workId);
    const after = db.prepare('SELECT COUNT(*) AS c FROM archive_entries WHERE work_id = ?1').get(workId)?.c ?? 0;
    return { before, after };
  } finally {
    db.close();
  }
}

async function detailSnap(client, dataDir, workId) {
  const res = await client.get(`/api/v1/read/works/${workId}`);
  const detail = res.ok ? res.json : null;
  const w = detail?.work || {};
  return {
    title: w.title ?? null,
    author: w.author ?? null,
    year: w.year ?? null,
    overview: w.overview ?? null,
    tags: w.tags ?? [],
    cover_url: w.cover_url ?? null,
    palette_seed: w.palette_seed ?? null,
    metadata_source: detail?.metadata_source ?? null,
    artwork: await artworkHash(client, workId),
    db: dbWork(dataDir, workId),
    media: mediaCounts(dataDir, workId),
  };
}

function eq(a, b) {
  return JSON.stringify(a) === JSON.stringify(b);
}

/**
 * Run the preservation check on a throwaway server with the selected small
 * library (default Doujinshi). Returns a preserve-check.json-shaped object.
 */
export async function runPreserveCheck({ bin, port, literatureDir, libraries, outputDir, keepTmp, log, scanTimeoutMs = 600000 }) {
  const started = Date.now();
  const result = { generated_at: new Date().toISOString(), binary: { path: bin, sha256: null, mtime: null }, library: libraries.map((l) => l.name), steps: [], assertions: {}, all_ok: false };
  const server = await spawnAuditServer({ bin, port, literatureDir, libraries, outputDir, keepTmp, log });
  result.binary.sha256 = server.bin_sha256;
  const client = (await import('./metadata-server.mjs')).newHttpClient(server.baseUrl);
  try {
    await ensureAdmin(client, log);
    await enableAllProviders(client);
    const libs = await listReadLibraries(client);
    const triggered = await triggerScans(client, { libraries: libs, selectedNames: libs.map((l) => l.name), log });
    const scan = await waitForScans(client, triggered, { timeoutMs: scanTimeoutMs, log, label: 'preserve-scan' });
    result.scan = { timed_out: scan.timed_out, final: Object.fromEntries(Object.entries(scan.final).map(([k, s]) => [k, { phase: s.phase, files_total: s.files_total, items_created: s.items_created, items_updated: s.items_updated, items_skipped: s.items_skipped, errors: s.errors }])) };

    // Pick two works: A = apply external metadata+cover; B = lock target.
    const workList = [];
    for (const lib of libs) {
      const res = await client.get(`/api/v1/read/libraries/${lib.id}/works?limit=100&sort=title&order=asc`);
      for (const w of res.json?.works || []) workList.push({ ...w, library: lib.name });
    }
    const workA = workList.find((w) => w.format === 'cbz') || workList[0];
    const workB = workList.find((w) => w.id !== workA.id && w.format === 'cbz') || workList.find((w) => w.id !== workA.id);
    if (!workA || !workB) throw new Error('preserve check needs at least two works in the selected libraries');
    result.works = { applied: { id: workA.id, title_before: workA.title, library: workA.library }, locked: { id: workB.id, title: workB.title, library: workB.library } };

    // 1) apply external metadata + external cover + authors + tags for A.
    const beforeA = await detailSnap(client, server.dataDir, workA.id);
    const payload = {
      provider: 'anilist',
      provider_id: '30642',
      title: 'Preserve Check External Title',
      overview: 'External overview written by the literature audit preservation check.',
      year: 2001,
      cover_url: EXTERNAL_COVER,
      tags: ['ExternalTag', 'PreserveCheck'],
      authors: ['Test Author', 'Second Author'],
    };
    const applyRes = await client.post(`/api/v1/read/works/${workA.id}/identify/apply`, payload);
    const queue = await client.get('/api/v1/admin/metadata/queue?status=pending&limit=200');
    const item = (queue.json?.items || []).filter((i) => i.work_id === workA.id).sort((a, b) => b.id - a.id)[0];
    const approveRes = item ? await client.post(`/api/v1/admin/metadata/queue/${item.id}/approve`, {}) : { status: 0, ok: false, text: 'no queue item' };
    const afterApply = await detailSnap(client, server.dataDir, workA.id);
    result.steps.push({ step: 'apply+approve', work_id: workA.id, apply_status: applyRes.status, queue_item: item?.id ?? null, approve_status: approveRes.status, apply_error: approveRes.ok ? null : truncate(approveRes.text, 200) });
    const A = result.assertions;
    A.external_metadata_applied = afterApply.title === payload.title && afterApply.author === 'Test Author, Second Author' && afterApply.year === 2001 && afterApply.overview === payload.overview && eq([...afterApply.tags].sort(), [...payload.tags].sort());
    A.authors_rows_applied = eq(afterApply.db.authors, ['Test Author', 'Second Author']);
    A.cover_cached_external = afterApply.artwork.status === 200 && afterApply.artwork.bytes > 500 && afterApply.db.metadata?.cover_source === 'external' && afterApply.metadata_source === 'anilist';
    A.apply_before_cover_bytes = beforeA.artwork.bytes;
    A.apply_after_cover_bytes = afterApply.artwork.bytes;
    A.apply_cover_changed = beforeA.artwork.sha256 !== afterApply.artwork.sha256;
    log.info(`preserve: apply/approve #${workA.id} → title="${afterApply.title}" author="${afterApply.author}" cover=${afterApply.artwork.status}/${afterApply.artwork.bytes}B external=${afterApply.db.metadata?.cover_source}`);

    // 2) lock B and verify auto-match refuses to select it.
    const lockRes = await client.patch('/api/v1/admin/metadata/locks', { work_ids: [workB.id], locked: true });
    const locks1 = await client.get('/api/v1/admin/metadata/locks');
    const dbB = dbWork(server.dataDir, workB.id);
    const matchLocked = await client.post('/api/v1/admin/metadata/match', { work_id: workB.id });
    result.steps.push({ step: 'lock+match', work_id: workB.id, patch_status: lockRes.status, locks: locks1.json?.work_ids || [], do_not_match: dbB.metadata?.do_not_match ?? null, match_status: matchLocked.status, match_body: matchLocked.ok ? matchLocked.json : truncate(matchLocked.text, 160) });
    A.lock_persisted_in_db = dbB.metadata?.do_not_match === true;
    A.locked_work_ineligible_for_match = matchLocked.status === 409 || (matchLocked.ok && (matchLocked.json?.works ?? 0) === 0);
    log.info(`preserve: lock #${workB.id} → do_not_match=${dbB.metadata?.do_not_match}; match on locked work HTTP ${matchLocked.status}`);

    // 3) force a real re-extract of A by dropping its rebuildable archive cache
    //    rows from the throwaway media.db, then rescan.
    const dropped = dropArchiveCache(server.dataDir, workA.id);
    const beforeRescan = await detailSnap(client, server.dataDir, workA.id);
    const t0 = Date.now();
    const scan2 = await client.post('/api/v1/admin/scan', { library_id: workA.library_id ?? workA.library_id });
    const scanStart = Date.now();
    let scansFinal = [];
    for (;;) {
      const sres = await client.get('/api/v1/admin/scans');
      const scans = (sres.ok && Array.isArray(sres.json) ? sres.json : []).filter((s) => s.library_id === workA.library_id && s.started_at >= scanStart - 5000);
      scansFinal = scans;
      if (scans.length && scans.every((s) => s.done)) break;
      if (Date.now() - scanStart > scanTimeoutMs) break;
      await sleep(700);
    }
    const rescanWall = Date.now() - scanStart;
    const afterRescan = await detailSnap(client, server.dataDir, workA.id);
    const dbBAfter = dbWork(server.dataDir, workB.id);
    const locks2 = await client.get('/api/v1/admin/metadata/locks');
    const scanEntry = scansFinal[0] || {};
    result.steps.push({ step: 'reextract-rescan', work_id: workA.id, dropped_archive_entries: dropped, rescan_wall_ms: rescanWall, scan: scanEntry ? { phase: scanEntry.phase, files_total: scanEntry.files_total, items_updated: scanEntry.items_updated, items_skipped: scanEntry.items_skipped, errors: scanEntry.errors } : null, scan_start_status: scan2.status });
    A.reextract_triggered = (scanEntry.items_updated ?? 0) >= 1;
    A.reextract_scan_errors = scanEntry.errors ?? null;
    A.metadata_preserved_after_rescan = afterRescan.title === beforeRescan.title && afterRescan.author === beforeRescan.author && afterRescan.overview === beforeRescan.overview && afterRescan.year === beforeRescan.year && eq(afterRescan.tags, beforeRescan.tags) && afterRescan.metadata_source === 'anilist';
    A.authors_preserved_after_rescan = eq(afterRescan.db.authors, ['Test Author', 'Second Author']);
    A.cover_preserved_after_rescan = afterRescan.artwork.sha256 === beforeRescan.artwork.sha256 && afterRescan.artwork.status === 200;
    A.cover_still_external_after_rescan = afterRescan.db.metadata?.cover_source === 'external';
    A.palette_preserved_after_rescan = afterRescan.palette_seed === beforeRescan.palette_seed;
    A.archive_entries_rebuilt = (afterRescan.media.archive_entries ?? 0) > 0;
    A.metadata_json_merged = Boolean(afterRescan.db.metadata?.metadata_source === 'anilist' && afterRescan.db.metadata?.provider_id === '30642' && afterRescan.db.metadata?.cover_source === 'external');
    const mergedMeta = afterRescan.db.metadata || {};
    A.metadata_json_file_keys_kept = ['source', 'sources', 'comicinfo_fields', 'cover_source', 'series_order', 'language_normalized'].every((k) => k in mergedMeta) && mergedMeta.sources?.title === 'comicinfo';
    A.metadata_json_values_match = eq(mergedMeta.comicinfo_fields, beforeRescan.db.metadata?.comicinfo_fields) && eq(mergedMeta.sources, beforeRescan.db.metadata?.sources);
    A.lock_persisted_after_rescan = dbBAfter.metadata?.do_not_match === true && (locks2.json?.work_ids || []).includes(workB.id);
    log.info(`preserve: rescan wall ${rescanWall}ms updated=${scanEntry.items_updated ?? '?'} skipped=${scanEntry.items_skipped ?? '?'} → cover same=${A.cover_preserved_after_rescan} external=${A.cover_still_external_after_rescan} metadata same=${A.metadata_preserved_after_rescan} entries rebuilt=${A.archive_entries_rebuilt}`);

    // 4) unlock B and verify the lock is cleared.
    const unlockRes = await client.patch('/api/v1/admin/metadata/locks', { work_ids: [workB.id], locked: false });
    const locks3 = await client.get('/api/v1/admin/metadata/locks');
    A.unlock_ok = unlockRes.ok && !(locks3.json?.work_ids || []).includes(workB.id);
    result.steps.push({ step: 'unlock', work_id: workB.id, unlock_status: unlockRes.status, locks: locks3.json?.work_ids || [] });

    result.snapshots = { before_apply: { title: beforeA.title, author: beforeA.author, artwork: beforeA.artwork }, after_apply: { title: afterApply.title, author: afterApply.author, artwork: afterApply.artwork, metadata: afterApply.db.metadata }, before_rescan: { title: beforeRescan.title, author: beforeRescan.author, artwork: beforeRescan.artwork, metadata: beforeRescan.db.metadata }, after_rescan: { title: afterRescan.title, author: afterRescan.author, artwork: afterRescan.artwork, metadata: afterRescan.db.metadata, media: afterRescan.media } };
    result.all_ok = Object.entries(A).every(([key, value]) => typeof value !== 'boolean' || value === true);
    result.duration_s = Math.round((Date.now() - started) / 100) / 10;
    log.info(`preserve check ${result.all_ok ? 'PASS' : 'FAIL'}: ${Object.entries(A).filter(([, v]) => typeof v === 'boolean').map(([k, v]) => `${k}=${v}`).join(' ')}`);
  } finally {
    if (server.logPath) {
      try {
        const { readFileSync, writeFileSync } = await import('node:fs');
        writeFileSync(join(outputDir, 'server.err'), readFileSync(server.logPath, 'utf8'));
      } catch {
        /* best effort */
      }
    }
    await server.stop();
  }
  writeJson(join(outputDir, 'preserve-check.json'), result);
  return result;
}
