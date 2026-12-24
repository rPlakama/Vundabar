//! Deterministic chunking of plain text and sanitized chapter HTML so large
//! chapters fit provider request limits.
//!
//! Both splitters preserve the original content exactly: concatenating the
//! returned chunks reproduces the input string byte for byte. HTML chunk
//! boundaries prefer top-level block edges (`<p>`, `<h1>`, `<li>`, ...) so
//! translating chunks independently keeps tags balanced; long single blocks
//! fall back to whitespace boundaries inside the block, and text without any
//! whitespace is split at a character boundary.

/// Block-level tag names used as preferred cut points.
const BLOCK_TAGS: [&str; 28] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
];

/// HTML void elements (never increase nesting depth).
const VOID_TAGS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Split plain text into chunks of at most `max_chars` characters, preferring
/// whitespace boundaries. Concatenating the chunks yields `text` exactly.
#[must_use]
pub fn split_text_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    if text.is_empty() {
        return Vec::new();
    }
    if text.chars().count() <= max_chars {
        return vec![text.to_owned()];
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut start = 0usize;
    while start < text.len() {
        let mut last_break: Option<usize> = None;
        let mut cut: Option<usize> = None;
        for (position, (offset, ch)) in text[start..].char_indices().enumerate() {
            let abs = start + offset;
            if position == max_chars {
                cut = Some(last_break.filter(|&pos| pos > start).unwrap_or(abs));
                break;
            }
            if ch.is_whitespace() {
                last_break = Some(abs + ch.len_utf8());
            }
        }
        match cut {
            Some(end) if end > start => {
                chunks.push(text[start..end].to_owned());
                start = end;
            }
            _ => {
                chunks.push(text[start..].to_owned());
                break;
            }
        }
    }
    chunks
}

/// Split sanitized HTML into chunks of roughly `max_chars` characters.
///
/// Cuts prefer top-level block boundaries; a single top-level block longer than
/// `max_chars` is split at whitespace (or a character boundary when there is no
/// whitespace) so tags stay in the chunk they started in. Concatenating the
/// chunks yields `html` exactly.
#[must_use]
pub fn split_html_chunks(html: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    if html.is_empty() {
        return Vec::new();
    }
    let total_chars = html.chars().count();
    if total_chars <= max_chars {
        return vec![html.to_owned()];
    }
    let boundaries = html_boundaries(html);
    let mut chunks: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut start_chars = 0usize;
    while start < html.len() {
        let remaining = total_chars.saturating_sub(start_chars);
        if remaining <= max_chars {
            chunks.push(html[start..].to_owned());
            break;
        }
        let limit = start_chars + max_chars;
        let mut best_top: Option<(usize, usize)> = None;
        let mut best_any: Option<(usize, usize)> = None;
        for &(pos, chars, depth) in &boundaries {
            if pos <= start || chars <= start_chars {
                continue;
            }
            if chars <= limit {
                if depth == 0 {
                    best_top = Some((pos, chars));
                }
                best_any = Some((pos, chars));
            } else {
                break;
            }
        }
        let (cut_pos, cut_chars) = match best_top.or(best_any) {
            Some(cut) => cut,
            None => match char_cut(html, start, start_chars, max_chars) {
                Some(cut) => cut,
                None => {
                    chunks.push(html[start..].to_owned());
                    break;
                }
            },
        };
        if cut_pos <= start {
            chunks.push(html[start..].to_owned());
            break;
        }
        chunks.push(html[start..cut_pos].to_owned());
        start = cut_pos;
        start_chars = cut_chars;
    }
    chunks
}

