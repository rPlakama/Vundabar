//! Filename-fragment cleaning: tokenisation, release-tag stripping, year /
//! release-group / label extraction, and title reconstruction.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanText {
    pub title: String,
    pub year: Option<i32>,
    /// First resolution token (`1080p`, `2160p`, `720p`, ...).
    pub label: Option<String>,
    pub release_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RawToken {
    text: String,
    bracketed: bool,
    paren: bool,
}

fn flush_token(current: &mut String, tokens: &mut Vec<RawToken>) {
    if !current.is_empty() {
        tokens.push(RawToken {
            text: std::mem::take(current),
            bracketed: false,
            paren: false,
        });
    }
}

fn split_tokens(input: &str) -> Vec<RawToken> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '.' | '_' | ' ' | '\t' | '\u{00a0}' | '\u{3000}' | '|' => {
                flush_token(&mut current, &mut tokens);
            }
            '[' | '\u{3010}' => {
                flush_token(&mut current, &mut tokens);
                let mut inner = String::new();
                for c in chars.by_ref() {
                    if c == ']' || c == '\u{3011}' {
                        break;
                    }
                    inner.push(c);
                }
                tokens.push(RawToken {
                    text: inner,
                    bracketed: true,
                    paren: false,
                });
            }
            '(' | '\u{ff08}' => {
                flush_token(&mut current, &mut tokens);
                let mut inner = String::new();
                for c in chars.by_ref() {
                    if c == ')' || c == '\u{ff09}' {
                        break;
                    }
                    inner.push(c);
                }
                tokens.push(RawToken {
                    text: inner,
                    bracketed: false,
                    paren: true,
                });
            }
            ')' | ']' | '\u{ff09}' | '\u{3011}' => {
                flush_token(&mut current, &mut tokens);
            }
            _ => current.push(ch),
        }
    }
    flush_token(&mut current, &mut tokens);
    for token in &mut tokens {
        token.text = token.text.trim().to_owned();
    }
    tokens.retain(|t| !t.text.is_empty() && !(t.text.as_str() == "-" && !t.bracketed && !t.paren));
    tokens
}

/// Clean a filename fragment into a title + release metadata.
///
/// Bracketed groups (`[Group]`, `[ABCD1234]`) and parenthesised years
/// (`(2020)`) are metadata. Bare tokens from the first release tag onward
/// (`1080p`, `REPACK`, `WEB-DL`, `x265`, `AAC`, `2.0`, `-GROUP`) are metadata
/// as well.
#[must_use]
pub fn clean_title_text(input: &str) -> CleanText {
    let mut out = CleanText::default();
    let mut title_parts: Vec<String> = Vec::new();
    let mut stopped = false;
    let tokens = split_tokens(input);
    let count = tokens.len();
    for (index, token) in tokens.iter().enumerate() {
        let is_last = index + 1 == count;
        let next_is_tag = tokens.get(index + 1).is_some_and(|next| {
            !next.bracketed && !next.paren && is_release_tag(&next.text.to_ascii_lowercase())
        });
        if token.bracketed {
            if let Some(year) = parse_bare_year(&token.text, true) {
                out.year.get_or_insert(year);
                continue;
            }
            if is_resolution(&token.text) {
                out.label
                    .get_or_insert_with(|| token.text.to_ascii_lowercase());
                continue;
            }
            if is_release_tag(&token.text.to_ascii_lowercase()) {
                continue;
            }
            if out.release_group.is_none() && is_group_name(&token.text) {
                out.release_group = Some(token.text.clone());
            }
            continue;
        }
        if token.paren {
            let inner = token.text.trim();
            if let Some(year) = parse_bare_year(inner, true) {
                out.year.get_or_insert(year);
                continue;
            }
            if is_resolution(inner) {
                out.label.get_or_insert_with(|| inner.to_ascii_lowercase());
                continue;
            }
            if is_release_tag(&inner.to_ascii_lowercase()) {
                continue;
            }
            if !stopped {
                title_parts.push(inner.to_owned());
            }
            continue;
        }
        let raw = token
            .text
            .trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '!'));
        if raw.is_empty() {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        // `WEB-DL`, `Blu-Ray`, `DTS-HD`, `x264-GROUP`, `DUAL-Kallango`, ...:
        // the head decides whether this is a release token.
        if let Some((head, tail)) = lower.rsplit_once('-')
            && (is_release_tag(head)
                || matches!(
                    head,
                    "dual" | "multi" | "sub" | "subs" | "dub" | "dubs" | "web"
                ))
        {
            stopped = true;
            if out.label.is_none() && is_resolution(head) {
                out.label = Some(head.to_owned());
            }
            if out.release_group.is_none()
                && is_group_tail(tail)
                && is_group_name(tail)
                && let Some(group) = raw.get(raw.len() - tail.len()..)
            {
                out.release_group = Some(group.to_owned());
            }
            continue;
        }
        if raw.starts_with('-') && raw.len() > 1 {
            stopped = true;
            let group = raw.trim_start_matches('-');
            if out.release_group.is_none() && is_group_name(group) {
                out.release_group = Some(group.to_owned());
            }
            continue;
        }
        if (!title_parts.is_empty() || is_last || next_is_tag)
            && let Some(year) = parse_bare_year(raw, false)
        {
            out.year.get_or_insert(year);
            continue;
        }
        if !stopped {
            if is_resolution(&lower) {
                stopped = true;
                out.label.get_or_insert(lower);
                continue;
            }
            if is_release_tag(&lower) {
                stopped = true;
                if out.label.is_none() && is_resolution(&lower) {
                    out.label = Some(lower);
                }
                continue;
            }
            title_parts.push(raw.to_owned());
        } else if out.label.is_none() && is_resolution(&lower) {
            out.label = Some(lower);
        } else if out.release_group.is_none() && lower.starts_with('-') && lower.len() > 1 {
            let group = raw.trim_start_matches('-');
            if is_group_name(group) {
                out.release_group = Some(group.to_owned());
            }
        }
    }
    out.title = title_parts
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    out
}

