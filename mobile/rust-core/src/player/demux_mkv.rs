//! Pure-Rust incremental EBML / Matroska (`MKV` / `WebM`) demuxer.
//!
//! Parses `Segment`, `Info` (`TimestampScale` / `Duration`), `Tracks`
//! (video/audio/subtitle codec IDs, `CodecPrivate`, dimensions, sample rate,
//! channels, languages), `Cues` (keyframe seek table), and `Cluster`
//! `SimpleBlock` / `BlockGroup` access units without any C library dependency.

use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

pub(crate) const ID_EBML: u32 = 0x1A45_DFA3;
pub(crate) const ID_SEGMENT: u32 = 0x1853_8067;
pub(crate) const ID_INFO: u32 = 0x1549_A966;
const ID_TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const ID_DURATION: u32 = 0x4489;
pub(crate) const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACK_ENTRY: u32 = 0xAE;
const ID_TRACK_NUMBER: u32 = 0xD7;
const ID_TRACK_TYPE: u32 = 0x83;
const ID_FLAG_DEFAULT: u32 = 0x88;
const ID_NAME: u32 = 0x536E;
const ID_LANGUAGE: u32 = 0x0022_B59C;
const ID_CODEC_ID: u32 = 0x86;
const ID_CODEC_PRIVATE: u32 = 0x63A2;
const ID_VIDEO: u32 = 0xE0;
const ID_PIXEL_WIDTH: u32 = 0xB0;
const ID_PIXEL_HEIGHT: u32 = 0xBA;
const ID_AUDIO: u32 = 0xE1;
const ID_SAMPLING_FREQ: u32 = 0xB5;
const ID_CHANNELS: u32 = 0x9F;
pub(crate) const ID_CUES: u32 = 0x1C53_BB6B;
pub(crate) const ID_CUE_POINT: u32 = 0xBB;
const ID_CUE_TIME: u32 = 0xB3;
const ID_CUE_TRACK_POSITIONS: u32 = 0xB7;
const ID_CUE_CLUSTER_POSITION: u32 = 0xF1;
pub(crate) const ID_CLUSTER: u32 = 0x1F43_B675;
pub(crate) const ID_CLUSTER_TIMESTAMP: u32 = 0xE7;
pub(crate) const ID_SIMPLE_BLOCK: u32 = 0xA3;
pub(crate) const ID_BLOCK_GROUP: u32 = 0xA0;
pub(crate) const ID_BLOCK: u32 = 0xA1;
pub(crate) const ID_BLOCK_DURATION: u32 = 0x9B;

/// One keyframe seek entry from the MKV `Cues` element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MkvCuePoint {
    pub pts_us: i64,
    pub cluster_offset: u64,
}

/// Parsed MKV header + cue index + demuxed packets.
#[derive(Debug, Clone)]
pub struct MkvHeader {
    pub timestamp_scale_ns: u64,
    pub duration_ms: i64,
    pub segment_data_offset: u64,
    pub tracks: Vec<DemuxTrack>,
    pub cues: Vec<MkvCuePoint>,
}

/// Read an EBML element ID (preserving the leading length-marker bit).
pub(crate) fn read_ebml_id(buf: &[u8]) -> Option<(u32, usize)> {
    let first = *buf.first()?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 4 || buf.len() < len {
        return None;
    }
    let mut val = 0u32;
    for &b in &buf[..len] {
        val = (val << 8) | u32::from(b);
    }
    Some((val, len))
}

/// Read an EBML VINT data size (masking off the leading marker bit).
/// Returns `None` for unknown/unbounded size (`all 1s`) when `allow_unknown` is false.
pub(crate) fn read_ebml_size(buf: &[u8]) -> Option<(Option<u64>, usize)> {
    let first = *buf.first()?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || buf.len() < len {
        return None;
    }
    let mask = if len == 8 {
        0u8
    } else {
        (1u8 << (8 - len)) - 1
    };
    let mut val = u64::from(first & mask);
    let mut all_ones = (first & mask) == mask;
    for &b in &buf[1..len] {
        val = (val << 8) | u64::from(b);
        if b != 0xFF {
            all_ones = false;
        }
    }
    let size = if all_ones { None } else { Some(val) };
    Some((size, len))
}

pub(crate) fn read_uint(buf: &[u8]) -> u64 {
    let mut v = 0u64;
    for &b in buf.iter().take(8) {
        v = (v << 8) | u64::from(b);
    }
    v
}

pub(crate) fn read_float(buf: &[u8]) -> Option<f64> {
    match buf.len() {
        4 => Some(f64::from(f32::from_be_bytes([
            buf[0], buf[1], buf[2], buf[3],
        ]))),
        8 => Some(f64::from_be_bytes([
            buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7],
        ])),
        _ => None,
    }
}

