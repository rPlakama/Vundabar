// Vundabar visual audit — auth screens and interactive keyboard/dialog/player/
// reader/AO3/admin flows (all driven by real CDP mouse + keyboard events).
// Offline-resilience, 200% zoom, reduced motion and member ACL flows live in
// audit-resilience.mjs.

import { join } from 'node:path';
import { check, sleep, truncate } from './audit-common.mjs';
import { assessCurrentPage } from './audit-matrix.mjs';
import { readinessFor, resolveRoutePath } from './audit-expectations.mjs';

const chk = (id, ok, detail = '') => check(id, ok, detail);
const J = JSON.stringify;

const VIS_FN = `(el) => { if (!el) return false; if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; }`;

/** Navigate to a static route and run the full page assessment (no dynamic readiness). */
async function auditStaticRoute(page, ctx, { route, viewport, theme, path, readyExpr, screenshotName = '' }) {
  await page.setViewport(viewport.width, viewport.height);
  await page.setTheme(theme);
  page.beginCapture();
  let navError = '';
  try {
    await page.navigate(`${ctx.baseUrl}${path}`);
  } catch (error) {
    navError = truncate(error.message, 240);
  }
  let ready = { ok: false };
  if (!navError) {
    ready = await page.waitForExpression(readyExpr, { timeoutMs: ctx.config.browser.settleTimeoutMs, label: `${route.id} ready` });
    await sleep(ctx.config.browser.settleMs);
  }
  const checks = [chk('route-rendered', !navError && ready.ok, navError || (ready.ok ? `ready in ${ready.elapsedMs}ms` : 'readiness expression timed out'))];
  const screenshotPath = screenshotName ? join(ctx.artifactDir, screenshotName) : '';
  const assessed = await assessCurrentPage(page, { route, viewport, theme, ctx, screenshotPath });
  checks.push(...assessed.checks);
  return {
    route: route.id,
    viewport: viewport.id,
    theme,
    checks,
    metrics: assessed.metrics,
    screenshot: assessed.screenshot,
    problems: assessed.problems,
    failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })),
  };
}

const AUTH_ROUTE = { id: 'login', kind: 'auth', expect404: [] };

// ---------------------------------------------------------------------------
// /setup (fresh install, before the admin exists)
// ---------------------------------------------------------------------------
export async function auditSetupScreen(page, ctx, { fresh }) {
  const runs = [];
  if (!fresh) return { runs, skipped: true };
  const viewports = {
    '1280x800': ctx.config.viewports.find((v) => v.id === '1280x800'),
    '360x800': ctx.config.viewports.find((v) => v.id === '360x800'),
    '320x568': ctx.config.viewports.find((v) => v.id === '320x568'),
    '640x360': ctx.config.viewports.find((v) => v.id === '640x360'),
  };
  const plans = [
    { viewport: viewports['1280x800'], theme: 'dark' },
    { viewport: viewports['1280x800'], theme: 'light' },
    { viewport: viewports['360x800'], theme: 'dark' },
    { viewport: viewports['320x568'], theme: 'dark' },
    { viewport: viewports['640x360'], theme: 'dark' },
  ];
  for (const plan of plans) {
    if (!plan.viewport) continue;
    const route = { ...AUTH_ROUTE, id: 'setup' };
    const run = await auditStaticRoute(page, ctx, {
      route,
      viewport: plan.viewport,
      theme: plan.theme,
      path: '/setup',
      readyExpr: `(() => { const f = document.querySelector('#setup-form'); const u = document.querySelector('#setup-username'); if (!f || !u) return false; const cs = getComputedStyle(f); const r = f.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; })()`,
      screenshotName: `setup--${plan.viewport.id}--${plan.theme}.png`,
    });
    run.checks.push(...(await setupFormChecks(page)));
    run.failed = run.checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail }));
    runs.push(run);
  }
  return { runs, skipped: false };
}

async function setupFormChecks(page) {
  const info = await page.evaluate(`(() => {
    const vis = ${VIS_FN};
    const field = (sel) => { const el = document.querySelector(sel); if (!el) return null; const labels = el.labels ? [...el.labels].map((l) => (l.innerText || '').trim()) : []; return { visible: vis(el), labels, labeled: labels.length > 0 || Boolean(el.getAttribute('aria-label')) }; };
    const submit = document.querySelector('#setup-submit');
    const alertRoles = [...document.querySelectorAll('[role="alert"]')].filter(vis).length;
    const chromeVisible = ['#app-bar', '#nav-drawer', '#nav-rail', '#nav-bar'].filter((sel) => { const el = document.querySelector(sel); return el && vis(el); });
    const navLinks = [...document.querySelectorAll('nav a[data-nav]')].filter(vis).length;
    return {
      form: vis(document.querySelector('#setup-form')),
      username: field('#setup-username'), password: field('#setup-password'), confirm: field('#setup-confirm'),
      submit: submit ? { visible: vis(submit), text: (submit.innerText || '').trim() } : null,
      alertRoles, chromeVisible, navLinks,
      title: (document.querySelector('#auth-title')?.innerText || '').trim(),
    };
  })()`);
  return [
    chk('setup-form', info.form && info.submit && info.submit.visible, `form=${info.form} submit="${info.submit?.text}"`),
    chk(
      'setup-labeled-fields',
      Boolean(info.username?.visible && info.username?.labeled && info.password?.visible && info.password?.labeled && info.confirm?.visible && info.confirm?.labeled),
      `username=${J(info.username)} password=${J(info.password)} confirm=${J(info.confirm)}`,
    ),
    chk('auth-chrome-hidden', info.navLinks === 0 && info.chromeVisible.length === 0, `nav links visible=${info.navLinks} chrome visible=${J(info.chromeVisible)}`),
    chk('setup-heading', /set up|setup|administrator|welcome/i.test(info.title), `auth title="${info.title}"`),
  ];
}

// ---------------------------------------------------------------------------
// /login screen audit + wrong credentials + UI login as admin
// ---------------------------------------------------------------------------
export async function auditLoginScreen(page, ctx) {
  const runs = [];
  const viewports = {
    '1280x800': ctx.config.viewports.find((v) => v.id === '1280x800'),
    '360x800': ctx.config.viewports.find((v) => v.id === '360x800'),
    '320x568': ctx.config.viewports.find((v) => v.id === '320x568'),
    '640x360': ctx.config.viewports.find((v) => v.id === '640x360'),
  };
  const plans = [
    { viewport: viewports['1280x800'], theme: 'dark' },
    { viewport: viewports['1280x800'], theme: 'light' },
    { viewport: viewports['360x800'], theme: 'dark' },
    { viewport: viewports['320x568'], theme: 'dark' },
    { viewport: viewports['640x360'], theme: 'dark' },
  ];
  for (const plan of plans) {
    if (!plan.viewport) continue;
    const run = await auditStaticRoute(page, ctx, {
      route: AUTH_ROUTE,
      viewport: plan.viewport,
      theme: plan.theme,
      path: '/login',
      readyExpr: `(() => { const f = document.querySelector('#login-form'); const u = document.querySelector('#login-username'); if (!f || !u) return false; const cs = getComputedStyle(f); const r = f.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; })()`,
      screenshotName: `login--${plan.viewport.id}--${plan.theme}.png`,
    });
    run.checks.push(...(await loginFormChecks(page)));
    run.failed = run.checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail }));
    runs.push(run);
  }
  return { runs };
}

