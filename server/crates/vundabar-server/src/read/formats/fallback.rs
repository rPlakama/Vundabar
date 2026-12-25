//! Folder- and filename-derived fallbacks for Read ingestion.
//!
//! Luthesca's `expected-metadata.md` §5 defines what a full-featured library
//! must derive when a container declares nothing:
//!
//! * **Series folder** (§5.1): the first directory component under the library
//!   root that is not a generic container layer (`mangas`, `novels`, `books`,
//!   `articles`, ...). Root-level files have no folder series. Nested
//!   subfolders (`novels/<Series>/EPUB/…`) are skipped. Books/articles
//!   libraries never build folder series (the scanner disables the fallback
//!   for `kind = "books"`).
//! * **Folder-name cleaning** (§5.1): strip a release tail (` - [Completo] _
//!   Traduzido por X`), drop `[...]`/`(...)` groups, turn `X_ Y` into `X: Y`,
//!   remaining `_` into `:`, collapse whitespace and trim punctuation.
//! * **Filename order** (§5.2): `Vol.`/`Volume`/`vNN` → volume;
//!   `Chapter`/`Capítulo`/`Ch.`/`Cap.` → chapter; a bare trailing number
//!   (`The Boxer 001`) → chapter; `_N` suffixes are decimal fractions
//!   (`051_1` → 51.1, `Volume 8_5` → 8.5). `[Caps. A-B]` ranges are recorded
//!   as metadata only and never override the volume prefix.
//! * **Fallback title** (§5.3): strip bracket/paren release tags, `_` → space,
//!   collapse whitespace and trim punctuation — but never strip a trailing
//!   volume/number.
//!
//! Everything here is pure and deterministic so it is exhaustively unit-tested
//! without touching a filesystem.

/// Directory names that are generic container layers rather than series
/// folders. A leading run of these is skipped when deriving the series folder.
const CONTAINER_DIRS: &[&str] = &[
    "mangas",
    "manga",
    "comics",
    "comic",
    "novels",
    "novel",
    "books",
    "book",
    "articles",
    "article",
    "library",
    "libraries",
];

/// Whether a path component is a generic container layer (case-insensitive).
#[must_use]
pub fn is_container_dir(name: &str) -> bool {
    let trimmed = name.trim();
    CONTAINER_DIRS
        .iter()
        .any(|container| trimmed.eq_ignore_ascii_case(container))
}

/// Derive the raw series folder component for a file path relative to the
/// library root (`mangas/mangas/Series/vol.cbz` → `Series`,
/// `novels/Series/EPUB/x.epub` → `Series`, `Solo.cbz` → `None`).
#[must_use]
pub fn series_folder_for(relative: &str) -> Option<String> {
    let components: Vec<&str> = relative
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if components.len() < 2 {
        return None;
    }
    let directories = &components[..components.len() - 1];
    let mut index = 0usize;
    while index < directories.len() && is_container_dir(directories[index]) {
        index += 1;
    }
    directories.get(index).map(|name| (*name).to_owned())
}

/// Remove every `[...]` / `(...)` group, including nested groups. An unbalanced
/// opener drops the remainder of the string (tolerates the two malformed
/// `... [Kob_translated.epub` fixture names without panicking).
#[must_use]
pub fn strip_groups(input: &str) -> String {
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
                    // Stray closer: keep as ordinary text.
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

fn collapse_ws(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trim_title_punctuation(input: &str) -> &str {
    input.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | '.' | ',' | '_' | ':' | ';')
    })
}

/// Clean a release-style folder name into a series title (§5.1).
#[must_use]
pub fn clean_folder_series(raw: &str) -> String {
    let without_tail = strip_release_tail(raw);
    let without_groups = strip_groups(without_tail);
    let mut out = String::with_capacity(without_groups.len());
    for ch in without_groups.chars() {
        if ch == '_' {
            // `X_ Y` encodes `X: Y`; other underscores become `:`. The
            // following space (if any) is collapsed by `collapse_ws`.
            out.push(':');
        } else {
            out.push(ch);
        }
    }
    let collapsed = collapse_ws(&out);
    let cleaned = trim_title_punctuation(&collapsed).to_owned();
    if cleaned.is_empty() {
        collapse_ws(raw)
    } else {
        cleaned
    }
}

