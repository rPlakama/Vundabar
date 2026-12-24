// Vundabar visual audit — aggregation, console summary and summary.json.

import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { formatMs, truncate } from './audit-common.mjs';

function flattenRuns({ matrix, pairChecks, interactions }) {
  const runs = [];
  for (const run of matrix) {
    runs.push({
      kind: 'matrix',
      route: run.route,
      path: run.path,
      viewport: run.viewport,
      theme: run.theme,
      checks: run.checks,
      failed: run.failed,
      loadMs: run.loadMs,
      screenshot: run.screenshot ? run.screenshot.path : null,
      metrics: run.metrics,
    });
  }
  for (const pair of pairChecks || []) {
    runs.push({
      kind: 'matrix-pair',
      route: pair.route,
      viewport: pair.viewport,
      theme: pair.theme,
      checks: pair.checks,
      failed: pair.failed,
      screenshot: null,
      metrics: null,
    });
  }
  for (const run of interactions || []) {
    runs.push({
      kind: 'interaction',
      group: run.group || 'interaction',
      route: run.route,
      viewport: run.viewport || '',
      theme: run.theme || '',
      checks: run.checks,
      failed: run.failed,
      screenshot: run.screenshot ? run.screenshot.path : null,
    });
  }
  return runs;
}

/** Build totals/failures/perf from all runs + seed issues. */
export function aggregate({ matrix, pairChecks, interactions, seedIssues, timings, screenshots, baseUrl, config, browserInfo, serverInfo, opts }) {
  const runs = flattenRuns({ matrix, pairChecks, interactions });
  const failures = [];
  let checks = 0;
  let passed = 0;
  let failed = 0;
  for (const run of runs) {
    for (const c of run.checks || []) {
      checks += 1;
      if (c.ok) passed += 1;
      else {
        failed += 1;
        failures.push({
          kind: run.kind,
          group: run.group || '',
          route: run.route,
          viewport: run.viewport,
          theme: run.theme,
          check: c.id,
          detail: truncate(c.detail || '', 500),
        });
      }
    }
  }
  for (const issue of seedIssues || []) {
    checks += 1;
    failed += 1;
    failures.push({ kind: 'seed', route: 'seed', viewport: '', theme: '', check: issue.step, detail: truncate(issue.error, 500) });
  }
  const shotList = [];
  let shotBytes = 0;
  for (const run of runs) {
    if (run.screenshot) {
      shotList.push(run.screenshot);
    }
  }
  for (const shot of screenshots || []) {
    if (shot.bytes) shotBytes += shot.bytes;
    if (!shotList.includes(shot.path)) shotList.push(shot.path);
  }
  const loadTimes = matrix.map((r) => r.loadMs || 0).filter((n) => n > 0);
  const sortedLoads = [...loadTimes].sort((a, b) => a - b);
  const avg = loadTimes.length ? Math.round(loadTimes.reduce((a, b) => a + b, 0) / loadTimes.length) : 0;
  const routeLoadMs = {};
  for (const run of matrix) {
    const key = `${run.route}@${run.viewport}`;
    if (!routeLoadMs[key] || run.loadMs > routeLoadMs[key]) routeLoadMs[key] = run.loadMs;
  }
  const slowest = [...matrix]
    .filter((r) => r.loadMs)
    .sort((a, b) => b.loadMs - a.loadMs)
    .slice(0, 8)
    .map((r) => ({ route: r.route, viewport: r.viewport, theme: r.theme, loadMs: r.loadMs }));
  const matrixRuns = matrix.length;
  const interactionRuns = (interactions || []).length + (pairChecks || []).length;
  const perf = {
    timings: {
      setupMs: timings.setupMs || 0,
      browserLaunchMs: timings.browserLaunchMs || 0,
      matrixMs: timings.matrixMs || 0,
      interactionsMs: timings.interactionsMs || 0,
      reportMs: timings.reportMs || 0,
      totalMs: timings.totalMs || 0,
    },
    routeLoadMs: { avg, min: sortedLoads[0] ?? 0, max: sortedLoads[sortedLoads.length - 1] ?? 0, byRouteViewport: routeLoadMs, slowest },
    screenshots: { count: shotList.length, bytes: shotBytes },
    matrix: { runs: matrixRuns, routeVisits: matrixRuns },
    interactions: { runs: interactionRuns },
  };
  return {
    runs,
    failures,
    totals: {
      runs: runs.length,
      matrixRuns,
      interactionRuns,
      checks,
      passed,
      failed,
      skipped: 0,
    },
    perf,
    screenshots: shotList.map((p) => p.replace(`${process.env.VUNDABAR_AUDIT_ROOT || ''}`, '')),
    browser: {
      ...(browserInfo || {}),
      ringMeasured: false,
      gridColumnsMeasured: false,
      note: 'OffscreenCanvas ring MiB and virtual-grid columns are not measured over CDP by this audit; see tests/web/worker_ring.test.mjs, tests/web + scripts/bench.sh for those budgets. Per-route first-content timings are in perf.routeLoadMs.',
    },
    server: serverInfo || {},
    options: {
      baseUrl,
      workers: opts?.workers || config.workers,
      screenshots: opts?.screenshots !== false,
      onlyRoutes: opts?.onlyRoutes || [],
      viewports: opts?.viewports || [],
      themes: opts?.themes || [],
    },
    limits: [
      'Contrast checks skip text whose resolved background is an image/gradient without an opaque surface; exclusions are recorded per run in metrics.contrast.exclusions.',
      'Offline checks emulate network loss with CDP Network.emulateNetworkConditions; browser network-noise log entries are recorded under offlineNoise instead of failing.',
      'Worker OffscreenCanvas memory (<150 MiB ring) is not measured from CDP; covered by tests/web/worker_ring.test.mjs and reader code constants.',
      'Playback covers fixture DirectPlay MP4 (plus invalid-id/error paths); HLS/MSE remux tiers are covered by Rust/JS tests and manual checks.',
      'Screen-reader tree, colour-blind simulation and real-device zoom are out of scope; 200% text zoom is emulated via root font-size and reduced motion via CDP media emulation.',
      'VUNDABAR_AUDIT_BASE_URL requires a local server that is fresh or accepts admin/password123; mocks are loopback and configured through the admin API.',
    ],
  };
}

