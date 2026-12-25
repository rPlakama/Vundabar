//! Candidate scoring, media-kind alignment and auto-match evaluation.
//!
//! Kept in a submodule so `matcher.rs` stays under the 800-LOC file budget;
//! every public item is re-exported from `matcher`.

use vundabar_types::{IdentifyCandidate, ReadWorkKind};

use super::{jaro_winkler, normalize_title};

/// Minimum combined score for a candidate to be accepted automatically.
/// Matches Luthesca's default auto-match gate (`0.90`).
pub const ACCEPT_THRESHOLD: f32 = 0.90;
/// Minimum score for a candidate to be queued for manual review when the
/// auto-match gate is not cleared (Luthesca review floor `0.40`).
pub const REVIEW_THRESHOLD: f32 = 0.40;
/// Minimum score gap between the best and second-best candidate required to
/// auto-accept; closer runners-up make the match ambiguous (manual review).
pub const AMBIGUITY_MARGIN: f32 = 0.08;

/// Tunable thresholds for [`evaluate_candidates`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchThresholds {
    pub accept: f32,
    pub ambiguity_margin: f32,
}

impl Default for MatchThresholds {
    fn default() -> Self {
        Self {
            accept: ACCEPT_THRESHOLD,
            ambiguity_margin: AMBIGUITY_MARGIN,
        }
    }
}

/// Result category of automatic candidate evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchDecision {
    /// Best candidate clears the accept threshold and the ambiguity margin.
    AutoAccept,
    /// Best candidate clears the accept threshold but a runner-up is too close.
    Ambiguous,
    /// No candidate clears the accept threshold.
    NoMatch,
}

/// Evaluation result for a candidate list.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchEvaluation {
    pub decision: MatchDecision,
    /// Index of the best-scoring candidate (into the evaluated slice).
    pub best_index: Option<usize>,
    pub best_score: f32,
    pub runner_up_score: Option<f32>,
}

/// Remove every `[...]` / `(...)` release/date group (nested groups too; an
/// unbalanced opener drops the remainder). Used only for match-title
/// normalization; [`normalize_title`] keeps its documented punctuation rules.
fn strip_bracket_groups(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut stack: Vec<char> = Vec::new();
    for ch in input.chars() {
        match ch {
            '[' => stack.push(']'),
            '(' => stack.push(')'),
            ']' | ')' => {
                if stack.last() == Some(&ch) {
                    stack.pop();
                } else if stack.is_empty() {
                    out.push(ch);
                }
            }
            other => {
                if stack.is_empty() {
                    out.push(other);
                }
            }
        }
    }
    out
}