async function loginFormChecks(page) {
  const info = await page.evaluate(`(() => {
    const vis = ${VIS_FN};
    const field = (sel) => { const el = document.querySelector(sel); if (!el) return null; const labels = el.labels ? [...el.labels].map((l) => (l.innerText || '').trim()) : []; return { visible: vis(el), labels, labeled: labels.length > 0 || Boolean(el.getAttribute('aria-label')) }; };
    const submit = document.querySelector('#login-submit');
    const chromeVisible = ['#app-bar', '#nav-drawer', '#nav-rail', '#nav-bar'].filter((sel) => { const el = document.querySelector(sel); return el && vis(el); });
    const navLinks = [...document.querySelectorAll('nav a[data-nav]')].filter(vis).length;
    return {
      form: vis(document.querySelector('#login-form')),
      username: field('#login-username'), password: field('#login-password'),
      submit: submit ? { visible: vis(submit), text: (submit.innerText || '').trim() } : null,
      chromeVisible, navLinks,
      title: (document.querySelector('#auth-title')?.innerText || '').trim(),
    };
  })()`);
  return [
    chk('login-form', info.form && info.submit && info.submit.visible, `form=${info.form} submit="${info.submit?.text}"`),
    chk('login-labeled-fields', Boolean(info.username?.visible && info.username?.labeled && info.password?.visible && info.password?.labeled), `username=${J(info.username)} password=${J(info.password)}`),
    chk('auth-chrome-hidden', info.navLinks === 0 && info.chromeVisible.length === 0, `nav links visible=${info.navLinks} chrome visible=${J(info.chromeVisible)}`),
    chk('login-heading', /sign in|login|welcome/i.test(info.title), `auth title="${info.title}"`),
  ];
}

/** Wrong-password error state, then real UI login as admin → /watch/home. */
export async function runLoginFlow(page, ctx) {
  const checks = [];
  await page.setViewport(1280, 800);
  await page.setTheme('dark');
  await page.navigate(`${ctx.baseUrl}/login`);
  await page.waitForExpression("(() => { const f = document.querySelector('#login-form'); return !!f && f.getBoundingClientRect().width > 0; })()", { timeoutMs: 9000, label: 'login form' });
  await page.focusSelector('#login-username');
  await page.insertText(ctx.ids.admin.username);
  await page.focusSelector('#login-password');
  await page.insertText('definitely-wrong-password');
  page.beginCapture();
  const clickWrong = await page.clickSelector('#login-submit');
  const errWait = await page.waitForExpression("(() => { const e = document.querySelector('#login-form-error'); if (!e) return false; const cs = getComputedStyle(e); const r = e.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; })()", { timeoutMs: 7000, label: 'login error alert' });
  await sleep(350);
  const errState = await page.evaluate(`(() => {
    const vis = ${VIS_FN};
    const e = document.querySelector('#login-form-error');
    const btn = document.querySelector('#login-submit');
    const text = e ? (e.innerText || '').trim() : '';
    return {
      errorVisible: vis(e), role: e ? e.getAttribute('role') || (e.closest('[role="alert"]') ? 'alert-parent' : '') : '',
      text, pathname: location.pathname,
      buttonDisabled: btn ? Boolean(btn.disabled) : null, buttonBusy: btn ? btn.getAttribute('aria-busy') : null,
    };
  })()`);
  const wrongProblems = page.collectProblems({ expect404: ['/api/v1/auth/login'] });
  checks.push(chk('login-submit-click', clickWrong.ok, clickWrong.ok ? `clicked at ${clickWrong.x},${clickWrong.y}` : clickWrong.reason || 'click failed'));
  checks.push(chk('login-error-alert', errWait.ok && errState.errorVisible && /role="alert"|alert/.test(errState.role || '') && errState.text.length > 0, `visible=${errState.errorVisible} role="${errState.role}" text="${errState.text}"`));
  checks.push(chk('login-stays-on-page', errState.pathname === '/login', `pathname=${errState.pathname}`));
  checks.push(chk('login-wrong-creds-no-js-errors', wrongProblems.length === 0, wrongProblems.length ? wrongProblems.map((p) => p.text || p.kind).slice(0, 3).join(' || ') : 'only the expected 401 response'));

  // Now log in with the correct admin password via the real form.
  await page.evaluate(`(() => { const p = document.querySelector('#login-password'); if (!p) return false; p.value = ''; p.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
  await page.focusSelector('#login-password');
  await page.insertText(ctx.ids.admin.password);
  await sleep(120);
  page.beginCapture();
  const clickRight = await page.clickSelector('#login-submit');
  const redirected = await page.waitForExpression("location.pathname === '/watch/home'", { timeoutMs: 12000, label: 'login redirect /watch/home' });
  await sleep(600);
  const after = await page.evaluate(`(() => ({
    pathname: location.pathname,
    formPresent: (() => { const f = document.querySelector('#login-form'); return !!f && getComputedStyle(f).display !== 'none' && f.getBoundingClientRect().width > 0; })(),
    shellHidden: document.querySelector('#app-shell')?.getAttribute('data-chrome') === 'hidden',
    viewRootChildren: document.querySelector('#view-root')?.children.length || 0,
    text: (document.querySelector('#main-content')?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 120),
    auth: (() => { const s = document.querySelector('#app-shell'); const n = document.querySelector('#nav-drawer'); return { navVisible: !!n && getComputedStyle(n).display !== 'none' && n.getBoundingClientRect().width > 0 }; })(),
  }))()`);
  const loginProblems = page.collectProblems({});
  checks.push(chk('login-submit-click-valid', clickRight.ok, clickRight.ok ? 'clicked' : clickRight.reason || 'click failed'));
  checks.push(chk('login-redirects-home', redirected.ok && after.pathname === '/watch/home' && !after.formPresent && after.viewRootChildren > 0, `pathname=${after.pathname} formPresent=${after.formPresent} viewChildren=${after.viewRootChildren} text="${after.text}"`));
  checks.push(chk('login-no-js-errors', loginProblems.length === 0, loginProblems.length ? loginProblems.map((p) => p.text || p.kind).slice(0, 3).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// `/` global search shortcut (on /watch/home and /read/home)
// ---------------------------------------------------------------------------
export async function runShortcutAudit(page, ctx) {
  const runs = [];
  await page.setViewport(1280, 800);
  await page.setTheme('dark');
  for (const routeId of ['watch-home', 'read-home']) {
    const route = ctx.config.routes.find((r) => r.id === routeId);
    const { path } = resolveRoutePath(route, ctx.ids);
    const checks = [];
    page.beginCapture();
    let navError = '';
    try {
      await page.navigate(`${ctx.baseUrl}${path}`);
    } catch (error) {
      navError = error.message;
    }
    const ready = navError ? { ok: false } : await page.waitForExpression(readinessFor(route, ctx.ids).expr, { timeoutMs: 9000, label: `${routeId} ready` });
    await sleep(ctx.config.browser.settleMs);
    if (!navError && ready.ok) {
      await page.evaluate('(() => { if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); return true; })()');
      await page.pressKey('Slash');
      await sleep(320);
      const focused = await page.evaluate(`(() => { const a = document.activeElement; const input = document.querySelector('#global-search-input'); return { activeId: a ? a.id : '', activeTag: a ? a.tagName : '', isSearch: a === input || (a && input && input.contains(a)), visible: input ? (() => { const cs = getComputedStyle(input); const r = input.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0; })() : false }; })()`);
      checks.push(chk('slash-focuses-search', focused.isSearch && focused.activeId === 'global-search-input' && focused.visible, `active=${focused.activeTag}#${focused.activeId} visible=${focused.visible}`));

      // Pressing `/` inside the search input must type a slash, not steal focus.
      const before = await page.evaluate("document.querySelector('#global-search-input')?.value ?? null");
      await page.pressKey('Slash');
      await sleep(250);
      const typed = await page.evaluate(`(() => { const a = document.activeElement; const input = document.querySelector('#global-search-input'); return { activeId: a ? a.id : '', isSearch: a === input, value: input ? input.value : null }; })()`);
      checks.push(chk('slash-in-input-types', typed.isSearch && typed.activeId === 'global-search-input' && typeof typed.value === 'string' && typed.value.includes('/'), `active=#${typed.activeId} value=${J(typed.value)} before=${J(before)}`));
      await page.evaluate("(() => { const i = document.querySelector('#global-search-input'); if (i) { i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); } if (document.activeElement && document.activeElement.blur) document.activeElement.blur(); return true; })()");
      const problems = page.collectProblems({});
      checks.push(chk('shortcut-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 3).join(' || ') : 'clean'));
    } else {
      checks.push(chk('shortcut-page-ready', false, navError || 'home page did not become ready'));
    }
    runs.push({ route: routeId, viewport: '1280x800', theme: 'dark', checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) });
  }
  return runs;
}

