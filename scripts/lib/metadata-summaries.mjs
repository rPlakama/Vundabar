// Vundabar literature metadata audit — Identify/apply/scan summaries, metric
// extraction and baseline↔final comparison (pure functions over artifacts).

import { PROVIDER_IDS, round, truncate } from './metadata-common.mjs';

// ---------------------------------------------------------------------------
// Identify + apply summaries
// ---------------------------------------------------------------------------

function summarizeQueries(entries, mode) {
  const list = [];
  for (const sample of entries) {
    const q = (sample.queries || []).find((x) => x.mode === mode);
    if (!q) continue;
    list.push({ sample, q });
  }
  const count = list.length;
  const any = list.filter((x) => x.q.any_candidate).length;
  const above = list.filter((x) => x.q.above_threshold).length;
  const aboveAmb = list.filter((x) => x.q.above_ambiguity_margin).length;
  const scores = list.map((x) => x.q.top_score ?? 0);
  return {
    queries: count,
    any_candidate: any,
    any_candidate_rate: count ? round(any / count, 3) : 0,
    above_threshold: above,
    above_threshold_rate: count ? round(above / count, 3) : 0,
    above_ambiguity: aboveAmb,
    above_ambiguity_rate: count ? round(aboveAmb / count, 3) : 0,
    mean_top_score: count ? round(scores.reduce((s, v) => s + v, 0) / count, 3) : 0,
    max_top_score: count ? round(Math.max(...scores), 3) : 0,
    zero_candidates: count - any,
  };
}