/// Parse MKV container headers (`Info`, `Tracks`, `Cues`) from the prefix buffer.
pub fn parse_mkv_header(data: &[u8]) -> Option<MkvHeader> {
    let mut pos = 0usize;
    let (id, id_len) = read_ebml_id(&data[pos..])?;
    if id != ID_EBML {
        return None;
    }
    pos += id_len;
    let (ebml_size, sz_len) = read_ebml_size(&data[pos..])?;
    pos += sz_len + usize::try_from(ebml_size?).ok()?;

    if pos >= data.len() {
        return None;
    }
    let (seg_id, seg_id_len) = read_ebml_id(&data[pos..])?;
    if seg_id != ID_SEGMENT {
        return None;
    }
    pos += seg_id_len;
    let (_seg_size, seg_sz_len) = read_ebml_size(&data[pos..])?;
    pos += seg_sz_len;
    let segment_data_offset = pos as u64;

    let mut timestamp_scale_ns = 1_000_000u64;
    let mut duration_ticks: Option<f64> = None;
    let mut tracks = Vec::new();
    let mut cues = Vec::new();

    while pos < data.len() {
        let Some((el_id, el_id_len)) = read_ebml_id(&data[pos..]) else {
            break;
        };
        pos += el_id_len;
        let Some((el_size, el_sz_len)) = read_ebml_size(&data[pos..]) else {
            break;
        };
        pos += el_sz_len;
        if el_id == ID_CLUSTER {
            break;
        }
        let Some(size) = el_size.and_then(|s| usize::try_from(s).ok()) else {
            break;
        };
        let end = pos.saturating_add(size).min(data.len());
        let body = &data[pos..end];
        match el_id {
            ID_INFO => parse_info(body, &mut timestamp_scale_ns, &mut duration_ticks),
            ID_TRACKS => parse_tracks(body, &mut tracks),
            ID_CUES => parse_cues(body, timestamp_scale_ns, &mut cues),
            _ => {}
        }
        pos = end;
    }

    let duration_ms = duration_ticks
        .map(|ticks| ((ticks * (timestamp_scale_ns as f64)) / 1_000_000.0).round() as i64)
        .unwrap_or(0)
        .max(0);

    Some(MkvHeader {
        timestamp_scale_ns,
        duration_ms,
        segment_data_offset,
        tracks,
        cues,
    })
}

pub(crate) fn parse_info(buf: &[u8], scale_ns: &mut u64, duration_ticks: &mut Option<f64>) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        let val = &buf[pos..end];
        match id {
            ID_TIMESTAMP_SCALE => {
                let s = read_uint(val);
                if s > 0 {
                    *scale_ns = s;
                }
            }
            ID_DURATION => *duration_ticks = read_float(val),
            _ => {}
        }
        pos = end;
    }
}

pub(crate) fn parse_tracks(buf: &[u8], out: &mut Vec<DemuxTrack>) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        if id == ID_TRACK_ENTRY
            && let Some(track) = parse_track_entry(&buf[pos..end])
        {
            out.push(track);
        }
        pos = end;
    }
}

fn parse_track_entry(buf: &[u8]) -> Option<DemuxTrack> {
    let mut pos = 0;
    let mut number = 0u32;
    let mut kind: Option<TrackKind> = None;
    let mut codec_id = String::new();
    let mut language: Option<String> = None;
    let mut name: Option<String> = None;
    let mut width: Option<u32> = None;
    let mut height: Option<u32> = None;
    let mut sample_rate: Option<u32> = None;
    let mut channels: Option<u32> = None;
    let mut codec_private = Vec::new();
    let mut is_default = true;

    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        let val = &buf[pos..end];
        match id {
            ID_TRACK_NUMBER => number = u32::try_from(read_uint(val)).unwrap_or(0),
            ID_TRACK_TYPE => {
                kind = match read_uint(val) {
                    1 => Some(TrackKind::Video),
                    2 => Some(TrackKind::Audio),
                    17 => Some(TrackKind::Subtitle),
                    _ => None,
                };
            }
            ID_FLAG_DEFAULT => is_default = read_uint(val) != 0,
            ID_CODEC_ID => {
                codec_id = String::from_utf8_lossy(val)
                    .trim_end_matches('\0')
                    .to_owned()
            }
            ID_LANGUAGE => {
                let s = String::from_utf8_lossy(val)
                    .trim_end_matches('\0')
                    .to_owned();
                if !s.is_empty() {
                    language = Some(s);
                }
            }
            ID_NAME => {
                let s = String::from_utf8_lossy(val)
                    .trim_end_matches('\0')
                    .to_owned();
                if !s.is_empty() {
                    name = Some(s);
                }
            }
            ID_CODEC_PRIVATE => codec_private = val.to_vec(),
            ID_VIDEO => parse_video_meta(val, &mut width, &mut height),
            ID_AUDIO => parse_audio_meta(val, &mut sample_rate, &mut channels),
            _ => {}
        }
        pos = end;
    }

    Some(DemuxTrack {
        track_number: number,
        kind: kind?,
        codec_id,
        language,
        name,
        width,
        height,
        sample_rate,
        channels,
        codec_private,
        extra_codec_config: Vec::new(),
        is_default,
    })
}

