//! Clean-room Watch metadata query hygiene, embedded provider ID extraction,
//! Unicode title normalization, and Jellyfin-inspired candidate scoring/merging.
//!
//! Designed for messy real-world filenames/folders such as:
//! * `300 (2007) (2160p)` -> query `"300"`, year `Some(2007)`
//! * `Mulan.2020.2160p.UHD.BluRay.x265.HDR10-GROUP [tmdbid=337401]` -> query `"Mulan"`, year `Some(2020)`, tmdb `"337401"`
//! * `Marvel's Agents of S.H.I.E.L.D. (2013) {imdb-tt2364582}` -> preserves `S.H.I.E.L.D.`, imdb `"tt2364582"`
//! * `WALL-E (2008)` vs `WALL·E` -> comparable title `"wall e"` (+8 exact match)

/// Provider IDs extracted directly from a folder or filename
/// (e.g. `[tmdbid=603]`, `{imdb-tt0133093}`, `(tvdb=121361)`, or bare `tt0133093`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbeddedProviderIds {
    pub tmdb: Option<String>,
    pub imdb: Option<String>,
    pub tvdb: Option<String>,
    pub tvmaze: Option<String>,
    pub anilist: Option<String>,
}

impl EmbeddedProviderIds {
    /// Merge missing IDs from `other` (existing non-empty IDs win).
    pub fn merge_from(&mut self, other: &Self) {
        if self.tmdb.is_none() {
            self.tmdb.clone_from(&other.tmdb);
        }
        if self.imdb.is_none() {
            self.imdb.clone_from(&other.imdb);
        }
        if self.tvdb.is_none() {
            self.tvdb.clone_from(&other.tvdb);
        }
        if self.tvmaze.is_none() {
            self.tvmaze.clone_from(&other.tvmaze);
        }
        if self.anilist.is_none() {
            self.anilist.clone_from(&other.anilist);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tmdb.is_none()
            && self.imdb.is_none()
            && self.tvdb.is_none()
            && self.tvmaze.is_none()
            && self.anilist.is_none()
    }
}

/// Cleaned search parameters produced by [`clean_watch_query`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanedWatchQuery {
    /// Human-readable cleaned title (preserves `S.H.I.E.L.D.` and `WALL·E`).
    pub title: String,
    /// Search-ready query (non-word punctuation except `·` collapsed to spaces).
    pub search_query: String,
    /// Normalized comparable key (all punctuation including `·` collapsed, lowercase).
    pub comparable: String,
    /// Extracted 4-digit production year (`1900..=2099`) when present.
    pub year: Option<i32>,
    /// Any provider IDs embedded in the input string.
    pub embedded_ids: EmbeddedProviderIds,
}

/// Extract embedded provider IDs from a path, folder name, or title.
#[must_use]
pub fn extract_embedded_ids(input: &str) -> EmbeddedProviderIds {
    let mut ids = EmbeddedProviderIds::default();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let close = match bytes[i] {
            b'[' => b']',
            b'(' => b')',
            b'{' => b'}',
            _ => {
                i += 1;
                continue;
            }
        };
        let Some(rel_end) = bytes[i + 1..].iter().position(|&b| b == close) else {
            i += 1;
            continue;
        };
        let inner = &input[i + 1..i + 1 + rel_end];
        parse_bracket_attribute(inner, &mut ids);
        i += rel_end + 2;
    }
    if ids.imdb.is_none() {
        ids.imdb = find_bare_imdb_id(input);
    }
    ids
}

fn parse_bracket_attribute(inner: &str, ids: &mut EmbeddedProviderIds) {
    let trimmed = inner.trim();
    let Some(sep_idx) = trimmed.find(['=', '-', ':']) else {
        return;
    };
    let key = trimmed[..sep_idx].trim().to_ascii_lowercase();
    let val = trimmed[sep_idx + 1..].trim();
    if val.is_empty() {
        return;
    }
    match key.as_str() {
        "tmdb" | "tmdbid" if is_positive_digits(val) && ids.tmdb.is_none() => {
            ids.tmdb = Some(val.to_owned());
        }
        "imdb" | "imdbid" if is_valid_imdb_id(val) && ids.imdb.is_none() => {
            ids.imdb = Some(val.to_ascii_lowercase());
        }
        "tvdb" | "tvdbid" if is_positive_digits(val) && ids.tvdb.is_none() => {
            ids.tvdb = Some(val.to_owned());
        }
        "tvmaze" | "tvmazeid" if is_positive_digits(val) && ids.tvmaze.is_none() => {
            ids.tvmaze = Some(val.to_owned());
        }
        "anilist" | "anilistid" if is_positive_digits(val) && ids.anilist.is_none() => {
            ids.anilist = Some(val.to_owned());
        }
        _ => {}
    }
}

