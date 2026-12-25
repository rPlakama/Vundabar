// Vundabar literature metadata audit — HTTP catalog collection, reader
// availability probes, search/tag probes and series-order checks.

import { mapLimit, orderMarker, naturalCmp, round, truncate } from './metadata-common.mjs';
import { listReadLibraries } from './metadata-server.mjs';

function sniffMagic(buf) {
  if (!buf || buf.length < 4) return 'empty';
  if (buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) return 'jpeg';
  if (buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47) return 'png';
  if (buf.subarray(0, 4).toString('ascii') === 'GIF8') return 'gif';
  if (buf.subarray(0, 4).toString('ascii') === 'RIFF' && buf.subarray(8, 12).toString('ascii') === 'WEBP') return 'webp';
  if (buf.subarray(0, 4).toString('ascii') === '%PDF') return 'pdf';
  if (buf.subarray(0, 2).toString('ascii') === 'PK') return 'zip';
  return 'other';
}

/** Raw GET that preserves bytes (covers, pages) with the audit session cookie. */
export async function rawGet(client, path, { timeoutMs = 120000 } = {}) {
  const url = path.startsWith('http') ? path : `${client.baseUrl}${path}`;
  const started = Date.now();
  try {
    const res = await fetch(url, {
      headers: { Cookie: client.cookieHeader(), Accept: '*/*' },
      signal: AbortSignal.timeout(timeoutMs),
      redirect: 'manual',
    });
    const buf = Buffer.from(await res.arrayBuffer());
    return {
      url,
      status: res.status,
      ok: res.ok,
      content_type: res.headers.get('content-type'),
      bytes: buf.length,
      magic: sniffMagic(buf),
      etag: res.headers.get('etag'),
      cache_control: res.headers.get('cache-control'),
      ms: Date.now() - started,
    };
  } catch (error) {
    return { url, status: 0, ok: false, error: String(error.message || error), ms: Date.now() - started };
  }
}

/** Paginate `/read/libraries/{id}/works` in natural title order. */
async function fetchLibraryWorks(client, library, log) {
  const works = [];
  let cursor = '';
  let pages = 0;
  let error = null;
  for (;;) {
    const params = new URLSearchParams({ limit: '100', sort: 'title', order: 'asc' });
    if (cursor) params.set('cursor', cursor);
    const res = await client.get(`/api/v1/read/libraries/${library.id}/works?${params}`);
    if (!res.ok) {
      error = `HTTP ${res.status} ${truncate(res.text, 160)}`;
      break;
    }
    const body = res.json || {};
    works.push(...(body.works || []));
    pages += 1;
    cursor = body.next_cursor || body.page?.next_cursor || '';
    if (!cursor || pages > 200) break;
  }
  if (error) log.warn(`works pagination for ${library.name}: ${error}`);
  return { works, pages, error };
}

/**
 * Collect the full Read catalog: cards, per-work detail extras (language,
 * source_path, metadata_source, neighbors, chapters), series detail/order,
 * facets and search probes. No writes.
 */
