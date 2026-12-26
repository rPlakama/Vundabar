//! Robust WebVTT validation and sanitization for extracted/external subtitles.
//!
//! FFmpeg's ASS/SRT-to-WebVTT output and third-party `.vtt` sidecars routinely
//! carry a BOM, CRLF line endings, `STYLE`/`REGION` header blocks and `NOTE`
//! comments. Those are valid WebVTT, so the sanitizer tolerates (and strips
//! only the non-essential) header blocks instead of rejecting the document,
//! while still filtering cue markup down to the safe browser subset.

/// Validate a WebVTT document and strip unsafe markup from cue text.
///
/// Only the WebVTT subset browsers understand (`b`, `i`, `u`, `ruby`, `rt`,
/// `c`, `v`, `lang`, timestamp tags) survives; `<script>` blocks and any tag
/// carrying `on*`-style attributes are removed. `STYLE` and `REGION` header
/// blocks are dropped entirely (the player owns cue styling and strict CSP
/// forbids page CSS); `NOTE` comments and cue settings pass through unchanged.
/// Returns `None` only when the input is not a WebVTT document (missing or
/// malformed `WEBVTT` header).
pub(super) fn sanitize_webvtt(raw: &str) -> Option<String> {
    let text = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let first_line = text.lines().next().unwrap_or_default().trim_end();
    if !(first_line == "WEBVTT"
        || first_line.starts_with("WEBVTT ")
        || first_line.starts_with("WEBVTT\t"))
    {
        return None;
    }
    let without_blocks = strip_style_and_region_blocks(&text);
    let stripped = strip_script_blocks(&without_blocks);
    let mut out = String::with_capacity(stripped.len());
    let mut cursor = 0usize;
    while cursor < stripped.len() {
        let Some(relative) = stripped[cursor..].find('<') else {
            out.push_str(&stripped[cursor..]);
            break;
        };
        let start = cursor + relative;
        out.push_str(&stripped[cursor..start]);
        let rest = &stripped[start + 1..];
        let Some(close) = rest.find('>') else {
            out.push_str("&lt;");
            cursor = start + 1;
            continue;
        };
        let inner = &rest[..close];
        // Tags never span lines in WebVTT; a '<' whose next '>' is on another
        // line is literal text.
        if inner.contains('\n') {
            out.push_str("&lt;");
            cursor = start + 1;
            continue;
        }
        if let Some(tag) = normalize_vtt_tag(inner) {
            out.push_str(&tag);
        }
        cursor = start + 1 + close + 1;
    }
    Some(out)
}

/// Drop `STYLE` and `REGION` header blocks while keeping every other line
/// (including blank separators, `NOTE` comments and cue payloads) verbatim.
///
/// A block is only treated as a style/region block when it starts before the
/// first cue and its next line is not a cue timing line, so a cue whose
/// identifier happens to be the word `STYLE` or `REGION` is preserved.
fn strip_style_and_region_blocks(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut seen_timing = false;
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        let starts_style_or_region = !seen_timing
            && matches!(line.trim_end(), "STYLE" | "REGION")
            && lines
                .get(index + 1)
                .is_none_or(|next| !next.contains("-->"));
        if starts_style_or_region {
            // Skip the block up to (but not including) the next blank line or
            // cue timing line so surrounding separation is preserved.
            index += 1;
            while index < lines.len() {
                let next = lines[index];
                if next.trim().is_empty() || next.contains("-->") {
                    break;
                }
                index += 1;
            }
            continue;
        }
        if line.contains("-->") {
            seen_timing = true;
        }
        kept.push(line);
        index += 1;
    }
    kept.join("\n")
}

/// Remove `<script ...>...</script>` blocks (case-insensitive).
fn strip_script_blocks(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while let Some(relative) = lower[cursor..].find("<script") {
        let start = cursor + relative;
        out.push_str(&text[cursor..start]);
        let after_open = start + "<script".len();
        if let Some(end_relative) = lower[after_open..].find("</script>") {
            cursor = after_open + end_relative + "</script>".len();
        } else {
            cursor = text.len();
            break;
        }
    }
    out.push_str(&text[cursor..]);
    out
}

