//! Additional opt-in Watch metadata providers: TVMaze (keyless series),
//! Jikan / MyAnimeList v4 (keyless anime), and OMDb (API-key films & series).
//!
//! All network calls go through the caller's SSRF-safe `SafeHttpClient`;
//! URLs/API keys are never embedded in errors.

use serde_json::Value;
use url::Url;

use crate::http_safe::SafeHttpClient;
use crate::watch_providers::{MAX_RESULTS, ProviderCandidate, ProviderError, sanitize_http_error};

pub const IMDB_ENDPOINT: &str = "https://v3.sg.media-imdb.com";
pub const TVMAZE_ENDPOINT: &str = "https://api.tvmaze.com";
pub const OMDB_ENDPOINT: &str = "https://www.omdbapi.com";
pub const JIKAN_ENDPOINT: &str = "https://api.jikan.moe/v4";

pub(crate) async fn search_imdb(
    http: &SafeHttpClient,
    base_url: &str,
    query: &str,
    year: Option<i32>,
    is_series: bool,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let base = base_url.trim_end_matches('/');
    let mut url = Url::parse(&format!("{base}/suggestion/x/"))
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    let slug: String = query
        .trim()
        .chars()
        .filter(|c| !matches!(c, '/' | '?' | '#'))
        .collect();
    if slug.is_empty() {
        return Err(ProviderError::InvalidQuery);
    }
    url.path_segments_mut()
        .map_err(|_| ProviderError::InvalidConfig("base_url cannot be a base".to_owned()))?
        .pop_if_empty()
        .push(&format!("{slug}.json"));
    let response = http
        .get(url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    parse_imdb_search_bytes(&response.body, year, is_series)
}

pub fn parse_imdb_search(
    json: &str,
    year: Option<i32>,
    is_series: bool,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_imdb_search_bytes(json.as_bytes(), year, is_series)
}

pub(crate) fn parse_imdb_search_bytes(
    json: &[u8],
    year: Option<i32>,
    is_series: bool,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let parsed: Value =
        serde_json::from_slice(json).map_err(|err| ProviderError::Parse(err.to_string()))?;
    let Some(items) = parsed.get("d").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !id.starts_with("tt") {
            continue;
        }
        let qid = item
            .get("qid")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let entry_is_series = matches!(qid.as_str(), "tvseries" | "tvminiseries" | "tvepisode");
        if is_series && qid == "movie" {
            continue;
        }
        if !is_series && entry_is_series {
            continue;
        }
        let Some(title) = item.get("l").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if title.is_empty() {
            continue;
        }
        let item_year = item
            .get("y")
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok());
        let poster_url = item
            .get("i")
            .and_then(|img| img.get("imageUrl"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.starts_with("http"))
            .map(str::to_owned);
        let overview = item
            .get("s")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|cast| format!("Starring: {cast}"));
        out.push(ProviderCandidate {
            provider: "imdb".to_owned(),
            external_id: id.to_owned(),
            title: title.to_owned(),
            original_title: None,
            year: item_year,
            overview,
            poster_url,
            backdrop_url: None,
            rating: None,
            genres: Vec::new(),
        });
        if out.len() >= MAX_RESULTS {
            break;
        }
    }
    if let Some(target_year) = year {
        out.sort_by_key(|c| i32::from(c.year != Some(target_year)));
    }
    Ok(out)
}

