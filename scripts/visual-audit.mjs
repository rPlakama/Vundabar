#!/usr/bin/env node
// Vundabar — headless Chromium visual, reflow & WCAG 2.2 AA audit (W5-C2).
//
// Runs the real `vundabar-server` (embedded web shell + WASM) against the
// committed fixtures and local loopback AO3/translation mocks, then drives
// headless Chromium over CDP across the viewport × theme × route matrix and
// interactive flows. Zero npm dependencies (Node 24 built-ins only).
//
//   nix develop -c node scripts/visual-audit.mjs
//   node scripts/visual-audit.mjs --only-routes watch-home,admin-overview --viewports 1280x800
//
// Exit codes: 0 pass · 1 audit failures (or build/compile error) · 2 SKIP when
// the browser or server toolchain cannot be launched at all.

import { copyFileSync, existsSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import {
  AuditFail,
  AuditSkip,
  ROOT,
  USAGE,
  createLog,
  formatMs,
  loadConfig,
  parseArgs,
  sleep,
} from './lib/audit-common.mjs';
import { acquireArtifactLock, artifactPaths, makeRunDir, resolveServerBinary, startFixtureServer } from './lib/audit-server.mjs';
import { startMocks } from './lib/audit-mocks.mjs';
import { launchBrowser } from './lib/audit-browser.mjs';
import { completeSetup, probeAdmin, seedAll } from './lib/audit-seed.mjs';
import { runMatrix } from './lib/audit-matrix.mjs';
import {
  auditLoginScreen,
  auditSetupScreen,
  runAdminAudit,
  runAo3Audit,
  runDialogAudit,
  runLoginFlow,
  runReaderAudit,
  runShortcutAudit,
  runThemeSettingsAudit,
} from './lib/audit-interactions.mjs';
import { runPlayerAudit } from './lib/audit-player.mjs';
import {
  runMemberAudit,
  runOfflineAudit,
  runReducedMotionAudit,
  runZoomAudit,
} from './lib/audit-resilience.mjs';
import { aggregate, writeReport } from './lib/audit-report.mjs';

function cleanArtifacts(artifactDir) {
  try {
    for (const name of readdirSync(artifactDir)) {
      if (name.endsWith('.png')) rmSync(join(artifactDir, name), { force: true });
      if (name === 'run-tmp') rmSync(join(artifactDir, name), { recursive: true, force: true });
    }
  } catch {
    /* directory may not exist yet */
  }
}

function runsOf(group, route, result) {
  if (!result) return [];
  if (!Array.isArray(result) && Array.isArray(result.runs)) result = result.runs;
  if (Array.isArray(result)) {
    return result.map((run) => ({
      group,
      route: run.route || route,
      viewport: run.viewport || '',
      theme: run.theme || '',
      checks: run.checks || [],
      failed: run.failed || (run.checks || []).filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })),
      screenshot: run.screenshot || null,
    }));
  }
  return [
    {
      group,
      route: result.route || route,
      viewport: result.viewport || '1280x800',
      theme: result.theme || 'dark',
      checks: result.checks || [],
      failed: result.failed || (result.checks || []).filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })),
      screenshot: result.screenshot || null,
    },
  ];
}

async function groupRun(group, route, log, fn) {
  const started = Date.now();
  let runs = [];
  try {
    runs = runsOf(group, route, await fn());
  } catch (error) {
    const detail = `${error?.message || error}`.slice(0, 400);
    runs = [
      {
        group,
        route,
        viewport: '',
        theme: '',
        checks: [{ id: 'interaction-exception', ok: false, detail }],
        failed: [{ id: 'interaction-exception', detail }],
      },
    ];
  }
  const checks = runs.flatMap((r) => r.checks || []);
  const failed = checks.filter((c) => !c.ok).length;
  log.info(`${group}: ${failed === 0 ? 'PASS' : `${failed} failure(s)`} (${checks.length} checks, ${formatMs(Date.now() - started)})`);
  return runs;
}

