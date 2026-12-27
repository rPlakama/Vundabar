//! Vundabar Desktop Linux client (Musika architectural lineage).
//!
//! Two-process split:
//! - `vundabar-desktop`: lean headless core daemon owning local SQLite WAL
//!   storage, server health probes, Watch/Read snapshot caching, artwork/page
//!   cache, native `mpv` playback IPC, and the private `ipc.sock` + `daemon.sock`
//!   Unix domain sockets.
//! - `vundabar-desktop-ui`: disposable GPUI window child rendering the live
//!   1:1 Material Design 3 UI and dispatching typed RPC intents back to the core.

#[cfg(not(target_os = "linux"))]
compile_error!("vundabar-desktop targets x86_64-linux only");

pub mod client;
mod client_endpoints;
pub mod covers;
pub mod daemon;
mod daemon_rpc;
pub mod launcher;
pub mod paths;
pub mod peercred;
pub mod player;
pub mod protocol;
pub mod secret;
pub mod store;
pub mod trace;

#[cfg(feature = "gpuui")]
pub mod ui;