fn is_compact_marker(token: &str) -> bool {
    for prefix in ["volume", "vol", "chapter", "ch", "v", "c"] {
        if let Some(rest) = token.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

/// Match-title normalization (closer to Luthesca's `normalize_title`): drop
/// bracket/paren noise, fold diacritics/punctuation, strip trailing
/// volume/chapter markers (`Vol. 2`, `v01`, `Ch. 12`) and leading articles.
pub(super) fn match_title(input: &str) -> String {
    let stripped = strip_bracket_groups(input);
    let normalized = normalize_title(&stripped);
    let mut tokens: Vec<&str> = normalized.split_whitespace().collect();
    loop {
        if tokens.len() < 2 {
            break;
        }
        let last = tokens[tokens.len() - 1];
        let prev = tokens[tokens.len() - 2];
        if last.chars().all(|c| c.is_ascii_digit())
            && matches!(
                prev,
                "vol" | "volume" | "v" | "ch" | "chapter" | "c" | "book" | "part"
            )
        {
            tokens.truncate(tokens.len() - 2);
            continue;
        }
        if is_compact_marker(last) {
            tokens.pop();
            continue;
        }
        break;
    }
    if tokens.is_empty() {
        // A title consisting only of a volume/chapter marker (`Vol. 81`):
        // keep the normalized tokens rather than scoring everything 0.
        tokens = normalized.split_whitespace().collect();
    }
    if tokens.len() > 1 && matches!(tokens[0], "the" | "a" | "an") {
        tokens.remove(0);
    }
    tokens.join(" ")
}

/// Token-set similarity (`2·|A∩B| / (|A|+|B|)`) in `0.0..=1.0` over the
/// whitespace tokens of two already-normalized titles.
fn token_set_similarity(a: &str, b: &str) -> f64 {
    let left: Vec<&str> = a.split_whitespace().collect();
    let right: Vec<&str> = b.split_whitespace().collect();
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let mut remaining = right.clone();
    let mut intersection = 0usize;
    for token in &left {
        if let Some(position) = remaining.iter().position(|candidate| candidate == token) {
            remaining.swap_remove(position);
            intersection += 1;
        }
    }
    if intersection == 0 {
        return 0.0;
    }
    (2.0 * intersection as f64) / (left.len() + right.len()) as f64
}

/// Title similarity used by [`score_candidate`]: exact normalized match wins;
/// containment floors at `0.86`; otherwise a Jaro-Winkler + token-set blend.
fn title_similarity(query: &str, title: &str) -> f64 {
    let nq = match_title(query);
    let nt = match_title(title);
    if nq.is_empty() || nt.is_empty() {
        return 0.0;
    }
    if nq == nt {
        return 1.0;
    }
    let jw = jaro_winkler(&nq, &nt);
    let ts = token_set_similarity(&nq, &nt);
    let mut score = 0.55 * jw + 0.45 * ts;
    // A candidate that extends the query title (`Dune` → `Dune Messiah`)
    // floors at 0.86. The reverse (query extends candidate, e.g. `Deep Sea
    // Embers` vs `Deep Sea`) gets no floor: a short subset title must not look
    // like a confident match on its own.
    let query_tokens: Vec<&str> = nq.split_whitespace().collect();
    let title_tokens: Vec<&str> = nt.split_whitespace().collect();
    let extends_query = query_tokens.len() < title_tokens.len()
        && title_tokens
            .iter()
            .zip(query_tokens.iter())
            .all(|(left, right)| left == right);
    if extends_query && nq.chars().count() >= 4 {
        score = score.max(0.86);
    }
    score
}

/// Drop a trailing `(YYYY)` / `[YYYY]` year hint so it does not dilute the
/// author similarity comparison in `"Title by Author (YYYY)"`.
fn strip_year_suffix(raw: &str) -> &str {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() > 6 {
        let open = bytes[bytes.len() - 6];
        let close = bytes[bytes.len() - 1];
        let digits = &bytes[bytes.len() - 5..bytes.len() - 1];
        let paired = (open == b'(' && close == b')') || (open == b'[' && close == b']');
        if paired && digits.iter().all(u8::is_ascii_digit) {
            return trimmed[..trimmed.len() - 6].trim();
        }
    }
    trimmed
}

/// Extract an author hint from `"Title by Author"` or `"Title - Author"`.
fn author_hint(query: &str) -> Option<String> {
    // `to_ascii_lowercase` keeps byte offsets identical to the original string.
    let lower = query.to_ascii_lowercase();
    if let Some(pos) = lower.rfind(" by ") {
        let author = normalize_title(strip_year_suffix(&query[pos + 4..]));
        if !author.is_empty() {
            return Some(author);
        }
    }
    if let Some(pos) = query.rfind(" - ") {
        let author = normalize_title(strip_year_suffix(&query[pos + 3..]));
        if !author.is_empty() {
            return Some(author);
        }
    }
    None
}

/// Extract a trailing `(YYYY)` or `[YYYY]` year hint from the query.
fn year_hint(query: &str) -> Option<i32> {
    let bytes = query.as_bytes();
    let mut i = 0usize;
    while i + 6 <= bytes.len() {
        if matches!(bytes[i], b'(' | b'[')
            && bytes[i + 1..i + 5].iter().all(u8::is_ascii_digit)
            && matches!(bytes[i + 5], b')' | b']')
            && let Ok(text) = std::str::from_utf8(&bytes[i + 1..i + 5])
            && let Ok(year) = text.parse::<i32>()
            && (1000..=2999).contains(&year)
        {
            return Some(year);
        }
        i += 1;
    }
    None
}

/// Strip a trailing author/year hint from the query before title scoring.
fn title_only(query: &str) -> String {
    let mut text = query.trim().to_owned();
    let lower = text.to_ascii_lowercase();
    if let Some(pos) = lower.rfind(" by ") {
        text.truncate(pos);
    } else if let Some(pos) = text.rfind(" - ") {
        text.truncate(pos);
    }
    if let Some(year) = year_hint(&text) {
        for needle in [format!("({year})"), format!("[{year}]")] {
            if let Some(pos) = text.find(&needle) {
                text.replace_range(pos..pos + needle.len(), " ");
            }
        }
    }
    text.trim().to_owned()
}

/// Provider-facing query string: strip `by author` / `- author` / `(year)`
/// hints so a provider receives the title only. The full query (with hints)
/// still feeds [`score_candidate`] for ranking.
#[must_use]
pub fn provider_query(query: &str) -> String {
    let title = title_only(query);
    let trimmed = title.trim();
    if trimmed.is_empty() {
        query.trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Score one candidate against the user's query in `0.0..=1.0`.
///
/// The score combines title similarity with optional author/year hints parsed
/// out of the query. It is deterministic and pure.
#[must_use]
pub fn score_candidate(query: &str, candidate: &IdentifyCandidate) -> f32 {
    let title_query = title_only(query);
    let mut score = title_similarity(&title_query, &candidate.title);

    if let Some(hint) = author_hint(query) {
        let author_best = candidate
            .authors
            .iter()
            .map(|author| jaro_winkler(&normalize_title(author), &hint))
            .fold(0.0_f64, f64::max);
        score = 0.82 * score + 0.18 * author_best;
    }
    if let Some(year) = year_hint(query) {
        match candidate.year {
            Some(candidate_year) if candidate_year == year => score += 0.03,
            Some(_) => score -= 0.02,
            None => {}
        }
    }
    // Missing title is never a match even if other fields look plausible.
    if normalize_title(&candidate.title).is_empty() {
        return 0.0;
    }
    (score as f32).clamp(0.0, 1.0)
}

/// Score a candidate with an optional explicit external-ID hint (from
/// `provider:id`, a provider URL or a bracket tag). A matching provider id is a
/// deterministic `1.0` (Luthesca external-ID rule); otherwise the title/author/
/// year score applies.
#[must_use]
pub fn score_candidate_with_hint(
    query: &str,
    candidate: &IdentifyCandidate,
    id_hint: Option<&str>,
) -> f32 {
    if let Some(id) = id_hint.map(str::trim).filter(|id| !id.is_empty())
        && candidate.provider_id == id
    {
        return 1.0;
    }
    score_candidate(query, candidate)
}

/// Whether a provider format hint is compatible with the work's media kind
/// (Luthesca media-kind alignment). Unknown hints never mismatch.
fn kind_matches(kind: ReadWorkKind, hint: &str) -> bool {
    let hint = hint.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    if hint.is_empty() {
        return true;
    }
    let is_manga = matches!(
        hint.as_str(),
        "manga" | "manhwa" | "manhua" | "one_shot" | "oneshot" | "doujinshi" | "comic"
    );
    let is_novel = matches!(
        hint.as_str(),
        "novel" | "light_novel" | "web_novel" | "book" | "lightnovel"
    );
    let is_book = matches!(
        hint.as_str(),
        "book" | "novel" | "light_novel" | "nonfiction"
    );
    match kind {
        ReadWorkKind::Manga | ReadWorkKind::Comic => is_manga,
        ReadWorkKind::Novel => is_novel || is_book,
        ReadWorkKind::Book => is_book,
        ReadWorkKind::Ao3 => true,
    }
}

/// Full scoring with query context: optional media kind (format alignment)
/// and an explicit external-ID hint (`provider:id` / URL). This mirrors
/// Luthesca's `score_candidate`:
///
/// * explicit external-ID match → `1.0`;
/// * exact normalized title → `1.0`; other title matches are scaled by `0.92`;
/// * media-kind alignment: compatible hint `+0.08`, incompatible `-0.18`
///   (waived for `media_fallback` candidates), unknown hint `+0.04`;
/// * author/year hints from the query are already part of [`score_candidate`].
///
/// The `0.90` auto-match gate plus the `0.08` ambiguity margin therefore only
/// accepts confident, unambiguous and kind-compatible matches; lower-scoring
/// plausible candidates (`>= 0.40`) go to manual review.
#[must_use]
pub fn score_candidate_with_context(
    query: &str,
    candidate: &IdentifyCandidate,
    kind: Option<ReadWorkKind>,
    id_hint: Option<&str>,
) -> f32 {
    if let Some(id) = id_hint.map(str::trim).filter(|id| !id.is_empty())
        && candidate.provider_id == id
    {
        return 1.0;
    }
    let base = score_candidate(query, candidate);
    if base <= 0.0 {
        return 0.0;
    }
    let mut score = if base >= 0.999 { base } else { base * 0.92 };
    if let Some(kind) = kind {
        match candidate
            .format_hint
            .as_deref()
            .map(str::trim)
            .filter(|hint| !hint.is_empty())
        {
            Some(hint) => {
                if kind_matches(kind, hint) {
                    score = (score + 0.08).min(1.0);
                } else if candidate.media_fallback {
                    // The provider itself retried with another medium because
                    // it had no entry in the expected format (webtoon/novel
                    // catalogued as MANGA): keep the title/author score and
                    // waive the mismatch penalty; `format_hint` stays real.
                } else {
                    score = (score - 0.18).max(0.0);
                }
            }
            None => {
                score = (score + 0.04).min(1.0);
            }
        }
    }
    score
}

/// Score every candidate with context and sort descending (stable on ties so
/// provider order / id is the deterministic tie-breaker).
pub fn rank_candidates_with_context(
    query: &str,
    candidates: &mut [IdentifyCandidate],
    kind: Option<ReadWorkKind>,
    id_hint: Option<&str>,
) {
    for candidate in candidates.iter_mut() {
        candidate.score = score_candidate_with_context(query, candidate, kind, id_hint);
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider.as_str().cmp(b.provider.as_str()))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
}

/// Evaluate already-scored candidates against the matching policy. Use after
/// [`rank_candidates_with_context`] (auto-match) so kind/id context is part of
/// the decision. Expects `candidates` sorted best-first.
#[must_use]
pub fn evaluate_scored(
    candidates: &[IdentifyCandidate],
    thresholds: MatchThresholds,
) -> MatchEvaluation {
    let Some((best_index, best)) =
        candidates
            .iter()
            .enumerate()
            .max_by(|(left_idx, left), (right_idx, right)| {
                left.score
                    .partial_cmp(&right.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    // Lower index wins ties (stable best-first ordering).
                    .then_with(|| right_idx.cmp(left_idx))
            })
    else {
        return MatchEvaluation {
            decision: MatchDecision::NoMatch,
            best_index: None,
            best_score: 0.0,
            runner_up_score: None,
        };
    };
    let runner_up = candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != best_index)
        .map(|(_, candidate)| candidate.score)
        .fold(0.0_f32, f32::max);
    let has_runner_up = candidates.len() > 1;
    let runner_up_score = has_runner_up.then_some(runner_up);
    let decision = if best.score < thresholds.accept {
        MatchDecision::NoMatch
    } else if let Some(runner) = runner_up_score
        && best.score - runner < thresholds.ambiguity_margin
    {
        MatchDecision::Ambiguous
    } else {
        MatchDecision::AutoAccept
    };
    MatchEvaluation {
        decision,
        best_index: Some(best_index),
        best_score: best.score,
        runner_up_score,
    }
}

/// Score every candidate against `query` and sort descending by score (stable
/// on ties so provider order / id acts as the deterministic tie-breaker).
pub fn rank_candidates(query: &str, candidates: &mut [IdentifyCandidate]) {
    for candidate in candidates.iter_mut() {
        candidate.score = score_candidate(query, candidate);
    }
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider.as_str().cmp(b.provider.as_str()))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
}

/// Evaluate a candidate list against the matching policy.
///
/// Scores are recomputed with [`score_candidate`]; the returned `best_index`
/// indexes into `candidates` (the caller may have sorted beforehand).
#[must_use]
pub fn evaluate_candidates(
    query: &str,
    candidates: &[IdentifyCandidate],
    thresholds: MatchThresholds,
) -> MatchEvaluation {
    let mut best: Option<(usize, f32)> = None;
    let mut runner_up = 0.0_f32;
    for (index, candidate) in candidates.iter().enumerate() {
        let score = score_candidate(query, candidate);
        match best {
            None => best = Some((index, score)),
            Some((_, best_score)) => {
                if score > best_score {
                    runner_up = runner_up.max(best_score);
                    best = Some((index, score));
                } else {
                    runner_up = runner_up.max(score);
                }
            }
        }
    }
    let Some((best_index, best_score)) = best else {
        return MatchEvaluation {
            decision: MatchDecision::NoMatch,
            best_index: None,
            best_score: 0.0,
            runner_up_score: None,
        };
    };
    let has_runner_up = candidates.len() > 1;
    let runner_up_score = has_runner_up.then_some(runner_up);
    let decision = if best_score < thresholds.accept {
        MatchDecision::NoMatch
    } else if let Some(runner) = runner_up_score
        && best_score - runner < thresholds.ambiguity_margin
    {
        MatchDecision::Ambiguous
    } else {
        MatchDecision::AutoAccept
    };
    MatchEvaluation {
        decision,
        best_index: Some(best_index),
        best_score,
        runner_up_score,
    }
}
