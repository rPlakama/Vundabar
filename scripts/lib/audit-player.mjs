// Vundabar visual audit — Watch player interactive flow (direct play, HLS/MSE
// episode, Up Next, track picker, menus and keyboard/button activation).
//
// Driven by real CDP mouse/keyboard events against the audit fixtures.

import { check, sleep } from './audit-common.mjs';
import { readinessFor, resolveRoutePath } from './audit-expectations.mjs';

const chk = (id, ok, detail = '') => check(id, ok, detail);
const J = JSON.stringify;

const DEVICE_KEY = 'vnd.player.device.v1';
const EPISODE_READY = "(() => { const v = document.querySelector('#video-el'); const s = document.querySelector('#player-stage'); return !!v && v.readyState >= 1 && Number.isFinite(v.duration) && v.duration > 0 && !!s && !!s.dataset.tier && !!s.dataset.mode; })()";
const SNAPSHOT = `(() => {
  const s = document.querySelector('#player-stage');
  const v = document.querySelector('#video-el');
  if (!s || !v) return null;
  const device = (() => { try { return JSON.parse(localStorage.getItem(${J(DEVICE_KEY)}) || 'null'); } catch (e) { return null; } })();
  return {
    pathname: location.pathname,
    state: s.dataset.state || '',
    tier: s.dataset.tier || '',
    mode: s.dataset.mode || '',
    style: s.dataset.subtitleStyle || '',
    paused: v.paused,
    ended: v.ended,
    currentTime: Number(v.currentTime.toFixed(2)),
    duration: Number.isFinite(v.duration) ? Number(v.duration.toFixed(2)) : 0,
    width: v.videoWidth || 0,
    height: v.videoHeight || 0,
    mediaTitle: (navigator.mediaSession && navigator.mediaSession.metadata && navigator.mediaSession.metadata.title) || '',
    hasMediaSession: 'mediaSession' in navigator,
    device,
    upnextHidden: document.querySelector('#player-upnext') ? document.querySelector('#player-upnext').hidden : null,
    endedHidden: document.querySelector('#player-ended') ? document.querySelector('#player-ended').hidden : null,
  };
})()`;

async function openMore(page) {
  const click = await page.clickSelector('#player-more');
  const open = await page.waitForExpression("!!document.querySelector('.menu[role=\"menu\"]')", { timeoutMs: 3000, label: 'more menu open' });
  return { click, open };
}

async function openTrackPicker(page) {
  const click = await page.clickSelector('#player-track-picker');
  const open = await page.waitForExpression("!!document.querySelector('#track-picker-dialog[open]')", { timeoutMs: 4000, label: 'track picker open' });
  return { click, open };
}

async function clearPrefsCache(page) {
  await page.evaluate("(() => { try { for (const key of Object.keys(localStorage)) { if (key.startsWith('vnd.playback.preferences.v1')) localStorage.removeItem(key); } } catch (e) {} })()");
}

async function instrumentPlaybackInfo(page) {
  await page.evaluate(`(() => {
    if (window.__auditPlaybackInfoWrapped) return true;
    window.__auditPlaybackInfoRequests = [];
    const original = window.fetch;
    window.fetch = function (input, init) {
      try {
        const url = typeof input === 'string' ? input : (input && input.url) || '';
        if (url.includes('/playback-info') && init && typeof init.body === 'string') {
          window.__auditPlaybackInfoRequests.push(JSON.parse(init.body));
        }
      } catch (e) {}
      return original.apply(this, arguments);
    };
    window.__auditPlaybackInfoWrapped = true;
    return true;
  })()`);
}

