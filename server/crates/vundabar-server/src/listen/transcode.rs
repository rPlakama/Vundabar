//! On-demand read-only FFmpeg audio transcoding fallback for containers that
//! browsers or native clients cannot direct-play (especially WMA, APE, WavPack,
//! or explicit `?format=`/`maxBitRate` requests from Subsonic clients).
//!
//! Direct-play remains the default zero-overhead path.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use futures_util::stream;
use tokio::io::AsyncReadExt as _;
use tokio::process::{Child, Command};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::{AppError, AppResult};

/// Maximum concurrent on-demand audio transcode processes.
const MAX_AUDIO_TRANSCODES: usize = 4;
const STREAM_CHUNK_BYTES: usize = 32 * 1024;

static TRANSCODE_SLOTS: std::sync::OnceLock<Arc<Semaphore>> = std::sync::OnceLock::new();

fn transcode_semaphore() -> Arc<Semaphore> {
    Arc::clone(TRANSCODE_SLOTS.get_or_init(|| Arc::new(Semaphore::new(MAX_AUDIO_TRANSCODES))))
}

/// True when `container` typically lacks native browser/Android decoders and
/// should automatically fall back to server-side transcoding when requested.
#[must_use]
pub fn needs_audio_transcode(container: &str) -> bool {
    matches!(
        container.trim().to_ascii_lowercase().as_str(),
        "wma" | "asf" | "ape" | "wv" | "wavpack"
    )
}

/// Output transcode format profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTargetFormat {
    Flac,
    Opus,
    Mp3,
    Aac,
    Wav,
}

impl AudioTargetFormat {
    /// Parse an optional user/Subsonic format name (`flac`, `opus`, `mp3`, `aac`, `wav`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "flac" => Some(Self::Flac),
            "opus" | "ogg" => Some(Self::Opus),
            "mp3" => Some(Self::Mp3),
            "aac" | "m4a" => Some(Self::Aac),
            "wav" => Some(Self::Wav),
            _ => None,
        }
    }

    /// HTTP `Content-Type` header for this output format.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Flac => "audio/flac",
            Self::Opus => "audio/ogg",
            Self::Mp3 => "audio/mpeg",
            Self::Aac => "audio/mp4",
            Self::Wav => "audio/wav",
        }
    }

    const fn ffmpeg_args(self) -> &'static [&'static str] {
        match self {
            Self::Flac => &["-c:a", "flac", "-f", "flac"],
            Self::Opus => &["-c:a", "libopus", "-b:a", "160k", "-f", "ogg"],
            Self::Mp3 => &["-c:a", "libmp3lame", "-b:a", "256k", "-f", "mp3"],
            Self::Aac => &[
                "-c:a",
                "aac",
                "-b:a",
                "256k",
                "-movflags",
                "frag_keyframe+empty_moov+default_base_moof",
                "-f",
                "mp4",
            ],
            Self::Wav => &["-c:a", "pcm_s16le", "-f", "wav"],
        }
    }
}

struct ChildGuard {
    child: Child,
    _permit: OwnedSemaphorePermit,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Spawn a bounded read-only FFmpeg audio transcode and stream stdout directly.
pub async fn stream_transcoded_audio(
    input: &Path,
    format: AudioTargetFormat,
    max_bitrate_kbps: Option<u32>,
) -> AppResult<Response> {
    let permit = transcode_semaphore().try_acquire_owned().map_err(|_| {
        AppError::new(
            vundabar_types::ErrorCode::ServiceUnavailable,
            "audio transcode pool is busy",
        )
    })?;
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-nostdin")
        .arg("-i")
        .arg(input)
        .arg("-vn")
        .arg("-map")
        .arg("0:a:0");
    cmd.args(format.ffmpeg_args());
    if let Some(kbps) = max_bitrate_kbps.filter(|&k| k > 0 && k <= 2000)
        && matches!(
            format,
            AudioTargetFormat::Opus | AudioTargetFormat::Mp3 | AudioTargetFormat::Aac
        )
    {
        cmd.arg("-b:a").arg(format!("{kbps}k"));
    }
    cmd.arg("pipe:1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| {
        AppError::new(
            vundabar_types::ErrorCode::ServiceUnavailable,
            format!("ffmpeg unavailable: {err}"),
        )
    })?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.start_kill();
        return Err(AppError::internal("ffmpeg stdout pipe missing"));
    };
    let guard = ChildGuard {
        child,
        _permit: permit,
    };
    let byte_stream = stream::unfold(
        (stdout, guard, vec![0u8; STREAM_CHUNK_BYTES]),
        |(mut stdout, guard, mut buf)| async move {
            match stdout.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    let chunk = axum::body::Bytes::copy_from_slice(&buf[..n]);
                    Some((Ok::<_, std::io::Error>(chunk), (stdout, guard, buf)))
                }
                Err(err) => Some((Err(err), (stdout, guard, buf))),
            }
        },
    );
    let mut response = Response::new(Body::from_stream(byte_stream));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.content_type()),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("none"));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Ok(response)
}
