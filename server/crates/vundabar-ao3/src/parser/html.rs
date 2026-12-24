//! HTML sanitization and plain-text helpers for AO3 chapter content.

/// Sanitize AO3 chapter HTML with `ammonia`: scripts/styles (and their
/// content), event handlers and dangerous URL schemes are removed; ordinary
/// prose markup (`p`, headings, emphasis, links, lists, blockquotes, images)
/// is preserved.
#[must_use]
pub fn sanitize_html(html: &str) -> String {
    ammonia::clean(html).trim().to_owned()
}

/// Extract plain text from (sanitized) HTML: tags stripped, common entities
/// decoded, whitespace collapsed.
#[must_use]
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&hellip;", "…")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Count whitespace-separated words in plain text.
#[must_use]
pub fn count_words(text: &str) -> i64 {
    i64::try_from(text.split_whitespace().count()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_strips_scripts_styles_handlers_and_dangerous_urls() {
        let raw = r#"<p>Safe <em>text</em> &amp; more.</p><p onclick="alert(1)">Second.</p><script>alert('xss')</script><style>body{color:red}</style><a href="javascript:alert(2)">bad</a><a href="https://example.org">good</a><img src="https://example.org/pic.png" alt="pic">"#;
        let cleaned = sanitize_html(raw);
        assert!(
            cleaned.contains("<p>Safe <em>text</em> &amp; more.</p>"),
            "cleaned: {cleaned}"
        );
        assert!(cleaned.contains("Second."));
        assert!(
            !cleaned.contains("<script"),
            "script tag survived: {cleaned}"
        );
        assert!(
            !cleaned.contains("alert('xss')"),
            "script body survived: {cleaned}"
        );
        assert!(!cleaned.contains("<style"), "style tag survived: {cleaned}");
        assert!(
            !cleaned.contains("color:red"),
            "style body survived: {cleaned}"
        );
        assert!(
            !cleaned.contains("onclick"),
            "event handler survived: {cleaned}"
        );
        assert!(
            !cleaned.contains("javascript:"),
            "javascript URL survived: {cleaned}"
        );
        assert!(
            cleaned.contains("https://example.org"),
            "safe link dropped: {cleaned}"
        );
        assert!(cleaned.contains("<img"), "image dropped: {cleaned}");
    }

    #[test]
    fn text_extraction_and_word_count() {
        let html = "<p>Hello <b>world</b> &amp; friends.</p><p>Second&nbsp;line.</p>";
        let text = html_to_text(html);
        assert_eq!(text, "Hello world & friends. Second line.");
        assert_eq!(count_words(&text), 6);
        assert_eq!(count_words(""), 0);
        assert_eq!(html_to_text("<p>café — ok</p>"), "café — ok");
    }

    #[test]
    fn sanitizer_turns_script_only_content_empty() {
        assert_eq!(sanitize_html("<script>alert(1)</script>").trim(), "");
        assert_eq!(sanitize_html("  <style>x{}</style>  ").trim(), "");
    }
}
