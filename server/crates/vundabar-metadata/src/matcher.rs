//! Pure matching, scoring and "magic input" parsing helpers for Read external
//! metadata providers.
//!
//! Everything here is deterministic, synchronous and side-effect free so the
//! server can score/rank provider candidates and unit-test the matching policy
//! without any network or database access.
//!
//! Scoring model:
//! * Title similarity is the dominant component: exact normalized equality
//!   scores `1.0`; containment (`"dune"` vs `"dune messiah"`) floors at `0.86`;
//!   otherwise Jaro-Winkler similarity is used.
//! * An optional author hint carried in the query (`"Title by Author"` or
//!   `"Title - Author"`) blends 18% author similarity into the score.
//! * An optional year hint (`"Title (1965)"`) nudges the score slightly.
//! * [`evaluate_candidates`] turns scores into an automatic decision:
//!   `NoMatch` below the accept threshold, `Ambiguous` when the runner-up is
//!   within the ambiguity margin, otherwise `AutoAccept`.

use vundabar_types::{IdentifyCandidate, MetadataProviderId};

/// Minimum combined score for a candidate to be accepted automatically.
pub const ACCEPT_THRESHOLD: f32 = 0.78;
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

/// What [`parse_magic_input`] extracted from a free-form Identify query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MagicInput {
    /// Provider referenced by an explicit prefix or a known provider URL.
    pub provider: Option<MetadataProviderId>,
    /// Provider-native identifier extracted from the prefix/URL.
    pub provider_id: Option<String>,
    /// Normalized ISBN-10/ISBN-13 (digits and a trailing `X` only).
    pub isbn: Option<String>,
    /// The URL the identifier was extracted from, when any.
    pub url: Option<String>,
    /// Remaining free-text query (title and optional author/year hints).
    pub query: String,
}

/// Normalize a title for comparison: lowercase, fold common Latin diacritics,
/// replace every run of non-alphanumeric characters with a single space and
/// trim.
#[must_use]
pub fn normalize_title(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pending_space = false;
    for ch in input.chars() {
        let folded = fold_char(ch);
        if folded.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            for lower in folded.to_lowercase() {
                out.push(lower);
            }
        } else {
            pending_space = true;
        }
    }
    out
}

fn fold_char(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'ž' | 'ź' | 'ż' => 'z',
        'š' | 'ś' => 's',
        'ł' => 'l',
        'đ' | 'ď' => 'd',
        'ť' => 't',
        'ř' => 'r',
        'ß' => 's',
        _ => ch,
    }
}

/// Jaro-Winkler similarity in `0.0..=1.0` over Unicode scalar values.
///
/// Identical strings (including two empty strings) score `1.0`; a single empty
/// input scores `0.0`. The Winkler prefix boost uses up to four leading
/// characters with the standard `0.1` scaling factor.
#[must_use]
pub fn jaro_winkler(a: &str, b: &str) -> f64 {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.is_empty() && b_chars.is_empty() {
        return 1.0;
    }
    if a_chars.is_empty() || b_chars.is_empty() {
        return 0.0;
    }
    if a_chars == b_chars {
        return 1.0;
    }
    let a_len = a_chars.len();
    let b_len = b_chars.len();
    let window = (a_len.max(b_len) / 2).saturating_sub(1);
    let mut a_matched = vec![false; a_len];
    let mut b_matched = vec![false; b_len];
    let mut matches = 0usize;

    for (i, a_ch) in a_chars.iter().enumerate() {
        let start = i.saturating_sub(window);
        let end = (i + window + 1).min(b_len);
        for j in start..end {
            if !b_matched[j] && b_chars[j] == *a_ch {
                a_matched[i] = true;
                b_matched[j] = true;
                matches += 1;
                break;
            }
        }
    }
    if matches == 0 {
        return 0.0;
    }

    let mut transpositions = 0usize;
    let mut k = 0usize;
    for (i, matched) in a_matched.iter().enumerate() {
        if !matched {
            continue;
        }
        while k < b_len && !b_matched[k] {
            k += 1;
        }
        if k < b_len {
            if a_chars[i] != b_chars[k] {
                transpositions += 1;
            }
            k += 1;
        }
    }
    let m = matches as f64;
    let t = (transpositions / 2) as f64;
    let jaro = (m / a_len as f64 + m / b_len as f64 + (m - t) / m) / 3.0;

    let prefix = a_chars
        .iter()
        .zip(b_chars.iter())
        .take(4)
        .take_while(|(a_ch, b_ch)| a_ch == b_ch)
        .count() as f64;
    let score = jaro + prefix * 0.1 * (1.0 - jaro);
    score.clamp(0.0, 1.0)
}