fn parse_video_meta(buf: &[u8], width: &mut Option<u32>, height: &mut Option<u32>) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        let val = &buf[pos..end];
        match id {
            ID_PIXEL_WIDTH => *width = u32::try_from(read_uint(val)).ok(),
            ID_PIXEL_HEIGHT => *height = u32::try_from(read_uint(val)).ok(),
            _ => {}
        }
        pos = end;
    }
}

fn parse_audio_meta(buf: &[u8], sample_rate: &mut Option<u32>, channels: &mut Option<u32>) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        let val = &buf[pos..end];
        match id {
            ID_SAMPLING_FREQ => {
                if let Some(hz) = read_float(val)
                    && hz > 0.0
                {
                    *sample_rate = Some(hz.round() as u32);
                }
            }
            ID_CHANNELS => *channels = u32::try_from(read_uint(val)).ok(),
            _ => {}
        }
        pos = end;
    }
}

pub(crate) fn parse_cues(buf: &[u8], scale_ns: u64, out: &mut Vec<MkvCuePoint>) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        if id == ID_CUE_POINT {
            parse_cue_point(&buf[pos..end], scale_ns, out);
        }
        pos = end;
    }
}

fn parse_cue_point(buf: &[u8], scale_ns: u64, out: &mut Vec<MkvCuePoint>) {
    let mut pos = 0;
    let mut cue_time: Option<u64> = None;
    let mut cluster_pos: Option<u64> = None;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        let val = &buf[pos..end];
        match id {
            ID_CUE_TIME => cue_time = Some(read_uint(val)),
            ID_CUE_TRACK_POSITIONS => {
                let mut inner = 0;
                while inner < val.len() {
                    let Some((tid, tid_len)) = read_ebml_id(&val[inner..]) else {
                        break;
                    };
                    inner += tid_len;
                    let Some((Some(tsz), tsz_len)) = read_ebml_size(&val[inner..]) else {
                        break;
                    };
                    inner += tsz_len;
                    let tend = inner.saturating_add(tsz as usize).min(val.len());
                    if tid == ID_CUE_CLUSTER_POSITION {
                        cluster_pos = Some(read_uint(&val[inner..tend]));
                    }
                    inner = tend;
                }
            }
            _ => {}
        }
        pos = end;
    }
    if let (Some(t), Some(offset)) = (cue_time, cluster_pos) {
        let pts_us = ((u128::from(t) * u128::from(scale_ns)) / 1_000) as i64;
        out.push(MkvCuePoint {
            pts_us,
            cluster_offset: offset,
        });
    }
}

