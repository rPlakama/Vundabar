//! Vundabar server library: Axum HTTP/SSE API, SQLite WAL persistence, auth/
//! RBAC/ACL, scanners, playback/reader pipelines and embedded Web Shell.
//!
//! The binary (`main.rs`) is a thin wrapper around [`build_state`] and
//! [`build_app`]; integration tests use the same entry points with temporary
//! storage directories.

#![cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "linux.rs fails the build earlier")
)]

pub mod activity;
pub mod admin;
pub mod assets;
pub mod auth;
pub mod collections;
pub mod config;
pub mod db;
pub mod error;
pub mod events;
pub mod http;
pub mod internal_rpc;
pub mod jobs;
pub mod linux;
pub mod listen;
pub mod paths;
pub mod preferences;
pub mod progress_sync;
pub mod progress_sync_batch;
pub mod public;
pub mod read;
pub mod router;
pub mod scanners;
pub mod search;
pub mod settings;
pub mod startup_trace;
pub mod state;
pub mod watch;

pub use router::build_app;
pub use state::{AppState, build_state};
