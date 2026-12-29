//! Parsing for AO3 chapter pages (and single-chapter work pages): extracts
//! `.userstuff`, sanitizes it and derives a title + word count.

use scraper::Html;

use super::helpers::{first_element_html, first_text, strip_site_suffix};
use super::html::{count_words, html_to_text, sanitize_html};
use super::{ParseError, ParsedChapter};

/// Parse an AO3 chapter page (or a single-chapter work page) and sanitize the
/// chapter HTML. `chapter_ref` is only used to synthesize a fallback title.
pub fn parse_chapter_page(
    html: &str,
    ao3_id: &str,
    chapter_ref: &str,
) -> Result<ParsedChapter, ParseError> {
    let doc = Html::parse_document(html);
    parse_chapter_page_doc(&doc, ao3_id, chapter_ref)
}

/// Parse an already-parsed AO3 chapter (or single-chapter work) document.
pub(crate) fn parse_chapter_page_doc(
    doc: &Html,
    _ao3_id: &str,
    chapter_ref: &str,
) -> Result<ParsedChapter, ParseError> {
    let raw = first_element_html(
        doc,
        &["#chapters .userstuff", "#workskin .userstuff", ".userstuff"],
    )
    .ok_or(ParseError::MissingChapterContent)?;
    let sanitized = sanitize_html(&raw);
    let text = html_to_text(&sanitized);
    let word_count = count_words(&text);
    // Script/style-only or empty content counts as missing; image-only chapters
    // (e.g. fanart) are kept even with zero words.
    if sanitized.is_empty() || (word_count == 0 && !sanitized.to_ascii_lowercase().contains("<img"))
    {
        return Err(ParseError::MissingChapterContent);
    }
    let title = first_text(
        doc,
        &[
            "#chapters .title",
            "#chapters h3.title",
            "#chapters h2.title",
            "h3.title",
            "h2.title",
            "h1",
            "title",
        ],
    )
    .map(|value| strip_site_suffix(&value))
    .filter(|value| !value.is_empty())
    .unwrap_or_else(|| {
        if chapter_ref.is_empty() {
            String::new()
        } else {
            format!("Chapter {chapter_ref}")
        }
    });
    Ok(ParsedChapter {
        title,
        html: sanitized,
        word_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAPTER_HTML: &str = r#"
    <html><body>
      <h2 class="title heading">The Long Way Home</h2>
      <div id="chapters" role="article">
        <div class="chapter" role="article">
          <div class="chapter-header"><h3 class="title">The Departure</h3></div>
          <div class="userstuff">
            <p>It began <em>quietly</em> &amp; without warning.</p>
            <p onclick="alert(1)">Second paragraph.</p>
            <script>alert('xss')</script>
            <style>body { color: red; }</style>
            <a href="javascript:alert(2)">bad link</a>
            <a href="https://example.org">good link</a>
          </div>
        </div>
      </div>
    </body></html>
    "#;

    #[test]
    fn chapter_page_extracts_and_sanitizes_content() {
        let chapter = parse_chapter_page(CHAPTER_HTML, "555", "1").expect("chapter");
        assert_eq!(chapter.title, "The Departure");
        assert!(
            chapter
                .html
                .contains("<p>It began <em>quietly</em> &amp; without warning.</p>"),
            "prose markup changed: {}",
            chapter.html
        );
        assert!(chapter.html.contains("Second paragraph."));
        assert!(
            !chapter.html.contains("<script"),
            "script tag survived: {}",
            chapter.html
        );
        assert!(
            !chapter.html.contains("alert('xss')"),
            "script body survived"
        );
        assert!(!chapter.html.contains("<style"), "style tag survived");
        assert!(!chapter.html.contains("color: red"), "style body survived");
        assert!(!chapter.html.contains("onclick"), "event handler survived");
        assert!(
            !chapter.html.contains("javascript:"),
            "javascript URL survived"
        );
        assert!(
            chapter.html.contains("https://example.org"),
            "safe link dropped"
        );
        assert!(chapter.word_count > 0);
    }

    #[test]
    fn errors_on_missing_content() {
        assert_eq!(
            parse_chapter_page("<html><body><p>nothing</p></body></html>", "1", "1"),
            Err(ParseError::MissingChapterContent)
        );
        // A `.userstuff` block containing only a script sanitizes to empty.
        assert_eq!(
            parse_chapter_page(
                "<div class=\"userstuff\"><script>alert(1)</script></div>",
                "1",
                "1"
            ),
            Err(ParseError::MissingChapterContent)
        );
        // Thin/empty container with no words and no image.
        assert_eq!(
            parse_chapter_page("<div class=\"userstuff\"><p> </p></div>", "1", "1"),
            Err(ParseError::MissingChapterContent)
        );
    }

    #[test]
    fn image_only_chapter_is_kept() {
        let html = r#"<div class="userstuff"><p><img src="https://example.org/art.png" alt="art"></p></div>"#;
        let chapter = parse_chapter_page(html, "1", "0").expect("image chapter");
        assert!(chapter.html.contains("<img"));
        assert_eq!(chapter.word_count, 0);
        assert_eq!(chapter.title, "Chapter 0");
    }

    #[test]
    fn title_falls_back_to_chapter_ref_and_prefers_chapter_heading() {
        let html = r#"<h2 class="title">Work Title</h2><div id="chapters"><h3 class="title">Chapter Two</h3><div class="userstuff"><p>Words here.</p></div></div>"#;
        let chapter = parse_chapter_page(html, "1", "2").expect("chapter");
        assert_eq!(chapter.title, "Chapter Two");
        let no_heading =
            r#"<h2 class="title">Work Title</h2><div class="userstuff"><p>Words here.</p></div>"#;
        let chapter = parse_chapter_page(no_heading, "1", "0").expect("chapter");
        assert_eq!(chapter.title, "Work Title");
    }
}