/// Drop a trailing release/translation tail such as
/// ` - [Completo] _ Traduzido por Tsundoku Traduções`.
fn strip_release_tail(raw: &str) -> &str {
    const TAIL_MARKERS: &[&str] = &[
        "traduzido",
        "traduz",
        "tradução",
        "traducao",
        "completo",
        "scanlation",
        "scanlator",
        "revisado",
        "upload",
    ];
    let lower = raw.to_lowercase();
    let mut cut: Option<usize> = None;
    let mut search_from = 0usize;
    while let Some(found) = lower[search_from..].find(" - ") {
        let index = search_from + found;
        let tail = &lower[index + 3..];
        if TAIL_MARKERS.iter().any(|marker| tail.contains(marker)) {
            cut = Some(index);
        }
        search_from = index + 3;
    }
    match cut {
        Some(index) => &raw[..index],
        None => raw,
    }
}

/// Clean a filename stem into a fallback work title (§5.3).
///
/// `[Group] The Boxer 001 (2020) (Digital) [Caps. 001-010]` →
/// `The Boxer 001`; underscores become spaces; punctuation-only results fall
/// back to `Untitled`.
#[must_use]
pub fn clean_title_from_stem(stem: &str) -> String {
    let without_groups = strip_groups(stem);
    let mut out = String::with_capacity(without_groups.len());
    for ch in without_groups.chars() {
        out.push(if ch == '_' { ' ' } else { ch });
    }
    let collapsed = collapse_ws(&out);
    let cleaned = trim_title_punctuation(&collapsed).to_owned();
    if cleaned.is_empty() {
        "Untitled".to_owned()
    } else {
        cleaned
    }
}

/// Volume/chapter number derived from a filename (§5.2).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilenameOrder {
    /// `Vol.` / `Volume` / `vNN` number.
    pub volume: Option<f64>,
    /// `Chapter` / `Capítulo` / `Ch.` / `Cap.` number, or the bare trailing
    /// number (`The Boxer 001`).
    pub chapter: Option<f64>,
    /// Effective order used for series sorting: volume first, else chapter.
    pub order: Option<f64>,
    /// `"volume"` / `"chapter"` when [`Self::order`] is set.
    pub kind: Option<&'static str>,
    /// `[Caps. A-B]` chapter range (evidence only; never the series order).
    pub chapter_range: Option<(u32, u32)>,
}

/// Fold a filename for ASCII keyword matching: lowercase, strip common Latin
/// diacritics and normalise dashes.
fn fold_order(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mapped = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            '–' | '—' | '−' => '-',
            other => other,
        };
        for lower in mapped.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

const VOLUME_KEYWORDS: &[&str] = &["volume", "vol", "v"];
const CHAPTER_KEYWORDS: &[&str] = &["chapter", "capitulo", "chap", "cap", "ch"];

/// Parse digits (1–4) with an optional `.N` or `_N` decimal suffix at `start`.
/// Returns the value and the index after the number.
fn parse_number_at(chars: &[char], mut index: usize) -> Option<(f64, usize)> {
    while index < chars.len() && matches!(chars[index], '.' | ' ' | '\t' | '-' | '_' | ':') {
        index += 1;
    }
    let digits_start = index;
    while index < chars.len() && chars[index].is_ascii_digit() {
        index += 1;
    }
    let integer: String = chars[digits_start..index].iter().collect();
    if integer.is_empty() {
        return None;
    }
    let mut number = integer;
    if index < chars.len()
        && matches!(chars[index], '.' | '_')
        && index + 1 < chars.len()
        && chars[index + 1].is_ascii_digit()
    {
        let separator = chars[index];
        let mut end = index + 1;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        let fraction: String = chars[index + 1..end].iter().collect();
        // Underscore fractions are the filename convention (`051_1` → 51.1);
        // dot fractions are decimals (`10.5`).
        if separator == '_' {
            if fraction.len() <= 2 {
                number.push('.');
                number.push_str(&fraction);
                index = end;
            }
        } else {
            number.push('.');
            number.push_str(&fraction);
            index = end;
        }
    }
    let value = number.parse::<f64>().ok()?;
    (value.is_finite() && value >= 0.0).then_some((value, index))
}

