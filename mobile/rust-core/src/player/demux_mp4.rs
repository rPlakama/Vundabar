//! Pure-Rust ISO-BMFF (`MP4` / `fMP4` HLS segment) demuxer.
//!
//! Parses `init.mp4` (`moov`/`trak`/`mdhd`/`hdlr`/`stsd`/`avcC`/`hvcC`/`esds`)
//! and fragmented media segments `seg_XXXXX.m4s` (`moof`/`traf`/`tfhd`/`tfdt`/`trun`
//! + `mdat`) into exact PTS-aligned [`DemuxPacket`] access units.

use std::collections::HashMap;

use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

/// Parsed initialization segment (`moov`) metadata for an MP4/fMP4 stream.
#[derive(Debug, Clone, Default)]
pub struct Mp4Init {
    pub timescale: u32,
    pub duration_ms: i64,
    pub tracks: Vec<DemuxTrack>,
    pub track_timescales: HashMap<u32, u32>,
    pub default_sample_durations: HashMap<u32, u32>,
    pub default_sample_sizes: HashMap<u32, u32>,
}

pub(crate) struct BoxSlice<'a> {
    pub(crate) fourcc: [u8; 4],
    pub(crate) body: &'a [u8],
    pub(crate) total_len: usize,
}

pub(crate) fn read_box(buf: &[u8]) -> Option<BoxSlice<'_>> {
    if buf.len() < 8 {
        return None;
    }
    let size32 = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let fourcc = [buf[4], buf[5], buf[6], buf[7]];
    let (total_len, header_len) = if size32 == 1 {
        if buf.len() < 16 {
            return None;
        }
        let size64 = u64::from_be_bytes([
            buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        ]);
        (usize::try_from(size64).ok()?, 16)
    } else if size32 == 0 {
        (buf.len(), 8)
    } else {
        (size32, 8)
    };
    if total_len < header_len || total_len > buf.len() {
        return None;
    }
    Some(BoxSlice {
        fourcc,
        body: &buf[header_len..total_len],
        total_len,
    })
}

pub(crate) fn u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

pub(crate) fn u64_be(b: &[u8], off: usize) -> Option<u64> {
    let s = b.get(off..off + 8)?;
    Some(u64::from_be_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

pub(crate) fn u16_be(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

/// Parse an MP4 or fMP4 `init.mp4` byte buffer into [`Mp4Init`].
pub fn parse_mp4_init(data: &[u8]) -> Option<Mp4Init> {
    let mut init = Mp4Init::default();
    let mut pos = 0;
    let mut found_moov = false;
    while pos < data.len() {
        let b = read_box(&data[pos..])?;
        if &b.fourcc == b"moov" {
            found_moov = true;
            parse_moov(b.body, &mut init);
        }
        pos += b.total_len;
    }
    found_moov.then_some(init)
}

fn parse_moov(buf: &[u8], init: &mut Mp4Init) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some(b) = read_box(&buf[pos..]) else {
            break;
        };
        match &b.fourcc {
            b"mvhd" => parse_mvhd(b.body, init),
            b"trak" => {
                if let Some((track, ts)) = parse_trak(b.body) {
                    init.track_timescales.insert(track.track_number, ts);
                    init.tracks.push(track);
                }
            }
            b"mvex" => parse_mvex(b.body, init),
            _ => {}
        }
        pos += b.total_len;
    }
}

pub(crate) fn parse_mvhd(buf: &[u8], init: &mut Mp4Init) {
    let Some(&version) = buf.first() else {
        return;
    };
    let (ts, dur) = if version == 1 {
        (u32_be(buf, 20), u64_be(buf, 24))
    } else {
        (u32_be(buf, 12), u32_be(buf, 16).map(u64::from))
    };
    if let (Some(ts), Some(dur)) = (ts, dur)
        && ts > 0
    {
        init.timescale = ts;
        init.duration_ms = ((u128::from(dur) * 1_000) / u128::from(ts)) as i64;
    }
}

fn parse_mvex(buf: &[u8], init: &mut Mp4Init) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some(b) = read_box(&buf[pos..]) else {
            break;
        };
        if &b.fourcc == b"trex"
            && let (Some(tid), Some(dur), Some(sz)) =
                (u32_be(b.body, 4), u32_be(b.body, 12), u32_be(b.body, 16))
        {
            init.default_sample_durations.insert(tid, dur);
            init.default_sample_sizes.insert(tid, sz);
        }
        pos += b.total_len;
    }
}