export async function collectCatalog(client, { log }) {
  const started = Date.now();
  const libraries = await listReadLibraries(client);
  const perLibrary = [];
  for (const lib of libraries) {
    const { works, pages, error } = await fetchLibraryWorks(client, lib, log);
    perLibrary.push({ library: lib, works, pages, error });
    log.info(`catalog: ${lib.name} — ${works.length} works in ${pages} page(s)${error ? ` (error: ${error})` : ''}`);
  }
  const cards = perLibrary.flatMap((entry) => entry.works.map((work) => ({ ...work, library_name: entry.library.name })));
  log.info(`catalog: fetching details for ${cards.length} works…`);
  let detailDone = 0;
  const enriched = await mapLimit(cards, 8, async (card) => {
    const res = await client.get(`/api/v1/read/works/${card.id}`);
    detailDone += 1;
    if (detailDone % 200 === 0) log.debug(`details ${detailDone}/${cards.length}`);
    if (!res.ok) {
      return { ...card, detail_ok: false, detail_error: `HTTP ${res.status} ${truncate(res.text, 120)}` };
    }
    const detail = res.json || {};
    return {
      ...card,
      library_name: card.library_name,
      source_path: detail.source_path ?? null,
      language: detail.language ?? null,
      metadata_source: detail.metadata_source ?? null,
      detail_series: detail.series ?? null,
      has_palette: Boolean(detail.palette),
      chapters: (detail.chapters || []).map((c) => ({ index: c.index, title: c.title, word_count: c.word_count })),
      neighbors: detail.neighbors
        ? {
            prev_id: detail.neighbors.prev_work?.id ?? null,
            next_id: detail.neighbors.next_work?.id ?? null,
            index: detail.neighbors.index,
            total: detail.neighbors.total,
          }
        : null,
      detail_ok: true,
      detail_error: null,
    };
  });
  log.info(`catalog: details done (${Math.round((Date.now() - started) / 1000)}s)`);

  // Series detail + natural order (only series that have works in the catalog).
  const seriesIds = [...new Set(enriched.map((w) => w.series_id).filter((id) => id !== null && id !== undefined))].sort((a, b) => a - b);
  const series = [];
  for (const id of seriesIds) {
    const res = await client.get(`/api/v1/read/series/${id}`);
    if (!res.ok) {
      series.push({ id, error: `HTTP ${res.status}`, works: [] });
      continue;
    }
    const body = res.json || {};
    series.push({
      id,
      library_id: body.series?.library_id ?? null,
      title: body.series?.title ?? null,
      work_count: body.series?.work_count ?? (body.works || []).length,
      has_palette: Boolean(body.palette),
      resume_work_id: body.resume_work?.id ?? null,
      works: (body.works || []).map((w) => ({ id: w.id, title: w.title, format: w.format, kind: w.kind, author: w.author ?? null, year: w.year ?? null })),
    });
  }
  log.info(`catalog: ${series.length} series detail(s) fetched`);

  // Facets per library.
  const facets = {};
  for (const lib of libraries) {
    const res = await client.get(`/api/v1/read/libraries/${lib.id}/facets`);
    facets[lib.name] = res.ok ? res.json : { error: `HTTP ${res.status}` };
  }

  // Search probes: `@tag` filters (top ingested tags + declared ComicInfo tags)
  // and free-text title lookups.
  const tagCounts = {};
  for (const w of enriched) for (const tag of w.tags || []) tagCounts[tag] = (tagCounts[tag] || 0) + 1;
  const topTags = Object.entries(tagCounts)
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 6)
    .map(([tag]) => tag);
  const declaredTagProbes = ['Horror', 'Action', 'Fantasy', 'Manga', 'Seinen', 'Supernatural', 'Romance'];
  const tagProbes = [...new Set([...topTags, ...declaredTagProbes])];
  const search = { tags: [], text: [] };
  for (const tag of tagProbes) {
    const q = /\s/.test(tag) ? `@"${tag}"` : `@${tag}`;
    const res = await client.get(`/api/v1/search?space=read&q=${encodeURIComponent(q)}&limit=20`);
    const body = res.ok ? res.json : null;
    search.tags.push({
      tag,
      q,
      status: res.status,
      ok: res.ok,
      total: body?.total ?? null,
      include_tags: body?.include_tags ?? null,
      mode: body?.mode ?? null,
      matched: (body?.results || []).map((r) => ({ id: r.entry_id, kind: r.kind, title: r.title, matched_tags: r.matched_tags || [] })),
      error: res.ok ? null : `HTTP ${res.status} ${truncate(res.text, 120)}`,
    });
  }
  for (const q of ['Vinland Saga', 'Golden Kamuy', 'Konosuba', 'Lord of Mysteries', 'The Greatest Estate Developer', 'HighQualitySoftwareEnginnering']) {
    const res = await client.get(`/api/v1/search?space=read&q=${encodeURIComponent(q)}&limit=10`);
    const body = res.ok ? res.json : null;
    search.text.push({
      q,
      status: res.status,
      ok: res.ok,
      total: body?.total ?? null,
      mode: body?.mode ?? null,
      hits: (body?.results || []).slice(0, 10).map((r) => ({ id: r.entry_id, kind: r.kind, title: r.title, library: r.library_name, matched_tags: r.matched_tags || [] })),
      error: res.ok ? null : `HTTP ${res.status} ${truncate(res.text, 120)}`,
    });
  }

  // Per-library summary derived from cards.
  const byLibrary = {};
  for (const entry of perLibrary) {
    const works = enriched.filter((w) => w.library_id === entry.library.id);
    const byFormat = {};
    const byKind = {};
    for (const w of works) {
      byFormat[w.format] = (byFormat[w.format] || 0) + 1;
      byKind[w.kind] = (byKind[w.kind] || 0) + 1;
    }
    byLibrary[entry.library.name] = {
      library_id: entry.library.id,
      kind: entry.library.kind,
      root_path: entry.library.root_path,
      entry_count: entry.library.entry_count ?? null,
      works: works.length,
      series_works: works.filter((w) => w.series_id !== null).length,
      series_ids: [...new Set(works.map((w) => w.series_id).filter((id) => id !== null))].length,
      by_format: byFormat,
      by_kind: byKind,
      pages: entry.pages,
      error: entry.error,
      detail_errors: works.filter((w) => !w.detail_ok).length,
    };
  }
  const catalog = {
    collected_at: new Date().toISOString(),
    duration_s: round((Date.now() - started) / 1000, 1),
    libraries: libraries.map((lib) => ({ ...lib })),
    by_library: byLibrary,
    works: enriched,
    series,
    series_ids: seriesIds,
    facets,
    search,
    tag_counts: tagCounts,
  };
  log.info(`catalog collected in ${catalog.duration_s}s: ${enriched.length} works, ${series.length} series`);
  return catalog;
}

