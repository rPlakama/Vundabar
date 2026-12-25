// Vundabar visual audit — route matrix planning, parallel worker pool and
// per-route assessment (in-page checks + keyboard focus + browser errors +
// optional screenshot). Interaction flows live in audit-interactions.mjs.

import { join } from 'node:path';
import { AuditFail, check, errorSummary, sha256Hex, sleep, truncate } from './audit-common.mjs';
import { runFocusAudit, runInPageChecks } from './audit-checks.mjs';
import { readinessFor, resolveRoutePath, routeChecks } from './audit-expectations.mjs';

/** Payload passed into the serialized in-page check function. */
export function buildPayload(route, viewport, theme, ctx) {
  return {
    route: { id: route.id, kind: route.kind, expect404: route.expect404 || [] },
    viewport: { id: viewport.id, width: viewport.width, height: viewport.height, kind: viewport.kind || '' },
    theme,
    selectors: ctx.config.selectors,
    thresholds: ctx.config.thresholds,
    contrast: ctx.config.contrast,
  };
}

/** Plan matrix runs from config + filters + resolved ids. */
export function buildTasks(config, opts, ids) {
  const viewports = config.viewports.filter((vp) => opts.viewports.length === 0 || opts.viewports.includes(vp.id));
  const themes = new Set(config.themes);
  const routeFilter = opts.onlyRoutes || [];
  const themeFilter = opts.themes || [];
  const routes = config.routes.filter((route) => routeFilter.length === 0 || routeFilter.some((needle) => route.id === needle || route.id.includes(needle)));
  const tasks = [];
  const skipped = [];
  const vpIndex = new Map(config.viewports.map((vp, index) => [vp.id, index]));
  const themeIndex = new Map(config.themes.map((theme, index) => [theme, index]));
  const routeIndex = new Map(config.routes.map((route, index) => [route.id, index]));
  for (const viewport of viewports) {
    const plan = config.matrix[viewport.id] || { routes: 'all', themes: config.themes };
    for (const route of routes) {
      if (plan.routes === 'core' && !route.core) continue;
      let plannedThemes = plan.themes || config.themes;
      if (route.core && plan.coreThemes) plannedThemes = [...new Set([...plannedThemes, ...plan.coreThemes])];
      for (const theme of plannedThemes) {
        if (!themes.has(theme)) continue;
        if (themeFilter.length > 0 && !themeFilter.includes(theme)) continue;
        const resolved = resolveRoutePath(route, ids);
        if (resolved.missing.length > 0) {
          skipped.push({ route: route.id, viewport: viewport.id, theme, reason: `unresolved route token(s): ${resolved.missing.join(', ')}` });
          continue;
        }
        tasks.push({
          route,
          viewport,
          theme,
          path: resolved.path,
          order: tasks.length,
          sortKey: [vpIndex.get(viewport.id) ?? 99, themeIndex.get(theme) ?? 99, routeIndex.get(route.id) ?? 999],
        });
      }
    }
  }
  tasks.sort((a, b) => a.sortKey[0] - b.sortKey[0] || a.sortKey[1] - b.sortKey[1] || a.sortKey[2] - b.sortKey[2]);
  return { tasks, skipped, viewports };
}

/**
 * Assess the currently loaded page: generic in-page checks, keyboard focus
 * audit, route-specific checks and browser error collection. Optionally
 * captures a screenshot first (clean, pre-focus state).
 */
