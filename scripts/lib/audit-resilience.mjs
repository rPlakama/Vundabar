// Vundabar visual audit — resilience & accessibility flows: offline → online
// cache/ledger replay (home + novel reader), 200% text zoom reflow,
// prefers-reduced-motion, and non-admin member ACL/redirect checks.

import { join } from 'node:path';
import { check, sleep, truncate } from './audit-common.mjs';
import { overflowProbe, withZoom200 } from './audit-checks.mjs';
import { readinessFor, resolveRoutePath } from './audit-expectations.mjs';

const chk = (id, ok, detail = '') => check(id, ok, detail);
const J = JSON.stringify;
const VIS_FN = `(el) => { if (!el) return false; if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; }`;

const TOAST_OBSERVER = `(() => {
  const region = document.querySelector('#toast-region');
  if (window.__auditToastObserver) window.__auditToastObserver.disconnect();
  window.__auditToastCount = 0;
  window.__auditToastTexts = [];
  window.__auditToastObserver = new MutationObserver((mutations) => {
    for (const m of mutations) {
      for (const node of m.addedNodes) {
        if (node.nodeType === 1) {
          window.__auditToastCount += 1;
          window.__auditToastTexts.push(((node.innerText || node.textContent || '') + '').replace(/\\s+/g, ' ').trim().slice(0, 80));
        }
      }
    }
  });
  if (region) window.__auditToastObserver.observe(region, { childList: true, subtree: true });
  return { region: !!region };
})()`;

const toastCount = (page) => page.evaluate('({ count: window.__auditToastCount || 0, texts: window.__auditToastTexts || [] })');
const pendingProgress = (page) =>
  page.evaluate("(async () => { try { const m = await import('/js/core/offline_ledger.js'); return await m.ledger.pendingProgress(); } catch (e) { return { error: String(e && e.message || e) }; } })()");