fn keyword_number(clean: &[char], keywords: &[&str]) -> Option<f64> {
    if clean.is_empty() {
        return None;
    }
    for i in 0..clean.len() {
        if i > 0 && clean[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        for keyword in keywords {
            let chars: Vec<char> = keyword.chars().collect();
            let end = i + chars.len();
            if end > clean.len() {
                continue;
            }
            if clean[i..end] != chars[..] {
                continue;
            }
            // Reject keyword prefixes of longer words (`v` in `volume`, `cap`
            // in `capitulo`) unless a digit/separator follows.
            if end < clean.len() && clean[end].is_ascii_alphabetic() {
                continue;
            }
            if let Some((value, _)) = parse_number_at(clean, end) {
                return Some(value);
            }
        }
    }
    None
}

/// Parse a bare trailing number such as `The Boxer 001`, `The Boxer 051_1`.
fn trailing_number(clean: &str) -> Option<f64> {
    let trimmed = clean.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut end = chars.len();
    while end > 0 && chars[end - 1].is_ascii_digit() {
        end -= 1;
    }
    let trailing_len = chars.len() - end;
    if end == 0 || trailing_len == 0 {
        return None;
    }
    // `_N` fraction (`The Boxer 051_1` → 51.1): integer digits precede `_`.
    if chars[end - 1] == '_' && trailing_len <= 2 {
        let frac_start = end;
        let mut digit_start = end - 1;
        while digit_start > 0 && chars[digit_start - 1].is_ascii_digit() {
            digit_start -= 1;
        }
        let int_len = (end - 1) - digit_start;
        if int_len == 0 || int_len > 4 || digit_start == 0 {
            return None;
        }
        let separator = chars[digit_start - 1];
        if !matches!(separator, ' ' | '_' | '-') {
            return None;
        }
        let prefix: String = chars[..digit_start - 1].iter().collect();
        if prefix.trim().is_empty() {
            return None;
        }
        let integer: String = chars[digit_start..end - 1].iter().collect();
        let frac_digits: String = chars[frac_start..].iter().collect();
        return format!("{integer}.{frac_digits}").parse::<f64>().ok();
    }
    // Plain trailing integer (1–4 digits).
    if trailing_len > 4 {
        return None;
    }
    let separator = chars[end - 1];
    if !matches!(separator, ' ' | '_' | '-') {
        return None;
    }
    let prefix: String = chars[..end - 1].iter().collect();
    if prefix.trim().is_empty() {
        return None;
    }
    let digits: String = chars[end..].iter().collect();
    digits.parse::<f64>().ok()
}

/// Bare numeric stem (`100` → 100.0). Limited to 1–4 digits so a year-like
/// token stays ambiguous and is not treated as a volume.
fn pure_number_stem(clean: &str) -> Option<f64> {
    let trimmed = clean.trim();
    if trimmed.is_empty() || trimmed.len() > 4 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<f64>().ok()
}

/// Parse a `[Caps. A-B]` / `[Caps. A - B]` chapter range (evidence only).
fn caps_range(folded: &str) -> Option<(u32, u32)> {
    let chars: Vec<char> = folded.chars().collect();
    for i in 0..chars.len() {
        if i > 0 && chars[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        let mut index = i;
        if chars[index..].starts_with(&['c', 'a', 'p', 's']) {
            index += 4;
        } else if chars[index..].starts_with(&['c', 'a', 'p']) {
            index += 3;
        } else {
            continue;
        }
        if index < chars.len() && chars[index].is_ascii_alphabetic() {
            continue;
        }
        let (start, after) = parse_number_at(&chars, index)?;
        let mut cursor = after;
        while cursor < chars.len() && chars[cursor].is_whitespace() {
            cursor += 1;
        }
        if cursor >= chars.len() || chars[cursor] != '-' {
            continue;
        }
        let (end, _) = parse_number_at(&chars, cursor + 1)?;
        let start = start as u32;
        let end = end as u32;
        if start <= end && start > 0 {
            return Some((start, end));
        }
    }
    None
}

/// Leading chapter marker used by long-running series: `c001`, `c003.1`,
/// `c017: ...`, `ch012` at the very start of the filename (after a folded
/// prefix, optional `.N`/`_N` decimal). This is a *chapter* order and beats
/// every `Volume`/`Chapter` keyword later in the name: `c003.1: Volume 1
/// Extras` is chapter 3.1 (a bonus following chapter 3), not volume 1.
///
/// Requires `c`/`ch` immediately followed by 1–4 digits and then a
/// non-alphanumeric boundary, so words like `Chapter ...`, `Capítulo ...`,
/// `Ch. 12` (space/dot before digits) and `covid` never match here and fall
/// through to the keyword/trailing parsers unchanged.
fn leading_c_chapter(folded: &str) -> Option<f64> {
    let trimmed = folded.trim_start();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut index = if chars.first() == Some(&'c') {
        if chars.get(1) == Some(&'h') { 2 } else { 1 }
    } else {
        return None;
    };
    let digits_start = index;
    while index < chars.len() && chars[index].is_ascii_digit() {
        index += 1;
    }
    let digit_count = index - digits_start;
    if digit_count == 0 || digit_count > 4 {
        return None;
    }
    if index < chars.len() && chars[index].is_ascii_alphabetic() {
        return None;
    }
    let mut number: String = chars[digits_start..index].iter().collect();
    if index < chars.len()
        && matches!(chars[index], '.' | '_')
        && index + 1 < chars.len()
        && chars[index + 1].is_ascii_digit()
    {
        let mut end = index + 1;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        let fraction: String = chars[index + 1..end].iter().collect();
        if fraction.len() <= 2 {
            number.push('.');
            number.push_str(&fraction);
            index = end;
        }
    }
    if index < chars.len() && chars[index].is_ascii_alphanumeric() {
        return None;
    }
    number
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// Parse filename-derived volume/chapter order (§5.2). First match wins:
/// leading `cNNN[.N]`/`chNNN[.N]` chapter marker, then a volume keyword, then
/// a chapter keyword, then a bare trailing number, then a pure numeric stem.
#[must_use]
pub fn parse_filename_order(stem: &str) -> FilenameOrder {
    let folded = fold_order(stem);
    let clean = strip_groups(&folded);
    let mut result = FilenameOrder {
        volume: None,
        chapter: None,
        order: None,
        kind: None,
        chapter_range: caps_range(&folded),
    };
    // Leading `cNNN[.N]` / `chNNN[.N]` beats any later Volume/Chapter keyword.
    if let Some(chapter) = leading_c_chapter(&folded) {
        result.chapter = Some(chapter);
        result.order = Some(chapter);
        result.kind = Some("chapter");
        return result;
    }
    let volume = keyword_number(&clean.chars().collect::<Vec<_>>(), VOLUME_KEYWORDS);
    let chapter_keyword = keyword_number(&clean.chars().collect::<Vec<_>>(), CHAPTER_KEYWORDS);
    result.volume = volume;
    result.chapter = chapter_keyword;
    if let Some(volume) = volume {
        result.order = Some(volume);
        result.kind = Some("volume");
    } else if let Some(chapter) = chapter_keyword {
        result.order = Some(chapter);
        result.kind = Some("chapter");
    } else if let Some(bare) = trailing_number(&clean) {
        result.chapter = Some(bare);
        result.order = Some(bare);
        result.kind = Some("chapter");
    } else if let Some(number) = pure_number_stem(&clean) {
        // Pure numeric filenames (`1.epub`..`222.epub`) order by their number;
        // the display title still comes from OPF (`Capítulo N`).
        result.chapter = Some(number);
        result.order = Some(number);
        result.kind = Some("chapter");
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn series_folder_skips_container_and_nested_dirs() {
        assert_eq!(
            series_folder_for("mangas/mangas/Golden Kamuy (2014)/Vol. 01.cbz").as_deref(),
            Some("Golden Kamuy (2014)")
        );
        assert_eq!(
            series_folder_for("novels/Overlord/EPUB/Volume 01.epub").as_deref(),
            Some("Overlord")
        );
        assert_eq!(
            series_folder_for("Test Manga/Vol. 1 Ch. 1.cbz").as_deref(),
            Some("Test Manga")
        );
        assert_eq!(series_folder_for("Solo Comic.cbz"), None);
        assert_eq!(
            series_folder_for("books/local/Book.epub").as_deref(),
            Some("local")
        );
        assert_eq!(
            series_folder_for("articles/HQSE/Article.pdf").as_deref(),
            Some("HQSE")
        );
    }

    #[test]
    fn folder_cleaning_matches_expected_examples() {
        assert_eq!(
            clean_folder_series("Blood on the Tracks (2020-2024) (Digital) (LuCaZ)"),
            "Blood on the Tracks"
        );
        assert_eq!(
            clean_folder_series("The Boxer (Digital) (YameteOnii-sama)"),
            "The Boxer"
        );
        assert_eq!(
            clean_folder_series("JoJo no Kimyou na Bouken Part 8_ JoJolion"),
            "JoJo no Kimyou na Bouken Part 8: JoJolion"
        );
        assert_eq!(
            clean_folder_series("Kenki Renka_ Re_Zero kara Hajimeru Isekai Seikatsu † Shinmeitan"),
            "Kenki Renka: Re:Zero kara Hajimeru Isekai Seikatsu † Shinmeitan"
        );
        assert_eq!(
            clean_folder_series(
                "Mushoku Tensei_ Jobless Reincarnation (LN) - [Completo] _ Traduzido por Tsundoku Traduções"
            ),
            "Mushoku Tensei: Jobless Reincarnation"
        );
        assert_eq!(clean_folder_series("Golden Kamuy (2014)"), "Golden Kamuy");
        assert_eq!(clean_folder_series("Aportecaria"), "Aportecaria");
        assert_eq!(clean_folder_series("RE: Zero"), "RE: Zero");
    }

    #[test]
    fn fallback_titles_are_cleaned_without_losing_volume_markers() {
        assert_eq!(
            clean_title_from_stem("Blood on the Tracks v01 (2020) (Digital) (LuCaZ)"),
            "Blood on the Tracks v01"
        );
        assert_eq!(
            clean_title_from_stem("The Boxer 001 (2020) (Digital) (YameteOnii-sama)"),
            "The Boxer 001"
        );
        assert_eq!(
            clean_title_from_stem("The Boxer 051_1 (2021) (Digital) (YameteOnii-sama)"),
            "The Boxer 051 1"
        );
        assert_eq!(
            clean_title_from_stem("Vol. 81 [Caps. 001 - 005]"),
            "Vol. 81"
        );
        assert_eq!(
            clean_title_from_stem("Golden Kamuy - Satoru Noda - Vol. 1"),
            "Golden Kamuy - Satoru Noda - Vol. 1"
        );
        assert_eq!(
            clean_title_from_stem("HighQualitySoftwareEnginnering"),
            "HighQualitySoftwareEnginnering"
        );
        assert_eq!(
            clean_title_from_stem("Sentenced to Be a Hero - Volume 07 [Yen Press][Kob_translated"),
            "Sentenced to Be a Hero - Volume 07"
        );
        assert_eq!(clean_title_from_stem("[]()"), "Untitled");
    }

    #[test]
    fn filename_order_covers_volume_chapter_bare_and_fraction_patterns() {
        let cases: &[(&str, Option<f64>, Option<&'static str>)] = &[
            ("Vinland Saga Vol.01", Some(1.0), Some("volume")),
            ("Trigun Maximum - Volume 01 ", Some(1.0), Some("volume")),
            ("Vol. 21 [Caps. 180-188]", Some(21.0), Some("volume")),
            ("Blood on the Tracks v01 (2020)", Some(1.0), Some("volume")),
            (
                "ReZero - v07 (Web Novel Edition)",
                Some(7.0),
                Some("volume"),
            ),
            ("Volume 8_5", Some(8.5), Some("volume")),
            ("Chapter 001", Some(1.0), Some("chapter")),
            ("Capítulo 76", Some(76.0), Some("chapter")),
            ("unofficial_Ch. 13.5", Some(13.5), Some("chapter")),
            ("Ch. 20.5", Some(20.5), Some("chapter")),
            ("The Boxer 001 (2020) (Digital)", Some(1.0), Some("chapter")),
            (
                "The Boxer 051_1 (2021) (Digital)",
                Some(51.1),
                Some("chapter"),
            ),
            ("The Boxer 122_1 (2022)", Some(122.1), Some("chapter")),
            ("The Boxer 093_4", Some(93.4), Some("chapter")),
            (
                "Golden Kamuy - Satoru Noda - Vol. 1",
                Some(1.0),
                Some("volume"),
            ),
            (
                "Golden Kamuy - Satoru Noda - Vol. 30",
                Some(30.0),
                Some("volume"),
            ),
            ("Re:IF", None, None),
            ("Tsugihagu", None, None),
            ("HighQualitySoftwareEnginnering", None, None),
            ("Vol. 81 [Caps. 001 - 005]", Some(81.0), Some("volume")),
            ("100", Some(100.0), Some("chapter")),
            ("1", Some(1.0), Some("chapter")),
            ("1984", Some(1984.0), Some("chapter")),
            ("Re:IF", None, None),
            // Bugle Call style leading `cNNN[.N]`: chapter order beats any
            // Volume keyword later in the filename.
            ("c003.1: Volume 1 Extras", Some(3.1), Some("chapter")),
            ("c019.1: Vol. 1", Some(19.1), Some("chapter")),
            (
                "c017: Chapter 17 - Volume 6 {f}",
                Some(17.0),
                Some("chapter"),
            ),
            ("c023.1: Vol.7 Extras", Some(23.1), Some("chapter")),
            ("c001: Dreams of Sound", Some(1.0), Some("chapter")),
            ("c046: The Last March", Some(46.0), Some("chapter")),
            ("c004", Some(4.0), Some("chapter")),
            ("c010.1: Volume 2 Extras", Some(10.1), Some("chapter")),
            ("c017.5: Interlude", Some(17.5), Some("chapter")),
            ("ch012: Side Story", Some(12.0), Some("chapter")),
            // Keyword forms with a space/dot before digits still work.
            ("Ch. 20.5", Some(20.5), Some("chapter")),
            ("Chapter 001", Some(1.0), Some("chapter")),
            ("Capítulo 76", Some(76.0), Some("chapter")),
        ];
        for (stem, order, kind) in cases {
            let parsed = parse_filename_order(stem);
            assert_eq!(parsed.order, *order, "order for {stem:?}");
            assert_eq!(parsed.kind, *kind, "kind for {stem:?}");
        }
    }

    #[test]
    fn caps_ranges_are_evidence_only() {
        let parsed = parse_filename_order("Vol. 100 [Caps. 077 - 080]");
        assert_eq!(parsed.order, Some(100.0));
        assert_eq!(parsed.kind, Some("volume"));
        assert_eq!(parsed.chapter_range, Some((77, 80)));
        let parsed = parse_filename_order("Vol. 01 [Caps. 001-010]");
        assert_eq!(parsed.chapter_range, Some((1, 10)));
        assert_eq!(parse_filename_order("Capítulo 10").chapter_range, None);
    }

    #[test]
    fn bugle_call_style_c_prefix_ordering_has_no_inversions() {
        // 88 works: c001..c046 plus one `cNNN.1` bonus/extras after each of
        // c001..c042, some carrying misleading `Volume` text (`c003.1: Volume 1
        // Extras`, `c017: Chapter 17 - Volume 6 {f}`). Every work must order
        // by its leading c-marker; extras follow their chapter; zero inversions.
        let series = "The Bugle Call: Song of War";
        let mut items: Vec<(f64, String)> = Vec::new();
        for n in 1..=46u32 {
            let title = if n == 17 {
                "c017: Chapter 17 - Volume 6 {f}".to_owned()
            } else {
                format!("c{n:03}: Chapter {n}")
            };
            items.push((n as f64, title));
            if n <= 42 {
                let (expected, title) = match n {
                    3 => (3.1, "c003.1: Volume 1 Extras".to_owned()),
                    17 => (17.5, "c017.5: Interlude".to_owned()),
                    19 => (19.1, "c019.1: Vol. 1".to_owned()),
                    23 => (23.1, "c023.1: Vol.7 Extras".to_owned()),
                    _ => (n as f64 + 0.1, format!("c{n:03}.1: Volume {n} Extras")),
                };
                items.push((expected, title));
            }
        }
        assert_eq!(items.len(), 88);
        // The parsed order agrees with the intended numeric order for every
        // synthetic Bugle Call-style filename.
        for (expected, title) in &items {
            let parsed = parse_filename_order(title);
            assert_eq!(parsed.order, Some(*expected), "{title}");
            assert_eq!(parsed.kind, Some("chapter"), "{title}");
            assert_eq!(parsed.volume, None, "{title} volume must not leak");
        }
        // Sorting the full 88-work set by the scanner's `sort_title` key is
        // strictly monotonic in the intended order: zero inversions.
        let mut sorted: Vec<(String, f64)> = items
            .iter()
            .map(|(expected, title)| {
                let key =
                    crate::read::series_order::work_sort_key(Some(series), Some(*expected), title);
                (key, *expected)
            })
            .collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        for pair in sorted.windows(2) {
            assert!(
                pair[0].1 < pair[1].1,
                "inversion between {} and {}",
                pair[0].1,
                pair[1].1
            );
        }
        // Extras sit immediately after their chapter (c003, c003.1, c004).
        let keys: Vec<String> = [
            "c003: March",
            "c003.1: Volume 1 Extras",
            "c004: First Campaign",
        ]
        .iter()
        .map(|title| {
            let order = parse_filename_order(title).order.unwrap();
            crate::read::series_order::work_sort_key(Some(series), Some(order), title)
        })
        .collect();
        assert!(keys[0] < keys[1] && keys[1] < keys[2], "{keys:?}");
        // A non-c word that merely starts with `c` is not a leading marker.
        assert_eq!(leading_c_chapter("capitulo 5"), None);
        assert_eq!(leading_c_chapter("chapter 5"), None);
        assert_eq!(leading_c_chapter("covid 5"), None);
        assert_eq!(leading_c_chapter("ch. 5"), None);
    }

    #[test]
    fn years_in_parens_do_not_become_bare_orders() {
        let parsed = parse_filename_order("Some Novel (2020)");
        assert_eq!(parsed.order, None);
        assert_eq!(parsed.kind, None);
    }
}
