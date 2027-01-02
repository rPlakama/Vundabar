//! Vundabar shared wire DTOs and domain enums.
//!
//! This crate is the single source of truth for the HTTP/JSON + SSE contract
//! between `vundabar-server`, the Web Shell and the Android client. It must
//! compile for both Linux and `wasm32-unknown-unknown` with zero OS-specific
//! dependencies; only `serde` is required.

pub mod admin;
pub mod ao3_tags;
pub mod auth;
pub mod error;
pub mod events;
pub mod library;
pub mod listen;
pub mod listen_metadata;
pub mod palette;
pub mod preferences;
pub mod qr_auth;
pub mod read;
pub mod search;
pub mod sync;
pub mod watch;
pub mod watch_playback;

pub use admin::*;
pub use ao3_tags::*;
pub use auth::*;
pub use error::*;
pub use events::*;
pub use library::*;
pub use listen::*;
pub use listen_metadata::*;
pub use palette::*;
pub use preferences::*;
pub use qr_auth::*;
pub use read::*;
pub use search::*;
pub use sync::*;
pub use watch::*;
pub use watch_playback::*;