/// Extract packets from one or more MKV `Cluster` elements in `data`.
pub fn demux_mkv_clusters(data: &[u8], header: &MkvHeader) -> Vec<DemuxPacket> {
    let mut packets = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let Some((id, id_len)) = read_ebml_id(&data[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((sz_opt, sz_len)) = read_ebml_size(&data[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = match sz_opt.and_then(|s| usize::try_from(s).ok()) {
            Some(sz) => pos.saturating_add(sz).min(data.len()),
            None => data.len(),
        };
        if id == ID_CLUSTER {
            parse_cluster_body(&data[pos..end], header, &mut packets);
        }
        pos = end;
    }
    packets
}

fn parse_cluster_body(buf: &[u8], header: &MkvHeader, out: &mut Vec<DemuxPacket>) {
    let mut pos = 0;
    let mut cluster_ts_ticks: i64 = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        let val = &buf[pos..end];
        match id {
            ID_CLUSTER_TIMESTAMP => cluster_ts_ticks = read_uint(val) as i64,
            ID_SIMPLE_BLOCK => {
                if let Some(pkt) = parse_block(val, cluster_ts_ticks, 0, header) {
                    out.push(pkt);
                }
            }
            ID_BLOCK_GROUP => parse_block_group(val, cluster_ts_ticks, header, out),
            _ => {}
        }
        pos = end;
    }
}

fn parse_block_group(
    buf: &[u8],
    cluster_ts_ticks: i64,
    header: &MkvHeader,
    out: &mut Vec<DemuxPacket>,
) {
    let mut pos = 0;
    let mut block_slice: Option<&[u8]> = None;
    let mut duration_ticks: u64 = 0;
    while pos < buf.len() {
        let Some((id, id_len)) = read_ebml_id(&buf[pos..]) else {
            break;
        };
        pos += id_len;
        let Some((Some(sz), sz_len)) = read_ebml_size(&buf[pos..]) else {
            break;
        };
        pos += sz_len;
        let end = pos.saturating_add(sz as usize).min(buf.len());
        match id {
            ID_BLOCK => block_slice = Some(&buf[pos..end]),
            ID_BLOCK_DURATION => duration_ticks = read_uint(&buf[pos..end]),
            _ => {}
        }
        pos = end;
    }
    if let Some(raw) = block_slice
        && let Some(pkt) = parse_block(raw, cluster_ts_ticks, duration_ticks, header)
    {
        out.push(pkt);
    }
}

fn parse_block(
    buf: &[u8],
    cluster_ts_ticks: i64,
    duration_ticks: u64,
    header: &MkvHeader,
) -> Option<DemuxPacket> {
    let (Some(track_u64), track_len) = read_ebml_size(buf)? else {
        return None;
    };
    if buf.len() < track_len + 3 {
        return None;
    }
    let rel_ts = i16::from_be_bytes([buf[track_len], buf[track_len + 1]]);
    let flags = buf[track_len + 2];
    let keyframe = (flags & 0x80) != 0;
    let track_number = u32::try_from(track_u64).ok()?;
    let kind = header
        .tracks
        .iter()
        .find(|t| t.track_number == track_number)
        .map(|t| t.kind)?;
    let abs_ticks = cluster_ts_ticks.saturating_add(i64::from(rel_ts));
    let scale_us = (header.timestamp_scale_ns / 1_000).max(1) as i64;
    let pts_us = abs_ticks.saturating_mul(scale_us);
    let duration_us = (duration_ticks as i64).saturating_mul(scale_us);
    Some(DemuxPacket {
        track_number,
        kind,
        pts_us,
        duration_us,
        keyframe,
        data: buf[track_len + 3..].to_vec(),
    })
}

/// Find the byte offset of the last keyframe cluster at or before `target_us`.
#[must_use]
pub fn seek_cue_offset(header: &MkvHeader, target_us: i64) -> Option<u64> {
    header
        .cues
        .iter()
        .rev()
        .find(|cue| cue.pts_us <= target_us)
        .map(|cue| {
            header
                .segment_data_offset
                .saturating_add(cue.cluster_offset)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ebml_vint(len: usize) -> Vec<u8> {
        vec![(0x80 | (len as u8))]
    }

    fn elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(id);
        out.extend_from_slice(&ebml_vint(body.len()));
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn parses_synthetic_mkv_header_and_cluster_packets() {
        let ebml = elem(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        let info = elem(
            &[0x15, 0x49, 0xA9, 0x66],
            &[
                elem(&[0x2A, 0xD7, 0xB1], &[0x0F, 0x42, 0x40]),
                elem(&[0x44, 0x89], &10_000.0_f64.to_be_bytes()),
            ]
            .concat(),
        );
        let track_entry = elem(
            &[0xAE],
            &[
                elem(&[0xD7], &[1]),
                elem(&[0x83], &[1]),
                elem(&[0x86], b"V_MPEG4/ISO/AVC"),
                elem(
                    &[0xE0],
                    &[
                        elem(&[0xB0], &1920u16.to_be_bytes()),
                        elem(&[0xBA], &1080u16.to_be_bytes()),
                    ]
                    .concat(),
                ),
            ]
            .concat(),
        );
        let tracks = elem(&[0x16, 0x54, 0xAE, 0x6B], &track_entry);
        let simple_block = elem(&[0xA3], &[0x81, 0x00, 0x2A, 0x80, 0xDE, 0xAD, 0xBE, 0xEF]);
        let cluster = elem(
            &[0x1F, 0x43, 0xB6, 0x75],
            &[elem(&[0xE7], &1000u16.to_be_bytes()), simple_block].concat(),
        );
        let segment = elem(
            &[0x18, 0x53, 0x80, 0x67],
            &[info, tracks, cluster.clone()].concat(),
        );
        let mut full = ebml;
        full.extend_from_slice(&segment);

        let header = parse_mkv_header(&full).unwrap_or_else(|| unreachable!());
        assert_eq!(header.duration_ms, 10_000);
        assert_eq!(header.tracks.len(), 1);
        assert_eq!(header.tracks[0].codec_id, "V_MPEG4/ISO/AVC");
        assert_eq!(header.tracks[0].width, Some(1920));
        assert_eq!(header.tracks[0].height, Some(1080));

        let packets = demux_mkv_clusters(&cluster, &header);
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].pts_us, 1_042_000);
        assert!(packets[0].keyframe);
        assert_eq!(packets[0].data, vec![0xDE, 0xAD, 0xBE, 0xEF]);
    }
}
