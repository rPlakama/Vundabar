//! Clean-room pure-Rust ISOBMFF (MP4 / M4V / MOV) header probe.
//!
//! Walks top-level boxes from the pre-read header buffer. If `moov` sits after
//! `mdat` (tail-moov MP4), hops top-level box headers via 16-byte `pread` reads
//! and fetches only the `moov` box (bounded to 16 MiB). Returns `None` if
//! essential metadata is absent so the caller can fall back to `ffprobe`.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::ffprobe::{ProbeOutput, ProbeStream, StreamKind};

const MAX_MOOV_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOP_LEVEL_HOPS: usize = 64;

/// Attempt a fast native MP4/M4V/MOV probe from pre-read header bytes.
pub fn probe_mp4_from_head(path: &Path, head: &[u8], file_size: i64) -> Option<ProbeOutput> {
    probe_mp4_from_head_with_file(path, None, head, file_size)
}

pub(crate) fn probe_mp4_from_head_with_file(
    path: &Path,
    existing_file: Option<&File>,
    head: &[u8],
    file_size: i64,
) -> Option<ProbeOutput> {
    if head.len() < 12 || &head[4..8] != b"ftyp" {
        return None;
    }

    // Try finding `moov` inside the pre-read head buffer first.
    let mut moov_owned: Option<Vec<u8>> = None;
    let mut moov_slice: Option<&[u8]> = None;

    let mut pos = 0usize;
    while pos + 8 <= head.len() {
        let (box_size, box_type, hdr_len) = read_box_header(head, pos)?;
        let box_usize = usize::try_from(box_size).ok();
        if box_type == *b"moov" {
            if let Some(sz) = box_usize
                && pos.checked_add(sz).is_some_and(|end| end <= head.len())
            {
                moov_slice = Some(&head[pos + hdr_len..pos + sz]);
            }
            break;
        }
        let Some(sz) = box_usize else {
            break;
        };
        let Some(next) = pos.checked_add(sz) else {
            break;
        };
        if sz < hdr_len || next > head.len() {
            break;
        }
        pos = next;
    }

    // Tail-moov MP4: hop top-level boxes via pread without touching `mdat`.
    if moov_slice.is_none() {
        let owned_file = if existing_file.is_some() {
            None
        } else {
            File::open(path).ok()
        };
        if let Some(file) = existing_file.or(owned_file.as_ref()) {
            moov_owned = find_and_read_moov(file, u64::try_from(file_size.max(0)).unwrap_or(0));
        }
    }

    let moov = moov_slice.or(moov_owned.as_deref())?;
    parse_moov(moov, file_size)
}

fn find_and_read_moov(file: &File, file_size: u64) -> Option<Vec<u8>> {
    let mut offset = 0u64;
    let mut hdr = [0u8; 16];
    for _ in 0..MAX_TOP_LEVEL_HOPS {
        if offset + 8 > file_size {
            break;
        }
        let n = crate::mkv::read_up_to_at(file, &mut hdr, offset)?;
        let (box_size, box_type, hdr_len) = read_box_header(&hdr[..n], 0)?;
        let effective_size = if box_size == 0 {
            file_size.saturating_sub(offset)
        } else {
            box_size
        };
        if effective_size < hdr_len as u64 {
            break;
        }
        if box_type == *b"moov" {
            let payload_len = usize::try_from(effective_size - hdr_len as u64).ok()?;
            if payload_len == 0 || payload_len > MAX_MOOV_BYTES {
                return None;
            }
            let mut buf = vec![0u8; payload_len];
            let payload_offset = offset.checked_add(hdr_len as u64)?;
            file.read_exact_at(&mut buf, payload_offset).ok()?;
            return Some(buf);
        }
        offset = offset.checked_add(effective_size)?;
    }
    None
}

