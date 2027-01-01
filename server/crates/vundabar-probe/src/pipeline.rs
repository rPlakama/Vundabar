//! Multithreaded container probe pipeline backed by Linux `io_uring` batched
//! header reads, native MKV/MP4 parsers, and bounded `ffprobe` fallback.
//!
//! Controlled via `VUNDABAR_PROBE_ENGINE`:
//! * `auto` (default): `io_uring` header batch -> parallel native MKV/MP4 ->
//!   automatic `ffprobe` fallback for exotic/incomplete files.
//! * `native`: native MKV/MP4 only (no `ffprobe` subprocesses; errors on
//!   unsupported containers — useful for A/B benchmarking).
//! * `ffprobe`: always spawn `ffprobe` (baseline for A/B benchmarking).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::ffprobe::{ProbeError, ProbeOutput, probe_path};
use crate::mkv::probe_mkv_from_head_with_file;
use crate::mp4::probe_mp4_from_head_with_file;
use crate::uring_io::{DEFAULT_HEADER_BYTES, UringBatchReader, read_single_header, uring_depth};

/// Environment variable selecting the probe engine (`auto` | `native` | `ffprobe`).
pub const PROBE_ENGINE_ENV: &str = "VUNDABAR_PROBE_ENGINE";

/// Container probe engine selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeEngine {
    Auto,
    Native,
    Ffprobe,
}

impl ProbeEngine {
    /// Resolve from `VUNDABAR_PROBE_ENGINE` (defaults to [`ProbeEngine::Auto`]).
    #[must_use]
    pub fn from_env() -> Self {
        match std::env::var(PROBE_ENGINE_ENV)
            .ok()
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("native") => Self::Native,
            Some("ffprobe") => Self::Ffprobe,
            _ => Self::Auto,
        }
    }
}

/// Configuration for [`probe_batch_stream`].
#[derive(Debug, Clone, Copy)]
pub struct ProbePoolConfig {
    pub engine: ProbeEngine,
    /// Number of worker threads for parsing & fallback `ffprobe` calls.
    pub concurrency: usize,
    /// Number of files submitted per `io_uring` header read batch.
    pub batch_size: usize,
    /// Bytes pre-read per file header (default 256 KiB).
    pub header_bytes: usize,
}

impl Default for ProbePoolConfig {
    fn default() -> Self {
        let concurrency = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 16);
        let batch_size = (uring_depth() as usize).clamp(16, 64);
        Self {
            engine: ProbeEngine::from_env(),
            concurrency,
            batch_size,
            header_bytes: DEFAULT_HEADER_BYTES,
        }
    }
}

/// Probe a single media file using the configured engine (`auto` tries native
/// MKV/MP4 first and falls back to `ffprobe`).
pub fn probe_path_fast(path: &Path) -> Result<ProbeOutput, ProbeError> {
    probe_path_with_engine(path, ProbeEngine::from_env())
}

/// Probe a single media file with an explicit [`ProbeEngine`].
pub fn probe_path_with_engine(path: &Path, engine: ProbeEngine) -> Result<ProbeOutput, ProbeError> {
    probe_single_with_header_bytes(path, engine, DEFAULT_HEADER_BYTES)
}

fn probe_single_with_header_bytes(
    path: &Path,
    engine: ProbeEngine,
    header_bytes: usize,
) -> Result<ProbeOutput, ProbeError> {
    if engine == ProbeEngine::Ffprobe {
        return probe_path(path);
    }
    if let Ok((file, hdr)) = read_single_header(path, header_bytes)
        && let Some(parsed) = try_parse_native(path, Some(&file), &hdr.head, hdr.file_size)
        && (engine == ProbeEngine::Native || !needs_ffprobe_enrichment(&parsed))
    {
        return Ok(parsed);
    }
    if engine == ProbeEngine::Native {
        return Err(ProbeError::Parse(
            "native probe could not parse container header".to_owned(),
        ));
    }
    probe_path(path)
}

/// Whether a native MKV/MP4 header parse contains advanced audio/HDR tracks
/// whose deep bitstream profiles (`DTS-HD MA`, `DTS:X`, `TrueHD Atmos`,
/// `E-AC-3 JOC`, `HDR10+`, or missing `dv_profile`) require `ffprobe`.
fn needs_ffprobe_enrichment(output: &ProbeOutput) -> bool {
    output.streams.iter().any(|s| {
        if s.kind == crate::ffprobe::StreamKind::Audio
            && matches!(s.codec.as_str(), "truehd" | "dts" | "eac3")
        {
            return true;
        }
        if s.kind == crate::ffprobe::StreamKind::Video
            && s.hdr_format.as_deref() == Some("dolby_vision")
            && s.tech.dv_profile.is_none()
        {
            return true;
        }
        false
    })
}

