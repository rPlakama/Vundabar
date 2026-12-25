// Vundabar literature metadata audit — post-final addendum verification for the
// two real-library defects found by the main final run:
//
//  1. `The Bugle Call: Song of War` series order (253 inversions in the main
//     final run): filename order must treat a leading `cNNN[.N]` marker as the
//     chapter order, ahead of any later `Volume N` / `Chapter N` text, so
//     `c001..c046` + `cNNN.1` extras sort c001, c002, c003, c003.1, c004, ...
//  2. `The Greatest Estate Developer` (GED) identify: 222 image-only EPUBs sit
//     in the Mangas library and map to work kind `novel`; when the novel
//     provider set returns zero candidates, the identify path must fall back to
//     compatible media kinds (MANGA / ONE_SHOT) so AniList's manhwa entry can
//     match at 1.0.
//
// Reproduce (needs the post-fix binary):
//   nix develop .# --command node scripts/metadata-audit.mjs --addendum-check \
//     --server-bin server/target/debug/vundabar-server \
//     --output-dir .nix-state/literature-audit
//
// The literature tree is only *read* (the 88 Bugle Call CBZ + the one GED
// `100.epub` are copied to a throwaway /tmp root before scanning); nothing
// inside `--literature-dir` is written. Outputs:
//   <output-dir>/bugle-postfix/{order.json,report.json,server.err}
//   <output-dir>/ged-postfix/{work.json,identify-default.json,identify-clean.json,report.json,server.err}
//   <output-dir>/addendum.json

import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { DatabaseSync } from 'node:sqlite';
import { sha256Hex, sleep, truncate, writeJson } from './metadata-common.mjs';
import {
  ensureAdmin,
  enableAllProviders,
  listReadLibraries,
  newHttpClient,
  spawnAuditServer,
  triggerScans,
  waitForScans,
} from './metadata-server.mjs';

const BUGLE_SERIES_DIR = 'mangas/mangas/The Bugle Call: Song of War';
const GED_SERIES_DIR = 'mangas/mangas/The Greatest Estate Developer (PT-BR)';
const GED_FILE = '100.epub';

/** Parse a leading `cNNN[.N]` marker from a title; returns the numeric order. */
export function cPrefixOrder(title) {
  const match = /^c(\d{1,4})(?:\.(\d+))?(?::|\s|$)/i.exec(String(title || '').trim());
  if (!match) return null;
  const whole = Number.parseInt(match[1], 10);
  const frac = match[2] ? Number.parseInt(match[2], 10) / 10 ** match[2].length : 0;
  return whole + frac;
}

/** Read the throwaway library.db: every work with its series title + metadata_json. */
function dbWorks(dataDir) {
  const db = new DatabaseSync(join(dataDir, 'library.db'), { readOnly: true });
  try {
    const rows = db
      .prepare(
        'SELECT w.id, w.title, w.author, w.format, w.sort_title, w.metadata_json, s.title AS series_title, s.id AS series_id FROM read_works w LEFT JOIN read_series s ON s.id = w.series_id ORDER BY w.id',
      )
      .all();
    return rows.map((row) => {
      let metadata = null;
      try {
        metadata = row.metadata_json ? JSON.parse(row.metadata_json) : null;
      } catch {
        metadata = { parse_error: true };
      }
      return { ...row, metadata };
    });
  } finally {
    db.close();
  }
}

async function libraryWorks(client, libraryId) {
  const res = await client.get(`/api/v1/read/libraries/${libraryId}/works?limit=100&offset=0&sort=title&order=asc`);
  if (!res.ok) throw new Error(`works list failed: HTTP ${res.status} ${truncate(res.text, 160)}`);
  return res.json?.works || [];
}

