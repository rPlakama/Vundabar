//! Streaming RIFF/WAVE demuxer: emits raw PCM chunks (interleaved little
//! endian integer/float samples) that the Android pipeline converts directly
//! into the f32 PCM ring without an `AMediaCodec` decoder.

use std::sync::Arc;

use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

/// Maximum PCM payload carried by one demuxed packet (aligned to frame size).
const PCM_CHUNK_BYTES: usize = 64 * 1024;
/// Metadata chunk scan budget; guards malformed files with endless chunks.
const MAX_HEADER_CHUNKS: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WavSample {
    U8,
    S16,
    S24,
    S32,
    F32,
    F64,
}

impl WavSample {
    fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::S16 => 2,
            Self::S24 => 3,
            Self::S32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    fn codec_id(self) -> &'static str {
        match self {
            Self::U8 => "pcm_u8",
            Self::S16 => "pcm_s16le",
            Self::S24 => "pcm_s24le",
            Self::S32 => "pcm_s32le",
            Self::F32 => "pcm_f32le",
            Self::F64 => "pcm_f64le",
        }
    }
}

/// Resolve WAV format tag + bits to a PCM sample representation.
fn resolve_sample(format_tag: u16, bits: u16) -> Result<WavSample, String> {
    match (format_tag, bits) {
        (1, 8) => Ok(WavSample::U8),
        (1, 16) => Ok(WavSample::S16),
        (1, 24) => Ok(WavSample::S24),
        (1, 32) => Ok(WavSample::S32),
        (3, 32) => Ok(WavSample::F32),
        (3, 64) => Ok(WavSample::F64),
        _ => Err(format!(
            "unsupported WAV format tag {format_tag} with {bits} bits per sample"
        )),
    }
}

pub struct WavDemuxer {
    reader: StreamReader,
    track: DemuxTrack,
    sample: WavSample,
    block_align: usize,
    data_offset: u64,
    data_end: u64,
    duration_ms: i64,
    next_pts_us: i64,
    next_byte: u64,
}

