//! Length-prefixed IPC framing over Unix domain sockets.
//!
//! Control frames use `[u32 big-endian length][UTF-8 JSON payload]` capped at
//! [`MAX_CONTROL_FRAME_BYTES`] (256 KiB). JSON is used rather than `postcard`
//! because `postcard` is not in the offline Nix `Cargo.lock` and cannot
//! deserialize `serde_json::Value` fields carried inside `vundabar-types` DTOs.
//!
//! Binary media streams follow a `StreamStart` control frame with raw
//! `[u32 big-endian length][bytes]` chunks capped at [`MAX_STREAM_CHUNK_BYTES`]
//! (64 KiB), terminated by a zero-length chunk (`0x0000_0000`).

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum control frame size (256 KiB) to prevent OOM DoS on IPC sockets.
pub const MAX_CONTROL_FRAME_BYTES: usize = 256 * 1024;

/// Maximum binary chunk size (64 KiB) for two-phase media streaming.
pub const MAX_STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// Framing and serialization errors.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("ipc io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("control frame length {len} exceeds maximum {max}")]
    FrameTooLarge { len: usize, max: usize },
    #[error("stream chunk length {len} exceeds maximum {max}")]
    ChunkTooLarge { len: usize, max: usize },
    #[error("control frame codec error: {0}")]
    Codec(#[from] serde_json::Error),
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
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::FrameTooLarge {
        len: payload.len(),
        max: MAX_CONTROL_FRAME_BYTES,
    })?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Read a length-prefixed JSON control frame, validating length before allocating.
pub async fn read_control_frame<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    let _ = reader.read_exact(&mut len_buf).await?;
    let len =
        usize::try_from(u32::from_be_bytes(len_buf)).map_err(|_| FrameError::FrameTooLarge {
            len: usize::MAX,
            max: MAX_CONTROL_FRAME_BYTES,
        })?;
    if len > MAX_CONTROL_FRAME_BYTES {
        return Err(FrameError::FrameTooLarge {
            len,
            max: MAX_CONTROL_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; len];
    let _ = reader.read_exact(&mut payload).await?;
    let msg = serde_json::from_slice(&payload)?;
    Ok(msg)
}

/// Write a single raw stream chunk (splits automatically if larger than 64 KiB).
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
        writer.write_all(&len.to_be_bytes()).await?;
        writer.write_all(slice).await?;
    }
    Ok(())
}

/// Write the zero-length EOF sentinel ending a binary stream and flush.
pub async fn write_stream_eof<W>(writer: &mut W) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    writer.write_all(&0u32.to_be_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

/// Read the next raw stream chunk into `buf`, reusing its allocation.
/// Returns `Ok(true)` when a chunk was read, or `Ok(false)` on the zero-length
/// EOF sentinel. `buf` is cleared before reading.
pub async fn read_stream_chunk_into<R>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> Result<bool, FrameError>
where
    R: AsyncRead + Unpin,
{
    buf.clear();
    let mut len_buf = [0u8; 4];
    let _ = reader.read_exact(&mut len_buf).await?;
    let len =
        usize::try_from(u32::from_be_bytes(len_buf)).map_err(|_| FrameError::ChunkTooLarge {
            len: usize::MAX,
            max: MAX_STREAM_CHUNK_BYTES,
        })?;
    if len == 0 {
        return Ok(false);
    }
    if len > MAX_STREAM_CHUNK_BYTES {
        return Err(FrameError::ChunkTooLarge {
            len,
            max: MAX_STREAM_CHUNK_BYTES,
        });
    }
    buf.resize(len, 0);
    let _ = reader.read_exact(buf.as_mut_slice()).await?;
    Ok(true)
}

/// Read the next raw stream chunk; returns `Ok(None)` on the zero-length EOF frame.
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
    async fn control_frame_round_trip_and_limit() {
        let (mut client, mut server) = duplex(1024);
        let msg = serde_json::json!({ "status": "ok" });
        let write_res = write_control_frame(&mut client, &msg).await;
        assert!(write_res.is_ok());
        let read_res: Result<serde_json::Value, _> = read_control_frame(&mut server).await;
        assert_eq!(read_res.ok(), Some(msg));

        // Oversized header must be rejected without allocating.
        let bad_len = u32::try_from(MAX_CONTROL_FRAME_BYTES + 1).unwrap_or(u32::MAX);
        let _ = client.write_all(&bad_len.to_be_bytes()).await;
        let _ = client.flush().await;
        let err: Result<serde_json::Value, _> = read_control_frame(&mut server).await;
        assert!(matches!(err, Err(FrameError::FrameTooLarge { .. })));
    }

    #[tokio::test]
    async fn stream_chunks_split_and_eof() {
        let (mut client, mut server) = duplex(256 * 1024);
        let payload = vec![0x42u8; MAX_STREAM_CHUNK_BYTES + 123];
        let payload_copy = payload.clone();
        let writer = tokio::spawn(async move {
            let r1 = write_stream_chunk(&mut client, &payload_copy).await;
            let r2 = write_stream_eof(&mut client).await;
            r1.and(r2)
        });
        let mut received = Vec::new();
        while let Ok(Some(chunk)) = read_stream_chunk(&mut server).await {
            assert!(chunk.len() <= MAX_STREAM_CHUNK_BYTES);
            received.extend_from_slice(&chunk);
        }
        assert!(writer.await.is_ok());
        assert_eq!(received, payload);
    }
}