// ---------------------------------------------------------------------------
// Reader availability probes
// ---------------------------------------------------------------------------

const READER_SPECS = [
  { label: 'manga cbz (ComicInfo, multi-chapter volume)', library: 'Mangas', match: /Golden Kamuy.*Vol\. 11\.cbz$/, kind: 'fixed' },
  { label: 'manga cbz (ComicInfo, chapter naming)', library: 'Mangas', match: /Tokyo Ghoul.*Cap[ií]tulo 10 \[ShadowCam\]\.cbz$/i, kind: 'fixed' },
  { label: 'manga cbr (RAR)', library: 'Mangas', match: /Trigun Maximum.*\.cbr$/, kind: 'fixed' },
  { label: 'manga cbr (JoJo Part 7)', library: 'Mangas', match: /Part 7 Steel Ball Run.*Vol\. 100.*\.cbr$/, kind: 'fixed' },
  { label: 'manga pdf (page render)', library: 'Mangas', match: /Vinland Saga.*Vol\.01\.pdf$/, kind: 'fixed' },
  { label: 'manga epub in manga library', library: 'Mangas', match: /The Greatest Estate Developer.*\/100\.epub$/, kind: 'reflow' },
  { label: 'novel epub (OPF chapters)', library: 'Novels', match: /Konosuba.*Volume 01.*\.epub$/, kind: 'reflow' },
  { label: 'novel epub (single-file web novel)', library: 'Novels', match: /Lord of Mysteries\/Lord of Mysteries\.epub$/, kind: 'reflow' },
  { label: 'novel html (bare HTML in novels root)', library: 'Novels', match: /RE: Zero\/.*\.html$/, kind: 'reflow' },
  { label: 'doujinshi cbz (one-shot)', library: 'Doujinshi', match: /nhentai-234744/, kind: 'fixed' },
  { label: 'book epub (pt-BR)', library: 'Books', match: /Guerra_dos_Chips\.epub$/, kind: 'reflow' },
  { label: 'book epub (fanfiction)', library: 'Books', match: /Capella IF.*\.epub$/, kind: 'reflow' },
  { label: 'article pdf', library: 'Articles', match: /HighQualitySoftwareEnginnering\.pdf$/, kind: 'fixed' },
];