/// Hard cut at a character offset when no whitespace/block boundary fits: cut
/// at `start + max_chars` characters, backing up to the start of an open tag
/// if the naive offset would land inside `<...>`.
fn char_cut(
    html: &str,
    start: usize,
    start_chars: usize,
    max_chars: usize,
) -> Option<(usize, usize)> {
    let target = start_chars.saturating_add(max_chars);
    let mut pos = html
        .char_indices()
        .nth(target)
        .map_or(html.len(), |(index, _)| index);
    if pos <= start {
        return None;
    }
    let before = &html[start..pos];
    let last_lt = before.rfind('<');
    let last_gt = before.rfind('>');
    if let Some(lt) = last_lt
        && last_gt.is_none_or(|gt| gt < lt)
    {
        pos = start + lt;
    }
    if pos <= start {
        return None;
    }
    let chars = start_chars + html[start..pos].chars().count();
    Some((pos, chars))
}

/// A candidate cut point: `(byte offset, character offset from start, depth)`.
type Boundary = (usize, usize, usize);

fn html_boundaries(html: &str) -> Vec<Boundary> {
    let mut out: Vec<Boundary> = Vec::new();
    let mut depth = 0usize;
    let mut chars = 0usize;
    let mut index = 0usize;
    while index < html.len() {
        if html.as_bytes().get(index) == Some(&b'<') {
            if html[index..].starts_with("<!--") {
                let end = html[index + 4..]
                    .find("-->")
                    .map_or(html.len(), |rel| index + 4 + rel + 3);
                chars += html[index..end].chars().count();
                index = end;
                continue;
            }
            let Some(rel_end) = html[index..].find('>') else {
                chars += html[index..].chars().count();
                break;
            };
            let end = index + rel_end + 1;
            let tag = &html[index..end];
            let tag_chars = tag.chars().count();
            let (name, closing, self_closing) = classify_tag(tag);
            if let Some(name) = name {
                let is_block = BLOCK_TAGS.contains(&name.as_str());
                let is_void = VOID_TAGS.contains(&name.as_str());
                if closing {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && is_block {
                        out.push((end, chars + tag_chars, 0));
                    }
                } else if self_closing || is_void {
                    if depth == 0 && is_block {
                        out.push((index, chars, 0));
                        out.push((end, chars + tag_chars, 0));
                    }
                } else {
                    if depth == 0 && is_block {
                        out.push((index, chars, 0));
                    }
                    depth += 1;
                }
            }
            chars += tag_chars;
            index = end;
        } else {
            let end = html[index..]
                .find('<')
                .map_or(html.len(), |rel| index + rel);
            let text = &html[index..end];
            let mut local = 0usize;
            for (offset, ch) in text.char_indices() {
                local += 1;
                if ch.is_whitespace() {
                    out.push((index + offset + ch.len_utf8(), chars + local, depth));
                }
            }
            chars += local;
            index = end;
        }
    }
    out.sort_by_key(|(pos, _, _)| *pos);
    out.dedup_by_key(|(pos, _, _)| *pos);
    out.push((html.len(), chars, 0));
    out
}