fn is_positive_digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit()) && s != "0"
}

/// True when `s` matches IMDb title ID format `tt` + 7..=9 digits.
#[must_use]
pub fn is_valid_imdb_id(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    let Some(digits) = lower.strip_prefix("tt") else {
        return false;
    };
    (7..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

fn find_bare_imdb_id(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i + 9 <= bytes.len() {
        let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if prev_ok
            && (bytes[i] == b't' || bytes[i] == b'T')
            && (bytes[i + 1] == b't' || bytes[i + 1] == b'T')
        {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let dlen = j - (i + 2);
            let next_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if (7..=9).contains(&dlen) && next_ok {
                return Some(input[i..j].to_ascii_lowercase());
            }
        }
        i += 1;
    }
    None
}

/// Clean a Watch title/filename into a search query, extracted year, and embedded IDs.
#[must_use]
pub fn clean_watch_query(raw: &str) -> CleanedWatchQuery {
    let embedded_ids = extract_embedded_ids(raw);

    // 1. Strip leading `[ReleaseGroup]` and all bracketed provider ID / quality blocks.
    let mut work = strip_leading_group_brackets(raw.trim());
    work = strip_noise_brackets(&work);

    // 2. Extract 4-digit year (1900..=2099) & truncate everything after it when
    //    there is a non-empty title before the year (so `1917 (2019)` keeps `1917`
    //    and `300 (2007) (2160p)` yields `"300"` + `Some(2007)`).
    let (after_year, year) = extract_year_and_truncate(&work);
    work = after_year;

    // 3. Convert `.` / `_` separators to spaces while preserving initialisms like `S.H.I.E.L.D.`.
    work = replace_separators_preserving_initialisms(&work);

    // 4. Truncate from the first release/spec/extra keyword onward.
    work = truncate_at_release_tokens(&work);

    // 5. Trim stray separators/empty parens at the edges (preserve trailing initialism dot like `S.H.I.E.L.D.`).
    let mut trimmed = work.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '_' | '(' | ')' | '[' | ']' | '{' | '}')
    });
    trimmed = trimmed.trim_start_matches('.');
    while trimmed.ends_with('.') {
        let bytes = trimmed.as_bytes();
        let is_initialism = bytes.len() >= 3
            && bytes[bytes.len() - 2].is_ascii_alphabetic()
            && bytes[bytes.len() - 3] == b'.';
        if is_initialism {
            break;
        }
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    let title = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");

    let final_title = if title.is_empty() {
        raw.trim().to_owned()
    } else {
        title
    };
    let search_query = sanitize_search_terms(&final_title);
    let comparable = normalize_comparable_title(&final_title);

    CleanedWatchQuery {
        title: final_title,
        search_query,
        comparable,
        year,
        embedded_ids,
    }
}

fn strip_leading_group_brackets(s: &str) -> String {
    let mut cur = s.trim();
    while let Some(rest) = cur.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let after = rest[end + 1..].trim_start();
            if !after.is_empty() {
                cur = after;
                continue;
            }
        }
        break;
    }
    cur.to_owned()
}

