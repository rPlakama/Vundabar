//! 1:1 Desktop route table matching Vundabar Web Shell's SPA routes.

use serde::{Deserialize, Serialize};

use crate::protocol::DesktopSpace;

/// Settings view tab (exact Web & Mobile parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsTab {
    #[default]
    Appearance,
    Playback,
    Account,
}

/// Admin dashboard tab (all 6 Web parity tabs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminTab {
    #[default]
    Overview,
    Libraries,
    Users,
    Tasks,
    Activity,
    Settings,
}

impl AdminTab {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::Overview, "Overview"),
        (Self::Libraries, "Libraries"),
        (Self::Users, "Users"),
        (Self::Tasks, "Tasks"),
        (Self::Activity, "Activity"),
        (Self::Settings, "Settings"),
    ];
}

/// Every route supported by the native GPUI desktop client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Route {
    Auth,
    Setup,

    // Watch Space
    WatchHome,
    WatchLibraries,
    WatchLibrary { id: i64, name: String },
    WatchItem { id: i64 },
    WatchSeries { id: i64 },
    WatchCollections,
    WatchCollection { id: i64 },
    WatchLikes,
    WatchHistory,
    WatchSearch { query: String },

    // Read Space
    ReadHome,
    ReadLibraries,
    ReadLibrary { id: i64, name: String },
    ReadWork { id: i64 },
    ReadSeries { id: i64 },
    ReadCollections,
    ReadCollection { id: i64 },
    ReadLikes,
    ReadHistory,
    ReadSearch { query: String },
    ReadAo3,
    ReadAo3Work { ao3_id: String },
    ReadAo3Tag { tag: String },
    ReadTranslations,

    // Fullscreen Readers
    ReaderNovel { work_id: i64, chapter_idx: i64 },
    ReaderManga { work_id: i64, page_idx: i64 },

    // Universal & Global
    Search { query: String },
    Settings { tab: SettingsTab },
    Admin { tab: AdminTab },
}

impl Route {
    /// True when the route renders in fullscreen immersive reader mode (hiding shell chrome).
    #[must_use]
    pub fn is_immersive(&self) -> bool {
        matches!(self, Self::ReaderNovel { .. } | Self::ReaderManga { .. })
    }

    /// Which media space this route belongs to, if space-scoped.
    #[must_use]
    pub fn space(&self) -> Option<DesktopSpace> {
        match self {
            Self::WatchHome
            | Self::WatchLibraries
            | Self::WatchLibrary { .. }
            | Self::WatchItem { .. }
            | Self::WatchSeries { .. }
            | Self::WatchCollections
            | Self::WatchCollection { .. }
            | Self::WatchLikes
            | Self::WatchHistory
            | Self::WatchSearch { .. } => Some(DesktopSpace::Watch),
            Self::ReadHome
            | Self::ReadLibraries
            | Self::ReadLibrary { .. }
            | Self::ReadWork { .. }
            | Self::ReadSeries { .. }
            | Self::ReadCollections
            | Self::ReadCollection { .. }
            | Self::ReadLikes
            | Self::ReadHistory
            | Self::ReadSearch { .. }
            | Self::ReadAo3
            | Self::ReadAo3Work { .. }
            | Self::ReadAo3Tag { .. }
            | Self::ReadTranslations
            | Self::ReaderNovel { .. }
            | Self::ReaderManga { .. } => Some(DesktopSpace::Read),
            Self::Auth
            | Self::Setup
            | Self::Search { .. }
            | Self::Settings { .. }
            | Self::Admin { .. } => None,
        }
    }

    /// Parse a server-returned client route (`/watch/item/1`, `/read/work/3`, ...).
    #[must_use]
    pub fn parse_client_route(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches('/');
        let parts: Vec<&str> = trimmed.split('/').collect();
        match parts.as_slice() {
            ["watch", "item", id] => id.parse().ok().map(|id| Self::WatchItem { id }),
            ["watch", "series", id] => id.parse().ok().map(|id| Self::WatchSeries { id }),
            ["watch", "libraries", id] => id.parse().ok().map(|id| Self::WatchLibrary {
                id,
                name: format!("Library #{id}"),
            }),
            ["read", "work", id] => id.parse().ok().map(|id| Self::ReadWork { id }),
            ["read", "series", id] => id.parse().ok().map(|id| Self::ReadSeries { id }),
            ["read", "libraries", id] => id.parse().ok().map(|id| Self::ReadLibrary {
                id,
                name: format!("Library #{id}"),
            }),
            ["read", "ao3", "work", ao3_id] => Some(Self::ReadAo3Work {
                ao3_id: (*ao3_id).to_owned(),
            }),
            ["read", "ao3", "tag", tag] => Some(Self::ReadAo3Tag {
                tag: (*tag).to_owned(),
            }),
            ["read", "translations"] => Some(Self::ReadTranslations),
            _ => None,
        }
    }
}