fn parse_bare_year(raw: &str, parenthesised: bool) -> Option<i32> {
    let raw = raw.trim();
    if raw.len() != 4 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: i32 = raw.parse().ok()?;
    let range = if parenthesised {
        1880..=2100
    } else {
        1900..=2035
    };
    range.contains(&value).then_some(value)
}

/// Hyphenated release tokens whose tail is a container/format marker
/// (`WEB-DL`, `Blu-Ray`, `DTS-HD`, `AAC-LC`), not a release group.
fn is_group_tail(tail: &str) -> bool {
    let tail = tail.trim();
    if tail.len() < 3 {
        return false;
    }
    !matches!(
        tail.to_ascii_lowercase().as_str(),
        "dl" | "ray"
            | "hd"
            | "lc"
            | "hevc"
            | "avc"
            | "audio"
            | "subs"
            | "sub"
            | "dub"
            | "dubs"
            | "dual"
            | "multi"
            | "hdr"
            | "plus"
            | "bit"
            | "ch"
            | "x"
            | "ma"
            | "v2"
            | "v3"
    )
}

fn is_group_name(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return false;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    // 8/16-char hex release hashes (`[ABCD1234]`) are not group names.
    if matches!(trimmed.len(), 8 | 16) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    true
}

fn is_resolution(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "4k" | "8k" | "uhd" | "fhd" | "hd" | "sd") {
        return true;
    }
    let bytes = lower.as_bytes();
    if !(4..=5).contains(&bytes.len()) {
        return false;
    }
    if !matches!(bytes[bytes.len() - 1], b'p' | b'i') {
        return false;
    }
    bytes[..bytes.len() - 1].iter().all(|b| b.is_ascii_digit())
}

fn is_release_tag(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if is_resolution(&lower) {
        return true;
    }
    let bytes = lower.as_bytes();
    // Audio channel layouts: 2.0, 5.1, 7.1, 5.1.2.
    if bytes.len() == 3
        && bytes[1] == b'.'
        && bytes[0].is_ascii_digit()
        && bytes[2].is_ascii_digit()
    {
        return true;
    }
    if bytes.len() == 5
        && bytes[1] == b'.'
        && bytes[3] == b'.'
        && bytes[0].is_ascii_digit()
        && bytes[2].is_ascii_digit()
        && bytes[4].is_ascii_digit()
    {
        return true;
    }
    let suffix_allowed = |rest: &str| {
        rest.is_empty()
            || rest
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
    };
    for prefix in [
        "x26", "h26", "xvid", "divx", "hevc", "avc", "av1", "vp9", "vp8", "mpeg2", "mpeg4",
        "hi10p", "ma10p",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && suffix_allowed(rest)
        {
            return true;
        }
    }
    for prefix in [
        "aac", "ac3", "eac3", "dts", "ddp", "dd", "truehd", "atmos", "flac", "mp3", "opus", "lpcm",
        "pcm", "heaac", "dtshd", "dtsx",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && suffix_allowed(rest)
        {
            return true;
        }
    }
    if let Some((head, _tail)) = lower.split_once('-')
        && matches!(
            head,
            "web"
                | "blu"
                | "dts"
                | "ddp"
                | "dd"
                | "hdr"
                | "hdr10"
                | "dual"
                | "multi"
                | "sub"
                | "subs"
                | "dub"
                | "dubs"
                | "aac"
                | "avc"
                | "hevc"
                | "truehd"
                | "atmos"
                | "dolby"
                | "directors"
                | "webrip"
                | "webdl"
                | "bd"
        )
    {
        return true;
    }
    matches!(
        lower.as_str(),
        "web"
            | "webdl"
            | "webrip"
            | "bluray"
            | "bdrip"
            | "brrip"
            | "bd"
            | "dvd"
            | "dvdrip"
            | "dvdscr"
            | "hdtv"
            | "hdrip"
            | "remux"
            | "hdcam"
            | "camrip"
            | "repack"
            | "proper"
            | "rerip"
            | "internal"
            | "limited"
            | "complete"
            | "batch"
            | "subs"
            | "sub"
            | "subbed"
            | "dubbed"
            | "dual"
            | "multi"
            | "dual-audio"
            | "multi-audio"
            | "hdr"
            | "hdr10"
            | "hdr10+"
            | "dv"
            | "dolby"
            | "vision"
            | "10bit"
            | "8bit"
            | "hi10p"
            | "hi10"
            | "ma10p"
            | "uncensored"
            | "uncut"
            | "extended"
            | "remastered"
            | "unrated"
            | "directors"
            | "cut"
            | "edition"
            | "imax"
            | "amzn"
            | "nf"
            | "hulu"
            | "dsnp"
            | "atvp"
            | "hmax"
            | "criterion"
            | "festival"
            | "german"
            | "french"
            | "english"
            | "japanese"
            | "jpn"
            | "eng"
            | "chs"
            | "cht"
            | "gb"
            | "big5"
            | "v2"
            | "v3"
            | "v4"
            | "fin"
            | "end"
            | "6ch"
            | "2ch"
            | "8ch"
            | "hbo"
            | "peacock"
            | "paramount"
            | "showtime"
            | "starz"
            | "dcp"
            | "dl"
            | "dub"
            | "dubs"
            | "multi-subs"
            | "dual-subs"
    )
}
