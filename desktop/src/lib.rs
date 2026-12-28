//! Vundabar Linux Desktop client — standalone Tauri 2 shell over the live Web UI
//! with hybrid native `mpv` JSON IPC playback.

#[cfg(not(target_os = "linux"))]
compile_error!("vundabar-desktop targets x86_64-linux only");

pub mod bridge;
pub mod client;
pub mod client_watch;
pub mod config;
pub mod paths;
pub mod player;
pub mod prefs;
pub mod protocol;
pub mod secret;
pub mod trace;
