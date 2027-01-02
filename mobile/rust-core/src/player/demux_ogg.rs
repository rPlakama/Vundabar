//! Streaming Ogg demuxer for Opus and Vorbis (the two codecs produced by the
//! Vundabar Listen scanner's Ogg probe).
//!
//! Pages are validated with the Ogg CRC-32, packets are reassembled across
//! page boundaries, and codec configuration mirrors AOSP's `OggExtractor`:
//! - Opus: `csd-0 = OpusHead`, `csd-1 = codec delay (ns, i64 LE)`,
//!   `csd-2 = 80 ms seek pre-roll (ns, i64 LE)`.
//! - Vorbis: `csd-0 = identification header`, `csd-1 = setup header`
//!   (the comment header is parsed/skipped, never sent as CSD).
//!
//! Seeking uses a bounded binary search over Ogg page granules, so a 60-minute
//! track jumps without scanning from the start.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use crate::player::reader::{MediaSource, StreamReader};
use crate::player::source::SourceError;
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const MAX_OGG_PACKET_BYTES: usize = 4 * 1024 * 1024;
const OGG_RESYNC_BYTES: u64 = 1024 * 1024;
const OGG_TAIL_PROBE_BYTES: u64 = 128 * 1024;
const OGG_OPUS_RATE: u32 = 48_000;
const OPUS_SEEK_PREROLL_NS: i64 = 80_000_000;

const fn ogg_crc_table_entry(mut crc: u32) -> u32 {
    let mut bit = 0;
    while bit < 8 {
        if crc & 0x8000_0000 != 0 {
            crc = (crc << 1) ^ 0x04C1_1DB7;
        } else {
            crc <<= 1;
        }
        bit += 1;
    }
    crc
}

fn ogg_crc_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (idx, slot) in table.iter_mut().enumerate() {
            *slot = ogg_crc_table_entry((idx as u32) << 24);
        }
        table
    })
}

fn ogg_crc(bytes: &[u8], initial: u32) -> u32 {
    let table = ogg_crc_table();
    let mut crc = initial;
    for &byte in bytes {
        let index = ((crc >> 24) as u8 ^ byte) as usize;
        crc = (crc << 8) ^ table[index];
    }
    crc
}