// ---------------------------------------------------------------------------
// Player: invariant load, play, back → scroll restore, Escape exit
// ---------------------------------------------------------------------------
export async function runPlayerAudit(page, ctx) {
  const checks = [];
  const film = ctx.ids.watch?.film;
  const episode = ctx.ids.watch?.episode;
  if (!film) return { checks: [chk('player-flow', false, 'no film id discovered')], failed: [{ id: 'player-flow', detail: 'no film id' }] };
  // Disable Up Next auto-navigation while the direct-play flow checks menus and
  // ended states; the episode section re-enables it for the countdown check.
  const prefsOff = ctx.client
    ? await ctx.client.put('/api/v1/watch/playback/preferences', { audio_language: null, subtitle_language: null, subtitle_mode: 'auto', auto_play_next: false })
    : { ok: false, status: 0 };
  checks.push(chk('player-prefs-api', prefsOff.ok, `HTTP ${prefsOff.status}`));

  const itemRoute = ctx.config.routes.find((r) => r.id === 'watch-item');
  const itemPath = resolveRoutePath(itemRoute, ctx.ids).path;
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
  // The Settings audit before this group may leave newer preferences in
  // localStorage; clear the cache so the API-seeded prefs (auto-play off) are
  // the ones this flow actually uses.
  await clearPrefsCache(page);
  const scrollInfo = await page.evaluate(`(() => { const max = Math.max(0, document.documentElement.scrollHeight - window.innerHeight); const target = Math.min(360, max); window.scrollTo(0, target); return { max, target, scrollY: window.scrollY }; })()`);
  await sleep(250);
  const beforeY = await page.evaluate('window.scrollY');
  await page.clickSelector(`#watch-play, a[href="/watch/play/${film.id}"]`);
  const inPlayer = await page.waitForExpression("location.pathname.startsWith('/watch/play/')", { timeoutMs: 6000, label: 'player route' });
  const videoReady = inPlayer.ok ? await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); return !!v && v.readyState >= 1 && Number.isFinite(v.duration) && v.duration > 0; })()", { timeoutMs: 9000, label: 'video ready' }) : { ok: false };
  await sleep(400);

  // Regression: Space on a focused native button must activate that button
  // (mute), not be intercepted by the global play/pause shortcut.
  if (videoReady.ok) {
    const focusMute = await page.evaluate(`(() => { const v = document.querySelector('#video-el'); const b = document.querySelector('#player-mute'); if (!v || !b) return null; try { b.focus({ preventScroll: true }); } catch (e) {} return { muted: v.muted, active: document.activeElement && document.activeElement.id }; })()`);
    await page.pressKey('Space');
    await sleep(350);
    const afterSpace = await page.evaluate("(() => { const v = document.querySelector('#video-el'); return v ? { muted: v.muted, active: document.activeElement && document.activeElement.id } : null; })()");
    checks.push(chk('player-space-activates-button', !!focusMute && !!afterSpace && focusMute.active === 'player-mute' && afterSpace.muted === !focusMute.muted, `before=${J(focusMute)} after=${J(afterSpace)}`));
    if (afterSpace && afterSpace.muted) {
      await page.evaluate("(() => { const b = document.querySelector('#player-mute'); if (b) b.click(); })()");
      await sleep(120);
    }
  }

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
    await page.clickSelector(`#watch-play, a[href="/watch/play/${film.id}"]`);
    const inPlayer2 = await page.waitForExpression("location.pathname.startsWith('/watch/play/')", { timeoutMs: 6000, label: 'player route (escape)' });
    if (inPlayer2.ok) {
      await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); return !!v && v.readyState >= 1; })()", { timeoutMs: 6000 });
      await sleep(400);
      await page.pressKey('Escape');
      const exited = await page.waitForExpression(`location.pathname === ${J(itemPath)}`, { timeoutMs: 5000, label: 'escape exits player' });
      checks.push(chk('player-escape-exits', exited.ok, exited.ok ? 'Escape returned to item detail' : `pathname=${(await page.location()).pathname}`));
    } else {
      checks.push(chk('player-escape-exits', false, 'could not re-enter player'));
    }
  }

  if (episode) await auditEpisode(page, ctx, checks, episode);
  else checks.push(chk('player-hls-episode', false, 'no episode id discovered'));

  const problems = page.collectProblems({});
  checks.push(chk('player-no-js-errors', problems.length === 0, problems.length ? problems.map((p) => p.text || p.kind).slice(0, 4).join(' || ') : 'clean'));
  return { checks, failed: checks.filter((c) => !c.ok).map((c) => ({ id: c.id, detail: c.detail })) };
}

