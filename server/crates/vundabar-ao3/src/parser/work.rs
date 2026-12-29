//! Parsing for AO3 `/works/<id>` pages: metadata, chapter links and language.

use scraper::Html;
use vundabar_types::Ao3WorkCard;

use super::helpers::{
    MAX_SUMMARY_CHARS, first_int, first_text, select_all, split_tags, strip_leading_number,
    strip_site_suffix, text_of, texts, texts_multi, truncate_chars, unique,
};
use super::{ChapterLink, ParseError, ParsedWorkPage};

/// Parse an AO3 `/works/<id>` page. `ao3_id` is the numeric id from the route.
pub fn parse_work_page(html: &str, ao3_id: &str) -> Result<ParsedWorkPage, ParseError> {
    let doc = Html::parse_document(html);
    parse_work_page_doc(&doc, ao3_id)
}

/// Parse an already-parsed AO3 `/works/<id>` document.
pub(crate) fn parse_work_page_doc(doc: &Html, ao3_id: &str) -> Result<ParsedWorkPage, ParseError> {
    let title = first_text(
        doc,
        &["h2.title", "#workskin .title", "h1.title", "h1", "title"],
    )
    .map(|value| strip_site_suffix(&value))
    .filter(|value| !value.is_empty())
    .ok_or(ParseError::MissingTitle)?;

    let authors = unique(texts(
        doc,
        &["a[rel=\"author\"]", ".byline a", "h3.byline a"],
    ));
    let fandoms = unique(texts(
        doc,
        &[
            "dd.fandom a.tag",
            "dd.fandom a",
            "h5.fandoms a.tag",
            "h5.fandoms a",
            ".fandoms a.tag",
        ],
    ));
    let raw_tags = unique(texts_multi(
        doc,
        &[
            "dd.relationship a.tag",
            "dd.character a.tag",
            "dd.freeform a.tag",
            "dd.tags a.tag",
            "ul.tags li a.tag",
            "ul.tags a.tag",
        ],
    ));
    let (tags, tag_rating, tag_warnings, tag_category) = split_tags(raw_tags);
    let rating = first_text(doc, &["dd.rating a.tag", "dd.rating"]).or(tag_rating);
    let explicit_warnings = unique(texts(doc, &["dd.warning a.tag", "dd.warning a"]));
    let warnings = if explicit_warnings.is_empty() {
        tag_warnings
    } else {
        explicit_warnings
    };
    let category = first_text(doc, &["dd.category a.tag", "dd.category"]).or(tag_category);
    let summary = first_text(
        doc,
        &[
            "#summary blockquote.userstuff",
            "#summary .userstuff",
            "blockquote.summary",
            "#summary blockquote",
            ".summary blockquote",
        ],
    )
    .map(|value| truncate_chars(&value, MAX_SUMMARY_CHARS));
    let words = first_text(doc, &["dd.words", "dl.stats dd.words"])
        .and_then(|text| first_int(&text))
        .unwrap_or(0);
    let kudos = first_text(doc, &["dd.kudos", "dl.stats dd.kudos"])
        .and_then(|text| first_int(&text))
        .unwrap_or(0);
    let updated_at = first_text(doc, &["dd.status", "dd.updated", "dd.published"]);
    let language = first_text(doc, &["dd.language"]);

    let chapters = chapter_links(doc, ao3_id);
    let parsed_chapter_count =
        first_text(doc, &["dd.chapters", "dl.stats dd.chapters"]).and_then(|text| first_int(&text));
    let chapter_count = if chapters.is_empty() {
        parsed_chapter_count.unwrap_or(1).max(1)
    } else {
        parsed_chapter_count
            .unwrap_or(0)
            .max(i64::try_from(chapters.len()).unwrap_or(1))
    };

    let work = Ao3WorkCard {
        ao3_id: ao3_id.to_owned(),
        title,
        authors,
        fandoms,
        tags,
        summary,
        words,
        chapters: chapter_count,
        kudos,
        rating,
        warnings,
        category,
        updated_at,
        local_work_id: None,
    };
    Ok(ParsedWorkPage {
        work,
        chapters,
        language,
    })
}

