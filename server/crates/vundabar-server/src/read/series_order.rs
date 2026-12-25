//! Deterministic natural ordering for Read series, volumes, chapters and extras.
//!
//! Read libraries mix many naming conventions (`Vol. 2 Ch. 10.5.cbz`,
//! `Ch. 1.5`, `Chapter 03`, `Test Manga Vol. 10`). This module provides one
//! ordering model shared by the scanner (`read_works.sort_title`,
//! `read_series.sort_title`), the catalog/neighbors API and the tests:
//!
//! * [`natural_key`] produces a lowercase string that sorts lexicographically
//!   (SQLite `BINARY`) in natural order: digit runs are zero-padded and decimals
//!   compare numerically, punctuation is treated loosely, and numbers sort
//!   before words. It is safe to store in `sort_title` columns.
//! * [`natural_cmp`] compares two strings with the same semantics in memory.
//! * [`parse_volume`] / [`parse_chapter`] extract numeric volume/chapter
//!   markers (`Vol. 2`, `Volume 03`, `v2`, `Ch. 10.5`, `Chapter 12`).
//! * [`OrderParts`] / [`order_parts`] break a title into series prefix, volume,
//!   chapter and extra flag; [`work_order_key`] turns those into one sortable
//!   key for series work lists and multi-volume neighbors.
//!
//! Comparisons are case-insensitive and leading-zero-insensitive: `Ch. 2`,
//! `ch. 02` and `Ch. 2` compare equal, matching [`natural_key`] (which gives
//! them the same key). Equal natural values are ordered by the callers' stable
//! tie-breaker (row id / title), keeping scanner and catalog ordering
//! deterministic.

use std::cmp::Ordering;

/// Parsed ordering components for a work title or filename stem.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderParts {
    /// Series prefix before the first volume/chapter marker (`"Test Manga"` for
    /// `"Test Manga Vol. 2 Ch. 10.5"`). Empty when the title begins with a
    /// marker; the whole title when no marker is present.
    pub series_title: String,
    /// Parsed volume number, e.g. `2.0` for `Vol. 2` or `v2`.
    pub volume: Option<f64>,
    /// Parsed chapter number, e.g. `10.5` for `Ch. 10.5`.
    pub chapter: Option<f64>,
    /// Whether the title names an extra / bonus / omake / side story.
    pub extra: bool,
}

/// A token produced by the natural-order tokenizer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// Numeric run: significant integer digits (leading zeros stripped) and
    /// fractional digits (trailing zeros stripped); both may be empty.
    Num { int: String, frac: String },
    /// Lowercased alphanumeric text run.
    Text(String),
}

fn trim_leading_zeros(digits: &str) -> String {
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn trim_trailing_zeros(digits: &str) -> String {
    digits.trim_end_matches('0').to_owned()
}

/// Tokenize into numeric and text runs; punctuation and whitespace are loose
/// separators. A `.` between two digit runs is a decimal point; all other
/// punctuation is ignored.
fn tokenize(input: &str) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let int: String = chars[start..i].iter().collect();
            let mut frac = String::new();
            if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                i += 1;
                let fstart = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                let digits: String = chars[fstart..i].iter().collect();
                frac = trim_trailing_zeros(&digits);
            }
            tokens.push(Token::Num {
                int: trim_leading_zeros(&int),
                frac,
            });
        } else if c.is_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].is_alphanumeric() && !chars[i].is_ascii_digit() {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect::<String>().to_lowercase();
            tokens.push(Token::Text(text));
        } else {
            i += 1;
        }
    }
    tokens
}

/// Encoded key for one numeric token. `!` (0x21) sorts before ASCII letters
/// and after the space token separator, and the two-digit digit-count prefix
/// makes shorter integers sort first (`2` < `10`).
fn num_token_key(int: &str, frac: &str) -> String {
    let mut out = String::with_capacity(int.len() + frac.len() + 6);
    out.push('!');
    let len = int.len().min(99);
    out.push(char::from_digit((len / 10) as u32, 10).unwrap_or('0'));
    out.push(char::from_digit((len % 10) as u32, 10).unwrap_or('0'));
    out.push_str(int);
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    out
}

