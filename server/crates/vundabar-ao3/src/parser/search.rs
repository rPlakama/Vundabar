//! Parsing for AO3 `/works/search` result lists.

use scraper::{ElementRef, Html};
use vundabar_types::Ao3WorkCard;

use super::helpers::{
    MAX_SEARCH_SUMMARY_CHARS, first_int, first_text_in, select_all, split_tags,
    strip_leading_label, texts_in, truncate_chars, unique, with_selector,
};

/// Parse the AO3 `/works/search` result list into work cards (tolerant: an
/// unparseable item is skipped, never fatal).
#[must_use]
pub fn parse_search_results(html: &str) -> Vec<Ao3WorkCard> {
    let doc = Html::parse_document(html);
    parse_search_results_doc(&doc)
}

/// Parse an already-parsed AO3 listing document into work cards.
pub(crate) fn parse_search_results_doc(doc: &Html) -> Vec<Ao3WorkCard> {
    let items = search_items(doc);
    let mut out: Vec<Ao3WorkCard> = Vec::new();
    for item in &items {
        if let Some(card) = parse_search_item(item)
            && !out.iter().any(|existing| existing.ao3_id == card.ao3_id)
        {
            out.push(card);
        }
    }
    out
}

/// Extract a numeric AO3 work id from a `/works/<id>` href.
#[must_use]
pub fn work_id_from_href(href: &str) -> Option<String> {
    let index = href.find("/works/")?;
    let rest = &href[index + "/works/".len()..];
    let id: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if id.is_empty() { None } else { Some(id) }
}

fn search_items(doc: &Html) -> Vec<ElementRef<'_>> {
    for css in [
        "li[class*=\"work-\"]",
        "li.blurb",
        "li.work",
        "article.work",
    ] {
        let items = select_all(doc, css);
        if !items.is_empty() {
            return items;
        }
    }
    Vec::new()
}

fn parse_search_item(item: &ElementRef<'_>) -> Option<Ao3WorkCard> {
    let ao3_id = work_id_from_item(item)?;
    let title = first_text_in(
        item,
        &[
            "h4.heading a",
            "h4.heading",
            "a[href*=\"/works/\"]",
            ".title a",
            ".title",
        ],
    )?;
    let authors = unique(texts_in(
        item,
        &[
            "a[rel=\"author\"]",
            "h4.heading a[href*=\"/users/\"]",
            ".authors a",
        ],
    ));
    let fandoms = unique(texts_in(
        item,
        &[
            "h5.fandoms a.tag",
            "h5.fandoms a",
            ".fandoms a.tag",
            ".fandoms a",
        ],
    ));
    let raw_tags = unique(texts_in(
        item,
        &[
            "ul.tags li a.tag",
            "ul.tags a.tag",
            "ul.tags a",
            "li.tags a",
            ".tags a.tag",
        ],
    ));
    let (tags, tag_rating, tag_warnings, tag_category) = split_tags(raw_tags);
    let rating = first_text_in(item, &["span.rating", ".rating", "a.rating"])
        .or(tag_rating)
        .map(|value| strip_leading_label(&value, "Rating:"));
    let explicit_warnings = unique(texts_in(
        item,
        &["a.warnings", ".warnings a.tag", ".warnings a"],
    ));
    let warnings = if explicit_warnings.is_empty() {
        tag_warnings
    } else {
        explicit_warnings
    };
    let category = first_text_in(item, &["a.category", ".category a.tag", ".category a"])
        .or(tag_category)
        .map(|value| strip_leading_label(&value, "Category:"));
    let summary = first_text_in(
        item,
        &["blockquote.userstuff", "blockquote.summary", "blockquote"],
    )
    .map(|value| truncate_chars(&value, MAX_SEARCH_SUMMARY_CHARS));
    let words = first_text_in(item, &["dd.words"])
        .and_then(|text| first_int(&text))
        .unwrap_or(0);
    let chapters = first_text_in(item, &["dd.chapters"])
        .and_then(|text| first_int(&text))
        .unwrap_or(0);
    let kudos = first_text_in(item, &["dd.kudos"])
        .and_then(|text| first_int(&text))
        .unwrap_or(0);
    let updated_at = first_text_in(item, &["dd.status", "dd.updated", "dd.published"]);

    Some(Ao3WorkCard {
        ao3_id,
        title,
        authors,
        fandoms,
        tags,
        summary,
        words,
        chapters,
        kudos,
        rating,
        warnings,
        category,
        updated_at,
        local_work_id: None,
    })
}

