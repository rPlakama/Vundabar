//! Streaming native FLAC demuxer.
//!
//! FLAC frames are self-delimiting only through their subframe bitstream, so
//! this module walks each frame's bit-level structure (header, subframes,
//! residual partitions, padding, CRC-16) to compute exact frame boundaries
//! without any C library. Frames are emitted one per `AMediaCodec` input
//! buffer; the STREAMINFO block (with the last-metadata flag set) is exported
//! as `csd-0`, matching AOSP's `C2SoftFlacDec` / ExoPlayer convention.
//!
//! Seeking uses the optional SEEKTABLE when present, otherwise a bounded
//! binary search over frame headers (validated with CRC-8 and STREAMINFO
//! cross-checks) followed by forward frame skipping.

use std::sync::Arc;

use crate::player::flac_bitstream::{
    FlacFrameHeader, FlacStreamInfo, FrameParse, HeaderStep, parse_flac_frame,
    parse_frame_header,
};
use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

/// Largest FLAC metadata block we will buffer (STREAMINFO/SEEKTABLE only; other
/// blocks are skipped by offset).
const MAX_METADATA_BLOCK_BYTES: u64 = 16 * 1024 * 1024;
/// Largest FLAC frame we will buffer while walking the bitstream (covers
/// 65535 samples * 8 channels * 32-bit worst case with margin).
const MAX_FLAC_FRAME_BYTES: usize = 3 * 1024 * 1024;
/// Window used by the seek header scanner.
const SEEK_SCAN_WINDOW: usize = 128 * 1024;
/// Guard against corrupt streams that never produce a valid frame.
const MAX_RESYNC_ATTEMPTS: u32 = 16;

async fn find_header_at_or_after(
    source: &Arc<MediaSource>,
    probe: u64,
    total_len: u64,
    info: &FlacStreamInfo,
) -> Option<(u64, FlacFrameHeader)> {
    if probe >= total_len {
        return None;
    }
    let read_len = usize::try_from(total_len.saturating_sub(probe).min(SEEK_SCAN_WINDOW as u64)).ok()?;
    if read_len < 8 {
        return None;
    }
    let data = source.read_at(probe, read_len).await.ok()?;
    if data.len() < 8 {
        return None;
    }
    for idx in 0..=data.len() - 8 {
        if data[idx] == 0xFF && (data[idx + 1] & 0xFE) == 0xF8
            && let HeaderStep::Ok { header, .. } = parse_frame_header(&data[idx..], info)
        {
            return Some((probe + idx as u64, header));
        }
    }
    None
}

/// Native FLAC stream demuxer.
pub struct FlacDemuxer {
    reader: StreamReader,
    source: Arc<MediaSource>,
    total_len: u64,
    track: DemuxTrack,
    info: FlacStreamInfo,
    audio_offset: u64,
    fixed_block_size: u32,
    seek_points: Vec<(u64, u64)>,
    duration_ms: i64,
    seek_floor_us: i64,
}

