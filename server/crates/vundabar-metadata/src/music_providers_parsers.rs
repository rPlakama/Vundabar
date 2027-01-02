//! Tolerant JSON response parsers for Listen (music) external metadata providers.

use serde_json::Value;
use vundabar_types::{ListenIdentifyCandidate, MetadataProviderId};

use crate::text::strip_html_to_text;

use super::LyricsLookupResult;

pub(super) fn clean_opt(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn parse_year(date: Option<&str>) -> Option<i32> {
    let raw = date?.trim();
    if raw.len() < 4 {
        return None;
    }
    raw.get(0..4)?.parse::<i32>().ok().filter(|y| *y > 1000)
}

pub(crate) fn parse_musicbrainz_releases(
    value: &Value,
    limit: usize,
) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value.get("releases").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let id = clean_opt(item.get("id").and_then(Value::as_str))?;
            let title = clean_opt(item.get("title").and_then(Value::as_str))?;
            let artist = item
                .get("artist-credit")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|ac| ac.get("name").and_then(Value::as_str))
                .map(str::to_owned);
            let release_date = clean_opt(item.get("date").and_then(Value::as_str));
            let year = parse_year(release_date.as_deref());
            let release_group = item.get("release-group");
            let mb_release_group_id =
                release_group.and_then(|rg| clean_opt(rg.get("id").and_then(Value::as_str)));
            let release_type = release_group
                .and_then(|rg| clean_opt(rg.get("primary-type").and_then(Value::as_str)));
            let label_info = item
                .get("label-info")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first());
            let label = label_info
                .and_then(|li| li.get("label"))
                .and_then(|l| clean_opt(l.get("name").and_then(Value::as_str)));
            let catalog_number = label_info
                .and_then(|li| clean_opt(li.get("catalog-number").and_then(Value::as_str)));
            let mb_artist_id = item
                .get("artist-credit")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|ac| ac.get("artist"))
                .and_then(|a| clean_opt(a.get("id").and_then(Value::as_str)));
            let mb_score = item
                .get("score")
                .and_then(Value::as_f64)
                .map(|s| (s as f32 / 100.0).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Musicbrainz,
                provider_id: id.clone(),
                title,
                artist,
                year,
                release_date,
                release_type,
                label,
                catalog_number,
                disambiguation: clean_opt(item.get("disambiguation").and_then(Value::as_str)),
                overview: None,
                cover_url: Some(format!(
                    "https://coverartarchive.org/release/{id}/front-500"
                )),
                mb_release_id: Some(id),
                mb_release_group_id,
                mb_artist_id,
                genres: Vec::new(),
                score: mb_score,
            })
        })
        .collect()
}

pub(crate) fn parse_musicbrainz_artists(
    value: &Value,
    limit: usize,
) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value.get("artists").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let id = clean_opt(item.get("id").and_then(Value::as_str))?;
            let title = clean_opt(item.get("name").and_then(Value::as_str))?;
            let genres = item
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(|t| clean_opt(t.get("name").and_then(Value::as_str)))
                        .take(10)
                        .collect()
                })
                .unwrap_or_default();
            let mb_score = item
                .get("score")
                .and_then(Value::as_f64)
                .map(|s| (s as f32 / 100.0).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Musicbrainz,
                provider_id: id.clone(),
                title,
                artist: None,
                year: None,
                release_date: None,
                release_type: clean_opt(item.get("type").and_then(Value::as_str)),
                label: None,
                catalog_number: None,
                disambiguation: clean_opt(item.get("disambiguation").and_then(Value::as_str)),
                overview: None,
                cover_url: None,
                mb_release_id: None,
                mb_release_group_id: None,
                mb_artist_id: Some(id),
                genres,
                score: mb_score,
            })
        })
        .collect()
}

pub(crate) fn parse_cover_art_archive(value: &Value) -> Option<String> {
    let images = value.get("images").and_then(Value::as_array)?;
    let chosen = images
        .iter()
        .find(|img| img.get("front").and_then(Value::as_bool) == Some(true))
        .or_else(|| images.first())?;
    let thumbs = chosen.get("thumbnails");
    thumbs
        .and_then(|t| clean_opt(t.get("large").and_then(Value::as_str)))
        .or_else(|| thumbs.and_then(|t| clean_opt(t.get("500").and_then(Value::as_str))))
        .or_else(|| clean_opt(chosen.get("image").and_then(Value::as_str)))
}