/**
 * Probe reader endpoints for a representative work per library/format:
 * /pages manifest, first page OR /chapters/0, cover bytes, neighbors.
 */
export async function collectReaderChecks(client, { catalog, log, specs = READER_SPECS }) {
  const started = Date.now();
  const checks = [];
  for (const spec of specs) {
    const work = catalog.works.find((w) => w.library_name === spec.library && spec.match.test(w.source_path || ''));
    if (!work) {
      checks.push({ label: spec.label, library: spec.library, found: false, note: 'work not in catalog (or path mismatch)' });
      continue;
    }
    const entry = {
      label: spec.label,
      library: spec.library,
      found: true,
      work_id: work.id,
      title: work.title,
      format: work.format,
      reader_kind: work.reader_kind,
      path: work.source_path,
      page_count_card: work.page_count,
      chapter_count_card: work.chapter_count,
      cover_url_card: work.cover_url,
      has_palette: work.has_palette,
      neighbors: work.neighbors,
    };
    // Cover.
    if (work.cover_url) {
      const cover = await rawGet(client, work.cover_url);
      entry.cover = { url: work.cover_url, ...cover };
    } else {
      entry.cover = { url: null, status: 0, ok: false, note: 'card has no cover_url' };
    }
    // Pages manifest.
    const manifestRes = await client.get(`/api/v1/read/works/${work.id}/pages`);
    entry.pages_manifest = {
      status: manifestRes.status,
      ok: manifestRes.ok,
      reader_kind: manifestRes.json?.reader_kind ?? null,
      format: manifestRes.json?.format ?? null,
      page_count: manifestRes.json?.page_count ?? null,
      pages_len: (manifestRes.json?.pages || []).length,
      chapters_len: (manifestRes.json?.chapters || []).length,
      first_page_url: manifestRes.json?.pages?.[0]?.url ?? null,
      error: manifestRes.ok ? null : truncate(manifestRes.text, 160),
    };
    if (manifestRes.ok) {
      if (entry.pages_manifest.pages_len > 0) {
        const page = await rawGet(client, `/api/v1/read/works/${work.id}/pages/0`);
        entry.first_page = page;
      }
      if (entry.pages_manifest.chapters_len > 0 || work.reader_kind === 'reflowable') {
        const ch = await client.get(`/api/v1/read/works/${work.id}/chapters/0`);
        entry.chapter0 = {
          status: ch.status,
          ok: ch.ok,
          title: ch.json?.title ?? null,
          word_count: ch.json?.word_count ?? null,
          html_len: ch.json?.html ? ch.json.html.length : 0,
          translated: ch.json?.translated ?? null,
          total_chapters: ch.json?.total_chapters ?? null,
          error: ch.ok ? null : truncate(ch.text, 160),
        };
        // Front matter (cover/title page) is often an empty text chapter; also
        // probe the chapter with the largest word count to prove real content
        // is served from chapter_cache.
        const chapters = work.chapters || [];
        const best = chapters.reduce((acc, c) => ((c.word_count ?? 0) > (acc?.word_count ?? -1) ? c : acc), null);
        const bestIdx = best && (best.word_count ?? 0) > 0 ? best.index : Math.min(1, Math.max(0, entry.pages_manifest.chapters_len - 1));
        const chBest = bestIdx === 0 ? ch : await client.get(`/api/v1/read/works/${work.id}/chapters/${bestIdx}`);
        entry.chapter_best = {
          index: bestIdx,
          status: chBest.status,
          ok: chBest.ok,
          title: chBest.json?.title ?? null,
          word_count: chBest.json?.word_count ?? null,
          html_len: chBest.json?.html ? chBest.json.html.length : 0,
          error: chBest.ok ? null : truncate(chBest.text, 160),
        };
      }
    }
    checks.push(entry);
    log.debug(`reader: ${spec.label} → pages ${entry.pages_manifest.status}, cover ${entry.cover.status}`);
    await new Promise((r) => setTimeout(r, 20));
  }
  const summary = {
    probes: checks.length,
    found: checks.filter((c) => c.found).length,
    pages_ok: checks.filter((c) => c.pages_manifest?.ok).length,
    first_page_ok: checks.filter((c) => c.first_page?.ok && c.first_page?.magic !== 'other' && c.first_page?.bytes > 500).length,
    chapter0_ok: checks.filter((c) => c.chapter0?.ok && c.chapter0?.html_len > 0).length,
    chapter_best_ok: checks.filter((c) => c.chapter_best?.ok && c.chapter_best?.html_len > 500).length,
    cover_ok: checks.filter((c) => c.cover?.ok && c.cover?.bytes > 500 && c.cover?.magic !== 'other').length,
    covers_missing: checks.filter((c) => c.found && !c.cover?.url).length,
  };
  const result = { generated_at: new Date().toISOString(), duration_s: round((Date.now() - started) / 1000, 1), specs: checks, summary };
  log.info(`reader checks: ${summary.pages_ok}/${summary.found} page manifests OK, ${summary.cover_ok}/${summary.found} covers OK, ${summary.first_page_ok} first pages, ${summary.chapter0_ok} chapter-0 OK, ${summary.chapter_best_ok} chapter-content OK`);
  return result;
}

