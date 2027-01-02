//! Streaming Matroska / WebM demuxer.
//!
//! The header scan reads only bounded metadata bodies (`Info`, `Tracks`,
//! `Cues`, `SeekHead`) and locates the first `Cluster` by skipping top-level
//! element bodies by size, so multi-gigabyte files are never buffered. Cluster
//! children are parsed incrementally; laced `SimpleBlock` / `BlockGroup` payloads
//! are unpacked into one `AMediaCodec` packet per frame.
//!
//! Seeking uses the `Cues` index (from the header area or via the `SeekHead`
//! `Cues` position, which covers Cues-at-end files). When a file has neither,
//! the demuxer records cluster cues while streaming and falls back to a linear
//! restart (correct, but slower) for seeks beyond the recorded range.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::player::demux_mkv::{
    ID_BLOCK, ID_BLOCK_DURATION, ID_BLOCK_GROUP, ID_CLUSTER, ID_CLUSTER_TIMESTAMP, ID_CUES,
    ID_EBML, ID_INFO, ID_SEGMENT, ID_SIMPLE_BLOCK, ID_TRACKS, MkvCuePoint, parse_cues, parse_info,
    parse_tracks, read_ebml_size, read_uint,
};
use crate::player::ndk_media::codec_id_to_mime;
use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const MAX_BLOCK_BYTES: u64 = 16 * 1024 * 1024;
const MAX_INFO_BYTES: u64 = 1024 * 1024;
const MAX_TRACKS_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CUES_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SEEK_HEAD_BYTES: u64 = 1024 * 1024;
const MAX_METADATA_ELEMENTS: u32 = 256;
const ID_SEEK_HEAD: u32 = 0x114D_9B74;
const ID_SEEK: u32 = 0x4DBB;
const ID_SEEK_ID: u32 = 0x53AB;
const ID_SEEK_POSITION: u32 = 0x53AC;
const ID_REFERENCE_BLOCK: u32 = 0xFB;

#[derive(Debug, Clone, Copy)]
struct ElemHeader {
    id: u32,
    size: Option<u64>,
    start: u64,
}

async fn read_element_header(
    reader: &mut StreamReader,
    end: u64,
) -> Result<Option<ElemHeader>, String> {
    if reader.position() >= end {
        return Ok(None);
    }
    let start = reader.position();
    let first = match reader.read_u8().await {
        Ok(byte) => byte,
        Err(_) => return Ok(None),
    };
    let id_len = first.leading_zeros() as usize + 1;
    if id_len > 4 {
        return Err("invalid EBML element id".to_owned());
    }
    let mut id = u32::from(first);
    for _ in 1..id_len {
        let byte = reader
            .read_u8()
            .await
            .map_err(|err| format!("mkv element id read failed: {err}"))?;
        id = (id << 8) | u32::from(byte);
    }
    let size_first = reader
        .read_u8()
        .await
        .map_err(|err| format!("mkv element size read failed: {err}"))?;
    let size_len = size_first.leading_zeros() as usize + 1;
    if size_len > 8 {
        return Err("invalid EBML element size".to_owned());
    }
    let mask: u8 = if size_len == 8 {
        0
    } else {
        (1u8 << (8 - size_len)) - 1
    };
    let mut value = u64::from(size_first & mask);
    let mut all_ones = (size_first & mask) == mask;
    for _ in 1..size_len {
        let byte = reader
            .read_u8()
            .await
            .map_err(|err| format!("mkv element size read failed: {err}"))?;
        value = (value << 8) | u64::from(byte);
        if byte != 0xFF {
            all_ones = false;
        }
    }
    let size = if all_ones { None } else { Some(value) };
    Ok(Some(ElemHeader { id, size, start }))
}

async fn read_body_capped(
    reader: &mut StreamReader,
    size: u64,
    cap: u64,
    what: &str,
) -> Result<Vec<u8>, String> {
    if size > cap {
        return Err(format!("{what} too large ({size} bytes > {cap})"));
    }
    let len = usize::try_from(size).map_err(|_| format!("{what} length overflow"))?;
    reader
        .read_exact(len)
        .await
        .map_err(|err| format!("{what} read failed: {err}"))
}