async function serverReadProgress(ctx, workId) {
  try {
    const res = await ctx.client.get(`/api/v1/read/works/${workId}`);
    if (!res.ok) return null;
    return res.json?.work?.progress || res.json?.progress || null;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Offline → online (home + novel reader)
// ---------------------------------------------------------------------------
export async function runOfflineAudit(page, ctx) {
  const checks = [];
  const homeRoute = ctx.config.routes.find((r) => r.id === 'watch-home');
  const epub = ctx.ids.read?.epub;
  await page.setViewport(1280, 800);
  await page.setTheme('dark');

  // --- Watch home: chip appears, content retained, reconnect hides chip, no toast spam.
  page.beginCapture();
  await page.navigate(`${ctx.baseUrl}${resolveRoutePath(homeRoute, ctx.ids).path}`);
  const homeReady = await page.waitForExpression(readinessFor(homeRoute, ctx.ids).expr, { timeoutMs: 9000, label: 'watch home ready' });
  await sleep(900);
  await page.evaluate(TOAST_OBSERVER);
  let homeOffline = { ok: false };
  try {
    if (homeReady.ok) {
      await page.setOffline(true);
      const chipSeen = await page.waitForExpression(`(() => { const chip = document.querySelector('#offline-chip'); const shell = document.querySelector('#app-shell'); const visChip = !!chip && (${VIS_FN})(chip); const marker = !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'); return visChip && marker; })()`, { timeoutMs: ctx.config.thresholds.offlineChipTimeoutMs, label: 'home offline chip' });
      homeOffline = chipSeen;
      await sleep(1200);
      const offlineState = await page.evaluate(`(() => { const chip = document.querySelector('#offline-chip'); const shell = document.querySelector('#app-shell'); const cards = [...document.querySelectorAll('a.media-card, a.watch-library-tile')].filter(${VIS_FN}).length; const text = (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' ').trim(); return { chipVisible: !!chip && (${VIS_FN})(chip), chipText: chip ? (chip.innerText || '').trim() : '', marker: !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'), cards, textLen: text.length }; })()`);
      const toastsOffline = await toastCount(page);
      checks.push(chk('offline-home-chip', homeOffline.ok && offlineState.chipVisible && offlineState.marker, `chipVisible=${offlineState.chipVisible} text="${offlineState.chipText}" shellMarker=${offlineState.marker} waited=${homeOffline.elapsedMs}ms`));
      checks.push(chk('offline-home-content-retained', offlineState.cards >= 1 || offlineState.textLen > 40, `cards=${offlineState.cards} mainText=${offlineState.textLen}`));
      checks.push(chk('offline-home-toast-budget', toastsOffline.count <= ctx.config.thresholds.toastBudgetPerTransition, `${toastsOffline.count} toast(s) while going offline [${toastsOffline.texts.join(' | ')}]`));

      await page.setOffline(false);
      const recovered = await page.waitForExpression(`(() => { const chip = document.querySelector('#offline-chip'); const shell = document.querySelector('#app-shell'); const visChip = !!chip && (${VIS_FN})(chip); const marker = !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'); return !visChip && !marker; })()`, { timeoutMs: ctx.config.thresholds.reconnectTimeoutMs, label: 'home reconnect' });
      await sleep(1400);
      const toastsAfter = await toastCount(page);
      const delta = toastsAfter.count - toastsOffline.count;
      checks.push(chk('offline-home-reconnect-chip-hidden', recovered.ok, recovered.ok ? `recovered in ${recovered.elapsedMs}ms` : 'offline chip/marker still present after reconnect'));
      checks.push(chk('offline-home-reconnect-toast-budget', delta <= ctx.config.thresholds.toastBudgetPerTransition, `${delta} additional toast(s) on reconnect [${toastsAfter.texts.slice(toastsOffline.count).join(' | ')}]`));
    } else {
      checks.push(chk('offline-home-chip', false, 'watch home did not render before offline test'));
    }
  } catch (error) {
    checks.push(chk('offline-home-flow', false, `unexpected: ${truncate(error.message, 300)}`));
  } finally {
    await page.setOffline(false).catch(() => {});
  }
  const homeProblems = page.collectProblems({ offlineNoise: true });
  checks.push(chk('offline-home-no-js-errors', homeProblems.length === 0, homeProblems.length ? homeProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'only expected offline network noise'));

  // --- Novel reader: offline chip, cached chapter turn, queued progress → replay + server update.
  if (!epub) {
    checks.push(chk('offline-reader-flow', false, 'no EPUB work id discovered'));
    return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
  }
  const epubRoute = ctx.config.routes.find((r) => r.id === 'read-open-epub');
  page.beginCapture();
  let beforeProgress = await serverReadProgress(ctx, epub.id);
  // `?pos=start` forces Chapter 1 even when an earlier phase advanced/saved
  // reading progress (deterministic offline prefetch + queue test).
  await page.navigate(`${ctx.baseUrl}${resolveRoutePath(epubRoute, ctx.ids).path}?pos=start`);
  const ready = await page.waitForExpression(readinessFor(epubRoute, ctx.ids).expr, { timeoutMs: 14000, label: 'reader ready' });
  const prefetched = ready.ok
    ? await page.waitForExpression(`(async () => { try { const m = await import('/js/core/offline_ledger.js'); const c = await m.ledger.getChapter(${epub.id}, 1); return !!c; } catch (e) { return false; } })()`, { timeoutMs: 7000, intervalMs: 300, label: 'chapter 1 prefetched' })
    : { ok: false };
  await sleep(600);
  await page.evaluate(TOAST_OBSERVER);
  try {
    if (ready.ok) {
      await page.setOffline(true);
      const chipWait = await page.waitForExpression(`(() => { const chip = document.querySelector('#reader-offline-chip'); const stage = document.querySelector('#reader-stage'); const shell = document.querySelector('#app-shell'); const visChip = !!chip && (${VIS_FN})(chip); const stageMarker = !!stage && stage.getAttribute('data-offline') === 'true'; const shellMarker = !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'); return visChip || stageMarker || shellMarker; })()`, { timeoutMs: ctx.config.thresholds.offlineChipTimeoutMs, label: 'reader offline chip' });
      await sleep(700);
      const offlineState = await page.evaluate(`(() => { const chip = document.querySelector('#reader-offline-chip'); const stage = document.querySelector('#reader-stage'); const shell = document.querySelector('#app-shell'); const vis = ${VIS_FN}; return { chipVisible: !!chip && vis(chip), chipText: chip ? (chip.innerText || '').replace(/\\s+/g, ' ').trim() : '', stageOffline: !!stage && stage.getAttribute('data-offline') === 'true', shellOffline: !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'), indicator: (document.querySelector('#reader-page-indicator')?.innerText || '').replace(/\\s+/g, ' ').trim(), text: ((document.querySelector('#novel-content')?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 200)) }; })()`);
      checks.push(chk('offline-reader-chip', chipWait.ok && (offlineState.chipVisible || offlineState.stageOffline || offlineState.shellOffline), `waited=${chipWait.elapsedMs}ms #reader-offline-chip visible=${offlineState.chipVisible} text="${offlineState.chipText}" stageOffline=${offlineState.stageOffline} shellOffline=${offlineState.shellOffline} prefetchedCh1=${prefetched.ok}`));
      const beforePending = await pendingProgress(page);
      const pendingBefore = Array.isArray(beforePending) ? beforePending.length : -1;
      const nextClick = await page.clickSelector('#reader-next');
      let pendingAfter = [];
      const started = Date.now();
      while (Date.now() - started < 6000) {
        const pending = await pendingProgress(page);
        if (Array.isArray(pending) && pending.length > 0) {
          pendingAfter = pending;
          break;
        }
        await sleep(280);
      }
      await sleep(450);
      const afterState = await page.evaluate(`(() => ({
        indicator: (document.querySelector('#reader-page-indicator')?.innerText || '').replace(/\\s+/g, ' ').trim(),
        text: ((document.querySelector('#novel-content')?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 200)),
        notice: (document.querySelector('#reader-notice')?.innerText || '').replace(/\\s+/g, ' ').trim(),
        noticeVisible: (() => { const n = document.querySelector('#reader-notice'); return !!n && (${VIS_FN})(n); })(),
        pending: ${JSON.stringify([])},
      }))()`);
      const changed = afterState.indicator !== offlineState.indicator || afterState.text !== offlineState.text;
      const noticeBlocks = afterState.noticeVisible && !changed;
      checks.push(chk('offline-reader-cached-turn', nextClick.ok && changed && !noticeBlocks, `click=${nextClick.ok} indicator "${offlineState.indicator}" → "${afterState.indicator}" textChanged=${afterState.text !== offlineState.text} notice="${afterState.notice}"`));
      checks.push(chk('offline-reader-progress-queued', Array.isArray(pendingAfter) && pendingAfter.length >= 1, `pending before=${pendingBefore} after=${Array.isArray(pendingAfter) ? pendingAfter.length : J(pendingAfter)} entries=${Array.isArray(pendingAfter) ? J(pendingAfter.map((p) => `${p.space}:${p.entryId}`)) : ''}`));
      const toastsOffline = await toastCount(page);
      checks.push(chk('offline-reader-toast-budget', toastsOffline.count <= ctx.config.thresholds.toastBudgetPerTransition, `${toastsOffline.count} toast(s) while offline [${toastsOffline.texts.join(' | ')}]`));

      const offlineProblems = page.collectProblems({ offlineNoise: true });
      checks.push(chk('offline-reader-no-js-errors', offlineProblems.length === 0, offlineProblems.length ? offlineProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'only expected offline network noise'));

      // Reconnect: chip hidden, queue replayed, server-side progress updated, no toast spam.
      await page.setOffline(false);
      const recovered = await page.waitForExpression(`(() => { const chip = document.querySelector('#reader-offline-chip'); const stage = document.querySelector('#reader-stage'); const shell = document.querySelector('#app-shell'); const visChip = !!chip && (${VIS_FN})(chip); const stageMarker = !!stage && stage.getAttribute('data-offline') === 'true'; const shellMarker = !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'); return !visChip && !stageMarker && !shellMarker; })()`, { timeoutMs: ctx.config.thresholds.reconnectTimeoutMs, label: 'reader reconnect chip hidden' });
      const reconnectMarkers = await page.evaluate(`(() => { const chip = document.querySelector('#reader-offline-chip'); const stage = document.querySelector('#reader-stage'); const shell = document.querySelector('#app-shell'); const vis = ${VIS_FN}; return { readerChipVisible: !!chip && vis(chip), stageOffline: stage ? stage.getAttribute('data-offline') : null, shellOffline: !!shell && (shell.classList.contains('is-offline') || shell.getAttribute('data-offline') === 'true' || shell.getAttribute('data-connection') === 'offline'), navOnLine: navigator.onLine }; })()`);
      let pendingEmpty = false;
      const replayStart = Date.now();
      while (Date.now() - replayStart < 12000) {
        const pending = await pendingProgress(page);
        if (Array.isArray(pending) && pending.length === 0) {
          pendingEmpty = true;
          break;
        }
        await sleep(300);
      }
      let progressUpdated = false;
      let afterProgress = beforeProgress;
      const progStart = Date.now();
      while (Date.now() - progStart < 12000) {
        afterProgress = await serverReadProgress(ctx, epub.id);
        if (afterProgress && beforeProgress) {
          if (afterProgress.updated_at > beforeProgress.updated_at || afterProgress.chapter_idx !== beforeProgress.chapter_idx || afterProgress.pct !== beforeProgress.pct || afterProgress.page_idx !== beforeProgress.page_idx) {
            progressUpdated = true;
            break;
          }
        } else if (afterProgress && !beforeProgress) {
          progressUpdated = true;
          break;
        }
        await sleep(350);
      }
      await sleep(900);
      const toastsAfter = await toastCount(page);
      const delta = toastsAfter.count - toastsOffline.count;
      checks.push(chk('offline-reader-reconnect-chip-hidden', recovered.ok, recovered.ok ? `recovered in ${recovered.elapsedMs}ms` : `offline marker still present after reconnect: ${J(reconnectMarkers)}`));
      checks.push(chk('offline-reader-queue-replayed', pendingEmpty, pendingEmpty ? 'ledger.pendingProgress() empty after reconnect' : `pendingProgress still non-empty after 12s: ${J(await pendingProgress(page))}`));
      checks.push(chk('offline-reader-server-progress-updated', progressUpdated, `before=${J(beforeProgress)} after=${J(afterProgress)}`));
      checks.push(chk('offline-reader-reconnect-toast-budget', delta <= ctx.config.thresholds.toastBudgetPerTransition, `${delta} additional toast(s) on reconnect [${toastsAfter.texts.slice(toastsOffline.count).join(' | ')}]`));
    } else {
      checks.push(chk('offline-reader-flow', false, 'novel reader did not render before offline test'));
    }
  } catch (error) {
    checks.push(chk('offline-reader-flow', false, `unexpected: ${truncate(error.message, 300)}`));
  } finally {
    await page.setOffline(false).catch(() => {});
  }
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// 200% text zoom reflow (320 / 768 / 1280)
// ---------------------------------------------------------------------------
export async function runZoomAudit(page, ctx) {
  const routes = ['watch-home', 'watch-library', 'watch-item', 'read-home', 'read-work-epub', 'read-ao3', 'settings-api-keys', 'admin-overview'];
  const vpIds = ['320x568', '768x1024', '1280x800'];
  const runs = [];
  for (const vpId of vpIds) {
    const viewport = ctx.config.viewports.find((v) => v.id === vpId);
    if (!viewport) continue;
    await page.setViewport(viewport.width, viewport.height);
    await page.setTheme('dark');
    for (const routeId of routes) {
      const route = ctx.config.routes.find((r) => r.id === routeId);
      if (!route) continue;
      const checks = [];
      page.beginCapture();
      let navError = '';
      try {
        await page.navigate(`${ctx.baseUrl}${resolveRoutePath(route, ctx.ids).path}`);
      } catch (error) {
        navError = truncate(error.message, 200);
      }
      let ready = { ok: false };
      if (!navError) {
        await page.waitForExpression(
          "(() => { const v = document.querySelector('#view-root'); if (!v || v.children.length === 0) return false; const vis = (el) => { const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; }; return ![...v.querySelectorAll('.skeleton, .route-loading')].some(vis); })()",
          { timeoutMs: 8000, label: `${routeId} content (zoom)` },
        ).catch(() => {});
        ready = await page.waitForExpression(readinessFor(route, ctx.ids).expr, { timeoutMs: 8000, label: `${routeId} ready (zoom)` });
        await sleep(350);
      }
      const measured = await withZoom200(page, async ({ before, after }) => {
        const probe = await overflowProbe(page);
        return { before, after, probe };
      });
      const fontOk = measured.after >= measured.before * 1.8;
      checks.push(chk(`zoom-200-base-font-${vpId}`, fontOk, `root font-size ${measured.before}px → ${measured.after}px`));
      checks.push(
        chk(
          `zoom-200-reflow-${routeId}`,
          ready.ok && measured.probe.ok && fontOk,
          `routeReady=${ready.ok} font=${measured.before}→${measured.after}px vw=${measured.probe.vw} docScrollWidth=${measured.probe.docSW} bodyScrollWidth=${measured.probe.bodySW}${measured.probe.offenders?.length ? ` offenders=${measured.probe.offenders.join(', ')}` : ''}`,
        ),
      );
      const problems = page.collectProblems({});
      checks.push(chk(`zoom-200-no-js-errors-${routeId}`, problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 3).join(' || ') : 'clean'));
      runs.push({ route: `zoom:${routeId}`, viewport: vpId, theme: 'dark', checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) });
    }
  }
  return { runs };
}

// ---------------------------------------------------------------------------
// prefers-reduced-motion (watch home + novel reader)
// ---------------------------------------------------------------------------
const MOTION_PROBE = `(() => {
  const host = document.querySelector('#main-content') || document.body;
  const make = (tag, cls, text) => { const el = document.createElement(tag); el.className = cls; if (text) el.textContent = text; el.style.position = 'absolute'; el.style.left = '-9999px'; el.style.top = '0'; el.style.visibility = 'hidden'; host.appendChild(el); return el; };
  const styleOf = (el, pseudo = null) => { const cs = getComputedStyle(el, pseudo); return { animationName: cs.animationName, animationDuration: cs.animationDuration, transitionDuration: cs.transitionDuration, transitionProperty: cs.transitionProperty }; };
  const sk = make('div', 'skeleton'); const sp = make('div', 'spinner'); const btn = make('button', 'btn btn--filled', 'Go');
  const data = {
    reduce: matchMedia('(prefers-reduced-motion: reduce)').matches,
    scrollBehavior: getComputedStyle(document.documentElement).scrollBehavior,
    skeleton: styleOf(sk), skeletonAfter: styleOf(sk, '::after'),
    spinner: styleOf(sp), spinnerAfter: styleOf(sp, '::after'),
    button: styleOf(btn),
  };
  sk.remove(); sp.remove(); btn.remove();
  return data;
})()`;

function maxSeconds(value) {
  return String(value || '0s')
    .split(',')
    .map((part) => part.trim())
    .reduce((max, part) => {
      const n = Number.parseFloat(part);
      if (!Number.isFinite(n)) return max;
      return Math.max(max, part.endsWith('ms') ? n / 1000 : n);
    }, 0);
}

function motionSummary(probe) {
  const anim = (entry) => ({ name: entry?.animationName || '', dur: maxSeconds(entry?.animationDuration) });
  return {
    reduce: probe.reduce,
    scrollBehavior: probe.scrollBehavior,
    skeleton: [...[anim(probe.skeleton)], anim(probe.skeletonAfter)].filter((a) => a.name && a.name !== 'none'),
    spinner: [...[anim(probe.spinner)], anim(probe.spinnerAfter)].filter((a) => a.name && a.name !== 'none'),
    buttonTransition: maxSeconds(probe.button?.transitionDuration),
  };
}

export async function runReducedMotionAudit(page, ctx) {
  const checks = [];
  const homeRoute = ctx.config.routes.find((r) => r.id === 'watch-home');
  const epubRoute = ctx.config.routes.find((r) => r.id === 'read-open-epub');
  await page.setViewport(1280, 800);
  await page.setTheme('dark');
  page.beginCapture();
  try {
    await page.setReducedMotion(false);
    await page.navigate(`${ctx.baseUrl}${resolveRoutePath(homeRoute, ctx.ids).path}`);
    await page.waitForExpression(readinessFor(homeRoute, ctx.ids).expr, { timeoutMs: 9000, label: 'home ready (motion)' });
    await sleep(ctx.config.browser.settleMs);
    const baseline = motionSummary(await page.evaluate(MOTION_PROBE));

    await page.setReducedMotion(true);
    await page.navigate(`${ctx.baseUrl}${resolveRoutePath(homeRoute, ctx.ids).path}`);
    await page.waitForExpression(readinessFor(homeRoute, ctx.ids).expr, { timeoutMs: 9000, label: 'home ready (reduced motion)' });
    await sleep(ctx.config.browser.settleMs);
    const reducedHome = motionSummary(await page.evaluate(MOTION_PROBE));

    const homeMotionActive = baseline.skeleton.length > 0 || baseline.spinner.length > 0 || baseline.buttonTransition > 0.01;
    checks.push(chk('reduced-motion-baseline', homeMotionActive, `normal-mode motion: skeleton=${J(baseline.skeleton)} spinner=${J(baseline.spinner)} buttonTransition=${baseline.buttonTransition}s scrollBehavior=${baseline.scrollBehavior}`));
    checks.push(chk('reduced-motion-media-query', baseline.reduce === false && reducedHome.reduce === true, `matchMedia reduce: normal=${baseline.reduce} reduced=${reducedHome.reduce}`));
    checks.push(chk('reduced-motion-home', reducedHome.skeleton.length === 0 && reducedHome.spinner.length === 0, `skeleton animations=${J(reducedHome.skeleton)} spinner animations=${J(reducedHome.spinner)}`));
    checks.push(chk('reduced-motion-transitions', reducedHome.buttonTransition <= 0.01, `button transition ${baseline.buttonTransition}s → ${reducedHome.buttonTransition}s (need <= 0.01s)`));
    checks.push(chk('reduced-motion-scroll-behavior', reducedHome.scrollBehavior !== 'smooth', `scroll-behavior normal=${baseline.scrollBehavior} reduced=${reducedHome.scrollBehavior}`));

    if (epubRoute && ctx.ids.read?.epub) {
      await page.navigate(`${ctx.baseUrl}${resolveRoutePath(epubRoute, ctx.ids).path}?pos=start`);
      const ready = await page.waitForExpression(readinessFor(epubRoute, ctx.ids).expr, { timeoutMs: 14000, label: 'reader ready (reduced motion)' });
      await sleep(500);
      const reducedReader = motionSummary(await page.evaluate(MOTION_PROBE));
      checks.push(chk('reduced-motion-reader', ready.ok && reducedReader.reduce === true && reducedReader.skeleton.length === 0 && reducedReader.spinner.length === 0 && reducedReader.scrollBehavior !== 'smooth', `ready=${ready.ok} skeleton=${J(reducedReader.skeleton)} spinner=${J(reducedReader.spinner)} scrollBehavior=${reducedReader.scrollBehavior}`));
    }
    const problems = page.collectProblems({});
    checks.push(chk('reduced-motion-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  } catch (error) {
    checks.push(chk('reduced-motion-flow', false, `unexpected: ${truncate(error.message, 300)}`));
  } finally {
    await page.setReducedMotion(false).catch(() => {});
  }
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// Member ACL + non-admin admin redirect (separate browser contexts)
// ---------------------------------------------------------------------------
export async function runMemberAudit(browser, ctx) {
  const runs = [];
  const bobSession = ctx.ids.bob?.session;
  const carolSession = ctx.ids.carol?.session;
  const filmTitle = ctx.ids.watch?.film?.title || '';
  const seriesTitle = ctx.ids.watch?.series?.title || '';
  const epub = ctx.ids.read?.epub;
  const cbz = ctx.ids.read?.cbz;
  const mangaTitle = ctx.ids.read?.titles?.manga || ctx.ids.read?.readSeries?.title || '';
  const forbiddenReadTitles = [epub?.title, cbz?.title, mangaTitle].filter(Boolean);

  if (!bobSession) {
    runs.push({ route: 'member-bob', viewport: '1280x800', theme: 'dark', checks: [chk('bob-session', false, 'bob session unavailable (member seeding failed)')] });
  } else {
    const page = await browser.createPage({ name: 'member-bob', baseUrl: ctx.baseUrl, session: bobSession, theme: 'dark', width: 1280, height: 800 });
    const checks = [];
    page.beginCapture();
    await page.navigate(`${ctx.baseUrl}/watch/home`);
    const ready = await page.waitForExpression("(() => { const t = document.querySelector('#main-content')?.innerText || ''; return document.querySelectorAll('.shelf-title').length >= 1 && t.length > 40; })()", { timeoutMs: 9000, label: 'bob home' });
    await sleep(600);
    const info = await page.evaluate(`(() => {
      const vis = ${VIS_FN};
      const text = (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' ');
      return {
        cards: [...document.querySelectorAll('a.media-card, a.watch-library-tile')].filter(vis).length,
        text,
        adminVisible: [...document.querySelectorAll('a[href^="/admin"]')].filter(vis).length,
        adminInNav: [...document.querySelectorAll('nav a[href^="/admin"], a[data-nav="admin"]')].filter(vis).length,
        adminShell: !!document.querySelector('#admin-shell'),
      };
    })()`);
    const shotPath = join(ctx.artifactDir, 'member-bob--watch-home--1280x800--dark.png');
    let screenshot = null;
    if (ctx.opts.screenshots) {
      try {
        const shot = await page.screenshot(shotPath);
        screenshot = { path: shotPath, bytes: shot.bytes };
      } catch {
        /* screenshot best effort */
      }
    }
    checks.push(chk('bob-home-shows-catalog', ready.ok && info.cards >= 1 && (info.text.includes(filmTitle) || info.text.includes(seriesTitle)), `cards=${info.cards} hasFilm=${info.text.includes(filmTitle)} hasSeries=${info.text.includes(seriesTitle)}`));
    checks.push(chk('bob-no-admin-ui', info.adminVisible === 0 && info.adminInNav === 0 && !info.adminShell, `visible admin links=${info.adminVisible} nav admin links=${info.adminInNav} #admin-shell=${info.adminShell}`));
    const homeProblems = page.collectProblems({});
    checks.push(chk('bob-home-no-js-errors', homeProblems.length === 0, homeProblems.length ? homeProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));

    // Non-admin hitting an admin route must be redirected to /watch/home with no admin surface.
    page.beginCapture();
    await page.navigate(`${ctx.baseUrl}/admin/overview`);
    const redirected = await page.waitForExpression("location.pathname === '/watch/home'", { timeoutMs: 9000, label: 'bob admin redirect' });
    await sleep(900);
    const after = await page.evaluate(`(() => {
      const text = (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' ');
      return { pathname: location.pathname, adminShell: !!document.querySelector('#admin-shell'), adminView: !!document.querySelector('#admin-view'), adminTabs: document.querySelectorAll('#admin-tabs [role="tab"], #admin-tabs a').length, text: text.slice(0, 120) };
    })()`);
    const adminProblems = page.collectProblems({ expect404: ['/api/v1/admin/'] });
    checks.push(chk('member-admin-redirect', redirected.ok && after.pathname === '/watch/home' && !after.adminShell && !after.adminView && after.adminTabs === 0, `redirected=${redirected.ok} pathname=${after.pathname} adminShell=${after.adminShell} adminTabs=${after.adminTabs} text="${after.text}"`));
    checks.push(chk('member-admin-redirect-no-js-errors', adminProblems.length === 0, adminProblems.length ? adminProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'only expected admin 403/404 if any'));
    await browser.closePage(page);
    runs.push({ route: 'member-bob', viewport: '1280x800', theme: 'dark', checks, screenshot, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) });
  }

  if (!carolSession) {
    runs.push({ route: 'member-carol', viewport: '1280x800', theme: 'dark', checks: [chk('carol-session', false, 'carol session unavailable (restricted member seeding failed)')] });
  } else {
    const page = await browser.createPage({ name: 'member-carol', baseUrl: ctx.baseUrl, session: carolSession, theme: 'dark', width: 1280, height: 800 });
    const checks = [];
    // Watch home still works (carol is granted the Watch library).
    page.beginCapture();
    await page.navigate(`${ctx.baseUrl}/watch/home`);
    const watchReady = await page.waitForExpression("(() => { const t = document.querySelector('#main-content')?.innerText || ''; return document.querySelectorAll('.shelf-title').length >= 1 && t.length > 40; })()", { timeoutMs: 9000, label: 'carol watch home' });
    await sleep(600);
    const watchInfo = await page.evaluate(`(() => ({ text: (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' '), cards: [...document.querySelectorAll('a.media-card, a.watch-library-tile')].filter(${VIS_FN}).length }))()`);
    checks.push(chk('carol-watch-home-granted', watchReady.ok && watchInfo.cards >= 1 && (watchInfo.text.includes(filmTitle) || watchInfo.text.includes(seriesTitle)), `cards=${watchInfo.cards} hasFilm=${watchInfo.text.includes(filmTitle)} hasSeries=${watchInfo.text.includes(seriesTitle)}`));
    checks.push(chk('carol-watch-home-no-js-errors', page.collectProblems({}).length === 0, page.collectProblems({}).map((p) => p.text || p.kind).slice(0, 3).join(' || ') || 'clean'));

    // Read Space must be isolated: no read libraries, no read titles, no read links.
    page.beginCapture();
    await page.navigate(`${ctx.baseUrl}/read/home`);
    await page.waitForExpression("(() => { const v = document.querySelector('#view-root'); if (!v || v.children.length === 0) return false; const cs = getComputedStyle(v); return cs.display !== 'none'; })()", { timeoutMs: 9000, label: 'carol read home' });
    await sleep(900);
    const readInfo = await page.evaluate(`(async () => {
      const vis = ${VIS_FN};
      const text = (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' ');
      let libs = null;
      try { const r = await fetch('/api/v1/read/libraries'); if (r.ok) libs = await r.json(); } catch (e) { libs = { error: String(e && e.message || e) }; }
      return {
        text, textLen: text.length,
        // Only content links count: the Read-space chrome/nav legitimately
        // links to /read/home, /read/libraries, /read/ao3, /read/translations.
        readLinks: [...document.querySelectorAll('#view-root a[href^="/read/work/"], #view-root a[href^="/read/open/"], #view-root a[href^="/read/library/"]')].filter(vis).length,
        cards: [...document.querySelectorAll('#view-root a.media-card, #view-root .read-work-card')].filter(vis).length,
        libraries: Array.isArray(libs) ? libs.map((l) => l.name) : libs,
        errorAlerts: [...document.querySelectorAll('[role="alert"]')].filter(vis).map((a) => (a.innerText || '').trim().slice(0, 80)),
      };
    })()`);
    const leakedTitles = forbiddenReadTitles.filter((title) => title && readInfo.text.includes(title));
    const readHomeProblems = page.collectProblems({});
    const readIsolated = Array.isArray(readInfo.libraries) && readInfo.libraries.length === 0 && leakedTitles.length === 0 && readInfo.readLinks === 0 && readInfo.cards === 0 && readInfo.textLen > 0 && readInfo.errorAlerts.length === 0 && /no read libraries|nothing here|empty/i.test(readInfo.text);
    checks.push(chk('carol-read-isolation', readIsolated, `readLibraries=${J(readInfo.libraries)} leakedTitles=${J(leakedTitles)} readLinks=${readInfo.readLinks} cards=${readInfo.cards} textLen=${readInfo.textLen} alerts=${J(readInfo.errorAlerts)} snippet="${readInfo.text.slice(0, 100)}"`));
    checks.push(chk('carol-read-home-no-js-errors', readHomeProblems.length === 0, readHomeProblems.length ? readHomeProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
    let screenshot = null;
    if (ctx.opts.screenshots) {
      try {
        const shotPath = join(ctx.artifactDir, 'member-carol--read-home--1280x800--dark.png');
        const shot = await page.screenshot(shotPath);
        screenshot = { path: shotPath, bytes: shot.bytes };
      } catch {
        /* best effort */
      }
    }

    // Direct URL to a Read work must be denied with an actionable error, not content.
    if (epub) {
      page.beginCapture();
      await page.navigate(`${ctx.baseUrl}/read/work/${epub.id}`);
      await page.waitForExpression("(() => { const v = document.querySelector('#view-root'); return !!v && v.children.length > 0; })()", { timeoutMs: 9000, label: 'carol denied work' });
      await sleep(900);
      const denied = await page.evaluate(`(() => {
        const vis = ${VIS_FN};
        const text = (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' ');
        const alerts = [...document.querySelectorAll('[role="alert"]')].filter(vis).map((a) => (a.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 100));
        const retries = [...document.querySelectorAll('button, a[href]')].filter((b) => vis(b) && /retry|try again|back|home/i.test(b.innerText || b.getAttribute('aria-label') || '')).length;
        return { text, textLen: text.length, alerts, retries, leaked: /The Beginning|Chapter 1:/.test(text) };
      })()`);
      const deniedProblems = page.collectProblems({ expect404: [`/api/v1/read/works/${epub.id}`] });
      checks.push(chk('carol-read-work-denied', !denied.leaked && denied.textLen > 0 && denied.alerts.length > 0 && denied.retries >= 1 && /(access|permission|forbidden|not found|unavailable|couldn|denied|error)/i.test(denied.alerts.join(' ') + ' ' + denied.text), `alerts=${J(denied.alerts)} retries=${denied.retries} leakedChapter=${denied.leaked} text="${denied.text.slice(0, 120)}"`));
      checks.push(chk('carol-read-work-no-js-errors', deniedProblems.length === 0, deniedProblems.length ? deniedProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'only the expected 403/404 response'));
    }
    await browser.closePage(page);
    runs.push({ route: 'member-carol', viewport: '1280x800', theme: 'dark', checks, screenshot, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) });
  }
  return { runs };
}