/** Write summary.json and print the console summary. Returns exit code 0/1. */
export function writeReport({ artifactDir, summaryPath, aggregated, meta, opts, log, tableWidth = 0 }) {
  const summary = {
    generated_at: new Date().toISOString(),
    duration_ms: aggregated.perf.timings.totalMs,
    base_url: meta.baseUrl,
    server_version: meta.serverVersion || '',
    git_rev: meta.gitRev || '',
    browser: meta.browser || '',
    viewports: meta.viewports || [],
    themes: meta.themes || [],
    totals: aggregated.totals,
    failures: aggregated.failures,
    perf: aggregated.perf,
    browser_info: aggregated.browser,
    server: aggregated.server,
    options: aggregated.options,
    limits: aggregated.limits,
    matrix: meta.matrix || [],
    interactions: meta.interactions || [],
    screenshots: meta.screenshots || [],
    artifacts: { dir: artifactDir, summary: summaryPath },
  };
  writeFileSync(summaryPath, `${JSON.stringify(summary, null, 2)}\n`);

  const { totals, failures, perf } = aggregated;
  log.raw('');
  log.raw('== visual audit summary ==');
  log.raw(`   target:   ${meta.baseUrl} (${meta.serverVersion || 'unknown version'}${meta.gitRev ? ` @ ${meta.gitRev}` : ''}, ${meta.browser || 'chromium'})`);
  log.raw(`   matrix:   ${totals.matrixRuns} route run(s), ${meta.pairCount || 0} dark/light pair(s)`);
  log.raw(`   checks:   ${totals.checks} total · ${totals.passed} passed · ${totals.failed} failed`);
  log.raw(`   timing:   setup ${formatMs(perf.timings.setupMs)} · browser ${formatMs(perf.timings.browserLaunchMs)} · matrix ${formatMs(perf.timings.matrixMs)} · interactions ${formatMs(perf.timings.interactionsMs)} · total ${formatMs(perf.timings.totalMs)}`);
  log.raw(`   loads:    avg ${perf.routeLoadMs.avg}ms · max ${perf.routeLoadMs.max}ms; screenshots ${perf.screenshots.count} (${(perf.screenshots.bytes / 1024).toFixed(0)} KiB)`);
  log.raw(`   artifacts: ${artifactDir}`);
  if (failures.length === 0) {
    log.raw('   RESULT: PASS');
  } else {
    log.raw(`   RESULT: FAIL (${failures.length} failed check(s))`);
    const byGroup = new Map();
    for (const f of failures) {
      const key = `${f.kind}${f.group ? `:${f.group}` : ''}`;
      if (!byGroup.has(key)) byGroup.set(key, []);
      byGroup.get(key).push(f);
    }
    for (const [group, list] of byGroup) {
      log.raw(`   -- ${group}: ${list.length} failure(s)`);
      for (const f of list.slice(0, 60)) {
        const where = [f.route, f.viewport, f.theme].filter(Boolean).join(' @ ');
        log.raw(`      ${where ? `${where} — ` : ''}${f.check}: ${truncate(f.detail, 220)}`);
      }
      if (list.length > 60) log.raw(`      … and ${list.length - 60} more (see summary.json)`);
    }
  }
  return totals.failed > 0 ? 1 : 0;
}
