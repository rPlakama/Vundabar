// Vundabar visual audit — route token resolution, readiness waits and
// route-specific DOM/data checks (Watch, Read, AO3, translations, admin,
// error/not-found states). Exports are pure-ish async helpers over AuditPage.

const TEXT_EXPR =
  "((document.querySelector('#main-content')?.innerText || document.body.innerText || '').replace(/\\s+/g, ' ').trim())";

const chk = (id, ok, detail = '') => ({ id, ok: Boolean(ok), detail: String(detail).slice(0, 500) });

/** Replace `{{token}}` placeholders; reports unresolved tokens. */
export function resolveRoutePath(route, ids) {
  const map = {
    watchLib: ids.libraries?.watch?.id,
    mangaLib: ids.libraries?.manga?.id,
    novelsLib: ids.libraries?.novels?.id,
    film: ids.watch?.film?.id,
    series: ids.watch?.series?.id,
    searchWatch: encodeURIComponent(ids.search?.watch || 'Test'),
    watchCollection: ids.collections?.watchId,
    cbz: ids.read?.cbz?.id,
    epub: ids.read?.epub?.id,
    readSeries: ids.read?.readSeries?.id,
    searchRead: encodeURIComponent(ids.search?.read || 'Test'),
    readCollection: ids.collections?.readId,
    ao3Remote: ids.ao3?.remoteId || '12345',
  };
  const missing = [];
  const path = route.path.replace(/\{\{(\w+)\}\}/g, (_, key) => {
    const value = map[key];
    if (value === undefined || value === null || value === '') {
      missing.push(key);
      return 'MISSING';
    }
    return String(value);
  });
  return { path, missing };
}

const J = JSON.stringify;