pub(crate) async fn lookup_tvmaze_by_imdb(
    http: &SafeHttpClient,
    base_url: &str,
    imdb_id: &str,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let mut url = Url::parse(&format!("{base_url}/lookup/shows"))
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    url.query_pairs_mut().append_pair("imdb", imdb_id);
    let response = http
        .get(url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if response.status == 404 {
        return Ok(Vec::new());
    }
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    let show: Value = serde_json::from_slice(&response.body)
        .map_err(|err| ProviderError::Parse(format!("invalid TVMaze JSON: {err}")))?;
    Ok(parse_tvmaze_show(&show).into_iter().collect())
}

pub(crate) async fn lookup_omdb_by_imdb(
    http: &SafeHttpClient,
    base_url: &str,
    api_key: Option<&str>,
    imdb_id: &str,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let key = api_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or_else(|| ProviderError::InvalidConfig("missing_api_key".to_owned()))?;
    let mut url = Url::parse(base_url)
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("apikey", key);
        pairs.append_pair("i", imdb_id);
        pairs.append_pair("plot", "full");
    }
    let response = http
        .get(url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    parse_omdb_title_bytes(&response.body)
}

pub(crate) async fn search_tvmaze(
    http: &SafeHttpClient,
    base_url: &str,
    query: &str,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let mut url = Url::parse(&format!("{base_url}/search/shows"))
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    url.query_pairs_mut().append_pair("q", query);
    let response = http
        .get(url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    parse_tvmaze_search_bytes(&response.body)
}

pub(crate) async fn search_jikan(
    http: &SafeHttpClient,
    base_url: &str,
    query: &str,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let mut url = Url::parse(&format!("{base_url}/anime"))
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("q", query);
        pairs.append_pair("limit", &MAX_RESULTS.to_string());
        pairs.append_pair("sfw", "true");
    }
    let response = http
        .get(url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    parse_jikan_search_bytes(&response.body)
}

pub(crate) async fn search_omdb(
    http: &SafeHttpClient,
    base_url: &str,
    api_key: Option<&str>,
    query: &str,
    year: Option<i32>,
    is_series: bool,
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let key = api_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or_else(|| ProviderError::InvalidConfig("missing_api_key".to_owned()))?;
    // First try exact title lookup (`t=`) so we get full Plot, Genre, imdbRating & Poster.
    let mut url = Url::parse(base_url)
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("apikey", key);
        pairs.append_pair("t", query);
        pairs.append_pair("plot", "full");
        pairs.append_pair("type", if is_series { "series" } else { "movie" });
        if let Some(y) = year {
            pairs.append_pair("y", &y.to_string());
        }
    }
    let response = http
        .get(url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !response.is_success() {
        return Err(ProviderError::Status(response.status));
    }
    let exact = parse_omdb_title_bytes(&response.body)?;
    if !exact.is_empty() {
        return Ok(exact);
    }

    // Fallback to search (`s=`) if exact title didn't hit.
    let mut search_url = Url::parse(base_url)
        .map_err(|_| ProviderError::InvalidConfig("base_url is not a valid URL".to_owned()))?;
    {
        let mut pairs = search_url.query_pairs_mut();
        pairs.append_pair("apikey", key);
        pairs.append_pair("s", query);
        pairs.append_pair("type", if is_series { "series" } else { "movie" });
        if let Some(y) = year {
            pairs.append_pair("y", &y.to_string());
        }
    }
    let search_resp = http
        .get(search_url.as_str(), &[("accept", "application/json")])
        .await
        .map_err(|err| sanitize_http_error(&err))?;
    if !search_resp.is_success() {
        return Err(ProviderError::Status(search_resp.status));
    }
    parse_omdb_search_bytes(&search_resp.body)
}

/// Parse TVMaze `/search/shows` JSON response.
pub fn parse_tvmaze_search(json: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_tvmaze_search_bytes(json.as_bytes())
}

pub(crate) fn parse_tvmaze_search_bytes(
    json: &[u8],
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let items: Vec<Value> = serde_json::from_slice(json)
        .map_err(|err| ProviderError::Parse(format!("invalid TVMaze JSON: {err}")))?;
    Ok(items
        .iter()
        .take(MAX_RESULTS)
        .filter_map(|entry| entry.get("show").and_then(parse_tvmaze_show))
        .collect())
}

fn parse_tvmaze_show(show: &Value) -> Option<ProviderCandidate> {
    let id = show.get("id").and_then(Value::as_i64)?;
    let title = show
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let year = show
        .get("premiered")
        .and_then(Value::as_str)
        .and_then(|s| s.get(..4))
        .and_then(|y| y.parse::<i32>().ok());
    let overview = show
        .get("summary")
        .and_then(Value::as_str)
        .map(strip_html_tags)
        .filter(|s| !s.is_empty());
    let poster_url = show
        .get("image")
        .and_then(|img| img.get("original").or_else(|| img.get("medium")))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let rating = show
        .get("rating")
        .and_then(|r| r.get("average"))
        .and_then(Value::as_f64)
        .map(|v| v as f32);
    let genres = show
        .get("genres")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(ProviderCandidate {
        provider: "tvmaze".to_owned(),
        external_id: id.to_string(),
        title: title.to_owned(),
        original_title: None,
        year,
        overview,
        poster_url,
        backdrop_url: None,
        rating,
        genres,
    })
}

/// Parse Jikan v4 `/anime` JSON response.
pub fn parse_jikan_search(json: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_jikan_search_bytes(json.as_bytes())
}

pub(crate) fn parse_jikan_search_bytes(
    json: &[u8],
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let root: Value = serde_json::from_slice(json)
        .map_err(|err| ProviderError::Parse(format!("invalid Jikan JSON: {err}")))?;
    let Some(list) = root.get("data").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in list.iter().take(MAX_RESULTS) {
        let Some(id) = item.get("mal_id").and_then(Value::as_i64) else {
            continue;
        };
        let english = item
            .get("title_english")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let default = item
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(title) = english.or(default) else {
            continue;
        };
        let original_title = item
            .get("title_japanese")
            .and_then(Value::as_str)
            .or(default)
            .filter(|orig| *orig != title)
            .map(ToOwned::to_owned);
        let year = item
            .get("year")
            .and_then(Value::as_i64)
            .and_then(|y| i32::try_from(y).ok())
            .or_else(|| {
                item.get("aired")
                    .and_then(|a| a.get("from"))
                    .and_then(Value::as_str)
                    .and_then(|s| s.get(..4))
                    .and_then(|y| y.parse::<i32>().ok())
            });
        let overview = item
            .get("synopsis")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let poster_url = item
            .get("images")
            .and_then(|imgs| {
                imgs.get("webp")
                    .and_then(|w| w.get("large_image_url").or_else(|| w.get("image_url")))
                    .or_else(|| {
                        imgs.get("jpg")
                            .and_then(|j| j.get("large_image_url").or_else(|| j.get("image_url")))
                    })
            })
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let rating = item.get("score").and_then(Value::as_f64).map(|v| v as f32);
        let genres = item
            .get("genres")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|g| g.get("name").and_then(Value::as_str))
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        out.push(ProviderCandidate {
            provider: "jikan".to_owned(),
            external_id: id.to_string(),
            title: title.to_owned(),
            original_title,
            year,
            overview,
            poster_url,
            backdrop_url: None,
            rating,
            genres,
        });
    }
    Ok(out)
}

/// Parse OMDb exact-title (`?t=`) JSON response.
pub fn parse_omdb_title(json: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_omdb_title_bytes(json.as_bytes())
}

pub(crate) fn parse_omdb_title_bytes(json: &[u8]) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let root: Value = serde_json::from_slice(json)
        .map_err(|err| ProviderError::Parse(format!("invalid OMDb JSON: {err}")))?;
    if root.get("Response").and_then(Value::as_str) != Some("True") {
        return Ok(Vec::new());
    }
    let Some(title) = root
        .get("Title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(Vec::new());
    };
    let external_id = root
        .get("imdbID")
        .and_then(Value::as_str)
        .unwrap_or(title)
        .to_owned();
    let year = root
        .get("Year")
        .and_then(Value::as_str)
        .and_then(|s| s.get(..4))
        .and_then(|y| y.parse::<i32>().ok());
    let overview = root
        .get("Plot")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "N/A")
        .map(ToOwned::to_owned);
    let poster_url = root
        .get("Poster")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "N/A")
        .map(ToOwned::to_owned);
    let rating = root
        .get("imdbRating")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f32>().ok());
    let genres = root
        .get("Genre")
        .and_then(Value::as_str)
        .filter(|s| *s != "N/A")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(vec![ProviderCandidate {
        provider: "omdb".to_owned(),
        external_id,
        title: title.to_owned(),
        original_title: None,
        year,
        overview,
        poster_url,
        backdrop_url: None,
        rating,
        genres,
    }])
}