fn chapter_links(doc: &Html, ao3_id: &str) -> Vec<ChapterLink> {
    let mut links: Vec<ChapterLink> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let specific_prefix = format!("/works/{ao3_id}/chapters/");
    let all_anchors = select_all(doc, "a[href*=\"/chapters/\"]");
    for only_specific in [true, false] {
        for anchor in &all_anchors {
            let Some(href) = anchor.value().attr("href") else {
                continue;
            };
            if only_specific && !href.contains(&specific_prefix) {
                continue;
            }
            let Some(chapter_ref) = chapter_ref_from_href(href) else {
                continue;
            };
            if seen.contains(&chapter_ref) {
                continue;
            }
            let raw_title = text_of(anchor);
            let title = strip_leading_number(&raw_title);
            let title = if title.is_empty() {
                format!("Chapter {}", links.len() + 1)
            } else {
                title
            };
            seen.push(chapter_ref.clone());
            links.push(ChapterLink { title, chapter_ref });
        }
        if !links.is_empty() {
            break;
        }
    }
    // `<select id="selected_id"><option value="/works/123/chapters/456">1. Title</option>`
    if links.is_empty() {
        for option in select_all(doc, "select#selected_id option") {
            let Some(value) = option.value().attr("value") else {
                continue;
            };
            let Some(chapter_ref) = chapter_ref_from_href(value) else {
                continue;
            };
            if seen.contains(&chapter_ref) {
                continue;
            }
            let raw_title = text_of(&option);
            let title = strip_leading_number(&raw_title);
            let title = if title.is_empty() {
                format!("Chapter {}", links.len() + 1)
            } else {
                title
            };
            seen.push(chapter_ref.clone());
            links.push(ChapterLink { title, chapter_ref });
        }
    }
    links
}

