//! Framed binary/JSON protocol between the headless core (`vundabar-desktop`)
//! and its disposable GPUI window child (`vundabar-desktop-ui`).
//!
//! Frame wire layout (8-byte little-endian header + payload):
//! ```text
//! u32 payload_len | u8 kind | u8 flags | u16 reserved | payload[payload_len]
//! ```

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use vundabar_types::{AccountRole, MediaSpace, ReadHomeDto, WatchHomeDto, WatchSegmentDto};

use crate::prefs::DesktopPrefs;
pub use crate::protocol_rpc::UiRequest;

/// Current framed core/UI protocol version.
pub const PROTO_VERSION: u16 = 2;

/// Fixed frame header size in bytes (`u32 + u8 + u8 + u16`).
pub const FRAME_HEADER_LEN: usize = 8;

/// Maximum allowed frame payload length (16 MiB).
pub const MAX_FRAME_PAYLOAD: usize = 16 * 1024 * 1024;

/// Maximum line length accepted on the text `ipc.sock` control socket (64 KiB).
pub const MAX_IPC_LINE_BYTES: usize = 64 * 1024;

/// Active top-level media space in the desktop client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DesktopSpace {
    #[default]
    Watch,
    Read,
}

impl DesktopSpace {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Watch => "watch",
            Self::Read => "read",
        }
    }

    #[must_use]
    pub fn to_media_space(self) -> MediaSpace {
        match self {
            Self::Watch => MediaSpace::Watch,
            Self::Read => MediaSpace::Read,
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "watch" => Some(Self::Watch),
            "read" => Some(Self::Read),
            _ => None,
        }
    }
}

/// Connectivity status published by the core daemon's background health probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ServerConnectivity {
    #[default]
    Connecting,
    Online,
    Offline,
    AuthRequired,
}

/// Track exposed by `mpv`'s `track-list` JSON property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvTrack {
    pub id: i64,
    pub kind: String,
    pub lang: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
}

/// Chapter exposed by `mpv` / Vundabar detail metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvChapter {
    pub index: i64,
    pub title: String,
    pub start_ms: i64,
}

/// Live scan entry pushed from SSE `/api/v1/events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveScanState {
    pub library_id: i64,
    pub library_name: String,
    pub phase: String,
    pub files_total: u64,
    pub files_done: u64,
    pub done: bool,
}

/// Live job entry pushed from SSE `/api/v1/events`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveJobState {
    pub job_id: String,
    pub kind: String,
    pub label: String,
    pub status: String,
    pub pct: Option<f32>,
    pub message: Option<String>,
    pub done: bool,
}

/// Live native `mpv` playback state mirrored to the GPUI mini-dock and modal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NowPlayingState {
    pub item_id: i64,
    pub title: String,
    pub paused: bool,
    pub position_ms: i64,
    pub duration_ms: i64,
    #[serde(default = "default_volume")]
    pub volume: f64,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default)]
    pub sub_delay_secs: f64,
    #[serde(default)]
    pub audio_tracks: Vec<MpvTrack>,
    #[serde(default)]
    pub sub_tracks: Vec<MpvTrack>,
    #[serde(default)]
    pub selected_aid: Option<i64>,
    #[serde(default)]
    pub selected_sid: Option<i64>,
    #[serde(default)]
    pub chapters: Vec<MpvChapter>,
    #[serde(default)]
    pub current_chapter: Option<i64>,
    #[serde(default)]
    pub skip_segments: Vec<WatchSegmentDto>,
    #[serde(default)]
    pub playback_mode: String,
    #[serde(default)]
    pub fallback_hls_url: Option<String>,
    #[serde(default)]
    pub next_item_id: Option<i64>,
    #[serde(default)]
    pub next_item_title: Option<String>,
    #[serde(default)]
    pub auto_play_next: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

fn default_volume() -> f64 {
    100.0
}

fn default_speed() -> f64 {
    1.0
}

/// Published desktop state snapshot rendered by `vundabar-desktop-ui`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DesktopStateSnapshot {
    pub seq: u64,
    pub server_url: String,
    pub server_version: Option<String>,
    pub connectivity: ServerConnectivity,
    pub active_space: DesktopSpace,
    pub authenticated: bool,
    #[serde(default)]
    pub needs_setup: bool,
    #[serde(default)]
    pub external_bridge_limited: bool,
    #[serde(default = "default_true")]
    pub ao3_available: bool,
    #[serde(default = "default_true")]
    pub translations_available: bool,
    pub username: Option<String>,
    #[serde(default)]
    pub role: Option<AccountRole>,
    pub offline_permanent_count: i64,
    pub offline_cache_bytes: i64,
    #[serde(default)]
    pub active_scans: Vec<LiveScanState>,
    #[serde(default)]
    pub active_jobs: Vec<LiveJobState>,
    #[serde(default)]
    pub prefs: DesktopPrefs,
    pub watch_home: Option<WatchHomeDto>,
    pub read_home: Option<ReadHomeDto>,
    #[serde(default)]
    pub now_playing: Option<NowPlayingState>,
    pub last_error: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Client role sent during handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientRole {
    Ui,
    Control,
}