fn read_box_header(buf: &[u8], pos: usize) -> Option<(u64, [u8; 4], usize)> {
    if pos + 8 > buf.len() {
        return None;
    }
    let size32 = u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
    let box_type = [buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]];
    if size32 == 1 {
        if pos + 16 > buf.len() {
            return None;
        }
        let size64 = u64::from_be_bytes([
            buf[pos + 8],
            buf[pos + 9],
            buf[pos + 10],
            buf[pos + 11],
            buf[pos + 12],
            buf[pos + 13],
            buf[pos + 14],
            buf[pos + 15],
        ]);
        Some((size64, box_type, 16))
    } else {
        Some((u64::from(size32), box_type, 8))
    }
}

fn iter_children(buf: &[u8], mut f: impl FnMut([u8; 4], &[u8])) {
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let Some((size, btype, hdr_len)) = read_box_header(buf, pos) else {
            break;
        };
        let end = if size == 0 {
            buf.len()
        } else {
            let Some(sz) = usize::try_from(size).ok() else {
                break;
            };
            if sz < hdr_len {
                break;
            }
            let Some(e) = pos.checked_add(sz) else {
                break;
            };
            e.min(buf.len())
        };
        f(btype, &buf[pos + hdr_len..end]);
        pos = end;
    }
}

fn parse_moov(moov: &[u8], file_size: i64) -> Option<ProbeOutput> {
    let mut duration_ms = 0i64;
    let mut streams: Vec<ProbeStream> = Vec::new();

    iter_children(moov, |btype, payload| match &btype {
        b"mvhd" => {
            if let Some(ms) = parse_mvhd(payload) {
                duration_ms = ms;
            }
        }
        b"trak" => {
            if let Some(stream) = parse_trak(payload) {
                streams.push(stream);
            }
        }
        _ => {}
    });

    let has_media = streams
        .iter()
        .any(|s| matches!(s.kind, StreamKind::Video | StreamKind::Audio) && !s.codec.is_empty());
    if !has_media {
        return None;
    }
    for (idx, stream) in streams.iter_mut().enumerate() {
        stream.index = i32::try_from(idx).unwrap_or(i32::MAX);
    }
    let bit_rate = if duration_ms > 0 && file_size > 0 {
        Some((file_size.saturating_mul(8_000)) / duration_ms)
    } else {
        None
    };

    Some(ProbeOutput {
        format_name: "mov,mp4,m4a,3gp,3g2,mj2".to_owned(),
        duration_ms,
        size_bytes: file_size.max(0),
        bit_rate,
        title: None,
        streams,
        chapters: Vec::new(),
    })
}

fn parse_mvhd(buf: &[u8]) -> Option<i64> {
    let version = *buf.first()?;
    let (timescale, duration) = if version == 1 {
        if buf.len() < 32 {
            return None;
        }
        let ts = u32::from_be_bytes([buf[20], buf[21], buf[22], buf[23]]);
        let dur = u64::from_be_bytes([
            buf[24], buf[25], buf[26], buf[27], buf[28], buf[29], buf[30], buf[31],
        ]);
        (u64::from(ts), dur)
    } else {
        if buf.len() < 20 {
            return None;
        }
        let ts = u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]);
        let dur = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
        (u64::from(ts), u64::from(dur))
    };
    if timescale == 0 {
        return None;
    }
    let ms = (u128::from(duration) * 1000) / u128::from(timescale);
    i64::try_from(ms).ok()
}

