#!/usr/bin/env node
// Vundabar literature metadata audit — CLI orchestrator.
//
// Read-only audit of the mounted literature directory against a live Vundabar
// server: scan, catalog coverage, container ground truth (ComicInfo / EPUB OPF
// / PDF Info / CBR), Identify samples, apply/review-queue flow, reader probes,
// read-only guard checks and a baseline↔final comparison.
//
// Usage:
//   nix develop .# --command node scripts/metadata-audit.mjs \
//     --server-bin server/target/debug/vundabar-server \
//     --output-dir .nix-state/literature-audit/final \
//     --compare .nix-state/literature-audit/baseline
//
//   # or attach to an already-running local server:
//   node scripts/metadata-audit.mjs --base-url http://127.0.0.1:PORT \
//     --server-log /path/server.err --output-dir .nix-state/literature-audit/baseline
//
//   # rebuild summary.md/summary.json from collected artifacts:
//   node scripts/metadata-audit.mjs --report-only --output-dir ... --compare ...
//
// See --help. The audit never writes inside --literature-dir. It only calls
// read endpoints plus admin setup/settings/scan and the metadata identify/apply
// + review-queue routes, which mutate the throwaway server's DB only.

import { existsSync, readdirSync } from 'node:fs';
import { resolve, join } from 'node:path';
import {
  DEFAULT_LITERATURE_DIR,
  DEFAULT_OUTPUT_DIR,
  LIBRARIES,
  ROOT,
  USAGE,
  UsageError,
  createAuditLog,
  ensureDir,
  parseAuditArgs,
  readJson,
  round,
  sha256Hex,
  truncate,
  writeJson,
  writeText,
} from './lib/metadata-common.mjs';
import { freePort } from './lib/audit-common.mjs';
import {
  checkReadOnlyGuard,
  collectEnvironment,
  createGuardMarker,
  enableAllProviders,
  ensureAdmin,
  listReadLibraries,
  newHttpClient,
  readDbSnapshot,
  spawnAuditServer,
  summarizeServerLog,
  triggerScans,
  waitForScans,
} from './lib/metadata-server.mjs';
import { collectCatalog, collectReaderChecks } from './lib/metadata-collect.mjs';
import { recordInventoryAndGroundtruth } from './lib/metadata-groundtruth.mjs';
import { runApplyFlow, runIdentifySearch, runMagicLookupTests } from './lib/metadata-identify.mjs';
import { runReviewFlow } from './lib/metadata-review.mjs';
import { runPreserveCheck } from './lib/metadata-preserve.mjs';
import { runAddendumCheck } from './lib/metadata-addendum.mjs';
import {
  buildSummary,
  loadManualJudgments,
  writeSummary,
} from './lib/metadata-render.mjs';

const here = (p) => resolve(process.cwd(), p);

function pickArtifacts(outputDir) {
  const load = (name, fallback = null) => {
    const path = resolve(outputDir, name);
    return existsSync(path) ? readJson(path) : fallback;
  };
  return {
    run: load('run.json', {}),
    env: load('environment.json'),
    inventory: load('inventory.json'),
    groundtruth: load('groundtruth.json'),
    scan: load('scan.json'),
    coldScan: load('cold-scan.json'),
    logSummary: load('server-log-summary.json'),
    overview: load('overview.json'),
    catalog: load('catalog.json'),
    db: load('db.json'),
    reader: load('reader.json'),
    identify: load('identify.json'),
    magic: load('magic.json'),
    apply: load('apply.json'),
    review: load('review.json'),
    guards: load('guards.json'),
  };
}

