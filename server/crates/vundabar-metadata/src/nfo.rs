//! Tolerant NFO XML parser for Watch metadata (`movie.nfo`, `tvshow.nfo`,
//! per-episode `<filename>.nfo`).
//!
//! NFO files are hand-edited XML in the wild: unknown tags, missing closing
//! tags, Kodi/Jellyfin extensions and HTML entities are common. [`parse_nfo`]
//! never fails and never panics — it keeps everything it understood before an
//! error and ignores unknown elements. No filesystem or network access happens
//! here; callers read the file through `spawn_blocking` and pass the text.

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesEnd, BytesStart, Event};

/// Root element kind of an NFO document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NfoRoot {
    #[default]
    Unknown,
    Movie,
    TvShow,
    Episode,
}

impl NfoRoot {
    /// Map a root element name (`movie`, `tvshow`, `episodedetails`).
    #[must_use]
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "movie" => Self::Movie,
            "tvshow" => Self::TvShow,
            "episodedetails" => Self::Episode,
            _ => Self::Unknown,
        }
    }
}

/// One `<actor>` entry (`<name>` + optional `<role>`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NfoActor {
    pub name: String,
    pub role: Option<String>,
    pub ordering: i64,
}

/// Parsed NFO metadata. Every field is optional because hand-written NFOs
/// routinely omit most tags.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NfoData {
    pub root: NfoRoot,
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub sort_title: Option<String>,
    pub year: Option<i32>,
    /// Long description (`<plot>` / `<outline>`).
    pub plot: Option<String>,
    pub outline: Option<String>,
    pub rating: Option<f32>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub studios: Vec<String>,
    pub actors: Vec<NfoActor>,
    pub directors: Vec<String>,
    /// Writers (`<credits>`).
    pub credits: Vec<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub aired: Option<String>,
}

impl NfoData {
    /// Best available description: `<plot>` then `<outline>`.
    #[must_use]
    pub fn overview(&self) -> Option<&str> {
        self.plot
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.outline.as_deref().filter(|s| !s.trim().is_empty()))
    }

    /// Whether any metadata field was recognised.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.original_title.is_none()
            && self.year.is_none()
            && self.overview().is_none()
            && self.rating.is_none()
            && self.genres.is_empty()
            && self.tags.is_empty()
            && self.studios.is_empty()
            && self.actors.is_empty()
            && self.directors.is_empty()
            && self.credits.is_empty()
    }
}

