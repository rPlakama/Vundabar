//! Streaming MPEG Layer III (MP3) demuxer.
//!
//! Frames are parsed directly from the bounded [`StreamReader`] window; each
//! MP3 frame becomes one `AMediaCodec` (`audio/mpeg`) access unit. ID3v2 tags
//! are skipped on open, a leading Xing/Info VBR header is parsed for duration
//! and TOC-based seeking, and CBR seeks jump straight to the computed frame
//! offset. No full-file buffering is performed.

use std::sync::Arc;

use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const MAX_SCAN_BYTES: u64 = 1024 * 1024;
const SCAN_AFTER_FRAME_BYTES: u64 = 256 * 1024;
const MPEG1_LAYER3_KBPS: [u32; 16] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
];
const MPEG2_LAYER3_KBPS: [u32; 16] = [
    0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
];
const SAMPLE_RATES_V1: [u32; 3] = [44_100, 48_000, 32_000];
const SAMPLE_RATES_V2: [u32; 3] = [22_050, 24_000, 16_000];
const SAMPLE_RATES_V25: [u32; 3] = [11_025, 12_000, 8_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MpegVersion {
    V1,
    V2,
    V25,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mp3Header {
    version: MpegVersion,
    bitrate_kbps: u32,
    sample_rate: u32,
    channels: u8,
    frame_len: usize,
    samples_per_frame: u32,
}

fn parse_header(bytes: &[u8]) -> Option<Mp3Header> {
    if bytes.len() < 4 || bytes[0] != 0xFF || (bytes[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version = match (bytes[1] >> 3) & 0x03 {
        0 => MpegVersion::V25,
        2 => MpegVersion::V2,
        3 => MpegVersion::V1,
        _ => return None,
    };
    // Layer bits: only Layer III (01) is supported.
    if ((bytes[1] >> 1) & 0x03) != 0x01 {
        return None;
    }
    let bitrate_index = (bytes[2] >> 4) as usize;
    let sample_rate_index = ((bytes[2] >> 2) & 0x03) as usize;
    let padding = ((bytes[2] >> 1) & 0x01) as usize;
    if bitrate_index == 0 || bitrate_index == 15 || sample_rate_index == 3 {
        return None;
    }
    let (bitrate_kbps, sample_rate, samples_per_frame) = match version {
        MpegVersion::V1 => (
            MPEG1_LAYER3_KBPS[bitrate_index],
            SAMPLE_RATES_V1[sample_rate_index],
            1_152,
        ),
        MpegVersion::V2 => (
            MPEG2_LAYER3_KBPS[bitrate_index],
            SAMPLE_RATES_V2[sample_rate_index],
            576,
        ),
        MpegVersion::V25 => (
            MPEG2_LAYER3_KBPS[bitrate_index],
            SAMPLE_RATES_V25[sample_rate_index],
            576,
        ),
    };
    if bitrate_kbps == 0 || sample_rate == 0 {
        return None;
    }
    let channels = if (bytes[3] >> 6) == 0x03 { 1 } else { 2 };
    let frame_len = match version {
        MpegVersion::V1 => (144 * bitrate_kbps as usize * 1_000 / sample_rate as usize) + padding,
        MpegVersion::V2 | MpegVersion::V25 => {
            (72 * bitrate_kbps as usize * 1_000 / sample_rate as usize) + padding
        }
    };
    if frame_len < 24 {
        return None;
    }
    Some(Mp3Header {
        version,
        bitrate_kbps,
        sample_rate,
        channels,
        frame_len,
        samples_per_frame,
    })
}

#[derive(Debug, Clone, Default)]
struct XingInfo {
    frames: Option<u32>,
    bytes: Option<u32>,
    toc: Option<[u8; 100]>,
}

fn parse_xing(frame: &[u8], header: &Mp3Header) -> Option<XingInfo> {
    let side_info = match (header.version, header.channels) {
        (MpegVersion::V1, 1) => 17,
        (MpegVersion::V1, _) => 32,
        (_, 1) => 9,
        (_, _) => 17,
    };
    let offset = 4 + side_info;
    if frame.len() < offset + 8 {
        return None;
    }
    let tag = &frame[offset..offset + 4];
    if tag != b"Xing" && tag != b"Info" {
        return None;
    }
    let flags = u32::from_be_bytes([
        frame[offset + 4],
        frame[offset + 5],
        frame[offset + 6],
        frame[offset + 7],
    ]);
    let mut pos = offset + 8;
    let mut info = XingInfo::default();
    if (flags & 0x01) != 0 {
        if frame.len() < pos + 4 {
            return Some(info);
        }
        info.frames = Some(u32::from_be_bytes([
            frame[pos],
            frame[pos + 1],
            frame[pos + 2],
            frame[pos + 3],
        ]));
        pos += 4;
    }
    if (flags & 0x02) != 0 {
        if frame.len() < pos + 4 {
            return Some(info);
        }
        info.bytes = Some(u32::from_be_bytes([
            frame[pos],
            frame[pos + 1],
            frame[pos + 2],
            frame[pos + 3],
        ]));
        pos += 4;
    }
    if (flags & 0x04) != 0 && frame.len() >= pos + 100 {
        let mut toc = [0u8; 100];
        toc.copy_from_slice(&frame[pos..pos + 100]);
        info.toc = Some(toc);
    }
    Some(info)
}

/// MP3 stream demuxer.
pub struct Mp3Demuxer {
    reader: StreamReader,
    track: DemuxTrack,
    total_len: u64,
    audio_start: u64,
    first_header: Mp3Header,
    xing: Option<XingInfo>,
    duration_ms: i64,
    next_pts_us: i64,
    seek_floor_us: i64,
}

impl Mp3Demuxer {
    /// Open an MP3 stream. `duration_hint_ms` comes from the queue item and is
    /// used only when the stream has neither a Xing/Info frame nor another way
    /// to derive a duration.
    pub async fn open(source: Arc<MediaSource>, duration_hint_ms: i64) -> Result<Self, String> {
        let mut reader = StreamReader::new(source, 0);
        let total_len = reader
            .total_len()
            .await
            .map_err(|err| format!("mp3 length unavailable: {err}"))?;
        if total_len < 4 {
            return Err("mp3 stream too short".to_owned());
        }
        skip_id3v2(&mut reader).await?;
        let Some(first) = find_frame(&mut reader, MAX_SCAN_BYTES).await? else {
            return Err("no MPEG Layer III frame found".to_owned());
        };
        let first_frame_offset = reader.position();
        let frame_bytes = reader
            .peek(first.frame_len)
            .await
            .map_err(|err| format!("mp3 frame read failed: {err}"))?
            .to_vec();
        let xing = parse_xing(&frame_bytes, &first);
        let (audio_start, first_header) = if xing.is_some() {
            let audio_start = first_frame_offset + first.frame_len as u64;
            reader.seek(audio_start);
            match find_frame(&mut reader, 64 * 1024).await? {
                Some(header) => (audio_start, header),
                None => {
                    // Xing-only file with no audio frames: treat as empty stream.
                    let track = DemuxTrack {
                        track_number: 1,
                        kind: TrackKind::Audio,
                        codec_id: "mp3".to_owned(),
                        language: None,
                        name: None,
                        width: None,
                        height: None,
                        sample_rate: Some(first.sample_rate),
                        channels: Some(u32::from(first.channels)),
                        codec_private: Vec::new(),
                        extra_codec_config: Vec::new(),
                        is_default: true,
                    };
                    let duration_ms = xing_duration_ms(&xing, &first)
                        .filter(|value| *value > 0)
                        .unwrap_or(duration_hint_ms.max(0));
                    return Ok(Self {
                        reader,
                        track,
                        total_len,
                        audio_start,
                        first_header: first,
                        xing,
                        duration_ms,
                        next_pts_us: 0,
                        seek_floor_us: i64::MAX,
                    });
                }
            }
        } else {
            (first_frame_offset, first)
        };

        let duration_ms = xing_duration_ms(&xing, &first_header)
            .filter(|value| *value > 0)
            .or_else(|| (duration_hint_ms > 0).then_some(duration_hint_ms))
            .unwrap_or_else(|| {
                let bytes = total_len.saturating_sub(audio_start);
                let bitrate = u64::from(first_header.bitrate_kbps).max(1);
                ((bytes.saturating_mul(8)) / bitrate) as i64
            });
        let track = DemuxTrack {
            track_number: 1,
            kind: TrackKind::Audio,
            codec_id: "mp3".to_owned(),
            language: None,
            name: None,
            width: None,
            height: None,
            sample_rate: Some(first_header.sample_rate),
            channels: Some(u32::from(first_header.channels)),
            codec_private: Vec::new(),
            extra_codec_config: Vec::new(),
            is_default: true,
        };
        reader.seek(audio_start);
        Ok(Self {
            reader,
            track,
            total_len,
            audio_start,
            first_header,
            xing,
            duration_ms,
            next_pts_us: 0,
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

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        loop {
            let Some(header) = find_frame(&mut self.reader, SCAN_AFTER_FRAME_BYTES).await? else {
                return Ok(None);
            };
            let frame_offset = self.reader.position();
            if frame_offset.saturating_add(header.frame_len as u64) > self.total_len {
                // Truncated trailing frame (or ID3v1 tail) — end the stream.
                return Ok(None);
            }
            let data = self
                .reader
                .read_exact(header.frame_len)
                .await
                .map_err(|err| format!("mp3 frame read failed: {err}"))?;
            let duration_us = i64::from(header.samples_per_frame).saturating_mul(1_000_000)
                / i64::from(header.sample_rate).max(1);
            let pts_us = self.next_pts_us;
            self.next_pts_us = self.next_pts_us.saturating_add(duration_us);
            if self.next_pts_us <= self.seek_floor_us {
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
    }

    /// Jump to `target_ms`. CBR streams compute the exact frame offset. VBR
    /// streams with a Xing TOC jump to the TOC's nearest byte offset and resync
    /// to the next valid frame; streams without a TOC fall back to a linear
    /// scan from the start (correct but slower).
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_ms = target_ms.max(0);
        let target_us = target_ms.saturating_mul(1_000);
        if self.duration_ms > 0 && target_ms >= self.duration_ms {
            self.reader.seek(self.total_len);
            self.next_pts_us = target_us;
            self.seek_floor_us = target_us;
            return Ok(());
        }
        let sr = u64::from(self.first_header.sample_rate).max(1);
        let spf = u64::from(self.first_header.samples_per_frame).max(1);
        let target_frame = (target_ms as u64).saturating_mul(sr) / (1_000 * spf);
        let target_frame_start_us = (target_frame * spf * 1_000_000 / sr) as i64;

        let offset = if let Some(xing) = &self.xing {
            if let (Some(toc), Some(total_frames)) = (xing.toc.as_ref(), xing.frames)
                && total_frames > 0
            {
                let percent = ((target_frame * 100) / u64::from(total_frames)).min(99) as usize;
                let audio_bytes = xing
                    .bytes
                    .map(u64::from)
                    .unwrap_or_else(|| self.total_len.saturating_sub(self.audio_start));
                let delta = u64::from(toc[percent]).saturating_mul(audio_bytes) / 256;
                self.audio_start.saturating_add(delta)
            } else {
                let frame_len = self.first_header.frame_len as u64;
                self.audio_start
                    .saturating_add(target_frame.saturating_mul(frame_len))
            }
        } else {
            let frame_len = self.first_header.frame_len as u64;
            self.audio_start
                .saturating_add(target_frame.saturating_mul(frame_len))
        };
        let offset = offset.min(self.total_len.saturating_sub(4));
        self.reader.seek(offset);
        // Verify we can find a frame; fall back to the start if we overshot.
        if find_frame(&mut self.reader, 64 * 1024).await?.is_none() {
            self.reader.seek(self.audio_start);
            if find_frame(&mut self.reader, 64 * 1024).await?.is_none() {
                self.next_pts_us = 0;
                self.seek_floor_us = i64::MAX;
                return Ok(());
            }
            self.next_pts_us = 0;
        } else {
            self.next_pts_us = target_frame_start_us;
        }
        self.seek_floor_us = target_us;
        Ok(())
    }
}

fn xing_duration_ms(xing: &Option<XingInfo>, header: &Mp3Header) -> Option<i64> {
    let frames = xing.as_ref()?.frames?;
    let samples = u64::from(frames).saturating_mul(u64::from(header.samples_per_frame));
    Some((samples.saturating_mul(1_000) / u64::from(header.sample_rate).max(1)) as i64)
}

async fn skip_id3v2(reader: &mut StreamReader) -> Result<(), String> {
    for _ in 0..4 {
        let head = reader
            .peek_up_to(10)
            .await
            .map_err(|err| format!("mp3 tag probe failed: {err}"))?;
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
        if reader.position() + 4 > reader.total_len().await.unwrap_or(u64::MAX) {
            return Ok(());
        }
    }
    Ok(())
}

/// Scan forward for the next valid MPEG Layer III frame header, leaving the
/// reader positioned exactly at the frame start.
async fn find_frame(
    reader: &mut StreamReader,
    scan_limit: u64,
) -> Result<Option<Mp3Header>, String> {
    let mut scanned = 0u64;
    loop {
        if scanned >= scan_limit {
            return Ok(None);
        }
        let (parsed, advance) = {
            let buffered = reader
                .peek_up_to(4096)
                .await
                .map_err(|err| format!("mp3 scan read failed: {err}"))?;
            if buffered.is_empty() {
                return Ok(None);
            }
            let mut found: Option<(usize, Mp3Header)> = None;
            let mut idx = 0usize;
            while idx + 4 <= buffered.len() {
                if buffered[idx] == 0xFF
                    && let Some(header) = parse_header(&buffered[idx..idx + 4])
                {
                    found = Some((idx, header));
                    break;
                }
                idx += 1;
            }
            if let Some((offset, header)) = found {
                (Some(header), offset)
            } else {
                (None, buffered.len().saturating_sub(3).max(1))
            }
        };
        if let Some(header) = parsed {
            reader.consume(advance);
            return Ok(Some(header));
        }
        scanned = scanned.saturating_add(advance as u64);
        reader.consume(advance);
        if reader.position() >= reader.known_total_len().unwrap_or(u64::MAX) {
            return Ok(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::source::LocalFileSource;
    use crate::player::test_support::temp_path;

    fn frame(bitrate_index: u8, padding: bool) -> Vec<u8> {
        let header = [
            0xFF,
            0xFB,
            (bitrate_index << 4) | (u8::from(padding) << 1),
            0x00,
        ];
        let parsed = parse_header(&header).unwrap_or_else(|| panic!("valid header"));
        let mut out = vec![0u8; parsed.frame_len];
        out[..4].copy_from_slice(&header);
        out
    }

    fn cbr_stream(frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..frames {
            out.extend_from_slice(&frame(9, false)); // 128 kbps, 44.1 kHz, stereo
        }
        out
    }

    async fn open_bytes(name: &str, bytes: &[u8], hint_ms: i64) -> Result<Mp3Demuxer, String> {
        let path = temp_path(name);
        std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
        let source = Arc::new(MediaSource::Local(
            LocalFileSource::open(&path).map_err(|err| err.to_string())?,
        ));
        let demuxer = Mp3Demuxer::open(source, hint_ms).await;
        let _ = std::fs::remove_file(&path);
        demuxer
    }

    #[test]
    fn parses_mpeg1_and_mpeg2_headers() {
        let h1 = parse_header(&[0xFF, 0xFB, 0x90, 0x00]).unwrap_or_else(|| panic!("header"));
        assert_eq!(h1.version, MpegVersion::V1);
        assert_eq!(h1.bitrate_kbps, 128);
        assert_eq!(h1.sample_rate, 44_100);
        assert_eq!(h1.channels, 2);
        assert_eq!(h1.frame_len, 417);
        assert_eq!(h1.samples_per_frame, 1152);

        // MPEG2 (version bits 10), Layer III (01), 64 kbps index 8, 24 kHz idx 1.
        let h2 = parse_header(&[0xFF, 0xF3, 0x84, 0xC0]).unwrap_or_else(|| panic!("header"));
        assert_eq!(h2.version, MpegVersion::V2);
        assert_eq!(h2.bitrate_kbps, 64);
        assert_eq!(h2.sample_rate, 24_000);
        assert_eq!(h2.channels, 1);
        assert_eq!(h2.samples_per_frame, 576);

        assert!(parse_header(&[0xFF, 0xFB, 0xF0, 0x00]).is_none());
        assert!(parse_header(&[0xFF, 0xFB, 0x9C, 0x00]).is_none());
        assert!(parse_header(&[0xFF, 0xFD, 0x90, 0x00]).is_none()); // Layer II
        assert!(parse_header(&[0x00, 0x00, 0x00, 0x00]).is_none());
    }

    #[tokio::test]
    async fn streams_cbr_frames_with_monotonic_pts_and_duration() {
        let bytes = cbr_stream(5);
        let mut demuxer = open_bytes("mp3cbr", &bytes, 0)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(demuxer.track().codec_id, "mp3");
        assert_eq!(demuxer.track().sample_rate, Some(44_100));
        assert_eq!(demuxer.track().channels, Some(2));
        // 5 * 1152 / 44100 s = 130.6 ms
        assert_eq!(demuxer.duration_ms(), 130);

        let mut pts = Vec::new();
        while let Some(packet) = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
        {
            assert_eq!(packet.data.len(), 417);
            assert_eq!(packet.kind, TrackKind::Audio);
            assert!(packet.keyframe);
            pts.push(packet.pts_us);
        }
        assert_eq!(pts.len(), 5);
        assert_eq!(pts[0], 0);
        assert_eq!(pts[1], 26_122);
        assert_eq!(pts[4], 104_488);
    }

    #[tokio::test]
    async fn skips_id3v2_and_trailing_id3v1() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"ID3");
        bytes.extend_from_slice(&[4, 0, 0]);
        let tag_size = 20u32;
        bytes.push(0);
        bytes.push(0);
        bytes.push(0);
        bytes.push((tag_size & 0x7F) as u8); // syncsafe (single byte)
        bytes.extend_from_slice(&[0u8; 20]);
        bytes.extend_from_slice(&cbr_stream(3));
        bytes.extend_from_slice(&[0u8; 128]);
        let mut demuxer = open_bytes("mp3id3", &bytes, 0)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let mut count = 0;
        while demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_some()
        {
            count += 1;
        }
        assert_eq!(count, 3);
    }

    #[tokio::test]
    async fn parses_xing_frame_duration_and_seeks_via_cbr_offset() {
        let mut first = frame(9, false);
        // Xing header at side-info offset 4 + 32 = 36 (MPEG1 stereo).
        first[36..40].copy_from_slice(b"Xing");
        first[40..44].copy_from_slice(&0x0000_0001u32.to_be_bytes()); // frames only
        first[44..48].copy_from_slice(&100u32.to_be_bytes());
        let mut bytes = first;
        bytes.extend_from_slice(&cbr_stream(4));
        let mut demuxer = open_bytes("mp3xing", &bytes, 0)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // 100 frames * 1152 / 44100 = 2612 ms, not the 4 actual frames.
        assert_eq!(demuxer.duration_ms(), 2612);
        assert_eq!(demuxer.audio_start, 417);

        // First audio packet starts at 0, not at the Xing frame.
        let packet = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("packet"));
        assert_eq!(packet.pts_us, 0);

        // Seek to 60 ms (frame index 2): offset = 417 + 2 * 417.
        demuxer.seek(60).await.unwrap_or_else(|err| panic!("{err}"));
        let packet = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("packet after seek"));
        assert_eq!(packet.pts_us, 52_244);
        let packet2 = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("second packet"));
        assert_eq!(packet2.pts_us, 78_366);
    }

    #[tokio::test]
    async fn seek_skips_frames_before_target_and_falls_back_to_duration_hint() {
        let bytes = cbr_stream(10);
        let mut demuxer = open_bytes("mp3seek", &bytes, 4_321)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(demuxer.duration_ms(), 4_321);
        demuxer
            .seek(100)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let packet = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("packet"));
        // target 100 ms -> frame 3 starts at 78.367 ms and ends past 100 ms.
        assert_eq!(packet.pts_us, 78_367);
        let next = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|| panic!("next packet"));
        assert_eq!(next.pts_us, 104_489);

        demuxer
            .seek(10_000)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(
            demuxer
                .next_packet()
                .await
                .unwrap_or_else(|err| panic!("{err}"))
                .is_none()
        );
    }

    #[tokio::test]
    async fn resyncs_after_junk_bytes_between_frames() {
        let mut bytes = cbr_stream(1);
        bytes.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55]);
        bytes.extend_from_slice(&cbr_stream(2));
        let mut demuxer = open_bytes("mp3junk", &bytes, 0)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let mut count = 0;
        let mut pts = Vec::new();
        while let Some(packet) = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
        {
            count += 1;
            pts.push(packet.pts_us);
        }
        assert_eq!(count, 3);
        assert_eq!(pts[0], 0);
        assert!(pts[1] > 0);
    }

    #[tokio::test]
    async fn rejects_non_mp3_input() {
        let bytes = b"not an mp3 stream at all, definitely not a frame header".to_vec();
        assert!(open_bytes("mp3bad", &bytes, 0).await.is_err());
    }
}