/// Normalize one WebVTT cue tag. Only the safe subset survives, and attributes
/// are dropped: `b`/`i`/`u`/`ruby`/`rt` keep their name only, `c` keeps valid
/// `.class` selectors, `v`/`lang` keep `.class` or plain annotation text
/// (never `on*=` style attributes), and timestamp tags pass through.
fn normalize_vtt_tag(inner: &str) -> Option<String> {
    let inner = inner.trim();
    if inner.is_empty() {
        return None;
    }
    if inner.contains(':')
        && inner
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b':' || byte == b'.')
    {
        return Some(format!("<{inner}>"));
    }
    let closing = inner.starts_with('/');
    let body = inner.strip_prefix('/').unwrap_or(inner).trim_start();
    let name_end = body
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(body.len());
    let name = body[..name_end].to_ascii_lowercase();
    let suffix = &body[name_end..];
    match name.as_str() {
        "b" | "i" | "u" | "ruby" | "rt" => {
            if closing {
                Some(format!("</{name}>"))
            } else {
                Some(format!("<{name}>"))
            }
        }
        "c" => {
            if closing {
                Some("</c>".to_owned())
            } else {
                valid_class_suffix(suffix).map(|classes| format!("<c{classes}>"))
            }
        }
        "v" | "lang" => {
            if closing {
                Some(format!("</{name}>"))
            } else if suffix.is_empty() {
                Some(format!("<{name}>"))
            } else if let Some(classes) = valid_class_suffix(suffix) {
                Some(format!("<{name}{classes}>"))
            } else if suffix.starts_with(' ') || suffix.starts_with('\t') {
                let annotation: String = suffix
                    .chars()
                    .filter(|ch| !matches!(ch, '=' | '<' | '>' | '`'))
                    .collect();
                Some(format!("<{name}{annotation}>"))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// `.class.class` suffix accepted on `c`/`v`/`lang` tags.
fn valid_class_suffix(suffix: &str) -> Option<String> {
    let classes = suffix.strip_prefix('.')?;
    if classes.is_empty() {
        return None;
    }
    if classes
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        Some(suffix.to_owned())
    } else {
        None
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test assertions use unwrap/expect for readable failures"
)]
mod tests {
    use super::*;

    #[test]
    fn accepts_bom_and_crlf_and_normalizes_line_endings() {
        let raw = "\u{feff}WEBVTT\r\n\r\n00:00.000 --> 00:01.000\r\nHello\r\n";
        let out = sanitize_webvtt(raw).expect("BOM/CRLF WebVTT is valid");
        assert_eq!(out, "WEBVTT\n\n00:00.000 --> 00:01.000\nHello\n");
        assert!(!out.contains('\r'));
        assert!(!out.starts_with('\u{feff}'));
    }

    #[test]
    fn keeps_cue_settings_timestamps_and_safe_tags() {
        let raw = "WEBVTT\n\n00:01.000 --> 00:02.000 align:start position:10% line:0\n<c.yellow>Hi</c> <00:01.500><b>there</b>\n";
        let out = sanitize_webvtt(raw).expect("valid WebVTT");
        assert_eq!(out, raw);
    }

    #[test]
    fn removes_style_and_region_blocks_and_keeps_notes_and_cues() {
        let raw = "WEBVTT\n\nSTYLE\n::cue { color: red }\n::cue(b) { font-weight: bold }\n\nREGION\nid:fred\nwidth:40%\nlines:3\n\nNOTE this is a comment\n\n00:00.000 --> 00:01.000\nHello <b>world</b>\n";
        let out =
            sanitize_webvtt(raw).expect("style/region header blocks must not invalidate WebVTT");
        assert!(
            out.starts_with("WEBVTT\n"),
            "header must be preserved: {out}"
        );
        assert!(
            !out.contains("::cue"),
            "STYLE block CSS must be stripped: {out}"
        );
        assert!(
            !out.contains("REGION") && !out.contains("id:fred"),
            "REGION block must be stripped: {out}"
        );
        assert!(
            out.contains("NOTE this is a comment"),
            "NOTE comment is tolerated: {out}"
        );
        assert!(
            out.contains("00:00.000 --> 00:01.000"),
            "cue timing must survive: {out}"
        );
        assert!(
            out.contains("Hello <b>world</b>"),
            "cue payload must survive: {out}"
        );
    }

    #[test]
    fn keeps_cues_whose_identifier_is_style_or_region() {
        let raw = "WEBVTT\n\nSTYLE\n00:00.000 --> 00:01.000\nStyled identifier cue\n\nREGION\n00:01.000 --> 00:02.000\nRegion identifier cue\n";
        let out = sanitize_webvtt(raw).expect("cue identifiers must not be mistaken for blocks");
        assert_eq!(out, raw);
        assert!(out.contains("Styled identifier cue"));
        assert!(out.contains("Region identifier cue"));
    }

    #[test]
    fn strips_script_blocks_and_event_handler_attributes() {
        let raw = "WEBVTT\n\n00:00.000 --> 00:01.000\n<script>alert(1)</script><i onclick=\"x()\">italic</i> <img src=x onerror=alert(2)> <v Alice>Hi</v>\n";
        let out = sanitize_webvtt(raw).expect("valid WebVTT");
        assert!(!out.contains("<script"), "script tag removed: {out}");
        assert!(!out.contains("alert(1)"), "script body removed: {out}");
        assert!(
            !out.contains("onclick"),
            "handler attributes removed: {out}"
        );
        assert!(!out.contains("onerror"), "unknown tag removed: {out}");
        assert!(out.contains("<i>italic</i>"), "allowed tag kept: {out}");
        assert!(
            out.contains("<v Alice>Hi</v>"),
            "voice annotation kept: {out}"
        );
    }

    #[test]
    fn strips_script_blocks_case_insensitively_and_to_end_when_unclosed() {
        let raw = "WEBVTT\n\n00:00.000 --> 00:01.000\nSafe <SCRIPT>evil()</SCRIPT> tail\n\n00:02.000 --> 00:03.000\nUnclosed <script>gone forever\n";
        let out = sanitize_webvtt(raw).expect("valid WebVTT");
        assert!(!out.contains("evil()"), "{out}");
        assert!(!out.contains("gone forever"), "{out}");
        assert!(out.contains("Safe  tail"), "surrounding text kept: {out}");
    }

    #[test]
    fn note_blocks_are_tolerated_and_unknown_tags_dropped() {
        let raw = "WEBVTT\n\nNOTE keep this comment\n\n00:00.000 --> 00:01.000\n<font color=\"red\">Red</font> text\n";
        let out = sanitize_webvtt(raw).expect("valid WebVTT");
        assert!(out.contains("NOTE keep this comment"), "{out}");
        assert!(
            out.contains("Red text"),
            "unknown tag dropped, text kept: {out}"
        );
        assert!(!out.contains("<font"), "{out}");
        assert!(!out.contains("color=\"red\""), "{out}");
    }

    #[test]
    fn rejects_empty_and_non_webvtt_documents() {
        assert_eq!(sanitize_webvtt(""), None);
        assert_eq!(sanitize_webvtt("\u{feff}\r\n"), None);
        assert_eq!(sanitize_webvtt("   \n\n"), None);
        assert_eq!(sanitize_webvtt("1\n00:00.000 --> 00:01.000\nHello\n"), None);
        assert_eq!(
            sanitize_webvtt("WEBVTTX\n\n00:00.000 --> 00:01.000\nNo\n"),
            None
        );
    }

    #[test]
    fn accepts_header_only_documents_and_header_text() {
        assert_eq!(sanitize_webvtt("WEBVTT"), Some("WEBVTT".to_owned()));
        assert_eq!(sanitize_webvtt("WEBVTT\n"), Some("WEBVTT\n".to_owned()));
        let titled = "WEBVTT - Test film\n\n00:00.000 --> 00:01.000\nHi\n";
        assert_eq!(sanitize_webvtt(titled), Some(titled.to_owned()));
    }
}