/// Title similarity used by [`score_candidate`].
fn title_similarity(query: &str, title: &str) -> f64 {
    let nq = normalize_title(query);
    let nt = normalize_title(title);
    if nq.is_empty() || nt.is_empty() {
        return 0.0;
    }
    if nq == nt {
        return 1.0;
    }
    let mut score = jaro_winkler(&nq, &nt);
    let shorter = nq.chars().count().min(nt.chars().count());
    if shorter >= 4 && (nq.contains(&nt) || nt.contains(&nq)) {
        score = score.max(0.86);
    }
    score
}

/// Extract an author hint from `"Title by Author"` or `"Title - Author"`.
fn author_hint(query: &str) -> Option<String> {
    // `to_ascii_lowercase` keeps byte offsets identical to the original string.
    let lower = query.to_ascii_lowercase();
    if let Some(pos) = lower.rfind(" by ") {
        let author = normalize_title(&query[pos + 4..]);
        if !author.is_empty() {
            return Some(author);
        }
    }
    if let Some(pos) = query.rfind(" - ") {
        let author = normalize_title(&query[pos + 3..]);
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

fn provider_from_hint(raw: &str) -> Option<MetadataProviderId> {
    MetadataProviderId::parse(&raw.trim().to_ascii_lowercase())
}

/// Parse an explicit `provider:id` prefix (e.g. `anilist:123`,
/// `mangadex:<uuid>`, `openlibrary:OL123W`).
fn parse_provider_prefix(token: &str) -> Option<(MetadataProviderId, String)> {
    let (provider_raw, id_raw) = token.split_once(':')?;
    if provider_raw.eq_ignore_ascii_case("http") || provider_raw.eq_ignore_ascii_case("https") {
        return None;
    }
    let provider = provider_from_hint(provider_raw)?;
    let id = id_raw.trim().trim_matches('/').to_owned();
    if id.is_empty() {
        return None;
    }
    Some((provider, id))
}

/// Parse a known provider URL into `(provider, provider_id)`.
fn parse_provider_url(url: &str) -> Option<(MetadataProviderId, String)> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed
        .host_str()?
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|segments| segments.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let id = |index: usize| segments.get(index).map(|s| (*s).to_owned());
    match host.as_str() {
        "anilist.co" => {
            let id = id(1)?;
            let _ = segments.first()?;
            Some((MetadataProviderId::Anilist, id))
        }
        "openlibrary.org" => {
            let id = id(1)?;
            Some((MetadataProviderId::Openlibrary, id))
        }
        "mangadex.org" => {
            let id = id(1)?;
            Some((MetadataProviderId::Mangadex, id))
        }
        "mangaupdates.com" => {
            let id = id(1)?;
            Some((MetadataProviderId::Mangaupdates, id))
        }
        "ranobedb.org" => {
            let id = id(1)?;
            Some((MetadataProviderId::Ranobedb, id))
        }
        "hardcover.app" => {
            let id = id(1)?;
            Some((MetadataProviderId::Hardcover, id))
        }
        _ => None,
    }
}

/// Normalize an ISBN candidate: strip hyphens/spaces, uppercase a trailing `X`
/// and accept only ISBN-10 or ISBN-13 digit shapes.
fn normalize_isbn(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match cleaned.len() {
        10 => {
            let first_nine = cleaned.chars().take(9).all(|c| c.is_ascii_digit());
            let last_ok = cleaned
                .chars()
                .nth(9)
                .is_some_and(|c| c.is_ascii_digit() || c == 'X');
            (first_nine && last_ok).then_some(cleaned)
        }
        13 => cleaned
            .chars()
            .all(|c| c.is_ascii_digit())
            .then_some(cleaned),
        _ => None,
    }
}

/// Extract provider ids, ISBN and provider URLs from free-form user input.
///
/// Recognized forms:
/// * Provider URLs: `https://anilist.co/manga/12345`,
///   `https://openlibrary.org/works/OL123W`, `https://www.mangadex.org/title/<uuid>`,
///   `https://www.mangaupdates.com/series/<id>`, `https://ranobedb.org/book/<id>`,
///   `https://hardcover.app/books/<id>`.
/// * Explicit prefixes: `anilist:123`, `mangadex:<uuid>`,
///   `openlibrary:OL123W`, `hardcover:123`, `ranobedb:123`, `mangaupdates:123`.
/// * ISBNs: `isbn:978-0-441-17271-9` or a bare ISBN-10/ISBN-13 token.
///
/// Everything not consumed as an identifier is returned as `query` (tokens
/// joined with single spaces).
#[must_use]
pub fn parse_magic_input(input: &str) -> MagicInput {
    let mut result = MagicInput::default();
    let mut remaining: Vec<String> = Vec::new();
    let tokens: Vec<&str> = input.split_whitespace().collect();

    for (index, raw_token) in tokens.iter().enumerate() {
        let token = raw_token.trim_matches(|c: char| matches!(c, ',' | ';'));
        if token.is_empty() {
            continue;
        }
        if result.url.is_none() && (token.starts_with("http://") || token.starts_with("https://")) {
            if let Some((provider, provider_id)) = parse_provider_url(token) {
                result.provider = Some(provider);
                result.provider_id = Some(provider_id);
                result.url = Some(token.to_owned());
                continue;
            }
            // Unknown URL: keep it in the free-text query rather than dropping.
            remaining.push(token.to_owned());
            continue;
        }
        if result.provider.is_none()
            && let Some((provider, provider_id)) = parse_provider_prefix(token)
        {
            result.provider = Some(provider);
            result.provider_id = Some(provider_id);
            continue;
        }
        if result.isbn.is_none() {
            let isbn_candidate = token
                .strip_prefix("isbn:")
                .or_else(|| token.strip_prefix("ISBN:"))
                .unwrap_or(token);
            if let Some(isbn) = normalize_isbn(isbn_candidate) {
                result.isbn = Some(isbn);
                continue;
            }
        }
        // Keep original token (without surrounding punctuation) for the query.
        let _ = index;
        remaining.push(token.trim_matches('"').to_owned());
    }

    result.query = remaining.join(" ");
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        provider: MetadataProviderId,
        id: &str,
        title: &str,
        authors: &[&str],
    ) -> IdentifyCandidate {
        IdentifyCandidate {
            provider,
            provider_id: id.to_owned(),
            title: title.to_owned(),
            authors: authors.iter().map(|a| (*a).to_owned()).collect(),
            year: None,
            overview: None,
            cover_url: None,
            score: 0.0,
        }
    }

    #[test]
    fn normalize_title_folds_case_punctuation_and_diacritics() {
        assert_eq!(
            normalize_title("  The Café—Vol. 2: A Tale! "),
            "the cafe vol 2 a tale"
        );
        assert_eq!(normalize_title("Dune"), "dune");
        assert_eq!(normalize_title("---"), "");
        assert_eq!(normalize_title("Pokémon"), "pokemon");
    }

    #[test]
    fn jaro_winkler_basics() {
        assert!((jaro_winkler("", "") - 1.0).abs() < 1e-9);
        assert!(jaro_winkler("", "abc").abs() < 1e-9);
        assert!((jaro_winkler("dune", "dune") - 1.0).abs() < 1e-9);
        let close = jaro_winkler("dune", "dunes");
        assert!(close > 0.9, "expected high similarity, got {close}");
        let far = jaro_winkler("dune", "zzzzzz");
        assert!(far < 0.3, "expected low similarity, got {far}");
        let mid = jaro_winkler("martha", "marhta");
        assert!(mid > 0.9 && mid < 1.0, "transposition score {mid}");
        // Symmetric.
        assert!(
            (jaro_winkler("kitten", "sitting") - jaro_winkler("sitting", "kitten")).abs() < 1e-9
        );
    }

    #[test]
    fn score_prefers_exact_title_over_partial() {
        let exact = candidate(
            MetadataProviderId::Openlibrary,
            "a",
            "Dune",
            &["Frank Herbert"],
        );
        let partial = candidate(
            MetadataProviderId::Openlibrary,
            "b",
            "Dune Messiah",
            &["Frank Herbert"],
        );
        let unrelated = candidate(
            MetadataProviderId::Openlibrary,
            "c",
            "Pride and Prejudice",
            &["Jane Austen"],
        );
        let s_exact = score_candidate("Dune", &exact);
        let s_partial = score_candidate("Dune", &partial);
        let s_unrelated = score_candidate("Dune", &unrelated);
        assert!(s_exact > 0.99, "exact: {s_exact}");
        assert!(s_partial > 0.8, "containment: {s_partial}");
        assert!(s_partial < s_exact);
        assert!(s_unrelated < 0.65, "unrelated: {s_unrelated}");
        assert!(s_unrelated < ACCEPT_THRESHOLD);
    }

    #[test]
    fn author_and_year_hints_nudge_scores() {
        let mut match_a = candidate(
            MetadataProviderId::Openlibrary,
            "a",
            "Dune",
            &["Frank Herbert"],
        );
        match_a.year = Some(1965);
        let mut match_b = candidate(
            MetadataProviderId::Openlibrary,
            "b",
            "Dune",
            &["Brian Herbert"],
        );
        match_b.year = Some(2000);

        let q = "Dune by Frank Herbert";
        let s_a = score_candidate(q, &match_a);
        let s_b = score_candidate(q, &match_b);
        assert!(
            s_a > s_b,
            "author hint should prefer Frank Herbert: {s_a} vs {s_b}"
        );

        let q_year = "Dune (1965)";
        let s_a_year = score_candidate(q_year, &match_a);
        let s_b_year = score_candidate(q_year, &match_b);
        assert!(
            s_a_year > s_b_year,
            "year hint should prefer 1965: {s_a_year} vs {s_b_year}"
        );
    }

    #[test]
    fn evaluate_candidates_thresholds_and_ambiguity() {
        let dune = candidate(
            MetadataProviderId::Openlibrary,
            "a",
            "Dune",
            &["Frank Herbert"],
        );
        let dune_2 = candidate(MetadataProviderId::Anilist, "b", "Dune", &["Frank Herbert"]);
        let other = candidate(
            MetadataProviderId::Openlibrary,
            "c",
            "Something Else Entirely",
            &["Nobody"],
        );

        let one = evaluate_candidates(
            "Dune",
            std::slice::from_ref(&dune),
            MatchThresholds::default(),
        );
        assert_eq!(one.decision, MatchDecision::AutoAccept);
        assert_eq!(one.best_index, Some(0));
        assert!(one.runner_up_score.is_none());

        let two = evaluate_candidates(
            "Dune",
            &[dune.clone(), dune_2.clone()],
            MatchThresholds::default(),
        );
        assert_eq!(two.decision, MatchDecision::Ambiguous);
        assert_eq!(two.runner_up_score, Some(two.best_score));

        let clear = evaluate_candidates(
            "Dune",
            &[dune.clone(), other.clone()],
            MatchThresholds::default(),
        );
        assert_eq!(clear.decision, MatchDecision::AutoAccept);
        assert_eq!(clear.best_index, Some(0));

        let none = evaluate_candidates("Dune", &[other], MatchThresholds::default());
        assert_eq!(none.decision, MatchDecision::NoMatch);
        assert_eq!(none.best_index, Some(0));

        let empty = evaluate_candidates("Dune", &[], MatchThresholds::default());
        assert_eq!(empty.decision, MatchDecision::NoMatch);
        assert!(empty.best_index.is_none());
    }

    #[test]
    fn evaluate_respects_custom_thresholds() {
        let c = candidate(MetadataProviderId::Openlibrary, "a", "Dune Messiah", &[]);
        let strict = MatchThresholds {
            accept: 0.99,
            ambiguity_margin: 0.08,
        };
        assert_eq!(
            evaluate_candidates("Dune", std::slice::from_ref(&c), strict).decision,
            MatchDecision::NoMatch
        );
        let loose = MatchThresholds {
            accept: 0.5,
            ambiguity_margin: 0.08,
        };
        assert_eq!(
            evaluate_candidates("Dune", &[c], loose).decision,
            MatchDecision::AutoAccept
        );
    }

    #[test]
    fn rank_candidates_scores_and_sorts_deterministically() {
        let mut list = vec![
            candidate(MetadataProviderId::Openlibrary, "b", "Dune Messiah", &[]),
            candidate(MetadataProviderId::Openlibrary, "a", "Dune", &[]),
            candidate(MetadataProviderId::Anilist, "c", "Dune", &[]),
        ];
        rank_candidates("Dune", &mut list);
        assert_eq!(list[0].title, "Dune");
        assert_eq!(list[0].provider, MetadataProviderId::Anilist);
        assert_eq!(list[1].provider, MetadataProviderId::Openlibrary);
        assert!(list[0].score >= list[1].score);
        assert!(list[1].score > list[2].score);
        assert!(list.iter().all(|c| (0.0..=1.0).contains(&c.score)));
    }

    #[test]
    fn magic_input_extracts_provider_urls() {
        let m = parse_magic_input("https://anilist.co/manga/12345");
        assert_eq!(m.provider, Some(MetadataProviderId::Anilist));
        assert_eq!(m.provider_id.as_deref(), Some("12345"));
        assert!(m.url.is_some());
        assert_eq!(m.query, "");

        let m = parse_magic_input("https://www.mangadex.org/title/abc-123");
        assert_eq!(m.provider, Some(MetadataProviderId::Mangadex));
        assert_eq!(m.provider_id.as_deref(), Some("abc-123"));

        let m = parse_magic_input("https://openlibrary.org/works/OL45804W");
        assert_eq!(m.provider, Some(MetadataProviderId::Openlibrary));
        assert_eq!(m.provider_id.as_deref(), Some("OL45804W"));

        let m = parse_magic_input("https://ranobedb.org/book/77");
        assert_eq!(m.provider, Some(MetadataProviderId::Ranobedb));
        assert_eq!(m.provider_id.as_deref(), Some("77"));

        let m = parse_magic_input("https://hardcover.app/books/123");
        assert_eq!(m.provider, Some(MetadataProviderId::Hardcover));
        assert_eq!(m.provider_id.as_deref(), Some("123"));

        let m = parse_magic_input("https://example.com/whatever");
        assert_eq!(m.provider, None);
        assert_eq!(m.query, "https://example.com/whatever");
    }

    #[test]
    fn magic_input_extracts_prefixes_and_isbn() {
        let m = parse_magic_input("anilist:42 Dune");
        assert_eq!(m.provider, Some(MetadataProviderId::Anilist));
        assert_eq!(m.provider_id.as_deref(), Some("42"));
        assert_eq!(m.query, "Dune");

        let m = parse_magic_input("mangadex:abc-123");
        assert_eq!(m.provider, Some(MetadataProviderId::Mangadex));
        assert_eq!(m.provider_id.as_deref(), Some("abc-123"));

        let m = parse_magic_input("isbn:978-0-441-17271-9");
        assert_eq!(m.isbn.as_deref(), Some("9780441172719"));
        assert_eq!(m.query, "");

        let m = parse_magic_input("0-441-17271-7 Dune");
        assert_eq!(m.isbn.as_deref(), Some("0441172717"));
        assert_eq!(m.query, "Dune");

        // Not an ISBN: too short / non-numeric.
        let m = parse_magic_input("Dune 1965");
        assert_eq!(m.isbn, None);
        assert_eq!(m.query, "Dune 1965");

        let m = parse_magic_input("Dune by Frank Herbert");
        assert_eq!(m.provider, None);
        assert_eq!(m.isbn, None);
        assert_eq!(m.query, "Dune by Frank Herbert");
    }
}