export function summarizeIdentify({ identify, manual }) {
  if (!identify) return null;
  const samples = identify.samples || [];
  const found = samples.filter((s) => s.found !== false);
  const clean = summarizeQueries(found, 'clean');
  const stored = summarizeQueries(found, 'stored');
  // Explicit `default` queries (q omitted → server-side series-aware default).
  // Baseline responses lack them; fall back to stored-title-when-available,
  // else clean (documented approximation for the baseline column).
  const serverDefault = summarizeQueries(found, 'default');
  const defaultEntries = [];
  for (const s of found) {
    const q = (s.queries || []).find((x) => x.mode === 'default') || (s.queries || []).find((x) => x.mode === 'stored') || (s.queries || []).find((x) => x.mode === 'clean');
    if (q) defaultEntries.push({ sample: s, q });
  }
  const defaultAny = defaultEntries.filter((x) => x.q.any_candidate).length;
  const defaultAbove = defaultEntries.filter((x) => x.q.above_threshold).length;
  const defaultSummary = {
    queries: defaultEntries.length,
    any_candidate: defaultAny,
    any_candidate_rate: defaultEntries.length ? round(defaultAny / defaultEntries.length, 3) : 0,
    above_threshold: defaultAbove,
    above_threshold_rate: defaultEntries.length ? round(defaultAbove / defaultEntries.length, 3) : 0,
    used_default_query: defaultEntries.filter((x) => x.q.mode === 'default').length,
    used_stored_query: defaultEntries.filter((x) => x.q.mode === 'stored').length,
    used_clean_query: defaultEntries.filter((x) => x.q.mode === 'clean').length,
    server_default: serverDefault,
  };

  // Per-provider stats over clean queries (preferred) + failure attribution.
  const cleanList = found.map((s) => ({ sample: s, q: (s.queries || []).find((x) => x.mode === 'clean') })).filter((x) => x.q && x.q.ok);
  const providers = {};
  for (const id of PROVIDER_IDS) providers[id] = { works_with_candidates: 0, candidates: 0, top1: 0, failures: 0, errors: {}, top_titles: [] };
  let failuresTotal = 0;
  for (const { q } of cleanList) {
    const per = q.per_provider || {};
    const failed = new Set([...(q.failed_providers || []), ...(q.log_failures || []).map((f) => f.provider)]);
    for (const id of Object.keys(providers)) {
      const n = per[id] || 0;
      if (n > 0) {
        providers[id].works_with_candidates += 1;
        providers[id].candidates += n;
      }
      if (failed.has(id)) {
        providers[id].failures += 1;
        failuresTotal += 1;
      }
    }
    if (q.top?.provider && providers[q.top.provider]) {
      providers[q.top.provider].top1 += 1;
      if (providers[q.top.provider].top_titles.length < 6) providers[q.top.provider].top_titles.push({ title: truncate(q.top.title, 60), score: q.top.score, sample: q.sample?.key });
    }
    // Prefer the response's provider_status (safe error categories); fall back
    // to failed_providers + server-log attribution on older servers.
    let errs;
    if (Array.isArray(q.provider_status) && q.provider_status.length) {
      errs = q.provider_status.filter((p) => p && (p.ok === false || p.error)).map((p) => ({ provider: p.provider, error: p.error || 'failed' }));
      for (const f of q.log_failures || []) {
        if (!errs.some((e) => e.provider === f.provider)) errs.push({ provider: f.provider, error: f.error });
      }
    } else {
      errs = [...(q.failed_providers || []).map((p) => ({ provider: p, error: '(failed_providers; no detail)' })), ...(q.log_failures || [])];
    }
    for (const f of errs) {
      const key = `${f.provider}: ${String(f.error || '').replace(/\d+/g, 'N').slice(0, 80)}`;
      if (providers[f.provider]) providers[f.provider].errors[key] = (providers[f.provider].errors[key] || 0) + 1;
    }
  }
  for (const id of Object.keys(providers)) providers[id].errors = Object.entries(providers[id].errors).sort((a, b) => b[1] - a[1]).map(([error, count]) => ({ error, count }));

  // Per-sample table (clean + stored) with expectation.
  const rows = found.map((s) => {
    const cleanQ = (s.queries || []).find((x) => x.mode === 'clean');
    const storedQ = (s.queries || []).find((x) => x.mode === 'stored');
    const defaultQ = (s.queries || []).find((x) => x.mode === 'default');
    const failed = (q) => (q ? [...new Set([...(q.failed_providers || []), ...((q.log_failures || []).map((f) => f.provider))])].join(',') : '');
    return {
      key: s.key,
      library: s.library,
      format: s.format,
      expect: s.expect,
      note: s.note,
      work_id: s.work_id,
      stored_title: truncate(s.stored_title, 90),
      clean_query: truncate(cleanQ?.q, 70),
      clean: cleanQ
        ? {
            ok: cleanQ.ok,
            ms: cleanQ.elapsed_ms,
            candidates: cleanQ.candidate_count,
            top: cleanQ.top ? { provider: cleanQ.top.provider, title: truncate(cleanQ.top.title, 70), year: cleanQ.top.year, score: cleanQ.top.score, format_hint: cleanQ.top.format_hint ?? null } : null,
            top_score: cleanQ.top_score,
            above_threshold: cleanQ.above_threshold,
            above_ambiguity: cleanQ.above_ambiguity_margin,
            failed: failed(cleanQ),
            per_provider: cleanQ.per_provider,
            provider_status: cleanQ.provider_status || null,
            response_keys: cleanQ.response_keys || [],
          }
        : null,
      default: (() => {
        const q = (s.queries || []).find((x) => x.mode === 'default');
        return q
          ? {
              ok: q.ok,
              candidates: q.candidate_count,
              top: q.top ? { provider: q.top.provider, title: truncate(q.top.title, 70), year: q.top.year, score: q.top.score } : null,
              top_score: q.top_score,
              above_threshold: q.above_threshold,
              failed: failed(q),
            }
          : null;
      })(),
      stored: storedQ
        ? {
            q: truncate(storedQ.q, 70),
            ok: storedQ.ok,
            candidates: storedQ.candidate_count,
            top: storedQ.top ? { provider: storedQ.top.provider, title: truncate(storedQ.top.title, 70), year: storedQ.top.year, score: storedQ.top.score } : null,
            above_threshold: storedQ.above_threshold,
            above_ambiguity: storedQ.above_ambiguity_margin,
            failed: failed(storedQ),
          }
        : null,
    };
  });

  const byExpect = {};
  for (const s of found) {
    const e = s.expect || 'unspecified';
    const q = (s.queries || []).find((x) => x.mode === 'clean');
    const row = (byExpect[e] ||= { samples: 0, any_candidate: 0, above_threshold: 0, keys: [] });
    row.samples += 1;
    row.keys.push(s.key);
    if (q?.any_candidate) row.any_candidate += 1;
    if (q?.above_threshold) row.above_threshold += 1;
  }
  const manualRows = manual
    ? Object.entries(manual)
        .map(([key, v]) => ({ key, ...v }))
        .filter((m) => samples.some((s) => s.key === m.key.split('#')[0]))
    : [];
  const tally = (rows) => ({
    judged: rows.length,
    correct: rows.filter((m) => m.verdict === 'correct').length,
    wrong: rows.filter((m) => m.verdict === 'wrong').length,
    ambiguous: rows.filter((m) => m.verdict === 'ambiguous').length,
    below_threshold: rows.filter((m) => m.verdict === 'below_threshold').length,
    no_candidate: rows.filter((m) => m.verdict === 'no_candidate').length,
  });
  const cleanManual = manualRows.filter((m) => (m.query || 'clean') === 'clean');
  const defaultManual = manualRows.filter((m) => m.query === 'default');
  const storedManual = manualRows.filter((m) => m.query === 'stored');
  const hintManual = manualRows.filter((m) => m.query === 'hint');
  const manualCorrect = cleanManual.filter((m) => m.verdict === 'correct').length;
  const manualWrong = cleanManual.filter((m) => m.verdict === 'wrong').length;
  const manualAmbiguous = cleanManual.filter((m) => m.verdict === 'ambiguous').length;
  return {
    generated_at: identify.generated_at,
    duration_s: identify.duration_s,
    samples_total: samples.length,
    samples_found: found.length,
    samples_missing: samples.filter((s) => s.found === false).map((s) => s.key),
    clean,
    stored,
    default: defaultSummary,
    by_expectation: byExpect,
    providers,
    failures_total_clean: failuresTotal,
    rows,
    manual: {
      file: manual ? 'manual-judgments.json' : null,
      judged: manualRows.length,
      clean: tally(cleanManual),
      default: tally(defaultManual),
      stored: tally(storedManual),
      hint: tally(hintManual),
      correct: manualCorrect,
      wrong: manualWrong,
      ambiguous: manualAmbiguous,
      rows: manualRows,
    },
  };
}