pub(crate) fn parse_trak(buf: &[u8]) -> Option<(DemuxTrack, u32)> {
    let mut track_id = 0u32;
    let mut timescale = 90_000u32;
    let mut kind: Option<TrackKind> = None;
    let mut codec_id = String::new();
    let mut codec_private = Vec::new();
    let mut width = None;
    let mut height = None;
    let mut sample_rate = None;
    let mut channels = None;

    let mut pos = 0;
    while pos < buf.len() {
        let Some(b) = read_box(&buf[pos..]) else {
            break;
        };
        match &b.fourcc {
            b"tkhd" => {
                let ver = b.body.first().copied().unwrap_or(0);
                let off = if ver == 1 { 20 } else { 12 };
                track_id = u32_be(b.body, off).unwrap_or(0);
            }
            b"mdia" => {
                let mut mpos = 0;
                while mpos < b.body.len() {
                    let Some(mb) = read_box(&b.body[mpos..]) else {
                        break;
                    };
                    match &mb.fourcc {
                        b"mdhd" => {
                            let ver = mb.body.first().copied().unwrap_or(0);
                            let off = if ver == 1 { 20 } else { 12 };
                            if let Some(ts) = u32_be(mb.body, off)
                                && ts > 0
                            {
                                timescale = ts;
                            }
                        }
                        b"hdlr" => {
                            if let Some(h) = mb.body.get(8..12) {
                                kind = match h {
                                    b"vide" => Some(TrackKind::Video),
                                    b"soun" => Some(TrackKind::Audio),
                                    b"subt" | b"text" | b"sbtl" => Some(TrackKind::Subtitle),
                                    _ => None,
                                };
                            }
                        }
                        b"minf" => {
                            parse_minf_stsd(
                                mb.body,
                                &mut codec_id,
                                &mut codec_private,
                                &mut width,
                                &mut height,
                                &mut sample_rate,
                                &mut channels,
                            );
                        }
                        _ => {}
                    }
                    mpos += mb.total_len;
                }
            }
            _ => {}
        }
        pos += b.total_len;
    }

    Some((
        DemuxTrack {
            track_number: track_id,
            kind: kind?,
            codec_id,
            language: None,
            name: None,
            width,
            height,
            sample_rate,
            channels,
            codec_private,
            extra_codec_config: Vec::new(),
            is_default: true,
        },
        timescale,
    ))
}

fn parse_minf_stsd(
    buf: &[u8],
    codec_id: &mut String,
    codec_private: &mut Vec<u8>,
    width: &mut Option<u32>,
    height: &mut Option<u32>,
    sample_rate: &mut Option<u32>,
    channels: &mut Option<u32>,
) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some(b) = read_box(&buf[pos..]) else {
            break;
        };
        if &b.fourcc == b"stbl" {
            let mut spos = 0;
            while spos < b.body.len() {
                let Some(sb) = read_box(&b.body[spos..]) else {
                    break;
                };
                if &sb.fourcc == b"stsd"
                    && sb.body.len() > 8
                    && let Some(entry) = read_box(&sb.body[8..])
                {
                    *codec_id = String::from_utf8_lossy(&entry.fourcc).into_owned();
                    match &entry.fourcc {
                        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"vp09" | b"av01" => {
                            *width = u16_be(entry.body, 24).map(u32::from);
                            *height = u16_be(entry.body, 26).map(u32::from);
                            if entry.body.len() > 78 {
                                extract_codec_box(&entry.body[78..], codec_private);
                            }
                        }
                        b"mp4a" | b"Opus" | b"ac-3" | b"ec-3" | b"fLaC" | b"alac" => {
                            *channels = u16_be(entry.body, 16).map(u32::from);
                            *sample_rate = u16_be(entry.body, 24).map(u32::from);
                            let version = u16_be(entry.body, 8).unwrap_or(0);
                            let child_off = match version {
                                1 => 28 + 16,
                                2 => 28 + 36,
                                _ => 28,
                            };
                            if entry.body.len() > child_off {
                                extract_codec_box(&entry.body[child_off..], codec_private);
                            }
                        }
                        _ => {}
                    }
                }
                spos += sb.total_len;
            }
        }
        pos += b.total_len;
    }
}

fn extract_codec_box(buf: &[u8], out: &mut Vec<u8>) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some(b) = read_box(&buf[pos..]) else {
            break;
        };
        if matches!(
            &b.fourcc,
            b"avcC" | b"hvcC" | b"vpcC" | b"av1C" | b"esds" | b"dOps" | b"dfLa" | b"alac" | b"dac3" | b"dec3"
        ) {
            *out = b.body.to_vec();
            return;
        }
        pos += b.total_len;
    }
}

