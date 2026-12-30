//! Musika-standard length-prefixed IPC framing over Unix domain sockets.
//!
//! Every frame carries an explicit 8-byte little-endian header:
//!
//! ```text
//! [0..4]  payload_len: u32 LE
//! [4]     kind:        u8     (FrameKind)
//! [5]     flags:       u8     (reserved bitmask; 0 unless specified)
//! [6]     version:     u8     (IPC_PROTOCOL_VERSION)
//! [7]     reserved:    u8     (must be 0)
//! ```
//!
//! Control frames (`FrameKind::Control`) carry UTF-8 JSON payloads capped at
//! [`MAX_CONTROL_FRAME_BYTES`] (256 KiB). JSON is used rather than `postcard`
//! because `postcard` is not in the offline Nix `Cargo.lock` and cannot
//! deserialize `serde_json::Value` fields carried inside `vundabar-types` DTOs.
//!
//! Binary media streams follow a `StreamStart` control frame with explicit
//! `FrameKind::StreamChunk` frames capped at [`MAX_STREAM_CHUNK_BYTES`]
//! (64 KiB), terminated by a zero-payload `FrameKind::StreamEof` frame.

use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Wire protocol version encoded in every 8-byte frame header.
pub const IPC_PROTOCOL_VERSION: u8 = 1;

/// Fixed frame header length in bytes (Musika-standard 8-byte LE header).
pub const FRAME_HEADER_BYTES: usize = 8;

/// Maximum control frame size (256 KiB) to prevent OOM DoS on IPC sockets.
pub const MAX_CONTROL_FRAME_BYTES: usize = 256 * 1024;

/// Maximum binary chunk size (64 KiB) for two-phase media streaming.
pub const MAX_STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// Default server-side timeout for reading or writing a control frame.
pub const CONTROL_FRAME_TIMEOUT: Duration = Duration::from_secs(10);

/// Default server-side timeout for reading or writing a single stream chunk.
pub const STREAM_CHUNK_TIMEOUT: Duration = Duration::from_secs(30);

/// Discriminator byte (`header[4]`) identifying the payload framing kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    /// UTF-8 JSON control envelope (`ExternalEnvelope`, `InternalRpcRequest`, etc.).
    Control = 0x01,
    /// Raw binary media chunk (1..=`MAX_STREAM_CHUNK_BYTES` bytes).
    StreamChunk = 0x10,
    /// Zero-byte sentinel terminating a two-phase binary media stream.
    StreamEof = 0x11,
    /// UTF-8 JSON framing/version error frame.
    ProtocolError = 0x20,
}

impl FrameKind {
    /// Decode a wire `kind` byte into a known [`FrameKind`].
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0x01 => Some(Self::Control),
            0x10 => Some(Self::StreamChunk),
            0x11 => Some(Self::StreamEof),
            0x20 => Some(Self::ProtocolError),
            _ => None,
        }
    }

    /// Encode this kind into its wire byte.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Decoded 8-byte little-endian frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub payload_len: usize,
    pub kind: FrameKind,
    pub flags: u8,
    pub version: u8,
}

impl FrameHeader {
    /// Encode a header with `IPC_PROTOCOL_VERSION`, `flags = 0`, and `reserved = 0`.
    #[must_use]
    pub fn encode(kind: FrameKind, payload_len: u32, flags: u8) -> [u8; FRAME_HEADER_BYTES] {
        let len_bytes = payload_len.to_le_bytes();
        [
            len_bytes[0],
            len_bytes[1],
            len_bytes[2],
            len_bytes[3],
            kind.as_u8(),
            flags,
            IPC_PROTOCOL_VERSION,
            0,
        ]
    }

    /// Decode and validate an 8-byte LE frame header.
    pub fn decode(raw: [u8; FRAME_HEADER_BYTES]) -> Result<Self, FrameError> {
        let version = raw[6];
        if version != IPC_PROTOCOL_VERSION {
            return Err(FrameError::VersionMismatch {
                got: version,
                expected: IPC_PROTOCOL_VERSION,
            });
        }
        let reserved = raw[7];
        if reserved != 0 {
            return Err(FrameError::NonZeroReserved { byte: reserved });
        }
        let kind = FrameKind::from_u8(raw[4]).ok_or(FrameError::UnknownKind { kind: raw[4] })?;
        let raw_len = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let payload_len = usize::try_from(raw_len).map_err(|_| FrameError::FrameTooLarge {
            len: usize::MAX,
            max: MAX_CONTROL_FRAME_BYTES,
        })?;
        Ok(Self {
            payload_len,
            kind,
            flags: raw[5],
            version,
        })
    }
}