async function main() {
  const started = Date.now();
  let opts;
  try {
    opts = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`visual-audit: ${error.message}`);
    return 2;
  }
  if (opts.help) {
    console.log(USAGE);
    return 0;
  }
  const config = loadConfig();
  config.__root = ROOT;
  if (opts.scanTimeoutMs > 0) config.server.scanTimeoutMs = opts.scanTimeoutMs;
  const log = createLog(opts.verbose);

  if (opts.listRoutes) {
    for (const route of config.routes) {
      log.raw(`${route.core ? 'core ' : '     '} ${route.id.padEnd(22)} ${route.kind.padEnd(10)} ${route.path}`);
    }
    log.raw(`\nviewports: ${config.viewports.map((v) => v.id).join(', ')}`);
    log.raw(`matrix: ${JSON.stringify(config.matrix)}`);
    return 0;
  }

  const timings = { setupMs: 0, browserLaunchMs: 0, matrixMs: 0, interactionsMs: 0, reportMs: 0, totalMs: 0 };
  let runDir = '';
  let artifactDir = '';
  let summaryPath = '';
  let lock = null;
  try {
    ({ artifactDir, summaryPath } = artifactPaths(config, opts.artifactDir));
    lock = acquireArtifactLock(artifactDir);
    cleanArtifacts(artifactDir);
    runDir = makeRunDir();
  } catch (error) {
    if (error instanceof AuditSkip) {
      console.error(`[visual] SKIP: ${error.message}`);
      return 2;
    }
    throw error;
  }
  const persistLogs = () => {
    if (!runDir || !artifactDir) return;
    for (const name of ['server.log', 'browser.log']) {
      const src = join(runDir, name);
      if (existsSync(src)) {
        try {
          copyFileSync(src, join(artifactDir, name));
        } catch {
          /* best effort */
        }
      }
    }
  };
  const cleanups = [];
  let cleaned = false;
  const cleanup = async () => {
    if (cleaned) return;
    cleaned = true;
    for (const fn of cleanups.reverse()) {
      try {
        await fn();
      } catch (error) {
        log.debug(`cleanup error: ${error.message}`);
      }
    }
    if (opts.keepServer && runDir) {
      log.warn(`--keep-server: keeping run dir ${runDir} (server state, env.yaml, logs)`);
    } else {
      persistLogs();
      if (runDir) {
        try {
          rmSync(runDir, { recursive: true, force: true });
        } catch {
          /* best effort */
        }
      }
    }
    if (lock) {
      try {
        lock.release();
      } catch {
        /* ignore */
      }
      lock = null;
    }
  };
  process.once('SIGINT', async () => {
    await cleanup();
    process.exit(130);
  });
  process.once('SIGTERM', async () => {
    await cleanup();
    process.exit(143);
  });

  const ctx = {
    baseUrl: opts.baseUrl || '',
    artifactDir,
    config,
    opts,
    log,
    ids: {},
    adminSession: null,
    client: null,
    serverInfo: {},
  };
  let matrix = [];
  let pairChecks = [];
  let interactions = [];
  let seedIssues = [];
  const screenshots = [];

  try {
    log.step(`visual audit starting (${config.routes.length} routes, ${config.viewports.length} viewports, ${config.themes.join('+')} themes)`);
    // --- mocks + server ------------------------------------------------------
    const mocks = await startMocks(log);
    cleanups.push(() => mocks.stop());
    let server = null;
    if (opts.baseUrl) {
      ctx.baseUrl = opts.baseUrl;
      ctx.serverInfo = { mode: 'external', baseUrl: opts.baseUrl };
      log.info(`auditing external server: ${opts.baseUrl}`);
      const health = await fetch(`${opts.baseUrl}/api/v1/health`, { signal: AbortSignal.timeout(4000) }).then((r) => (r.ok ? r.json() : null)).catch(() => null);
      if (!health || health.status !== 'ok') throw new AuditFail(`external server at ${opts.baseUrl} is not healthy (/api/v1/health)`);
      ctx.serverInfo.version = health.version;
      ctx.serverInfo.git_rev = health.git_rev;
      ctx.serverVersion = health.version;
      ctx.gitRev = health.git_rev;
    } else {
      const binary = resolveServerBinary(opts, { log, config });
      server = await startFixtureServer({ binary, runDir, log, config });
      cleanups.push(() => server.stop());
      ctx.baseUrl = server.baseUrl;
      const health = await fetch(`${server.baseUrl}/api/v1/health`, { signal: AbortSignal.timeout(4000) }).then((r) => (r.ok ? r.json() : null)).catch(() => null);
      ctx.serverInfo = { mode: 'fixture', binary: binary.replace(`${ROOT}/`, ''), baseUrl: server.baseUrl, version: health?.version || '', git_rev: health?.git_rev || '' };
      log.step(`server ready at ${server.baseUrl} (${formatMs(Date.now() - started)})`);
    }
    timings.setupMs = Date.now() - started;

    // --- auth probe + browser ------------------------------------------------
    const auth = await probeAdmin({ baseUrl: ctx.baseUrl, config, log });
    let fresh = auth.needsSetup;
    ctx.client = auth.client;
    if (opts.seedOnly) {
      if (fresh) {
        await completeSetup({ client: auth.client, config, log });
        fresh = false;
      }
      const seeded = await seedAll({ client: auth.client, baseUrl: ctx.baseUrl, config, mocks, log, fresh });
      const mask = (session) => (session ? { csrf: '***', cookies: Object.keys(session.cookies || {}).map((k) => `${k}=***`) } : null);
      const printable = {
        libraries: Object.fromEntries(Object.entries(seeded.ids.libraries || {}).map(([k, v]) => [k, v ? { id: v.id, name: v.name, kind: v.kind } : null])),
        watch: seeded.ids.watch ? { film: seeded.ids.watch.film && { id: seeded.ids.watch.film.id, title: seeded.ids.watch.film.title }, series: seeded.ids.watch.series && { id: seeded.ids.watch.series.id, title: seeded.ids.watch.series.title }, episode: seeded.ids.watch.episode && { id: seeded.ids.watch.episode.id, title: seeded.ids.watch.episode.title }, search: seeded.ids.search.watch } : null,
        read: seeded.ids.read ? { cbz: seeded.ids.read.cbz && { id: seeded.ids.read.cbz.id, title: seeded.ids.read.cbz.title }, epub: seeded.ids.read.epub && { id: seeded.ids.read.epub.id, title: seeded.ids.read.epub.title }, series: seeded.ids.read.readSeries && { id: seeded.ids.read.readSeries.id, title: seeded.ids.read.readSeries.title }, search: seeded.ids.search.read } : null,
        ao3: seeded.ids.ao3,
        translations: seeded.ids.translations,
        collections: seeded.ids.collections,
        adminSession: mask(seeded.ids.admin.session),
        bobSession: mask(seeded.ids.bob.session),
        carolSession: mask(seeded.ids.carol.session),
        mockRequests: { ao3: mocks.ao3.requests.map((r) => r.path), translation: mocks.translation.requests.map((r) => r.path) },
      };
      log.raw(JSON.stringify(printable, null, 2));
      log.raw(`seed issues: ${seeded.issues.length}`);
      for (const issue of seeded.issues) log.raw(`  - ${issue.step}: ${issue.error}`);
      return seeded.issues.length > 0 ? 1 : 0;
    }
    const browserStarted = Date.now();
    const browser = await launchBrowser({ config, artifactDir, log, runDir });
    cleanups.push(() => browser.close());
    timings.browserLaunchMs = Date.now() - browserStarted;
    ctx.browserInfo = { name: browser.browser, binary: browser.binary.replace(`${ROOT}/`, ''), noSandbox: browser.noSandbox };

    // --- /setup audit (fresh DB) then create admin via HTTP ------------------
    const authPage = await browser.createPage({ name: 'auth', baseUrl: ctx.baseUrl, session: null, theme: 'dark', width: 1280, height: 800 });
    if (!opts.noInteractions) {
      const setup = await auditSetupScreen(authPage, ctx, { fresh });
      if (setup.skipped) {
        log.info('setup: skipped (server already initialized; /login flow still audited)');
      } else {
        for (const run of setup.runs) interactions.push({ group: 'auth', route: run.route, viewport: run.viewport, theme: run.theme, checks: run.checks, failed: run.failed, screenshot: run.screenshot });
        const failed = setup.runs.flatMap((r) => r.failed).length;
        log.info(`auth /setup: ${failed === 0 ? 'PASS' : `${failed} failure(s)`}`);
      }
    }
    if (fresh) {
      await completeSetup({ client: auth.client, config, log });
      fresh = false;
    }
    ctx.adminSession = auth.client.session();

    // --- seed mocks + catalog/user state ------------------------------------
    const seedStarted = Date.now();
    const seeded = await seedAll({ client: auth.client, baseUrl: ctx.baseUrl, config, mocks, log, fresh });
    ctx.ids = seeded.ids;
    seedIssues = seeded.issues || [];
    ctx.adminSession = seeded.ids.admin.session || auth.client.session();
    ctx.ids.admin.session = ctx.adminSession;
    log.info(`seed completed in ${formatMs(Date.now() - seedStarted)} (${seedIssues.length} issue(s))`);
    for (const issue of seedIssues.slice(0, 12)) log.warn(`seed: ${issue.step}: ${issue.detail || issue.error}`);

    // --- /login screen audits + real UI login --------------------------------
    if (!opts.noInteractions) {
      const login = await auditLoginScreen(authPage, ctx);
      for (const run of login.runs) interactions.push({ group: 'auth', route: run.route, viewport: run.viewport, theme: run.theme, checks: run.checks, failed: run.failed, screenshot: run.screenshot });
      const failed = login.runs.flatMap((r) => r.failed).length;
      log.info(`auth /login: ${failed === 0 ? 'PASS' : `${failed} failure(s)`}`);
      const flow = await runLoginFlow(authPage, ctx);
      interactions.push({ group: 'auth', route: 'login-flow', viewport: '1280x800', theme: 'dark', checks: flow.checks, failed: flow.failed });
      log.info(`auth login flow: ${flow.failed.length === 0 ? 'PASS' : `${flow.failed.length} failure(s)`}`);
    }
    // Close the auth page before the matrix so its SSE stream does not consume
    // one of Chromium's six HTTP/1.1 connections per origin.
    if (!opts.keepServer) await browser.closePage(authPage);

    // --- route matrix --------------------------------------------------------
    if (!opts.onlyInteractions) {
      const result = await runMatrix({ browser, ctx, opts, config, log });
      matrix = result.runs;
      pairChecks = result.pairChecks;
      timings.matrixMs = result.durationMs;
      for (const skipped of result.skipped) log.warn(`matrix skip: ${skipped.route} @ ${skipped.viewport} ${skipped.theme}: ${skipped.reason}`);
      ctx.matrixSkipped = result.skipped;
    }

    // --- interactive flows ---------------------------------------------------
    if (!opts.noInteractions) {
      const interactionStarted = Date.now();
      log.step('interactive flows: keyboard shortcut, dialogs, theme, player, readers, AO3, admin, offline, zoom, reduced motion, members');
      // Each interaction group gets one fresh page/context and closes it
      // afterwards (SSE streams stay open per page; Chromium allows 6 HTTP/1.1
      // connections per origin, so pages must not accumulate).
      const withPage = async (name, fn) => {
        const page = await browser.createPage({ name, baseUrl: ctx.baseUrl, session: ctx.adminSession, theme: 'dark', width: 1280, height: 800 });
        try {
          return await fn(page);
        } finally {
          await browser.closePage(page);
        }
      };
      const wantGroup = (name) => opts.groups.length === 0 || opts.groups.includes(name);
      if (wantGroup('shortcut')) interactions.push(...(await groupRun('shortcut', 'slash-search', log, () => withPage('shortcut', (p) => runShortcutAudit(p, ctx)))));
      if (wantGroup('dialog')) interactions.push(...(await groupRun('dialog', 'dialog-focus-trap', log, () => withPage('dialog', (p) => runDialogAudit(p, ctx)))));
      if (wantGroup('theme')) interactions.push(...(await groupRun('theme', 'settings-theme', log, () => withPage('theme', (p) => runThemeSettingsAudit(p, ctx)))));
      if (wantGroup('player')) interactions.push(...(await groupRun('player', 'watch-player-flow', log, () => withPage('player', (p) => runPlayerAudit(p, ctx)))));
      if (wantGroup('reader')) interactions.push(...(await groupRun('reader', 'reader-interactions', log, () => withPage('reader', (p) => runReaderAudit(p, ctx)))));
      if (wantGroup('ao3')) interactions.push(...(await groupRun('ao3', 'ao3-interactions', log, () => withPage('ao3', (p) => runAo3Audit(p, ctx)))));
      if (wantGroup('admin')) interactions.push(...(await groupRun('admin', 'admin-flows', log, () => withPage('admin', (p) => runAdminAudit(p, ctx)))));
      if (wantGroup('offline')) interactions.push(...(await groupRun('offline', 'offline-flow', log, () => withPage('offline', (p) => runOfflineAudit(p, ctx)))));
      if (wantGroup('zoom')) interactions.push(...(await groupRun('zoom', 'zoom-200', log, () => withPage('zoom', (p) => runZoomAudit(p, ctx)))));
      if (wantGroup('reduced-motion')) interactions.push(...(await groupRun('reduced-motion', 'reduced-motion', log, () => withPage('motion', (p) => runReducedMotionAudit(p, ctx)))));
      if (wantGroup('members')) interactions.push(...(await groupRun('members', 'member-acl', log, () => runMemberAudit(browser, ctx))));
      timings.interactionsMs = Date.now() - interactionStarted;
    }

    // --- report --------------------------------------------------------------
    persistLogs();
    const reportStarted = Date.now();
    for (const run of matrix) if (run.screenshot) screenshots.push({ path: run.screenshot.path, bytes: run.screenshot.bytes });
    for (const run of interactions) if (run.screenshot) screenshots.push({ path: run.screenshot.path, bytes: run.screenshot.bytes || 0 });
    timings.totalMs = Date.now() - started;
    const aggregated = aggregate({
      matrix,
      pairChecks,
      interactions,
      seedIssues,
      timings,
      screenshots,
      baseUrl: ctx.baseUrl,
      config,
      browserInfo: ctx.browserInfo,
      serverInfo: ctx.serverInfo,
      opts,
    });
    timings.reportMs = Date.now() - reportStarted;
    aggregated.perf.timings.reportMs = timings.reportMs;
    aggregated.perf.timings.totalMs = timings.totalMs;
    aggregated.perf.timings.setupMs = timings.setupMs;
    aggregated.perf.timings.browserLaunchMs = timings.browserLaunchMs;
    aggregated.perf.timings.matrixMs = timings.matrixMs;
    aggregated.perf.timings.interactionsMs = timings.interactionsMs;
    const toMetaRun = (run, kind) => ({
      kind,
      group: run.group || '',
      route: run.route,
      viewport: run.viewport || '',
      theme: run.theme || '',
      loadMs: run.loadMs || 0,
      checks: run.checks || [],
      failed: run.failed || [],
      screenshot: run.screenshot ? run.screenshot.path.replace(`${ROOT}/`, '') : null,
    });
    const exitCode = writeReport({
      artifactDir,
      summaryPath,
      aggregated,
      opts,
      log,
      meta: {
        baseUrl: ctx.baseUrl,
        serverVersion: ctx.serverInfo.version || '',
        gitRev: ctx.serverInfo.git_rev || '',
        browser: ctx.browserInfo?.name || '',
        viewports: config.viewports.map((v) => v.id),
        themes: config.themes,
        pairCount: pairChecks.length,
        matrix: matrix.map((run) => toMetaRun(run, 'matrix')),
        interactions: interactions.map((run) => toMetaRun(run, 'interaction')),
        screenshots: screenshots.map((s) => s.path.replace(`${ROOT}/`, '')),
      },
    });
    log.raw(`   gates:    visual audit ${exitCode === 0 ? 'PASS' : 'FAIL'} · summary ${summaryPath.replace(`${ROOT}/`, '')}`);
    if (opts.keepServer) {
      log.warn(`--keep-server: leaving server (${ctx.baseUrl}), chromium and temp data running; run dir=${runDir}`);
      cleaned = true; // skip cleanup (and keep the lock so a parallel default run does not clean it)
      lock = null;
    }
    return exitCode;
  } catch (error) {
    const skip = error instanceof AuditSkip;
    const exitCode = skip ? 2 : 1;
    if (skip) log.warn(`SKIP: ${error.message}`);
    else log.error(error?.message || String(error));
    if (!skip && opts.verbose && error?.stack) log.error(error.stack);
    try {
      persistLogs();
    } catch {
      /* ignore */
    }
    try {
      writeFileSync(
        summaryPath || join(process.cwd(), 'summary.json'),
        `${JSON.stringify({ generated_at: new Date().toISOString(), skipped: skip, error: error?.message || String(error), exit_code: exitCode, base_url: ctx.baseUrl, duration_ms: Date.now() - started }, null, 2)}\n`,
      );
    } catch {
      /* best effort */
    }
    return exitCode;
  } finally {
    await cleanup();
    timings.totalMs = Date.now() - started;
    if (opts.verbose) log.debug(`audit finished in ${formatMs(timings.totalMs)}`);
    await sleep(30);
  }
}

main()
  .then((code) => {
    process.exitCode = code;
  })
  .catch((error) => {
    console.error('visual-audit: fatal:', error?.stack || error);
    process.exitCode = 1;
  });
