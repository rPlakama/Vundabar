//! Vundabar Desktop Linux client (Musika architectural lineage).
//!
//! Two-process split:
//! - `vundabar-desktop`: lean headless core daemon owning local SQLite WAL
//!   storage, server health probes, SSE live events, offline progress sync,
//!   artwork/page cache, native `mpv` playback IPC, and private Unix sockets.
//! - `vundabar-desktop-ui`: disposable GPUI window child rendering the live
//!   1:1 Material Design 3 UI and dispatching typed RPC intents back to the core.

#[cfg(not(target_os = "linux"))]
compile_error!("vundabar-desktop targets x86_64-linux only");

pub mod client;
mod client_admin;
mod client_auth;
mod client_read;
mod client_watch;
pub mod covers;
pub mod daemon;
mod daemon_rpc;
pub mod launcher;
pub mod paths;
pub mod peercred;
pub mod player;
pub mod prefs;
pub mod protocol;
pub mod protocol_rpc;
mod rpc_admin;
mod rpc_auth;
mod rpc_read;
mod rpc_watch;
pub mod secret;
mod sse;
pub mod sse_parser;
pub mod store;
pub mod store_ext;
pub mod trace;

#[cfg(feature = "gpuui")]
pub mod ui;
