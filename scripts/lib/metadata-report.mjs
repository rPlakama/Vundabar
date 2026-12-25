// Vundabar literature metadata audit — analysis, summary.json and summary.md
// rendering. Pure functions over the collected artifacts (no server/network),
// so `--report-only` can rebuild the report from a finished run.

import {
  PROVIDER_IDS,
  normalizeLoose,
  round,
  titleNoise,
  truncate,
} from './metadata-common.mjs';
import { analyzeOrdering } from './metadata-collect.mjs';

const COMICINFO_GENRE_FIELDS = ['Genre', 'Tags'];
const EXPECTED_SERIES_SPOT = ['Golden Kamuy', 'Vagabond', 'Tokyo Ghoul', 'Vinland Saga', 'The Boxer', 'The Bugle Call', 'Greatest Estate Developer', 'JoJo', 'Konosuba', 'Mushoku Tensei', 'Re:Zero', 'Beginning After The End', 'Apotecaria', 'Overlord', 'Mob Psycho', 'Trigun', 'Centuria', 'Blood on the Tracks', 'Hells Paradise', 'Kenki'];

function normYear(value) {
  const m = String(value ?? '').match(/(?:19|20)\d{2}/);
  return m ? Number.parseInt(m[0], 10) : null;
}

function declaredTokens(gtFile) {
  const c = gtFile?.container;
  const tokens = [];
  if (!c) return tokens;
  if (c.comicinfo) {
    for (const field of COMICINFO_GENRE_FIELDS) {
      for (const part of String(c.comicinfo[field] || '').split(/[,;]/)) {
        const t = part.trim();
        if (t && t.length <= 60) tokens.push(t);
      }
    }
  }
  if (c.opf?.subjects) {
    for (const s of c.opf.subjects) {
      const t = String(s).trim();
      if (t && t.length <= 60) tokens.push(t);
    }
  }
  return [...new Set(tokens.map((t) => t.toLowerCase()))].map((lower) => ({ lower, raw: tokens.find((t) => t.toLowerCase() === lower) }));
}

function declaredTitleOf(gtFile) {
  const c = gtFile?.container;
  if (!c) return null;
  return c.comicinfo?.Title || c.opf?.title || c.info?.title || null;
}

function declaredAuthorsOf(gtFile) {
  const c = gtFile?.container;
  if (!c) return [];
  const out = [];
  if (c.comicinfo?.Writer) out.push(...String(c.comicinfo.Writer).split(',').map((s) => s.trim()).filter(Boolean));
  if (c.opf?.creators) out.push(...c.opf.creators);
  return out;
}

function declaredLanguageOf(gtFile) {
  const c = gtFile?.container;
  if (!c) return null;
  return c.comicinfo?.Language || c.comicinfo?.LanguageISO || c.opf?.language || null;
}

function declaredYearOf(gtFile) {
  const c = gtFile?.container;
  if (!c) return null;
  return normYear(c.comicinfo?.Year || c.opf?.date);
}

function declaredOverviewOf(gtFile) {
  const c = gtFile?.container;
  if (!c) return null;
  return c.comicinfo?.Summary || c.opf?.description || null;
}

function titleMatchesDeclared(stored, declared) {
  if (!declared) return null;
  const a = normalizeLoose(stored);
  const b = normalizeLoose(declared);
  if (!a || !b) return null;
  return a === b || a.includes(b) || b.includes(a);
}

function authorMatchesDeclared(storedAuthor, declaredAuthors) {
  if (!declaredAuthors.length) return null;
  const stored = normalizeLoose(storedAuthor || '');
  if (!stored) return false;
  return declaredAuthors.some((name) => {
    const n = normalizeLoose(name);
    if (!n) return false;
    return stored.includes(n) || n.includes(stored);
  });
}