export function summarizeApply({ apply, identify }) {
  if (!apply) return null;
  const steps = (apply.steps || []).map((s) => {
    if (s.skipped) return { role: s.role, action: s.action, skipped: true, reason: s.reason };
    const d = s.diff || {};
    const cover = s.cover_outcome || null;
    return {
      role: s.role,
      action: s.action,
      key: s.key,
      library: s.library,
      work_id: s.work_id,
      query: s.query,
      candidate: s.candidate ? { provider: s.candidate.provider, provider_id: s.candidate.provider_id, title: truncate(s.candidate.title, 80), year: s.candidate.year, cover_url: s.candidate.cover_url } : null,
      apply_ok: s.events?.find((e) => e.step === 'apply')?.ok ?? false,
      apply_response: s.events?.find((e) => e.step === 'apply')?.response ?? null,
      queue_item_id: s.queue_after_apply?.item?.id ?? null,
      queue_pending_after_apply: s.queue_after_apply?.pending_total ?? null,
      action_ok: s.events?.find((e) => e.step === 'approve' || e.step === 'reject')?.ok ?? false,
      action_status: s.events?.find((e) => e.step === 'approve' || e.step === 'reject')?.status ?? null,
      queue_status_after: s.queue_after_action?.item?.status ?? null,
      diff: d,
      title_after: s.after?.detail?.title ?? null,
      author_after: s.after?.detail?.author ?? null,
      year_after: s.after?.detail?.year ?? null,
      overview_after: s.after?.detail?.overview ? truncate(s.after.detail.overview, 100) : null,
      tags_after: s.after?.detail?.tags ?? [],
      metadata_source_after: d.metadata_source_after ?? null,
      metadata_json_keys_after: d.metadata_json_keys_after ?? [],
      metadata_source_db_after: d.metadata_source_db_after ?? null,
      cover: cover
        ? {
            attempted_url: truncate(cover.attempted_url, 110),
            ssrf_test: cover.ssrf_test,
            artwork_status: cover.artwork_status,
            artwork_bytes: cover.artwork_bytes,
            artwork_magic: cover.artwork_magic,
            artwork_content_type: cover.artwork_content_type,
            activity_warnings: cover.activity_warnings.map((w) => ({ kind: w.kind, level: w.level, message: truncate(w.message, 160) })),
          }
        : null,
      activity: (s.activity || []).map((e) => ({ kind: e.kind, level: e.level, message: truncate(e.message, 140) })),
      error: s.error || null,
    };
  });
  const approved = steps.filter((s) => s.action === 'approve' && s.action_ok);
  const rejected = steps.filter((s) => s.action === 'reject' && s.action_ok);
  const rejectedUnchanged = rejected.filter((s) => s.diff && !s.diff.title_changed && !s.diff.author_changed && !s.diff.year_changed && !s.diff.overview_changed && !s.diff.tags_changed);
  const externalCovers = approved.filter((s) => s.cover && !s.cover.ssrf_test);
  const ssrf = approved.filter((s) => s.cover?.ssrf_test);
  const coverOk = externalCovers.filter((s) => s.cover.artwork_status === 200 && s.cover.artwork_bytes > 500);
  const ssrfBlocked = ssrf.filter((s) => (s.cover.activity_warnings || []).some((w) => /cover/i.test(w.kind) || /cover/i.test(w.message)));
  return {
    plan: apply.plan,
    steps,
    summary: {
      applied_attempts: steps.filter((s) => !s.skipped).length,
      approved: approved.length,
      title_changed: approved.filter((s) => s.diff?.title_changed).length,
      metadata_source_set: approved.filter((s) => s.diff?.metadata_source_after).length,
      tags_applied: approved.filter((s) => s.diff?.tags_changed).length,
      external_cover_attempts: externalCovers.length,
      external_cover_ok: coverOk.length,
      ssrf_attempts: ssrf.length,
      ssrf_blocked_warned: ssrfBlocked.length,
      rejected: rejected.length,
      rejected_work_unchanged: rejectedUnchanged.length,
      errors: steps.filter((s) => s.error).map((s) => ({ role: s.role, error: s.error })),
    },
    queue_final: apply.queue_final,
    activity_final: apply.activity_final,
  };
}