/// Wire frame kind discriminant (`u8` in the 8-byte header).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    Hello = 1,
    Welcome = 2,
    Reject = 3,
    Ping = 4,
    Pong = 5,
    Bye = 6,
    Activate = 7,
    StateSnapshot = 8,
    Request = 9,
    Reply = 10,
    Event = 11,
}

impl FrameKind {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Hello),
            2 => Some(Self::Welcome),
            3 => Some(Self::Reject),
            4 => Some(Self::Ping),
            5 => Some(Self::Pong),
            6 => Some(Self::Bye),
            7 => Some(Self::Activate),
            8 => Some(Self::StateSnapshot),
            9 => Some(Self::Request),
            10 => Some(Self::Reply),
            11 => Some(Self::Event),
            _ => None,
        }
    }
}

/// Typed framed messages exchanged over `daemon.sock`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonFrame {
    Hello {
        proto: u16,
        role: ClientRole,
        client_version: String,
    },
    Welcome {
        proto: u16,
        core_version: String,
    },
    Reject {
        code: String,
        message: String,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
    Bye {
        reason: String,
    },
    Activate,
    StateSnapshot(Box<DesktopStateSnapshot>),
    Request {
        id: u64,
        request: Box<UiRequest>,
    },
    Reply {
        id: u64,
        ok: bool,
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<serde_json::Value>,
    },
    Event {
        kind: String,
        message: String,
    },
}

impl DaemonFrame {
    #[must_use]
    pub fn kind(&self) -> FrameKind {
        match self {
            Self::Hello { .. } => FrameKind::Hello,
            Self::Welcome { .. } => FrameKind::Welcome,
            Self::Reject { .. } => FrameKind::Reject,
            Self::Ping { .. } => FrameKind::Ping,
            Self::Pong { .. } => FrameKind::Pong,
            Self::Bye { .. } => FrameKind::Bye,
            Self::Activate => FrameKind::Activate,
            Self::StateSnapshot(_) => FrameKind::StateSnapshot,
            Self::Request { .. } => FrameKind::Request,
            Self::Reply { .. } => FrameKind::Reply,
            Self::Event { .. } => FrameKind::Event,
        }
    }
}

/// Framing and codec errors for `daemon.sock`.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame payload exceeds {MAX_FRAME_PAYLOAD} bytes ({actual} bytes)")]
    Oversized { actual: usize },
    #[error("unknown frame kind discriminant: {0}")]
    UnknownKind(u8),
    #[error("frame codec error: {0}")]
    Codec(#[from] serde_json::Error),
}

/// Write one framed message onto an async writer.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &DaemonFrame,
) -> Result<(), ProtocolError> {
    let payload = serde_json::to_vec(frame)?;
    if payload.len() > MAX_FRAME_PAYLOAD {
        return Err(ProtocolError::Oversized {
            actual: payload.len(),
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| ProtocolError::Oversized {
        actual: payload.len(),
    })?;
    let mut header = [0u8; FRAME_HEADER_LEN];
    header[0..4].copy_from_slice(&len.to_le_bytes());
    header[4] = frame.kind() as u8;
    header[5] = 0;
    header[6..8].copy_from_slice(&0u16.to_le_bytes());
    writer.write_all(&header).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Read one framed message from an async reader.
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<DaemonFrame, ProtocolError> {
    let mut header = [0u8; FRAME_HEADER_LEN];
    reader.read_exact(&mut header).await?;
    let len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let kind_byte = header[4];
    if FrameKind::from_byte(kind_byte).is_none() {
        return Err(ProtocolError::UnknownKind(kind_byte));
    }
    if len > MAX_FRAME_PAYLOAD {
        return Err(ProtocolError::Oversized { actual: len });
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let frame: DaemonFrame = serde_json::from_slice(&payload)?;
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_roundtrip_and_oversize_rejection() {
        let (mut a, mut b) = tokio::io::duplex(4096);
        let original = DaemonFrame::Hello {
            proto: PROTO_VERSION,
            role: ClientRole::Ui,
            client_version: "0.1.2".to_owned(),
        };
        assert!(write_frame(&mut a, &original).await.is_ok());
        let decoded = read_frame(&mut b).await;
        assert!(decoded.is_ok());
        if let Ok(decoded) = decoded {
            assert_eq!(decoded, original);
        }

        let mut bad_header = [0u8; FRAME_HEADER_LEN];
        let too_big = (MAX_FRAME_PAYLOAD as u32) + 1;
        bad_header[0..4].copy_from_slice(&too_big.to_le_bytes());
        bad_header[4] = FrameKind::Ping as u8;
        assert!(a.write_all(&bad_header).await.is_ok());
        let err = read_frame(&mut b).await;
        assert!(matches!(err, Err(ProtocolError::Oversized { .. })));
    }
}