fn parse_seek_head(body: &[u8]) -> Result<Vec<(u32, u64)>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < body.len() {
        let Some((entry_id, entry_len)) = crate::player::demux_mkv::read_ebml_id(&body[pos..]) else {
            break;
        };
        let Some((entry_size, size_len)) = read_ebml_size(&body[pos + entry_len..]) else {
            break;
        };
        let Some(entry_size) = entry_size else {
            break;
        };
        let body_start = pos + entry_len + size_len;
        let body_end = body_start.saturating_add(entry_size as usize).min(body.len());
        if entry_id == ID_SEEK {
            let mut id_opt: Option<u32> = None;
            let mut pos_opt: Option<u64> = None;
            let mut inner = body_start;
            while inner < body_end {
                let Some((cid, clen)) = crate::player::demux_mkv::read_ebml_id(&body[inner..])
                else {
                    break;
                };
                let Some((csize, csize_len)) = read_ebml_size(&body[inner + clen..]) else {
                    break;
                };
                let Some(csize) = csize else {
                    break;
                };
                let cstart = inner + clen + csize_len;
                let cend = cstart.saturating_add(csize as usize).min(body_end);
                let value = &body[cstart.min(body_end)..cend];
                if cid == ID_SEEK_ID {
                    let mut id = 0u32;
                    for &byte in value.iter().take(4) {
                        id = (id << 8) | u32::from(byte);
                    }
                    id_opt = Some(id);
                } else if cid == ID_SEEK_POSITION {
                    pos_opt = Some(read_uint(value));
                }
                inner = cend;
            }
            if let (Some(id), Some(position)) = (id_opt, pos_opt) {
                out.push((id, position));
            }
        }
        pos = body_end;
    }
    Ok(out)
}

