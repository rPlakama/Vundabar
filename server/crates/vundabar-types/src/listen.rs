//! Listen Space wire DTOs: tracks, albums, artists, home shelves, progress /
//! history and the stable card fields the Web Shell and Android client rely
//! on.
//!
//! Shapes follow the existing Watch/Read conventions: listing pages wrap
//! `items` + [`PageInfo`] + `next_cursor` (+ the owning `library`), detail
//! payloads nest the card and its children, and every list is ACL-filtered
//! server-side.

use serde::{Deserialize, Serialize};

use crate::library::{LibraryDto, PageInfo};
use crate::palette::PaletteScheme;

/// Default page size for Listen library listings (`albums` / `tracks`).
pub const LISTEN_DEFAULT_LIMIT: u32 = 48;
/// Maximum page size for Listen library listings.
pub const LISTEN_MAX_LIMIT: u32 = 200;
/// Default page size for `/listen/likes` and `/listen/history`.
pub const LISTEN_LIST_DEFAULT_LIMIT: u32 = 50;
/// Maximum page size for `/listen/likes` and `/listen/history`.
pub const LISTEN_LIST_MAX_LIMIT: u32 = 200;
/// Shelf size for `GET /api/v1/listen/home`.
pub const LISTEN_HOME_SHELF_LIMIT: u32 = 12;

/// Compact track card used by shelves, album/artist detail, search, likes,
/// history and the play queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenTrackCard {
    /// `listen_tracks.id`.
    pub id: i64,
    pub title: String,
    /// `listen_artists.id` of the track artist (also the album artist when the
    /// file only carried one artist tag).
    #[serde(default)]
    pub artist_id: Option<i64>,
    /// Track artist display name. Always populated (`"Unknown Artist"` when the
    /// file carries no artist tag).
    pub artist_name: String,
    /// Owning album id (`listen_albums.id`); every scanned track belongs to an
    /// album row (`"Unknown Album"` when untagged).
    pub album_id: Option<i64>,
    pub album_title: Option<String>,
    pub duration_ms: i64,
    /// Track number within its disc (1-based), when tagged.
    pub track_no: Option<i32>,
    /// Disc number (1-based; defaults to `1`).
    pub disc_no: i32,
    /// Accessible Listen library id (maps to `LibraryDto.id`).
    pub library_id: i64,
    /// Cover art URL for the owning album (`/api/v1/listen/artwork/albums/{id}/cover`),
    /// when artwork was extracted.
    pub cover_url: Option<String>,
    pub palette_seed: Option<u32>,
    /// Whether the calling account liked this track.
    pub liked: bool,
    /// Primary `listen_audio_files.id`, used to build the direct stream URL.
    #[serde(default)]
    pub audio_file_id: Option<i64>,
    /// `/api/v1/listen/stream/direct/{audio_file_id}` when a file exists.
    #[serde(default)]
    pub stream_url: Option<String>,
    /// Unix ms when the track first entered the library.
    #[serde(default)]
    pub added_at: i64,
}

/// Compact album card used by home shelves, library listings, artist detail,
/// search and the Subsonic mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenAlbumCard {
    /// `listen_albums.id`.
    pub id: i64,
    pub title: String,
    /// `listen_artists.id` of the album artist (nullable for legacy rows).
    #[serde(default)]
    pub artist_id: Option<i64>,
    /// Album artist display name (`"Unknown Artist"` when untagged).
    pub artist_name: String,
    pub year: Option<i32>,
    /// Number of tracks currently linked to the album.
    pub track_count: i64,
    /// Sum of the album's track durations in milliseconds.
    pub duration_ms: i64,
    pub library_id: i64,
    /// Cover art URL (`/api/v1/listen/artwork/albums/{id}/cover`) when available.
    pub cover_url: Option<String>,
    pub palette_seed: Option<u32>,
    #[serde(default)]
    pub added_at: i64,
}

/// Artist summary (`GET /api/v1/listen/artists/{id}` and search payloads).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenArtistCard {
    /// `listen_artists.id`.
    pub id: i64,
    pub name: String,
    pub library_id: i64,
    /// Number of albums whose album artist is this artist.
    pub album_count: i64,
    /// Number of tracks whose track artist is this artist.
    pub track_count: i64,
    /// A representative cover (first album with artwork), when available.
    pub cover_url: Option<String>,
    pub palette_seed: Option<u32>,
}