function languageMatches(stored, declared) {
  if (!declared) return null;
  if (!stored) return false;
  const a = String(stored).toLowerCase().trim();
  const b = String(declared).toLowerCase().trim();
  return a === b || a.startsWith(`${b}-`) || b.startsWith(`${a}-`) || a.startsWith(b) || b.startsWith(a);
}

function yearMatches(stored, declared) {
  if (!declared) return null;
  return stored === declared;
}

function overviewMatches(stored, declared) {
  if (!declared) return null;
  if (!stored) return false;
  const a = normalizeLoose(stored);
  // Declared EPUB descriptions are HTML (decoded); strip markup before
  // comparing with the server's cleaned overview.
  const b = normalizeLoose(String(declared).replace(/<[^>]*>/g, ' ').replace(/&[a-z#0-9]+;/gi, ' '));
  if (!a || !b) return false;
  const n = Math.min(a.length, b.length, 120);
  return a.slice(0, n) === b.slice(0, n) || a.includes(b.slice(0, Math.min(60, b.length))) || b.includes(a.slice(0, Math.min(60, a.length)));
}

function expectedCover(gtFile) {
  const c = gtFile?.container;
  if (!c) return null;
  if (c.kind === 'cbz' || c.kind === 'cbr') return c.page_images > 0;
  if (c.kind === 'pdf') return (c.pages ?? 0) > 0;
  if (c.kind === 'epub') return true; // embedded cover or sibling fallback
  return null;
}

// ---------------------------------------------------------------------------
// Coverage + declared-vs-ingested
// ---------------------------------------------------------------------------

export function computeCoverage({ catalog, db, groundtruth }) {
  const gtByAbs = new Map((groundtruth?.files || []).map((f) => [f.abs, f]));
  const dbById = new Map((db?.works || []).map((w) => [w.id, w]));
  const libs = Object.keys(catalog.by_library);
  const declaredTagCounts = {};
  let declaredTitleTotal = 0;
  let declaredAuthorTotal = 0;
  let declaredLangTotal = 0;
  let declaredYearTotal = 0;
  let declaredOverviewTotal = 0;
  let declaredTagsTotal = 0;
  let declaredCoverTotal = 0;
  for (const f of groundtruth?.files || []) {
    const t = declaredTitleOf(f);
    if (t) declaredTitleTotal += 1;
    if (declaredAuthorsOf(f).length) declaredAuthorTotal += 1;
    if (declaredLanguageOf(f)) declaredLangTotal += 1;
    if (declaredYearOf(f)) declaredYearTotal += 1;
    if (declaredOverviewOf(f)) declaredOverviewTotal += 1;
    if (declaredTokens(f).length) declaredTagsTotal += 1;
    if (expectedCover(f)) declaredCoverTotal += 1;
    for (const token of declaredTokens(f)) declaredTagCounts[token.lower] = (declaredTagCounts[token.lower] || 0) + 1;
  }

  const perLibrary = {};
  const aggregate = {
    works: 0,
    title_nonempty: 0,
    title_is_stem: 0,
    title_declared: 0,
    title_matches_declared: 0,
    author_works: 0,
    author_declared: 0,
    author_matches_declared: 0,
    tags_works: 0,
    tags_declared: 0,
    tags_ingested_for_declared: 0,
    tag_tokens_declared: 0,
    tag_tokens_matched: 0,
    language_works: 0,
    language_declared: 0,
    language_matches_declared: 0,
    year_works: 0,
    year_declared: 0,
    year_matches_declared: 0,
    overview_works: 0,
    overview_declared: 0,
    overview_matches_declared: 0,
    cover_works: 0,
    palette_works: 0,
    expected_cover: 0,
    series_works: 0,
    series_declared: 0,
    series_matches_declared: 0,
    authors_distinct: 0,
  };
  for (const lib of libs) {
    const works = catalog.works.filter((w) => w.library_name === lib);
    const stats = {
      works: works.length,
      title_nonempty: 0,
      title_is_stem: 0,
      title_declared: 0,
      title_matches_declared: 0,
      title_declared_unmatched: [],
      author_works: 0,
      author_declared: 0,
      author_matches_declared: 0,
      author_declared_unmatched: [],
      author_empty: 0,
      tags_works: 0,
      tags_declared: 0,
      tags_ingested_for_declared: 0,
      tag_tokens_declared: 0,
      tag_tokens_matched: 0,
      tags_declared_missing: [],
      language_works: 0,
      language_declared: 0,
      language_matches_declared: 0,
      language_declared_unmatched: [],
      year_works: 0,
      year_declared: 0,
      year_matches_declared: 0,
      overview_works: 0,
      overview_declared: 0,
      overview_matches_declared: 0,
      cover_works: 0,
      palette_works: 0,
      expected_cover: 0,
      cover_missing: [],
      series_works: 0,
      series_declared: 0,
      series_matches_declared: 0,
      authors_distinct: 0,
    };
    const authorSet = new Set();
    for (const work of works) {
      const gt = gtByAbs.get(work.source_path);
      const stem = (work.source_path || '').split('/').pop().replace(/\.[A-Za-z0-9]{1,5}$/, '');
      const dbWork = dbById.get(work.id);
      if (work.title && work.title.trim()) stats.title_nonempty += 1;
      if (normalizeLoose(work.title) === normalizeLoose(stem)) stats.title_is_stem += 1;
      const dTitle = declaredTitleOf(gt);
      if (dTitle) {
        stats.title_declared += 1;
        const m = titleMatchesDeclared(work.title, dTitle);
        if (m) stats.title_matches_declared += 1;
        else if (stats.title_declared_unmatched.length < 6) stats.title_declared_unmatched.push({ title: work.title, declared: dTitle, path: work.source_path });
      }
      const dAuthors = declaredAuthorsOf(gt);
      if (work.author && work.author.trim()) stats.author_works += 1;
      else stats.author_empty += 1;
      if (work.author) authorSet.add(work.author);
      for (const a of db.authors?.[work.id] || []) authorSet.add(a);
      if (dAuthors.length) {
        stats.author_declared += 1;
        const m = authorMatchesDeclared(work.author, dAuthors);
        if (m) stats.author_matches_declared += 1;
        else if (stats.author_declared_unmatched.length < 6) stats.author_declared_unmatched.push({ author: work.author, declared: dAuthors, title: work.title });
      }
      const tokens = declaredTokens(gt);
      if (tokens.length) {
        stats.tags_declared += 1;
        stats.tag_tokens_declared += tokens.length;
        const ingested = new Set((work.tags || []).map((t) => t.toLowerCase()));
        let matchedAny = false;
        for (const token of tokens) {
          const hit = ingested.has(token.lower) || (work.tags || []).some((t) => normalizeLoose(t) === normalizeLoose(token.raw) || normalizeLoose(t).includes(normalizeLoose(token.raw)));
          if (hit) {
            stats.tag_tokens_matched += 1;
            matchedAny = true;
          } else if (stats.tags_declared_missing.length < 12) stats.tags_declared_missing.push(token.raw);
        }
        if (matchedAny) stats.tags_ingested_for_declared += 1;
      }
      if ((work.tags || []).length) stats.tags_works += 1;
      const dLang = declaredLanguageOf(gt);
      if (work.language) stats.language_works += 1;
      if (dLang) {
        stats.language_declared += 1;
        const m = languageMatches(work.language, dLang);
        if (m) stats.language_matches_declared += 1;
        else if (stats.language_declared_unmatched.length < 6) stats.language_declared_unmatched.push({ language: work.language, declared: dLang, title: work.title });
      }
      const dYear = declaredYearOf(gt);
      if (work.year !== null && work.year !== undefined) stats.year_works += 1;
      if (dYear !== null) {
        stats.year_declared += 1;
        if (yearMatches(work.year, dYear)) stats.year_matches_declared += 1;
      }
      const dOverview = declaredOverviewOf(gt);
      if (work.overview && work.overview.trim()) stats.overview_works += 1;
      if (dOverview) {
        stats.overview_declared += 1;
        if (overviewMatches(work.overview, dOverview)) stats.overview_matches_declared += 1;
      }
      if (work.cover_url) stats.cover_works += 1;
      if (work.palette_seed !== null && work.palette_seed !== undefined) stats.palette_works += 1;
      const expCover = expectedCover(gt);
      if (expCover) stats.expected_cover += 1;
      if (expCover && !work.cover_url && stats.cover_missing.length < 8) stats.cover_missing.push({ title: work.title, format: work.format, path: work.source_path, gt_kind: gt?.container?.kind, gt_error: gt?.container?.error || null });
      if (work.series_id !== null && work.series_id !== undefined) stats.series_works += 1;
      const declaredSeries = gt?.container?.comicinfo?.Series || gt?.container?.opf?.series_declared || null;
      if (declaredSeries) {
        stats.series_declared += 1;
        const a = normalizeLoose(declaredSeries);
        const b = normalizeLoose(work.series_title || '');
        if (b && (a === b || b.includes(a) || a.includes(b))) stats.series_matches_declared += 1;
      }
      stats.authors_distinct = authorSet.size;
    }
    perLibrary[lib] = stats;
    for (const key of Object.keys(aggregate)) {
      if (key === 'authors_distinct') continue;
      if (typeof stats[key] === 'number') aggregate[key] += stats[key];
    }
  }
  aggregate.authors_distinct = new Set(catalog.works.flatMap((w) => [w.author, ...(db?.authors?.[w.id] || [])]).filter(Boolean)).size;
  const declared = {
    title_total: declaredTitleTotal,
    author_total: declaredAuthorTotal,
    language_total: declaredLangTotal,
    year_total: declaredYearTotal,
    overview_total: declaredOverviewTotal,
    tags_total: declaredTagsTotal,
    cover_expected: declaredCoverTotal,
  };
  return { per_library: perLibrary, aggregate, declared, declared_tag_counts: declaredTagCounts };
}

// ---------------------------------------------------------------------------
// Series grouping / authors / tags / languages / titles
// ---------------------------------------------------------------------------

export function analyzeSeries({ catalog, db, groundtruth }) {
  const gtByAbs = new Map((groundtruth?.files || []).map((f) => [f.abs, f]));
  const seriesById = new Map((db?.series || []).map((s) => [s.id, s]));
  const works = catalog.works;
  // Expected folder groups from the filesystem layout (independent of server).
  const folderGroups = new Map();
  for (const w of works) {
    const gt = gtByAbs.get(w.source_path);
    const folder = gt?.series ?? null;
    if (!folder) continue;
    const key = `${w.library_name}\u0000${folder}`;
    const group = folderGroups.get(key) || { library: w.library_name, folder, work_ids: [], series_ids: new Set(), declared: {} };
    group.work_ids.push(w.id);
    if (w.series_id !== null && w.series_id !== undefined) group.series_ids.add(w.series_id);
    const declaredSeries = gt?.container?.comicinfo?.Series || gt?.container?.opf?.series_declared || null;
    if (declaredSeries) group.declared[declaredSeries] = (group.declared[declaredSeries] || 0) + 1;
    folderGroups.set(key, group);
  }
  const seriesWorks = new Map();
  for (const w of works) {
    if (w.series_id === null || w.series_id === undefined) continue;
    (seriesWorks.get(w.series_id) || seriesWorks.set(w.series_id, []).get(w.series_id)).push(w);
  }
  const folderGroupsList = [...folderGroups.values()].map((g) => {
    const ids = [...g.series_ids];
    const series = ids.length === 1 ? seriesById.get(ids[0]) : null;
    const members = series ? seriesWorks.get(series.id) || [] : [];
    const foreign = members.filter((m) => !g.work_ids.includes(m.id)).map((m) => m.title);
    const folded = normalizeLoose(g.folder);
    const titleNorm = normalizeLoose(series?.title || '');
    const titleBang = (titleNorm.match(/[a-z0-9]+/g) || []).filter((t) => t.length > 2 && !/^(the|and|of|vol|volume|part)$/.test(t));
    const folderBang = (folded.match(/[a-z0-9]+/g) || []).filter((t) => t.length > 2);
    const looseMatch = Boolean(titleNorm) && (folderBang.join(' ').includes(titleBang.join(' ')) || titleBang.join(' ').includes(folderBang.slice(0, 2).join(' ')) || folderBang.slice(0, 2).every((t) => titleNorm.includes(t)));
    const declaredCounts = Object.entries(g.declared).sort((a, b) => b[1] - a[1]);
    const declared = declaredCounts[0]?.[0] || null;
    const declaredMatch = declared && titleNorm ? normalizeLoose(declared) === titleNorm || titleNorm.includes(normalizeLoose(declared)) || normalizeLoose(declared).includes(titleNorm) : null;
    return {
      library: g.library,
      folder: g.folder,
      works: g.work_ids.length,
      series_ids: ids,
      series_id: ids.length === 1 ? ids[0] : null,
      series_title: series?.title || null,
      series_work_count: members.length,
      correct_single_series: ids.length === 1 && foreign.length === 0,
      title_equals_folder: titleNorm === folded,
      title_loose_match: looseMatch,
      declared_series: declared,
      declared_series_values: declaredCounts.slice(0, 3),
      declared_matches_series_title: declaredMatch,
      foreign_works: foreign.slice(0, 5),
    };
  });

  // Standalone works (no series folder in the filesystem): should have no series.
  const standalone = works
    .filter((w) => !gtByAbs.get(w.source_path)?.series)
    .map((w) => ({ id: w.id, library: w.library_name, title: w.title, series_id: w.series_id ?? null, series_title: w.series_title ?? null, format: w.format }));
  const standaloneWithSeries = standalone.filter((w) => w.series_id !== null);

  // Series rows with work counts.
  const seriesRows = (db?.series || []).map((s) => {
    const ws = seriesWorks.get(s.id) || [];
    const lib = (catalog.libraries || []).find((l) => l.id === s.library_id);
    const formats = {};
    for (const w of ws) formats[w.format] = (formats[w.format] || 0) + 1;
    return { id: s.id, library: lib?.name || `library#${s.library_id}`, library_id: s.library_id, title: s.title, works: ws.length, formats, year: s.year ?? null };
  });
  const topSeries = [...seriesRows].sort((a, b) => b.works - a.works || a.title.localeCompare(b.title)).slice(0, 20);
  const emptySeries = seriesRows.filter((s) => s.works === 0);
  const orphanSeriesIds = [...seriesWorks.keys()].filter((id) => !seriesById.has(id));
  const duplicateTitles = {};
  for (const w of works) {
    const key = normalizeLoose(w.title);
    if (!key) continue;
    (duplicateTitles[key] ||= []).push({ id: w.id, library: w.library_name, title: w.title, format: w.format });
  }
  const duplicateTitleGroups = Object.values(duplicateTitles).filter((g) => g.length > 1).sort((a, b) => b.length - a.length);
  const noSeriesInFolderLibraries = folderGroupsList.filter((g) => g.series_ids.length === 0);
  return {
    folder_groups: folderGroupsList.length,
    folder_groups_correct: folderGroupsList.filter((g) => g.correct_single_series).length,
    folder_groups_wrong: folderGroupsList.filter((g) => !g.correct_single_series).slice(0, 10),
    series_rows: seriesRows.length,
    series_rows_by_library: seriesRows.reduce((acc, s) => {
      acc[s.library] = (acc[s.library] || 0) + 1;
      return acc;
    }, {}),
    works_with_series: works.filter((w) => w.series_id !== null && w.series_id !== undefined).length,
    works_without_series: works.length - works.filter((w) => w.series_id !== null && w.series_id !== undefined).length,
    standalone_works: standalone.length,
    standalone_with_series: standaloneWithSeries,
    standalone_with_series_count: standaloneWithSeries.length,
    top_series: topSeries,
    single_work_series: seriesRows.filter((s) => s.works === 1).length,
    empty_series: emptySeries,
    orphan_series_ids: orphanSeriesIds,
    folder_groups_with_declared: folderGroupsList.filter((g) => g.declared_series).length,
    folder_groups_declared_match: folderGroupsList.filter((g) => g.declared_matches_series_title === true).length,
    folder_groups_declared_mismatch: folderGroupsList.filter((g) => g.declared_series && g.declared_matches_series_title === false).slice(0, 10).map((g) => ({ folder: g.folder, declared: g.declared_series, series_title: g.series_title })),
    title_loose_match: folderGroupsList.filter((g) => g.title_loose_match).length,
    title_equals_folder: folderGroupsList.filter((g) => g.title_equals_folder).length,
    folder_groups_without_series: noSeriesInFolderLibraries.slice(0, 10).map((g) => ({ library: g.library, folder: g.folder, works: g.works, series_ids: g.series_ids })),
    duplicate_title_groups: duplicateTitleGroups.slice(0, 12).map((g) => ({ count: g.length, title: g[0].title, ids: g.map((x) => x.id).slice(0, 8), libraries: [...new Set(g.map((x) => x.library))] })),
    duplicate_title_group_count: duplicateTitleGroups.length,
  };
}

export function analyzeTitles({ catalog, groundtruth }) {
  const gtByAbs = new Map((groundtruth?.files || []).map((f) => [f.abs, f]));
  const works = catalog.works;
  const byReason = {};
  const suspicious = [];
  for (const w of works) {
    const reasons = titleNoise(w.title);
    for (const r of reasons) byReason[r] = (byReason[r] || 0) + 1;
    if (reasons.length) {
      const gt = gtByAbs.get(w.source_path);
      suspicious.push({
        id: w.id,
        library: w.library_name,
        format: w.format,
        title: w.title,
        declared_title: declaredTitleOf(gt),
        declared_series: gt?.container?.comicinfo?.Series || gt?.container?.opf?.series_declared || null,
        stem: (w.source_path || '').split('/').pop(),
        reasons,
      });
    }
  }
  suspicious.sort((a, b) => b.reasons.length - a.reasons.length || a.title.length - b.title.length);
  const examples = [];
  const seenReasons = new Set();
  for (const s of suspicious) {
    const signature = s.reasons.join('+');
    if (examples.length < 12 && !seenReasons.has(signature)) {
      examples.push(s);
      seenReasons.add(signature);
    }
  }
  for (const s of suspicious) {
    if (examples.length >= 24) break;
    if (!examples.includes(s)) examples.push(s);
  }
  const perLibrary = {};
  for (const lib of Object.keys(catalog.by_library)) {
    const ws = works.filter((w) => w.library_name === lib);
    const sus = ws.filter((w) => titleNoise(w.title).length > 0);
    perLibrary[lib] = { works: ws.length, suspicious: sus.length, rate: ws.length ? round(sus.length / ws.length, 3) : 0 };
  }
  return {
    works: works.length,
    suspicious_works: suspicious.length,
    suspicious_rate: works.length ? round(suspicious.length / works.length, 3) : 0,
    by_reason: byReason,
    per_library: perLibrary,
    examples: examples.slice(0, 24).map((e) => ({ ...e, title: truncate(e.title, 140), declared_title: e.declared_title ? truncate(e.declared_title, 120) : null, stem: truncate(e.stem, 120) })),
  };
}

export function analyzeAuthors({ catalog, db }) {
  const works = catalog.works;
  const withAuthor = works.filter((w) => w.author && w.author.trim());
  const counts = {};
  for (const w of withAuthor) counts[w.author] = (counts[w.author] || 0) + 1;
  const top = Object.entries(counts).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0, 15).map(([name, works]) => ({ name, works }));
  const multi = withAuthor.filter((w) => (db?.authors?.[w.id] || []).length > 1);
  const long = withAuthor.filter((w) => w.author.length > 80).slice(0, 5).map((w) => ({ id: w.id, author: truncate(w.author, 100), title: truncate(w.title, 60) }));
  const dbAuthorRows = (db?.author_rows || []).length;
  const emptyAuthors = works.filter((w) => !w.author || !w.author.trim());
  return {
    works: works.length,
    with_author: withAuthor.length,
    without_author: emptyAuthors.length,
    distinct_author_strings: Object.keys(counts).length,
    distinct_db_authors: (db?.counts?.read_authors ?? null),
    multi_author_works: multi.length,
    top,
    long_author_values: long,
    db_author_rows: dbAuthorRows,
    without_author_by_library: emptyAuthors.reduce((acc, w) => {
      acc[w.library_name] = (acc[w.library_name] || 0) + 1;
      return acc;
    }, {}),
  };
}

export function analyzeTags({ catalog, groundtruth, coverage }) {
  const works = catalog.works;
  const tagCounts = {};
  for (const w of works) for (const t of w.tags || []) tagCounts[t] = (tagCounts[t] || 0) + 1;
  const declaredCounts = coverage.declared_tag_counts || {};
  const ingestedLower = new Set(Object.keys(tagCounts).map((t) => t.toLowerCase()));
  const top = Object.entries(tagCounts).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).slice(0, 25).map(([tag, works]) => ({ tag, works }));
  const declaredMissing = Object.entries(declaredCounts)
    .filter(([token]) => {
      const ing = Object.keys(tagCounts).map((t) => normalizeLoose(t));
      return !ing.some((t) => t === normalizeLoose(token) || t.includes(normalizeLoose(token)) || normalizeLoose(token).includes(t)) && normalizeLoose(token).length >= 3;
    })
    .sort((a, b) => b[1] - a[1])
    .slice(0, 25)
    .map(([token, works]) => ({ token, declared_works: works }));
  const search = (catalog.search?.tags || []).map((r) => {
    const expected = declaredCounts[r.tag.toLowerCase()] || 0;
    return { tag: r.tag, q: r.q, expected_declared_works: expected, total: r.total, ok: r.ok, mode: r.mode, status: r.status, matched_count: r.matched?.length ?? 0, sample: (r.matched || []).slice(0, 3).map((m) => ({ id: m.id, title: truncate(m.title, 50), matched_tags: m.matched_tags })) };
  });
  return {
    works_with_tags: works.filter((w) => (w.tags || []).length > 0).length,
    total_tag_rows: works.reduce((sum, w) => sum + (w.tags || []).length, 0),
    distinct_tags: Object.keys(tagCounts).length,
    top,
    declared_tag_tokens: Object.keys(declaredCounts).length,
    declared_missing_top: declaredMissing,
    search,
    tag_counts: tagCounts,
  };
}

export function analyzeLanguages({ catalog, groundtruth }) {
  const gtByAbs = new Map((groundtruth?.files || []).map((f) => [f.abs, f]));
  const stored = {};
  const declared = {};
  for (const w of catalog.works) {
    const s = (w.language || '(none)').trim() || '(none)';
    stored[s] = (stored[s] || 0) + 1;
    const d = declaredLanguageOf(gtByAbs.get(w.source_path)) || '(none)';
    declared[d] = (declared[d] || 0) + 1;
  }
  const sortObj = (obj) => Object.fromEntries(Object.entries(obj).sort((a, b) => b[1] - a[1]));
  return { stored: sortObj(stored), declared: sortObj(declared) };
}