fn strip_noise_brackets(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let close = match ch {
            '[' => Some(']'),
            '{' => Some('}'),
            '(' => Some(')'),
            _ => None,
        };
        if let Some(close_ch) = close
            && let Some(rel) = chars[i + 1..].iter().position(|&c| c == close_ch)
        {
            let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
            let trimmed = inner.trim();
            // Keep parenthesized 4-digit years like `(2007)` for step 2; drop provider IDs,
            // resolutions, codecs, and square/curly tag blocks (`[1080p]`, `{tmdb-123}`).
            let is_paren_year = ch == '('
                && trimmed.len() == 4
                && trimmed.bytes().all(|b| b.is_ascii_digit())
                && trimmed
                    .parse::<i32>()
                    .is_ok_and(|y| (1900..=2099).contains(&y));
            let is_noise = ch == '[' || ch == '{' || (!is_paren_year && is_bracket_noise(trimmed));
            if is_noise {
                out.push(' ');
                i += rel + 2;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn is_bracket_noise(inner: &str) -> bool {
    if inner.is_empty() {
        return true;
    }
    let lower = inner.to_ascii_lowercase();
    if lower.contains('=')
        && ["tmdb", "imdb", "tvdb", "tvmaze", "anilist", "mal"]
            .iter()
            .any(|k| lower.starts_with(k))
    {
        return true;
    }
    if is_valid_imdb_id(&lower) {
        return true;
    }
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    !tokens.is_empty() && tokens.iter().all(|t| is_release_token(t))
}

fn extract_year_and_truncate(s: &str) -> (String, Option<i32>) {
    let bytes = s.as_bytes();
    let mut found: Option<(usize, i32)> = None;
    let mut i = 0usize;
    while i + 4 <= bytes.len() {
        let prev_sep =
            i > 0 && matches!(bytes[i - 1], b' ' | b'.' | b'_' | b'-' | b'(' | b'[' | b'{');
        let all_digits = bytes[i..i + 4].iter().all(u8::is_ascii_digit);
        let next_sep = i + 4 == bytes.len()
            || matches!(bytes[i + 4], b' ' | b'.' | b'_' | b'-' | b')' | b']' | b'}');
        if prev_sep && all_digits && next_sep {
            // Skip full ISO dates like `2020.05.12` or `2020-05-12` (not `2020.2160p`).
            let looks_like_date = i + 10 <= bytes.len()
                && matches!(bytes[i + 4], b'.' | b'-')
                && bytes[i + 5].is_ascii_digit()
                && bytes[i + 6].is_ascii_digit()
                && bytes[i + 7] == bytes[i + 4]
                && bytes[i + 8].is_ascii_digit()
                && bytes[i + 9].is_ascii_digit();
            if !looks_like_date
                && let Ok(year) = s[i..i + 4].parse::<i32>()
                && (1900..=2099).contains(&year)
            {
                let cut = if i > 0 && matches!(bytes[i - 1], b'(' | b'[' | b'{') {
                    i - 1
                } else {
                    i
                };
                let prefix = s[..cut].trim_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '.' | '_' | '-' | '(' | '[')
                });
                if !prefix.is_empty() {
                    // Prefer the last valid year marker if a title itself contains a year (e.g. `2001 A Space Odyssey (1968)`).
                    found = Some((cut, year));
                }
            }
        }
        i += 1;
    }
    if let Some((cut, year)) = found {
        (s[..cut].trim().to_owned(), Some(year))
    } else {
        (s.to_owned(), None)
    }
}

fn replace_separators_preserving_initialisms(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            out.push(' ');
        } else if ch == '.' {
            // Preserve dots inside single-letter initialisms like `S.H.I.E.L.D.` or `Mr.`
            let prev_is_single = idx >= 1
                && chars[idx - 1].is_alphabetic()
                && (idx < 2 || !chars[idx - 2].is_alphabetic());
            let next_is_single = idx + 1 < chars.len()
                && chars[idx + 1].is_alphabetic()
                && (idx + 2 >= chars.len() || chars[idx + 2] == '.');
            if prev_is_single && (next_is_single || (idx >= 2 && chars[idx - 2] == '.')) {
                out.push('.');
            } else {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn truncate_at_release_tokens(s: &str) -> String {
    let tokens: Vec<&str> = s.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }
    let mut kept = Vec::with_capacity(tokens.len());
    for (idx, tok) in tokens.iter().enumerate() {
        let cleaned = tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '-' | ','));
        let lower = cleaned.to_ascii_lowercase();
        if idx > 0 && (is_release_token(&lower) || is_episode_suffix(&lower)) {
            break;
        }
        kept.push(*tok);
    }
    kept.join(" ")
}