// ---------------------------------------------------------------------------
// Ordering / series grouping checks (independent of the server's order code)
// ---------------------------------------------------------------------------

function actualMarker(work) {
  const base = String(work.source_path || '').split('/').pop() || '';
  return orderMarker(work.title, base);
}

/**
 * Inspect `/read/series/{id}` order + library (`sort=title`) order:
 *  - numeric inversions among main (non-extra) works with the same marker kind
 *  - extras placement (before/after main works)
 *  - whether naive lexicographic ordering would have failed but natural order held
 *  - neighbor adjacency inside each series (prev/next = adjacent series works)
 */
export function analyzeOrdering({ catalog }) {
  const workById = new Map(catalog.works.map((w) => [w.id, w]));
  const perSeries = [];
  let totalInversions = 0;
  let totalNeighborMismatch = 0;
  for (const s of catalog.series) {
    if (!s.works || s.works.length === 0) continue;
    const items = s.works.map((w, index) => {
      const full = workById.get(w.id) || w;
      const marker = actualMarker(full);
      return {
        index,
        id: w.id,
        title: w.title,
        marker: marker.kind ? `${marker.kind}:${marker.value}${marker.extra ? '(extra)' : ''}` : '(none)',
        kind: marker.kind,
        value: marker.value,
        extra: marker.extra,
      };
    });
    const inversions = [];
    for (let i = 0; i < items.length; i += 1) {
      for (let j = i + 1; j < items.length; j += 1) {
        const a = items[i];
        const b = items[j];
        if (!a.kind || !b.kind || a.kind !== b.kind || a.extra || b.extra) continue;
        if (a.value > b.value) {
          inversions.push({ a: { id: a.id, title: a.title, marker: a.marker }, b: { id: b.id, title: b.title, marker: b.marker } });
        }
      }
    }
    // Extras placement: are any non-extra works after an extra work?
    let seenExtra = false;
    let extrasBeforeMain = 0;
    for (const item of items) {
      if (item.extra) seenExtra = true;
      else if (seenExtra) extrasBeforeMain += 1;
    }
    // Naive lexicographic ordering of numeric markers (as strings) would differ.
    const numeric = items.filter((i) => i.kind && !i.extra);
    const lexNaive = [...numeric].sort((a, b) => String(a.value).localeCompare(String(b.value)));
    const lexFails = lexNaive.some((item, idx) => item.id !== numeric[idx]?.id);
    // Neighbor adjacency inside the series (works order vs detail.neighbors).
    let neighborChecked = 0;
    let neighborMismatch = 0;
    const neighborExamples = [];
    for (let i = 1; i < items.length - 1; i += 1) {
      const full = workById.get(items[i].id);
      if (!full?.neighbors) continue;
      neighborChecked += 1;
      const wantPrev = items[i - 1].id;
      const wantNext = items[i + 1].id;
      const ok = full.neighbors.prev_id === wantPrev && full.neighbors.next_id === wantNext;
      if (!ok) {
        neighborMismatch += 1;
        if (neighborExamples.length < 3) {
          neighborExamples.push({
            work_id: full.id,
            title: full.title,
            got: { prev: full.neighbors.prev_id, next: full.neighbors.next_id },
            want: { prev: wantPrev, next: wantNext },
          });
        }
      }
    }
    totalInversions += inversions.length;
    totalNeighborMismatch += neighborMismatch;
    perSeries.push({
      id: s.id,
      library_id: s.library_id,
      title: s.title,
      order_source: 'api /read/series/{id}',
      works: items.length,
      markers: items.map((i) => i.marker),
      first_titles: items.slice(0, 6).map((i) => i.title),
      last_titles: items.slice(-3).map((i) => i.title),
      inversions: inversions.slice(0, 8),
      inversion_count: inversions.length,
      extras_present: items.some((i) => i.extra),
      extras_last: items.some((i) => i.extra) ? extrasBeforeMain === 0 : null,
      lexicographic_would_fail: lexFails,
      neighbor_checked: neighborChecked,
      neighbor_mismatch: neighborMismatch,
      neighbor_examples: neighborExamples,
    });
  }

  // Library order (`sort=title` = natural sort_title): series contiguity and
  // agreement with `/read/series/{id}` order.
  const libraryChecks = [];
  for (const [name, summary] of Object.entries(catalog.by_library)) {
    const works = catalog.works.filter((w) => w.library_name === name);
    const positions = new Map(works.map((w, idx) => [w.id, idx]));
    for (const s of catalog.series.filter((ser) => ser.library_id === summary.library_id)) {
      const ids = s.works.map((w) => w.id);
      const pos = ids.map((id) => positions.get(id)).filter((p) => p !== undefined);
      const sorted = [...pos].sort((a, b) => a - b);
      const contiguous = sorted.length > 0 && sorted[sorted.length - 1] - sorted[0] === sorted.length - 1;
      const sameOrder = pos.every((p, i) => p === sorted[i]);
      libraryChecks.push({
        library: name,
        series_id: s.id,
        series: s.title,
        works: ids.length,
        contiguous,
        library_order_matches_series_order: sameOrder,
        position_span: sorted.length ? [sorted[0], sorted[sorted.length - 1]] : null,
      });
    }
  }
  return {
    per_series: perSeries,
    library_series_checks: libraryChecks,
    totals: {
      series: perSeries.length,
      works_with_marker: perSeries.reduce((sum, s) => sum + s.markers.filter((m) => m !== '(none)').length, 0),
      inversions: totalInversions,
      series_with_inversions: perSeries.filter((s) => s.inversion_count > 0).length,
      series_lexicographic_would_fail: perSeries.filter((s) => s.lexicographic_would_fail).length,
      series_with_extras: perSeries.filter((s) => s.extras_present).length,
      extras_df: perSeries.filter((s) => s.extras_present && s.extras_last === false).length,
      neighbor_checked: perSeries.reduce((sum, s) => sum + s.neighbor_checked, 0),
      neighbor_mismatch: totalNeighborMismatch,
      library_series_non_contiguous: libraryChecks.filter((c) => !c.contiguous).length,
      library_order_differs: libraryChecks.filter((c) => !c.library_order_matches_series_order).length,
    },
  };
}

/** Deterministic natural-order sanity helpers used by the report. */
export function naturalOrderSelfCheck() {
  const pairs = [
    ['Vol. 2', 'Vol. 10'],
    ['Vol. 02', 'Vol. 10'],
    ['Ch. 2', 'Ch. 10'],
    ['Capítulo 10', 'Capítulo 100'],
    ['Capítulo 2', 'Capítulo 10'],
    ['c002: The Two Great Spires', 'c010: something'],
    ['100.epub', '10.epub'],
  ];
  return pairs.map(([a, b]) => ({ a, b, natural: naturalCmp(a, b) < 0 }));
}