/** Readiness expression + timeout for a resolved route (content present). */
export function routeReady(route, ids) {
  const watch = ids.watch || {};
  const read = ids.read || {};
  const filmTitle = watch.film?.title || '';
  const seriesTitle = watch.series?.title || '';
  const cbzTitle = read.cbz?.title || '';
  const epubTitle = read.epub?.title || '';
  const mangaTitle = read.titles?.manga || read.readSeries?.title || '';
  const watchQ = ids.search?.watch || 'Test';
  const readQ = ids.search?.read || 'Test';
  const collections = ids.collections || {};
  const WATCH_HOME = `(${TEXT_EXPR}.includes(${J(filmTitle)}) || ${TEXT_EXPR}.includes(${J(seriesTitle)}))`;
  const READ_HOME = `(${TEXT_EXPR}.includes(${J(epubTitle)}) || ${TEXT_EXPR}.includes(${J(cbzTitle)}) || ${TEXT_EXPR}.includes(${J(mangaTitle)}))`;
  const CARDS = `document.querySelectorAll('a.media-card, a.watch-series-card, .read-work-card, a[href^="/read/work/"]').length`;
  const cases = {
    'watch-home': { expr: `document.querySelectorAll('.shelf-title').length >= 1 && (${WATCH_HOME})`, timeoutMs: 12000 },
    'read-home': { expr: `document.querySelectorAll('.shelf-title').length >= 1 && (${READ_HOME})`, timeoutMs: 12000 },
    'watch-libraries': { expr: `document.querySelectorAll('a[href^="/watch/library/"]').length >= 1`, timeoutMs: 14000 },
    'read-libraries': { expr: `document.querySelectorAll('a[href^="/read/library/"]').length >= 1`, timeoutMs: 14000 },
    'watch-library': { expr: `(${WATCH_HOME}) && ${CARDS} >= 1`, timeoutMs: 12000 },
    'read-library-manga': { expr: `(${READ_HOME}) && ${CARDS} >= 1`, timeoutMs: 12000 },
    'read-library-novels': { expr: `(${TEXT_EXPR}.includes(${J(epubTitle)})) && ${CARDS} >= 1`, timeoutMs: 12000 },
    'watch-item': { expr: `(${TEXT_EXPR}.includes(${J(filmTitle)})) && !!document.querySelector('a[href*="/watch/play/"]')`, timeoutMs: 12000 },
    'watch-series': {
      expr: `(${TEXT_EXPR}.includes(${J(seriesTitle)})) && document.querySelectorAll('a[href*="/watch/play/"], .watch-episode-row').length >= 1`,
      timeoutMs: 12000,
    },
    'watch-search': {
      expr: `(function(){ const i = document.querySelector('#search-input'); return !!i && i.value === ${J(watchQ)} && document.querySelectorAll('a.media-card').length >= 1; })()`,
      timeoutMs: 12000,
    },
    'watch-collections': {
      expr: `(${TEXT_EXPR}.includes(${J(collections.watchName || '')})) && document.querySelectorAll('a[href^="/watch/collections/"]').length >= 1`,
      timeoutMs: 14000,
    },
    'watch-collection': {
      expr: `(${TEXT_EXPR}.includes(${J(collections.watchName || '')})) && (${TEXT_EXPR}.includes(${J(filmTitle)}) || ${TEXT_EXPR}.includes(${J(seriesTitle)}))`,
      timeoutMs: 14000,
    },
    'watch-likes': { expr: `(${TEXT_EXPR}.includes(${J(filmTitle)}))`, timeoutMs: 14000 },
    'watch-history': { expr: `(${TEXT_EXPR}.includes(${J(filmTitle)}))`, timeoutMs: 14000 },
    'watch-play': {
      expr: `(function(){ const v = document.querySelector('#video-el'); return !!v && !!document.querySelector('#player-stage') && v.readyState >= 1 && Number.isFinite(v.duration) && v.duration > 0; })()`,
      timeoutMs: 14000,
    },
    'read-work-cbz': {
      expr: `(${TEXT_EXPR}.includes(${J(cbzTitle)}) || ${TEXT_EXPR}.includes(${J(mangaTitle)})) && !!document.querySelector('a[href^="/read/open/"]')`,
      timeoutMs: 12000,
    },
    'read-work-epub': {
      expr: `(${TEXT_EXPR}.includes(${J(epubTitle)})) && !!document.querySelector('a[href^="/read/open/"]')`,
      timeoutMs: 12000,
    },
    'read-series': {
      expr: `(${TEXT_EXPR}.includes(${J(mangaTitle)})) && !!document.querySelector('a[href*="/read/work/"], a[href*="/read/open/"]')`,
      timeoutMs: 12000,
    },
    'read-search': {
      expr: `(function(){ const i = document.querySelector('#search-input'); return !!i && i.value === ${J(readQ)} && document.querySelectorAll('a.media-card, .read-work-card, a[href^="/read/work/"]').length >= 1; })()`,
      timeoutMs: 12000,
    },
    'read-collections': {
      expr: `(${TEXT_EXPR}.includes(${J(collections.readName || '')})) && document.querySelectorAll('a[href^="/read/collections/"]').length >= 1`,
      timeoutMs: 14000,
    },
    'read-collection': {
      expr: `(${TEXT_EXPR}.includes(${J(collections.readName || '')})) && (${TEXT_EXPR}.includes(${J(epubTitle)}) || !!document.querySelector('a[href^="/read/work/"], a[href^="/read/open/"]'))`,
      timeoutMs: 14000,
    },
    'read-likes': { expr: `(${TEXT_EXPR}.includes(${J(epubTitle)}))`, timeoutMs: 14000 },
    'read-history': { expr: `(${TEXT_EXPR}.includes(${J(epubTitle)}) || ${TEXT_EXPR}.includes(${J(cbzTitle)}))`, timeoutMs: 14000 },
    'read-open-cbz': {
      expr: `(function(){ const s = document.querySelector('#reader-stage'); const ind = document.querySelector('#reader-page-indicator'); const canvases = [...document.querySelectorAll('#reader-stage canvas')].filter((c) => c.getBoundingClientRect().width > 0); return !!s && canvases.length >= 1 && !!ind && /\\d+\\s*\\/\\s*\\d+/.test(ind.innerText || ''); })()`,
      timeoutMs: 14000,
    },
    'read-open-epub': {
      expr: `(function(){ const s = document.querySelector('#reader-stage'); const c = document.querySelector('#novel-content'); const t = ((c && c.innerText) || (s && s.innerText) || ''); return !!s && t.length > 80 && (t.includes('The Beginning') || t.includes('Chapter 1')) && !!document.querySelector('#reader-page-indicator'); })()`,
      timeoutMs: 14000,
    },
    'read-ao3': {
      expr: `(${TEXT_EXPR}.includes('Mock AO3 Work')) && document.querySelectorAll('.ao3-work-card').length >= 1 && !!document.querySelector('#ao3-search-input')`,
      timeoutMs: 14000,
    },
    'read-ao3-work': {
      expr: `(${TEXT_EXPR}.includes('Mock AO3 Work')) && !!document.querySelector('#ao3-import')`,
      timeoutMs: 14000,
    },
    'read-translations': {
      expr: `(function(){ const jobs = [...document.querySelectorAll('#translation-jobs [data-job-id]')]; const done = jobs.some((j) => j.getAttribute('data-status') === 'completed'); const rows = document.querySelectorAll('#translation-audit tbody tr[data-audit-id], #translation-audit [data-audit-id]'); return !!document.querySelector('#translation-prefs-form') && jobs.length >= 1 && done && rows.length >= 1; })()`,
      timeoutMs: 14000,
    },
    settings: { expr: `!!document.querySelector('#settings-theme-dark, input[name="theme-preference"]') && (${TEXT_EXPR}.includes('Settings'))`, timeoutMs: 12000 },
    'settings-api-keys': {
      expr: `document.querySelectorAll('li.api-key-item').length >= 1 && (${TEXT_EXPR}.includes(${J(ctxKeyName())}))`,
      timeoutMs: 12000,
    },
    account: { expr: `!!document.querySelector('#account-profile-heading, a[href="/admin/overview"]') && (${TEXT_EXPR}.includes(${J(ids.admin?.username || 'admin')}))`, timeoutMs: 14000 },
    'admin-overview': {
      expr: `!!document.querySelector('#admin-shell') && document.querySelectorAll('#admin-tabs [role="tab"], #admin-tabs a').length >= 6 && !!document.querySelector('#admin-back') && (${TEXT_EXPR}.length > 40)`,
      timeoutMs: 12000,
    },
    'admin-libraries': {
      expr: `document.querySelectorAll('tr[data-library-id]').length >= 1 && !!document.querySelector('#admin-add-library')`,
      timeoutMs: 12000,
    },
    'admin-users': {
      expr: `document.querySelectorAll('tr[data-user-id]').length >= 2 && !!document.querySelector('#admin-access-matrix')`,
      timeoutMs: 12000,
    },
    'admin-tasks': { expr: `document.querySelectorAll('tr[data-task-id]').length >= 3 && !!document.querySelector('#admin-task-runs')`, timeoutMs: 12000 },
    'admin-activity': { expr: `document.querySelectorAll('tr[data-activity-id]').length >= 1 && !!document.querySelector('#activity-kind')`, timeoutMs: 12000 },
    'admin-settings': { expr: `!!document.querySelector('#admin-settings-form') && !!document.querySelector('#admin-backup-export')`, timeoutMs: 12000 },
    'invalid-watch-item': {
      expr: `(function(){ const alerts = [...document.querySelectorAll('[role="alert"]')].map((a) => a.innerText).join(' '); const retry = [...document.querySelectorAll('button, a[href]')].some((b) => /retry|try again/i.test(b.innerText || b.getAttribute('aria-label') || '')); return retry && /(error|not found|unable|couldn|failed|missing|gone|try again)/i.test(alerts + ' ' + ${TEXT_EXPR}); })()`,
      timeoutMs: 12000,
    },
    'not-found': {
      expr: `/(not found|404|can'?t find|couldn'?t find|doesn'?t exist|missing|no such)/i.test(${TEXT_EXPR}) && !!document.querySelector('a[href="/watch/home"], a[href="/"], a[href="/read/home"]')`,
      timeoutMs: 12000,
    },
  };
  const entry = cases[route.id];
  if (!entry) return { expr: `${TEXT_EXPR}.length > 0`, timeoutMs: 14000 };
  return entry;
}