function printKeyMetrics(summary, log) {
  const m = summary.metrics || {};
  const rows = [
    ['works / series', `${m.works ?? '—'} / ${m.series ?? '—'}`],
    ['title suspicious', `${m.title_suspicious ?? '—'} / ${m.works ?? '—'}`],
    ['title declared matches', `${m.title_matches_declared ?? '—'}/${m.title_declared ?? '—'}`],
    ['author filled', `${m.author_works ?? '—'}/${m.works ?? '—'}`],
    ['author declared matches', `${m.author_matches_declared ?? '—'}/${m.author_declared ?? '—'}`],
    ['tags works / token recall', `${m.tags_works ?? '—'} · ${m.tag_tokens_matched ?? '—'}/${m.tag_tokens_declared ?? '—'}`],
    ['language filled / matches', `${m.language_works ?? '—'} · ${m.language_matches_declared ?? '—'}/${m.language_declared ?? '—'}`],
    ['series folder groups correct', `${m.folder_groups_correct ?? '—'}/${m.folder_groups ?? '—'}`],
    ['order inversions / lex-fail series', `${m.order_inversions ?? '—'} / ${m.order_series_lex_fail ?? '—'}`],
    ['identify clean any / ≥.78', `${m.identify_clean_any ?? '—'}/${m.identify_queries_clean ?? '—'} · ${m.identify_clean_above ?? '—'}`],
    ['identify default any / ≥.78', `${m.identify_default_any ?? '—'} · ${m.identify_default_above ?? '—'}`],
    ['apply approved (title changed) / covers ok', `${m.apply_approved ?? '—'} (${m.apply_title_changed ?? '—'}) / ${m.apply_cover_ok ?? '—'}`],
  ];
  log.info('key metrics:');
  for (const [k, v] of rows) log.info(`  ${k}: ${v}`);
}