async function auditEpisode(page, ctx, checks, episode) {
  const route = `/watch/play/${episode.id}`;
  await page.navigate(`${ctx.baseUrl}${route}`);
  const inPlayer = await page.waitForExpression(`location.pathname === ${J(route)}`, { timeoutMs: 6000, label: 'episode player route' });
  const ready = await page.waitForExpression(EPISODE_READY, { timeoutMs: 20000, label: 'episode HLS ready' });
  // Stop the short fixture quickly so menu checks do not race the ended state.
  await page.evaluate("(() => { const v = document.querySelector('#video-el'); if (v && !v.ended) { try { v.pause(); } catch (e) {} } })()");
  await sleep(300);
  const snap = await page.evaluate(SNAPSHOT);
  checks.push(chk('player-hls-episode', inPlayer.ok && ready.ok && !!snap && snap.tier !== 'direct_play' && snap.mode.startsWith('hls'), J(snap && { tier: snap.tier, mode: snap.mode, state: snap.state, height: snap.height })));
  checks.push(chk('player-media-session-metadata', !!snap && (!snap.hasMediaSession || snap.mediaTitle.length > 0), J(snap && { supported: snap.hasMediaSession, title: snap.mediaTitle })));

  // --- Track picker: real audio/subtitle options + device-local caption style.
  const picker = await openTrackPicker(page);
  let pickerInfo = { open: false };
  let styleOk = false;
  let timingOk = false;
  let timingDetail = '';
  let pickerClosed = { ok: false };
  let pickerFocus = '';
  if (picker.open.ok) {
    pickerInfo = await page.evaluate(`(() => {
      const dialog = document.querySelector('#track-picker-dialog');
      const style = document.querySelector('#track-picker-subtitle-style');
      return {
        open: !!dialog && dialog.open,
        audio: document.querySelectorAll('button.track-picker-option[id^="track-picker-audio-"]').length,
        subtitle: document.querySelectorAll('button.track-picker-option[id^="track-picker-subtitle-"]:not(#track-picker-subtitle-off)').length,
        style: style ? style.value : '',
      };
    })()`);
    await page.evaluate(`(() => { const s = document.querySelector('#track-picker-subtitle-style'); if (!s) return; s.value = 'contrast'; s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
    await sleep(150);
    const afterStyle = await page.evaluate(SNAPSHOT);
    const styleOsd = await page.evaluate("(() => { const o = document.querySelector('#player-osd'); return o && !o.hidden ? o.textContent : ''; })()");
    styleOk = !!afterStyle && afterStyle.style === 'contrast' && !!afterStyle.device && afterStyle.device.subtitleStyle === 'contrast' && styleOsd.includes('High contrast');
    const pickedSubtitle = await page.evaluate("(() => { const buttons = [...document.querySelectorAll('button.track-picker-option[id^=\"track-picker-subtitle-\"]')].filter((b) => b.id !== 'track-picker-subtitle-off' && !b.disabled); if (!buttons.length) return ''; const b = buttons[0]; const id = b.id; b.click(); return id; })()");
    if (pickedSubtitle) {
      await sleep(350);
      const before = await page.evaluate("(() => { const b = document.querySelector('#track-picker-offset-later'); return b ? { disabled: b.disabled, label: document.querySelector('#track-picker-offset-label')?.textContent || '' } : null; })()");
      if (before && !before.disabled) {
        await page.clickSelector('#track-picker-offset-later');
        await sleep(250);
        const after = await page.evaluate("(() => { const b = document.querySelector('#track-picker-offset-later'); const label = document.querySelector('#track-picker-offset-label')?.textContent || ''; const device = (() => { try { return JSON.parse(localStorage.getItem('vnd.player.device.v1') || 'null'); } catch (e) { return null; } })(); return { disabled: b ? b.disabled : null, label, offset: device && device.subtitleOffsetMs }; })()");
        timingOk = after.label.includes('+100 ms') && after.offset === 100;
        timingDetail = `picked=${pickedSubtitle} before=${J(before)} after=${J(after)}`;
        await page.clickSelector('#track-picker-offset-reset');
        await sleep(200);
      } else {
        timingDetail = `offset controls unavailable before=${J(before)}`;
      }
    } else {
      timingDetail = 'no selectable subtitle button';
    }
    await page.evaluate(`(() => { const s = document.querySelector('#track-picker-subtitle-style'); if (!s) return; s.value = 'system'; s.dispatchEvent(new Event('change', { bubbles: true })); })()`);
    await sleep(100);
    await page.pressKey('Escape');
    pickerClosed = await page.waitForExpression("!document.querySelector('#track-picker-dialog[open]')", { timeoutMs: 4000, label: 'track picker closed' });
    await sleep(120);
    pickerFocus = await page.evaluate("document.activeElement && document.activeElement.id ? document.activeElement.id : ''");
  }
  checks.push(chk('player-track-picker', picker.click.ok && picker.open.ok && pickerInfo.open && pickerInfo.audio >= 2 && pickerInfo.subtitle >= 1, J(pickerInfo)));
  checks.push(chk('player-subtitle-style-device-pref', styleOk, `style=${(await page.evaluate(SNAPSHOT))?.style || ''}`));
  checks.push(chk('player-subtitle-timing', timingOk, timingDetail));
  checks.push(chk('player-track-picker-escape', pickerClosed.ok && pickerFocus === 'player-track-picker', `closed=${pickerClosed.ok} focus=${pickerFocus}`));

  // --- More menu: quality choices, chapter dialog, stats, shortcut help.
  const more = await openMore(page);
  const menuInfo = more.open.ok
    ? await page.evaluate(`(() => { const items = [...document.querySelectorAll('.menu[role="menu"] .menu-item')]; return { ids: items.map((i) => i.id || ''), labels: items.map((i) => i.textContent.trim()) }; })()`)
    : { ids: [], labels: [] };
  const required = ['player-quality-original', 'player-quality-720', 'player-menu-chapters', 'player-menu-stats', 'player-menu-pip', 'player-menu-shortcuts'];
  checks.push(chk('player-more-menu', more.click.ok && more.open.ok && required.every((id) => menuInfo.ids.includes(id)), J(menuInfo.labels)));
  if (more.open.ok) {
    await page.pressKey('Escape');
    await page.waitForExpression("!document.querySelector('.menu[role=\"menu\"]')", { timeoutMs: 2500, label: 'more menu closed' });
  }

  // Chapters from the More menu.
  let chaptersInfo = { count: 0 };
  let chapterClosed = { ok: false };
  let chapterFocus = '';
  if (more.open.ok) {
    const reopened = await openMore(page);
    if (reopened.open.ok) {
      await page.clickSelector('#player-menu-chapters');
      const chaptersOpen = await page.waitForExpression("!!document.querySelector('#player-chapters-dialog[open]')", { timeoutMs: 3500, label: 'chapters dialog open' });
      chaptersInfo = await page.evaluate("({ open: !!document.querySelector('#player-chapters-dialog[open]'), count: document.querySelectorAll('.player-chapter-option').length })");
      if (chaptersOpen.ok) {
        await page.clickSelector('#player-chapters-close');
        chapterClosed = await page.waitForExpression("!document.querySelector('#player-chapters-dialog[open]')", { timeoutMs: 3000, label: 'chapters dialog closed' });
        await sleep(120);
        chapterFocus = await page.evaluate("document.activeElement && document.activeElement.id ? document.activeElement.id : ''");
      }
    }
  }
  checks.push(chk('player-chapters-dialog', chaptersInfo.open && chaptersInfo.count >= 2 && chapterClosed.ok, `open=${chaptersInfo.open} chapters=${chaptersInfo.count} closed=${chapterClosed.ok}`));
  checks.push(chk('player-chapters-focus-return', chapterFocus === 'player-more', `focus=${chapterFocus}`));

  // Stats via More menu, closed with Escape.
  let statsRows = 0;
  let statsClosed = { ok: false };
  let statsFocus = '';
  if (more.open.ok) {
    const reopened = await openMore(page);
    if (reopened.open.ok) {
      await page.clickSelector('#player-menu-stats');
      const statsOpen = await page.waitForExpression("!document.querySelector('#player-stats').hidden", { timeoutMs: 2500, label: 'stats open' });
      statsRows = await page.evaluate("document.querySelectorAll('#player-stats-list [data-player-stat]').length");
      if (statsOpen.ok) {
        await page.pressKey('Escape');
        statsClosed = await page.waitForExpression("document.querySelector('#player-stats').hidden", { timeoutMs: 2500, label: 'stats closed' });
        await sleep(120);
        statsFocus = await page.evaluate("document.activeElement && document.activeElement.id ? document.activeElement.id : ''");
      }
    }
  }
  checks.push(chk('player-stats-panel', statsRows >= 10 && statsClosed.ok, `rows=${statsRows} closed=${statsClosed.ok}`));
  checks.push(chk('player-stats-focus-return', statsFocus === 'player-more', `focus=${statsFocus}`));

  // Shortcut help from the menu and from `?`.
  let helpOk = false;
  if (more.open.ok) {
    const reopened = await openMore(page);
    if (reopened.open.ok) {
      await page.clickSelector('#player-menu-shortcuts');
      const helpOpen = await page.waitForExpression("!!document.querySelector('#player-shortcuts-dialog[open]')", { timeoutMs: 3500, label: 'shortcut help open' });
      const helpRows = await page.evaluate("document.querySelectorAll('.player-shortcut-desc').length");
      if (helpOpen.ok) {
        await page.clickSelector('#player-shortcuts-close');
        const helpClosed = await page.waitForExpression("!document.querySelector('#player-shortcuts-dialog[open]')", { timeoutMs: 3000, label: 'shortcut help closed' });
        await sleep(120);
        const helpFocus = await page.evaluate("document.activeElement && document.activeElement.id ? document.activeElement.id : ''");
        helpOk = helpClosed.ok && helpRows >= 8 && helpFocus === 'player-more';
      }
      await page.evaluate("window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true }))");
      const helpViaKey = await page.waitForExpression("!!document.querySelector('#player-shortcuts-dialog[open]')", { timeoutMs: 3000, label: 'shortcut help open via ?' });
      if (helpViaKey.ok) {
        await page.pressKey('Escape');
        await page.waitForExpression("!document.querySelector('#player-shortcuts-dialog[open]')", { timeoutMs: 3000, label: 'shortcut help closed via Escape' });
      }
      helpOk = helpOk && helpViaKey.ok;
    }
  }
  checks.push(chk('player-shortcut-help', helpOk, 'menu dialog + ? key'));

  // --- Quality ceilings: changing the cap tears down the current source and
  // negotiates a fresh PlaybackInfo/session; verify the new HLS session and
  // the device preference, then restore Original.
  const hlsIdsExpr = "(() => performance.getEntriesByType('resource').map((e) => e.name).filter((n) => n.includes('/stream/hls/')).map((n) => { const m = n.match(/\\/stream\\/hls\\/([^/]+)\\//); return m ? m[1] : ''; }).filter(Boolean))()";
  const hlsIds = async () => page.evaluate(hlsIdsExpr);
  let quality720 = false;
  let qualityOriginal = false;
  let qualityDetail = '';
  if (more.open.ok) {
    const before720 = await hlsIds();
    await instrumentPlaybackInfo(page);
    const qMenu = await openMore(page);
    if (qMenu.open.ok) {
      await page.clickSelector('#player-quality-720');
      const new720 = await page.waitForExpression(`(() => { const ids = ${hlsIdsExpr}; return ids.some((id) => !${J(before720)}.includes(id)); })()`, { timeoutMs: 15000, label: '720p session negotiated' });
      const ready720 = await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); const s = document.querySelector('#player-stage'); if (!v || !s) return false; return v.readyState >= 1 && s.dataset.state !== 'loading' && s.dataset.state !== 'error'; })()", { timeoutMs: 15000, label: '720p quality ready' });
      const snap720 = await page.evaluate(SNAPSHOT);
      const requests720 = await page.evaluate('window.__auditPlaybackInfoRequests || []');
      quality720 = new720.ok && ready720.ok && !!snap720 && !!snap720.device && snap720.device.qualityCap === 720 && requests720.some((r) => r && r.max_height === 720);
      qualityDetail = `720=${J({ newSession: new720.ok, ready: ready720.ok, state: snap720 && snap720.state, height: snap720 && snap720.height, cap: snap720 && snap720.device && snap720.device.qualityCap, request: requests720.some((r) => r && r.max_height === 720) })}`;
      const beforeOriginal = await hlsIds();
      const requestCount = requests720.length;
      const qMenu2 = await openMore(page);
      if (qMenu2.open.ok) {
        await page.clickSelector('#player-quality-original');
        const newOriginal = await page.waitForExpression(`(() => { const ids = ${hlsIdsExpr}; return ids.some((id) => !${J(beforeOriginal)}.includes(id)); })()`, { timeoutMs: 15000, label: 'original session negotiated' });
        const readyOriginal = await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); const s = document.querySelector('#player-stage'); if (!v || !s) return false; return v.readyState >= 1 && s.dataset.state !== 'loading' && s.dataset.state !== 'error'; })()", { timeoutMs: 15000, label: 'original quality ready' });
        const snapOriginal = await page.evaluate(SNAPSHOT);
        const requestsOriginal = await page.evaluate('window.__auditPlaybackInfoRequests || []');
        const originalRequest = requestsOriginal.slice(requestCount).some((r) => r && r.max_height === undefined);
        qualityOriginal = newOriginal.ok && readyOriginal.ok && !!snapOriginal && !!snapOriginal.device && snapOriginal.device.qualityCap === 0 && originalRequest;
        qualityDetail += ` original=${J({ newSession: newOriginal.ok, ready: readyOriginal.ok, state: snapOriginal && snapOriginal.state, cap: snapOriginal && snapOriginal.device && snapOriginal.device.qualityCap, request: originalRequest })}`;
      }
    }
  }
  checks.push(chk('player-quality-switch', quality720 && qualityOriginal, qualityDetail));

  // --- Up Next: enable auto-play-next, play the episode, dismiss the countdown,
  // replay, then follow the ended card's Next episode link (track handoff).
  const prefOn = ctx.client
    ? await ctx.client.put('/api/v1/watch/playback/preferences', { audio_language: null, subtitle_language: null, subtitle_mode: 'auto', auto_play_next: true })
    : { ok: false, status: 0 };
  checks.push(chk('player-prefs-auto-next', prefOn.ok, `HTTP ${prefOn.status}`));
  // The player intentionally serves its cached preferences first and
  // refreshes in the background; drop the audit page's cache so a full reload
  // picks up the API change immediately (the real Settings UI updates the
  // cache when saving).
  await clearPrefsCache(page);
  await page.navigate(`${ctx.baseUrl}${route}`);
  await page.waitForExpression(`location.pathname === ${J(route)}`, { timeoutMs: 6000, label: 'episode player route (up next)' });
  await page.waitForExpression(EPISODE_READY, { timeoutMs: 20000, label: 'episode ready (up next)' });
  // Autoplay may be blocked without a user gesture; only click play if paused.
  const overlayVisible = "(() => { const o = document.querySelector('#player-upnext'); return !!o && !o.hidden; })()";
  const initialOverlay = await page.waitForExpression(overlayVisible, { timeoutMs: 1500, label: 'up next overlay' });
  if (!initialOverlay.ok) {
    const settled = await page.waitForExpression("(() => { const s = document.querySelector('#player-stage'); return !!s && ['paused', 'playing', 'ended'].includes(s.dataset.state); })()", { timeoutMs: 8000, label: 'episode settled' });
    const state = await page.evaluate("document.querySelector('#player-stage')?.dataset.state || ''");
    if (settled.ok && state === 'paused') await page.clickSelector('#player-play');
  }
  const upNext = await page.waitForExpression(overlayVisible, { timeoutMs: 15000, label: 'up next countdown visible' });
  const upInfo = await page.evaluate("(() => ({ pathname: location.pathname, title: document.querySelector('.player-upnext-title')?.textContent || '', count: document.querySelector('.player-upnext-count')?.textContent || '', endedHidden: document.querySelector('#player-ended')?.hidden, nextHref: document.querySelector('#player-next-episode')?.getAttribute('href') || '' }))()");
  checks.push(chk('player-upnext-countdown', upNext.ok && !upInfo.endedHidden && /^Starts in \d+s$/.test(upInfo.count) && upInfo.nextHref.includes('/watch/play/'), J(upInfo)));

  let dismissed = { ok: false };
  let afterDismiss = null;
  if (upNext.ok) {
    await page.clickSelector('#player-upnext-dismiss');
    dismissed = await page.waitForExpression("!!document.querySelector('#player-upnext')?.hidden", { timeoutMs: 2500, label: 'up next dismissed' });
    await sleep(1200);
    afterDismiss = await page.evaluate(SNAPSHOT);
  }
  checks.push(chk('player-upnext-dismiss', dismissed.ok && !!afterDismiss && afterDismiss.pathname === route && afterDismiss.upnextHidden === true && afterDismiss.endedHidden === false, J(afterDismiss && { pathname: afterDismiss.pathname, upnextHidden: afterDismiss.upnextHidden, endedHidden: afterDismiss.endedHidden })));

  // Replay from ended: state must leave `ended`, then the short fixture ends again.
  let replayStarted = { ok: false };
  let replayEnded = { ok: false };
  if (dismissed.ok) {
    await page.clickSelector('#player-replay');
    replayStarted = await page.waitForExpression("(() => { const s = document.querySelector('#player-stage'); return !!s && s.dataset.state !== 'ended'; })()", { timeoutMs: 3000, label: 'replay started' });
    replayEnded = await page.waitForExpression("(() => { const s = document.querySelector('#player-stage'); const o = document.querySelector('#player-upnext'); return !!s && s.dataset.state === 'ended' && !!o && o.hidden; })()", { timeoutMs: 15000, label: 'replay ended without countdown' });
  }
  checks.push(chk('player-replay', replayStarted.ok && replayEnded.ok, `started=${replayStarted.ok} ended=${replayEnded.ok}`));

  // Follow the ended card's Next episode link (also validates the handoff path).
  let nextNav = { ok: false };
  let handoffSent = false;
  let handoffDetail = '';
  if (replayEnded.ok) {
    // Toggle subtitles at the ended state so the next episode carries an
    // explicit manual subtitle choice through the sessionStorage handoff.
    await page.evaluate("window.dispatchEvent(new KeyboardEvent('keydown', { key: 'c', bubbles: true }))");
    await sleep(180);
    await instrumentPlaybackInfo(page);
    await page.evaluate('window.__auditPlaybackInfoRequests = []');
    const href = await page.evaluate("document.querySelector('#player-next-episode')?.getAttribute('href') || ''");
    await page.clickSelector('#player-next-episode');
    nextNav = await page.waitForExpression(`location.pathname === ${J(href)} || location.pathname.startsWith('/watch/play/') && location.pathname !== ${J(route)}`, { timeoutMs: 8000, label: 'next episode navigation' });
    const newReady = nextNav.ok ? await page.waitForExpression("(() => { const v = document.querySelector('#video-el'); return !!v && v.readyState >= 1 && !!document.querySelector('#player-stage'); })()", { timeoutMs: 20000, label: 'next episode player ready' }) : { ok: false };
    nextNav = { ok: nextNav.ok && newReady.ok, href };
    const nextRequests = await page.evaluate('window.__auditPlaybackInfoRequests || []');
    handoffSent = nextRequests.some((r) => r && typeof r.subtitle_mode === 'string' && r.subtitle_mode !== 'auto');
    handoffDetail = J(nextRequests.map((r) => ({ subtitle_mode: r.subtitle_mode, preferred_subtitle_language: r.preferred_subtitle_language })));
  }
  checks.push(chk('player-next-episode', nextNav.ok, `href=${nextNav.href || ''}`));
  checks.push(chk('player-next-handoff', handoffSent, handoffDetail || 'next episode did not load'));

  // Leave device prefs clean for any later audits.
  await page.evaluate(`(() => { try { localStorage.removeItem(${J(DEVICE_KEY)}); } catch (e) {} })()`);
}

export default { runPlayerAudit };