// ---------------------------------------------------------------------------
// Auto-match / locks / review aliases / re-scan preservation
// ---------------------------------------------------------------------------

export function summarizeReview({ review }) {
  if (!review) return null;
  if (review.note && !review.locks) {
    return { available: false, note: review.note, availability: review.availability || null };
  }
  const auto = review.auto_match || [];
  const locks = review.locks || {};
  const alias = review.review_alias || {};
  const rescan = review.rescan || {};
  return {
    available: true,
    availability: review.availability || null,
    locks: {
      work_id: locks.work_id ?? null,
      key: locks.key ?? null,
      title: locks.title ?? null,
      patch_ok: locks.patch_ok ?? null,
      do_not_match_in_db: locks.do_not_match_in_db ?? null,
      locked_work_match_status: locks.locked_work_match_status ?? null,
      locked_work_ineligible: locks.locked_work_ineligible ?? null,
      locked_work_match_body: locks.locked_work_match_body ?? null,
      unlock_ok: locks.unlock?.unlock_ok ?? null,
      unlocked_clean: locks.unlocked_clean ?? null,
    },
    auto_match: auto.map((e) => ({
      role: e.role,
      key: e.key,
      note: e.note ?? null,
      work_id: e.work_id ?? null,
      title_before: e.title_before ?? null,
      title_after: e.title_after ?? null,
      start_status: e.start_status ?? null,
      start_ok: e.start_ok ?? null,
      job_id: e.job_id ?? null,
      final: e.final ?? null,
      matched: e.matched ?? null,
      skipped: e.skipped ?? null,
      duration_ms: e.duration_ms ?? null,
      error: e.error ?? null,
      before: e.before ?? null,
      after: e.after ?? null,
      diff: e.diff ?? null,
    })),
    auto_match_counts: {
      attempts: auto.filter((e) => !e.skipped).length,
      matched: auto.filter((e) => e.matched).length,
      skipped: auto.filter((e) => e.skipped).length,
      errors: auto.filter((e) => e.error).length,
    },
    review_alias: alias,
    rescan: {
      mode: rescan.mode ?? null,
      wall_ms: rescan.wall_ms ?? null,
      scans: rescan.scans || [],
      all_preserved: rescan.all_preserved ?? null,
      preserved: (rescan.preserved || []).map((p) => ({
        key: p.key,
        work_id: p.work_id,
        title: p.title,
        detail_unchanged: p.detail_unchanged,
        artwork_sha256_same: p.artwork_sha256_same,
        artwork_bytes_before: p.artwork_bytes_before,
        artwork_bytes_after: p.artwork_bytes_after,
        metadata_source_after: p.metadata_source_after,
        auto_matched_after: p.auto_matched_after,
        cover_source_after: p.cover_source_after,
        persistent_keys_missing_or_changed: p.persistent_keys_missing_or_changed,
        diff: p.diff,
      })),
    },
    activity: review.activity || [],
    duration_s: review.duration_s ?? null,
  };
}