/// Natural sort key: a lowercase string that sorts lexicographically in natural
/// order (`"Vol. 2"` < `"Vol. 10"`, `"Ch. 10"` < `"Ch. 10.5"` < `"Ch. 11"`).
///
/// Leading zeros are ignored for ordering (`"Ch. 007"` and `"Ch. 7"` produce
/// the same key), punctuation collapses to token boundaries and case is
/// folded. Suitable for `read_works.sort_title` / `read_series.sort_title`.
#[must_use]
pub fn natural_key(input: &str) -> String {
    let tokens = tokenize(input);
    let mut out = String::new();
    for (index, token) in tokens.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        match token {
            Token::Num { int, frac } => out.push_str(&num_token_key(int, frac)),
            Token::Text(text) => out.push_str(text),
        }
    }
    out
}

fn compare_token(a: &Token, b: &Token) -> Ordering {
    match (a, b) {
        (
            Token::Num {
                int: a_int,
                frac: a_frac,
            },
            Token::Num {
                int: b_int,
                frac: b_frac,
            },
        ) => {
            // Longer significant integer => larger number; then lexicographic.
            a_int
                .len()
                .cmp(&b_int.len())
                .then_with(|| a_int.cmp(b_int))
                // An absent fraction is zero; any non-empty fraction (trailing
                // zeros stripped) is greater than zero and compares digit-wise.
                .then_with(|| b_frac.is_empty().cmp(&a_frac.is_empty()))
                .then_with(|| a_frac.cmp(b_frac))
        }
        (Token::Text(a), Token::Text(b)) => a.cmp(b),
        (Token::Num { .. }, Token::Text(_)) => Ordering::Less,
        (Token::Text(_), Token::Num { .. }) => Ordering::Greater,
    }
}

/// Natural comparison with the same semantics as [`natural_key`]: numeric runs
/// compare numerically (including decimals), text compares case-insensitively,
/// punctuation is loose, and pure case differences compare equal.
#[must_use]
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let left = tokenize(a);
    let right = tokenize(b);
    for (l, r) in left.iter().zip(right.iter()) {
        let ord = compare_token(l, r);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    left.len().cmp(&right.len())
}

/// Match one of `keywords` (lowercase ASCII) at `chars[i]`, requiring a word
/// boundary before and a non-alphanumeric-or-digit boundary after. Returns the
/// index just past the keyword.
fn match_keyword(chars: &[char], i: usize, keywords: &[&str]) -> Option<usize> {
    if i > 0 && chars[i - 1].is_alphanumeric() {
        return None;
    }
    'outer: for keyword in keywords {
        let end = i + keyword.len();
        if end > chars.len() {
            continue;
        }
        for (offset, expected) in keyword.bytes().enumerate() {
            let got = chars[i + offset];
            if !got.is_ascii() || got.to_ascii_lowercase() as u8 != expected {
                continue 'outer;
            }
        }
        if end < chars.len() {
            let after = chars[end];
            if after.is_alphanumeric() && !after.is_ascii_digit() {
                continue;
            }
        }
        return Some(end);
    }
    None
}

/// Parse a number after a keyword: skip loose separators, then digits with an
/// optional decimal fraction (`10.5`). Returns the value and the index after
/// the number.
fn parse_number_at(chars: &[char], mut i: usize) -> Option<(f64, usize)> {
    while i < chars.len() && !chars[i].is_alphanumeric() {
        i += 1;
    }
    let start = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let mut number: String = chars[start..i].iter().collect();
    if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
        i += 1;
        let frac_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        number.push('.');
        number.extend(chars[frac_start..i].iter());
    }
    let value = number.parse::<f64>().ok()?;
    if value.is_finite() {
        Some((value, i))
    } else {
        None
    }
}

const VOLUME_KEYWORDS: &[&str] = &["volume", "vol", "v"];
const CHAPTER_KEYWORDS: &[&str] = &["chapter", "chap", "ch"];

fn find_marker(chars: &[char], keywords: &[&str]) -> Option<(usize, f64, usize)> {
    for i in 0..chars.len() {
        if let Some(end) = match_keyword(chars, i, keywords)
            && let Some((value, after)) = parse_number_at(chars, end)
        {
            return Some((i, value, after));
        }
    }
    None
}

