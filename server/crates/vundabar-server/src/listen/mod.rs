//! Listen Space server module: music library scanning, catalog/home/progress
//! routes, Range direct streaming, cover artwork and the Subsonic-compatible
//! bridge.
//!
//! Routes (mounted under `/api/v1` via `listen::router`):
//! - `GET  /listen/home` — shelves (`libraries`, `recent_tracks`,
//!   `recent_albums`, `continue_tracks`)
//! - `GET  /listen/libraries` — accessible Listen libraries
//! - `GET  /listen/libraries/{id}/albums` — keyset-paginated albums
//! - `GET  /listen/libraries/{id}/tracks` — keyset-paginated tracks
//! - `GET  /listen/albums/{id}` — album + ordered tracks + palette
//! - `GET  /listen/artists/{id}` — artist + albums + tracks
//! - `GET  /listen/tracks/{id}` — track detail + audio metadata + progress
//! - `POST /listen/tracks/{id}/progress` — upsert progress / play history
//! - `POST /listen/tracks/{id}/like` — like toggle
//! - `GET  /listen/likes`, `GET /listen/history`
//! - `GET|HEAD /listen/stream/direct/{audio_file_id}` — Range/206/416/ETag
//! - `GET  /listen/artwork/albums/{id}/cover` — cached cover bytes
//!
//! Subsonic bridge (`listen::subsonic::router`, mounted at the application
//! root): `/rest/ping`, `getMusicFolders`, `getAlbumList2`, `getAlbum`,
//! `getArtist`, `stream`, `scrobble`, `getCoverArt` (+ `.view` aliases).
//!
//! Every catalog/stream/artwork route enforces authentication + `read:listen`
//! scope + library ACL through `listen::access`; users never see tracks,
//! albums, artists, covers or audio files from ungranted libraries.

pub mod access;
pub mod artwork;
pub mod cards;
pub mod catalog;
pub mod catalog_browse;
pub mod discover;
pub mod home;
mod lyrics_local;
pub mod metadata_api;
pub mod playback;
pub mod progress;
mod query;
pub mod scanner;
mod scanner_store;
pub mod subsonic;
mod subsonic_auth;
mod subsonic_extra;
mod subsonic_map;
mod tags;
pub mod transcode;

use std::sync::Arc;

use axum::Router;

use crate::state::AppState;

/// Listen Space routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(home::router())
        .merge(catalog::router())
        .merge(catalog_browse::router())
        .merge(metadata_api::router())
        .merge(progress::router())
        .merge(playback::router())
        .merge(artwork::router())
        .merge(subsonic::router())
}

#[cfg(test)]
#[path = "tests/mod.rs"]
mod tests;