/// Framing, version, validation, and timeout errors.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("ipc io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("truncated or malformed ipc frame: {0}")]
    BadFrame(&'static str),
    #[error("ipc protocol version mismatch: got {got}, expected {expected}")]
    VersionMismatch { got: u8, expected: u8 },
    #[error("unknown ipc frame kind: 0x{kind:02x}")]
    UnknownKind { kind: u8 },
    #[error("non-zero reserved header byte: 0x{byte:02x}")]
    NonZeroReserved { byte: u8 },
    #[error("unexpected ipc frame kind: got {got:?}, expected {expected:?}")]
    UnexpectedKind { got: FrameKind, expected: FrameKind },
    #[error("control frame length {len} exceeds maximum {max}")]
    FrameTooLarge { len: usize, max: usize },
    #[error("stream chunk length {len} exceeds maximum {max}")]
    ChunkTooLarge { len: usize, max: usize },
    #[error("control frame codec error: {0}")]
    Codec(#[from] serde_json::Error),
    #[error("ipc frame operation timed out")]
    Timeout,
}

/// Read an 8-byte frame header, cleanly distinguishing EOF before byte 0 from
/// a truncated header mid-frame.
pub async fn read_frame_header<R>(reader: &mut R) -> Result<Option<FrameHeader>, FrameError>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; FRAME_HEADER_BYTES];
    match reader.read(&mut header[..1]).await? {
        0 => return Ok(None),
        1 => {}
        _ => return Err(FrameError::BadFrame("invalid single-byte header read")),
    }
    reader
        .read_exact(&mut header[1..])
        .await
        .map_err(|_| FrameError::BadFrame("truncated frame header"))?;
    FrameHeader::decode(header).map(Some)
}

async fn write_frame<W>(writer: &mut W, kind: FrameKind, payload: &[u8]) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::FrameTooLarge {
        len: payload.len(),
        max: MAX_CONTROL_FRAME_BYTES,
    })?;
    let header = FrameHeader::encode(kind, len, 0);
    writer.write_all(&header).await?;
    if !payload.is_empty() {
        writer.write_all(payload).await?;
    }
    Ok(())
}

/// Write a length-prefixed JSON control frame and flush.
pub async fn write_control_frame<W, T>(writer: &mut W, msg: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_CONTROL_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge {
            len: payload.len(),
            max: MAX_CONTROL_FRAME_BYTES,
        });
    }
    write_frame(writer, FrameKind::Control, &payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Write a control frame bounded by [`CONTROL_FRAME_TIMEOUT`].
pub async fn write_control_frame_timeout<W, T>(
    writer: &mut W,
    msg: &T,
    timeout: Duration,
) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    tokio::time::timeout(timeout, write_control_frame(writer, msg))
        .await
        .map_err(|_| FrameError::Timeout)?
}

/// Write a protocol-level framing/version error frame and flush.
pub async fn write_protocol_error<W, T>(writer: &mut W, err: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = serde_json::to_vec(err)?;
    if payload.len() > MAX_CONTROL_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge {
            len: payload.len(),
            max: MAX_CONTROL_FRAME_BYTES,
        });
    }
    write_frame(writer, FrameKind::ProtocolError, &payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Read a length-prefixed JSON control frame, returning `Ok(None)` on clean EOF
/// before any header bytes are read and `Err(FrameError::BadFrame)` on truncation.
pub async fn read_control_frame_opt<R, T>(reader: &mut R) -> Result<Option<T>, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let Some(header) = read_frame_header(reader).await? else {
        return Ok(None);
    };
    if header.kind != FrameKind::Control {
        return Err(FrameError::UnexpectedKind {
            got: header.kind,
            expected: FrameKind::Control,
        });
    }
    if header.payload_len > MAX_CONTROL_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge {
            len: header.payload_len,
            max: MAX_CONTROL_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; header.payload_len];
    if !payload.is_empty() {
        reader
            .read_exact(&mut payload)
            .await
            .map_err(|_| FrameError::BadFrame("truncated control payload"))?;
    }
    let msg = serde_json::from_slice(&payload)?;
    Ok(Some(msg))
}