/// Lossless technical details of one `listen_audio_files` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenAudioFileDto {
    pub id: i64,
    pub track_id: i64,
    pub library_id: i64,
    pub container: String,
    pub codec: String,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub bits_per_sample: Option<i32>,
    /// Bits per second as reported by the probe.
    pub bit_rate: Option<i64>,
    pub duration_ms: i64,
    pub is_lossless: bool,
    pub fs_size: i64,
    pub has_embedded_cover: bool,
    /// `/api/v1/listen/stream/direct/{id}`.
    pub stream_url: String,
}

/// Per-account playback progress for one track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenProgressDto {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub completed: bool,
    pub updated_at: i64,
}

/// Request body for `POST /api/v1/listen/tracks/{id}/progress`.
///
/// `duration_ms` is optional: when omitted (or `<= 0`) the track's probed
/// duration is used. `completed` may be omitted (defaults to `false`); the
/// server still records play history once a meaningful portion has been
/// listened to (>= 30 s, or >= 60% of a shorter track) and finalizes it on
/// `completed = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenProgressUpdateRequest {
    pub position_ms: i64,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    #[serde(default)]
    pub completed: bool,
}

/// Response for `POST /api/v1/listen/tracks/{id}/progress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenProgressUpdateResponse {
    pub progress: ListenProgressDto,
    /// True when this update created or advanced a `listen_play_history` row.
    pub history_recorded: bool,
    /// Track's lifetime play count after the update.
    pub play_count: i64,
}

/// Request body for `POST /api/v1/listen/tracks/{id}/like`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenLikeRequest {
    pub liked: bool,
}

/// Track detail (`GET /api/v1/listen/tracks/{id}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenTrackDetailDto {
    pub track: ListenTrackCard,
    /// Primary audio file metadata (probe output); `None` when the file row is
    /// missing.
    pub audio: Option<ListenAudioFileDto>,
    /// Embedded genre names attached to the track.
    pub genres: Vec<String>,
    /// Calling account's stored progress, when present.
    pub progress: Option<ListenProgressDto>,
    /// Lifetime play count across all accounts.
    pub play_count: i64,
    pub last_played_at: Option<i64>,
    pub overview: Option<String>,
    pub album_artist_name: Option<String>,
    /// Cached M3 scheme for the album cover, when artwork was extracted.
    #[serde(default)]
    pub palette: Option<PaletteScheme>,
}

/// Album detail (`GET /api/v1/listen/albums/{id}`): card + metadata + ordered tracks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenAlbumDetailDto {
    pub album: ListenAlbumCard,
    /// Tracks ordered by `disc_no`, then `track_no` (nulls last), then title/id.
    pub tracks: Vec<ListenTrackCard>,
    #[serde(default)]
    pub palette: Option<PaletteScheme>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub release_type: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub catalog_number: Option<String>,
    #[serde(default)]
    pub mb_release_id: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub liked: bool,
}

/// Artist detail (`GET /api/v1/listen/artists/{id}`): artist + metadata + albums + tracks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenArtistDetailDto {
    pub artist: ListenArtistCard,
    /// Albums where this artist is the album artist, ordered by year then title.
    pub albums: Vec<ListenAlbumCard>,
    /// Tracks whose track artist is this artist, album/track ordered.
    pub tracks: Vec<ListenTrackCard>,
    #[serde(default)]
    pub palette: Option<PaletteScheme>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub disambiguation: Option<String>,
    #[serde(default)]
    pub mb_artist_id: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
}

/// Response for `GET /api/v1/listen/home`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenHomeDto {
    /// Accessible Listen libraries (with `entry_count` = track count).
    pub libraries: Vec<LibraryDto>,
    /// Recently added tracks (`added_at DESC, id DESC`).
    pub recent_tracks: Vec<ListenTrackCard>,
    /// Recently added albums (`added_at DESC, id DESC`).
    pub recent_albums: Vec<ListenAlbumCard>,
    /// In-progress tracks (`position_ms > 0`, not completed), most recently
    /// updated first.
    #[serde(default)]
    pub continue_tracks: Vec<ListenTrackCard>,
}

/// Library album listing (`GET /api/v1/listen/libraries/{id}/albums`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenAlbumsPage {
    pub library: LibraryDto,
    pub items: Vec<ListenAlbumCard>,
    pub page: PageInfo,
    /// Cursor for the next page (same value as `page.next_cursor`).
    pub next_cursor: Option<String>,
}

/// Library track listing (`GET /api/v1/listen/libraries/{id}/tracks`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenTracksPage {
    pub library: LibraryDto,
    pub items: Vec<ListenTrackCard>,
    pub page: PageInfo,
    /// Cursor for the next page (same value as `page.next_cursor`).
    pub next_cursor: Option<String>,
}