// ---------------------------------------------------------------------------
// Scan summary + metrics + comparison
// ---------------------------------------------------------------------------

export function summarizeScan({ scan, coldScan, logSummary, overview, db }) {
  if (!scan) return null;
  // A cold scan triggered before the scripted run (baseline attach runs) is
  // recorded in cold-scan.json; the scanned-for-script run is then a warm
  // rescan. Keep both: metrics use the cold wall time when available.
  const cold = coldScan
    ? {
        cold_wall_s_max_library: round(
          Math.max(0, ...(coldScan.scans || []).filter((s) => s.started_at && s.finished_at).map((s) => (s.finished_at - s.started_at) / 1000)),
          1,
        ),
        per_library: (coldScan.scans || []).map((s) => ({ library: s.library_name, wall_s: s.started_at && s.finished_at ? round((s.finished_at - s.started_at) / 1000, 1) : null, files_total: s.files_total, items_created: s.items_created, errors: s.errors })),
        note: coldScan.note || null,
      }
    : null;
  const perLibrary = Object.entries(scan.final || {}).map(([name, s]) => ({
    library: name,
    scan_id: s.scan_id,
    phase: s.phase,
    done: s.done,
    wall_s: s.started_at && s.finished_at ? round((s.finished_at - s.started_at) / 1000, 1) : null,
    files_total: s.files_total,
    files_done: s.files_done,
    items_created: s.items_created,
    items_updated: s.items_updated,
    items_skipped: s.items_skipped,
    errors: s.errors,
    error: s.error || null,
    cancelled: s.cancelled ?? false,
  }));
  const totalWall = perLibrary.reduce((m, x) => Math.max(m, x.wall_s || 0), 0);
  return {
    generated_at: scan.generated_at,
    triggered: scan.triggered,
    timed_out: scan.timed_out,
    wall_ms_script: scan.wall_ms,
    wall_s_max_library: round(totalWall, 1),
    warm_wall_s_max_library: round(totalWall, 1),
    cold,
    cold_wall_s_max_library: cold ? cold.cold_wall_s_max_library : round(totalWall, 1),
    per_library: perLibrary,
    totals: {
      files_total: perLibrary.reduce((s, x) => s + (x.files_total || 0), 0),
      files_done: perLibrary.reduce((s, x) => s + (x.files_done || 0), 0),
      items_created: perLibrary.reduce((s, x) => s + (x.items_created || 0), 0),
      items_updated: perLibrary.reduce((s, x) => s + (x.items_updated || 0), 0),
      items_skipped: perLibrary.reduce((s, x) => s + (x.items_skipped || 0), 0),
      errors: perLibrary.reduce((s, x) => s + (x.errors || 0), 0),
    },
    log_summary: logSummary || null,
    overview: overview
      ? { git_rev: overview.git_rev, version: overview.version, read_libraries: overview.read_libraries, read_works: overview.read_works, storage: overview.storage, database: overview.database }
      : null,
    db_counts: db?.counts || null,
    db_sizes: db?.sizes || null,
  };
}