fn split_laced_frames(data: &[u8], flags: u8) -> Result<Vec<Vec<u8>>, String> {
    let lacing = (flags >> 1) & 0x03;
    if lacing == 0 {
        return Ok(vec![data.to_vec()]);
    }
    let Some(&count_byte) = data.first() else {
        return Err("laced mkv block has no frame count".to_owned());
    };
    let count = usize::from(count_byte) + 1;
    if count < 2 || count > 256 {
        return Err(format!("invalid mkv lace frame count {count}"));
    }
    let mut pos = 1usize;
    let mut sizes: Vec<usize> = Vec::with_capacity(count);
    match lacing {
        1 => {
            // Xiph lacing: for every frame except the last, sum 255-terminated bytes.
            for _ in 0..count - 1 {
                let mut size = 0usize;
                loop {
                    let Some(&byte) = data.get(pos) else {
                        return Err("truncated Xiph lacing header".to_owned());
                    };
                    pos += 1;
                    size = size
                        .checked_add(usize::from(byte))
                        .ok_or_else(|| "Xiph lace size overflow".to_owned())?;
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        2 => {
            // Fixed lacing: remaining payload split into equal frames.
            let remaining = data.len().saturating_sub(1);
            if remaining % count != 0 {
                return Err("fixed lacing payload not divisible by frame count".to_owned());
            }
            let size = remaining / count;
            sizes = vec![size; count - 1];
            pos = 1;
        }
        _ => {
            // EBML lacing: first size unsigned VINT, following sizes signed VINT deltas.
            let Some((Some(first), used)) = read_ebml_size(&data[1..]) else {
                return Err("truncated EBML lacing header".to_owned());
            };
            pos = 1 + used;
            let mut prev = i64::try_from(first)
                .map_err(|_| "EBML lace size exceeds supported range".to_owned())?;
            sizes.push(usize::try_from(prev).map_err(|_| "negative EBML lace size".to_owned())?);
            for _ in 1..count - 1 {
                let Some((Some(raw), used)) = read_ebml_size(&data[pos..]) else {
                    return Err("truncated EBML lacing delta".to_owned());
                };
                pos += used;
                let bias = (1i64 << (7 * used - 1)) - 1;
                let delta = i64::try_from(raw)
                    .map_err(|_| "EBML lace delta overflow".to_owned())?
                    .saturating_sub(bias);
                prev = prev
                    .checked_add(delta)
                    .ok_or_else(|| "EBML lace size overflow".to_owned())?;
                if prev < 0 {
                    return Err("negative EBML lace frame size".to_owned());
                }
                sizes.push(usize::try_from(prev).map_err(|_| "EBML lace size overflow".to_owned())?);
            }
        }
    }
    let mut frames = Vec::with_capacity(count);
    for size in &sizes {
        let end = pos
            .checked_add(*size)
            .ok_or_else(|| "lace frame offset overflow".to_owned())?;
        if end > data.len() {
            return Err("laced frame extends past block payload".to_owned());
        }
        frames.push(data[pos..end].to_vec());
        pos = end;
    }
    frames.push(data[pos..].to_vec());
    Ok(frames)
}

fn parse_blocks_in_group(body: &[u8]) -> Result<(Option<&[u8]>, u64, bool), String> {
    let mut pos = 0usize;
    let mut block: Option<&[u8]> = None;
    let mut duration = 0u64;
    let mut has_reference = false;
    while pos < body.len() {
        let Some((id, id_len)) = crate::player::demux_mkv::read_ebml_id(&body[pos..]) else {
            break;
        };
        let Some((size_opt, size_len)) = read_ebml_size(&body[pos + id_len..]) else {
            break;
        };
        let Some(size) = size_opt else {
            return Err("unknown-size element inside BlockGroup".to_owned());
        };
        let start = pos + id_len + size_len;
        let end = start.saturating_add(size as usize).min(body.len());
        let value = &body[start.min(body.len())..end];
        match id {
            ID_BLOCK => block = Some(value),
            ID_BLOCK_DURATION => duration = read_uint(value),
            ID_REFERENCE_BLOCK => has_reference = true,
            _ => {}
        }
        pos = end;
    }
    Ok((block, duration, has_reference))
}

/// Streaming Matroska/WebM demuxer.
pub struct MkvStreamDemuxer {
    reader: StreamReader,
    segment_data_offset: u64,
    segment_end: u64,
    first_cluster_offset: u64,
    timestamp_scale_us: i64,
    tracks: Vec<DemuxTrack>,
    cues: Vec<MkvCuePoint>,
    record_cues: bool,
    audio_track: Option<u32>,
    video_track: Option<u32>,
    audio_only: bool,
    duration_ms: i64,
    // Cluster streaming state.
    in_cluster: bool,
    cluster_end: Option<u64>,
    cluster_offset: u64,
    cluster_timestamp_ticks: i64,
    cluster_cue_recorded: bool,
    queued: VecDeque<DemuxPacket>,
    seek_floor_us: i64,
}

impl MkvStreamDemuxer {
    pub async fn open(
        source: Arc<MediaSource>,
        audio_only: bool,
        duration_hint_ms: i64,
    ) -> Result<Self, String> {
        let mut reader = StreamReader::new(Arc::clone(&source), 0);
        let total_len = reader
            .total_len()
            .await
            .map_err(|err| format!("mkv length unavailable: {err}"))?;
        let ebml = read_element_header(&mut reader, total_len)
            .await?
            .ok_or_else(|| "mkv stream too short".to_owned())?;
        if ebml.id != ID_EBML {
            return Err("not an EBML/Matroska stream".to_owned());
        }
        let Some(ebml_size) = ebml.size else {
            return Err("EBML header has unknown size".to_owned());
        };
        reader.skip(ebml_size);
        let segment = read_element_header(&mut reader, total_len)
            .await?
            .ok_or_else(|| "mkv stream has no Segment".to_owned())?;
        if segment.id != ID_SEGMENT {
            return Err("mkv stream has no Segment element".to_owned());
        }
        let segment_data_offset = reader.position();
        let segment_end = segment
            .size
            .map(|size| segment_data_offset.saturating_add(size))
            .unwrap_or(total_len)
            .min(total_len);
        if segment_end <= segment_data_offset {
            return Err("mkv Segment is empty".to_owned());
        }

        let mut scale_ns = 1_000_000u64;
        let mut duration_ticks: Option<f64> = None;
        let mut tracks: Vec<DemuxTrack> = Vec::new();
        let mut cues_body: Option<Vec<u8>> = None;
        let mut seek_positions: Vec<(u32, u64)> = Vec::new();
        let mut first_cluster: Option<u64> = None;
        let mut metadata_elements = 0u32;
        loop {
            if reader.position() >= segment_end {
                break;
            }
            let elem_start = reader.position();
            let Some(header) = read_element_header(&mut reader, segment_end).await? else {
                break;
            };
            match header.id {
                ID_CLUSTER => {
                    first_cluster = Some(elem_start);
                    reader.seek(elem_start);
                    break;
                }
                ID_INFO | ID_TRACKS | ID_CUES | ID_SEEK_HEAD => {
                    let Some(size) = header.size else {
                        return Err("unknown-size metadata element in mkv Segment".to_owned());
                    };
                    let (cap, what) = match header.id {
                        ID_INFO => (MAX_INFO_BYTES, "mkv Info"),
                        ID_TRACKS => (MAX_TRACKS_BYTES, "mkv Tracks"),
                        ID_CUES => (MAX_CUES_BYTES, "mkv Cues"),
                        _ => (MAX_SEEK_HEAD_BYTES, "mkv SeekHead"),
                    };
                    let body = read_body_capped(&mut reader, size, cap, what).await?;
                    match header.id {
                        ID_INFO => parse_info(&body, &mut scale_ns, &mut duration_ticks),
                        ID_TRACKS => parse_tracks(&body, &mut tracks),
                        ID_CUES => cues_body = Some(body),
                        ID_SEEK_HEAD => {
                            seek_positions.extend(parse_seek_head(&body)?);
                        }
                        _ => {}
                    }
                }
                _ => {
                    let Some(size) = header.size else {
                        return Err("unknown-size top-level mkv element before Cluster".to_owned());
                    };
                    reader.skip(size);
                }
            }
            metadata_elements += 1;
            if metadata_elements > MAX_METADATA_ELEMENTS {
                return Err("mkv metadata scan exceeded element budget".to_owned());
            }
        }

        let mut cues: Vec<MkvCuePoint> = Vec::new();
        if let Some(body) = cues_body.as_deref() {
            parse_cues(body, scale_ns, &mut cues);
        } else if let Some((_, position)) = seek_positions.iter().find(|(id, _)| *id == ID_CUES) {
            // Cues at end of file: jump there using the SeekHead position.
            let cues_offset = segment_data_offset.saturating_add(*position);
            if cues_offset < segment_end {
                reader.seek(cues_offset);
                if let Some(header) = read_element_header(&mut reader, segment_end).await?
                    && header.id == ID_CUES
                    && let Some(size) = header.size
                    && size <= MAX_CUES_BYTES
                {
                    let body = read_body_capped(&mut reader, size, MAX_CUES_BYTES, "mkv Cues").await?;
                    parse_cues(&body, scale_ns, &mut cues);
                }
            }
        }
        cues.sort_by_key(|cue| cue.pts_us);
        cues.dedup_by_key(|cue| cue.pts_us);

        if tracks.is_empty() {
            return Err("mkv Segment has no Tracks".to_owned());
        }
        let mut video_track = None;
        if !audio_only {
            for track in &tracks {
                if track.kind == TrackKind::Video
                    && codec_id_to_mime(&track.codec_id).is_some()
                {
                    video_track = Some(track.track_number);
                    break;
                }
            }
        }
        let mut audio_track = tracks
            .iter()
            .find(|track| track.kind == TrackKind::Audio && track.is_default)
            .or_else(|| tracks.iter().find(|track| track.kind == TrackKind::Audio))
            .map(|track| track.track_number);
        if audio_track.is_none() && video_track.is_none() {
            // Audio-only item whose audio track has a mapped codec.
            audio_track = tracks
                .iter()
                .find(|track| track.kind == TrackKind::Audio && codec_id_to_mime(&track.codec_id).is_some())
                .map(|track| track.track_number);
        }
        if audio_track.is_none() && video_track.is_none() {
            return Err("mkv has no supported audio/video tracks".to_owned());
        }
        let duration_ms = duration_ticks
            .map(|ticks| ((ticks * scale_ns as f64) / 1_000_000.0).round() as i64)
            .filter(|value| *value > 0)
            .unwrap_or(duration_hint_ms.max(0));
        let timestamp_scale_us = i64::try_from((scale_ns / 1_000).max(1)).unwrap_or(1);
        let first_cluster_offset = first_cluster.unwrap_or(segment_end);
        reader.seek(first_cluster_offset);
        let record_cues = cues.is_empty();
        Ok(Self {
            reader,
            segment_data_offset,
            segment_end,
            first_cluster_offset,
            timestamp_scale_us,
            tracks,
            cues,
            record_cues,
            audio_track,
            video_track,
            audio_only: video_track.is_none(),
            duration_ms,
            in_cluster: false,
            cluster_end: None,
            cluster_offset: 0,
            cluster_timestamp_ticks: 0,
            cluster_cue_recorded: false,
            queued: VecDeque::new(),
            seek_floor_us: 0,
        })
    }

    #[must_use]
    pub fn tracks(&self) -> &[DemuxTrack] {
        &self.tracks
    }

    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        self.duration_ms
    }

    #[must_use]
    pub fn is_audio_only(&self) -> bool {
        self.audio_only
    }

    #[must_use]
    pub fn selected_audio_track(&self) -> Option<u32> {
        self.audio_track
    }

    #[must_use]
    pub fn video_track(&self) -> Option<u32> {
        self.video_track
    }

    /// Switch the active audio track (before playback starts) and rewind.
    pub fn select_audio(&mut self, track_number: u32) -> bool {
        if !self
            .tracks
            .iter()
            .any(|track| track.track_number == track_number && track.kind == TrackKind::Audio)
        {
            return false;
        }
        self.audio_track = Some(track_number);
        self.reset_to(self.first_cluster_offset);
        self.seek_floor_us = 0;
        true
    }

    fn is_track_enabled(&self, track_number: u32) -> bool {
        self.audio_track == Some(track_number) || self.video_track == Some(track_number)
    }

    fn reset_to(&mut self, offset: u64) {
        self.reader.seek(offset);
        self.in_cluster = false;
        self.cluster_end = None;
        self.cluster_offset = 0;
        self.cluster_timestamp_ticks = 0;
        self.cluster_cue_recorded = false;
        self.queued.clear();
    }

    fn parse_block(
        &self,
        block: &[u8],
        keyframe_override: Option<bool>,
        duration_ticks: u64,
    ) -> Result<Vec<DemuxPacket>, String> {
        let Some((Some(track_raw), used)) = read_ebml_size(block) else {
            return Err("invalid mkv block track number".to_owned());
        };
        let track_number = u32::try_from(track_raw)
            .map_err(|_| "mkv block track number out of range".to_owned())?;
        if block.len() < used + 3 {
            return Err("truncated mkv block header".to_owned());
        }
        let rel_ticks = i16::from_be_bytes([block[used], block[used + 1]]);
        let flags = block[used + 2];
        if !self.is_track_enabled(track_number) {
            return Ok(Vec::new());
        }
        let Some(track) = self
            .tracks
            .iter()
            .find(|track| track.track_number == track_number)
        else {
            return Ok(Vec::new());
        };
        let kind = track.kind;
        let payload = &block[used + 3..];
        let frames = split_laced_frames(payload, flags)?;
        let count = frames.len().max(1) as i64;
        let pts_ticks = self
            .cluster_timestamp_ticks
            .saturating_add(i64::from(rel_ticks));
        let pts_us = pts_ticks.saturating_mul(self.timestamp_scale_us);
        let duration_us = if duration_ticks > 0 {
            let total = (duration_ticks as i64).saturating_mul(self.timestamp_scale_us);
            total / count
        } else {
            0
        };
        let keyframe = keyframe_override.unwrap_or(flags & 0x80 != 0);
        Ok(frames
            .into_iter()
            .map(|data| DemuxPacket {
                track_number,
                kind,
                pts_us,
                duration_us,
                keyframe,
                data,
            })
            .collect())
    }

    async fn ingest_simple_block(&mut self, size: u64) -> Result<(), String> {
        let body = read_body_capped(&mut self.reader, size, MAX_BLOCK_BYTES, "mkv SimpleBlock").await?;
        let packets = self.parse_block(&body, None, 0)?;
        self.queue_packets(packets);
        Ok(())
    }

    async fn ingest_block_group(&mut self, size: u64) -> Result<(), String> {
        let body = read_body_capped(
            &mut self.reader,
            size,
            MAX_BLOCK_BYTES.saturating_add(1024),
            "mkv BlockGroup",
        )
        .await?;
        let (block, duration, has_reference) = parse_blocks_in_group(&body)?;
        if let Some(block) = block {
            let packets = self.parse_block(block, Some(!has_reference), duration)?;
            self.queue_packets(packets);
        }
        Ok(())
    }

    fn queue_packets(&mut self, packets: Vec<DemuxPacket>) {
        if packets.is_empty() {
            return;
        }
        if self.record_cues && !self.cluster_cue_recorded {
            let pts_us = packets
                .iter()
                .map(|packet| packet.pts_us)
                .min()
                .unwrap_or(0);
            let cluster_offset = self.cluster_offset.saturating_sub(self.segment_data_offset);
            self.cues.push(MkvCuePoint {
                pts_us,
                cluster_offset,
            });
            self.cluster_cue_recorded = true;
        }
        self.queued.extend(packets);
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        loop {
            if let Some(packet) = self.queued.pop_front() {
                if packet.kind == TrackKind::Audio
                    && packet.pts_us < self.seek_floor_us
                    && packet.pts_us.saturating_add(packet.duration_us) <= self.seek_floor_us
                {
                    continue;
                }
                return Ok(Some(packet));
            }
            if !self.in_cluster {
                let pos = self.reader.position();
                if pos >= self.segment_end {
                    return Ok(None);
                }
                let Some(header) = read_element_header(&mut self.reader, self.segment_end).await?
                else {
                    return Ok(None);
                };
                if header.id == ID_CLUSTER {
                    self.in_cluster = true;
                    self.cluster_offset = header.start;
                    self.cluster_end = header
                        .size
                        .map(|size| self.reader.position().saturating_add(size).min(self.segment_end));
                    self.cluster_timestamp_ticks = 0;
                    self.cluster_cue_recorded = false;
                    continue;
                }
                let Some(size) = header.size else {
                    return Err("unknown-size top-level mkv element".to_owned());
                };
                self.reader.skip(size);
                continue;
            }
            let cluster_end = self.cluster_end.unwrap_or(self.segment_end);
            if self.reader.position() >= cluster_end {
                self.in_cluster = false;
                continue;
            }
            let Some(header) = read_element_header(&mut self.reader, cluster_end).await? else {
                self.in_cluster = false;
                continue;
            };
            match header.id {
                ID_CLUSTER => {
                    self.reader.seek(header.start);
                    self.in_cluster = false;
                }
                ID_CLUSTER_TIMESTAMP => {
                    let Some(size) = header.size else {
                        return Err("unknown-size Cluster Timestamp".to_owned());
                    };
                    let body = read_body_capped(&mut self.reader, size, 8, "mkv Cluster Timestamp").await?;
                    self.cluster_timestamp_ticks = i64::try_from(read_uint(&body)).unwrap_or(i64::MAX);
                }
                ID_SIMPLE_BLOCK => {
                    let Some(size) = header.size else {
                        return Err("unknown-size SimpleBlock".to_owned());
                    };
                    self.ingest_simple_block(size).await?;
                }
                ID_BLOCK_GROUP => {
                    let Some(size) = header.size else {
                        return Err("unknown-size BlockGroup".to_owned());
                    };
                    self.ingest_block_group(size).await?;
                }
                _ => {
                    let Some(size) = header.size else {
                        self.in_cluster = false;
                        continue;
                    };
                    self.reader.skip(size);
                }
            }
        }
    }

    /// Seek to `target_ms` using the Cues index (or recorded cluster cues).
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_ms = target_ms.max(0);
        let target_us = target_ms.saturating_mul(1_000);
        if self.duration_ms > 0 && target_ms >= self.duration_ms {
            self.reset_to(self.segment_end);
            self.seek_floor_us = target_us;
            return Ok(());
        }
        self.seek_floor_us = target_us;
        let cue = self
            .cues
            .iter()
            .rev()
            .find(|cue| cue.pts_us <= target_us)
            .copied();
        let offset = match cue {
            Some(cue) => self
                .segment_data_offset
                .saturating_add(cue.cluster_offset)
                .min(self.segment_end),
            None => self.first_cluster_offset,
        };
        self.reset_to(offset);
        Ok(())
    }
}

#[cfg(test)]
#[path = "mkv_stream_tests.rs"]
mod tests;