/// Demux one fMP4 HLS segment (`moof` + `mdat`) into [`DemuxPacket`]s.
pub fn demux_fmp4_segment(data: &[u8], init: &Mp4Init) -> Vec<DemuxPacket> {
    let mut packets = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let Some(b) = read_box(&data[pos..]) else {
            break;
        };
        if &b.fourcc == b"moof" {
            let moof_offset = pos;
            parse_moof(data, moof_offset, b.body, init, &mut packets);
        }
        pos += b.total_len;
    }
    packets
}

fn parse_moof(
    segment: &[u8],
    moof_offset: usize,
    moof_body: &[u8],
    init: &Mp4Init,
    out: &mut Vec<DemuxPacket>,
) {
    let mut pos = 0;
    while pos < moof_body.len() {
        let Some(b) = read_box(&moof_body[pos..]) else {
            break;
        };
        if &b.fourcc == b"traf" {
            parse_traf(segment, moof_offset, b.body, init, out);
        }
        pos += b.total_len;
    }
}

fn parse_traf(
    segment: &[u8],
    moof_offset: usize,
    traf_body: &[u8],
    init: &Mp4Init,
    out: &mut Vec<DemuxPacket>,
) {
    let mut track_id = 0u32;
    let mut default_dur = 0u32;
    let mut default_size = 0u32;
    let mut base_decode_time = 0u64;
    let mut truns: Vec<&[u8]> = Vec::new();

    let mut pos = 0;
    while pos < traf_body.len() {
        let Some(b) = read_box(&traf_body[pos..]) else {
            break;
        };
        match &b.fourcc {
            b"tfhd" => {
                if let Some(flags) = u32_be(b.body, 0)
                    && let Some(tid) = u32_be(b.body, 4)
                {
                    track_id = tid;
                    default_dur = init
                        .default_sample_durations
                        .get(&tid)
                        .copied()
                        .unwrap_or(0);
                    default_size = init.default_sample_sizes.get(&tid).copied().unwrap_or(0);
                    let mut off = 8;
                    if (flags & 0x000001) != 0 {
                        off += 8;
                    }
                    if (flags & 0x000002) != 0 {
                        off += 4;
                    }
                    if (flags & 0x000008) != 0 {
                        default_dur = u32_be(b.body, off).unwrap_or(default_dur);
                        off += 4;
                    }
                    if (flags & 0x000010) != 0 {
                        default_size = u32_be(b.body, off).unwrap_or(default_size);
                    }
                }
            }
            b"tfdt" => {
                let ver = b.body.first().copied().unwrap_or(0);
                base_decode_time = if ver == 1 {
                    u64_be(b.body, 4).unwrap_or(0)
                } else {
                    u32_be(b.body, 4).map(u64::from).unwrap_or(0)
                };
            }
            b"trun" => truns.push(b.body),
            _ => {}
        }
        pos += b.total_len;
    }

    let Some(track) = init.tracks.iter().find(|t| t.track_number == track_id) else {
        return;
    };
    let timescale = init
        .track_timescales
        .get(&track_id)
        .copied()
        .unwrap_or(90_000)
        .max(1);
    let mut cursor_ticks = base_decode_time;

    for trun in truns {
        let Some(ver_flags) = u32_be(trun, 0) else {
            continue;
        };
        let flags = ver_flags & 0x00FF_FFFF;
        let Some(sample_count) = u32_be(trun, 4) else {
            continue;
        };
        let mut off = 8usize;
        let data_offset = if (flags & 0x000001) != 0 {
            let raw = u32_be(trun, off).unwrap_or(0) as i32;
            off += 4;
            (moof_offset as i64 + i64::from(raw)).max(0) as usize
        } else {
            moof_offset
        };
        if (flags & 0x000004) != 0 {
            off += 4;
        }
        let mut byte_cursor = data_offset;
        for idx in 0..sample_count {
            let dur = if (flags & 0x000100) != 0 {
                let d = u32_be(trun, off).unwrap_or(default_dur);
                off += 4;
                d
            } else {
                default_dur
            };
            let size = if (flags & 0x000200) != 0 {
                let s = u32_be(trun, off).unwrap_or(default_size);
                off += 4;
                s
            } else {
                default_size
            };
            let sample_flags = if (flags & 0x000400) != 0 {
                let f = u32_be(trun, off).unwrap_or(0);
                off += 4;
                f
            } else {
                0
            };
            let cts_off = if (flags & 0x000800) != 0 {
                let c = u32_be(trun, off).unwrap_or(0) as i32;
                off += 4;
                i64::from(c)
            } else {
                0
            };
            let end = byte_cursor.saturating_add(size as usize);
            if end > segment.len() {
                break;
            }
            let pts_ticks = (cursor_ticks as i64).saturating_add(cts_off).max(0);
            let pts_us = ((i128::from(pts_ticks) * 1_000_000) / i128::from(timescale)) as i64;
            let duration_us = ((i128::from(dur) * 1_000_000) / i128::from(timescale)) as i64;
            let keyframe = idx == 0 || (sample_flags & 0x0001_0000) == 0;
            out.push(DemuxPacket {
                track_number: track_id,
                kind: track.kind,
                pts_us,
                duration_us,
                keyframe,
                data: segment[byte_cursor..end].to_vec(),
            });
            byte_cursor = end;
            cursor_ticks = cursor_ticks.saturating_add(u64::from(dur));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mp4_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let len = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(fourcc);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn parses_fmp4_init_and_segment_trun() {
        let mut mvhd = vec![0u8; 20];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&5000u32.to_be_bytes());
        let mut tkhd = vec![0u8; 16];
        tkhd[12..16].copy_from_slice(&1u32.to_be_bytes());
        let mut mdhd = vec![0u8; 16];
        mdhd[12..16].copy_from_slice(&90_000u32.to_be_bytes());
        let mut hdlr = vec![0u8; 12];
        hdlr[8..12].copy_from_slice(b"vide");
        let avc1 = mp4_box(b"avc1", &[0u8; 78]);
        let mut stsd_body = vec![0u8; 8];
        stsd_body[4..8].copy_from_slice(&1u32.to_be_bytes());
        stsd_body.extend_from_slice(&avc1);
        let stbl = mp4_box(b"stbl", &mp4_box(b"stsd", &stsd_body));
        let minf = mp4_box(b"minf", &stbl);
        let mdia = mp4_box(
            b"mdia",
            &[mp4_box(b"mdhd", &mdhd), mp4_box(b"hdlr", &hdlr), minf].concat(),
        );
        let trak = mp4_box(b"trak", &[mp4_box(b"tkhd", &tkhd), mdia].concat());
        let init_bytes = mp4_box(b"moov", &[mp4_box(b"mvhd", &mvhd), trak].concat());

        let init = parse_mp4_init(&init_bytes).unwrap_or_else(|| unreachable!());
        assert_eq!(init.duration_ms, 5000);
        assert_eq!(init.tracks.len(), 1);
        assert_eq!(init.tracks[0].codec_id, "avc1");

        // Build moof + mdat with 1 sample of 4 bytes at pts = 1.0s (90_000 ticks)
        let mut tfhd = vec![0u8; 8];
        tfhd[4..8].copy_from_slice(&1u32.to_be_bytes());
        let mut tfdt = vec![0u8; 8];
        tfdt[4..8].copy_from_slice(&90_000u32.to_be_bytes());
        // trun flags: data_offset (0x1) + duration (0x100) + size (0x200)
        let mut trun = Vec::new();
        trun.extend_from_slice(&0x0000_0301u32.to_be_bytes());
        trun.extend_from_slice(&1u32.to_be_bytes());
        // placeholder data_offset = moof_len + 8 (mdat header)
        let payload = [0xAAu8, 0xBB, 0xCC, 0xDD];
        let mut trun_placeholder = trun.clone();
        trun_placeholder.extend_from_slice(&0u32.to_be_bytes());
        trun_placeholder.extend_from_slice(&3750u32.to_be_bytes());
        trun_placeholder.extend_from_slice(&4u32.to_be_bytes());
        let traf_len = mp4_box(
            b"traf",
            &[
                mp4_box(b"tfhd", &tfhd),
                mp4_box(b"tfdt", &tfdt),
                mp4_box(b"trun", &trun_placeholder),
            ]
            .concat(),
        )
        .len();
        let moof_len = 8 + traf_len;
        let data_offset = (moof_len + 8) as u32;
        trun.extend_from_slice(&data_offset.to_be_bytes());
        trun.extend_from_slice(&3750u32.to_be_bytes());
        trun.extend_from_slice(&4u32.to_be_bytes());
        let traf = mp4_box(
            b"traf",
            &[
                mp4_box(b"tfhd", &tfhd),
                mp4_box(b"tfdt", &tfdt),
                mp4_box(b"trun", &trun),
            ]
            .concat(),
        );
        let seg = [mp4_box(b"moof", &traf), mp4_box(b"mdat", &payload)].concat();
        let pkts = demux_fmp4_segment(&seg, &init);
        assert_eq!(pkts.len(), 1);
        assert_eq!(pkts[0].pts_us, 1_000_000);
        assert_eq!(pkts[0].data, payload);
    }
}