fn ogg_crc_page_with_zeroed_crc(raw: &[u8]) -> u32 {
    if raw.len() < 27 {
        return 0;
    }
    let mut crc = ogg_crc(&raw[..22], 0);
    crc = ogg_crc(&[0u8; 4], crc);
    ogg_crc(&raw[26..], crc)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OggKind {
    Opus,
    Vorbis,
}

struct OggPage {
    offset: u64,
    header_type: u8,
    granule: Option<u64>,
    segments: Vec<u8>,
    payload: Vec<u8>,
}

/// Build the raw page bytes from parsed parts (test helper).
#[cfg(test)]
fn encode_page(
    header_type: u8,
    granule: u64,
    serial: u32,
    seq: u32,
    segments: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let mut raw = Vec::with_capacity(27 + segments.len() + payload.len());
    raw.extend_from_slice(b"OggS");
    raw.push(0);
    raw.push(header_type);
    raw.extend_from_slice(&granule.to_le_bytes());
    raw.extend_from_slice(&serial.to_le_bytes());
    raw.extend_from_slice(&seq.to_le_bytes());
    raw.extend_from_slice(&[0u8; 4]);
    raw.push(segments.len() as u8);
    raw.extend_from_slice(segments);
    raw.extend_from_slice(payload);
    let crc = ogg_crc_page_with_zeroed_crc(&raw);
    raw[22..26].copy_from_slice(&crc.to_le_bytes());
    raw
}

fn next_packet_bytes(start: &[u8]) -> Option<(usize, u64)> {
    // Parse at `start` (which begins with "OggS") to get total page length and granule.
    if start.len() < 27 || &start[..4] != b"OggS" || start[4] != 0 {
        return None;
    }
    let nseg = start[26] as usize;
    if start.len() < 27 + nseg {
        return None;
    }
    let mut payload_len = 0usize;
    for &seg in &start[27..27 + nseg] {
        payload_len += seg as usize;
    }
    let total = 27 + nseg + payload_len;
    if total > 27 + 255 + 255 * 255 {
        return None;
    }
    let granule = u64::from_le_bytes([
        start[6], start[7], start[8], start[9], start[10], start[11], start[12], start[13],
    ]);
    Some((total, granule))
}

async fn read_page(reader: &mut StreamReader) -> Result<Option<OggPage>, String> {
    let total_len = reader.known_total_len();
    let mut scanned = 0u64;
    loop {
        if scanned > OGG_RESYNC_BYTES {
            return Err("ogg resync exceeded byte budget".to_owned());
        }
        let start = reader.position();
        if let Some(total) = total_len
            && total.saturating_sub(start) < 27
        {
            return Ok(None);
        }
        let capture = match reader.read_exact(4).await {
            Ok(bytes) => bytes,
            Err(SourceError::ShortRead { .. }) => return Ok(None),
            Err(err) => return Err(format!("ogg page capture read failed: {err}")),
        };
        if &capture != b"OggS" {
            reader.seek(start.saturating_add(1));
            scanned += 1;
            continue;
        }
        let rest = match reader.read_exact(23).await {
            Ok(bytes) => bytes,
            Err(SourceError::ShortRead { .. }) => return Ok(None),
            Err(err) => return Err(format!("ogg page header read failed: {err}")),
        };
        if rest[0] != 0 {
            reader.seek(start.saturating_add(1));
            scanned += 1;
            continue;
        }
        let nseg = rest[22] as usize;
        let segments = match reader.read_exact(nseg).await {
            Ok(bytes) => bytes,
            Err(SourceError::ShortRead { .. }) => return Ok(None),
            Err(err) => return Err(format!("ogg segment table read failed: {err}")),
        };
        let payload_len: usize = segments.iter().map(|&seg| seg as usize).sum();
        let payload = match reader.read_exact(payload_len).await {
            Ok(bytes) => bytes,
            Err(SourceError::ShortRead { .. }) => return Ok(None),
            Err(err) => return Err(format!("ogg payload read failed: {err}")),
        };
        let stored_crc = u32::from_le_bytes([rest[18], rest[19], rest[20], rest[21]]);
        let mut raw = Vec::with_capacity(27 + nseg + payload_len);
        raw.extend_from_slice(&capture);
        raw.extend_from_slice(&rest);
        raw.extend_from_slice(&segments);
        raw.extend_from_slice(&payload);
        let computed = ogg_crc_page_with_zeroed_crc(&raw);
        if computed != stored_crc {
            reader.seek(start.saturating_add(1));
            scanned += 1;
            continue;
        }
        let granule_raw = u64::from_le_bytes([
            rest[2], rest[3], rest[4], rest[5], rest[6], rest[7], rest[8], rest[9],
        ]);
        return Ok(Some(OggPage {
            offset: start,
            header_type: rest[1],
            granule: (granule_raw != u64::MAX).then_some(granule_raw),
            segments,
            payload,
        }));
    }
}

/// Reassemble complete packets from one page, carrying partial packets across
/// pages in `current`. Handles continuation pages after a seek (partial head
/// packet is discarded).
fn assemble_page_packets(
    page: &OggPage,
    current: &mut Vec<u8>,
    out: &mut Vec<Vec<u8>>,
) -> Result<(), String> {
    let mut seg_idx = 0usize;
    let mut payload_pos = 0usize;
    let segments = &page.segments;
    if (page.header_type & 0x01) != 0 {
        if current.is_empty() {
            // Joined mid-packet (e.g. after a seek): skip until packet boundary.
            while seg_idx < segments.len() {
                let len = segments[seg_idx] as usize;
                seg_idx += 1;
                payload_pos = payload_pos.saturating_add(len);
                if len < 255 {
                    break;
                }
            }
        } else {
            while seg_idx < segments.len() {
                let len = segments[seg_idx] as usize;
                seg_idx += 1;
                let end = payload_pos.saturating_add(len).min(page.payload.len());
                current.extend_from_slice(&page.payload[payload_pos.min(page.payload.len())..end]);
                payload_pos = end;
                if current.len() > MAX_OGG_PACKET_BYTES {
                    return Err("ogg packet exceeds bounded packet size".to_owned());
                }
                if len < 255 {
                    out.push(std::mem::take(current));
                    break;
                }
            }
        }
    } else if !current.is_empty() {
        current.clear();
    }
    while seg_idx < segments.len() {
        let len = segments[seg_idx] as usize;
        seg_idx += 1;
        let end = payload_pos.saturating_add(len).min(page.payload.len());
        current.extend_from_slice(&page.payload[payload_pos.min(page.payload.len())..end]);
        payload_pos = end;
        if current.len() > MAX_OGG_PACKET_BYTES {
            return Err("ogg packet exceeds bounded packet size".to_owned());
        }
        if len < 255 {
            out.push(std::mem::take(current));
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct QueuedAudio {
    data: Vec<u8>,
    pts_us: i64,
    duration_us: i64,
}

struct AudioTiming {
    kind: OggKind,
    pre_skip: u64,
    sample_rate: u32,
    pending: VecDeque<QueuedAudio>,
    next_pts_us: i64,
    next_samples: u64,
    last_granule: Option<u64>,
    seek_floor_us: i64,
}

impl AudioTiming {
    fn new(kind: OggKind, pre_skip: u64, sample_rate: u32, seek_floor_us: i64) -> Self {
        Self {
            kind,
            pre_skip,
            sample_rate: sample_rate.max(1),
            pending: VecDeque::new(),
            next_pts_us: 0,
            next_samples: 0,
            last_granule: None,
            seek_floor_us,
        }
    }

    fn ingest(&mut self, page_granule: Option<u64>, packets: Vec<Vec<u8>>) {
        if packets.is_empty() {
            return;
        }
        match self.kind {
            OggKind::Opus => {
                for data in packets {
                    let samples = opus_packet_samples(&data).unwrap_or(960);
                    let duration_us =
                        (samples.saturating_mul(1_000_000) / u64::from(OGG_OPUS_RATE)) as i64;
                    let pts_us = self.next_pts_us;
                    self.next_pts_us = self.next_pts_us.saturating_add(duration_us.max(1));
                    self.pending.push_back(QueuedAudio {
                        data,
                        pts_us,
                        duration_us: duration_us.max(1),
                    });
                }
            }
            OggKind::Vorbis => {
                let count = packets.len() as u64;
                let granule = page_granule;
                let delta = match granule {
                    Some(g) => g.saturating_sub(self.last_granule.unwrap_or(0)),
                    None => count.saturating_mul(1_024),
                };
                let per_packet = (delta / count).max(1);
                let rate = u64::from(self.sample_rate).max(1);
                for (offset, data) in packets.into_iter().enumerate() {
                    let sample_pos = self
                        .next_samples
                        .saturating_add((offset as u64).saturating_mul(per_packet));
                    let pts_us = (sample_pos.saturating_mul(1_000_000) / rate) as i64;
                    let duration_us = (per_packet.saturating_mul(1_000_000) / rate) as i64;
                    self.pending.push_back(QueuedAudio {
                        data,
                        pts_us,
                        duration_us: duration_us.max(1),
                    });
                }
                if let Some(g) = granule {
                    self.last_granule = Some(g);
                    if self.next_samples < g {
                        self.next_samples = g;
                    }
                } else {
                    self.next_samples = self
                        .next_samples
                        .saturating_add(per_packet.saturating_mul(count));
                }
            }
        }
    }

    fn pop(&mut self) -> Option<QueuedAudio> {
        while let Some(packet) = self.pending.pop_front() {
            if packet.pts_us.saturating_add(packet.duration_us) <= self.seek_floor_us {
                continue;
            }
            return Some(packet);
        }
        None
    }
}

/// Compute the frame count of an Opus packet from its TOC byte.
fn opus_packet_samples(packet: &[u8]) -> Option<u64> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let code = toc & 0x03;
    let frame_ms: f64 = match config {
        0..=11 => match config % 4 {
            0 => 10.0,
            1 => 20.0,
            2 => 40.0,
            _ => 60.0,
        },
        12..=15 => {
            if config <= 13 {
                10.0
            } else {
                20.0
            }
        }
        _ => match config % 4 {
            0 => 2.5,
            1 => 5.0,
            2 => 10.0,
            _ => 20.0,
        },
    };
    let frame_samples = (frame_ms * 48.0) as u64;
    let frames = match code {
        0 => 1,
        1 | 2 => 2,
        3 => packet
            .get(1)
            .map(|b| u64::from(b & 0x3F).clamp(1, 48))
            .unwrap_or(1),
        _ => 1,
    };
    Some(frame_samples * frames)
}

pub struct OggDemuxer {
    reader: StreamReader,
    source: Arc<MediaSource>,
    total_len: u64,
    track: DemuxTrack,
    timing: AudioTiming,
    current_packet: Vec<u8>,
    first_audio_offset: u64,
    duration_ms: i64,
}

impl OggDemuxer {
    pub async fn open(source: Arc<MediaSource>, duration_hint_ms: i64) -> Result<Self, String> {
        let mut reader = StreamReader::new(Arc::clone(&source), 0);
        let total_len = reader
            .total_len()
            .await
            .map_err(|err| format!("ogg length unavailable: {err}"))?;
        if total_len < 27 {
            return Err("ogg stream too short".to_owned());
        }
        let mut current_packet: Vec<u8> = Vec::new();
        let mut kind: Option<OggKind> = None;
        let mut headers: Vec<Vec<u8>> = Vec::new();
        let mut headers_needed = 0usize;
        let mut pre_skip = 0u64;
        let mut vorbis_rate = 0u32;
        let mut vorbis_channels = 0u16;
        let mut opus_channels = 0u16;
        let mut timing: Option<AudioTiming> = None;
        let mut first_audio_offset: Option<u64> = None;
        let mut first_audio_seen = false;

        while timing.is_none() {
            if reader.position() >= total_len {
                return Err("ogg headers ended before codec configuration".to_owned());
            }
            let Some(page) = read_page(&mut reader).await? else {
                return Err("ogg headers ended before codec configuration".to_owned());
            };
            let mut packets = Vec::new();
            assemble_page_packets(&page, &mut current_packet, &mut packets)?;
            let mut idx = 0usize;
            while idx < packets.len() && timing.is_none() {
                let packet = packets[idx].clone();
                idx += 1;
                if headers.is_empty() {
                    if packet.starts_with(b"OpusHead") {
                        let parsed = parse_opus_head(&packet)?;
                        kind = Some(OggKind::Opus);
                        pre_skip = parsed.pre_skip;
                        opus_channels = parsed.channels;
                        headers_needed = 2;
                        headers.push(packet);
                    } else if packet.starts_with(b"\x01vorbis") {
                        let (sr, ch) = parse_vorbis_ident(&packet)?;
                        kind = Some(OggKind::Vorbis);
                        vorbis_rate = sr;
                        vorbis_channels = ch;
                        headers_needed = 3;
                        headers.push(packet);
                    } else {
                        return Err("unsupported ogg codec (expected Opus or Vorbis)".to_owned());
                    }
                } else {
                    headers.push(packet);
                }
                if headers.len() >= headers_needed {
                    let parsed_kind = kind.unwrap_or(OggKind::Opus);
                    let rate = match parsed_kind {
                        OggKind::Opus => OGG_OPUS_RATE,
                        OggKind::Vorbis => vorbis_rate,
                    };
                    timing = Some(AudioTiming::new(parsed_kind, pre_skip, rate, 0));
                }
            }
            if let Some(audio_timing) = timing.as_mut() {
                if idx < packets.len() {
                    first_audio_offset = Some(page.offset);
                    first_audio_seen = true;
                    audio_timing.ingest(page.granule, packets[idx..].to_vec());
                } else if !first_audio_seen {
                    // Headers finished exactly at a page boundary; audio starts
                    // at the next page read position.
                    first_audio_offset = Some(reader.position());
                }
            } else if !packets.is_empty() {
                // Header packets were already pushed; any remaining packets on
                // the same page stay in `packets` only if headers completed
                // mid-page, handled above. Nothing to do here.
            }
        }
        let kind = kind.ok_or_else(|| "ogg codec not identified".to_owned())?;
        let timing = timing.ok_or_else(|| "ogg codec headers incomplete".to_owned())?;
        let track = match kind {
            OggKind::Opus => {
                let head = headers
                    .first()
                    .cloned()
                    .ok_or_else(|| "missing OpusHead".to_owned())?;
                let delay_ns =
                    (pre_skip.saturating_mul(1_000_000_000) / u64::from(OGG_OPUS_RATE)) as i64;
                let mut extra = Vec::new();
                extra.push(delay_ns.to_le_bytes().to_vec());
                extra.push(OPUS_SEEK_PREROLL_NS.to_le_bytes().to_vec());
                DemuxTrack {
                    track_number: 1,
                    kind: TrackKind::Audio,
                    codec_id: "opus".to_owned(),
                    language: None,
                    name: None,
                    width: None,
                    height: None,
                    sample_rate: Some(OGG_OPUS_RATE),
                    channels: Some(u32::from(opus_channels)),
                    codec_private: head,
                    extra_codec_config: extra,
                    is_default: true,
                }
            }
            OggKind::Vorbis => {
                let ident = headers
                    .first()
                    .cloned()
                    .ok_or_else(|| "missing Vorbis identification header".to_owned())?;
                let setup = headers
                    .get(2)
                    .cloned()
                    .ok_or_else(|| "missing Vorbis setup header".to_owned())?;
                // AOSP OggExtractor: csd-0 = ident, csd-1 = setup (comment skipped).
                DemuxTrack {
                    track_number: 1,
                    kind: TrackKind::Audio,
                    codec_id: "vorbis".to_owned(),
                    language: None,
                    name: None,
                    width: None,
                    height: None,
                    sample_rate: Some(vorbis_rate),
                    channels: Some(u32::from(vorbis_channels)),
                    codec_private: ident,
                    extra_codec_config: vec![setup],
                    is_default: true,
                }
            }
        };
        let offset = first_audio_offset.unwrap_or_else(|| reader.position());
        reader.seek(offset);
        let last_granule = probe_last_granule(&source, total_len).await;
        let computed_duration_ms = match (last_granule, kind) {
            (Some(granule), OggKind::Opus) => {
                let samples = granule.saturating_sub(pre_skip);
                (samples.saturating_mul(1_000) / u64::from(OGG_OPUS_RATE)) as i64
            }
            (Some(granule), OggKind::Vorbis) => {
                (granule.saturating_mul(1_000) / u64::from(vorbis_rate).max(1)) as i64
            }
            _ => 0,
        };
        let duration_ms = if computed_duration_ms > 0 {
            computed_duration_ms
        } else {
            duration_hint_ms.max(0)
        };
        Ok(Self {
            reader,
            source,
            total_len,
            track,
            timing,
            current_packet,
            first_audio_offset: offset,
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
        loop {
            if let Some(packet) = self.timing.pop() {
                return Ok(Some(DemuxPacket {
                    track_number: 1,
                    kind: TrackKind::Audio,
                    pts_us: packet.pts_us,
                    duration_us: packet.duration_us,
                    keyframe: true,
                    data: packet.data,
                }));
            }
            if self.reader.position() >= self.total_len {
                return Ok(None);
            }
            let Some(page) = read_page(&mut self.reader).await? else {
                return Ok(None);
            };
            let mut packets = Vec::new();
            let mut current = std::mem::take(&mut self.current_packet);
            assemble_page_packets(&page, &mut current, &mut packets)?;
            self.current_packet = current;
            self.timing.ingest(page.granule, packets);
        }
    }

    /// Seek to `target_ms` using a bounded binary search over page granules.
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_ms = target_ms.max(0);
        let target_us = target_ms.saturating_mul(1_000);
        let sample_rate = u64::from(self.track.sample_rate.unwrap_or(OGG_OPUS_RATE)).max(1);
        let target_samples = (target_ms as u64).saturating_mul(sample_rate) / 1_000;
        let target_granule = match self.timing.kind {
            OggKind::Opus => target_samples.saturating_add(self.timing.pre_skip),
            OggKind::Vorbis => target_samples,
        };
        if target_ms >= self.duration_ms && self.duration_ms > 0 {
            self.reader.seek(self.total_len);
            self.current_packet.clear();
            self.timing.pending.clear();
            self.timing.seek_floor_us = target_us;
            return Ok(());
        }
        let mut low = 0u64;
        let mut high = self.total_len;
        let mut best: Option<(u64, u64, u64)> = None;
        for _ in 0..32 {
            if low >= high {
                break;
            }
            let probe = low + (high - low) / 2;
            match find_page_info(&self.source, probe, self.total_len).await {
                Some((offset, length, granule)) => {
                    if granule == u64::MAX {
                        high = probe;
                        continue;
                    }
                    if granule <= target_granule {
                        best = Some((offset, length, granule));
                        low = offset.saturating_add(length).max(probe.saturating_add(1));
                    } else if offset <= probe {
                        high = probe;
                    } else {
                        high = offset;
                    }
                }
                None => high = probe,
            }
        }
        let (start_offset, page_start_granule) = match best {
            Some((offset, length, granule)) => (offset.saturating_add(length), granule),
            None => (self.first_audio_offset, 0),
        };
        self.reader.seek(start_offset.min(self.total_len));
        self.current_packet.clear();
        self.timing.pending.clear();
        self.timing.seek_floor_us = target_us;
        match self.timing.kind {
            OggKind::Opus => {
                let samples = page_start_granule.saturating_sub(self.timing.pre_skip);
                self.timing.next_pts_us =
                    (samples.saturating_mul(1_000_000) / u64::from(OGG_OPUS_RATE)) as i64;
            }
            OggKind::Vorbis => {
                self.timing.next_samples = page_start_granule;
                self.timing.last_granule = Some(page_start_granule);
            }
        }
        Ok(())
    }
}

struct OpusHead {
    channels: u16,
    pre_skip: u64,
}

fn parse_opus_head(packet: &[u8]) -> Result<OpusHead, String> {
    if packet.len() < 19 || &packet[..8] != b"OpusHead" {
        return Err("invalid OpusHead packet".to_owned());
    }
    let channels = u16::from(packet[9]);
    if channels == 0 || channels > 8 {
        return Err(format!("invalid Opus channel count: {channels}"));
    }
    let pre_skip = u64::from(u16::from_le_bytes([packet[10], packet[11]]));
    Ok(OpusHead { channels, pre_skip })
}

fn parse_vorbis_ident(packet: &[u8]) -> Result<(u32, u16), String> {
    if packet.len() < 30 || &packet[..7] != b"\x01vorbis" {
        return Err("invalid Vorbis identification header".to_owned());
    }
    let channels = u16::from(packet[11]);
    let sample_rate = u32::from_le_bytes([packet[12], packet[13], packet[14], packet[15]]);
    if channels == 0 || channels > 8 || sample_rate < 1_000 || sample_rate > 384_000 {
        return Err("invalid Vorbis identification parameters".to_owned());
    }
    Ok((sample_rate, channels))
}

async fn probe_last_granule(source: &Arc<MediaSource>, total_len: u64) -> Option<u64> {
    let len = total_len.min(OGG_TAIL_PROBE_BYTES) as usize;
    let start = total_len.saturating_sub(len as u64);
    let data = source.read_at(start, len).await.ok()?;
    if data.len() < 14 {
        return None;
    }
    for idx in (0..=data.len() - 14).rev() {
        if &data[idx..idx + 4] == b"OggS" && data[idx + 4] == 0 {
            let granule = u64::from_le_bytes([
                data[idx + 6],
                data[idx + 7],
                data[idx + 8],
                data[idx + 9],
                data[idx + 10],
                data[idx + 11],
                data[idx + 12],
                data[idx + 13],
            ]);
            if granule != u64::MAX {
                return Some(granule);
            }
        }
    }
    None
}

/// Find the first Ogg page starting at or after `probe`, returning
/// `(page_offset, page_length, granule)`.
async fn find_page_info(
    source: &Arc<MediaSource>,
    probe: u64,
    total_len: u64,
) -> Option<(u64, u64, u64)> {
    let window = 64 * 1024usize;
    let read_len = usize::try_from(total_len.saturating_sub(probe).min(window as u64)).ok()?;
    if read_len < 27 {
        return None;
    }
    let data = source.read_at(probe, read_len).await.ok()?;
    for idx in 0..=data.len().saturating_sub(27) {
        if &data[idx..idx + 4] == b"OggS" && data[idx + 4] == 0 {
            let nseg = data[idx + 26] as usize;
            if idx + 27 + nseg > data.len() {
                // Segment table crosses the window: re-read enough bytes.
                let need = 27 + nseg;
                let more = source
                    .read_at(probe + idx as u64, need.min(MAX_OGG_PACKET_BYTES))
                    .await
                    .ok()?;
                if more.len() < need {
                    continue;
                }
                let Some((length, granule)) = next_packet_bytes(&more) else {
                    continue;
                };
                return Some((probe + idx as u64, length as u64, granule));
            }
            let Some((length, granule)) = next_packet_bytes(&data[idx..]) else {
                continue;
            };
            return Some((probe + idx as u64, length as u64, granule));
        }
    }
    None
}

#[cfg(test)]
#[path = "demux_ogg_tests.rs"]
mod tests;
