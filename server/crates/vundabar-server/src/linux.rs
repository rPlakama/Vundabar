//! Linux-only compile guard (W0-C2 / AGENTS.md §1.2).
//!
//! Vundabar targets `x86_64-linux` exclusively for server runtime, CI and
//! packaging. Non-Linux targets fail the build with a clear message instead of
//! silently producing an unsupported binary.

#[cfg(not(target_os = "linux"))]
compile_error!("vundabar-server targets Linux only (x86_64-linux); Windows/macOS are unsupported");

#[cfg(target_os = "linux")]
pub use std::os::unix::fs::MetadataExt;