fn parse_trak(trak: &[u8]) -> Option<ProbeStream> {
    let mut kind = StreamKind::Other;
    let mut codec = String::new();
    let mut profile: Option<String> = None;
    let mut level: Option<i32> = None;
    let mut width: Option<i32> = None;
    let mut height: Option<i32> = None;
    let mut channels: Option<i32> = None;
    let mut language: Option<String> = None;
    let mut hdr_format: Option<String> = None;
    let mut tech = crate::tech_meta::StreamTechMeta::default();

    iter_children(trak, |btype, payload| match &btype {
        b"tkhd" => {
            if let Some((w, h)) = parse_tkhd_dims(payload)
                && w > 0
                && h > 0
            {
                width = width.or(Some(w));
                height = height.or(Some(h));
            }
        }
        b"mdia" => {
            parse_mdia(
                payload,
                &mut kind,
                &mut codec,
                &mut profile,
                &mut level,
                &mut width,
                &mut height,
                &mut channels,
                &mut language,
                &mut hdr_format,
                &mut tech,
            );
        }
        _ => {}
    });

    if !kind.is_persistable() || codec.is_empty() {
        return None;
    }
    if kind != StreamKind::Video {
        width = None;
        height = None;
    }
    if kind == StreamKind::Audio {
        if tech.channel_layout.is_none() {
            tech.channel_layout = channels
                .and_then(crate::tech_meta::default_channel_layout)
                .map(str::to_owned);
        }
        let (audio_profile, spatial, lossless) =
            crate::tech_meta::classify_audio(&codec, profile.as_deref());
        tech.audio_profile = audio_profile.map(str::to_owned);
        tech.spatial_format = spatial.map(str::to_owned);
        tech.is_lossless = Some(lossless);
    }
    Some(ProbeStream {
        index: 0,
        kind,
        codec,
        profile,
        level,
        width,
        height,
        channels,
        bit_rate: None,
        language,
        title: None,
        is_default: false,
        is_forced: false,
        hdr_format,
        file_name: None,
        mime_type: None,
        tech,
    })
}

fn parse_tkhd_dims(buf: &[u8]) -> Option<(i32, i32)> {
    let version = *buf.first()?;
    let off = if version == 1 { 88 } else { 76 };
    if buf.len() < off + 8 {
        return None;
    }
    let w = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) >> 16;
    let h = u32::from_be_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]]) >> 16;
    Some((i32::try_from(w).ok()?, i32::try_from(h).ok()?))
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal mp4 mdia box field collector"
)]
fn parse_mdia(
    mdia: &[u8],
    kind: &mut StreamKind,
    codec: &mut String,
    profile: &mut Option<String>,
    level: &mut Option<i32>,
    width: &mut Option<i32>,
    height: &mut Option<i32>,
    channels: &mut Option<i32>,
    language: &mut Option<String>,
    hdr_format: &mut Option<String>,
    tech: &mut crate::tech_meta::StreamTechMeta,
) {
    iter_children(mdia, |btype, payload| match &btype {
        b"mdhd" => *language = parse_mdhd_lang(payload),
        b"hdlr" => {
            if payload.len() >= 12 {
                *kind = match &payload[8..12] {
                    b"vide" => StreamKind::Video,
                    b"soun" => StreamKind::Audio,
                    b"sbtl" | b"subt" | b"text" => StreamKind::Subtitle,
                    _ => StreamKind::Other,
                };
            }
        }
        b"minf" => {
            iter_children(payload, |mt, mp| {
                if &mt == b"stbl" {
                    iter_children(mp, |st, sp| {
                        if &st == b"stsd" {
                            parse_stsd(
                                sp, codec, profile, level, width, height, channels, hdr_format,
                                tech,
                            );
                        }
                    });
                }
            });
        }
        _ => {}
    });
}

fn parse_mdhd_lang(buf: &[u8]) -> Option<String> {
    let version = *buf.first()?;
    let off = if version == 1 { 32 } else { 20 };
    if buf.len() < off + 2 {
        return None;
    }
    let packed = u16::from_be_bytes([buf[off], buf[off + 1]]);
    let c1 = (((packed >> 10) & 0x1F) as u8).saturating_add(0x60);
    let c2 = (((packed >> 5) & 0x1F) as u8).saturating_add(0x60);
    let c3 = ((packed & 0x1F) as u8).saturating_add(0x60);
    if !c1.is_ascii_lowercase() || !c2.is_ascii_lowercase() || !c3.is_ascii_lowercase() {
        return None;
    }
    let s = String::from_utf8(vec![c1, c2, c3]).ok()?;
    if s == "und" { None } else { Some(s) }
}