async function main() {
  let opts;
  try {
    opts = parseAuditArgs(process.argv.slice(2));
  } catch (error) {
    if (error instanceof UsageError) {
      console.error(`metadata-audit: ${error.message}`);
      process.exit(2);
    }
    throw error;
  }
  if (opts.help) {
    console.log(USAGE);
    return 0;
  }
  const log = createAuditLog(opts.verbose);
  const outputDir = here(opts.outputDir || DEFAULT_OUTPUT_DIR);
  ensureDir(outputDir);
  const compareDir = opts.compare ? here(opts.compare) : '';
  const literatureDir = opts.literatureDir || DEFAULT_LITERATURE_DIR;

  // ---------------------------------------------------------------- report-only
  if (opts.reportOnly) {
    log.step(`report-only: rebuilding summary from ${outputDir}`);
    const artifacts = pickArtifacts(outputDir);
    if (!artifacts.catalog || !artifacts.scan) throw new Error(`no artifacts in ${outputDir} (need catalog.json + scan.json)`);
    artifacts.manual = loadManualJudgments(outputDir, log);
    artifacts.baseline = compareDir && existsSync(resolve(compareDir, 'summary.json')) ? readJson(resolve(compareDir, 'summary.json')) : null;
    const summary = buildSummary(artifacts);
    summary.run = { ...(summary.run || {}), report_rebuilt_at: new Date().toISOString() };
    writeJson(resolve(outputDir, 'summary.json'), summary);
    writeSummary(outputDir, summary, log);
    printKeyMetrics(summary, log);
    log.info(`summary written: ${resolve(outputDir, 'summary.md')} + summary.json`);
    return 0;
  }

  // ------------------------------------------------------------- preserve-check
  if (opts.preserveCheck) {
    log.step(`preserve-check: external metadata/cover/lock preservation across re-extract (binary ${here(opts.serverBin)})`);
    if (!opts.serverBin) throw new UsageError('--preserve-check needs --server-bin');
    const dir = here(opts.outputDir);
    ensureDir(dir);
    const libs = LIBRARIES.filter((lib) => !opts.onlyLibraries.length || opts.onlyLibraries.includes(lib.name));
    const port = opts.port || (await freePort());
    const result = await runPreserveCheck({ bin: here(opts.serverBin), port, literatureDir, libraries: libs, outputDir: dir, keepTmp: opts.keepTmp, log, scanTimeoutMs: opts.scanTimeoutMs });
    log.info(`preserve-check ${result.all_ok ? 'PASS' : 'FAIL'} — ${resolve(dir, 'preserve-check.json')}`);
    return result.all_ok ? 0 : 1;
  }

  // ------------------------------------------------------------- addendum-check
  if (opts.addendumCheck) {
    log.step(`addendum-check: Bugle Call order + GED AniList fallback (binary ${here(opts.serverBin)})`);
    if (!opts.serverBin) throw new UsageError('--addendum-check needs --server-bin');
    if (!existsSync(join(literatureDir, 'mangas/mangas/The Bugle Call: Song of War'))) throw new UsageError(`literature dir does not contain the Bugle Call series: ${literatureDir}`);
    const dir = here(opts.outputDir);
    ensureDir(dir);
    const port = opts.port || (await freePort());
    const result = await runAddendumCheck({ bin: here(opts.serverBin), port, literatureDir, outputDir: dir, keepTmp: opts.keepTmp, log, scanTimeoutMs: opts.scanTimeoutMs });
    log.info(`addendum ${result.all_ok ? 'PASS' : 'FAIL'} — ${resolve(dir, 'addendum.json')}`);
    return result.all_ok ? 0 : 1;
  }

  // ------------------------------------------------------------------ preflight
  if (!existsSync(literatureDir)) throw new Error(`literature directory not found: ${literatureDir}`);
  try {
    const probe = readdirSync(literatureDir);
    if (!probe.length) throw new Error('empty');
  } catch (error) {
    throw new Error(`literature directory not readable: ${literatureDir} (${error.message})`);
  }
  const selectedLibraries = LIBRARIES.filter((lib) => !opts.onlyLibraries.length || opts.onlyLibraries.includes(lib.name));
  if (!selectedLibraries.length) throw new Error(`no libraries selected (${opts.onlyLibraries.join(',')}); valid: ${LIBRARIES.map((l) => l.name).join(', ')}`);
  if (!opts.baseUrl && !opts.serverBin) throw new UsageError('pass --base-url or --server-bin (or --report-only)');
  const run = {
    label: opts.runLabel || (opts.baseUrl ? 'attached' : 'spawned'),
    started_at: new Date().toISOString(),
    output_dir: outputDir,
    literature_dir: literatureDir,
    compare_dir: compareDir || null,
    command: `node scripts/metadata-audit.mjs ${process.argv.slice(2).join(' ')}`,
    options: {
      base_url: opts.baseUrl || null,
      server_bin: opts.serverBin ? here(opts.serverBin) : null,
      only_libraries: selectedLibraries.map((l) => l.name),
      sample: opts.sample,
      skip_identify: opts.skipIdentify,
      skip_apply: opts.skipApply,
      skip_review: opts.skipReview,
      skip_groundtruth: opts.skipGroundtruth,
      skip_reader: opts.skipReader,
      scan_timeout_ms: opts.scanTimeoutMs,
    },
    artifacts: [],
  };
  let server = null;
  let client = null;
  const started = Date.now();
  try {
    log.step(`literature metadata audit — ${run.label} — ${literatureDir}`);
    const env = await collectEnvironment({ literatureDir, log });
    writeJson(resolve(outputDir, 'environment.json'), env);
    log.info(`tools: unrar=${env.tools.unrar.version || 'missing'} mutool=${env.tools.mutool.version || 'missing'} nixpkgs=${env.nixpkgs?.rev?.slice(0, 12) || '?'} mount=${env.mounts?.[0]?.fstype || '?'}`);

    // ------------------------------------------------------------- server attach
    if (opts.baseUrl) {
      const health = await fetch(`${opts.baseUrl}/api/v1/health`, { signal: AbortSignal.timeout(5000) }).catch(() => null);
      if (!health?.ok) throw new Error(`--base-url ${opts.baseUrl} is not a healthy vundabar-server`);
      client = newHttpClient(opts.baseUrl);
      await ensureAdmin(client, log);
      server = { mode: 'attached', baseUrl: opts.baseUrl, spawned: false, logPath: opts.serverLog ? here(opts.serverLog) : '' };
    } else {
      const port = opts.port || (await freePort());
      server = await spawnAuditServer({
        bin: here(opts.serverBin),
        port,
        literatureDir,
        libraries: selectedLibraries,
        outputDir,
        keepTmp: opts.keepTmp,
        log,
      });
      client = newHttpClient(server.baseUrl);
      await ensureAdmin(client, log);
    }
    run.server = { mode: server.mode || 'spawned', base_url: server.baseUrl, pid: server.pid || null, tmp_dir: server.tmpDir || null, binary: server.bin || opts.serverBin || null, binary_sha256: server.bin_sha256 || null };
    const meta = await client.get('/api/v1/meta');
    run.binary_rev = meta.json?.git_rev || null;
    run.server_version = meta.json?.version || null;
    log.info(`server: ${server.baseUrl} rev=${run.binary_rev} version=${run.server_version}`);

    // data dir + log path for DB snapshot / log attribution.
    const overview0 = await client.get('/api/v1/admin/overview');
    const overview = overview0.json || {};
    writeJson(resolve(outputDir, 'overview.json'), overview);
    const dataDir = opts.dataDir ? here(opts.dataDir) : overview.storage?.data_dir || server.dataDir || '';
    const logPath = server.logPath || (existsSync(resolve(outputDir, 'server.err')) ? resolve(outputDir, 'server.err') : '');
    run.data_dir = dataDir;
    run.server_log = logPath || null;

    // ------------------------------------------------------------ read-only guard
    let marker;
    if (opts.guardMarker) {
      const path = here(opts.guardMarker);
      if (!existsSync(path)) throw new Error(`--guard-marker not found: ${path}`);
      const { statSync } = await import('node:fs');
      const st = statSync(path);
      marker = { marker: path, created_at: st.mtime.toISOString(), mtime: st.mtime.toISOString(), reused: true };
    } else {
      marker = createGuardMarker(outputDir);
    }
    const guards = { marker, checks: [] };
    if (!marker.reused) {
      guards.checks.push(await checkReadOnlyGuard({ literatureDir, marker: marker.marker, log, phase: 'before-scan' }));
      guards.checks.push(await checkReadOnlyGuard({ literatureDir, marker: marker.marker, log, phase: 'after-marker-before-scan' }));
    }

    // ------------------------------------------------- setting providers + scans
    const providers = await enableAllProviders(client);
    log.info(`providers enabled: ${providers.after.map((p) => p.id).join(', ')}`);

    const libraries = await listReadLibraries(client);
    const libByName = new Map(libraries.map((lib) => [lib.name, lib]));
    const missing = selectedLibraries.filter((lib) => !libByName.has(lib.name)).map((lib) => lib.name);
    if (missing.length) throw new Error(`declarative libraries missing from server: ${missing.join(', ')} (found: ${libraries.map((l) => l.name).join(', ')})`);

    const triggered = await triggerScans(client, { libraries, selectedNames: selectedLibraries.map((l) => l.name), log });
    const scanStart = Date.now();
    const waited = await waitForScans(client, triggered, { timeoutMs: opts.scanTimeoutMs, log });
    const scanEnd = Date.now();
    const overviewAfter = (await client.get('/api/v1/admin/overview')).json || {};
    const scan = {
      generated_at: new Date().toISOString(),
      triggered,
      started_at: new Date(scanStart).toISOString(),
      finished_at: new Date(scanEnd).toISOString(),
      wall_ms: scanEnd - scanStart,
      timed_out: waited.timed_out,
      final: waited.final,
      partial: waited.partial || null,
      timeline: waited.timeline,
    };
    writeJson(resolve(outputDir, 'scan.json'), scan);
    if (logPath) {
      try {
        writeText(resolve(outputDir, 'server.err'), (await import('node:fs')).readFileSync(logPath, 'utf8'));
      } catch (error) {
        log.warn(`could not copy server log: ${error.message}`);
      }
    }
    const logSummary = summarizeServerLog(logPath);
    writeJson(resolve(outputDir, 'server-log-summary.json'), logSummary);
    log.info(`scan finished in ${round((scanEnd - scanStart) / 1000, 1)}s${waited.timed_out ? ' (TIMED OUT)' : ''}; log: ${logSummary.warn_count} WARN / ${logSummary.error_count} ERROR / ${logSummary.provider_failures.length} provider failures`);
    guards.checks.push(await checkReadOnlyGuard({ literatureDir, marker: marker.marker, log, phase: 'after-scan' }));

    // --------------------------------------------------------------- catalog + DB
    let catalog = null;
    if (!opts.skipCatalog) {
      catalog = await collectCatalog(client, { log });
      writeJson(resolve(outputDir, 'catalog.json'), catalog);
    }
    const db = readDbSnapshot({ dataDir, log });
    writeJson(resolve(outputDir, 'db.json'), db);
    log.info(`DB snapshot: works=${db.counts.read_works ?? '?'} series=${db.counts.read_series ?? '?'} authors=${db.counts.read_authors ?? '?'} tags=${db.counts.read_tags ?? '?'}${db.error ? ` (error: ${db.error})` : ''}`);

    // ------------------------------------------------------------------ inventory
    let inventory = null;
    let groundtruth = null;
    if (!opts.skipGroundtruth) {
      const gt = await recordInventoryAndGroundtruth({ literatureDir, libraries: selectedLibraries, outputDir, log });
      inventory = gt.inventory;
      groundtruth = gt.groundtruth;
    } else if (existsSync(resolve(outputDir, 'inventory.json'))) {
      inventory = readJson(resolve(outputDir, 'inventory.json'));
      groundtruth = existsSync(resolve(outputDir, 'groundtruth.json')) ? readJson(resolve(outputDir, 'groundtruth.json')) : null;
    }

    // -------------------------------------------------------------------- readers
    let reader = null;
    if (!opts.skipReader && catalog) {
      reader = await collectReaderChecks(client, { catalog, log });
      writeJson(resolve(outputDir, 'reader.json'), reader);
    }

    // ---------------------------------------------------------- identify + apply
    let identify = null;
    let magic = null;
    let apply = null;
    let review = null;
    if (!opts.skipIdentify && catalog) {
      identify = await runIdentifySearch(client, { catalog, logPath, log, sampleCap: opts.sample, storedCap: 12 });
      writeJson(resolve(outputDir, 'identify.json'), identify);
      magic = await runMagicLookupTests(client, { identify, logPath, log });
      writeJson(resolve(outputDir, 'magic.json'), magic);
      if (!opts.skipApply) {
        apply = await runApplyFlow(client, { catalog, identify, dataDir, log });
        writeJson(resolve(outputDir, 'apply.json'), apply);
      }
      if (!opts.skipApply && !opts.skipReview) {
        review = await runReviewFlow(client, { catalog, identify, dataDir, log });
        writeJson(resolve(outputDir, 'review.json'), review);
      }
    }
    guards.checks.push(await checkReadOnlyGuard({ literatureDir, marker: marker.marker, log, phase: 'after-all-phases' }));
    writeJson(resolve(outputDir, 'guards.json'), guards);

    // ------------------------------------------------------------------ summary
    const artifacts = { run, env, inventory, scan, catalog, db, groundtruth, reader, identify, magic, apply, review, guards, logSummary, overview: overviewAfter, manual: loadManualJudgments(outputDir, log), baseline: compareDir && existsSync(resolve(compareDir, 'summary.json')) ? readJson(resolve(compareDir, 'summary.json')) : null };
    run.artifacts = ['environment.json', 'inventory.json', 'groundtruth.json', 'scan.json', 'server-log-summary.json', 'overview.json', 'catalog.json', 'db.json', 'reader.json', 'identify.json', 'magic.json', 'apply.json', 'review.json', 'guards.json', 'summary.json', 'summary.md', 'readonly-guard.marker', 'server.err', 'manual-judgments.json'].filter((name) => existsSync(resolve(outputDir, name)));
    run.finished_at = new Date().toISOString();
    run.duration_s = round((Date.now() - started) / 1000, 1);
    writeJson(resolve(outputDir, 'run.json'), run);
    const summary = buildSummary(artifacts);
    writeJson(resolve(outputDir, 'summary.json'), summary);
    writeSummary(outputDir, summary, log);
    printKeyMetrics(summary, log);
    log.info(`audit complete in ${run.duration_s}s; summary: ${resolve(outputDir, 'summary.md')}`);
    return 0;
  } catch (error) {
    log.error(error.stack || String(error));
    return 1;
  } finally {
    if (server?.spawned && !opts.keepServer) {
      try {
        if (server.logPath && existsSync(server.logPath)) writeText(resolve(outputDir, 'server.err'), (await import('node:fs')).readFileSync(server.logPath, 'utf8'));
      } catch {
        /* best effort */
      }
      await server.stop();
    } else if (server?.spawned && opts.keepServer) {
      log.info(`keeping spawned server pid=${server.pid} at ${server.baseUrl} (tmp ${server.tmpDir})`);
    } else if (server?.spawned && opts.keepTmp) {
      log.info(`keeping temp dir ${server.tmpDir}`);
    }
  }
}

main()
  .then((code) => {
    process.exitCode = code ?? 0;
  })
  .catch((error) => {
    console.error(error?.stack || String(error));
    process.exitCode = 1;
  });