impl WavDemuxer {
    pub async fn open(source: Arc<MediaSource>) -> Result<Self, String> {
        let mut reader = StreamReader::new(source, 0);
        let total = reader
            .total_len()
            .await
            .map_err(|err| format!("wav length unavailable: {err}"))?;
        if total < 12 {
            return Err("wav file too short".to_owned());
        }
        let header = reader
            .read_exact(12)
            .await
            .map_err(|err| format!("wav header read failed: {err}"))?;
        if &header[..4] != b"RIFF" || &header[8..12] != b"WAVE" {
            return Err("not a RIFF/WAVE file".to_owned());
        }
        let mut format_tag = 0u16;
        let mut channels = 0u16;
        let mut sample_rate = 0u32;
        let mut bits = 0u16;
        let mut block_align = 0u16;
        let mut data_offset = 0u64;
        let mut data_size = 0u64;
        let mut found_fmt = false;
        let mut found_data = false;
        for _ in 0..MAX_HEADER_CHUNKS {
            if reader.position() + 8 > total {
                break;
            }
            let chunk = reader
                .read_exact(8)
                .await
                .map_err(|err| format!("wav chunk header failed: {err}"))?;
            let id = &chunk[..4];
            let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
            let body_start = reader.position();
            if id == b"fmt " {
                if !(16..=4096).contains(&size) || body_start + size > total {
                    return Err("invalid WAV fmt chunk".to_owned());
                }
                let body = reader
                    .read_exact(size as usize)
                    .await
                    .map_err(|err| format!("wav fmt read failed: {err}"))?;
                format_tag = u16::from_le_bytes([body[0], body[1]]);
                channels = u16::from_le_bytes([body[2], body[3]]);
                sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                block_align = u16::from_le_bytes([body[12], body[13]]);
                bits = u16::from_le_bytes([body[14], body[15]]);
                if format_tag == 0xFFFE {
                    // WAVE_FORMAT_EXTENSIBLE: subformat GUID starts at byte 24.
                    if body.len() < 40 {
                        return Err("truncated WAVE_FORMAT_EXTENSIBLE fmt chunk".to_owned());
                    }
                    format_tag = u16::from_le_bytes([body[24], body[25]]);
                }
                found_fmt = true;
                let padded = size + (size & 1);
                if body_start + padded > total {
                    break;
                }
                if reader.position() < body_start + padded {
                    reader.seek(body_start + padded);
                }
            } else if id == b"data" {
                data_offset = body_start;
                data_size = size;
                found_data = true;
                // Data is read on demand; leave the cursor at its start.
                break;
            } else {
                let padded = size + (size & 1);
                let next = body_start.saturating_add(padded);
                if next > total {
                    break;
                }
                reader.seek(next);
            }
        }
        if !found_fmt || !found_data {
            return Err("WAV file is missing a fmt or data chunk".to_owned());
        }
        if channels == 0 || channels > 8 || sample_rate == 0 {
            return Err("WAV format has invalid channel count or sample rate".to_owned());
        }
        let sample = resolve_sample(format_tag, bits)?;
        let computed_align = usize::from(channels) * sample.bytes();
        let block_align = if block_align == 0 {
            computed_align
        } else {
            usize::from(block_align)
        };
        if block_align != computed_align {
            return Err(format!(
                "WAV block align {block_align} does not match {channels}ch/{bits}bit"
            ));
        }
        let available = total.saturating_sub(data_offset);
        let data_len = if data_size == 0 || data_size == u32::MAX as u64 {
            available
        } else {
            data_size.min(available)
        };
        let aligned_len = data_len - (data_len % block_align as u64);
        let data_end = data_offset + aligned_len;
        let total_frames = aligned_len / block_align as u64;
        let duration_ms = ((total_frames * 1_000) / u64::from(sample_rate)) as i64;
        let track = DemuxTrack {
            track_number: 1,
            kind: TrackKind::Audio,
            codec_id: sample.codec_id().to_owned(),
            language: None,
            name: None,
            width: None,
            height: None,
            sample_rate: Some(sample_rate),
            channels: Some(u32::from(channels)),
            codec_private: Vec::new(),
            extra_codec_config: Vec::new(),
            is_default: true,
        };
        reader.seek(data_offset);
        Ok(Self {
            reader,
            track,
            sample,
            block_align,
            data_offset,
            data_end,
            duration_ms,
            next_pts_us: 0,
            next_byte: data_offset,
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

    #[must_use]
    pub fn sample(&self) -> &'static str {
        self.sample.codec_id()
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        if self.next_byte >= self.data_end {
            return Ok(None);
        }
        let remaining = (self.data_end - self.next_byte).min(PCM_CHUNK_BYTES as u64);
        let frames = (remaining as usize / self.block_align).max(1);
        let want = (frames * self.block_align).min((self.data_end - self.next_byte) as usize);
        if want == 0 {
            return Ok(None);
        }
        let data = self
            .reader
            .read_exact(want)
            .await
            .map_err(|err| format!("wav data read failed: {err}"))?;
        let sample_rate = u64::from(self.track.sample_rate.unwrap_or(48_000)).max(1);
        let frames_read = (data.len() / self.block_align) as u64;
        let duration_us = ((frames_read * 1_000_000) / sample_rate) as i64;
        let packet = DemuxPacket {
            track_number: 1,
            kind: TrackKind::Audio,
            pts_us: self.next_pts_us,
            duration_us,
            keyframe: true,
            data,
        };
        self.next_byte += want as u64;
        self.next_pts_us = self.next_pts_us.saturating_add(duration_us);
        Ok(Some(packet))
    }

    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_ms = target_ms.max(0);
        let sample_rate = u64::from(self.track.sample_rate.unwrap_or(48_000)).max(1);
        let target_frame = (target_ms as u64)
            .saturating_mul(sample_rate)
            .checked_div(1_000)
            .unwrap_or(0);
        let byte = self
            .data_offset
            .saturating_add(target_frame.saturating_mul(self.block_align as u64))
            .min(self.data_end);
        self.reader.seek(byte);
        self.next_byte = byte;
        self.next_pts_us = ((target_frame * 1_000_000) / sample_rate) as i64;
        Ok(())
    }

    pub async fn read_pcm_f32(&mut self) -> Result<Option<(Vec<f32>, i64)>, String> {
        let Some(packet) = self.next_packet().await? else {
            return Ok(None);
        };
        let channels = self.track.channels.unwrap_or(2).max(1) as usize;
        let samples = decode_pcm_to_f32(&packet.data, self.sample, channels);
        Ok(Some((samples, packet.pts_us)))
    }
}

/// Convert raw WAV PCM bytes to interleaved f32 samples.
#[must_use]
/// Map a raw-PCM codec id (`pcm_s16le`, ...) to its sample format.
#[cfg(target_os = "android")]
pub(crate) fn wav_sample_for_codec(codec_id: &str) -> Option<WavSample> {
    match codec_id.trim().to_ascii_lowercase().as_str() {
        "pcm_u8" => Some(WavSample::U8),
        "pcm_s16le" => Some(WavSample::S16),
        "pcm_s24le" => Some(WavSample::S24),
        "pcm_s32le" => Some(WavSample::S32),
        "pcm_f32le" => Some(WavSample::F32),
        "pcm_f64le" => Some(WavSample::F64),
        _ => None,
    }
}

pub(crate) fn decode_pcm_to_f32(data: &[u8], sample: WavSample, channels: usize) -> Vec<f32> {
    let channels = channels.max(1);
    let frame_bytes = sample.bytes() * channels;
    if frame_bytes == 0 {
        return Vec::new();
    }
    let frames = data.len() / frame_bytes;
    let mut out = Vec::with_capacity(frames * channels);
    match sample {
        WavSample::U8 => {
            for &byte in data.iter().take(frames * channels) {
                out.push((f32::from(byte) - 128.0) / 128.0);
            }
        }
        WavSample::S16 => {
            for chunk in data[..frames * channels * 2].chunks_exact(2) {
                out.push(f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32_768.0);
            }
        }
        WavSample::S24 => {
            for chunk in data[..frames * channels * 3].chunks_exact(3) {
                let raw = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                out.push(raw as f32 / 8_388_608.0);
            }
        }
        WavSample::S32 => {
            for chunk in data[..frames * channels * 4].chunks_exact(4) {
                out.push(
                    i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
                        / 2_147_483_648.0,
                );
            }
        }
        WavSample::F32 => {
            for chunk in data[..frames * channels * 4].chunks_exact(4) {
                out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }
        WavSample::F64 => {
            for chunk in data[..frames * channels * 8].chunks_exact(8) {
                let value = f64::from_le_bytes([
                    chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
                ]);
                out.push(value as f32);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::source::LocalFileSource;
    use crate::player::test_support::temp_path;

    fn wav_bytes(
        format_tag: u16,
        channels: u16,
        sample_rate: u32,
        bits: u16,
        data: &[u8],
    ) -> Vec<u8> {
        let block_align = channels * (bits / 8);
        let byte_rate = sample_rate * u32::from(block_align);
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&format_tag.to_le_bytes());
        fmt.extend_from_slice(&channels.to_le_bytes());
        fmt.extend_from_slice(&sample_rate.to_le_bytes());
        fmt.extend_from_slice(&byte_rate.to_le_bytes());
        fmt.extend_from_slice(&block_align.to_le_bytes());
        fmt.extend_from_slice(&bits.to_le_bytes());
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        out.extend_from_slice(&fmt);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    async fn open_bytes(name: &str, bytes: &[u8]) -> Result<WavDemuxer, String> {
        let path = temp_path(name);
        std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
        let source = Arc::new(MediaSource::Local(
            LocalFileSource::open(&path).map_err(|err| err.to_string())?,
        ));
        let demuxer = WavDemuxer::open(source).await;
        let _ = std::fs::remove_file(&path);
        demuxer
    }

    #[tokio::test]
    async fn decodes_pcm16_wav_into_chunks_and_seeks() {
        let mut data = Vec::new();
        for idx in 0..2_000i16 {
            data.extend_from_slice(&idx.to_le_bytes());
            data.extend_from_slice(&(-idx).to_le_bytes());
        }
        let wav = wav_bytes(1, 2, 8_000, 16, &data);
        let mut demuxer = open_bytes("wav16", &wav)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(demuxer.track().codec_id, "pcm_s16le");
        assert_eq!(demuxer.track().sample_rate, Some(8_000));
        assert_eq!(demuxer.track().channels, Some(2));
        assert_eq!(demuxer.duration_ms(), 250);

        let first = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("missing first packet"));
        assert_eq!(first.pts_us, 0);
        assert_eq!(first.data.len(), 8_000);
        assert_eq!(first.kind, TrackKind::Audio);

        demuxer
            .seek(125)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let after = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("missing packet after seek"));
        assert_eq!(after.pts_us, 125_000);
        let pcm = decode_pcm_to_f32(&after.data, WavSample::S16, 2);
        assert_eq!(pcm.len(), after.data.len() / 2);
        // Frame 0 of the seeked region is sample index 1000: first sample 1000/32768.
        assert!((pcm[0] - 1000.0 / 32_768.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn decodes_float_and_u8_and_rejects_unknown_formats() {
        let f32_data: Vec<u8> = [0.5f32, -0.25, 1.0, -1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let mut demuxer = open_bytes("wavf32", &wav_bytes(3, 2, 48_000, 32, &f32_data))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(demuxer.track().codec_id, "pcm_f32le");
        let (pcm, pts) = demuxer
            .read_pcm_f32()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("missing pcm"));
        assert_eq!(pts, 0);
        assert_eq!(pcm, vec![0.5, -0.25, 1.0, -1.0]);

        let mut u8_demuxer = open_bytes("wavu8", &wav_bytes(1, 1, 8_000, 8, &[0, 128, 255]))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let (pcm8, _) = u8_demuxer
            .read_pcm_f32()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("missing u8 pcm"));
        assert_eq!(pcm8.len(), 3);
        assert!((pcm8[0] + 1.0).abs() < 1e-6);
        assert!(pcm8[1].abs() < 1e-6);
        assert!((pcm8[2] - 127.0 / 128.0).abs() < 1e-6);

        let bad = wav_bytes(0x55, 2, 44_100, 16, &[0u8; 16]);
        assert!(open_bytes("wavbad", &bad).await.is_err());

        let not_wave = b"RIFF\x00\x00\x00\x00AVI ".to_vec();
        assert!(open_bytes("notwave", &not_wave).await.is_err());
    }

    #[tokio::test]
    async fn pcm_conversion_handles_24_and_32_bit() {
        let s24 = [0x00, 0x00, 0x80u8, 0xFF, 0xFF, 0x7F];
        let out24 = decode_pcm_to_f32(&s24, WavSample::S24, 1);
        assert!((out24[0] + 1.0).abs() < 1e-6);
        assert!((out24[1] - 1.0).abs() < 1e-4);

        let s32 = i32::MIN.to_le_bytes();
        let out32 = decode_pcm_to_f32(&s32, WavSample::S32, 1);
        assert_eq!(out32, vec![-1.0]);

        let f64_data = 0.25f64.to_le_bytes();
        let out64 = decode_pcm_to_f32(&f64_data, WavSample::F64, 1);
        assert_eq!(out64, vec![0.25]);
    }
}