/// Read a length-prefixed JSON control frame, treating clean EOF as `BadFrame`.
pub async fn read_control_frame<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    read_control_frame_opt(reader)
        .await?
        .ok_or(FrameError::BadFrame("unexpected eof before control frame"))
}

/// Read a control frame bounded by `timeout`.
pub async fn read_control_frame_timeout<R, T>(
    reader: &mut R,
    timeout: Duration,
) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    tokio::time::timeout(timeout, read_control_frame(reader))
        .await
        .map_err(|_| FrameError::Timeout)?
}

/// Write raw data as one or more `FrameKind::StreamChunk` frames (<= 64 KiB each).
pub async fn write_stream_chunk<W>(writer: &mut W, data: &[u8]) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    for slice in data.chunks(MAX_STREAM_CHUNK_BYTES) {
        if slice.is_empty() {
            continue;
        }
        let len = u32::try_from(slice.len()).map_err(|_| FrameError::ChunkTooLarge {
            len: slice.len(),
            max: MAX_STREAM_CHUNK_BYTES,
        })?;
        let header = FrameHeader::encode(FrameKind::StreamChunk, len, 0);
        writer.write_all(&header).await?;
        writer.write_all(slice).await?;
    }
    Ok(())
}

/// Write a stream chunk bounded by `timeout`.
pub async fn write_stream_chunk_timeout<W>(
    writer: &mut W,
    data: &[u8],
    timeout: Duration,
) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    tokio::time::timeout(timeout, write_stream_chunk(writer, data))
        .await
        .map_err(|_| FrameError::Timeout)?
}

/// Write the zero-payload `FrameKind::StreamEof` sentinel and flush.
pub async fn write_stream_eof<W>(writer: &mut W) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let header = FrameHeader::encode(FrameKind::StreamEof, 0, 0);
    writer.write_all(&header).await?;
    writer.flush().await?;
    Ok(())
}

/// Write `StreamEof` bounded by `timeout`.
pub async fn write_stream_eof_timeout<W>(
    writer: &mut W,
    timeout: Duration,
) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    tokio::time::timeout(timeout, write_stream_eof(writer))
        .await
        .map_err(|_| FrameError::Timeout)?
}

/// Read the next `FrameKind::StreamChunk` into `buf`, reusing its allocation.
/// Returns `Ok(true)` for a chunk, or `Ok(false)` on `FrameKind::StreamEof`.
/// `buf` is cleared before reading.
pub async fn read_stream_chunk_into<R>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> Result<bool, FrameError>
where
    R: AsyncRead + Unpin,
{
    buf.clear();
    let header = read_frame_header(reader)
        .await?
        .ok_or(FrameError::BadFrame("unexpected eof before stream chunk"))?;
    match header.kind {
        FrameKind::StreamEof => {
            if header.payload_len != 0 {
                return Err(FrameError::BadFrame("non-empty stream eof payload"));
            }
            Ok(false)
        }
        FrameKind::StreamChunk => {
            if header.payload_len == 0 {
                return Err(FrameError::BadFrame("empty stream chunk payload"));
            }
            if header.payload_len > MAX_STREAM_CHUNK_BYTES {
                return Err(FrameError::ChunkTooLarge {
                    len: header.payload_len,
                    max: MAX_STREAM_CHUNK_BYTES,
                });
            }
            buf.resize(header.payload_len, 0);
            reader
                .read_exact(buf.as_mut_slice())
                .await
                .map_err(|_| FrameError::BadFrame("truncated stream chunk payload"))?;
            Ok(true)
        }
        other => Err(FrameError::UnexpectedKind {
            got: other,
            expected: FrameKind::StreamChunk,
        }),
    }
}

/// Read a stream chunk into `buf` bounded by `timeout`.
pub async fn read_stream_chunk_into_timeout<R>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    timeout: Duration,
) -> Result<bool, FrameError>
where
    R: AsyncRead + Unpin,
{
    tokio::time::timeout(timeout, read_stream_chunk_into(reader, buf))
        .await
        .map_err(|_| FrameError::Timeout)?
}

