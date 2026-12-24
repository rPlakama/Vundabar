//! NFO/probe/filename metadata resolution for one Watch media file
//! (`NFO > probe > filename` precedence, series-level fallback for episodes).

use std::path::Path;

use vundabar_metadata::nfo::{NfoData, parse_nfo};
use vundabar_probe::{ProbeOutput, normalize_for_compare, sort_title};

use crate::watch::scanner_taxonomy::{ResolvedPerson, people_from_nfo, prefer_people};

pub(crate) const MAX_NFO_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) struct SeriesMeta {
    pub(crate) title: String,
    pub(crate) sort_title: String,
    pub(crate) year: Option<i32>,
    pub(crate) overview: Option<String>,
    pub(crate) rating: Option<f32>,
}

pub(crate) struct Resolved {
    pub(crate) kind: &'static str,
    pub(crate) series: Option<SeriesMeta>,
    pub(crate) title: String,
    pub(crate) sort_title: String,
    pub(crate) year: Option<i32>,
    pub(crate) season_number: Option<i32>,
    pub(crate) episode_number: Option<i32>,
    pub(crate) overview: Option<String>,
    pub(crate) rating: Option<f32>,
    pub(crate) genres: Vec<String>,
    pub(crate) tags: Vec<String>,
    pub(crate) studios: Vec<String>,
    pub(crate) people: Vec<ResolvedPerson>,
}

/// Read + parse a sibling NFO (bounded size; `None` when absent/unreadable).
pub(crate) async fn read_optional_nfo(path: &Path) -> Option<NfoData> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if !meta.is_file() || meta.len() > MAX_NFO_BYTES {
        return None;
    }
    let bytes = tokio::fs::read(path).await.ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(parse_nfo(&text))
}

/// Probe title is a useful episode title only when it is not just the
/// "Series S01E01" container title (fixture E01 carries that pattern).
fn useful_probe_episode_title(
    probe: &ProbeOutput,
    series_title: &str,
    season: i32,
    episode: i32,
) -> Option<String> {
    let title = probe.title.as_deref()?.trim();
    if title.is_empty() {
        return None;
    }
    let lower = title.to_ascii_lowercase();
    if lower.contains(&format!("s{season:02}e{episode:02}")) {
        return None;
    }
    if normalize_for_compare(title) == normalize_for_compare(series_title) {
        return None;
    }
    Some(title.to_owned())
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// Resolve metadata for a film (`NFO > probe > filename`).
pub(crate) fn resolve_film(parsed: &vundabar_probe::ParsedEntry, probe: &ProbeOutput, nfo: Option<&NfoData>) -> Resolved {
    let nfo_title = nfo.and_then(|n| non_empty(n.title.clone()));
    let probe_title = non_empty(probe.title.clone());
    let parsed_title = non_empty(Some(parsed.title.clone()));
    let title = nfo_title
        .or(probe_title)
        .or(parsed_title)
        .unwrap_or_else(|| "Untitled".to_owned());
    let year = nfo
        .and_then(|n| n.year)
        .or(parsed.year);
    let overview = nfo.and_then(|n| n.overview().map(str::to_owned));
    let rating = nfo.and_then(|n| n.rating);
    let genres = nfo.map(|n| n.genres.clone()).unwrap_or_default();
    let tags = nfo.map(|n| n.tags.clone()).unwrap_or_default();
    let studios = nfo.map(|n| n.studios.clone()).unwrap_or_default();
    let people = nfo.map(people_from_nfo).unwrap_or_default();
    Resolved {
        kind: "film",
        series: None,
        sort_title: sort_title(&title),
        title,
        year,
        season_number: None,
        episode_number: None,
        overview,
        rating,
        genres,
        tags,
        studios,
        people,
    }
}

/// Resolve metadata for an episode (`episode NFO > series NFO > probe > filename`).
pub(crate) fn resolve_episode(
    parsed: &vundabar_probe::ParsedEntry,
    probe: &ProbeOutput,
    episode_nfo: Option<&NfoData>,
    series_nfo: Option<&NfoData>,
) -> Resolved {
    let season = parsed.season_number.unwrap_or(1);
    let episode = parsed.episode_number.unwrap_or(1);
    let naming_series_title = parsed
        .series_title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "Unknown Series".to_owned());
    let series_title = series_nfo
        .and_then(|n| non_empty(n.title.clone()))
        .unwrap_or(naming_series_title);
    let series_sort = sort_title(&series_title);
    let series_year = series_nfo.and_then(|n| n.year).or(parsed.year);
    let series_overview = series_nfo
        .and_then(|n| n.overview().map(str::to_owned))
        .filter(|text| !text.is_empty());
    let series_rating = series_nfo.and_then(|n| n.rating);

    let fallback_title = match parsed.episode_end {
        Some(end) if end != episode => format!("Episodes {episode}–{end}"),
        _ => format!("Episode {episode}"),
    };
    let title = episode_nfo
        .and_then(|n| non_empty(n.title.clone()))
        .or_else(|| useful_probe_episode_title(probe, &series_title, season, episode))
        .or_else(|| non_empty(Some(parsed.title.clone())))
        .unwrap_or(fallback_title);

    let year = episode_nfo
        .and_then(|n| n.year)
        .or(parsed.year)
        .or(series_year);
    let overview = episode_nfo
        .and_then(|n| n.overview().map(str::to_owned))
        .filter(|text| !text.is_empty())
        .or_else(|| series_overview.clone());
    let rating = episode_nfo.and_then(|n| n.rating).or(series_rating);

    let pick_list = |primary: Option<Vec<String>>, fallback: Option<Vec<String>>| -> Vec<String> {
        match primary {
            Some(list) if !list.is_empty() => list,
            _ => fallback.unwrap_or_default(),
        }
    };
    let genres = pick_list(
        episode_nfo.map(|n| n.genres.clone()),
        series_nfo.map(|n| n.genres.clone()),
    );
    let tags = pick_list(
        episode_nfo.map(|n| n.tags.clone()),
        series_nfo.map(|n| n.tags.clone()),
    );
    let studios = pick_list(
        episode_nfo.map(|n| n.studios.clone()),
        series_nfo.map(|n| n.studios.clone()),
    );
    let episode_people = episode_nfo.map(people_from_nfo).unwrap_or_default();
    let series_people = series_nfo.map(people_from_nfo).unwrap_or_default();
    let people = prefer_people(episode_people, series_people);

    let item_sort = format!("{series_sort} {season:04} {episode:04}");
    Resolved {
        kind: "episode",
        series: Some(SeriesMeta {
            sort_title: series_sort,
            title: series_title,
            year: series_year,
            overview: series_overview,
            rating: series_rating,
        }),
        title,
        sort_title: item_sort,
        year,
        season_number: Some(season),
        episode_number: Some(episode),
        overview,
        rating,
        genres,
        tags,
        studios,
        people,
    }
}
