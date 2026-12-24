//! Libraries, spaces and shared catalog DTOs.

use serde::{Deserialize, Serialize};

/// Top-level media domain. Watch and Read are strictly isolated; `listen` is a
/// reserved extension hook (Wave 7) and never appears in V1 responses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaSpace {
    Watch,
    Read,
}

impl MediaSpace {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Watch => "watch",
            Self::Read => "read",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "watch" => Some(Self::Watch),
            "read" => Some(Self::Read),
            _ => None,
        }
    }
}

/// Typed library kind. Each kind belongs to exactly one space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Films,
    Series,
    Anime,
    Manga,
    Novels,
    Books,
}

impl LibraryKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Films => "films",
            Self::Series => "series",
            Self::Anime => "anime",
            Self::Manga => "manga",
            Self::Novels => "novels",
            Self::Books => "books",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "films" => Some(Self::Films),
            "series" => Some(Self::Series),
            "anime" => Some(Self::Anime),
            "manga" => Some(Self::Manga),
            "novels" => Some(Self::Novels),
            "books" => Some(Self::Books),
            _ => None,
        }
    }

    /// The media space this kind belongs to.
    #[must_use]
    pub fn space(self) -> MediaSpace {
        match self {
            Self::Films | Self::Series | Self::Anime => MediaSpace::Watch,
            Self::Manga | Self::Novels | Self::Books => MediaSpace::Read,
        }
    }
}

/// Public library descriptor included in home/catalog/admin responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryDto {
    pub id: i64,
    pub name: String,
    pub space: MediaSpace,
    pub kind: LibraryKind,
    pub root_path: String,
    /// Free-form per-library options (`trickplay_enabled`, ...).
    pub options: serde_json::Value,
    /// Declarative libraries are config-managed (read-only in Admin CRUD).
    pub declarative: bool,
    pub created_at: i64,
    /// Number of visible entries (items for Watch, works for Read) when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_count: Option<i64>,
    /// Cover/artwork URL for the library tile when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

/// Keyset pagination envelope shared by Watch item and Read work listings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInfo {
    pub limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
}

/// A named user collection (`/watch/collections`, `/read/collections`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionDto {
    pub id: i64,
    pub name: String,
    pub space: MediaSpace,
    pub entry_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Lightweight reference to a collection containing an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionRef {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCollectionRequest {
    pub space: MediaSpace,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionItemsRequest {
    pub space: MediaSpace,
    pub entry_id: i64,
}

/// One resolved entry inside a collection (space-agnostic so the shared
/// collections module stays decoupled from Watch/Read catalog builders).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionEntryDto {
    pub entry_id: i64,
    pub space: MediaSpace,
    pub title: String,
    pub subtitle: Option<String>,
    pub year: Option<i32>,
    pub palette_seed: Option<u32>,
    /// Client route (`/watch/item/1`, `/watch/series/2`, `/read/work/3`).
    pub route: String,
    pub added_at: i64,
}

/// Collection detail with resolved entries for the collection's space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionDetailDto {
    pub collection: CollectionDto,
    pub entries: Vec<CollectionEntryDto>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_kind_round_trips_and_maps_to_space() {
        let kinds = [
            (LibraryKind::Films, MediaSpace::Watch),
            (LibraryKind::Series, MediaSpace::Watch),
            (LibraryKind::Anime, MediaSpace::Watch),
            (LibraryKind::Manga, MediaSpace::Read),
            (LibraryKind::Novels, MediaSpace::Read),
            (LibraryKind::Books, MediaSpace::Read),
        ];
        for (kind, space) in kinds {
            assert_eq!(LibraryKind::parse(kind.as_str()), Some(kind));
            assert_eq!(kind.space(), space);
        }
        assert_eq!(LibraryKind::parse("music"), None);
    }
}
