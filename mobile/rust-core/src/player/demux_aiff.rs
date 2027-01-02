//! Pure-Rust AIFF / AIFC big-endian PCM audio demuxer (`.aiff`, `.aif`, `.aifc`).
//!
//! Emits interleaved little-endian `f32` PCM frames (`codec_id = "pcm_f32le"`)
//! straight into the existing raw-PCM `PcmRing` path, bypassing `AMediaCodec`.

use std::sync::Arc;

use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const CHUNK_FRAMES: usize = 2048;

/// Decode an IEEE 754 80-bit big-endian extended float (AIFF sample rate).
fn decode_f80_be(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 10 {
        return None;
    }
    let exp = i32::from(u16::from_be_bytes([bytes[0], bytes[1]]) & 0x7FFF) - 16383;
    let mant = u64::from_be_bytes([
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9],
    ]);
    if exp < 0 || exp > 30 || mant == 0 {
        return None;
    }
    let rate = (mant >> (63 - exp)) as u32;
    (1_000..=384_000).contains(&rate).then_some(rate)
}

fn decode_be_pcm_to_f32(raw: &[u8], bits: u16, is_float: bool) -> Vec<f32> {
    let bps = (usize::from(bits) + 7) / 8;
    if bps == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(raw.len() / bps);
    for frame in raw.chunks_exact(bps) {
        let sample = if is_float && bps == 4 {
            f32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]])
        } else {
            match bps {
                1 => (frame[0] as i8) as f32 / 128.0,
                2 => i16::from_be_bytes([frame[0], frame[1]]) as f32 / 32768.0,
                3 => {
                    let v = ((i32::from(frame[0] as i8)) << 16)
                        | (i32::from(frame[1]) << 8)
                        | i32::from(frame[2]);
                    v as f32 / 8_388_608.0
                }
                4 => i32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as f32 / 2_147_483_648.0,
                _ => 0.0,
            }
        };
        out.push(sample.clamp(-1.0, 1.0));
    }
    out
}

pub struct AiffDemuxer {
    reader: StreamReader,
    track: DemuxTrack,
    data_start: u64,
    data_end: u64,
    sample_rate: u32,
    channels: u16,
    bits: u16,
    frame_bytes: usize,
    is_float: bool,
    frames_read: u64,
    duration_ms: i64,
}

