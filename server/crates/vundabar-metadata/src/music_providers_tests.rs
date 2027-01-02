#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use serde_json::json;
use vundabar_types::MetadataProviderId;

use super::*;

#[test]
fn parses_musicbrainz_releases_and_artists() {
    let releases = json!({
        "releases": [{
            "id": "mb-rel-1",
            "title": "OK Computer",
            "score": 98,
            "date": "1997-05-21",
            "artist-credit": [{
                "name": "Radiohead",
                "artist": { "id": "mb-art-1" }
            }],
            "release-group": {
                "id": "mb-rg-1",
                "primary-type": "Album"
            },
            "label-info": [{
                "catalog-number": "NODATA 02",
                "label": { "name": "Parlophone" }
            }]
        }]
    });
    let parsed = parse_musicbrainz_releases(&releases, 5);
    assert_eq!(parsed.len(), 1);
    let item = &parsed[0];
    assert_eq!(item.provider, MetadataProviderId::Musicbrainz);
    assert_eq!(item.title, "OK Computer");
    assert_eq!(item.artist.as_deref(), Some("Radiohead"));
    assert_eq!(item.year, Some(1997));
    assert_eq!(item.label.as_deref(), Some("Parlophone"));
    assert_eq!(item.catalog_number.as_deref(), Some("NODATA 02"));
    assert_eq!(item.mb_release_id.as_deref(), Some("mb-rel-1"));
    assert_eq!(item.mb_release_group_id.as_deref(), Some("mb-rg-1"));
    assert_eq!(item.mb_artist_id.as_deref(), Some("mb-art-1"));
    assert!(
        item.cover_url
            .as_deref()
            .unwrap()
            .contains("coverartarchive.org")
    );

    let artists = json!({
        "artists": [{
            "id": "mb-art-1",
            "name": "Radiohead",
            "type": "Group",
            "disambiguation": "UK rock band",
            "score": 100,
            "tags": [{ "name": "alternative rock" }]
        }]
    });
    let parsed_a = parse_musicbrainz_artists(&artists, 5);
    assert_eq!(parsed_a.len(), 1);
    assert_eq!(parsed_a[0].mb_artist_id.as_deref(), Some("mb-art-1"));
    assert_eq!(parsed_a[0].genres, vec!["alternative rock"]);
}

#[test]
fn parses_cover_art_archive_and_lrclib() {
    let caa = json!({
        "images": [
            { "front": false, "image": "https://img/back.jpg" },
            { "front": true, "image": "https://img/front.jpg", "thumbnails": { "large": "https://img/front-500.jpg" } }
        ]
    });
    assert_eq!(
        parse_cover_art_archive(&caa).as_deref(),
        Some("https://img/front-500.jpg")
    );

    let lrc = json!({
        "instrumental": false,
        "plainLyrics": "Hello world",
        "syncedLyrics": "[00:01.00] Hello world"
    });
    let parsed = parse_lrclib(&lrc).expect("lyrics");
    assert!(!parsed.instrumental);
    assert_eq!(parsed.plain_lyrics.as_deref(), Some("Hello world"));
    assert_eq!(
        parsed.synced_lyrics.as_deref(),
        Some("[00:01.00] Hello world")
    );
    assert!(parse_lrclib(&json!({ "instrumental": false })).is_none());
}

#[test]
fn parses_itunes_theaudiodb_discogs_and_lastfm() {
    let itunes = json!({
        "results": [{
            "collectionId": 123,
            "collectionName": "Discovery",
            "artistName": "Daft Punk",
            "releaseDate": "2001-03-12T08:00:00Z",
            "primaryGenreName": "Electronic",
            "artworkUrl100": "https://is1-ssl.mzstatic.com/image/thumb/100x100bb.jpg"
        }]
    });
    let i_out = parse_itunes_albums(&itunes, 5);
    assert_eq!(i_out.len(), 1);
    assert_eq!(i_out[0].year, Some(2001));
    assert!(
        i_out[0]
            .cover_url
            .as_deref()
            .unwrap()
            .contains("1000x1000bb")
    );

    let tadb = json!({
        "album": [{
            "idAlbum": "99",
            "strAlbum": "Kid A",
            "strArtist": "Radiohead",
            "intYearReleased": "2000",
            "strGenre": "Art Rock",
            "strDescriptionEN": "Fourth studio album.",
            "strAlbumThumb": "https://tadb/thumb.jpg"
        }]
    });
    let t_out = parse_theaudiodb_albums(&tadb, 5);
    assert_eq!(t_out.len(), 1);
    assert_eq!(t_out[0].overview.as_deref(), Some("Fourth studio album."));

    let discogs = json!({
        "results": [{
            "id": 77,
            "title": "Daft Punk - Discovery",
            "year": "2001",
            "label": ["Virgin"],
            "catno": "V2940",
            "genre": ["Electronic"],
            "cover_image": "https://discogs/img.jpg"
        }]
    });
    let d_out = parse_discogs_releases(&discogs, 5);
    assert_eq!(d_out.len(), 1);
    assert_eq!(d_out[0].artist.as_deref(), Some("Daft Punk"));
    assert_eq!(d_out[0].title, "Discovery");
    assert_eq!(d_out[0].catalog_number.as_deref(), Some("V2940"));

    let lfm = json!({
        "results": {
            "albummatches": {
                "album": [{
                    "name": "Homework",
                    "artist": "Daft Punk",
                    "mbid": "abc-123",
                    "image": [{ "size": "extralarge", "#text": "https://lfm/xl.jpg" }]
                }]
            }
        }
    });
    let l_out = parse_lastfm_albums(&lfm, 5);
    assert_eq!(l_out.len(), 1);
    assert_eq!(l_out[0].cover_url.as_deref(), Some("https://lfm/xl.jpg"));

    let lfm_artist = json!({
        "artist": {
            "name": "Daft Punk",
            "mbid": "art-99",
            "bio": { "summary": "<p>French electronic duo.</p>" },
            "tags": { "tag": [{ "name": "house" }] }
        }
    });
    let a_out = parse_lastfm_artist(&lfm_artist).expect("artist");
    assert_eq!(a_out.overview.as_deref(), Some("French electronic duo."));
    assert_eq!(a_out.genres, vec!["house"]);
}

#[test]
fn config_debug_redacts_api_key_and_identifies_music_providers() {
    let cfg = MusicProviderConfig::new(
        MetadataProviderId::Lastfm,
        true,
        "https://ws.audioscrobbler.com/2.0",
    )
    .with_api_key(Some("super-secret-key".into()));
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("super-secret-key"));
    assert!(dbg.contains("[redacted]"));
    assert!(is_music_provider(MetadataProviderId::Musicbrainz));
    assert!(is_music_provider(MetadataProviderId::Coverartarchive));
    assert!(is_music_provider(MetadataProviderId::Lrclib));
    assert!(is_music_provider(MetadataProviderId::Itunes));
    assert!(is_music_provider(MetadataProviderId::Theaudiodb));
    assert!(is_music_provider(MetadataProviderId::Discogs));
    assert!(is_music_provider(MetadataProviderId::Lastfm));
    assert!(!is_music_provider(MetadataProviderId::Tmdb));
}