pub(crate) fn parse_lrclib(value: &Value) -> Option<LyricsLookupResult> {
    let instrumental = value
        .get("instrumental")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let plain_lyrics = clean_opt(value.get("plainLyrics").and_then(Value::as_str));
    let synced_lyrics = clean_opt(value.get("syncedLyrics").and_then(Value::as_str));
    if !instrumental && plain_lyrics.is_none() && synced_lyrics.is_none() {
        return None;
    }
    Some(LyricsLookupResult {
        instrumental,
        plain_lyrics,
        synced_lyrics,
    })
}

pub(crate) fn parse_itunes_albums(value: &Value, limit: usize) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let id = item
                .get("collectionId")
                .and_then(Value::as_i64)
                .map(|v| v.to_string())?;
            let title = clean_opt(item.get("collectionName").and_then(Value::as_str))?;
            let release_date = clean_opt(item.get("releaseDate").and_then(Value::as_str))
                .map(|d| d.chars().take(10).collect::<String>());
            let cover_url = clean_opt(item.get("artworkUrl100").and_then(Value::as_str))
                .map(|url| url.replace("100x100bb", "1000x1000bb"));
            let genres = clean_opt(item.get("primaryGenreName").and_then(Value::as_str))
                .into_iter()
                .collect();
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Itunes,
                provider_id: id,
                title,
                artist: clean_opt(item.get("artistName").and_then(Value::as_str)),
                year: parse_year(release_date.as_deref()),
                release_date,
                release_type: Some("Album".to_owned()),
                label: clean_opt(item.get("copyright").and_then(Value::as_str)),
                catalog_number: None,
                disambiguation: None,
                overview: None,
                cover_url,
                mb_release_id: None,
                mb_release_group_id: None,
                mb_artist_id: None,
                genres,
                score: 0.0,
            })
        })
        .collect()
}

pub(crate) fn parse_theaudiodb_albums(value: &Value, limit: usize) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value.get("album").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let id = clean_opt(item.get("idAlbum").and_then(Value::as_str))?;
            let title = clean_opt(item.get("strAlbum").and_then(Value::as_str))?;
            let year = item
                .get("intYearReleased")
                .and_then(Value::as_str)
                .and_then(|s| s.trim().parse::<i32>().ok())
                .filter(|y| *y > 1000);
            let genres = clean_opt(item.get("strGenre").and_then(Value::as_str))
                .into_iter()
                .collect();
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Theaudiodb,
                provider_id: id,
                title,
                artist: clean_opt(item.get("strArtist").and_then(Value::as_str)),
                year,
                release_date: None,
                release_type: clean_opt(item.get("strReleaseFormat").and_then(Value::as_str)),
                label: clean_opt(item.get("strLabel").and_then(Value::as_str)),
                catalog_number: None,
                disambiguation: None,
                overview: clean_opt(item.get("strDescriptionEN").and_then(Value::as_str)),
                cover_url: clean_opt(item.get("strAlbumThumb").and_then(Value::as_str)),
                mb_release_id: clean_opt(item.get("strMusicBrainzID").and_then(Value::as_str)),
                mb_release_group_id: None,
                mb_artist_id: clean_opt(item.get("strMusicBrainzArtistID").and_then(Value::as_str)),
                genres,
                score: 0.0,
            })
        })
        .collect()
}

pub(crate) fn parse_theaudiodb_artists(
    value: &Value,
    limit: usize,
) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value.get("artists").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let id = clean_opt(item.get("idArtist").and_then(Value::as_str))?;
            let title = clean_opt(item.get("strArtist").and_then(Value::as_str))?;
            let genres = clean_opt(item.get("strGenre").and_then(Value::as_str))
                .into_iter()
                .collect();
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Theaudiodb,
                provider_id: id,
                title,
                artist: None,
                year: item
                    .get("intFormedYear")
                    .and_then(Value::as_str)
                    .and_then(|s| s.trim().parse::<i32>().ok())
                    .filter(|y| *y > 1000),
                release_date: None,
                release_type: None,
                label: clean_opt(item.get("strLabel").and_then(Value::as_str)),
                catalog_number: None,
                disambiguation: clean_opt(item.get("strCountry").and_then(Value::as_str)),
                overview: clean_opt(item.get("strBiographyEN").and_then(Value::as_str)),
                cover_url: clean_opt(item.get("strArtistThumb").and_then(Value::as_str)),
                mb_release_id: None,
                mb_release_group_id: None,
                mb_artist_id: clean_opt(item.get("strMusicBrainzID").and_then(Value::as_str)),
                genres,
                score: 0.0,
            })
        })
        .collect()
}