fn map_mp4_fourcc(fourcc: &[u8; 4]) -> (String, Option<&'static str>) {
    match fourcc {
        b"avc1" | b"avc3" => ("h264".to_owned(), None),
        b"hvc1" | b"hev1" => ("hevc".to_owned(), None),
        b"dvh1" | b"dvhe" => ("hevc".to_owned(), Some("dolby_vision")),
        b"av01" => ("av1".to_owned(), None),
        b"vp09" => ("vp9".to_owned(), None),
        b"vp08" => ("vp8".to_owned(), None),
        b"mp4a" => ("aac".to_owned(), None),
        b"ac-3" => ("ac3".to_owned(), None),
        b"ec-3" => ("eac3".to_owned(), None),
        b"mlpa" => ("truehd".to_owned(), None),
        b"dtsc" | b"dtsh" | b"dtsl" | b"dtse" | b"dtsx" => ("dts".to_owned(), None),
        b"Opus" => ("opus".to_owned(), None),
        b"fLaC" => ("flac".to_owned(), None),
        b"tx3g" => ("mov_text".to_owned(), None),
        other => (
            String::from_utf8_lossy(other).trim().to_ascii_lowercase(),
            None,
        ),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal mp4 stsd box field collector"
)]
fn parse_stsd(
    stsd: &[u8],
    codec: &mut String,
    profile: &mut Option<String>,
    level: &mut Option<i32>,
    width: &mut Option<i32>,
    height: &mut Option<i32>,
    channels: &mut Option<i32>,
    hdr_format: &mut Option<String>,
    tech: &mut crate::tech_meta::StreamTechMeta,
) {
    // FullBox: 4 bytes version/flags + 4 bytes entry_count
    if stsd.len() < 16 {
        return;
    }
    let Some((size, fourcc, hdr_len)) = read_box_header(stsd, 8) else {
        return;
    };
    let end = usize::try_from(size)
        .ok()
        .and_then(|s| 8usize.checked_add(s))
        .unwrap_or(stsd.len())
        .min(stsd.len());
    let entry = &stsd[8 + hdr_len..end];
    let (mapped, dv) = map_mp4_fourcc(&fourcc);
    *codec = mapped;
    if let Some(dv_tag) = dv {
        *hdr_format = Some(dv_tag.to_owned());
    }
    // VisualSampleEntry: width @ offset 24, height @ offset 26 (after 8-byte header)
    if matches!(
        &fourcc,
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"av01" | b"vp09" | b"vp08"
    ) && entry.len() >= 28
    {
        let w = u16::from_be_bytes([entry[24], entry[25]]);
        let h = u16::from_be_bytes([entry[26], entry[27]]);
        if w > 0 && h > 0 {
            *width = Some(i32::from(w));
            *height = Some(i32::from(h));
        }
        if entry.len() > 78 {
            let sub = &entry[78..];
            iter_children(sub, |child_type, child_payload| match &child_type {
                b"avcC" | b"hvcC" => {
                    if let Some((p, l)) =
                        crate::mkv::parse_codec_profile_level(codec, child_payload)
                    {
                        *profile = p;
                        *level = l;
                    }
                }
                b"dvcC" | b"dvvC" => {
                    if let Some(dovi) = crate::dovi::parse_dovi_config(child_payload) {
                        tech.apply_dovi(dovi);
                    }
                    *hdr_format = Some("dolby_vision".to_owned());
                }
                b"colr" if child_payload.len() >= 10 && &child_payload[0..4] == b"nclx" => {
                    let prim = u64::from(u16::from_be_bytes([child_payload[4], child_payload[5]]));
                    let trc = u64::from(u16::from_be_bytes([child_payload[6], child_payload[7]]));
                    let mat = u64::from(u16::from_be_bytes([child_payload[8], child_payload[9]]));
                    tech.color_primaries =
                        crate::tech_meta::mkv_primaries_name(prim).map(str::to_owned);
                    tech.color_transfer =
                        crate::tech_meta::mkv_transfer_name(trc).map(str::to_owned);
                    tech.color_space = crate::tech_meta::mkv_matrix_name(mat).map(str::to_owned);
                    if hdr_format.is_none() {
                        match trc {
                            16 => *hdr_format = Some("hdr10".to_owned()),
                            18 => *hdr_format = Some("hlg".to_owned()),
                            _ => {}
                        }
                    }
                }
                _ => {}
            });
        }
    }
    // AudioSampleEntry: channelcount @ offset 16, samplerate (16.16 fixed) @ offset 24
    if matches!(
        &fourcc,
        b"mp4a"
            | b"ac-3"
            | b"ec-3"
            | b"mlpa"
            | b"dtsc"
            | b"dtsh"
            | b"dtsl"
            | b"dtse"
            | b"dtsx"
            | b"Opus"
            | b"fLaC"
    ) && entry.len() >= 18
    {
        let ch = u16::from_be_bytes([entry[16], entry[17]]);
        if ch > 0 {
            *channels = Some(i32::from(ch));
        }
        if entry.len() >= 28 {
            let sr = u16::from_be_bytes([entry[24], entry[25]]);
            if sr > 0 {
                tech.sample_rate = Some(i32::from(sr));
            }
        }
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    fn mp4_box(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let len = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn parses_synthetic_mp4_head_and_tail_moov() {
        let ftyp = mp4_box(b"ftyp", b"isom\0\0\x02\0isommp41");

        // mvhd v0: timescale=1000, duration=65000 (65s)
        let mut mvhd_body = vec![0u8; 24];
        mvhd_body[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd_body[16..20].copy_from_slice(&65_000u32.to_be_bytes());
        let mvhd = mp4_box(b"mvhd", &mvhd_body);

        // hdlr vide
        let mut hdlr_v = vec![0u8; 16];
        hdlr_v[8..12].copy_from_slice(b"vide");
        // stsd avc1 1280x720
        let mut avc1_body = vec![0u8; 78];
        avc1_body[24..26].copy_from_slice(&1280u16.to_be_bytes());
        avc1_body[26..28].copy_from_slice(&720u16.to_be_bytes());
        let mut stsd_v = vec![0u8; 8];
        stsd_v[4..8].copy_from_slice(&1u32.to_be_bytes());
        stsd_v.extend(mp4_box(b"avc1", &avc1_body));
        let stbl_v = mp4_box(b"stbl", &mp4_box(b"stsd", &stsd_v));
        let minf_v = mp4_box(b"minf", &stbl_v);
        let mut mdia_v = Vec::new();
        mdia_v.extend(mp4_box(b"hdlr", &hdlr_v));
        mdia_v.extend(minf_v);
        let trak_v = mp4_box(b"trak", &mp4_box(b"mdia", &mdia_v));

        let mut moov_body = Vec::new();
        moov_body.extend(mvhd);
        moov_body.extend(trak_v);
        let moov = mp4_box(b"moov", &moov_body);

        // 1) Head moov
        let mut head_mp4 = Vec::new();
        head_mp4.extend(&ftyp);
        head_mp4.extend(&moov);
        let probed = probe_mp4_from_head(Path::new("head.mp4"), &head_mp4, head_mp4.len() as i64)
            .expect("head moov should parse");
        assert_eq!(probed.duration_ms, 65_000);
        assert_eq!(probed.streams[0].codec, "h264");
        assert_eq!(probed.streams[0].width, Some(1280));
        assert_eq!(probed.streams[0].height, Some(720));

        // 2) Tail moov (after mdat)
        let dir = tempfile::tempdir().expect("tempdir");
        let tail_path = dir.path().join("tail.mp4");
        let mdat = mp4_box(b"mdat", &vec![0u8; 512]);
        let mut tail_bytes = Vec::new();
        tail_bytes.extend(&ftyp);
        tail_bytes.extend(&mdat);
        tail_bytes.extend(&moov);
        std::fs::write(&tail_path, &tail_bytes).expect("write tail mp4");

        // Pass only the first 64 bytes as `head` so it must hop `mdat` via pread!
        let probed_tail =
            probe_mp4_from_head(&tail_path, &tail_bytes[..64], tail_bytes.len() as i64)
                .expect("tail moov should parse via pread");
        assert_eq!(probed_tail.duration_ms, 65_000);
        assert_eq!(probed_tail.streams[0].codec, "h264");
    }
}