/// Read the next raw stream chunk; returns `Ok(None)` on `FrameKind::StreamEof`.
pub async fn read_stream_chunk<R>(reader: &mut R) -> Result<Option<Vec<u8>>, FrameError>
where
    R: AsyncRead + Unpin,
{
    let mut buf = Vec::new();
    if read_stream_chunk_into(reader, &mut buf).await? {
        Ok(Some(buf))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn control_frame_round_trip() {
        let (mut client, mut server) = duplex(1024);
        let msg = serde_json::json!({ "hello": "world", "n": 42 });
        let write_res = write_control_frame(&mut client, &msg).await;
        assert!(write_res.is_ok());
        let read_res: Result<serde_json::Value, _> = read_control_frame(&mut server).await;
        assert_eq!(read_res.ok(), Some(msg));
    }

    #[tokio::test]
    async fn rejects_oversized_control_frame_before_allocating() {
        let (mut client, mut server) = duplex(64);
        let oversized = u32::try_from(MAX_CONTROL_FRAME_BYTES + 1).unwrap_or(u32::MAX);
        let header = FrameHeader::encode(FrameKind::Control, oversized, 0);
        let _ = client.write_all(&header).await;
        let err: Result<serde_json::Value, _> = read_control_frame(&mut server).await;
        assert!(matches!(err, Err(FrameError::FrameTooLarge { .. })));
    }

    #[tokio::test]
    async fn rejects_version_mismatch_unknown_kind_and_nonzero_reserved() {
        let (mut c1, mut s1) = duplex(32);
        let mut h = FrameHeader::encode(FrameKind::Control, 0, 0);
        h[6] = IPC_PROTOCOL_VERSION + 1;
        let _ = c1.write_all(&h).await;
        assert!(matches!(
            read_frame_header(&mut s1).await,
            Err(FrameError::VersionMismatch { .. })
        ));

        let (mut c2, mut s2) = duplex(32);
        let mut h = FrameHeader::encode(FrameKind::Control, 0, 0);
        h[4] = 0xfe;
        let _ = c2.write_all(&h).await;
        assert!(matches!(
            read_frame_header(&mut s2).await,
            Err(FrameError::UnknownKind { kind: 0xfe })
        ));

        let (mut c3, mut s3) = duplex(32);
        let mut h = FrameHeader::encode(FrameKind::Control, 0, 0);
        h[7] = 1;
        let _ = c3.write_all(&h).await;
        assert!(matches!(
            read_frame_header(&mut s3).await,
            Err(FrameError::NonZeroReserved { byte: 1 })
        ));
    }

    #[tokio::test]
    async fn distinguishes_clean_eof_from_truncated_header() {
        let (client, mut server) = duplex(32);
        drop(client);
        let res: Result<Option<serde_json::Value>, _> = read_control_frame_opt(&mut server).await;
        assert!(matches!(res, Ok(None)));

        let (mut client2, mut server2) = duplex(32);
        let _ = client2.write_all(&[1, 2, 3]).await;
        drop(client2);
        let res2: Result<Option<serde_json::Value>, _> = read_control_frame_opt(&mut server2).await;
        assert!(matches!(res2, Err(FrameError::BadFrame(_))));
    }

    #[tokio::test]
    async fn stream_chunk_splits_and_terminates_with_eof_frame() {
        let (mut client, mut server) = duplex(256 * 1024);
        let payload = vec![0xab_u8; MAX_STREAM_CHUNK_BYTES * 2 + 123];
        let payload_copy = payload.clone();
        let writer = tokio::spawn(async move {
            let r1 = write_stream_chunk(&mut client, &payload_copy).await;
            let r2 = write_stream_eof(&mut client).await;
            r1.and(r2)
        });
        let mut collected = Vec::new();
        while let Ok(Some(chunk)) = read_stream_chunk(&mut server).await {
            assert!(chunk.len() <= MAX_STREAM_CHUNK_BYTES);
            collected.extend_from_slice(&chunk);
        }
        let writer_res = writer.await;
        assert!(writer_res.is_ok());
        assert_eq!(collected, payload);
    }

    #[tokio::test]
    async fn rejects_unexpected_stream_frame_for_control_read() {
        let (mut client, mut server) = duplex(64);
        let _ = write_stream_eof(&mut client).await;
        let res: Result<serde_json::Value, _> = read_control_frame(&mut server).await;
        assert!(matches!(
            res,
            Err(FrameError::UnexpectedKind {
                got: FrameKind::StreamEof,
                expected: FrameKind::Control,
            })
        ));
    }
}