/// Parse OMDb list-search (`?s=`) JSON response.
pub fn parse_omdb_search(json: &str) -> Result<Vec<ProviderCandidate>, ProviderError> {
    parse_omdb_search_bytes(json.as_bytes())
}

pub(crate) fn parse_omdb_search_bytes(
    json: &[u8],
) -> Result<Vec<ProviderCandidate>, ProviderError> {
    let root: Value = serde_json::from_slice(json)
        .map_err(|err| ProviderError::Parse(format!("invalid OMDb JSON: {err}")))?;
    let Some(list) = root.get("Search").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in list.iter().take(MAX_RESULTS) {
        let Some(title) = item.get("Title").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(id) = item.get("imdbID").and_then(Value::as_str) else {
            continue;
        };
        let year = item
            .get("Year")
            .and_then(Value::as_str)
            .and_then(|s| s.get(..4))
            .and_then(|y| y.parse::<i32>().ok());
        let poster_url = item
            .get("Poster")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "N/A")
            .map(ToOwned::to_owned);
        out.push(ProviderCandidate {
            provider: "omdb".to_owned(),
            external_id: id.to_owned(),
            title: title.to_owned(),
            original_title: None,
            year,
            overview: None,
            poster_url,
            backdrop_url: None,
            rating: None,
            genres: Vec::new(),
        });
    }
    Ok(out)
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
