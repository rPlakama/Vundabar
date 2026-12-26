//! Vundabar Desktop Linux client (Musika architectural lineage).
//!
//! Two-process split:
//! - `vundabar-desktop`: lean headless core daemon owning local SQLite WAL
//!   storage, server health probes, Watch/Read snapshot caching, and the
//!   private `ipc.sock` + `daemon.sock` Unix domain sockets.
//! - `vundabar-desktop-ui`: disposable GPUI window child rendering the live
//!   state stream and dispatching typed intents back to the core.

#[cfg(not(target_os = "linux"))]
compile_error!("vundabar-desktop targets x86_64-linux only");

pub mod client;
pub mod daemon;
pub mod launcher;
pub mod paths;
pub mod peercred;
pub mod protocol;
pub mod secret;
pub mod store;
pub mod trace;

#[cfg(feature = "gpuui")]
pub mod ui;