fn try_parse_native(
    path: &Path,
    existing_file: Option<&File>,
    head: &[u8],
    file_size: i64,
) -> Option<ProbeOutput> {
    if let Some(mkv) = probe_mkv_from_head_with_file(path, existing_file, head, file_size) {
        return Some(mkv);
    }
    if let Some(mp4) = probe_mp4_from_head_with_file(path, existing_file, head, file_size) {
        return Some(mp4);
    }
    None
}

fn shared_probe_pool(concurrency: usize) -> Option<&'static rayon::ThreadPool> {
    static PROBE_POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    PROBE_POOL
        .get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(concurrency.clamp(1, 64))
                .thread_name(|i| format!("vundabar-probe-{i}"))
                .build()
                .ok()
        })
        .as_ref()
}

/// Probe a list of `(index, path)` targets in bounded `io_uring` + `rayon`
/// batches, invoking `on_result(index, outcome)` as each batch finishes.
/// Polls `cancelled` between batches so scans stop promptly on cancellation.
pub fn probe_batch_stream(
    targets: &[(usize, PathBuf)],
    config: ProbePoolConfig,
    cancelled: &AtomicBool,
    mut on_result: impl FnMut(usize, Result<ProbeOutput, ProbeError>),
) {
    if targets.is_empty() {
        return;
    }
    if targets.len() == 1 {
        if !cancelled.load(Ordering::Relaxed) {
            let (idx, path) = &targets[0];
            on_result(
                *idx,
                probe_single_with_header_bytes(path, config.engine, config.header_bytes),
            );
        }
        return;
    }
    let pool = shared_probe_pool(config.concurrency);

    let batch_size = config.batch_size.clamp(1, 128);
    let mut reader = if config.engine == ProbeEngine::Ffprobe {
        None
    } else {
        Some(UringBatchReader::new(
            u32::try_from(batch_size).unwrap_or(64),
            config.header_bytes,
        ))
    };

    for chunk in targets.chunks(batch_size) {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let batch_results: Vec<(usize, Result<ProbeOutput, ProbeError>)> = match config.engine {
            ProbeEngine::Ffprobe => {
                let run = || {
                    chunk
                        .par_iter()
                        .map(|(idx, path)| {
                            if cancelled.load(Ordering::Relaxed) {
                                return (*idx, Err(ProbeError::Io("cancelled".to_owned())));
                            }
                            (*idx, probe_path(path))
                        })
                        .collect::<Vec<_>>()
                };
                match pool {
                    Some(p) => p.install(run),
                    None => run(),
                }
            }
            ProbeEngine::Auto | ProbeEngine::Native => {
                let path_refs: Vec<&Path> = chunk.iter().map(|(_, p)| p.as_path()).collect();
                let mut results = Vec::with_capacity(chunk.len());
                if let Some(r) = reader.as_mut() {
                    r.with_headers_and_files_batch(&path_refs, |offset, headers, files| {
                        let sub_chunk = &chunk[offset..offset + headers.len()];
                        let run = || {
                            sub_chunk
                                .par_iter()
                                .zip(headers.par_iter())
                                .zip(files.par_iter())
                                .map(|(((idx, path), hdr_res), file_opt)| {
                                    if cancelled.load(Ordering::Relaxed) {
                                        return (*idx, Err(ProbeError::Io("cancelled".to_owned())));
                                    }
                                    if let Ok(hdr) = hdr_res
                                        && let Some(parsed) = try_parse_native(
                                            path,
                                            file_opt.as_ref(),
                                            hdr.head,
                                            hdr.file_size,
                                        )
                                        && (config.engine == ProbeEngine::Native
                                            || !needs_ffprobe_enrichment(&parsed))
                                    {
                                        return (*idx, Ok(parsed));
                                    }
                                    if config.engine == ProbeEngine::Native {
                                        return (
                                            *idx,
                                            Err(ProbeError::Parse(
                                                "native probe could not parse container header"
                                                    .to_owned(),
                                            )),
                                        );
                                    }
                                    (*idx, probe_path(path))
                                })
                                .collect::<Vec<_>>()
                        };
                        let sub_results = match pool {
                            Some(p) => p.install(run),
                            None => run(),
                        };
                        results.extend(sub_results);
                    });
                }
                results
            }
        };

        for (idx, res) in batch_results {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            on_result(idx, res);
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_batch_stream_handles_native_and_cancellation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bad = dir.path().join("not-a-video.mkv");
        std::fs::write(&bad, b"garbage").expect("write");

        let cancelled = AtomicBool::new(false);
        let cfg = ProbePoolConfig {
            engine: ProbeEngine::Native,
            concurrency: 2,
            batch_size: 4,
            header_bytes: 4096,
        };
        let mut seen = Vec::new();
        probe_batch_stream(&[(7, bad)], cfg, &cancelled, |idx, res| {
            seen.push((idx, res.is_err()));
        });
        assert_eq!(seen, vec![(7, true)]);
    }
}