fn chapter_ref_from_href(href: &str) -> Option<String> {
    let index = href.find("/chapters/")?;
    let rest = &href[index + "/chapters/".len()..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let raw = &rest[..end];
    if raw.is_empty()
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(raw.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_chapter_page;

    const WORK_HTML: &str = r#"
    <html><body>
      <h2 class="title heading">The Long Way Home</h2>
      <h3 class="byline heading"><a rel="author" href="/users/alice">alice</a></h3>
      <dl class="work meta group">
        <dt class="rating">Rating:</dt><dd class="rating"><a class="tag" href="/tags/Teen">Teen And Up Audiences</a></dd>
        <dt class="warning">Warnings:</dt><dd class="warning"><a class="tag" href="/tags/No%20Archive">No Archive Warnings Apply</a></dd>
        <dt class="category">Category:</dt><dd class="category"><a class="tag" href="/tags/M-M">M/M</a></dd>
        <dt class="fandom">Fandoms:</dt>
        <dd class="fandom"><a class="tag" href="/tags/Original">Original Work</a></dd>
        <dt class="relationship">Relationships:</dt><dd class="relationship"><a class="tag" href="/tags/Alice">Alice &amp; Bob</a></dd>
        <dt class="freeform">Additional Tags:</dt>
        <dd class="freeform"><a class="tag" href="/tags/Fluff">Fluff</a></dd>
        <dt class="language">Language:</dt><dd class="language">English</dd>
        <dt class="words">Words:</dt><dd class="words">12,345</dd>
        <dt class="chapters">Chapters:</dt><dd class="chapters">3/10</dd>
        <dt class="kudos">Kudos:</dt><dd class="kudos">42</dd>
        <dt class="status">Updated:</dt><dd class="status">2024-05-01</dd>
      </dl>
      <div id="summary" class="summary module">
        <h3 class="heading">Summary:</h3>
        <blockquote class="userstuff"><p>A quiet story about coming back.</p></blockquote>
      </div>
      <div id="chapter_index">
        <ul>
          <li><a href="/works/555/chapters/1">1. The Departure</a></li>
          <li><a href="/works/555/chapters/2">2. The Return</a></li>
          <li><a href="/works/555/chapters/3">3. Home</a></li>
        </ul>
      </div>
    </body></html>
    "#;

    const SINGLE_CHAPTER_WORK: &str = r#"
    <html><body>
      <h2 class="title heading">Single Work</h2>
      <h3 class="byline heading"><a rel="author" href="/users/carol">carol</a></h3>
      <div id="workskin"><div class="userstuff"><p>Only one chapter here.</p></div></div>
    </body></html>
    "#;

    #[test]
    fn work_page_parses_metadata_and_chapters() {
        let page = parse_work_page(WORK_HTML, "555").expect("work page");
        assert_eq!(page.work.ao3_id, "555");
        assert_eq!(page.work.title, "The Long Way Home");
        assert_eq!(page.work.authors, vec!["alice"]);
        assert_eq!(page.work.fandoms, vec!["Original Work"]);
        assert_eq!(page.work.tags, vec!["Alice & Bob", "Fluff"]);
        assert_eq!(page.work.rating.as_deref(), Some("Teen And Up Audiences"));
        assert_eq!(page.work.warnings, vec!["No Archive Warnings Apply"]);
        assert_eq!(page.work.category.as_deref(), Some("M/M"));
        assert_eq!(page.work.words, 12345);
        assert_eq!(page.work.chapters, 3);
        assert_eq!(page.work.kudos, 42);
        assert_eq!(page.work.updated_at.as_deref(), Some("2024-05-01"));
        assert_eq!(
            page.work.summary.as_deref(),
            Some("A quiet story about coming back.")
        );
        assert_eq!(page.language.as_deref(), Some("English"));
        assert_eq!(page.chapters.len(), 3);
        assert_eq!(page.chapters[0].chapter_ref, "1");
        assert_eq!(page.chapters[0].title, "The Departure");
        assert_eq!(page.chapters[2].title, "Home");
    }

    #[test]
    fn work_page_single_chapter_has_no_links_and_work_page_content_parses() {
        let page = parse_work_page(SINGLE_CHAPTER_WORK, "777").expect("single work");
        assert!(page.chapters.is_empty());
        assert_eq!(page.work.title, "Single Work");
        assert_eq!(page.work.chapters, 1);
        assert_eq!(page.work.authors, vec!["carol"]);
        let chapter = parse_chapter_page(SINGLE_CHAPTER_WORK, "777", "0").expect("content");
        assert_eq!(chapter.title, "Single Work");
        assert!(chapter.html.contains("Only one chapter here."));
        assert_eq!(chapter.word_count, 4);
    }

    #[test]
    fn errors_on_missing_title() {
        assert_eq!(
            parse_work_page("<html></html>", "1"),
            Err(ParseError::MissingTitle)
        );
    }

    #[test]
    fn alternate_work_page_shapes_are_tolerated() {
        let html = r#"
        <html><body>
          <h1 class="title">Alt Shape</h1>
          <a rel="author" href="/users/dan">dan</a>
          <h5 class="fandoms"><a class="tag">Alt Fandom</a></h5>
          <select id="selected_id">
            <option value="/works/42/chapters/7">1. First</option>
            <option value="/works/42/chapters/8">2. Second</option>
          </select>
          <div id="workskin"><div class="userstuff"><p>hello</p></div></div>
        </body></html>"#;
        let page = parse_work_page(html, "42").expect("alt page");
        assert_eq!(page.work.title, "Alt Shape");
        assert_eq!(page.work.authors, vec!["dan"]);
        assert_eq!(page.work.fandoms, vec!["Alt Fandom"]);
        assert_eq!(page.chapters.len(), 2);
        assert_eq!(page.chapters[0].chapter_ref, "7");
        assert_eq!(page.chapters[0].title, "First");
        assert_eq!(page.chapters[1].title, "Second");
        let chapter = parse_chapter_page(html, "42", "7").expect("alt content");
        assert!(chapter.html.contains("<p>hello</p>"));
    }

    #[test]
    fn chapter_ref_helpers() {
        assert_eq!(
            chapter_ref_from_href("/works/1/chapters/456"),
            Some("456".to_owned())
        );
        assert_eq!(
            chapter_ref_from_href("https://archiveofourown.org/works/1/chapters/456?view=1"),
            Some("456".to_owned())
        );
        assert_eq!(chapter_ref_from_href("/works/1/chapters/"), None);
        assert_eq!(chapter_ref_from_href("/works/1/chapters/../x"), None);
        assert_eq!(chapter_ref_from_href("/works/1/"), None);
    }
}
