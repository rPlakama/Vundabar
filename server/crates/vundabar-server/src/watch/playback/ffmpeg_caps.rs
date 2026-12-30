//! Cached runtime capability probe of the server's `ffmpeg` binary
//! (`-encoders`, `-filters`, `-bsfs`, `-hwaccels`, and the VAAPI render node).
//!
//! Run once per server process via `tokio::sync::OnceCell` off the async
//! runtime (`spawn_blocking`), executing the four queries in parallel with a
//! hard per-command timeout.

use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tokio::sync::OnceCell;

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_POLL_INTERVAL: Duration = Duration::from_millis(10);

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

#[derive(Debug, Default)]
struct FullCaps {
    media: ServerMediaCaps,
    encoders: HashSet<String>,
}

static CACHED_FULL: OnceCell<FullCaps> = OnceCell::const_new();

async fn full_caps() -> &'static FullCaps {
    CACHED_FULL
        .get_or_init(|| async {
            tokio::task::spawn_blocking(probe_ffmpeg_caps_blocking)
                .await
                .unwrap_or_default()
        })
        .await
}

/// Return the cached FFmpeg capability snapshot (probed once on first use).
pub async fn server_media_caps() -> ServerMediaCaps {
    full_caps().await.media
}

/// Return the cached set of encoder names reported by `ffmpeg -encoders`
/// (reusing the same one-shot probe as [`server_media_caps`]).
pub async fn available_encoders() -> &'static HashSet<String> {
    &full_caps().await.encoders
}

/// Non-blocking cache lookup for whether `encoder` was seen in an already-completed
/// capability probe. Returns `None` if the probe has not run yet.
#[must_use]
pub fn has_encoder_cached(encoder: &str) -> Option<bool> {
    CACHED_FULL
        .get()
        .map(|caps| caps.encoders.contains(encoder))
}

fn probe_ffmpeg_caps_blocking() -> FullCaps {
    let bin = super::ffmpeg::ffmpeg_bin();
    let bin_ref = bin.as_str();
    let (filters, encoders_raw, bsfs, hwaccels) = std::thread::scope(|scope| {
        let h_filters = scope.spawn(|| run_list(bin_ref, "-filters"));
        let h_encoders = scope.spawn(|| run_list(bin_ref, "-encoders"));
        let h_bsfs = scope.spawn(|| run_list(bin_ref, "-bsfs"));
        let hwaccels = run_list(bin_ref, "-hwaccels");
        (
            h_filters.join().unwrap_or_default(),
            h_encoders.join().unwrap_or_default(),
            h_bsfs.join().unwrap_or_default(),
            hwaccels,
        )
    });
    let encoders = parse_encoder_names(&encoders_raw);
    let has_dri_render_node = Path::new(super::ffmpeg::VAAPI_DEVICE).exists();

    let media = ServerMediaCaps {
        has_libplacebo: contains_token(&filters, "libplacebo"),
        has_tonemap_opencl: contains_token(&filters, "tonemap_opencl"),
        has_tonemap_vaapi: contains_token(&filters, "tonemap_vaapi"),
        has_zscale: contains_token(&filters, "zscale"),
        has_tonemap: contains_token(&filters, "tonemap"),
        has_filter_units: contains_token(&bsfs, "filter_units"),
        has_eac3: encoders.contains("eac3"),
        has_ac3: encoders.contains("ac3"),
        has_libopus: encoders.contains("libopus"),
        has_aac: encoders.contains("aac"),
        has_vulkan: contains_token(&hwaccels, "vulkan"),
        has_opencl: contains_token(&hwaccels, "opencl"),
        has_vaapi: contains_token(&hwaccels, "vaapi"),
        has_dri_render_node,
    };
    FullCaps { media, encoders }
}

fn parse_encoder_names(output: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(flags) = parts.next() else {
            continue;
        };
        // Encoder rows look like ` V....D libx264  description`.
        if flags.len() != 6 {
            continue;
        }
        if !matches!(flags.as_bytes().first(), Some(b'V' | b'A' | b'S')) {
            continue;
        }
        if let Some(name) = parts.next() {
            names.insert(name.to_owned());
        }
    }
    names
}

fn run_list(bin: &str, flag: &str) -> String {
    let Ok(mut child) = Command::new(bin)
        .args(["-hide_banner", flag])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return String::new();
    };
    // Drain stdout on a helper thread so large outputs cannot deadlock the pipe
    // while we enforce the timeout via `try_wait`.
    let stdout_handle = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            buf
        })
    });
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(PROBE_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let Some(status) = status else {
        // Do not block past the timeout waiting on a stalled pipe reader.
        drop(stdout_handle);
        return String::new();
    };
    let bytes = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if !status.success() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn contains_token(output: &str, token: &str) -> bool {
    output
        .lines()
        .any(|line| line.split_whitespace().any(|word| word == token))
}