pub(crate) fn parse_discogs_releases(value: &Value, limit: usize) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let id = item
                .get("id")
                .and_then(Value::as_i64)
                .map(|v| v.to_string())?;
            let raw_title = clean_opt(item.get("title").and_then(Value::as_str))?;
            let (artist, title) = match raw_title.split_once(" - ") {
                Some((a, t)) => (Some(a.trim().to_owned()), t.trim().to_owned()),
                None => (None, raw_title),
            };
            let year = item
                .get("year")
                .and_then(Value::as_str)
                .and_then(|s| s.trim().parse::<i32>().ok())
                .or_else(|| {
                    item.get("year")
                        .and_then(Value::as_i64)
                        .and_then(|y| i32::try_from(y).ok())
                })
                .filter(|y| *y > 1000);
            let label = item
                .get("label")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(Value::as_str)
                .map(str::to_owned);
            let genres = item
                .get("genre")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .take(10)
                        .collect()
                })
                .unwrap_or_default();
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Discogs,
                provider_id: id,
                title,
                artist,
                year,
                release_date: None,
                release_type: None,
                label,
                catalog_number: clean_opt(item.get("catno").and_then(Value::as_str)),
                disambiguation: None,
                overview: None,
                cover_url: clean_opt(item.get("cover_image").and_then(Value::as_str)),
                mb_release_id: None,
                mb_release_group_id: None,
                mb_artist_id: None,
                genres,
                score: 0.0,
            })
        })
        .collect()
}

pub(crate) fn parse_lastfm_albums(value: &Value, limit: usize) -> Vec<ListenIdentifyCandidate> {
    let Some(items) = value
        .pointer("/results/albummatches/album")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    items
        .iter()
        .take(limit)
        .filter_map(|item| {
            let title = clean_opt(item.get("name").and_then(Value::as_str))?;
            let mbid = clean_opt(item.get("mbid").and_then(Value::as_str));
            let id = mbid
                .clone()
                .or_else(|| clean_opt(item.get("url").and_then(Value::as_str)))
                .unwrap_or_else(|| title.clone());
            let cover_url = item
                .get("image")
                .and_then(Value::as_array)
                .and_then(|imgs| {
                    imgs.iter()
                        .find(|i| i.get("size").and_then(Value::as_str) == Some("extralarge"))
                        .or_else(|| imgs.last())
                })
                .and_then(|i| clean_opt(i.get("#text").and_then(Value::as_str)));
            Some(ListenIdentifyCandidate {
                provider: MetadataProviderId::Lastfm,
                provider_id: id,
                title,
                artist: clean_opt(item.get("artist").and_then(Value::as_str)),
                year: None,
                release_date: None,
                release_type: None,
                label: None,
                catalog_number: None,
                disambiguation: None,
                overview: None,
                cover_url,
                mb_release_id: mbid,
                mb_release_group_id: None,
                mb_artist_id: None,
                genres: Vec::new(),
                score: 0.0,
            })
        })
        .collect()
}

pub(crate) fn parse_lastfm_artist(value: &Value) -> Option<ListenIdentifyCandidate> {
    let artist = value.get("artist")?;
    let name = clean_opt(artist.get("name").and_then(Value::as_str))?;
    let mbid = clean_opt(artist.get("mbid").and_then(Value::as_str));
    let overview = artist
        .pointer("/bio/summary")
        .and_then(Value::as_str)
        .map(strip_html_to_text)
        .filter(|s| !s.trim().is_empty());
    let genres = artist
        .pointer("/tags/tag")
        .and_then(Value::as_array)
        .map(|tags| {
            tags.iter()
                .filter_map(|t| clean_opt(t.get("name").and_then(Value::as_str)))
                .take(10)
                .collect()
        })
        .unwrap_or_default();
    Some(ListenIdentifyCandidate {
        provider: MetadataProviderId::Lastfm,
        provider_id: mbid.clone().unwrap_or_else(|| name.clone()),
        title: name,
        artist: None,
        year: None,
        release_date: None,
        release_type: None,
        label: None,
        catalog_number: None,
        disambiguation: None,
        overview,
        cover_url: None,
        mb_release_id: None,
        mb_release_group_id: None,
        mb_artist_id: mbid,
        genres,
        score: 0.9,
    })
}