function summarizeIdentify(res) {
  const body = res.json || {};
  const top = (body.candidates || [])[0] || null;
  return {
    http_status: res.status,
    ok: body.ok ?? res.ok,
    query: body.query ?? null,
    candidate_count: (body.candidates || []).length,
    top: top
      ? {
          provider: top.provider,
          provider_id: top.provider_id,
          title: top.title,
          score: top.score,
          year: top.year ?? null,
          format_hint: top.format_hint ?? null,
          authors: top.authors ?? [],
          cover_url: Boolean(top.cover_url),
        }
      : null,
    above_threshold: body.above_threshold ?? null,
    above_ambiguity: body.above_ambiguity ?? null,
    provider_status: body.provider_status ?? null,
    failed_providers: body.failed_providers ?? [],
    raw_keys: Object.keys(body).sort(),
  };
}

function copyServerLog(server, outDir) {
  try {
    writeFileSync(join(outDir, 'server.err'), readFileSync(server.logPath, 'utf8'));
  } catch {
    /* best effort */
  }
}

/**
 * Run the addendum: copy the 88 Bugle Call CBZ + GED 100.epub into throwaway
 * roots, scan them with the given binary, verify order + identify.
 */
export async function runAddendumCheck({ bin, port, literatureDir, outputDir, keepTmp, log, scanTimeoutMs = 300000 }) {
  const started = Date.now();
  const result = {
    generated_at: new Date().toISOString(),
    binary: { path: bin, sha256: sha256Hex(readFileSync(bin)), mtime: statSync(bin).mtime.toISOString() },
    sources: { bugle: join(literatureDir, BUGLE_SERIES_DIR), ged: join(literatureDir, GED_SERIES_DIR, GED_FILE) },
    checks: {},
    all_ok: false,
  };
  const root = join(tmpdir(), `vundabar-addendum-${process.pid}-${Date.now()}`);
  const bugleRoot = join(root, 'bugle');
  const gedRoot = join(root, 'ged');
  const bugleDir = join(bugleRoot, 'The Bugle Call: Song of War');
  const gedDir = join(gedRoot, 'The Greatest Estate Developer (PT-BR)');
  const bugleOut = join(outputDir, 'bugle-postfix');
  const gedOut = join(outputDir, 'ged-postfix');
  mkdirSync(bugleOut, { recursive: true });
  mkdirSync(gedOut, { recursive: true });
  mkdirSync(bugleRoot, { recursive: true });
  mkdirSync(gedDir, { recursive: true });
  log.info(`addendum: copying 88 Bugle Call CBZ → ${bugleDir}`);
  cpSync(join(literatureDir, BUGLE_SERIES_DIR), bugleDir, { recursive: true });
  cpSync(join(literatureDir, GED_SERIES_DIR, GED_FILE), join(gedDir, GED_FILE));
  log.info(`addendum: copies ready (${Math.round((Date.now() - started) / 100) / 10}s); spawning server`);

  const server = await spawnAuditServer({
    bin,
    port,
    literatureDir: '/',
    libraries: [
      { name: 'Bugle Call', space: 'read', kind: 'manga', root: bugleRoot.replace(/^\//, '') },
      { name: 'GED Verify', space: 'read', kind: 'manga', root: gedRoot.replace(/^\//, '') },
    ],
    outputDir,
    keepTmp,
    log,
  });
  const client = newHttpClient(server.baseUrl);
  try {
    const meta = await client.get('/api/v1/meta');
    result.server = { git_rev: meta.json?.git_rev ?? null, version: meta.json?.version ?? null, base_url: server.baseUrl };
    await ensureAdmin(client, log);
    await enableAllProviders(client);
    const libs = await listReadLibraries(client);
    const triggered = await triggerScans(client, { libraries: libs, selectedNames: libs.map((l) => l.name), log });
    const scan = await waitForScans(client, triggered, { timeoutMs: scanTimeoutMs, log, label: 'addendum-scan' });
    result.scan = {
      timed_out: scan.timed_out,
      final: Object.fromEntries(
        Object.entries(scan.final).map(([k, s]) => [
          k,
          { phase: s.phase, files_total: s.files_total, files_done: s.files_done, items_created: s.items_created, items_updated: s.items_updated, items_skipped: s.items_skipped, errors: s.errors, wall_s: s.started_at && s.finished_at ? Math.round((s.finished_at - s.started_at) / 100) / 10 : null },
        ]),
      ),
    };
    const all = dbWorks(server.dataDir);
    const bugleLib = libs.find((l) => l.name === 'Bugle Call');
    const gedLib = libs.find((l) => l.name === 'GED Verify');

    // ------------------------------------------------------------- Bugle Call
    const bugleWorks = await libraryWorks(client, bugleLib.id);
    const bugleDb = all.filter((w) => w.series_title === 'The Bugle Call: Song of War');
    const dbByTitle = new Map(bugleDb.map((w) => [w.title, w]));
    const order = bugleWorks.map((w) => ({ id: w.id, title: w.title, key: cPrefixOrder(w.title), db_order: dbByTitle.get(w.title)?.metadata?.series_order ?? null, db_kind: dbByTitle.get(w.title)?.metadata?.series_order_kind ?? null, db_source: dbByTitle.get(w.title)?.metadata?.series_order_source ?? null, sort_title: dbByTitle.get(w.title)?.sort_title ?? null }));
    const bare = order.filter((x) => x.key !== null);
    let inversions = 0;
    const inversionExamples = [];
    for (let i = 0; i < bare.length; i++) {
      for (let j = i + 1; j < bare.length; j++) {
        if (bare[i].key > bare[j].key + 1e-9) {
          inversions += 1;
          if (inversionExamples.length < 5) inversionExamples.push({ a: { title: bare[i].title, key: bare[i].key }, b: { title: bare[j].title, key: bare[j].key } });
        }
      }
    }
    const pos = (prefix) => order.findIndex((x) => x.title === prefix || x.title.startsWith(`${prefix}:`));
    const extras = order.filter((x) => /extras/i.test(x.title) || /^c\d+\.\d+/.test(x.title)).map((x) => ({ title: x.title, key: x.key, position: order.findIndex((y) => y.title === x.title) }));
    const baseRel = [
      ['c003', 'c003.1'],
      ['c013', 'c013.1'],
      ['c016', 'c016.1'],
      ['c017', 'c017.1'],
      ['c019', 'c019.1'],
      ['c023', 'c023.1'],
    ].map(([base, bonus]) => ({ base, bonus, base_pos: pos(base), bonus_pos: pos(bonus), next_base_pos: pos(`c${String(Number.parseInt(base.slice(1), 10) + 1).padStart(3, '0')}`), ok: pos(base) >= 0 && pos(bonus) > pos(base) && pos(`c${String(Number.parseInt(base.slice(1), 10) + 1).padStart(3, '0')}`) > pos(bonus) }));
    const dbOrders = Object.fromEntries(
      ['c001', 'c003', 'c003.1', 'c006', 'c013.1', 'c016.1', 'c017', 'c017.1', 'c019.1', 'c023.1', 'c046'].map((k) => {
        const row = bugleDb.find((w) => w.title === k || w.title.startsWith(`${k}:`));
        return [k, row ? { title: row.title, series_order: row.metadata?.series_order ?? null, kind: row.metadata?.series_order_kind ?? null, source: row.metadata?.series_order_source ?? null, sort_title: row.sort_title ?? null } : null];
      }),
    );
    const bugleCheck = {
      works: bugleWorks.length,
      db_series_works: bugleDb.length,
      first_titles: order.slice(0, 10).map((x) => x.title),
      last_titles: order.slice(-4).map((x) => x.title),
      inversions,
      inversion_examples: inversionExamples,
      order_ok: inversions === 0 && bugleWorks.length === 88,
      extras,
      bonus_after_base: baseRel,
      bonus_positions_ok: baseRel.every((x) => x.ok),
      db_orders: dbOrders,
      db_orders_ok:
        dbOrders.c001?.series_order === 1 &&
        dbOrders.c001?.kind === 'chapter' &&
        dbOrders.c017?.series_order === 17 &&
        dbOrders['c017.1']?.series_order === 17.1 &&
        dbOrders['c003.1']?.series_order === 3.1 &&
        dbOrders['c003.1']?.kind === 'chapter',
      series_title: bugleDb[0]?.series_title ?? null,
      sort_title_sample: order[0]?.sort_title ?? null,
    };
    writeJson(join(bugleOut, 'order.json'), { library: 'Bugle Call', works: order, checks: bugleCheck });
    log.info(`addendum bugle: ${bugleWorks.length} works, inversions=${inversions}, first=[${bugleCheck.first_titles.slice(0, 6).join(' | ')}], extras positions=${extras.map((e) => `${e.key}@${e.position}`).join(',')}, db_orders_ok=${bugleCheck.db_orders_ok}`);

    // -------------------------------------------------------------------- GED
    const gedWorks = await libraryWorks(client, gedLib.id);
    const gedWork = gedWorks[0];
    const gedDetail = (await client.get(`/api/v1/read/works/${gedWork.id}`)).json || {};
    const gedDb = all.find((w) => w.id === gedWork.id);
    const defaultRes = await client.get(`/api/v1/read/works/${gedWork.id}/identify?limit=10`, { timeoutMs: 180000 });
    const cleanRes = await client.get(`/api/v1/read/works/${gedWork.id}/identify?q=${encodeURIComponent('The Greatest Estate Developer')}&limit=10`, { timeoutMs: 180000 });
    const def = summarizeIdentify(defaultRes);
    const clean = summarizeIdentify(cleanRes);
    const gedTitle = gedDb?.title ?? gedDetail.work?.title ?? null;
    const gedSeries = gedDb?.series_title ?? null;
    const gedMeta = gedDb?.metadata || {};
    const anilistOk = (status) => status === true || (status && typeof status === 'object' && status.ok === true && (status.candidates ?? 0) > 0);
    const providerOf = (body, provider) => (Array.isArray(body) ? body.find((p) => p.provider === provider) : null);
    const defAnilist = providerOf(def.provider_status, 'anilist');
    const cleanAnilist = providerOf(clean.provider_status, 'anilist');
    const isGedCandidate = (top) => Boolean(top && top.provider === 'anilist' && /greatest estate developer/i.test(String(top.title)) && Number(top.score) >= 0.9);
    const gedCheck = {
      work: { id: gedWork.id, title: gedTitle, author: gedDb?.author ?? null, format: gedDb?.format ?? null, series: gedSeries, series_order: gedMeta.series_order ?? null, series_order_kind: gedMeta.series_order_kind ?? null, series_order_source: gedMeta.series_order_source ?? null, cover_source: gedMeta.cover_source ?? null, source: gedMeta.source ?? null, series_source: gedMeta.series_source ?? null, title_source: gedMeta.sources?.title ?? null },
      title_ok: gedTitle === 'Capítulo 100',
      author_ok: (gedDb?.author ?? null) === null,
      series_ok: gedSeries === 'The Greatest Estate Developer',
      order_ok: gedMeta.series_order === 100 && gedMeta.series_order_kind === 'chapter',
      cover_ok: gedMeta.cover_source === 'embedded',
      identify_default: def,
      identify_clean: clean,
      default_top_ok: isGedCandidate(def.top),
      clean_top_ok: isGedCandidate(clean.top),
      default_anilist_candidates: defAnilist?.candidates ?? null,
      clean_anilist_candidates: cleanAnilist?.candidates ?? null,
      default_failed: def.failed_providers,
      clean_failed: clean.failed_providers,
    };
    writeJson(join(gedOut, 'work.json'), { work: gedWork, detail: gedDetail, db: gedDb });
    writeJson(join(gedOut, 'identify-default.json'), defaultRes.json || { error: truncate(defaultRes.text, 400) });
    writeJson(join(gedOut, 'identify-clean.json'), cleanRes.json || { error: truncate(cleanRes.text, 400) });
    log.info(`addendum ged: title=${JSON.stringify(gedTitle)} author=${JSON.stringify(gedDb?.author ?? null)} series=${JSON.stringify(gedSeries)} order=${gedMeta.series_order}/${gedMeta.series_order_kind}/${gedMeta.series_order_source} cover=${gedMeta.cover_source}; default top=${def.top ? `${def.top.provider}:${def.top.title} ${def.top.score}` : 'none'} (anilist cand=${defAnilist?.candidates ?? '?'}); clean top=${clean.top ? `${clean.top.provider}:${clean.top.title} ${clean.top.score}` : 'none'} (anilist cand=${cleanAnilist?.candidates ?? '?'})`);

    result.checks = {
      bugle: {
        works: bugleCheck.works,
        inversions: bugleCheck.inversions,
        order_ok: bugleCheck.order_ok,
        bonus_positions_ok: bugleCheck.bonus_positions_ok,
        db_orders_ok: bugleCheck.db_orders_ok,
        first_titles: bugleCheck.first_titles,
        extras,
        db_orders: bugleCheck.db_orders,
      },
      ged: {
        title: gedTitle,
        author: gedDb?.author ?? null,
        series: gedSeries,
        order: `${gedMeta.series_order}/${gedMeta.series_order_kind}/${gedMeta.series_order_source}`,
        cover_source: gedMeta.cover_source ?? null,
        default_top: def.top,
        clean_top: clean.top,
        default_anilist_candidates: defAnilist?.candidates ?? null,
        clean_anilist_candidates: cleanAnilist?.candidates ?? null,
        default_ok: gedCheck.default_top_ok,
        clean_ok: gedCheck.clean_top_ok,
      },
    };
    result.all_ok =
      bugleCheck.order_ok &&
      bugleCheck.bonus_positions_ok &&
      bugleCheck.db_orders_ok &&
      gedCheck.title_ok &&
      gedCheck.author_ok &&
      gedCheck.series_ok &&
      gedCheck.order_ok &&
      gedCheck.cover_ok &&
      gedCheck.default_top_ok &&
      gedCheck.clean_top_ok;
    writeJson(join(bugleOut, 'report.json'), { generated_at: result.generated_at, binary: result.binary, server: result.server, scan: result.scan, checks: result.checks.bugle, order_ok: bugleCheck.order_ok, all_ok: bugleCheck.order_ok && bugleCheck.bonus_positions_ok && bugleCheck.db_orders_ok });
    writeJson(join(gedOut, 'report.json'), { generated_at: result.generated_at, binary: result.binary, server: result.server, scan: result.scan, checks: result.checks.ged, all_ok: gedCheck.default_top_ok && gedCheck.clean_top_ok && gedCheck.title_ok && gedCheck.author_ok && gedCheck.series_ok && gedCheck.order_ok && gedCheck.cover_ok });
    result.duration_s = Math.round((Date.now() - started) / 100) / 10;
    log.info(`addendum ${result.all_ok ? 'PASS' : 'FAIL'}: bugle(inversions=${bugleCheck.inversions}, order_ok=${bugleCheck.order_ok}, bonus=${bugleCheck.bonus_positions_ok}, db=${bugleCheck.db_orders_ok}) ged(title=${gedCheck.title_ok}, author=${gedCheck.author_ok}, series=${gedCheck.series_ok}, order=${gedCheck.order_ok}, cover=${gedCheck.cover_ok}, default=${gedCheck.default_top_ok}, clean=${gedCheck.clean_top_ok})`);
  } finally {
    copyServerLog(server, bugleOut);
    copyServerLog(server, gedOut);
    await server.stop();
    if (!keepTmp) {
      try {
        rmSync(root, { recursive: true, force: true });
      } catch {
        /* best effort */
      }
    } else {
      result.tmp_root = root;
    }
  }
  writeJson(join(outputDir, 'addendum.json'), result);
  return result;
}