// ---------------------------------------------------------------------------
// Dialogs: native <dialog> focus trap + Escape close + focus restore
// ---------------------------------------------------------------------------
async function dialogSnapshot(page) {
  return page.evaluate(`(() => {
    const d = document.querySelector('dialog[open]');
    if (!d) return { open: false, activeId: document.activeElement ? document.activeElement.id : '' };
    const a = document.activeElement;
    return {
      open: true, inside: Boolean(a && d.contains(a)), active: a ? a.tagName.toLowerCase() + (a.id ? '#' + a.id : '') : 'none',
      text: (d.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 120), id: d.id || '',
    };
  })()`);
}

async function dialogTrapChecks(page, { triggerSelector, label }) {
  const checks = [];
  let click = await page.clickSelector(triggerSelector);
  if (!click.ok) {
    // Retry once after a short settle (view may still be wiring listeners).
    await sleep(400);
    click = await page.clickSelector(triggerSelector);
  }
  checks.push(chk(`${label}-opens`, click.ok, click.ok ? `clicked ${triggerSelector}` : click.reason || 'click failed'));
  if (!click.ok) return checks;
  const opened = await page.waitForExpression("!!document.querySelector('dialog[open]')", { timeoutMs: 4000, label: `${label} dialog` });
  await sleep(200);
  const first = await dialogSnapshot(page);
  checks.push(chk(`${label}-focus-inside`, opened.ok && first.open && first.inside, `open=${first.open} active=${first.active} inside=${first.inside} text="${first.text}"`));
  let trapOk = true;
  const trail = [];
  for (let i = 0; i < 10; i += 1) {
    await page.pressKey('Tab');
    const snap = await dialogSnapshot(page);
    trail.push(snap.active);
    if (!snap.open || !snap.inside) {
      trapOk = false;
      break;
    }
  }
  for (let i = 0; i < 3 && trapOk; i += 1) {
    await page.pressKey('Tab', { modifiers: 8 });
    const snap = await dialogSnapshot(page);
    trail.push(`shift:${snap.active}`);
    if (!snap.open || !snap.inside) {
      trapOk = false;
      break;
    }
  }
  checks.push(chk(`${label}-focus-trap`, trapOk && opened.ok, trapOk ? `focus stayed in dialog across 13 tab stops: ${trail.slice(0, 8).join(' -> ')}…` : `focus escaped dialog: ${trail.join(' -> ')}`));
  await page.pressKey('Escape');
  const closed = await page.waitForExpression("!document.querySelector('dialog[open]')", { timeoutMs: 3500, label: `${label} dialog closed` });
  await sleep(250);
  const restored = await page.evaluate(`(() => { const a = document.activeElement; return { id: a ? a.id : '', tag: a ? a.tagName.toLowerCase() : '', matches: a ? a.matches(${J(triggerSelector)}) : false }; })()`);
  checks.push(chk(`${label}-escape-closes`, closed.ok && !(await dialogSnapshot(page)).open, closed.ok ? 'closed' : 'dialog still open after Escape'));
  checks.push(chk(`${label}-focus-restored`, restored.matches || restored.id === triggerSelector.replace(/^#/, ''), `active=${restored.tag}#${restored.id} expected=${triggerSelector}`));
  return checks;
}

export async function runDialogAudit(page, ctx) {
  const checks = [];
  await page.setViewport(1280, 800);
  await page.setTheme('dark');
  page.beginCapture();

  // Primary: /settings/api-keys create-key dialog.
  const apiKeysRoute = ctx.config.routes.find((r) => r.id === 'settings-api-keys');
  await page.navigate(`${ctx.baseUrl}${resolveRoutePath(apiKeysRoute, ctx.ids).path}`);
  await page.waitForExpression(readinessFor(apiKeysRoute, ctx.ids).expr, { timeoutMs: 9000, label: 'api keys page' });
  await sleep(ctx.config.browser.settleMs);
  const hasCreate = await page.evaluate("!!document.querySelector('#api-key-create')");
  if (hasCreate) {
    checks.push(...(await dialogTrapChecks(page, { triggerSelector: '#api-key-create', label: 'api-key-create-dialog' })));
    // End-to-end: create "Audit key" with defaults, verify one-time token, then revoke it.
    try {
      await page.clickSelector('#api-key-create');
      await page.waitForExpression("!!document.querySelector('dialog[open] #api-key-name')", { timeoutMs: 4000, label: 'create key form' });
      await page.focusSelector('#api-key-name');
      await page.insertText('Audit key');
      await sleep(120);
      const submit = await page.clickSelector('#api-key-create-submit');
      const secretShown = await page.waitForExpression("(() => { const s = document.querySelector('#api-key-secret'); const done = document.querySelector('#api-key-secret-done'); return !!s && !!done && s.value.startsWith('vnd_'); })()", { timeoutMs: 8000, label: 'one-time secret dialog' });
      const secretInfo = await page.evaluate(`(() => { const s = document.querySelector('#api-key-secret'); const done = document.querySelector('#api-key-secret-done'); const list = document.querySelector('#api-keys-list-host')?.innerText || ''; const token = s ? s.value : ''; return { tokenPrefix: token.slice(0, 10), tokenLen: token.length, doneText: done ? (done.innerText || '').trim() : '', tokenLeakedToList: Boolean(token) && list.includes(token) }; })()`);
      checks.push(chk('api-key-create-flow', submit.ok && secretShown.ok && secretInfo.tokenLen > 12 && !secretInfo.tokenLeakedToList, `submit=${submit.ok} secretShown=${secretShown.ok} tokenLen=${secretInfo.tokenLen} prefix=${secretInfo.tokenPrefix} leakedToList=${secretInfo.tokenLeakedToList}`));
      await page.clickSelector('#api-key-secret-done');
      await page.waitForExpression("!document.querySelector('dialog[open]')", { timeoutMs: 4000, label: 'secret dialog closed' });
      const rowWait = await page.waitForExpression(`(() => [...document.querySelectorAll('li.api-key-item')].some((li) => (li.querySelector('.api-key-name')?.innerText || '').trim() === 'Audit key'))()`, { timeoutMs: 7000, label: 'new key row' });
      const createdRow = await page.evaluate(`(() => { const li = [...document.querySelectorAll('li.api-key-item')].find((r) => (r.querySelector('.api-key-name')?.innerText || '').trim() === 'Audit key'); const host = document.querySelector('#api-keys-list-host')?.innerText || ''; return { found: !!li, id: li ? li.getAttribute('data-key-id') : null, leaked: host.includes('vnd_') && host.includes('Audit key') && /vnd_[A-Za-z0-9_-]{24,}/.test(host) }; })()`);
      checks.push(chk('api-key-row-appears', rowWait.ok && createdRow.found && createdRow.id, `row=${createdRow.found} id=${createdRow.id} tokenStillInList=${createdRow.leaked}`));
      if (createdRow.id) {
        const revoke = await page.clickSelector(`li.api-key-item[data-key-id="${createdRow.id}"] [data-action="revoke-api-key"]`);
        const confirmOpen = await page.waitForExpression("!!document.querySelector('dialog[open]')", { timeoutMs: 4000, label: 'revoke confirm dialog' });
        const confirmClick = await page.clickByText('revoke key', { scope: 'dialog[open]' });
        const removed = await page.waitForExpression(`(() => ![...document.querySelectorAll('li.api-key-item')].some((li) => (li.querySelector('.api-key-name')?.innerText || '').trim() === 'Audit key'))()`, { timeoutMs: 7000, label: 'revoked key row gone' });
        checks.push(chk('api-key-revoke-flow', revoke.ok && confirmOpen.ok && confirmClick.ok && removed.ok, `revokeClick=${revoke.ok} confirmDialog=${confirmOpen.ok} confirmClick=${confirmClick.ok} rowGone=${removed.ok}`));
        await page.waitForExpression("!document.querySelector('dialog[open]')", { timeoutMs: 3000 }).catch(() => {});
      }
    } catch (error) {
      checks.push(chk('api-key-create-flow', false, `unexpected: ${truncate(error.message, 300)}`));
    }
  } else {
    checks.push(chk('api-key-create-trigger-present', false, '#api-key-create not found on /settings/api-keys'));
  }

  // Fallback / extra: /admin/libraries add-library dialog (+ form labels).
  try {
    const libRoute = ctx.config.routes.find((r) => r.id === 'admin-libraries');
    await page.navigate(`${ctx.baseUrl}${resolveRoutePath(libRoute, ctx.ids).path}`);
    await page.waitForExpression("!!document.querySelector('#admin-add-library') && document.querySelectorAll('tr[data-library-id]').length >= 1", { timeoutMs: 9000, label: 'admin libraries' });
    await sleep(ctx.config.browser.settleMs);
    checks.push(...(await dialogTrapChecks(page, { triggerSelector: '#admin-add-library', label: 'admin-library-dialog' })));
    // Reopen to verify the form fields are labeled and bound.
    await page.clickSelector('#admin-add-library');
    const formOk = await page.waitForExpression("(() => { const f = document.querySelector('#library-form'); return !!f && !!f.querySelector('input[name=\"name\"]') && !!f.querySelector('input[name=\"root_path\"]'); })()", { timeoutMs: 4000, label: 'library form' });
    const fields = await page.evaluate(`(() => {
      const f = document.querySelector('#library-form'); if (!f) return null;
      const info = (sel) => { const el = f.querySelector(sel); if (!el) return null; const labels = el.labels ? [...el.labels].map((l) => (l.innerText || '').trim()) : []; return { labeled: labels.length > 0 || Boolean(el.getAttribute('aria-label')), labels }; };
      const ids = { name: info('input[name="name"]'), root: info('input[name="root_path"]'), space: info('select[name="space"]'), kind: info('select[name="kind"]') };
      const cancel = f.querySelector('#library-cancel') || [...f.querySelectorAll('button')].find((b) => /cancel/i.test(b.innerText || ''));
      return { ids, cancel: cancel ? (cancel.innerText || '').trim() : '' };
    })()`);
    checks.push(chk('library-form-fields', formOk.ok && fields && fields.ids.name?.labeled && fields.ids.root?.labeled && fields.ids.space?.labeled && fields.ids.kind?.labeled && /cancel/i.test(fields.cancel || ''), fields ? `labeled name=${fields.ids.name?.labeled} root=${fields.ids.root?.labeled} space=${fields.ids.space?.labeled} kind=${fields.ids.kind?.labeled} cancel="${fields.cancel}"` : 'form missing'));
    await page.pressKey('Escape');
    await page.waitForExpression("!document.querySelector('dialog[open]')", { timeoutMs: 3000 }).catch(() => {});
  } catch (error) {
    checks.push(chk('admin-library-dialog', false, `unexpected: ${truncate(error.message, 300)}`));
  }

  const problems = page.collectProblems({});
  checks.push(chk('dialogs-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// /settings theme controls switch html[data-theme] + localStorage
// ---------------------------------------------------------------------------
export async function runThemeSettingsAudit(page, ctx) {
  const checks = [];
  await page.setViewport(1280, 800);
  await page.setTheme('dark');
  page.beginCapture();
  await page.navigate(`${ctx.baseUrl}/settings`);
  const ready = await page.waitForExpression("!!document.querySelector('#settings-theme-dark, input[name=\"theme-preference\"]')", { timeoutMs: 9000, label: 'settings theme controls' });
  await sleep(ctx.config.browser.settleMs);
  if (!ready.ok) {
    checks.push(chk('settings-theme-switch', false, 'theme controls never rendered'));
    return { checks, failed: [{ id: 'settings-theme-switch', detail: 'theme controls never rendered' }] };
  }
  const state = () => page.evaluate("({ dataTheme: document.documentElement.getAttribute('data-theme'), dataAppearance: document.documentElement.getAttribute('data-appearance'), stored: (() => { try { return localStorage.getItem('vundabar.theme'); } catch (e) { return null; } })() })");
  const before = await state();
  const clickRadio = async (value) => {
    const label = await page.clickSelector(`label[for="settings-theme-${value}"], #settings-theme-${value}`);
    if (label.ok) return label.ok;
    return page.evaluate(`(() => { const el = document.querySelector('#settings-theme-${value}'); if (!el) return false; el.click(); return true; })()`);
  };
  await clickRadio('light');
  await sleep(450);
  const light = await state();
  await clickRadio('dark');
  await sleep(450);
  const dark = await state();
  await clickRadio('auto');
  await sleep(450);
  const auto = await state();
  await clickRadio('dark');
  await sleep(300);
  checks.push(chk('settings-theme-light', light.dataTheme === 'light' && light.stored === 'light', `before=${J(before)} → ${J(light)}`));
  checks.push(chk('settings-theme-dark', dark.dataTheme === 'dark' && dark.stored === 'dark', `${J(dark)}`));
  checks.push(chk('settings-theme-auto', auto.stored === 'auto' && auto.dataAppearance === 'auto' && ['dark', 'light'].includes(auto.dataTheme), `${J(auto)}`));
  const problems = page.collectProblems({});
  checks.push(chk('settings-theme-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 3).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// Player: invariant load, play, back → scroll restore, Escape exit
// ---------------------------------------------------------------------------
export async function runPlayerAudit(page, ctx) {
  const checks = [];
  const film = ctx.ids.watch?.film;
  if (!film) return { checks: [chk('player-flow', false, 'no film id discovered')], failed: [{ id: 'player-flow', detail: 'no film id' }] };
  const itemRoute = ctx.config.routes.find((r) => r.id === 'watch-item');
  const playRoute = ctx.config.routes.find((r) => r.id === 'watch-play');
  const itemPath = resolveRoutePath(itemRoute, ctx.ids).path;
  const playPath = resolveRoutePath(playRoute, ctx.ids).path;
  await page.setViewport(360, 800);
  await page.setTheme('dark');
  page.beginCapture();
  await page.navigate(`${ctx.baseUrl}${itemPath}`);
  const itemReady = await page.waitForExpression(readinessFor(itemRoute, ctx.ids).expr, { timeoutMs: 9000, label: 'watch item ready' });
  await sleep(ctx.config.browser.settleMs);
  if (!itemReady.ok) {
    checks.push(chk('player-back-scroll-restore', false, 'watch item detail did not render; cannot test player exit'));
    return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
  }
  const scrollInfo = await page.evaluate(`(() => { const max = Math.max(0, document.documentElement.scrollHeight - window.innerHeight); const target = Math.min(360, max); window.scrollTo(0, target); return { max, target, scrollY: window.scrollY }; })()`);
  await sleep(250);
  const beforeY = await page.evaluate('window.scrollY');
  const playClick = await page.clickSelector(`#watch-play, a[href="/watch/play/${film.id}"]`);
  const inPlayer = await page.waitForExpression("location.pathname.startsWith('/watch/play/')", { timeoutMs: 6000, label: 'player route' });
  const videoReady = inPlayer.ok ? await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); return !!v && v.readyState >= 1 && Number.isFinite(v.duration) && v.duration > 0; })()", { timeoutMs: 9000, label: 'video ready' }) : { ok: false };
  await sleep(400);
  // Click play: with clamped resume (20s seed on a 1.5s fixture) playback may
  // start near the end and finish quickly; accept playing / currentTime>0 / ended.
  let playResult = { ok: false, detail: 'not attempted' };
  if (videoReady.ok) {
    const playBtn = await page.clickSelector('#player-play');
    await sleep(750);
    const v = await page.evaluate("(() => { const v = document.querySelector('#video-el'); return v ? { paused: v.paused, ended: v.ended, currentTime: v.currentTime, readyState: v.readyState } : null; })()");
    playResult = { ok: Boolean(v && (v.currentTime > 0 || !v.paused || v.ended)), detail: `${J(v)} playClick=${playBtn.ok}` };
    checks.push(chk('player-play-starts', playResult.ok, playResult.detail));
  } else {
    checks.push(chk('player-play-starts', false, 'video never became ready'));
  }
  await sleep(350);
  // Exit via #player-back; assert URL + scroll restoration.
  const backClick = await page.clickSelector('#player-back');
  const returned = await page.waitForExpression(`location.pathname === ${J(itemPath)}`, { timeoutMs: 7000, label: 'back to item detail' });
  let restoredY = -1;
  if (returned.ok) {
    const started = Date.now();
    while (Date.now() - started < 3500) {
      restoredY = await page.evaluate('window.scrollY');
      if (Math.abs(restoredY - beforeY) <= ctx.config.thresholds.scrollRestoreTolerancePx) break;
      await sleep(150);
    }
  }
  const tol = ctx.config.thresholds.scrollRestoreTolerancePx;
  checks.push(chk('player-back-url', inPlayer.ok && returned.ok, `inPlayer=${inPlayer.ok} backClick=${backClick.ok} returned=${returned.ok} pathname=${(await page.location()).pathname}`));
  checks.push(chk('player-back-scroll-restore', returned.ok && Math.abs(restoredY - beforeY) <= tol, `beforeY=${beforeY} afterY=${restoredY} tolerance=${tol}px (scrollable max=${scrollInfo.max})`));
  await sleep(300);
  // Escape also exits the player (from a fresh entry) when no dialog/menu is open.
  if (returned.ok) {
    const again = await page.clickSelector(`#watch-play, a[href="/watch/play/${film.id}"]`);
    const inPlayer2 = await page.waitForExpression("location.pathname.startsWith('/watch/play/')", { timeoutMs: 6000, label: 'player route (escape)' });
    if (again.ok && inPlayer2.ok) {
      await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); return !!v && v.readyState >= 1; })()", { timeoutMs: 6000 }).catch(() => {});
      await sleep(400);
      await page.pressKey('Escape');
      const exited = await page.waitForExpression(`location.pathname === ${J(itemPath)}`, { timeoutMs: 5000, label: 'escape exits player' });
      checks.push(chk('player-escape-exits', exited.ok, exited.ok ? 'Escape returned to item detail' : `pathname=${(await page.location()).pathname}`));
    } else {
      checks.push(chk('player-escape-exits', false, `could not re-enter player (playClick=${again.ok}, inPlayer=${inPlayer2.ok})`));
    }
  }
  const problems = page.collectProblems({});
  checks.push(chk('player-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// Readers: CBZ page turns (+ `]`/`[`), novel next + translation toggle
// ---------------------------------------------------------------------------
async function indicatorText(page) {
  return page.evaluate("(document.querySelector('#reader-page-indicator')?.innerText || '').replace(/\\s+/g, ' ').trim()");
}

export async function runReaderAudit(page, ctx) {
  const checks = [];
  const cbz = ctx.ids.read?.cbz;
  const epub = ctx.ids.read?.epub;
  await page.setViewport(1280, 800);
  await page.setTheme('dark');

  if (cbz) {
    page.beginCapture();
    await page.navigate(`${ctx.baseUrl}/read/open/${cbz.id}`);
    const cbzRoute = ctx.config.routes.find((r) => r.id === 'read-open-cbz');
    const ready = await page.waitForExpression(readinessFor(cbzRoute, ctx.ids).expr, { timeoutMs: 10000, label: 'cbz reader ready' });
    await sleep(500);
    if (ready.ok) {
      const parsePage = (text) => {
        const m = String(text || '').match(/(\d+)\s*\/\s*(\d+)/);
        return m ? { page: Number(m[1]), total: Number(m[2]) } : null;
      };
      // Progress was seeded on page_idx 1, so the reader may resume at page 2
      // of 3; assertions are relative to the actual starting page.
      const first = await indicatorText(page);
      const p0 = parsePage(first);
      const nextClick = await page.clickSelector('#reader-next');
      await sleep(600);
      const second = await indicatorText(page);
      const p1 = parsePage(second);
      const prevClick = await page.clickSelector('#reader-prev');
      await sleep(600);
      const third = await indicatorText(page);
      const p2 = parsePage(third);
      checks.push(chk('cbz-next-button-advances', nextClick.ok && p0 && p1 && p1.page === p0.page + 1 && p1.total === 3, `indicator "${first}" → clickNext=${nextClick.ok} → "${second}"`));
      checks.push(chk('cbz-prev-button-returns', prevClick.ok && p2 && p2.page === p0.page, `indicator "${second}" → clickPrev=${prevClick.ok} → "${third}"`));
      await page.pressKey('BracketRight');
      await sleep(650);
      const afterKeyNext = await indicatorText(page);
      const p3 = parsePage(afterKeyNext);
      checks.push(chk('cbz-keyboard-bracket-next', p3 && p3.page === p0.page + 1, `pressed ] → "${afterKeyNext}"`));
      await page.pressKey('BracketLeft');
      await sleep(650);
      const afterKeyPrev = await indicatorText(page);
      const p4 = parsePage(afterKeyPrev);
      checks.push(chk('cbz-keyboard-bracket-prev', p4 && p4.page === p0.page, `pressed [ → "${afterKeyPrev}"`));
    } else {
      checks.push(chk('cbz-reader-interactions', false, 'CBZ reader did not become ready for page turns'));
    }
    const cbzProblems = page.collectProblems({ expect404: cbz ? [`/api/v1/read/works/${cbz.id}`] : [] });
    checks.push(chk('cbz-no-js-errors', cbzProblems.length === 0, cbzProblems.length ? cbzProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  } else {
    checks.push(chk('cbz-reader-interactions', false, 'no CBZ work id discovered'));
  }

  if (epub) {
    page.beginCapture();
    await page.navigate(`${ctx.baseUrl}/read/open/${epub.id}`);
    const epubRoute = ctx.config.routes.find((r) => r.id === 'read-open-epub');
    const ready = await page.waitForExpression(readinessFor(epubRoute, ctx.ids).expr, { timeoutMs: 10000, label: 'epub reader ready' });
    const toggleReady = ready.ok ? await page.waitForExpression("(() => { const t = document.querySelector('#reader-translate-toggle'); if (!t || t.hidden) return false; const r = t.getBoundingClientRect(); return r.width > 0 && getComputedStyle(t).display !== 'none'; })()", { timeoutMs: 6000, label: 'translate toggle' }) : { ok: false };
    await sleep(450);
    if (ready.ok && toggleReady.ok) {
      const before = await page.evaluate("({ text: (document.querySelector('#novel-content')?.innerText || '').slice(0, 4000), pressed: document.querySelector('#reader-translate-toggle')?.getAttribute('aria-pressed'), label: (document.querySelector('#reader-translate-toggle')?.innerText || '').trim() })");
      const toggleClick = await page.clickSelector('#reader-translate-toggle');
      const translatedWait = await page.waitForExpression("(document.querySelector('#novel-content')?.innerText || '').includes('[translated]')", { timeoutMs: 6000, label: 'translated content' });
      await sleep(350);
      const translated = await page.evaluate("({ text: (document.querySelector('#novel-content')?.innerText || '').slice(0, 4000), pressed: document.querySelector('#reader-translate-toggle')?.getAttribute('aria-pressed'), label: (document.querySelector('#reader-translate-toggle')?.innerText || '').trim(), ind: (document.querySelector('#reader-page-indicator')?.innerText || '').trim() })");
      const backClick = await page.clickSelector('#reader-translate-toggle');
      const originalWait = await page.waitForExpression("(() => { const t = document.querySelector('#novel-content')?.innerText || ''; return !t.includes('[translated]') && (t.includes('The Beginning') || t.includes('Chapter 1')); })()", { timeoutMs: 6000, label: 'original content restored' });
      await sleep(300);
      const restored = await page.evaluate("({ pressed: document.querySelector('#reader-translate-toggle')?.getAttribute('aria-pressed'), label: (document.querySelector('#reader-translate-toggle')?.innerText || '').trim(), hasTranslated: (document.querySelector('#novel-content')?.innerText || '').includes('[translated]') })");
      checks.push(chk('novel-translate-toggle-on', toggleClick.ok && translatedWait.ok && before.pressed === 'false' && translated.pressed === 'true' && /translated/i.test(translated.label || '') && !before.text.includes('[translated]'), `before pressed=${before.pressed} label="${before.label}" → click=${toggleClick.ok} → pressed=${translated.pressed} label="${translated.label}" marker=${translatedWait.ok}`));
      checks.push(chk('novel-translate-toggle-off', backClick.ok && originalWait.ok && restored.pressed === 'false' && !restored.hasTranslated && /original/i.test(restored.label || ''), `click=${backClick.ok} → pressed=${restored.pressed} label="${restored.label}" originalRestored=${originalWait.ok} hasTranslated=${restored.hasTranslated}`));
      // Page/chapter turn on the novel reader.
      const indBefore = await indicatorText(page);
      const nextClick = await page.clickSelector('#reader-next');
      await sleep(800);
      const indAfter = await indicatorText(page);
      const contentChanged = await page.evaluate(`(() => { const t = document.querySelector('#novel-content')?.innerText || ''; return !t.includes('The Beginning') || t.length > 0; })()`);
      checks.push(chk('novel-next-advances', nextClick.ok && indAfter !== indBefore && indAfter.length > 0, `indicator "${indBefore}" → clickNext=${nextClick.ok} → "${indAfter}"`));
    } else {
      checks.push(chk('novel-reader-interactions', false, `reader ready=${ready.ok} translateToggle=${toggleReady.ok}`));
    }
    const epubProblems = page.collectProblems({ expect404: epub ? [`/api/v1/read/works/${epub.id}`] : [] });
    checks.push(chk('novel-no-js-errors', epubProblems.length === 0, epubProblems.length ? epubProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  } else {
    checks.push(chk('novel-reader-interactions', false, 'no EPUB work id discovered'));
  }
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// AO3: hub interactive search + work detail → Read locally opens reader
// ---------------------------------------------------------------------------
export async function runAo3Audit(page, ctx) {
  const checks = [];
  await page.setViewport(1280, 800);
  await page.setTheme('dark');
  page.beginCapture();
  await page.navigate(`${ctx.baseUrl}/read/ao3`);
  const ready = await page.waitForExpression("(() => { const s = document.querySelector('#ao3-session'); const i = document.querySelector('#ao3-search-input'); return !!s && !!i && (i.getBoundingClientRect().width > 0); })()", { timeoutMs: 9000, label: 'ao3 hub' });
  await sleep(700);
  if (ready.ok) {
    const session = await page.evaluate("(() => { const s = document.querySelector('#ao3-session'); return { auth: s?.getAttribute('data-authenticated'), text: (s?.innerText || '').replace(/\\s+/g, ' ').slice(0, 100) }; })()");
    checks.push(chk('ao3-hub-session-authenticated', session.auth === 'true', `data-authenticated=${session.auth} text="${session.text}"`));
    await page.focusSelector('#ao3-search-input');
    await page.evaluate("(() => { const i = document.querySelector('#ao3-search-input'); if (i) { i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); } return true; })()");
    await page.insertText('Mock');
    await sleep(150);
    let submitted = await page.clickSelector('#ao3-search-submit');
    if (!submitted.ok) {
      await page.pressKey('Enter');
      submitted = { ok: true, reason: 'Enter fallback' };
    }
    const results = await page.waitForExpression("(() => document.querySelectorAll('.ao3-work-card').length >= 1 && (document.querySelector('#main-content')?.innerText || '').includes('Mock AO3 Work'))()", { timeoutMs: 10000, label: 'ao3 search results' });
    await sleep(350);
    const cards = await page.evaluate("[...document.querySelectorAll('.ao3-work-card')].map((c) => (c.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 80))");
    checks.push(chk('ao3-hub-search', submitted.ok && results.ok && cards.length >= 1, `submitted=${submitted.ok} results=${results.ok} cards=${cards.length} [${cards.slice(0, 2).join(' | ')}]`));
  } else {
    checks.push(chk('ao3-hub-search', false, 'AO3 hub did not render session + search input'));
  }

  // Work detail → "Read locally" opens the imported local work in the reader.
  const localId = ctx.ids.ao3?.localWorkId;
  await page.navigate(`${ctx.baseUrl}/read/ao3/work/${ctx.ids.ao3?.remoteId || '12345'}`);
  const workReady = await page.waitForExpression("(() => { const t = document.querySelector('#main-content')?.innerText || ''; return t.includes('Mock AO3 Work') && !!document.querySelector('#ao3-import'); })()", { timeoutMs: 10000, label: 'ao3 work detail' });
  await sleep(ctx.config.browser.settleMs);
  if (workReady.ok) {
    const click = await page.clickSelector('#ao3-import');
    const navigated = await page.waitForExpression(`location.pathname === '/read/open/${localId}'`, { timeoutMs: 8000, label: 'ao3 local reader route' });
    const readerReady = navigated.ok ? await page.waitForExpression("(() => { const s = document.querySelector('#reader-stage'); const t = (document.querySelector('#novel-content')?.innerText || s?.innerText || '') + ' ' + (document.querySelector('#main-content')?.innerText || ''); return !!s && t.length > 60 && /Mock chapter one|Mock Beginning|Mock AO3 Work/i.test(t); })()", { timeoutMs: 10000, label: 'ao3 local reader content' }) : { ok: false };
    await sleep(350);
    const readerText = await page.evaluate("((document.querySelector('#novel-content')?.innerText || document.querySelector('#reader-stage')?.innerText || '')).replace(/\\s+/g, ' ').slice(0, 160)");
    checks.push(chk('ao3-import-opens-reader', click.ok && navigated.ok && readerReady.ok, `click=${click.ok} pathname=${(await page.location()).pathname} readerReady=${readerReady.ok} text="${readerText}"`));
  } else {
    checks.push(chk('ao3-import-opens-reader', false, 'AO3 work detail did not render #ao3-import'));
  }
  const problems = page.collectProblems({});
  checks.push(chk('ao3-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

// ---------------------------------------------------------------------------
// Admin flows: settings save, backup export + restore confirm dialog (cancel),
// task run + toggle round-trip
// ---------------------------------------------------------------------------
export async function runAdminAudit(page, ctx) {
  const checks = [];
  await page.setViewport(1280, 800);
  await page.setTheme('dark');

  // /admin/settings: save untouched defaults + backup export + restore dialog cancel.
  page.beginCapture();
  await page.navigate(`${ctx.baseUrl}/admin/settings`);
  const settingsReady = await page.waitForExpression("!!document.querySelector('#admin-settings-form') && !!document.querySelector('#admin-settings-save') && !!document.querySelector('#admin-backup-export')", { timeoutMs: 9000, label: 'admin settings' });
  await sleep(ctx.config.browser.settleMs);
  if (settingsReady.ok) {
    const saveClick = await page.clickSelector('#admin-settings-save');
    const saved = await page.waitForExpression("(() => { const t = (document.querySelector('#toast-region')?.innerText || ''); return /saved|updated/i.test(t); })()", { timeoutMs: 6000, label: 'settings saved toast' });
    await sleep(350);
    const saveState = await page.evaluate("({ pathname: location.pathname, alerts: [...document.querySelectorAll('#admin-settings-error, [role=\"alert\"]')].filter((a) => { const cs = getComputedStyle(a); const r = a.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && (a.innerText || '').trim().length > 0; }).map((a) => (a.innerText || '').trim().slice(0, 80)), toast: (document.querySelector('#toast-region')?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 100) })");
    checks.push(chk('admin-settings-save', saveClick.ok && saveState.pathname === '/admin/settings' && saveState.alerts.length === 0, `click=${saveClick.ok} pathname=${saveState.pathname} alerts=${J(saveState.alerts)} savedToast=${saved.ok} toast="${saveState.toast}"`));

    const exportClick = await page.clickSelector('#admin-backup-export');
    const rowWait = await page.waitForExpression("document.querySelectorAll('#admin-backup-list tr[data-backup-file], #admin-backup-list [data-backup-file]').length >= 1", { timeoutMs: 9000, label: 'backup row' });
    await sleep(350);
    const backupInfo = await page.evaluate(`(() => {
      const row = document.querySelector('#admin-backup-list tr[data-backup-file], #admin-backup-list [data-backup-file]');
      if (!row) return null;
      const dl = row.querySelector('a[download], a[href*="/admin/backup/download/"]');
      const restore = row.querySelector('[data-action="restore"]');
      return { file: row.getAttribute('data-backup-file'), downloadHref: dl ? dl.getAttribute('href') : null, restore: !!restore, text: (row.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 100) };
    })()`);
    checks.push(chk('admin-backup-export', exportClick.ok && rowWait.ok && Boolean(backupInfo?.downloadHref) && Boolean(backupInfo?.restore), `click=${exportClick.ok} row=${rowWait.ok} info=${J(backupInfo)}`));
    if (backupInfo?.restore) {
      const restoreClick = await page.clickSelector('#admin-backup-list tr[data-backup-file] [data-action="restore"], #admin-backup-list [data-backup-file] [data-action="restore"]');
      const dialogWait = await page.waitForExpression("!!document.querySelector('dialog[open]')", { timeoutMs: 4000, label: 'restore confirm dialog' });
      await sleep(200);
      const dialogText = await page.evaluate("(document.querySelector('dialog[open]')?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 140)");
      await page.pressKey('Escape');
      const closed = await page.waitForExpression("!document.querySelector('dialog[open]')", { timeoutMs: 3500, label: 'restore dialog closed' });
      await sleep(250);
      const restoredFocus = await page.evaluate("(() => { const a = document.activeElement; return { tag: a ? a.tagName.toLowerCase() : '', action: a ? a.getAttribute('data-action') : '' }; })()");
      checks.push(chk('admin-backup-restore-dialog', restoreClick.ok && dialogWait.ok && /validate|restore/i.test(dialogText), `restoreClick=${restoreClick.ok} dialog=${dialogWait.ok} text="${dialogText}"`));
      checks.push(chk('admin-backup-restore-escape', closed.ok && restoredFocus.action === 'restore', `closed=${closed.ok} focusAfterEscape=${J(restoredFocus)}`));
    }
  } else {
    checks.push(chk('admin-settings-save', false, 'admin settings form did not render'));
  }
  const settingsProblems = page.collectProblems({});
  checks.push(chk('admin-settings-no-js-errors', settingsProblems.length === 0, settingsProblems.length ? settingsProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));

  // /admin/tasks: run cache_cleanup and wait for a new run row; toggle round-trip.
  page.beginCapture();
  await page.navigate(`${ctx.baseUrl}/admin/tasks`);
  const tasksReady = await page.waitForExpression("document.querySelectorAll('tr[data-task-id]').length >= 3 && !!document.querySelector('#admin-task-runs')", { timeoutMs: 9000, label: 'admin tasks' });
  await sleep(ctx.config.browser.settleMs);
  if (tasksReady.ok) {
    const runBefore = await page.evaluate("document.querySelectorAll('#admin-task-runs tr[data-run-id], #admin-task-runs tbody tr').length");
    const runClick = await page.clickSelector('tr[data-task-kind="cache_cleanup"] [data-action="run"]');
    const runStarts = runClick.ok;
    let runRow = false;
    if (runStarts) {
      const started = Date.now();
      while (Date.now() - started < 10000) {
        const count = await page.evaluate("document.querySelectorAll('#admin-task-runs tr[data-run-id], #admin-task-runs tbody tr').length");
        if (count > runBefore) {
          runRow = true;
          break;
        }
        await sleep(300);
      }
    }
    const runsText = await page.evaluate("(document.querySelector('#admin-task-runs')?.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 160)");
    checks.push(chk('admin-task-run', runClick.ok && runRow, `runClick=${runClick.ok} runBefore=${runBefore} newRunRow=${runRow} text="${runsText}"`));

    const toggleState = async () => page.evaluate("(() => { const b = document.querySelector('tr[data-task-id] [data-action=\"toggle\"]'); if (!b) return null; return { key: b.closest('tr[data-task-id]')?.getAttribute('data-task-kind'), pressed: b.getAttribute('aria-pressed'), checked: b.checked ?? null, text: (b.innerText || '').trim().slice(0, 30) }; })()");
    const t0 = await toggleState();
    if (t0) {
      const c1 = await page.clickSelector('tr[data-task-id] [data-action="toggle"]');
      await sleep(900);
      const t1 = await toggleState();
      const c2 = await page.clickSelector('tr[data-task-id] [data-action="toggle"]');
      await sleep(900);
      const t2 = await toggleState();
      const flipped = t1 && t0.pressed !== null ? t1.pressed !== t0.pressed : Boolean(t1 && t0.checked !== t1.checked);
      const restored = t2 && (t0.pressed !== null ? t2.pressed === t0.pressed : t2.checked === t0.checked);
      checks.push(chk('admin-task-toggle', c1.ok && c2.ok && flipped && restored, `task=${t0.key} before=${J(t0)} after1=${J(t1)} after2=${J(t2)}`));
    } else {
      checks.push(chk('admin-task-toggle', false, 'no [data-action="toggle"] found'));
    }
  } else {
    checks.push(chk('admin-task-run', false, 'admin tasks table did not render'));
  }
  const taskProblems = page.collectProblems({});
  checks.push(chk('admin-tasks-no-js-errors', taskProblems.length === 0, taskProblems.length ? taskProblems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}
