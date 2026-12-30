//! Shared single-pass text normalization helpers for metadata providers and
//! imported HTML prose (AO3).

/// Strip HTML tags, decode common named/numeric entities in a single pass,
/// and collapse runs of whitespace (including `&nbsp;`) into single ASCII
/// spaces.
///
/// Single-pass decoding avoids double-unescaping sequences such as `&amp;lt;`
/// (which yields `&lt;`, not `<`) and avoids repeated `.replace()` allocations.
#[must_use]
pub fn strip_html_to_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut pending_space = false;
    let mut rest = input;

    while let Some(ch) = rest.chars().next() {
        rest = rest.get(ch.len_utf8()..).unwrap_or("");
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                if !out.is_empty() {
                    pending_space = true;
                }
            }
            _ if in_tag => {}
            '&' => {
                if let Some((decoded, consumed)) = try_decode_entity(rest) {
                    push_collapsed_char(&mut out, &mut pending_space, decoded);
                    rest = rest.get(consumed..).unwrap_or("");
                } else {
                    push_collapsed_char(&mut out, &mut pending_space, '&');
                }
            }
            _ => push_collapsed_char(&mut out, &mut pending_space, ch),
        }
    }
    out
}

fn push_collapsed_char(out: &mut String, pending_space: &mut bool, ch: char) {
    if ch.is_whitespace() {
        if !out.is_empty() {
            *pending_space = true;
        }
    } else {
        if *pending_space {
            out.push(' ');
            *pending_space = false;
        }
        out.push(ch);
    }
}

fn try_decode_entity(rest: &str) -> Option<(char, usize)> {
    let limit = rest.len().min(11);
    let prefix = rest.as_bytes().get(..limit)?;
    let semi = prefix.iter().position(|&b| b == b';')?;
    let name = rest.get(..semi)?;
    let ch = decode_html_entity(name)?;
    Some((ch, semi + 1))
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "hellip" => Some('…'),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        "rsquo" => Some('’'),
        "lsquo" => Some('‘'),
        "ldquo" => Some('“'),
        "rdquo" => Some('”'),
        _ => {
            if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = entity.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

/// Percent-encode a URL component with configurable space encoding (`+` vs
/// `%20`) and extra unreserved ASCII bytes beyond `A-Z`, `a-z`, `0-9`, `-`,
/// `_`, `~`.
#[must_use]
pub fn percent_encode(value: &str, space_as_plus: bool, extra_unreserved: &[u8]) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'~' => {
                out.push(byte as char);
            }
            b' ' if space_as_plus => out.push('+'),
            other if extra_unreserved.contains(&other) => out.push(other as char),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

/// Percent-encode a query-string component (`+` for spaces, `.` unreserved).
#[must_use]
pub fn encode_query(value: &str) -> String {
    percent_encode(value, true, b".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_decodes_entities_and_collapses_whitespace() {
        assert_eq!(
            strip_html_to_text("<p>Hello <b>world</b> &amp; friends.</p><p>Second&nbsp;line.</p>"),
            "Hello world & friends. Second line."
        );
        assert_eq!(
            strip_html_to_text("A pirate &amp; his crew.<br><br>Long journey."),
            "A pirate & his crew. Long journey."
        );
        assert_eq!(strip_html_to_text("<p>café — ok</p>"), "café — ok");
        assert_eq!(
            strip_html_to_text("it&#39;s &#x27;fine&#X27; &apos;ok&apos; &hellip;&mdash;&ndash;"),
            "it's 'fine' 'ok' …—–"
        );
    }

    #[test]
    fn decodes_single_pass_without_double_unescaping() {
        assert_eq!(
            strip_html_to_text("&amp;lt;script&amp;gt;"),
            "&lt;script&gt;"
        );
        assert_eq!(strip_html_to_text("a &unknown; b"), "a &unknown; b");
        assert_eq!(strip_html_to_text("   <br>  &nbsp; "), "");
        assert_eq!(strip_html_to_text("a & b; c"), "a & b; c");
        assert_eq!(strip_html_to_text("a&amp;b"), "a&b");
    }

    #[test]
    fn decodes_curly_quotes_and_numeric_entities() {
        assert_eq!(
            strip_html_to_text("&lsquo;a&rsquo; &ldquo;b&rdquo; &#65; &#x42; &#X43;"),
            "‘a’ “b” A B C"
        );
        assert_eq!(
            strip_html_to_text("&#1114111; &#x10FFFF;"),
            "\u{10FFFF} \u{10FFFF}"
        );
    }

    #[test]
    fn percent_encode_and_encode_query() {
        assert_eq!(
            encode_query("hello world.txt?a=1"),
            "hello+world.txt%3Fa%3D1"
        );
        assert_eq!(percent_encode("a*b c.d", false, b"*"), "a*b%20c%2Ed");
    }
}