// Placeholder replaced by the caller via `routeReadyFor` (keeps routeReady pure).
function ctxKeyName() {
  return 'audit-seeded-key';
}

/** Readiness without closure tricks: resolves `ctxKeyName()` inline. */
export function readinessFor(route, ids) {
  const ready = routeReady(route, ids);
  return { ...ready, expr: ready.expr.replace(/ctxKeyName\(\)/g, JSON.stringify('audit-seeded-key')) };
}

/** Route-specific DOM/data checks run after the generic page checks. */
export async function routeChecks(page, route, ctx) {
  const { ids } = ctx;
  const checks = [];
  const text = async () => page.evaluate(TEXT_EXPR);
  const visibleCount = async (selector) =>
    page.evaluate(`(() => { const vis = (el) => { if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false; const cs = getComputedStyle(el); if (cs.display === 'none' || cs.visibility === 'hidden') return false; const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; }; return [...document.querySelectorAll(${J(selector)})].filter(vis).length; })()`);

  switch (route.id) {
    case 'watch-home': {
      const pageText = await text();
      const shelves = await visibleCount('.shelf-title');
      const cards = await visibleCount('a.media-card, a.watch-library-tile, a.watch-series-card');
      checks.push(chk('home-shelves', shelves >= 1 && /Continue Watching|Next Up|Recently Added|Libraries/i.test(pageText), `visible shelves=${shelves}`));
      checks.push(chk('home-cards', cards >= 1, `visible cards=${cards}`));
      break;
    }
    case 'read-home': {
      const shelves = await visibleCount('.shelf-title');
      const cards = await visibleCount('a.media-card, .read-work-card, a[href^="/read/work/"]');
      checks.push(chk('home-shelves', shelves >= 1 && /Continue Reading|Recently Added|Libraries/i.test(await text()), `visible shelves=${shelves}`));
      checks.push(chk('home-cards', cards >= 1, `visible cards=${cards}`));
      break;
    }
    case 'watch-library': {
      const cards = await visibleCount('a.media-card, a.watch-series-card');
      const tabs = await visibleCount('#watch-library-tabs [role="tab"], #watch-library-tabs button');
      checks.push(chk('library-cards', cards >= 1, `visible cards=${cards}`));
      checks.push(chk('library-tabs', tabs >= 3 || /Items/.test(await text()), `contextual tabs visible=${tabs}`));
      break;
    }
    case 'read-library-manga':
    case 'read-library-novels': {
      const cards = await visibleCount('a.media-card, .read-work-card, a[href^="/read/work/"]');
      checks.push(chk('library-cards', cards >= 1, `visible cards=${cards}`));
      break;
    }
    case 'watch-item': {
      const film = ids.watch.film || {};
      const cta = await visibleCount(`#watch-play, a[href*="/watch/play/${film.id}"]`);
      checks.push(chk('item-play-cta', cta >= 1, `visible play/resume controls=${cta}`));
      break;
    }
    case 'watch-series': {
      const playLinks = await visibleCount('a[href*="/watch/play/"]');
      const rows = await visibleCount('.watch-episode-row, a[href*="/watch/item/"]');
      checks.push(chk('series-episodes', playLinks >= 1 || rows >= 1, `play links=${playLinks}, episode rows/links=${rows}`));
      break;
    }
    case 'watch-search':
    case 'read-search': {
      const q = route.id === 'watch-search' ? ids.search.watch : ids.search.read;
      const input = await page.evaluate(`(() => { const i = document.querySelector('#search-input'); if (!i) return null; const cs = getComputedStyle(i); const r = i.getBoundingClientRect(); return { value: i.value, visible: cs.display !== 'none' && r.width > 0 && r.height > 0 }; })()`);
      checks.push(chk('search-input-prefill', Boolean(input && input.visible && input.value === q), input ? `#search-input value=${J(input.value)} visible=${input.visible} (expected ${J(q)})` : '#search-input missing'));
      const cards = await visibleCount('a.media-card, .read-work-card, a[href^="/read/work/"]');
      checks.push(chk('search-results', cards >= 1, `visible result cards=${cards}`));
      break;
    }
    case 'watch-collections':
    case 'read-collections': {
      const cards = await visibleCount('a[href^="/watch/collections/"], a[href^="/read/collections/"]');
      checks.push(chk('collections-list', cards >= 1, `visible collection links=${cards}`));
      break;
    }
    case 'watch-collection':
    case 'read-collection': {
      const entries = await visibleCount('a[href^="/watch/item/"], a[href^="/watch/series/"], a[href^="/read/work/"], a[href^="/read/open/"]');
      checks.push(chk('collection-entries', entries >= 1, `visible entry links=${entries}`));
      break;
    }
    case 'watch-likes':
    case 'watch-history':
    case 'read-likes':
    case 'read-history': {
      const cards = await visibleCount('a.media-card, .read-work-card, a[href^="/watch/item/"], a[href^="/watch/play/"], a[href^="/read/work/"], a[href^="/read/open/"]');
      checks.push(chk('list-cards', cards >= 1, `visible list entries=${cards}`));
      break;
    }
    case 'read-work-cbz':
    case 'read-work-epub': {
      const id = route.id === 'read-work-cbz' ? ids.read.cbz?.id : ids.read.epub?.id;
      const cta = await visibleCount(`a[href^="/read/open/${id}"]`);
      checks.push(chk('work-read-cta', cta >= 1, `visible read/resume links to /read/open/${id}: ${cta}`));
      break;
    }
    case 'read-series': {
      const links = await visibleCount('a[href*="/read/work/"], a[href*="/read/open/"]');
      checks.push(chk('series-works', links >= 1, `visible work links=${links}`));
      break;
    }
    case 'watch-play': {
      await page.waitForExpression(readinessFor(route, ids).expr, { timeoutMs: 6000, label: 'video metadata' }).catch(() => {});
      const info = await page.evaluate(`(() => {
        const stage = document.querySelector('#player-stage');
        const video = document.querySelector('#video-el');
        const timeline = document.querySelector('#player-timeline');
        const volume = document.querySelector('#player-volume');
        const play = document.querySelector('#player-play');
        const back = document.querySelector('#player-back');
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const slider = (el) => !!el && (el.getAttribute('role') === 'slider' || el.tagName === 'INPUT' || el.getAttribute('aria-valuemin') !== null);
        return {
          stage: vis(stage), stageTier: stage ? stage.getAttribute('data-tier') : null,
          video: !!video, videoVisible: vis(video), controls: video ? video.hasAttribute('controls') : null,
          src: video ? (video.currentSrc || video.src || '') : '', readyState: video ? video.readyState : -1,
          duration: video ? video.duration : null, videoWidth: video ? video.videoWidth : 0,
          timeline: !!timeline, timelineVisible: vis(timeline), timelineSlider: slider(timeline),
          volume: !!volume, volumeVisible: vis(volume), volumeSeparate: !!volume && !!timeline && volume !== timeline && !volume.contains(timeline) && !timeline.contains(volume),
          play: vis(play), back: vis(back),
        };
      })()`);
      checks.push(chk('player-stage', info.stage, `#player-stage visible=${info.stage} tier=${info.stageTier}`));
      checks.push(chk('player-video', info.video && info.videoVisible, `#video-el=${info.video} visible=${info.videoVisible} readyState=${info.readyState} duration=${info.duration} width=${info.videoWidth}`));
      checks.push(chk('player-no-native-controls', info.video && info.controls === false, `video.hasAttribute('controls')=${info.controls}`));
      checks.push(chk('player-timeline', info.timeline && info.timelineVisible && info.timelineSlider, `#player-timeline present=${info.timeline} visible=${info.timelineVisible} slider=${info.timelineSlider}`));
      checks.push(chk('player-volume-separate', info.volume && info.volumeVisible && info.volumeSeparate, `#player-volume present=${info.volume} visible=${info.volumeVisible} distinctFromTimeline=${info.volumeSeparate}`));
      checks.push(chk('player-controls', info.play && info.back, `#player-play visible=${info.play}, #player-back visible=${info.back}`));
      checks.push(chk('player-direct-source', /\/api\/v1\/watch\/stream\/direct\//.test(info.src), `video src="${info.src}"`));
      checks.push(chk('player-loaded', info.readyState >= 1 && Number.isFinite(info.duration) && info.duration > 0, `readyState=${info.readyState} duration=${info.duration}`));
      break;
    }
    case 'read-open-cbz': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const stage = document.querySelector('#reader-stage');
        const ind = document.querySelector('#reader-page-indicator');
        const next = document.querySelector('#reader-next');
        const prev = document.querySelector('#reader-prev');
        const back = document.querySelector('#reader-back');
        const canvases = [...document.querySelectorAll('#reader-stage canvas')].filter(vis);
        return {
          stage: vis(stage), canvases: canvases.length,
          canvasSized: canvases.some((c) => c.width > 0 && c.height > 0),
          indicator: ind ? (ind.innerText || '').trim() : '', indicatorVisible: vis(ind),
          next: vis(next), nextDisabled: next ? Boolean(next.disabled) || next.getAttribute('aria-disabled') === 'true' : null,
          prev: !!prev, back: vis(back),
        };
      })()`);
      checks.push(chk('reader-stage', info.stage && info.back, `#reader-stage visible=${info.stage}, #reader-back visible=${info.back}`));
      checks.push(chk('reader-canvases', info.canvases >= 1 && info.canvasSized, `visible canvases=${info.canvases} nonZeroBitmap=${info.canvasSized}`));
      checks.push(chk('reader-indicator', info.indicatorVisible && /\d+\s*\/\s*\d+/.test(info.indicator), `indicator="${info.indicator}"`));
      checks.push(chk('reader-next-control', info.next && !info.nextDisabled && info.prev, `#reader-next visible=${info.next} enabled=${info.nextDisabled === false}, #reader-prev present=${info.prev}`));
      break;
    }
    case 'read-open-epub': {
      await page.waitForExpression("(() => { const t = document.querySelector('#reader-translate-toggle'); if (!t) return false; if (t.hidden) return false; const cs = getComputedStyle(t); const r = t.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; })()", { timeoutMs: 6000, label: 'translate toggle' }).catch(() => {});
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const stage = document.querySelector('#reader-stage');
        const content = document.querySelector('#novel-content');
        const ind = document.querySelector('#reader-page-indicator');
        const next = document.querySelector('#reader-next');
        const toggle = document.querySelector('#reader-translate-toggle');
        const title = document.querySelector('#reader-title');
        const contentText = ((content && content.innerText) || '').replace(/\\s+/g, ' ').trim();
        return {
          stage: vis(stage), contentLength: contentText.length, snippet: contentText.slice(0, 120),
          indicator: ind ? (ind.innerText || '').trim() : '', indicatorVisible: vis(ind),
          next: vis(next), nextDisabled: next ? Boolean(next.disabled) || next.getAttribute('aria-disabled') === 'true' : null,
          toggle: vis(toggle), togglePressed: toggle ? toggle.getAttribute('aria-pressed') : null, toggleLabel: toggle ? (toggle.innerText || toggle.getAttribute('aria-label') || '').trim() : '',
          title: title ? (title.innerText || '').trim() : '',
          hasTranslatedMarker: contentText.includes('[translated]'),
          hasOriginalHeading: contentText.includes('The Beginning') || contentText.includes('Chapter 1'),
        };
      })()`);
      checks.push(chk('reader-stage', info.stage, `#reader-stage visible=${info.stage}`));
      checks.push(chk('reader-novel-text', info.contentLength > 80 && info.hasOriginalHeading && !info.hasTranslatedMarker, `text=${info.contentLength} chars, heading=${info.hasOriginalHeading}, initialTranslatedMarker=${info.hasTranslatedMarker} "${info.snippet}"`));
      checks.push(chk('reader-indicator', info.indicatorVisible && /\d+/.test(info.indicator), `indicator="${info.indicator}"`));
      checks.push(chk('reader-next-control', info.next, `#reader-next visible=${info.next}`));
      checks.push(chk('reader-translate-toggle', info.toggle && info.togglePressed === 'false', `#reader-translate-toggle visible=${info.toggle} aria-pressed=${info.togglePressed} label="${info.toggleLabel}"`));
      break;
    }
    case 'read-ao3': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; if (typeof el.checkVisibility === 'function' && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const session = document.querySelector('#ao3-session');
        const cards = [...document.querySelectorAll('.ao3-work-card')].filter(vis);
        return {
          session: !!session, sessionVisible: vis(session),
          configured: session ? session.getAttribute('data-configured') : null,
          authenticated: session ? session.getAttribute('data-authenticated') : null,
          sessionText: session ? (session.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 120) : '',
          cards: cards.length, cardsText: cards.map((c) => (c.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 60)),
          input: vis(document.querySelector('#ao3-search-input')),
          sessionConnectedText: /connected|signed in/i.test(session ? session.innerText : ''),
        };
      })()`);
      checks.push(chk('ao3-session', info.session && info.sessionVisible && info.authenticated === 'true', `#ao3-session visible=${info.sessionVisible} data-authenticated=${info.authenticated} data-configured=${info.configured} text="${info.sessionText}"`));
      checks.push(chk('ao3-search-input', info.input, `#ao3-search-input visible=${info.input}`));
      checks.push(chk('ao3-results', info.cards >= 1 && info.cardsText.some((t) => t.includes('Mock AO3 Work')), `result cards=${info.cards} [${info.cardsText.join(' | ')}]`));
      break;
    }
    case 'read-ao3-work': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const accept = document.querySelector('#ao3-import');
        const back = document.querySelector('#ao3-back');
        const text = (document.querySelector('#main-content')?.innerText || document.body.innerText || '').replace(/\\s+/g, ' ');
        return {
          accept: !!accept, acceptTag: accept ? accept.tagName.toLowerCase() : null, acceptHref: accept ? accept.getAttribute('href') : null,
          acceptText: accept ? (accept.innerText || '').trim().slice(0, 60) : '', acceptVisible: vis(accept),
          back: !!back, backHref: back ? back.getAttribute('href') : null,
          hasAuthor: text.includes('mockauthor'), hasFandom: text.includes('Mock Fandom'), hasSummary: /deterministic mock work/i.test(text),
          hasChapters: /Chapter 1|Mock Beginning/i.test(text),
        };
      })()`);
      const expectedLocal = ids.ao3?.localWorkId;
      const acceptOk = info.accept && info.acceptVisible && (info.acceptTag === 'a' ? Boolean(expectedLocal) && String(info.acceptHref || '').includes(`/read/open/${expectedLocal}`) : true);
      checks.push(chk('ao3-work-detail', info.hasAuthor && info.hasFandom && info.hasSummary, `author=${info.hasAuthor} fandom=${info.hasFandom} summary=${info.hasSummary}`));
      checks.push(chk('ao3-chapters', info.hasChapters, `chapter listing present=${info.hasChapters}`));
      checks.push(chk('ao3-import-control', acceptOk, `#ao3-import tag=${info.acceptTag} visible=${info.acceptVisible} href=${info.acceptHref} text="${info.acceptText}" (expected local work ${expectedLocal ?? '?'})`));
      checks.push(chk('ao3-back-link', info.back && info.backHref === '/read/ao3', `#ao3-back href=${info.backHref}`));
      break;
    }
    case 'read-translations': {
      const info = await page.evaluate(`(() => {
        const val = (sel) => { const el = document.querySelector(sel); return el ? String(el.value ?? '') : null; };
        const jobs = [...document.querySelectorAll('#translation-jobs [data-job-id]')].map((j) => ({ id: j.getAttribute('data-job-id'), status: j.getAttribute('data-status'), text: (j.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 100) }));
        const auditRows = [...document.querySelectorAll('#translation-audit tbody tr[data-audit-id], #translation-audit [data-audit-id]')].map((r) => (r.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 100));
        return { provider: val('#tr-provider'), target: val('#tr-target'), model: val('#tr-model'), endpoint: val('#tr-endpoint'), jobs, auditRows, hasForm: !!document.querySelector('#translation-prefs-form') };
      })()`);
      const mockUrl = ids.mocks?.translationUrl || '';
      checks.push(chk('translation-prefs', info.hasForm && info.provider === 'openai' && info.target === 'pt-br' && info.model === 'mock' && info.endpoint === mockUrl, `provider=${info.provider} target=${info.target} model=${info.model} endpoint=${info.endpoint}`));
      checks.push(chk('translation-job-completed', info.jobs.some((j) => j.status === 'completed'), `jobs=${J(info.jobs.map((j) => `${j.id}:${j.status}`))}`));
      checks.push(chk('translation-audit-rows', info.auditRows.length >= 1, `audit rows=${info.auditRows.length} [${info.auditRows[0] || ''}]`));
      break;
    }
    case 'settings': {
      const info = await page.evaluate(`(() => {
        const radios = [...document.querySelectorAll('input[name="theme-preference"]')].map((i) => ({ value: i.value, id: i.id, checked: i.checked }));
        const apiLink = [...document.querySelectorAll('a[href="/settings/api-keys"]')].filter((a) => { const cs = getComputedStyle(a); const r = a.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0; }).length;
        const pw = !!document.querySelector('#settings-password-form, input[type="password"]');
        return { radios, apiLink, pw };
      })()`);
      checks.push(chk('settings-theme-controls', info.radios.length >= 3 && info.radios.some((r) => r.value === 'dark') && info.radios.some((r) => r.value === 'light') && info.radios.some((r) => r.value === 'auto'), `theme radios=${J(info.radios.map((r) => `${r.value}${r.checked ? '*' : ''}`))}`));
      checks.push(chk('settings-api-keys-link', info.apiLink >= 1, `visible links to /settings/api-keys=${info.apiLink}`));
      checks.push(chk('settings-password-form', info.pw, `password change form present=${info.pw}`));
      break;
    }
    case 'settings-api-keys': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const rows = [...document.querySelectorAll('li.api-key-item')].map((li) => ({ id: li.getAttribute('data-key-id'), name: (li.querySelector('.api-key-name')?.innerText || '').trim(), visible: vis(li) }));
        const create = document.querySelector('#api-key-create');
        return { rows, create: vis(create), createText: create ? (create.innerText || '').trim() : '' };
      })()`);
      checks.push(chk('api-keys-list', info.rows.length >= 1 && info.rows.some((r) => r.visible && r.name.includes('audit-seeded-key')), `rows=${J(info.rows.map((r) => r.name))}`));
      checks.push(chk('api-keys-create-trigger', info.create, `#api-key-create visible=${info.create} text="${info.createText}"`));
      break;
    }
    case 'account': {
      const info = await page.evaluate(`(() => ({
        heading: (document.querySelector('#account-profile-heading')?.innerText || '').trim(),
        adminLink: !!document.querySelector('#account-go-admin, a[href="/admin/overview"]'),
        signOut: !!document.querySelector('#account-sign-out'),
      }))()`);
      checks.push(chk('account-profile', info.heading.includes(ids.admin.username), `heading="${info.heading}"`));
      checks.push(chk('account-controls', info.adminLink && info.signOut, `adminLink=${info.adminLink} signOut=${info.signOut}`));
      break;
    }
    case 'admin-overview': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; };
        const tabs = [...document.querySelectorAll('#admin-tabs [role="tab"], #admin-tabs a')].filter(vis);
        const active = [...document.querySelectorAll('#admin-tabs [aria-selected="true"], #admin-tabs [aria-current="page"], #admin-tabs .is-active')].map((t) => (t.innerText || '').trim());
        const back = document.querySelector('#admin-back');
        const text = (document.querySelector('#admin-view')?.innerText || '').replace(/\\s+/g, ' ');
        return { tabs: tabs.map((t) => (t.innerText || '').trim().slice(0, 30)), active, backHref: back ? back.getAttribute('href') : null, backVisible: vis(back), textLen: text.length, hasOverview: /overview|health|uptime|version|storage/i.test(text), sessions: !!document.querySelector('#admin-sessions') };
      })()`);
      checks.push(chk('admin-tabs', info.tabs.length >= 6 && info.active.length >= 1, `tabs=${info.tabs.length} [${info.tabs.join(' | ')}] active=${J(info.active)}`));
      checks.push(chk('admin-back', info.backVisible && info.backHref === '/watch/home', `#admin-back href=${info.backHref} visible=${info.backVisible}`));
      checks.push(chk('admin-overview-content', info.textLen > 40 && info.hasOverview, `#admin-view text=${info.textLen} chars, overview-ish=${info.hasOverview}, #admin-sessions=${info.sessions}`));
      break;
    }
    case 'admin-libraries': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; };
        const rows = [...document.querySelectorAll('tr[data-library-id]')].map((r) => ({ id: r.getAttribute('data-library-id'), text: (r.innerText || '').replace(/\\s+/g, ' ').trim().slice(0, 120), visible: vis(r) }));
        const scanBtns = [...document.querySelectorAll('[data-action="scan"]')].filter(vis).length;
        return { rows, scanBtns, add: vis(document.querySelector('#admin-add-library')), scanAll: vis(document.querySelector('#admin-scan-all, [data-action="scan-all"]')), text: (document.querySelector('#admin-view')?.innerText || '').replace(/\\s+/g, ' ') };
      })()`);
      checks.push(chk('admin-libraries-rows', info.rows.length >= 1 && info.rows.some((r) => r.visible && /Watch Fixtures|Manga Fixtures|Novel Fixtures/i.test(r.text)), `rows=${info.rows.length} [${info.rows.map((r) => r.text.slice(0, 36)).join(' | ')}]`));
      checks.push(chk('admin-libraries-controls', info.add && info.scanBtns >= 1, `#admin-add-library visible=${info.add}, visible scan buttons=${info.scanBtns}, scanAll=${info.scanAll}`));
      break;
    }
    case 'admin-users': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; };
        const rows = [...document.querySelectorAll('tr[data-user-id]')].map((r) => (r.innerText || '').replace(/\\s+/g, ' ').trim());
        return { rows, matrix: !!document.querySelector('#admin-access-matrix'), sessions: !!document.querySelector('#admin-sessions'), apiKeys: !!document.querySelector('#admin-api-keys'), addUser: vis(document.querySelector('#admin-add-user, [data-action="add-user"]')) };
      })()`);
      checks.push(chk('admin-users-rows', info.rows.length >= 2 && info.rows.some((t) => /bob/i.test(t)) && info.rows.some((t) => /admin/i.test(t)), `rows=${info.rows.length} [${info.rows.map((t) => t.slice(0, 40)).join(' | ')}]`));
      checks.push(chk('admin-users-acl', info.matrix && info.sessions, `#admin-access-matrix=${info.matrix}, #admin-sessions=${info.sessions}, #admin-api-keys=${info.apiKeys}`));
      break;
    }
    case 'admin-tasks': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0 && r.height > 0; };
        const rows = [...document.querySelectorAll('tr[data-task-id]')].map((r) => ({ id: r.getAttribute('data-task-id'), kind: r.getAttribute('data-task-kind'), run: !!r.querySelector('[data-action="run"]'), toggle: !!r.querySelector('[data-action="toggle"]'), cancel: !!r.querySelector('[data-action="cancel"]') }));
        return { rows, runs: !!document.querySelector('#admin-task-runs') };
      })()`);
      checks.push(chk('admin-tasks-rows', info.rows.length >= 3 && info.rows.every((r) => r.run && r.toggle && r.cancel), `rows=${info.rows.length} kinds=[${info.rows.map((r) => r.kind).join(',')}]`));
      checks.push(chk('admin-task-runs', info.runs, `#admin-task-runs present=${info.runs}`));
      break;
    }
    case 'admin-activity': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0; };
        const rows = [...document.querySelectorAll('tr[data-activity-id]')];
        return { rows: rows.length, kind: vis(document.querySelector('#activity-kind')), level: vis(document.querySelector('#activity-level')), table: !!document.querySelector('#admin-activity-table') };
      })()`);
      checks.push(chk('admin-activity-rows', info.rows >= 1 && info.table, `activity rows=${info.rows}, table=${info.table}`));
      checks.push(chk('admin-activity-filters', info.kind && info.level, `#activity-kind visible=${info.kind}, #activity-level visible=${info.level}`));
      break;
    }
    case 'admin-settings': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && r.width > 0; };
        const form = document.querySelector('#admin-settings-form');
        const fields = form ? form.querySelectorAll('input:not([type="hidden"]), select, textarea').length : 0;
        return { form: !!form, fields, save: vis(document.querySelector('#admin-settings-save')), exportBtn: vis(document.querySelector('#admin-backup-export')), backup: !!document.querySelector('#admin-backup') };
      })()`);
      checks.push(chk('admin-settings-form', info.form && info.fields >= 3 && info.save, `form=${info.form} fields=${info.fields} save=${info.save}`));
      checks.push(chk('admin-backup-section', info.exportBtn && info.backup, `export=${info.exportBtn} #admin-backup=${info.backup}`));
      break;
    }
    case 'invalid-watch-item': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const alerts = [...document.querySelectorAll('[role="alert"]')].filter(vis).map((a) => (a.innerText || '').replace(/\\s+/g, ' ').trim());
        const retries = [...document.querySelectorAll('button, a[href]')].filter((b) => vis(b) && /retry|try again/i.test(b.innerText || b.getAttribute('aria-label') || '')).map((b) => (b.innerText || '').trim());
        const h1 = [...document.querySelectorAll('h1')].filter(vis).map((h) => (h.innerText || '').trim());
        return { alerts, retries, h1 };
      })()`);
      const messageOk = info.alerts.some((t) => /(error|not found|unable|couldn|failed|missing|gone|try again)/i.test(t));
      checks.push(chk('error-alert', messageOk, `visible alerts=${J(info.alerts)}`));
      checks.push(chk('error-retry', info.retries.length >= 1, `visible retry controls=${J(info.retries)}`));
      checks.push(chk('error-heading', info.h1.length === 1, `visible h1=${J(info.h1)}`));
      break;
    }
    case 'not-found': {
      const info = await page.evaluate(`(() => {
        const vis = (el) => { if (!el) return false; const cs = getComputedStyle(el); const r = el.getBoundingClientRect(); return cs.display !== 'none' && cs.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
        const text = (document.querySelector('#main-content')?.innerText || document.body.innerText || '').replace(/\\s+/g, ' ');
        const links = [...document.querySelectorAll('a[href]')].filter((a) => vis(a) && ['/', '/watch/home', '/read/home'].includes(a.getAttribute('href'))).map((a) => ({ href: a.getAttribute('href'), text: (a.innerText || '').trim() }));
        return { text, links };
      })()`);
      const messageOk = /(not found|404|can'?t find|couldn'?t find|doesn'?t exist|missing|no such)/i.test(info.text);
      checks.push(chk('notfound-message', messageOk, `text snippet="${info.text.slice(0, 120)}"`));
      checks.push(chk('notfound-home-link', info.links.length >= 1, `visible home links=${J(info.links)}`));
      break;
    }
    default:
      break;
  }
  return checks;
}