fn is_episode_suffix(tok: &str) -> bool {
    let b = tok.as_bytes();
    // Matches `s01e02`, `e01-e02`, `s01`
    if b.len() >= 3 && b[0] == b's' && b[1].is_ascii_digit() && b[2].is_ascii_digit() {
        return b.len() == 3 || (b.len() >= 6 && b[3] == b'e' && b[4].is_ascii_digit());
    }
    if b.len() >= 3 && b[0] == b'e' && b[1].is_ascii_digit() && b[2].is_ascii_digit() {
        return b.len() == 3 || b.get(3) == Some(&b'-');
    }
    false
}

fn is_release_token(tok: &str) -> bool {
    matches!(
        tok,
        "4k" | "uhd"
            | "ultrahd"
            | "2160p"
            | "1080p"
            | "1080i"
            | "720p"
            | "720i"
            | "576p"
            | "576i"
            | "480p"
            | "480i"
            | "hdr"
            | "hdr10"
            | "hdr10plus"
            | "hlg"
            | "dv"
            | "dovi"
            | "sdr"
            | "bluray"
            | "blu-ray"
            | "bdrip"
            | "brrip"
            | "bdremux"
            | "remux"
            | "web-dl"
            | "webdl"
            | "webrip"
            | "hdtv"
            | "hdrip"
            | "dvdrip"
            | "dvdscr"
            | "hddvd"
            | "x264"
            | "x265"
            | "h264"
            | "h265"
            | "hevc"
            | "avc"
            | "av1"
            | "xvid"
            | "divx"
            | "10bit"
            | "8bit"
            | "aac"
            | "ac3"
            | "eac3"
            | "ddp"
            | "ddp5"
            | "dts"
            | "dtshd"
            | "dts-hd"
            | "truehd"
            | "atmos"
            | "flac"
            | "opus"
            | "proper"
            | "repack"
            | "rerip"
            | "internal"
            | "limited"
            | "unrated"
            | "extended"
            | "multi"
            | "dual"
            | "subs"
            | "dubbed"
            | "subbed"
            | "trailer"
            | "sample"
            | "featurette"
            | "behindthescenes"
            | "deletedscenes"
    )
}

/// TMDb-style search query sanitizer: replaces non-alphanumeric punctuation
/// (except middle dot `·`, e.g. `WALL·E`) with single spaces.
#[must_use]
pub fn sanitize_search_terms(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() || ch == '·' {
            out.push(ch);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_owned()
}

/// Normalize a title for equality/prefix comparison: strips ALL punctuation
/// (including `·`, `-`, `:`, `'`), collapses spaces, lowercases.
#[must_use]
pub fn normalize_comparable_title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_owned()
}

/// Score one candidate against `(query_norm, query_year)` using Jellyfin's
/// tiered scoring formula:
/// * Exact normalized title or original_title match: `+8`
/// * Whole-word prefix match (`cand.starts_with(query_norm + " ")`): `+4`
/// * Year within `±1` year: `+2`
fn score_normalized_title(query_norm: &str, norm: &str) -> u32 {
    if norm == query_norm {
        8
    } else if norm.len() > query_norm.len()
        && norm.starts_with(query_norm)
        && norm.as_bytes().get(query_norm.len()) == Some(&b' ')
    {
        4
    } else {
        0
    }
}

fn score_year(query_year: Option<i32>, candidate_year: Option<i32>) -> u32 {
    match (query_year, candidate_year) {
        (Some(qy), Some(cy)) if qy > 0 && (cy - qy).abs() <= 1 => 2,
        _ => 0,
    }
}

#[must_use]
pub fn score_watch_candidate(
    query_norm: &str,
    query_year: Option<i32>,
    title: &str,
    original_title: Option<&str>,
    candidate_year: Option<i32>,
) -> u32 {
    if query_norm.is_empty() {
        return 0;
    }
    let title_score = score_normalized_title(query_norm, &normalize_comparable_title(title));
    let orig_score = if title_score < 8 {
        original_title.map_or(0, |orig| {
            score_normalized_title(query_norm, &normalize_comparable_title(orig))
        })
    } else {
        0
    };
    title_score.max(orig_score) + score_year(query_year, candidate_year)
}

