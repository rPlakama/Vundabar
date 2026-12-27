//! Cached runtime capability probe of the server's `ffmpeg` binary
//! (`-encoders`, `-filters`, `-bsfs`, `-hwaccels`, and `/dev/dri/renderD128`).
//!
//! Run once per server process via `tokio::sync::OnceCell` off the async
//! runtime (`spawn_blocking`).

use std::path::Path;
use std::process::Command;

use tokio::sync::OnceCell;

const FFMPEG_ENV: &str = "VUNDABAR_FFMPEG";

/// Detected server-side FFmpeg compatibility capabilities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerMediaCaps {
    pub has_libplacebo: bool,
    pub has_tonemap_opencl: bool,
    pub has_tonemap_vaapi: bool,
    pub has_zscale: bool,
    pub has_tonemap: bool,
    pub has_filter_units: bool,
    pub has_eac3: bool,
    pub has_ac3: bool,
    pub has_libopus: bool,
    pub has_aac: bool,
    pub has_vulkan: bool,
    pub has_opencl: bool,
    pub has_vaapi: bool,
    pub has_dri_render_node: bool,
}

impl ServerMediaCaps {
    /// Whether the server can accurately tone-map Dolby Vision Profile 5 (IPT-PQ-C2).
    #[must_use]
    pub const fn can_tonemap_dv_p5(self) -> bool {
        self.has_libplacebo && self.has_vulkan && self.has_dri_render_node
    }
}

static CACHED_CAPS: OnceCell<ServerMediaCaps> = OnceCell::const_new();

/// Return the cached FFmpeg capability snapshot (probed once on first use).
pub async fn server_media_caps() -> ServerMediaCaps {
    *CACHED_CAPS
        .get_or_init(|| async {
            tokio::task::spawn_blocking(probe_ffmpeg_caps_blocking)
                .await
                .unwrap_or_default()
        })
        .await
}

fn probe_ffmpeg_caps_blocking() -> ServerMediaCaps {
    let bin = std::env::var(FFMPEG_ENV).unwrap_or_else(|_| "ffmpeg".to_owned());
    let filters = run_list(&bin, "-filters");
    let encoders = run_list(&bin, "-encoders");
    let bsfs = run_list(&bin, "-bsfs");
    let hwaccels = run_list(&bin, "-hwaccels");
    let has_dri_render_node = Path::new("/dev/dri/renderD128").exists();

    ServerMediaCaps {
        has_libplacebo: contains_token(&filters, "libplacebo"),
        has_tonemap_opencl: contains_token(&filters, "tonemap_opencl"),
        has_tonemap_vaapi: contains_token(&filters, "tonemap_vaapi"),
        has_zscale: contains_token(&filters, "zscale"),
        has_tonemap: contains_token(&filters, "tonemap"),
        has_filter_units: contains_token(&bsfs, "filter_units"),
        has_eac3: contains_token(&encoders, "eac3"),
        has_ac3: contains_token(&encoders, "ac3"),
        has_libopus: contains_token(&encoders, "libopus"),
        has_aac: contains_token(&encoders, "aac"),
        has_vulkan: contains_token(&hwaccels, "vulkan"),
        has_opencl: contains_token(&hwaccels, "opencl"),
        has_vaapi: contains_token(&hwaccels, "vaapi"),
        has_dri_render_node,
    }
}

fn run_list(bin: &str, flag: &str) -> String {
    Command::new(bin)
        .args(["-hide_banner", flag])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default()
}

fn contains_token(output: &str, token: &str) -> bool {
    output
        .lines()
        .any(|line| line.split_whitespace().any(|word| word == token))
}