/// Library artist listing (`GET /api/v1/listen/libraries/{id}/artists`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenArtistsPage {
    pub library: LibraryDto,
    pub items: Vec<ListenArtistCard>,
    pub page: PageInfo,
    /// Cursor for the next page (same value as `page.next_cursor`).
    pub next_cursor: Option<String>,
}

/// One browse facet row (`genres` / `years`) in a Listen library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenFacetItem {
    pub value: String,
    pub label: String,
    pub album_count: i64,
    pub track_count: i64,
}

/// Response for `GET /api/v1/listen/libraries/{id}/{genres,years}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenFacetsDto {
    pub items: Vec<ListenFacetItem>,
}

/// Liked tracks (`GET /api/v1/listen/likes`), newest like first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenTrackListDto {
    pub items: Vec<ListenTrackCard>,
    pub page: PageInfo,
}

/// One play-history entry (`GET /api/v1/listen/history`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenHistoryItemDto {
    pub track: ListenTrackCard,
    /// Unix ms when the play was last recorded/advanced.
    pub played_at: i64,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub completed: bool,
}

/// Play history (`GET /api/v1/listen/history`), newest play first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenHistoryListDto {
    pub items: Vec<ListenHistoryItemDto>,
    pub page: PageInfo,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_card_wire_fields_are_stable() {
        let card = ListenTrackCard {
            id: 7,
            title: "Morning Light".into(),
            artist_id: Some(3),
            artist_name: "Ada".into(),
            album_id: Some(2),
            album_title: Some("Dawn".into()),
            duration_ms: 180_000,
            track_no: Some(1),
            disc_no: 1,
            library_id: 4,
            cover_url: Some("/api/v1/listen/artwork/albums/2/cover".into()),
            palette_seed: Some(0xFF11_2233),
            liked: true,
            audio_file_id: Some(9),
            stream_url: Some("/api/v1/listen/stream/direct/9".into()),
            added_at: 1_700_000_000_000,
        };
        let value = serde_json::to_value(&card);
        assert!(value.is_ok());
        if let Ok(value) = value {
            for key in [
                "id",
                "title",
                "artist_name",
                "album_id",
                "album_title",
                "duration_ms",
                "track_no",
                "disc_no",
                "library_id",
                "cover_url",
                "palette_seed",
                "liked",
                "audio_file_id",
                "stream_url",
            ] {
                assert!(value.get(key).is_some(), "missing field {key}");
            }
            let back: Result<ListenTrackCard, _> = serde_json::from_value(value);
            assert_eq!(back.ok(), Some(card));
        }
    }

    #[test]
    fn album_card_wire_fields_are_stable() {
        let card = ListenAlbumCard {
            id: 2,
            title: "Dawn".into(),
            artist_id: Some(3),
            artist_name: "Ada".into(),
            year: Some(2024),
            track_count: 10,
            duration_ms: 1_800_000,
            library_id: 4,
            cover_url: None,
            palette_seed: None,
            added_at: 1_700_000_000_000,
        };
        let value = serde_json::to_value(&card);
        assert!(value.is_ok());
        if let Ok(value) = value {
            for key in [
                "id",
                "title",
                "artist_name",
                "year",
                "track_count",
                "duration_ms",
                "library_id",
                "cover_url",
                "palette_seed",
            ] {
                assert!(value.get(key).is_some(), "missing field {key}");
            }
            let back: Result<ListenAlbumCard, _> = serde_json::from_value(value);
            assert_eq!(back.ok(), Some(card));
        }
    }

    #[test]
    fn home_and_pages_round_trip() {
        let home = ListenHomeDto {
            libraries: Vec::new(),
            recent_tracks: Vec::new(),
            recent_albums: Vec::new(),
            continue_tracks: Vec::new(),
        };
        let value = serde_json::to_value(&home);
        assert!(value.is_ok());
        if let Ok(value) = value {
            assert!(value.get("libraries").is_some());
            assert!(value.get("recent_tracks").is_some());
            assert!(value.get("recent_albums").is_some());
            assert!(value.get("continue_tracks").is_some());
        }
        let page = ListenTracksPage {
            library: LibraryDto {
                id: 1,
                name: "Music".into(),
                space: crate::library::MediaSpace::Listen,
                kind: crate::library::LibraryKind::Music,
                root_path: "/music".into(),
                options: serde_json::json!({}),
                declarative: false,
                created_at: 0,
                entry_count: Some(3),
                cover_url: None,
            },
            items: Vec::new(),
            page: PageInfo {
                limit: 48,
                next_cursor: None,
                total: Some(3),
            },
            next_cursor: None,
        };
        let text = serde_json::to_string(&page);
        assert!(text.is_ok());
    }
}