/// Score candidates via Jellyfin's 8/4/2 ±1-year formula (stable sort so ties
/// preserve provider priority & relevance) and gap-fill missing fields across
/// matching cross-provider duplicates without overwriting higher-priority data.
#[must_use]
pub fn rank_and_merge_watch_candidates(
    candidates: Vec<vundabar_types::WatchIdentifyCandidate>,
    query_norm: &str,
    query_year: Option<i32>,
) -> Vec<vundabar_types::WatchIdentifyCandidate> {
    let mut keyed: Vec<(u32, String, vundabar_types::WatchIdentifyCandidate)> = candidates
        .into_iter()
        .map(|cand| {
            let norm_title = normalize_comparable_title(&cand.title);
            let score = if query_norm.is_empty() {
                0
            } else {
                let title_score = score_normalized_title(query_norm, &norm_title);
                let orig_score = if title_score < 8 {
                    cand.original_title.as_deref().map_or(0, |orig| {
                        score_normalized_title(query_norm, &normalize_comparable_title(orig))
                    })
                } else {
                    0
                };
                title_score.max(orig_score) + score_year(query_year, cand.year)
            };
            (score, norm_title, cand)
        })
        .collect();
    keyed.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut merged: Vec<(String, vundabar_types::WatchIdentifyCandidate)> =
        Vec::with_capacity(keyed.len());
    for (_, cand_norm, cand) in keyed {
        let existing = merged.iter_mut().find(|(m_norm, m)| {
            let year_ok = match (m.year, cand.year) {
                (Some(y1), Some(y2)) => (y1 - y2).abs() <= 1,
                _ => true,
            };
            *m_norm == cand_norm && year_ok
        });
        if let Some((_, target)) = existing {
            if target.year.is_none() {
                target.year = cand.year;
            }
            if target.overview.is_none()
                || (target
                    .overview
                    .as_deref()
                    .is_some_and(|o| o.starts_with("Starring: "))
                    && cand.overview.is_some())
            {
                target.overview = cand.overview;
            }
            if target.poster_url.is_none() {
                target.poster_url = cand.poster_url;
            }
            if target.backdrop_url.is_none() {
                target.backdrop_url = cand.backdrop_url;
            }
            if target.rating.is_none() {
                target.rating = cand.rating;
            }
            if target.genres.is_empty() {
                target.genres = cand.genres;
            }
        } else {
            merged.push((cand_norm, cand));
        }
    }
    merged.into_iter().map(|(_, cand)| cand).collect()
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_messy_watch_filenames_and_extracts_ids() {
        let c1 = clean_watch_query("300 (2007) (2160p)");
        assert_eq!(c1.title, "300");
        assert_eq!(c1.year, Some(2007));

        let c2 = clean_watch_query(
            "[SubGroup] Mulan.2020.2160p.UHD.BluRay.x265.HDR10-GROUP [tmdbid=337401]",
        );
        assert_eq!(c2.title, "Mulan");
        assert_eq!(c2.year, Some(2020));
        assert_eq!(c2.embedded_ids.tmdb.as_deref(), Some("337401"));

        let c3 = clean_watch_query("Marvel's Agents of S.H.I.E.L.D. (2013) {imdb-tt2364582}");
        assert_eq!(c3.title, "Marvel's Agents of S.H.I.E.L.D.");
        assert_eq!(c3.year, Some(2013));
        assert_eq!(c3.embedded_ids.imdb.as_deref(), Some("tt2364582"));

        let c4 = clean_watch_query("WALL·E (2008)");
        assert_eq!(c4.search_query, "WALL·E");
        assert_eq!(c4.comparable, normalize_comparable_title("WALL-E"));
    }

    #[test]
    fn scores_remakes_and_word_boundary_prefixes_accurately() {
        let q = normalize_comparable_title("Mulan");
        assert_eq!(
            score_watch_candidate(&q, Some(2020), "Mulan", None, Some(2020)),
            10
        );
        assert_eq!(
            score_watch_candidate(&q, Some(2020), "Mulan", None, Some(2019)),
            10
        );
        assert_eq!(
            score_watch_candidate(&q, Some(2020), "Mulan", None, Some(1998)),
            8
        );

        let w = normalize_comparable_title("Wall");
        assert_eq!(
            score_watch_candidate(&w, None, "Wall Street", None, None),
            4
        );
        assert_eq!(
            score_watch_candidate(&w, None, "Wallace & Gromit", None, None),
            0
        );
    }
}