impl AiffDemuxer {
    pub async fn open(source: Arc<MediaSource>) -> Result<Self, String> {
        let total = source
            .total_len()
            .await
            .map_err(|err| format!("AIFF length failed: {err}"))?;
        if total < 12 {
            return Err("AIFF file too short".to_owned());
        }
        let mut reader = StreamReader::new(source, 0);
        let head = reader
            .read_exact(12)
            .await
            .map_err(|err| format!("AIFF header failed: {err}"))?;
        if &head[0..4] != b"FORM" || (&head[8..12] != b"AIFF" && &head[8..12] != b"AIFC") {
            return Err("not an AIFF/AIFC file".to_owned());
        }
        let is_aifc = &head[8..12] == b"AIFC";
        let mut channels = 0u16;
        let mut bits = 0u16;
        let mut sample_rate = 0u32;
        let mut is_float = false;
        let mut data_start = 0u64;
        let mut data_end = 0u64;
        let mut found_comm = false;
        let mut found_ssnd = false;

        while reader.position().saturating_add(8) <= total {
            let chunk = reader
                .read_exact(8)
                .await
                .map_err(|err| format!("AIFF chunk failed: {err}"))?;
            let id = &chunk[0..4];
            let size = u64::from(u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            let body_start = reader.position();
            if id == b"COMM" {
                if !(18..=4096).contains(&size) || body_start.saturating_add(size) > total {
                    return Err("invalid AIFF COMM chunk".to_owned());
                }
                let body = reader
                    .read_exact(size as usize)
                    .await
                    .map_err(|err| format!("AIFF COMM read failed: {err}"))?;
                channels = u16::from_be_bytes([body[0], body[1]]);
                bits = u16::from_be_bytes([body[6], body[7]]);
                sample_rate = decode_f80_be(&body[8..18]).unwrap_or(0);
                if is_aifc && body.len() >= 22 {
                    let comp = &body[18..22];
                    if comp == b"fl32" || comp == b"FL32" {
                        is_float = true;
                    } else if comp != b"NONE" {
                        return Err("unsupported compressed AIFC codec".to_owned());
                    }
                }
                found_comm = true;
            } else if id == b"SSND" {
                if size < 8 || body_start.saturating_add(size) > total {
                    return Err("invalid AIFF SSND chunk".to_owned());
                }
                let ssnd_hdr = reader
                    .read_exact(8)
                    .await
                    .map_err(|err| format!("AIFF SSND read failed: {err}"))?;
                let offset = u64::from(u32::from_be_bytes([
                    ssnd_hdr[0],
                    ssnd_hdr[1],
                    ssnd_hdr[2],
                    ssnd_hdr[3],
                ]));
                data_start = body_start.saturating_add(8).saturating_add(offset);
                data_end = body_start.saturating_add(size).min(total);
                found_ssnd = true;
                break;
            }
            let padded = size.saturating_add(size & 1);
            reader.seek(body_start.saturating_add(padded));
        }

        if !found_comm || !found_ssnd || channels == 0 || sample_rate == 0 || bits == 0 {
            return Err("incomplete AIFF stream".to_owned());
        }
        let bps = (usize::from(bits) + 7) / 8;
        let frame_bytes = usize::from(channels).saturating_mul(bps);
        if frame_bytes == 0 || data_end <= data_start {
            return Err("invalid AIFF frame layout".to_owned());
        }
        let total_frames = (data_end - data_start) / frame_bytes as u64;
        let duration_ms = ((u128::from(total_frames) * 1_000) / u128::from(sample_rate)) as i64;
        reader.seek(data_start);
        let track = DemuxTrack {
            track_number: 1,
            kind: TrackKind::Audio,
            codec_id: "pcm_f32le".to_owned(),
            language: None,
            name: None,
            is_default: true,
            width: None,
            height: None,
            sample_rate: Some(sample_rate),
            channels: Some(u32::from(channels)),
            codec_private: Vec::new(),
            extra_codec_config: Vec::new(),
        };
        Ok(Self {
            reader,
            track,
            data_start,
            data_end,
            sample_rate,
            channels,
            bits,
            frame_bytes,
            is_float,
            frames_read: 0,
            duration_ms,
        })
    }

    #[must_use]
    pub fn track(&self) -> &DemuxTrack {
        &self.track
    }

    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        self.duration_ms
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        let pos = self.reader.position();
        if pos >= self.data_end {
            return Ok(None);
        }
        let remaining = self.data_end - pos;
        let want = (CHUNK_FRAMES * self.frame_bytes) as u64;
        let to_read = (remaining.min(want) / self.frame_bytes as u64) * self.frame_bytes as u64;
        if to_read == 0 {
            return Ok(None);
        }
        let raw = self
            .reader
            .read_exact(to_read as usize)
            .await
            .map_err(|err| format!("AIFF PCM read failed: {err}"))?;
        let frames = (raw.len() / self.frame_bytes) as u64;
        let samples = decode_be_pcm_to_f32(&raw, self.bits, self.is_float);
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let pts_us = ((u128::from(self.frames_read) * 1_000_000) / u128::from(self.sample_rate)) as i64;
        let dur_us = ((u128::from(frames) * 1_000_000) / u128::from(self.sample_rate)) as i64;
        self.frames_read = self.frames_read.saturating_add(frames);
        let _ = self.channels;
        Ok(Some(DemuxPacket {
            track_number: 1,
            kind: TrackKind::Audio,
            pts_us,
            duration_us: dur_us.max(1),
            keyframe: true,
            data: bytes,
        }))
    }

    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let clamped = target_ms.max(0).min(self.duration_ms.max(0));
        let frame = ((u128::from(clamped as u64) * u128::from(self.sample_rate)) / 1_000) as u64;
        let byte_off = frame.saturating_mul(self.frame_bytes as u64);
        let target = self.data_start.saturating_add(byte_off).min(self.data_end);
        self.reader.seek(target);
        self.frames_read = frame;
        Ok(())
    }
}