export function computeMetrics({ scan, catalog, coverage, series, titles, tags, languages, ordering, readers, identify, apply, review, db, groundtruth }) {
  const agg = coverage?.aggregate || {};
  const m = {};
  m.scan_wall_s = scan?.cold_wall_s_max_library ?? scan?.wall_s_max_library ?? null;
  m.scan_warm_wall_s = scan?.warm_wall_s_max_library ?? null;
  m.works = catalog?.works?.length ?? null;
  m.series = series?.series_rows ?? null;
  m.folder_groups = series?.folder_groups ?? null;
  m.folder_groups_correct = series?.folder_groups_correct ?? null;
  m.series_title_loose_match = series?.title_loose_match ?? null;
  m.series_with_declared = series?.folder_groups_with_declared ?? null;
  m.series_declared_match = series?.folder_groups_declared_match ?? null;
  m.works_with_series = series?.works_with_series ?? null;
  m.standalone_with_series = series?.standalone_with_series_count ?? null;
  m.title_suspicious = titles?.suspicious_works ?? null;
  m.title_declared = agg.title_declared ?? null;
  m.title_matches_declared = agg.title_matches_declared ?? null;
  m.author_works = agg.author_works ?? null;
  m.author_declared = agg.author_declared ?? null;
  m.author_matches_declared = agg.author_matches_declared ?? null;
  m.author_distinct = agg.authors_distinct ?? null;
  m.tags_works = agg.tags_works ?? null;
  m.tags_declared = agg.tags_declared ?? null;
  m.tags_ingested_for_declared = agg.tags_ingested_for_declared ?? null;
  m.tag_tokens_declared = agg.tag_tokens_declared ?? null;
  m.tag_tokens_matched = agg.tag_tokens_matched ?? null;
  m.tags_distinct = tags?.distinct_tags ?? null;
  m.language_works = agg.language_works ?? null;
  m.language_declared = agg.language_declared ?? null;
  m.language_matches_declared = agg.language_matches_declared ?? null;
  m.year_works = agg.year_works ?? null;
  m.year_declared = agg.year_declared ?? null;
  m.year_matches_declared = agg.year_matches_declared ?? null;
  m.overview_works = agg.overview_works ?? null;
  m.overview_declared = agg.overview_declared ?? null;
  m.overview_matches_declared = agg.overview_matches_declared ?? null;
  m.cover_works = agg.cover_works ?? null;
  m.expected_cover = agg.expected_cover ?? null;
  m.palette_works = agg.palette_works ?? null;
  m.order_inversions = ordering?.totals?.inversions ?? null;
  m.order_series_lex_fail = ordering?.totals?.series_lexicographic_would_fail ?? null;
  m.order_neighbor_mismatch = ordering?.totals?.neighbor_mismatch ?? null;
  m.reader_pages_ok = readers?.summary?.pages_ok ?? null;
  m.reader_cover_ok = readers?.summary?.cover_ok ?? null;
  m.reader_chapter_best_ok = readers?.summary?.chapter_best_ok ?? null;
  m.reader_found = readers?.summary?.found ?? null;
  m.identify_clean_any = identify?.clean?.any_candidate ?? null;
  m.identify_clean_above = identify?.clean?.above_threshold ?? null;
  m.identify_stored_any = identify?.stored?.any_candidate ?? null;
  m.identify_stored_above = identify?.stored?.above_threshold ?? null;
  m.identify_default_any = identify?.default?.any_candidate ?? null;
  m.identify_default_above = identify?.default?.above_threshold ?? null;
  m.identify_default_queries = identify?.default?.queries ?? null;
  m.identify_manual_clean_correct = identify?.manual?.clean?.correct ?? null;
  m.identify_manual_clean_wrong = identify?.manual?.clean?.wrong ?? null;
  m.identify_manual_clean_ambiguous = identify?.manual?.clean?.ambiguous ?? null;
  m.identify_manual_stored_correct = identify?.manual?.stored?.correct ?? null;
  m.identify_manual_stored_wrong = identify?.manual?.stored?.wrong ?? null;
  m.identify_manual_default_correct = identify?.manual?.default?.correct ?? null;
  m.identify_manual_default_wrong = identify?.manual?.default?.wrong ?? null;
  m.identify_manual_default_ambiguous = identify?.manual?.default?.ambiguous ?? null;
  m.identify_queries_clean = identify?.clean?.queries ?? null;
  m.identify_queries_stored = identify?.stored?.queries ?? null;
  m.provider_failures_clean = identify?.failures_total_clean ?? null;
  m.apply_approved = apply?.summary?.approved ?? null;
  m.apply_title_changed = apply?.summary?.title_changed ?? null;
  m.apply_cover_ok = apply?.summary?.external_cover_ok ?? null;
  m.apply_rejected_unchanged = apply?.summary?.rejected_work_unchanged ?? null;
  m.auto_match_attempts = review?.auto_match_counts?.attempts ?? null;
  m.auto_match_matched = review?.auto_match_counts?.matched ?? null;
  m.auto_match_skipped = review?.auto_match_counts?.skipped ?? null;
  m.lock_ineligible = review?.locks?.locked_work_ineligible ?? null;
  m.review_dismiss_ok = review?.review_alias?.dismiss_ok ?? null;
  m.rescan_preserved = review?.rescan?.preserved?.filter((p) => p.detail_unchanged && p.artwork_sha256_same && p.persistent_keys_missing_or_changed?.length === 0).length ?? null;
  m.rescan_all_preserved = review?.rescan?.all_preserved ?? null;
  m.gt_comicinfo_cbz = groundtruth?.containers?.cbz?.has_comicinfo ?? null;
  m.gt_cbz_total = groundtruth?.containers?.cbz?.total ?? null;
  m.gt_cbr_total = groundtruth?.containers?.cbr?.total ?? null;
  m.gt_pdf_total = groundtruth?.containers?.pdf?.total ?? null;
  m.gt_pdf_info_any = groundtruth?.containers?.pdf?.pdf_info_any ?? null;
  m.gt_epub_total = groundtruth?.containers?.epub?.total ?? null;
  m.db_works = db?.counts?.read_works ?? null;
  m.db_tags = db?.counts?.read_tags ?? null;
  m.db_authors = db?.counts?.read_authors ?? null;
  return m;
}

export function compareSummaries(baseline, final) {
  if (!baseline?.metrics || !final?.metrics) return null;
  const keys = Object.keys(final.metrics);
  const rows = [];
  for (const key of keys) {
    const a = baseline.metrics[key];
    const b = final.metrics[key];
    if (a === null && b === null) continue;
    rows.push({ metric: key, baseline: a, final: b, delta: typeof a === 'number' && typeof b === 'number' ? round(b - a, 3) : null });
  }
  return rows;
}