/// Parse a volume number from a title or filename stem.
///
/// Recognises `Vol. 2`, `Vol 2`, `Volume 03`, `v2`, `v. 2` and decimals, and
/// returns the first volume marker found. `None` when the text carries no
/// volume marker.
#[must_use]
pub fn parse_volume(input: &str) -> Option<f64> {
    let chars: Vec<char> = input.chars().collect();
    find_marker(&chars, VOLUME_KEYWORDS).map(|(_, value, _)| value)
}

/// Parse a chapter number from a title or filename stem.
///
/// Recognises `Ch. 10.5`, `Ch 10`, `Chapter 12`, `chap. 3`, `ch1` and decimals
/// (`Ch. 1.5`). `None` when the text carries no chapter marker.
#[must_use]
pub fn parse_chapter(input: &str) -> Option<f64> {
    let chars: Vec<char> = input.chars().collect();
    find_marker(&chars, CHAPTER_KEYWORDS).map(|(_, value, _)| value)
}

/// Whether the title names an extra/bonus/omake/side story.
fn detect_extra(input: &str) -> bool {
    const EXTRA_WORDS: &[&str] = &[
        "extra",
        "extras",
        "omake",
        "bonus",
        "special",
        "specials",
        "afterword",
        "interlude",
        "gaiden",
        "oneshot",
        "oneshots",
    ];
    let lower = input.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().any(|word| EXTRA_WORDS.contains(word))
        || words
            .windows(2)
            .any(|pair| pair[0] == "side" && pair[1] == "story")
}

/// Earliest start index of a volume or chapter marker that parses as a number.
fn first_marker_position(chars: &[char]) -> Option<usize> {
    let mut earliest: Option<usize> = None;
    for keywords in [VOLUME_KEYWORDS, CHAPTER_KEYWORDS] {
        if let Some((position, _, _)) = find_marker(chars, keywords) {
            earliest = Some(match earliest {
                Some(current) => current.min(position),
                None => position,
            });
        }
    }
    earliest
}

fn trim_series_prefix(raw: &str) -> String {
    raw.trim_matches(|c: char| !c.is_alphanumeric())
        .trim()
        .to_owned()
}

/// Break a title/filename stem into series prefix, volume, chapter and extra
/// flag.
#[must_use]
pub fn order_parts(input: &str) -> OrderParts {
    let chars: Vec<char> = input.chars().collect();
    let series_title = match first_marker_position(&chars) {
        Some(position) => {
            let prefix: String = chars[..position].iter().collect();
            trim_series_prefix(&prefix)
        }
        None => trim_series_prefix(input),
    };
    OrderParts {
        series_title,
        volume: parse_volume(input),
        chapter: parse_chapter(input),
        extra: detect_extra(input),
    }
}

/// Fixed-width numeric component for [`work_order_key`] so keys sort
/// lexicographically; `None`/invalid values collapse to `0`.
fn numeric_order_component(value: Option<f64>) -> String {
    let value = match value {
        Some(v) if v.is_finite() && v > 0.0 => v.min(999_999_999.0),
        _ => 0.0,
    };
    format!("{value:014.4}")
}

/// Sortable key for a work inside a series: extras last, then volume, then
/// chapter, then the natural title key. Deterministic and lexicographic.
#[must_use]
pub fn work_order_key(
    title: &str,
    volume: Option<f64>,
    chapter: Option<f64>,
    extra: bool,
) -> String {
    let extra_flag = if extra { '1' } else { '0' };
    format!(
        "{extra_flag}|{}|{}|{}",
        numeric_order_component(volume),
        numeric_order_component(chapter),
        natural_key(title)
    )
}

/// Convenience: parse volume/chapter/extra from `title` and build the
/// [`work_order_key`].
#[must_use]
pub fn title_order_key(title: &str) -> String {
    let parts = order_parts(title);
    work_order_key(title, parts.volume, parts.chapter, parts.extra)
}

/// Fixed-width lexicographic component for a numeric series order
/// (`1.0` → `!00000000010000`, `10.5` → `!00000000105000`), so `Vol. 2` sorts
/// before `Vol. 10` and decimals compare numerically. The leading `!` keeps
/// ordered works ahead of unordered titles within the same series.
#[must_use]
pub fn order_sort_component(order: f64) -> String {
    let value = if order.is_finite() && order >= 0.0 {
        order.min(9_999_999.999_9)
    } else {
        0.0
    };
    let scaled = (value * 10_000.0).round() as u64;
    format!("!{scaled:016}")
}