export async function assessCurrentPage(page, { route, viewport, theme, ctx, screenshotPath = '' }) {
  const payload = buildPayload(route, viewport, theme, ctx);
  let checks = [];
  let metrics = {};
  try {
    const result = await runInPageChecks(page, payload);
    checks = result.checks || [];
    metrics = result.metrics || {};
  } catch (error) {
    checks = [check('page-checks', false, `in-page checks failed: ${truncate(error.message, 300)}`)];
  }
  let routeSpecific = [];
  try {
    routeSpecific = await routeChecks(page, route, { ids: ctx.ids, config: ctx.config, log: ctx.log, selectors: ctx.config.selectors });
  } catch (error) {
    routeSpecific = [check('route-specific-checks', false, `route checks failed: ${truncate(error.message, 300)}`)];
  }
  checks.push(...routeSpecific);
  let screenshot = null;
  if (screenshotPath && ctx.opts.screenshots) {
    try {
      const shot = await page.screenshot(screenshotPath);
      screenshot = { path: screenshotPath, bytes: shot.bytes, hash: sha256Hex(Buffer.from(shot.base64, 'base64')) };
    } catch (error) {
      checks.push(check('screenshot', false, `screenshot failed: ${truncate(error.message, 200)}`));
    }
  }
  let focus = { checks: [], stops: [] };
  try {
    focus = await runFocusAudit(page, { selectors: ctx.config.selectors });
  } catch (error) {
    focus = { checks: [check('keyboard-tab', false, `focus audit failed: ${truncate(error.message, 300)}`)], stops: [] };
  }
  checks.push(...focus.checks);
  const expect = [...(route.expect404 || []), ...(route.allowPatterns || [])];
  const problems = page.collectProblems({ expect404: expect });
  checks.push(
    check(
      'no-console-or-network-errors',
      problems.length === 0,
      problems.length === 0 ? 'zero console errors / exceptions / CSP / 4xx-5xx responses' : `${problems.length} problem(s): ${problems.slice(0, 5).map(errorSummary).join(' || ')}`,
      { problems: problems.slice(0, 12) },
    ),
  );
  return { checks, metrics, screenshot, focusStops: focus.stops, problems };
}

/** Full matrix visit: viewport + theme + navigate + readiness + assess. */
export async function runRouteVisit(page, task, ctx) {
  const { route, viewport, theme, path } = task;
  await page.setViewport(viewport.width, viewport.height);
  await page.setTheme(theme);
  page.beginCapture();
  const started = Date.now();
  let navError = '';
  try {
    await page.navigate(`${ctx.baseUrl}${path}`);
  } catch (error) {
    navError = truncate(error.message, 300);
  }
  const checks = [];
  let readiness = { ok: false, elapsedMs: 0 };
  if (!navError) {
    try {
      // Generic content settle: view-root populated and no visible loading skeleton.
      await page.waitForExpression(
        "(() => { const v = document.querySelector('#view-root'); if (!v || v.children.length === 0) return false; const vis = (el) => { const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; }; return ![...v.querySelectorAll('.skeleton, .route-loading')].some(vis); })()",
        { timeoutMs: ctx.config.browser.settleTimeoutMs, label: `${route.id} content` },
      );
      const ready = readinessFor(route, ctx.ids);
      readiness = await page.waitForExpression(ready.expr, { timeoutMs: ready.timeoutMs, label: `${route.id} readiness` });
      await sleep(ctx.config.browser.settleMs);
      await page.waitForExpression('[...document.images].every((i) => i.complete)', { timeoutMs: 1600, intervalMs: 100 }).catch(() => {});
    } catch (error) {
      readiness = { ok: false, elapsedMs: Date.now() - started, error: truncate(error.message, 240) };
    }
  }
  const loadMs = Date.now() - started;
  checks.push(
    check(
      'route-rendered',
      !navError && readiness.ok,
      navError ? `navigation failed: ${navError}` : readiness.ok ? `ready in ${readiness.elapsedMs}ms` : `view did not reach readiness expression within timeout (${readiness.error || 'timed out'})`,
    ),
  );
  const shotPath = join(ctx.artifactDir, `${route.id}--${viewport.id}--${theme}.png`);
  const assessed = await assessCurrentPage(page, { route, viewport, theme, ctx, screenshotPath: shotPath });
  checks.push(...assessed.checks);
  const failed = checks.filter((c) => !c.ok);
  return {
    route: route.id,
    path,
    viewport: viewport.id,
    theme,
    order: task.order,
    loadMs,
    checks,
    metrics: assessed.metrics,
    screenshot: assessed.screenshot,
    problems: assessed.problems,
    failed: failed.map((c) => ({ id: c.id, detail: c.detail })),
  };
}

