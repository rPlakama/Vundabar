//! Pure matching, scoring and "magic input" parsing helpers for Read external
//! metadata providers.
//!
//! Everything here is deterministic, synchronous and side-effect free so the
//! server can score/rank provider candidates and unit-test the matching policy
//! without any network or database access.
//!
//! Scoring lives in the private `score` submodule (re-exported here so the
//! public API stays `vundabar_metadata::matcher::*`):
//! * title similarity = exact normalized match (`1.0`), else a Jaro-Winkler +
//!   token-set blend (`0.55·JW + 0.45·TS`), with a `0.86` floor only when the
//!   candidate title extends the query title (`Dune` → `Dune Messiah`);
//! * media-kind alignment: compatible `format_hint` `+0.08`, incompatible
//!   `-0.18`, unknown `+0.04`; non-exact matches are scaled by `0.92`;
//! * optional author hint (`Title by Author` / `Title - Author`) blends 18%
//!   author similarity; an optional `(YYYY)` year hint nudges the score;
//! * explicit external-ID hints (`provider:id` / provider URL) score `1.0`.
//!
//! `parse_magic_input` extracts provider URLs, `provider:id` prefixes,
//! bracketed tags (`[alid-30002]`, `[isbn-…]`) and ISBN-10/13 values (with
//! checksum validation).

use vundabar_types::MetadataProviderId;

#[path = "matcher_score.rs"]
mod score;
pub use score::{
    ACCEPT_THRESHOLD, AMBIGUITY_MARGIN, MatchDecision, MatchEvaluation, MatchThresholds,
    REVIEW_THRESHOLD, evaluate_candidates, evaluate_scored, provider_query, rank_candidates,
    rank_candidates_with_context, score_candidate, score_candidate_with_context,
    score_candidate_with_hint,
};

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

fn valid_isbn13(digits: &str) -> bool {
    let mut sum = 0u32;
    for (index, byte) in digits.bytes().enumerate() {
        let Some(digit) = (byte as char).to_digit(10) else {
            return false;
        };
        sum += if index % 2 == 0 { digit } else { digit * 3 };
    }
    sum.is_multiple_of(10)
}

fn valid_isbn10(digits: &str) -> bool {
    let mut sum = 0u32;
    for (index, byte) in digits.bytes().enumerate() {
        let value = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'X' if index == 9 => 10,
            _ => return false,
        };
        sum += value * u32::try_from(10 - index).unwrap_or(0);
    }
    sum.is_multiple_of(11)
}

/// Normalize an ISBN candidate: strip `urn:isbn:`, hyphens and spaces,
/// uppercase a trailing `X`, accept ISBN-10 or ISBN-13 only when the check
/// digit validates (so arbitrary 10/13-digit numbers are not misread as
/// ISBNs).
fn normalize_isbn(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .strip_prefix("urn:isbn:")
        .or_else(|| trimmed.strip_prefix("URN:ISBN:"))
        .unwrap_or(trimmed);
    let cleaned: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match cleaned.len() {
        10 => valid_isbn10(&cleaned).then_some(cleaned),
        13 => valid_isbn13(&cleaned).then_some(cleaned),
        _ => None,
    }
}

/// Provider short tags used in bracketed folder/release markers
/// (`[alid-30002]`, `[md-<uuid>]`, `[mu-123]`, `[rdb-42]`, `[olid-OL…]`,
/// `[hc-123]`, `[isbn-978…]`).
fn provider_from_tag(prefix: &str) -> Option<MetadataProviderId> {
    match prefix.trim().to_ascii_lowercase().as_str() {
        "alid" | "anilist" => Some(MetadataProviderId::Anilist),
        "md" | "mangadex" => Some(MetadataProviderId::Mangadex),
        "mu" | "mangaupdates" => Some(MetadataProviderId::Mangaupdates),
        "rdb" | "ranobedb" => Some(MetadataProviderId::Ranobedb),
        "olid" | "openlibrary" => Some(MetadataProviderId::Openlibrary),
        "hc" | "hardcover" => Some(MetadataProviderId::Hardcover),
        _ => None,
    }
}

/// Parse one bracketed tag: `(Some(provider), id)` for a provider id,
/// `(None, isbn)` for an ISBN tag, or `None` when the group is ordinary text
/// (e.g. `[Group]`).
fn parse_bracket_tag(inner: &str) -> Option<(Option<MetadataProviderId>, String)> {
    let (prefix, value) = inner.split_once('-').or_else(|| inner.split_once(':'))?;
    let value = value.trim();
    if value.is_empty() || value.len() > 80 {
        return None;
    }
    if prefix.trim().eq_ignore_ascii_case("isbn") {
        return normalize_isbn(value).map(|isbn| (None, isbn));
    }
    provider_from_tag(prefix).map(|provider| (Some(provider), value.to_owned()))
}

/// Consume recognised bracketed tags from the front of the input and return
/// the remaining text (unknown groups such as `[Group]` stay in the query).
fn extract_bracket_tags(input: &str, result: &mut MagicInput) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '['
            && let Some(offset) = chars[index + 1..].iter().position(|c| *c == ']')
        {
            let end = index + 1 + offset;
            let inner: String = chars[index + 1..end].iter().collect();
            if let Some((provider, id)) = parse_bracket_tag(&inner) {
                match provider {
                    Some(provider) => {
                        if result.provider.is_none() {
                            result.provider = Some(provider);
                            result.provider_id = Some(id);
                        }
                    }
                    None => {
                        if result.isbn.is_none() {
                            result.isbn = Some(id);
                        }
                    }
                }
                index = end + 1;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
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
    let cleaned = extract_bracket_tags(input, &mut result);
    let mut remaining: Vec<String> = Vec::new();
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();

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
#[path = "matcher_tests.rs"]
mod tests;