/// Sortable key for a scanned work (`read_works.sort_title`):
///
/// * standalone work (no series): natural key of its title;
/// * series work with a volume/chapter order: series natural key, then the
///   numeric order, so `Vol. 2` sorts before `Vol. 10` regardless of the
///   title format;
/// * series work without an order: series natural key, then `~` (after all
///   ordered volumes) and the natural title key.
///
/// Series keys share the series natural key as prefix, so a library title
/// sort keeps every series contiguous and orders its volumes/chapters
/// naturally.
#[must_use]
pub fn work_sort_key(series: Option<&str>, order: Option<f64>, title: &str) -> String {
    match (
        series.map(str::trim).filter(|value| !value.is_empty()),
        order,
    ) {
        (Some(series), Some(order)) => {
            format!("{}|{}", natural_key(series), order_sort_component(order))
        }
        (Some(series), None) => format!("{}|~{}", natural_key(series), natural_key(title)),
        (None, _) => natural_key(title),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    fn sorted(mut items: Vec<&str>) -> Vec<&str> {
        items.sort_by(|a, b| natural_cmp(a, b));
        items
    }

    #[test]
    fn work_sort_key_groups_series_and_orders_numerically() {
        let v1 = work_sort_key(Some("Test Manga"), Some(1.0), "Vol. 1 Ch. 1");
        let v2 = work_sort_key(Some("Test Manga"), Some(2.0), "Vol. 2 Ch. 10.5");
        let v10 = work_sort_key(Some("Test Manga"), Some(10.0), "Vol. 10");
        assert!(
            v1 < v2 && v2 < v10,
            "ordered volumes sort numerically: {v1} {v2} {v10}"
        );
        // Decimal order (8.5 after 8, before 9).
        let d8 = work_sort_key(Some("S"), Some(8.0), "Vol. 8");
        let d85 = work_sort_key(Some("S"), Some(8.5), "Vol. 8.5");
        let d9 = work_sort_key(Some("S"), Some(9.0), "Vol. 9");
        assert!(d8 < d85 && d85 < d9, "decimal order: {d8} {d85} {d9}");
        // Unordered series works sort after ordered ones, then naturally.
        let ordered = work_sort_key(Some("S"), Some(100.0), "Late");
        let unordered = work_sort_key(Some("S"), None, "Bonus");
        assert!(ordered < unordered);
        // Standalone works use their natural title key.
        assert_eq!(
            work_sort_key(None, Some(5.0), "Solo Comic"),
            natural_key("Solo Comic")
        );
    }

    #[test]
    fn numeric_runs_compare_naturally() {
        assert_eq!(natural_cmp("Vol. 2", "Vol. 10"), Ordering::Less);
        assert_eq!(natural_cmp("Vol. 10", "Vol. 2"), Ordering::Greater);
        assert_eq!(natural_cmp("Vol. 2", "Vol. 2"), Ordering::Equal);
        assert_eq!(natural_cmp("Ch. 2", "Ch. 10"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 9", "Ch. 10"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 99", "Ch. 100"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 2", "Ch. 02"), Ordering::Equal);
        assert_eq!(natural_cmp("Ch. 007", "Ch. 7"), Ordering::Equal);
    }

    #[test]
    fn decimal_chapters_sort_between_integers() {
        assert_eq!(natural_cmp("Ch. 10", "Ch. 10.5"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 10.5", "Ch. 11"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 10.5", "Ch. 10.6"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 10.5", "Ch. 10.50"), Ordering::Equal);
        assert_eq!(natural_cmp("Ch. 1.5", "Ch. 2"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 1.5", "Ch. 10"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 1.05", "Ch. 1.5"), Ordering::Less);
        assert_eq!(natural_cmp("Ch. 1", "Ch. 1.0"), Ordering::Equal);
        let ordered = sorted(vec![
            "Vol. 2 Ch. 10.5",
            "Vol. 1 Ch. 2",
            "Vol. 1 Ch. 1.5",
            "Vol. 1 Ch. 1",
            "Vol. 10 Ch. 1",
            "Vol. 2 Ch. 10",
        ]);
        assert_eq!(
            ordered,
            vec![
                "Vol. 1 Ch. 1",
                "Vol. 1 Ch. 1.5",
                "Vol. 1 Ch. 2",
                "Vol. 2 Ch. 10",
                "Vol. 2 Ch. 10.5",
                "Vol. 10 Ch. 1",
            ]
        );
    }

    #[test]
    fn case_and_punctuation_are_loose() {
        assert_eq!(natural_cmp("Ch. 1", "ch. 1"), Ordering::Equal);
        assert_eq!(natural_cmp("Ch. 1", "CH 1"), Ordering::Equal);
        assert_eq!(natural_cmp("Vol. 1", "Vol 1"), Ordering::Equal);
        assert_eq!(natural_cmp("Vol. 1", "Vol1"), Ordering::Equal);
        assert_eq!(natural_cmp("Vol_2", "Vol. 2"), Ordering::Equal);
        assert_eq!(natural_cmp("Ch. 01", "Ch. 1"), Ordering::Equal);
        assert_eq!(natural_cmp("Ch. 007", "Ch. 7"), Ordering::Equal);
        assert_eq!(natural_cmp("2 Fast", "Fast"), Ordering::Less);
        assert_eq!(natural_cmp("", "anything"), Ordering::Less);
    }

    #[test]
    fn natural_key_sorts_lexicographically_like_natural_cmp() {
        let items = vec![
            "Vol. 2 Ch. 10.5",
            "Vol. 1 Ch. 2",
            "Vol. 1 Ch. 1.5",
            "Vol. 1 Ch. 1",
            "Vol. 10 Ch. 1",
            "Vol. 2 Ch. 10",
            "Vol. 2 Ch. 9",
            "Ch. 10.5",
            "Ch. 10",
            "Ch. 11",
            "Ch. 1.5",
            "Ch. 1",
        ];
        let mut by_key: Vec<&str> = items.clone();
        by_key.sort_by_key(|item| natural_key(item));
        let mut by_cmp = items;
        by_cmp.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(by_key, by_cmp);
        assert!(natural_key("Vol. 2") < natural_key("Vol. 10"));
        assert!(natural_key("Ch. 10") < natural_key("Ch. 10.5"));
        assert!(natural_key("Ch. 10.5") < natural_key("Ch. 11"));
        assert_eq!(natural_key("Ch. 007"), natural_key("Ch. 7"));
        assert_eq!(natural_key("Ch. 01"), natural_key("Ch. 1"));
        assert_eq!(natural_key("Ch. 1"), "ch !011");
        assert_eq!(natural_key("Vol. 2 Ch. 10.5"), "vol !012 ch !0210.5");
    }

    #[test]
    fn parse_volume_handles_common_forms() {
        assert_eq!(parse_volume("Vol. 2 Ch. 10.5"), Some(2.0));
        assert_eq!(parse_volume("Test Manga Vol. 10"), Some(10.0));
        assert_eq!(parse_volume("Volume 03"), Some(3.0));
        assert_eq!(parse_volume("v2"), Some(2.0));
        assert_eq!(parse_volume("v. 2"), Some(2.0));
        assert_eq!(parse_volume("Vol 4.5"), Some(4.5));
        assert_eq!(parse_volume("Solo Comic"), None);
        assert_eq!(parse_volume("Volume"), None);
        assert_eq!(parse_volume("Volcano 2"), None);
    }

    #[test]
    fn parse_chapter_handles_common_forms() {
        assert_eq!(parse_chapter("Vol. 2 Ch. 10.5"), Some(10.5));
        assert_eq!(parse_chapter("Vol. 1 Ch. 1"), Some(1.0));
        assert_eq!(parse_chapter("Ch. 1.5"), Some(1.5));
        assert_eq!(parse_chapter("Chapter 12"), Some(12.0));
        assert_eq!(parse_chapter("Chap. 3"), Some(3.0));
        assert_eq!(parse_chapter("ch10"), Some(10.0));
        assert_eq!(parse_chapter("Ch. 01"), Some(1.0));
        assert_eq!(parse_chapter("Annotated Tale"), None);
        assert_eq!(parse_chapter("Chart 2"), None);
        assert_eq!(parse_chapter("Ch."), None);
    }

    #[test]
    fn order_parts_extracts_series_volume_chapter_and_extras() {
        let parts = order_parts("Test Manga Vol. 2 Ch. 10.5");
        assert_eq!(parts.series_title, "Test Manga");
        assert_eq!(parts.volume, Some(2.0));
        assert_eq!(parts.chapter, Some(10.5));
        assert!(!parts.extra);

        let parts = order_parts("Vol. 1 Ch. 2");
        assert_eq!(parts.series_title, "");
        assert_eq!(parts.volume, Some(1.0));
        assert_eq!(parts.chapter, Some(2.0));

        let parts = order_parts("Vol. 1 Omake");
        assert_eq!(parts.series_title, "");
        assert_eq!(parts.volume, Some(1.0));
        assert_eq!(parts.chapter, None);
        assert!(parts.extra);

        let parts = order_parts("Test Manga - Side Story");
        assert_eq!(parts.series_title, "Test Manga - Side Story");
        assert_eq!(parts.volume, None);
        assert_eq!(parts.chapter, None);
        assert!(parts.extra);

        let parts = order_parts("Solo Comic");
        assert_eq!(parts.series_title, "Solo Comic");
        assert_eq!(parts.volume, None);
        assert_eq!(parts.chapter, None);
        assert!(!parts.extra);
    }

    #[test]
    fn work_order_key_orders_volumes_then_chapters_then_extras() {
        let mut keys = [
            ("Vol. 2 Ch. 10.5", title_order_key("Vol. 2 Ch. 10.5")),
            ("Vol. 1 Ch. 2", title_order_key("Vol. 1 Ch. 2")),
            ("Vol. 1 Ch. 1.5", title_order_key("Vol. 1 Ch. 1.5")),
            ("Vol. 1 Ch. 1", title_order_key("Vol. 1 Ch. 1")),
            ("Vol. 1 Extra", title_order_key("Vol. 1 Extra")),
            ("Vol. 2 Ch. 1", title_order_key("Vol. 2 Ch. 1")),
            ("Vol. 10 Ch. 1", title_order_key("Vol. 10 Ch. 1")),
        ];
        keys.sort_by(|a, b| a.1.cmp(&b.1));
        let ordered: Vec<&str> = keys.iter().map(|(title, _)| *title).collect();
        assert_eq!(
            ordered,
            vec![
                "Vol. 1 Ch. 1",
                "Vol. 1 Ch. 1.5",
                "Vol. 1 Ch. 2",
                "Vol. 2 Ch. 1",
                "Vol. 2 Ch. 10.5",
                "Vol. 10 Ch. 1",
                "Vol. 1 Extra",
            ]
        );
        // Explicit volume/chapter values beat title-derived ones.
        let explicit = work_order_key("Volume Two", Some(2.0), Some(1.0), false);
        let derived = title_order_key("Vol. 1 Ch. 9");
        assert!(derived < explicit);
        // None volume/chapter behave like zero.
        assert_eq!(
            work_order_key("Preface", None, None, false)
                .split('|')
                .nth(1),
            Some("000000000.0000")
        );
        assert!(
            work_order_key("Preface", None, None, false)
                < work_order_key("Vol. 1 Ch. 1", Some(1.0), Some(1.0), false)
        );
    }

    #[test]
    fn deterministic_total_order_is_antisymmetric_and_transitive() {
        let items = [
            "Vol. 1 Ch. 1",
            "Vol. 1 Ch. 1.5",
            "Vol. 1 Ch. 2",
            "vol. 1 ch. 2",
            "Vol. 2 Ch. 10.5",
            "Vol. 10",
            "Ch. 01",
            "Ch. 1",
            "Extra",
            "",
            "Test Manga",
        ];
        for a in items {
            assert_eq!(natural_cmp(a, a), Ordering::Equal);
            for b in items {
                assert_eq!(
                    natural_cmp(a, b),
                    natural_cmp(b, a).reverse(),
                    "antisymmetry for {a:?} vs {b:?}"
                );
                for c in items {
                    if natural_cmp(a, b) == Ordering::Less && natural_cmp(b, c) == Ordering::Less {
                        assert_eq!(
                            natural_cmp(a, c),
                            Ordering::Less,
                            "transitivity for {a:?} < {b:?} < {c:?}"
                        );
                    }
                }
            }
        }
    }
}