/** Compare dark vs light runs for each route+viewport; assert themes differ. */
export function pairThemeChecks(runs, { screenshots = true } = {}) {
  const groups = new Map();
  for (const run of runs) {
    if (!['dark', 'light'].includes(run.theme)) continue;
    const key = `${run.route}|${run.viewport}`;
    if (!groups.has(key)) groups.set(key, {});
    groups.get(key)[run.theme] = run;
  }
  const pairs = [];
  for (const [key, pair] of groups.entries()) {
    const [route, viewport] = key.split('|');
    if (!pair.dark || !pair.light) continue;
    const d = pair.dark.metrics || {};
    const l = pair.light.metrics || {};
    const checks = [];
    const tokenDiff = (field) => Boolean(d[field]) && Boolean(l[field]) && d[field] !== l[field];
    const tokensDiffer = ['bodyBg', 'bodyColor'].every(tokenDiff);
    checks.push(
      check(
        'theme-dark-light-differ',
        tokensDiffer,
        `dark body=${d.bodyBg}/${d.bodyColor} tokens=${JSON.stringify(d.tokens || {})}; light body=${l.bodyBg}/${l.bodyColor} tokens=${JSON.stringify(l.tokens || {})}`,
      ),
    );
    // The video player screenshot is the decoded video frame (identical in both
    // themes); theme differentiation is asserted through computed tokens/colors
    // above. Readers and all standard routes must also differ pixel-wise.
    if (screenshots && route !== 'watch-play' && pair.dark.screenshot && pair.light.screenshot) {
      checks.push(
        check(
          'theme-screenshot-differs',
          pair.dark.screenshot.hash !== pair.light.screenshot.hash,
          `dark=${pair.dark.screenshot.hash.slice(0, 12)} light=${pair.light.screenshot.hash.slice(0, 12)}`,
        ),
      );
    }
    pairs.push({ route, viewport, theme: 'dark+light', checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) });
  }
  pairs.sort((a, b) => `${a.route}|${a.viewport}`.localeCompare(`${b.route}|${b.viewport}`));
  return pairs;
}

/** Run the route matrix with N worker pages in parallel. */
export async function runMatrix({ browser, ctx, opts, config, log }) {
  const { tasks, skipped, viewports } = buildTasks(config, opts, ctx.ids);
  if (tasks.length === 0) {
    throw new AuditFail(
      `route matrix is empty (routes=${config.routes.length}, viewports=${viewports.length}, only-routes=${JSON.stringify(opts.onlyRoutes)})`,
    );
  }
  const workerCount = Math.max(1, Math.min(opts.workers || config.workers || 4, tasks.length, 8));
  log.step(`matrix: ${tasks.length} run(s) across ${viewports.length} viewport(s), ${config.themes.join('+')} themes, ${workerCount} worker page(s)`);
  const pages = [];
  for (let i = 0; i < workerCount; i += 1) {
    pages.push(
      await browser.createPage({
        name: `matrix-worker-${i}`,
        baseUrl: ctx.baseUrl,
        session: ctx.adminSession,
        theme: 'dark',
        width: 1280,
        height: 800,
      }),
    );
  }
  const runs = [];
  let next = 0;
  let done = 0;
  const started = Date.now();
  const worker = async (page) => {
    for (;;) {
      const index = next;
      next += 1;
      if (index >= tasks.length) break;
      const task = tasks[index];
      let run;
      try {
        run = await runRouteVisit(page, task, ctx);
      } catch (error) {
        run = {
          route: task.route.id,
          path: task.path,
          viewport: task.viewport.id,
          theme: task.theme,
          order: task.order,
          loadMs: 0,
          checks: [check('audit-exception', false, `unexpected audit error: ${truncate(error.message, 400)}`)],
          metrics: {},
          screenshot: null,
          problems: [],
          failed: [{ id: 'audit-exception', detail: truncate(error.message, 300) }],
        };
      }
      runs.push(run);
      done += 1;
      if (run.failed.length > 0) {
        log.warn(`${run.route} @ ${run.viewport} ${run.theme}: ${run.failed.length} failed — ${run.failed.slice(0, 3).map((f) => `${f.id}: ${truncate(f.detail, 130)}`).join(' | ')}`);
      } else if (log.verbose) {
        log.info(`${run.route} @ ${run.viewport} ${run.theme}: PASS (${run.checks.length} checks, ${run.loadMs}ms)`);
      }
      if (done % 10 === 0 || done === tasks.length) {
        const failedRuns = runs.filter((r) => r.failed.length > 0).length;
        log.info(`matrix progress: ${done}/${tasks.length} runs (${failedRuns} with failures) in ${Math.round((Date.now() - started) / 1000)}s`);
      }
    }
  };
  await Promise.all(pages.map((page) => worker(page)));
  runs.sort((a, b) => a.order - b.order);
  const pairChecks = pairThemeChecks(runs, { screenshots: opts.screenshots });
  return { runs, pairChecks, skipped, durationMs: Date.now() - started };
}