impl FlacDemuxer {
    pub async fn open(source: Arc<MediaSource>, duration_hint_ms: i64) -> Result<Self, String> {
        let mut reader = StreamReader::new(Arc::clone(&source), 0);
        let total_len = reader
            .total_len()
            .await
            .map_err(|err| format!("flac length unavailable: {err}"))?;
        skip_id3v2(&mut reader).await?;
        let marker = reader
            .read_exact(4)
            .await
            .map_err(|err| format!("flac marker read failed: {err}"))?;
        if marker != b"fLaC" {
            return Err("not a native FLAC stream".to_owned());
        }
        let mut info: Option<FlacStreamInfo> = None;
        let mut streaminfo_block: Option<Vec<u8>> = None;
        let mut seek_points: Vec<(u64, u64)> = Vec::new();
        loop {
            let head = reader
                .read_exact(4)
                .await
                .map_err(|err| format!("flac metadata header failed: {err}"))?;
            let last = (head[0] & 0x80) != 0;
            let block_type = head[0] & 0x7F;
            let length = (u64::from(head[1]) << 16) | (u64::from(head[2]) << 8) | u64::from(head[3]);
            if length > MAX_METADATA_BLOCK_BYTES {
                return Err(format!("flac metadata block too large ({length} bytes)"));
            }
            match block_type {
                0 => {
                    if length < 34 {
                        return Err("invalid FLAC STREAMINFO length".to_owned());
                    }
                    let body = reader
                        .read_exact(34)
                        .await
                        .map_err(|err| format!("flac STREAMINFO read failed: {err}"))?;
                    let parsed = parse_streaminfo(&body)?;
                    let mut csd = Vec::with_capacity(42);
                    csd.extend_from_slice(b"fLaC");
                    // Last-metadata-block flag + type 0 + length 34.
                    csd.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
                    csd.extend_from_slice(&body);
                    streaminfo_block = Some(csd);
                    info = Some(parsed);
                    if length > 34 {
                        reader.skip(length - 34);
                    }
                }
                3 => {
                    if length % 18 != 0 || seek_points.len() > 65_536 {
                        reader.skip(length);
                    } else {
                        let body = reader
                            .read_exact(length as usize)
                            .await
                            .map_err(|err| format!("flac SEEKTABLE read failed: {err}"))?;
                        for chunk in body.chunks_exact(18) {
                            let sample = u64::from_be_bytes([
                                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5],
                                chunk[6], chunk[7],
                            ]);
                            let offset = u64::from_be_bytes([
                                chunk[8], chunk[9], chunk[10], chunk[11], chunk[12], chunk[13],
                                chunk[14], chunk[15],
                            ]);
                            if sample != u64::MAX {
                                seek_points.push((sample, offset));
                            }
                        }
                    }
                }
                _ => {
                    reader.skip(length);
                }
            }
            if last {
                break;
            }
        }
        let info = info.ok_or_else(|| "FLAC stream has no STREAMINFO block".to_owned())?;
        let csd = streaminfo_block.ok_or_else(|| "missing FLAC STREAMINFO".to_owned())?;
        let audio_offset = reader.position();
        seek_points.sort_unstable_by_key(|(sample, _)| *sample);
        let (first_offset, fixed_block_size) = if info.total_samples == 0 && info.max_blocksize == 0 {
            (audio_offset, 0)
        } else {
            match find_header_at_or_after(&source, audio_offset, total_len, &info).await {
                Some((offset, header)) => {
                    let fixed = if info.min_blocksize == info.max_blocksize && info.max_blocksize > 0 {
                        u32::from(info.max_blocksize)
                    } else {
                        header.blocksize
                    };
                    (offset, fixed)
                }
                None => {
                    if info.total_samples == 0 {
                        (audio_offset, 0)
                    } else {
                        return Err("no valid FLAC audio frames found".to_owned());
                    }
                }
            }
        };
        let duration_ms = if info.total_samples > 0 {
            (info.total_samples.saturating_mul(1_000) / u64::from(info.sample_rate).max(1)) as i64
        } else {
            duration_hint_ms.max(0)
        };
        let track = DemuxTrack {
            track_number: 1,
            kind: TrackKind::Audio,
            codec_id: "flac".to_owned(),
            language: None,
            name: None,
            width: None,
            height: None,
            sample_rate: Some(info.sample_rate),
            channels: Some(u32::from(info.channels)),
            codec_private: csd,
            extra_codec_config: Vec::new(),
            is_default: true,
        };
        reader.seek(first_offset);
        Ok(Self {
            reader,
            source,
            total_len,
            track,
            info,
            audio_offset,
            fixed_block_size,
            seek_points,
            duration_ms,
            seek_floor_us: 0,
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

    fn frame_start_sample(&self, header: &FlacFrameHeader) -> u64 {
        if header.blocking_variable {
            header.number
        } else {
            header
                .number
                .saturating_mul(u64::from(self.fixed_block_size.max(1)))
        }
    }

    async fn resync_from(&mut self, start: u64) -> bool {
        if let Some((offset, _)) = find_header_at_or_after(&self.source, start, self.total_len, &self.info).await {
            self.reader.seek(offset);
            true
        } else {
            false
        }
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        let mut needed = 8 * 1024usize;
        let mut resyncs = 0u32;
        loop {
            self.reader
                .ensure_buffered(needed)
                .await
                .map_err(|err| format!("flac frame buffer failed: {err}"))?;
            enum Action {
                Packet(FlacFrameHeader, usize, Vec<u8>),
                NeedMore(usize),
                Invalid,
                Eof,
            }
            let action = {
                let slice = self
                    .reader
                    .peek_up_to(needed)
                    .await
                    .map_err(|err| format!("flac peek failed: {err}"))?;
                if slice.is_empty() {
                    Action::Eof
                } else {
                    match parse_flac_frame(slice, &self.info) {
                        FrameParse::Ok { header, len } => {
                            Action::Packet(header, len, slice[..len].to_vec())
                        }
                        FrameParse::NeedMore => Action::NeedMore(slice.len()),
                        FrameParse::Invalid => Action::Invalid,
                    }
                }
            };
            match action {
                Action::Eof => return Ok(None),
                Action::Packet(header, len, data) => {
                    self.reader.consume(len);
                    let sample_rate = u64::from(header.sample_rate).max(1);
                    let start_sample = self.frame_start_sample(&header);
                    let pts_us = (start_sample.saturating_mul(1_000_000) / sample_rate) as i64;
                    let duration_us =
                        (u64::from(header.blocksize).saturating_mul(1_000_000) / sample_rate) as i64;
                    if pts_us.saturating_add(duration_us) <= self.seek_floor_us {
                        continue;
                    }
                    return Ok(Some(DemuxPacket {
                        track_number: 1,
                        kind: TrackKind::Audio,
                        pts_us,
                        duration_us,
                        keyframe: true,
                        data,
                    }));
                }
                Action::NeedMore(buffered) => {
                    if buffered < needed {
                        // No more bytes can be fetched: trailing partial bytes.
                        return Ok(None);
                    }
                    if needed >= MAX_FLAC_FRAME_BYTES {
                        return Ok(None);
                    }
                    needed = (needed * 2).min(MAX_FLAC_FRAME_BYTES);
                }
                Action::Invalid => {
                    resyncs += 1;
                    if resyncs > MAX_RESYNC_ATTEMPTS {
                        return Ok(None);
                    }
                    let start = self.reader.position().saturating_add(1);
                    if !self.resync_from(start).await {
                        return Ok(None);
                    }
                    needed = 8 * 1024;
                }
            }
        }
    }

    /// Seek to the frame containing `target_ms`. SEEKTABLE entries are used
    /// when present; otherwise a bounded binary search over CRC-validated frame
    /// headers finds a nearby frame and the demux loop skips the remainder.
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_ms = target_ms.max(0);
        let target_us = target_ms.saturating_mul(1_000);
        let sample_rate = u64::from(self.info.sample_rate).max(1);
        let target_sample = (target_ms as u64).saturating_mul(sample_rate) / 1_000;
        if self.info.total_samples > 0 && target_sample >= self.info.total_samples {
            self.reader.seek(self.total_len);
            self.seek_floor_us = target_us;
            return Ok(());
        }
        self.seek_floor_us = target_us;
        if !self.seek_points.is_empty() {
            let mut chosen = (0u64, 0u64);
            for &(sample, offset) in &self.seek_points {
                if sample <= target_sample {
                    chosen = (sample, offset);
                } else {
                    break;
                }
            }
            let _ = chosen.0;
            let offset = self
                .audio_offset
                .saturating_add(chosen.1)
                .min(self.total_len.saturating_sub(1).max(self.audio_offset));
            self.reader.seek(offset);
            return Ok(());
        }
        let mut low = self.audio_offset;
        let mut high = self.total_len;
        let mut best: Option<u64> = None;
        for _ in 0..40 {
            if low >= high {
                break;
            }
            let mid = low + (high - low) / 2;
            match find_header_at_or_after(&self.source, mid, self.total_len, &self.info).await {
                Some((offset, header)) => {
                    let sample = self.frame_start_sample(&header);
                    if sample <= target_sample {
                        best = Some(offset);
                        low = offset.saturating_add(8).max(mid.saturating_add(1));
                    } else if offset <= mid {
                        // First header at/after mid is already past target; look
                        // for a header between low and mid instead.
                        high = mid;
                    } else {
                        high = offset;
                    }
                }
                None => high = mid,
            }
        }
        let start = best.unwrap_or(self.audio_offset);
        self.reader.seek(start);
        Ok(())
    }
}

fn parse_streaminfo(body: &[u8]) -> Result<FlacStreamInfo, String> {
    if body.len() < 34 {
        return Err("truncated FLAC STREAMINFO".to_owned());
    }
    let min_blocksize = u16::from_be_bytes([body[0], body[1]]);
    let max_blocksize = u16::from_be_bytes([body[2], body[3]]);
    let packed = u64::from_be_bytes([
        body[10], body[11], body[12], body[13], body[14], body[15], body[16], body[17],
    ]);
    let sample_rate = ((packed >> 44) & 0x000F_FFFF) as u32;
    let channels = (((packed >> 41) & 0x07) + 1) as u8;
    let bits_per_sample = (((packed >> 36) & 0x1F) + 1) as u8;
    let total_samples = packed & 0x0000_000F_FFFF_FFFF;
    if !(1_000..=384_000).contains(&sample_rate) {
        return Err(format!("unsupported FLAC sample rate: {sample_rate}"));
    }
    if !(1..=8).contains(&channels) {
        return Err(format!("unsupported FLAC channel count: {channels}"));
    }
    if !(4..=32).contains(&bits_per_sample) {
        return Err(format!("unsupported FLAC bit depth: {bits_per_sample}"));
    }
    Ok(FlacStreamInfo {
        min_blocksize,
        max_blocksize,
        sample_rate,
        channels,
        bits_per_sample,
        total_samples,
    })
}

async fn skip_id3v2(reader: &mut StreamReader) -> Result<(), String> {
    for _ in 0..4 {
        let head = reader
            .peek_up_to(10)
            .await
            .map_err(|err| format!("flac tag probe failed: {err}"))?;
        if head.len() < 10 || &head[..3] != b"ID3" {
            return Ok(());
        }
        let flags = head[5];
        let size = ((head[6] as u64 & 0x7F) << 21)
            | ((head[7] as u64 & 0x7F) << 14)
            | ((head[8] as u64 & 0x7F) << 7)
            | (head[9] as u64 & 0x7F);
        let mut skip = 10 + size;
        if (flags & 0x10) != 0 {
            skip = skip.saturating_add(10);
        }
        reader.skip(skip);
    }
    Ok(())
}

#[cfg(test)]
#[path = "demux_flac_tests.rs"]
mod tests;