fn work_id_from_item(item: &ElementRef<'_>) -> Option<String> {
    if let Some(class) = item.value().attr("class") {
        for token in class.split_whitespace() {
            if let Some(id) = token.strip_prefix("work-")
                && !id.is_empty()
                && id.chars().all(|c| c.is_ascii_digit())
            {
                return Some(id.to_owned());
            }
        }
    }
    if let Some(id_attr) = item.value().attr("id")
        && let Some(id) = id_attr.strip_prefix("work_")
        && !id.is_empty()
        && id.chars().all(|c| c.is_ascii_digit())
    {
        return Some(id.to_owned());
    }
    with_selector("a[href*=\"/works/\"]", |sel| {
        for link in item.select(sel) {
            if let Some(href) = link.value().attr("href")
                && let Some(id) = work_id_from_href(href)
            {
                return Some(id);
            }
        }
        None
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH_HTML: &str = r#"
    <html><body>
      <ol class="work index group">
        <li id="work_100" class="work-100 work blurb group" role="article">
          <div class="header module">
            <h4 class="heading">
              <a href="/works/100">The Long Way Home</a>
            </h4>
            <h5 class="fandoms heading">
              <span class="landmark">Fandoms:</span>
              <a class="tag" href="/tags/Original%20Work">Original Work</a>
            </h5>
            <a rel="author" href="/users/alice">alice</a>
            <a rel="author" href="/users/bob">bob</a>
          </div>
          <blockquote class="userstuff summary">
            <p>A quiet story about coming back.</p>
          </blockquote>
          <ul class="tags commas">
            <li><a class="tag" href="/tags/Fluff">Fluff</a></li>
            <li><a class="tag" href="/tags/Angst">Angst</a></li>
            <li><a class="tag" href="/tags/Teen%20And%20Up%20Audiences">Teen And Up Audiences</a></li>
            <li><a class="tag" href="/tags/No%20Archive%20Warnings%20Apply">No Archive Warnings Apply</a></li>
            <li><a class="tag" href="/tags/M-M">M/M</a></li>
          </ul>
          <dl class="stats">
            <dt class="language">Language:</dt><dd class="language">English</dd>
            <dt class="words">Words:</dt><dd class="words">12,345</dd>
            <dt class="chapters">Chapters:</dt><dd class="chapters">3/10</dd>
            <dt class="kudos">Kudos:</dt><dd class="kudos">42</dd>
            <dt class="status">Updated:</dt><dd class="status">2024-05-01</dd>
          </dl>
        </li>
        <li id="work_200" class="work-200 work blurb group" role="article">
          <div class="header module">
            <h4 class="heading"><a href="/works/200">Standalone Piece</a></h4>
          </div>
          <dl class="stats">
            <dt class="words">Words:</dt><dd class="words">900</dd>
          </dl>
        </li>
        <li class="work-300 work blurb group">
          <div class="header module"><h4 class="heading"><a href="/works/300">Third Work</a></h4></div>
        </li>
      </ol>
    </body></html>
    "#;

    #[test]
    fn search_results_parse_list_fields() {
        let cards = parse_search_results(SEARCH_HTML);
        assert_eq!(cards.len(), 3, "expected all three work items");
        let first = &cards[0];
        assert_eq!(first.ao3_id, "100");
        assert_eq!(first.title, "The Long Way Home");
        assert_eq!(first.authors, vec!["alice", "bob"]);
        assert_eq!(first.fandoms, vec!["Original Work"]);
        assert_eq!(first.tags, vec!["Fluff", "Angst"]);
        assert_eq!(first.rating.as_deref(), Some("Teen And Up Audiences"));
        assert_eq!(first.warnings, vec!["No Archive Warnings Apply"]);
        assert_eq!(first.category.as_deref(), Some("M/M"));
        assert_eq!(first.words, 12345);
        assert_eq!(first.chapters, 3);
        assert_eq!(first.kudos, 42);
        assert_eq!(first.updated_at.as_deref(), Some("2024-05-01"));
        assert_eq!(
            first.summary.as_deref(),
            Some("A quiet story about coming back.")
        );
        assert!(first.local_work_id.is_none());

        let second = &cards[1];
        assert_eq!(second.ao3_id, "200");
        assert_eq!(second.title, "Standalone Piece");
        assert_eq!(second.words, 900);
        assert_eq!(second.chapters, 0);
        assert_eq!(cards[2].ao3_id, "300");
    }

    #[test]
    fn search_results_tolerate_garbage_and_empty_pages() {
        assert!(parse_search_results("<html><body>no works here</body></html>").is_empty());
        assert!(parse_search_results("").is_empty());
        let weird = r#"<li class="work-9 work blurb"><h4 class="heading"><a href="/works/9">T</a></h4>
            <dl class="stats"><dt class="words">Words:</dt><dd class="words">oops</dd></dl></li>"#;
        let cards = parse_search_results(weird);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].ao3_id, "9");
        assert_eq!(cards[0].words, 0);
    }

    #[test]
    fn href_helper_extracts_work_id() {
        assert_eq!(work_id_from_href("/works/12345"), Some("12345".to_owned()));
        assert_eq!(
            work_id_from_href("https://archiveofourown.org/works/99?view_full_work=true"),
            Some("99".to_owned())
        );
        assert_eq!(work_id_from_href("/users/alice"), None);
        assert_eq!(work_id_from_href("/works/abc"), None);
    }
}