/// Parse NFO XML text. Tolerant: malformed markup stops collection and returns
/// whatever was parsed so far.
#[must_use]
pub fn parse_nfo(xml: &str) -> NfoData {
    let mut data = NfoData::default();
    // Text is trimmed per field on `End` so entity boundaries (`Pilot &amp; More`)
    // keep their surrounding spaces.
    let mut reader = Reader::from_str(xml);

    let mut stack: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut actor: Option<NfoActor> = None;
    let mut root_seen = false;

    loop {
        match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(Event::Start(start)) => {
                let name = start_name(&start);
                if !root_seen {
                    root_seen = true;
                    data.root = NfoRoot::parse(&name);
                }
                if name == "actor" && stack.len() == 1 && actor.is_none() {
                    actor = Some(NfoActor {
                        name: String::new(),
                        role: None,
                        ordering: data.actors.len() as i64,
                    });
                }
                stack.push(name);
                text.clear();
            }
            Ok(Event::Empty(start)) => {
                let name = start_name(&start);
                if !root_seen {
                    root_seen = true;
                    data.root = NfoRoot::parse(&name);
                }
            }
            Ok(Event::Text(chunk)) => {
                if stack.is_empty() {
                    continue;
                }
                if text.len() < MAX_FIELD_BYTES {
                    text.push_str(&chunk.xml_content(XmlVersion::Implicit1_0));
                }
            }
            Ok(Event::CData(chunk)) => {
                if stack.is_empty() {
                    continue;
                }
                if text.len() < MAX_FIELD_BYTES {
                    text.push_str(&chunk);
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if stack.is_empty() {
                    continue;
                }
                let resolved = resolve_reference(&reference);
                if text.len() < MAX_FIELD_BYTES {
                    text.push_str(&resolved);
                }
            }
            Ok(Event::End(end)) => {
                let name = end_name(&end);
                let value = text.trim().to_owned();
                text.clear();
                let matched = stack.pop().as_deref() == Some(name.as_str());
                if !matched {
                    // Tolerant recovery: unwind to the matching open element.
                    while let Some(open) = stack.pop() {
                        if open == name {
                            break;
                        }
                    }
                    continue;
                }
                let parent = stack.last().map(String::as_str);
                let in_actor = parent == Some("actor");
                if in_actor || name == "actor" {
                    let current = actor.get_or_insert_with(NfoActor::default);
                    match name.as_str() {
                        "name" if in_actor => current.name = collapse_whitespace(&value),
                        "role" if in_actor => {
                            let role = collapse_whitespace(&value);
                            current.role = (!role.is_empty()).then_some(role);
                        }
                        "ordering" if in_actor => {
                            if let Ok(order) = value.parse::<i64>() {
                                current.ordering = order;
                            }
                        }
                        "actor" => {
                            let finished = actor.take().unwrap_or_default();
                            let actor_name = collapse_whitespace(&finished.name);
                            if !actor_name.is_empty() {
                                data.actors.push(NfoActor {
                                    name: actor_name,
                                    role: finished.role.filter(|r| !r.is_empty()),
                                    ordering: finished.ordering,
                                });
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                // `<ratings><rating><value>8.1</value></rating></ratings>`
                if name == "value"
                    && parent == Some("rating")
                    && stack.len() >= 3
                    && stack.get(stack.len() - 2).map(String::as_str) == Some("ratings")
                {
                    if let Ok(score) = value.parse::<f32>() {
                        data.rating.get_or_insert(score);
                    }
                    continue;
                }
                // Root-level scalar fields only (ignore nested `<set><name>` etc.).
                if stack.len() != 1 {
                    continue;
                }
                match name.as_str() {
                    "title" => set_text(&mut data.title, &value),
                    "originaltitle" => set_text(&mut data.original_title, &value),
                    "sorttitle" => set_text(&mut data.sort_title, &value),
                    "year" => set_year(&mut data.year, &value),
                    "plot" => set_plot(&mut data.plot, &value),
                    "outline" => set_plot(&mut data.outline, &value),
                    "rating" => {
                        if let Ok(score) = value.parse::<f32>() {
                            data.rating.get_or_insert(score);
                        }
                    }
                    "genre" => push_unique(&mut data.genres, &collapse_whitespace(&value)),
                    "tag" => push_unique(&mut data.tags, &collapse_whitespace(&value)),
                    "studio" => push_unique(&mut data.studios, &collapse_whitespace(&value)),
                    "director" => push_unique(&mut data.directors, &collapse_whitespace(&value)),
                    "credits" => push_unique(&mut data.credits, &collapse_whitespace(&value)),
                    "season" => {
                        if let Ok(number) = value.parse::<i32>() {
                            data.season.get_or_insert(number);
                        }
                    }
                    "episode" => {
                        if let Ok(number) = value.parse::<i32>() {
                            data.episode.get_or_insert(number);
                        }
                    }
                    "aired" | "premiered" | "releasedate" => set_text(&mut data.aired, &value),
                    _ => {}
                }
            }
            Ok(_) => {}
        }
    }
    data
}

/// Upper bound for a single text field to keep pathological NFOs harmless.
const MAX_FIELD_BYTES: usize = 64 * 1024;

fn start_name(event: &BytesStart<'_>) -> String {
    local_name(event.local_name().as_ref())
}

fn end_name(event: &BytesEnd<'_>) -> String {
    local_name(event.local_name().as_ref())
}

fn local_name(raw: &str) -> String {
    let local = raw.rsplit(':').next().unwrap_or(raw);
    local.trim().to_ascii_lowercase()
}

fn resolve_reference(reference: &quick_xml::events::BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = reference.resolve_char_ref() {
        return ch.to_string();
    }
    let name = reference.trim();
    match name {
        "amp" => "&".to_owned(),
        "lt" => "<".to_owned(),
        "gt" => ">".to_owned(),
        "quot" => "\"".to_owned(),
        "apos" => "'".to_owned(),
        "nbsp" => " ".to_owned(),
        other => format!("&{other};"),
    }
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn set_text(slot: &mut Option<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    if slot.is_none() {
        *slot = Some(collapse_whitespace(value));
    }
}

fn set_plot(slot: &mut Option<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    if slot.is_none() {
        *slot = Some(value.to_owned());
    }
}

fn set_year(slot: &mut Option<i32>, value: &str) {
    if slot.is_none()
        && let Ok(year) = value.parse::<i32>()
        && (1880..=2100).contains(&year)
    {
        *slot = Some(year);
    }
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        list.push(value.to_owned());
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture(rel: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures/watch-library")
            .join(rel);
        std::fs::read_to_string(&path).expect("read nfo fixture")
    }

    #[test]
    fn parses_fixture_movie_nfo() {
        let data = parse_nfo(&fixture("Films/Test Film (2020)/Test Film (2020).nfo"));
        assert_eq!(data.root, NfoRoot::Movie);
        assert_eq!(data.title.as_deref(), Some("Test Film"));
        assert_eq!(data.year, Some(2020));
        assert_eq!(
            data.overview(),
            Some(
                "A tiny deterministic film used to exercise Vundabar's Watch pipeline: scanning, probing, NFO parsing, artwork and playback."
            )
        );
        assert_eq!(data.genres, vec!["Drama", "Sci-Fi"]);
        assert_eq!(data.tags, vec!["fixture", "sci-fi"]);
        assert_eq!(data.studios, vec!["Fixture Studio"]);
        assert_eq!(
            data.actors,
            vec![NfoActor {
                name: "Ada Actor".into(),
                role: Some("Lead".into()),
                ordering: 0
            }]
        );
        assert_eq!(data.directors, vec!["Dana Director"]);
        assert!(data.credits.is_empty());
        assert_eq!(data.rating, Some(7.5));
        assert!(!data.is_empty());
    }

    #[test]
    fn parses_fixture_tvshow_nfo() {
        let data = parse_nfo(&fixture("Series/Test Show/tvshow.nfo"));
        assert_eq!(data.root, NfoRoot::TvShow);
        assert_eq!(data.title.as_deref(), Some("Test Show"));
        assert_eq!(data.year, Some(2021));
        assert_eq!(data.genres, vec!["Drama"]);
        assert_eq!(data.tags, vec!["fixture"]);
        assert_eq!(data.studios, vec!["Fixture Studio"]);
        assert!(data.overview().is_some());
        assert!(data.actors.is_empty());
        assert_eq!(data.rating, None);
    }

    #[test]
    fn parses_episode_nfo_with_people_and_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<episodedetails>
  <title>Pilot &amp; More</title>
  <originaltitle>Original</originaltitle>
  <season>2</season>
  <episode>5</episode>
  <aired>2021-04-01</aired>
  <plot><![CDATA[A <b>bold</b> plot & plot]]></plot>
  <rating>8.25</rating>
  <genre>Drama</genre>
  <genre>drama</genre>
  <tag>fixture</tag>
  <studio>Studio &amp; Co</studio>
  <director>Dana Director</director>
  <credits>Casey Writer</credits>
  <actor><name>Ada Actor</name><role>Lead</role><ordering>1</ordering></actor>
  <actor><name>Bob Actor</name></actor>
</episodedetails>"#;
        let data = parse_nfo(xml);
        assert_eq!(data.root, NfoRoot::Episode);
        assert_eq!(data.title.as_deref(), Some("Pilot & More"));
        assert_eq!(data.original_title.as_deref(), Some("Original"));
        assert_eq!(data.season, Some(2));
        assert_eq!(data.episode, Some(5));
        assert_eq!(data.aired.as_deref(), Some("2021-04-01"));
        assert_eq!(data.plot.as_deref(), Some("A <b>bold</b> plot & plot"));
        assert_eq!(data.rating, Some(8.25));
        assert_eq!(data.genres, vec!["Drama"]);
        assert_eq!(data.studios, vec!["Studio & Co"]);
        assert_eq!(data.directors, vec!["Dana Director"]);
        assert_eq!(data.credits, vec!["Casey Writer"]);
        assert_eq!(data.actors.len(), 2);
        assert_eq!(data.actors[0].name, "Ada Actor");
        assert_eq!(data.actors[0].role.as_deref(), Some("Lead"));
        assert_eq!(data.actors[0].ordering, 1);
        assert_eq!(data.actors[1].name, "Bob Actor");
        assert_eq!(data.actors[1].role, None);
    }

    #[test]
    fn parses_nested_ratings_and_numeric_entities() {
        let xml = r#"<movie>
            <title>Rated &#38; Ranked</title>
            <ratings><rating name="imdb"><value>8.1</value><votes>10</votes></rating></ratings>
            <set><name>Collection</name><overview>ignored</overview></set>
            <outline>Short outline</outline>
        </movie>"#;
        let data = parse_nfo(xml);
        assert_eq!(data.root, NfoRoot::Movie);
        assert_eq!(data.title.as_deref(), Some("Rated & Ranked"));
        assert_eq!(data.rating, Some(8.1));
        assert_eq!(data.overview(), Some("Short outline"));
    }

    #[test]
    fn tolerates_malformed_and_empty_input() {
        assert_eq!(parse_nfo(""), NfoData::default());
        assert_eq!(parse_nfo("not xml at all"), NfoData::default());
        let truncated = parse_nfo("<movie><title>Half</title><year>2020</year><plot>unterminated");
        assert_eq!(truncated.root, NfoRoot::Movie);
        assert_eq!(truncated.title.as_deref(), Some("Half"));
        assert_eq!(truncated.year, Some(2020));

        let mismatched = parse_nfo("<movie><title>Ok</title><genre>Drama</movie>");
        assert_eq!(mismatched.title.as_deref(), Some("Ok"));

        let unknown = parse_nfo("<musicvideo><title>Clip</title></musicvideo>");
        assert_eq!(unknown.root, NfoRoot::Unknown);
        assert_eq!(unknown.title.as_deref(), Some("Clip"));
    }

    #[test]
    fn ignores_out_of_range_years_and_blank_fields() {
        let data = parse_nfo("<movie><title>  </title><year>9999</year><genre></genre></movie>");
        assert_eq!(data.title, None);
        assert_eq!(data.year, None);
        assert!(data.genres.is_empty());
        assert!(data.is_empty());
    }
}