/// Extract `(name, is_closing, is_self_closing)` from a raw tag slice.
fn classify_tag(tag: &str) -> (Option<String>, bool, bool) {
    let inner = tag.trim_start_matches('<').trim_end_matches('>').trim();
    if inner.is_empty() || inner.starts_with('!') || inner.starts_with('?') {
        return (None, false, false);
    }
    let closing = inner.starts_with('/');
    let rest = if closing {
        inner.trim_start_matches('/').trim_start()
    } else {
        inner
    };
    let name: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    if name.is_empty() {
        return (None, false, false);
    }
    let self_closing = inner.trim_end().ends_with('/');
    (Some(name), closing, self_closing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_and_html_stay_in_one_chunk() {
        assert_eq!(split_text_chunks("hello world", 50), vec!["hello world"]);
        assert_eq!(split_html_chunks("<p>hello</p>", 50), vec!["<p>hello</p>"]);
        assert!(split_text_chunks("", 50).is_empty());
        assert!(split_html_chunks("", 50).is_empty());
    }

    #[test]
    fn text_chunks_respect_limit_and_preserve_content() {
        let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris.";
        let chunks = split_text_chunks(text, 40);
        assert!(chunks.len() > 1, "expected multiple chunks");
        assert_eq!(chunks.concat(), text, "chunks must reproduce the input");
        assert!(
            chunks.iter().all(|chunk| chunk.chars().count() <= 40),
            "chunks over limit: {chunks:?}"
        );
    }

    #[test]
    fn text_without_whitespace_splits_at_character_boundary() {
        let text = "a".repeat(25);
        let chunks = split_text_chunks(&text, 10);
        assert_eq!(chunks, vec!["a".repeat(10), "a".repeat(10), "a".repeat(5)]);
        assert_eq!(chunks.concat(), text);
        let unicode = "é".repeat(7);
        let chunks = split_text_chunks(&unicode, 3);
        assert_eq!(chunks.concat(), unicode);
        assert!(chunks.iter().all(|chunk| chunk.chars().count() <= 3));
    }

    #[test]
    fn html_chunks_prefer_top_level_block_boundaries() {
        let html = "<p>First paragraph.</p><p>Second paragraph.</p><p>Third paragraph.</p>";
        let chunks = split_html_chunks(html, 30);
        assert!(chunks.len() >= 2);
        assert_eq!(chunks.concat(), html);
        // No chunk should contain a partial `<p>` open without its close.
        for chunk in &chunks {
            assert_eq!(
                chunk.matches("<p>").count(),
                chunk.matches("</p>").count(),
                "unbalanced paragraph in chunk: {chunk:?}"
            );
        }
        // Whole blocks are preferred when they fit: first chunk is one paragraph.
        assert_eq!(chunks[0], "<p>First paragraph.</p>");
    }

    #[test]
    fn html_chunks_split_long_single_paragraph_at_whitespace() {
        let words = "word ".repeat(40);
        let html = format!("<p>{words}</p>");
        let chunks = split_html_chunks(&html, 60);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), html);
        assert!(chunks[0].starts_with("<p>"));
        assert!(chunks.last().map(|c| c.ends_with("</p>")).unwrap_or(false));
        // Interior chunks contain no tags, so none were cut mid-tag.
        for chunk in &chunks[1..chunks.len() - 1] {
            assert!(
                !chunk.contains('<'),
                "interior chunk contains a tag: {chunk:?}"
            );
        }
    }

    #[test]
    fn html_chunks_keep_nested_markup_and_comments_intact() {
        let html = "<div class=\"x\"><p>One <em>two</em> three.</p><p>Four five.</p><!-- note --><hr><p>Six.</p></div>";
        let chunks = split_html_chunks(html, 36);
        assert_eq!(chunks.concat(), html);
        let joined = chunks.join("");
        assert_eq!(joined, html);
        // No cut inside a tag: every chunk contains complete `<...>` tokens.
        for chunk in &chunks {
            let opens = chunk.matches('<').count();
            let closes = chunk.matches('>').count();
            assert_eq!(opens, closes, "chunk cut mid-tag: {chunk:?}");
        }
    }

    #[test]
    fn html_without_whitespace_is_split_by_character_boundary() {
        let html = format!("<p>{}</p>", "字".repeat(30));
        let chunks = split_html_chunks(&html, 12);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), html);
        for chunk in &chunks {
            assert!(
                chunk.chars().count() <= 24,
                "chunk too long: {}",
                chunk.chars().count()
            );
        }
    }

    #[test]
    fn classify_tag_variants() {
        assert_eq!(classify_tag("<p>"), (Some("p".to_owned()), false, false));
        assert_eq!(classify_tag("</p>"), (Some("p".to_owned()), true, false));
        assert_eq!(classify_tag("<br/>"), (Some("br".to_owned()), false, true));
        assert_eq!(classify_tag("<hr>"), (Some("hr".to_owned()), false, false));
        assert_eq!(classify_tag("<!-- x -->").0, None);
        assert_eq!(classify_tag("<>").0, None);
        assert_eq!(
            classify_tag("<h2 class=\"t\">"),
            (Some("h2".to_owned()), false, false)
        );
    }
}
