//! Clean-room pure-Rust EBML / Matroska / WebM header probe.
//!
//! Parses `Info`, `Tracks`, `Chapters` and `Attachments` directly from a
//! pre-read header buffer (with targeted `pread` hops via `SeekHead` when an
//! element sits past the initial 256 KiB window). Returns `None` if essential
//! metadata is missing so the caller can fall back to `ffprobe`.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::ffprobe::{ProbeChapter, ProbeOutput, ProbeStream, StreamKind};

const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_SEEK_HEAD: u32 = 0x114D_9B74;
const ID_SEEK: u32 = 0x4DBB;
const ID_SEEK_ID: u32 = 0x53AB;
const ID_SEEK_POSITION: u32 = 0x53AC;
const ID_INFO: u32 = 0x1549_A966;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_CHAPTERS: u32 = 0x1043_A770;
pub(crate) const ID_ATTACHMENTS: u32 = 0x1941_A469;
const ID_CLUSTER: u32 = 0x1F43_B675;

const MAX_SEEK_READ: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct MkvInfo {
    timestamp_scale: u64,
    duration_ticks: Option<f64>,
    title: Option<String>,
}

/// Attempt a fast native Matroska/WebM probe from pre-read header bytes.
/// Returns `None` if the file is not EBML or lacks required Info/Tracks data.
pub fn probe_mkv_from_head(path: &Path, head: &[u8], file_size: i64) -> Option<ProbeOutput> {
    if head.len() < 12 || head[..4] != EBML_MAGIC {
        return None;
    }
    let (ebml_id, ebml_size, hdr_end) = read_element_header(head, 0)?;
    if ebml_id != 0x1A45_DFA3 {
        return None;
    }
    let ebml_end = hdr_end.checked_add(usize::try_from(ebml_size).ok()?)?;
    if ebml_end > head.len() {
        return None;
    }
    let (seg_id, _seg_size, seg_data_start) = read_element_header(head, ebml_end)?;
    if seg_id != ID_SEGMENT {
        return None;
    }

    let mut info: Option<MkvInfo> = None;
    let mut streams: Vec<ProbeStream> = Vec::new();
    let mut chapters: Vec<ProbeChapter> = Vec::new();
    let mut seek_targets: Vec<(u32, u64)> = Vec::new();
    let mut truncated_attachments_offset: Option<u64> = None;

    let seg_head = &head[seg_data_start..];
    let mut pos = 0usize;
    while pos < seg_head.len() {
        let Some((id, size, start)) = read_element_header(seg_head, pos) else {
            break;
        };
        if id == ID_CLUSTER {
            break;
        }
        let end_opt = usize::try_from(size)
            .ok()
            .and_then(|s| start.checked_add(s));
        let Some(end) = end_opt.filter(|&e| e <= seg_head.len()) else {
            if id == ID_ATTACHMENTS {
                truncated_attachments_offset = (seg_data_start as u64).checked_add(pos as u64);
            }
            break;
        };
        let payload = &seg_head[start..end];
        match id {
            ID_SEEK_HEAD => parse_seek_head(payload, &mut seek_targets),
            ID_INFO => info = Some(parse_info(payload)),
            ID_TRACKS => parse_tracks(payload, &mut streams),
            ID_CHAPTERS => parse_chapters(payload, &mut chapters),
            ID_ATTACHMENTS => parse_attachments(payload, &mut streams),
            _ => {}
        }
        pos = end;
    }

    // If Info/Tracks/Chapters/Attachments sat past (or extended past) the initial
    // 256 KiB window, fetch them via SeekHead + pread; Attachments are streamed
    // header-by-header so multi-megabyte font blocks never hit MAX_SEEK_READ.
    let need_any = info.is_none()
        || streams.is_empty()
        || chapters.is_empty()
        || !streams.iter().any(|s| s.kind == StreamKind::Attachment);
    if need_any
        && (!seek_targets.is_empty() || truncated_attachments_offset.is_some())
        && let Ok(file) = File::open(path)
    {
        for (target_id, rel_offset) in seek_targets {
            let want = (target_id == ID_INFO && info.is_none())
                || (target_id == ID_TRACKS && streams.is_empty())
                || (target_id == ID_CHAPTERS && chapters.is_empty())
                || (target_id == ID_ATTACHMENTS
                    && !streams.iter().any(|s| s.kind == StreamKind::Attachment));
            if !want {
                continue;
            }
            let Some(abs_offset) = (seg_data_start as u64).checked_add(rel_offset) else {
                continue;
            };
            if target_id == ID_ATTACHMENTS {
                crate::mkv_attach::parse_attachments_from_file(&file, abs_offset, &mut streams);
            } else if let Some(payload) = read_element_at(&file, abs_offset, target_id) {
                match target_id {
                    ID_INFO => info = Some(parse_info(&payload)),
                    ID_TRACKS => parse_tracks(&payload, &mut streams),
                    ID_CHAPTERS => parse_chapters(&payload, &mut chapters),
                    _ => {}
                }
            }
        }
        if !streams.iter().any(|s| s.kind == StreamKind::Attachment)
            && let Some(abs_offset) = truncated_attachments_offset
        {
            crate::mkv_attach::parse_attachments_from_file(&file, abs_offset, &mut streams);
        }
    }

    let info = info?;
    let has_media = streams
        .iter()
        .any(|s| matches!(s.kind, StreamKind::Video | StreamKind::Audio) && !s.codec.is_empty());
    if !has_media {
        return None;
    }

    for (idx, stream) in streams.iter_mut().enumerate() {
        stream.index = i32::try_from(idx).unwrap_or(i32::MAX);
    }

    let scale = if info.timestamp_scale == 0 {
        1_000_000
    } else {
        info.timestamp_scale
    };
    let duration_ms = info
        .duration_ticks
        .map(|ticks| ((ticks * (scale as f64)) / 1_000_000.0).round() as i64)
        .filter(|ms| *ms >= 0)
        .unwrap_or(0);
    let bit_rate = if duration_ms > 0 && file_size > 0 {
        Some((file_size.saturating_mul(8_000)) / duration_ms)
    } else {
        None
    };

    Some(ProbeOutput {
        format_name: "matroska,webm".to_owned(),
        duration_ms,
        size_bytes: file_size.max(0),
        bit_rate,
        title: info.title,
        streams,
        chapters,
    })
}

fn iter_elements<'a>(buf: &'a [u8], mut f: impl FnMut(u32, &'a [u8]) -> bool) {
    let mut pos = 0;
    while pos < buf.len() {
        let Some((id, size, start)) = read_element_header(buf, pos) else {
            break;
        };
        let Some(end) = usize::try_from(size)
            .ok()
            .and_then(|s| start.checked_add(s))
        else {
            break;
        };
        if end > buf.len() {
            break;
        }
        if !f(id, &buf[start..end]) {
            break;
        }
        pos = end;
    }
}

/// Loop `read_at` until `buf` is filled or EOF is reached, retrying `EINTR`.
pub(crate) fn read_up_to_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> Option<usize> {
    let mut total = 0usize;
    while !buf.is_empty() {
        match file.read_at(buf, offset) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                buf = &mut buf[n..];
                offset = offset.checked_add(n as u64)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    (total > 0).then_some(total)
}

fn read_element_at(file: &File, offset: u64, expected_id: u32) -> Option<Vec<u8>> {
    let mut hdr = [0u8; 16];
    let n = read_up_to_at(file, &mut hdr, offset)?;
    let (id, size, hdr_len) = read_element_header(&hdr[..n], 0)?;
    if id != expected_id {
        return None;
    }
    let size_usize = usize::try_from(size).ok()?;
    if size_usize == 0 || size_usize > MAX_SEEK_READ {
        return None;
    }
    let mut buf = vec![0u8; size_usize];
    let payload_offset = offset.checked_add(hdr_len as u64)?;
    file.read_exact_at(&mut buf, payload_offset).ok()?;
    Some(buf)
}

fn read_vint_id(buf: &[u8], pos: usize) -> Option<(u32, usize)> {
    let first = *buf.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 4 || pos + len > buf.len() {
        return None;
    }
    let mut id = 0u32;
    for &b in &buf[pos..pos + len] {
        id = (id << 8) | u32::from(b);
    }
    Some((id, pos + len))
}

fn read_vint_size(buf: &[u8], pos: usize) -> Option<(u64, usize)> {
    let first = *buf.get(pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || pos + len > buf.len() {
        return None;
    }
    let mask = if len >= 8 { 0 } else { 0xFFu8 >> len };
    let mut val = u64::from(first & mask);
    for &b in &buf[pos + 1..pos + len] {
        val = (val << 8) | u64::from(b);
    }
    let unknown = (1u64 << (7 * len)) - 1;
    Some((if val == unknown { u64::MAX } else { val }, pos + len))
}

pub(crate) fn read_element_header(buf: &[u8], pos: usize) -> Option<(u32, u64, usize)> {
    let (id, next) = read_vint_id(buf, pos)?;
    let (size, payload_start) = read_vint_size(buf, next)?;
    Some((id, size, payload_start))
}

fn read_uint(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .take(8)
        .fold(0u64, |acc, &b| (acc << 8) | u64::from(b))
}

fn read_float(bytes: &[u8]) -> Option<f64> {
    match bytes.len() {
        4 => Some(f64::from(f32::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3],
        ]))),
        8 => Some(f64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ])),
        _ => None,
    }
}

pub(crate) fn read_utf8(bytes: &[u8]) -> Option<String> {
    let trimmed = std::str::from_utf8(bytes)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn parse_seek_head(buf: &[u8], out: &mut Vec<(u32, u64)>) {
    iter_elements(buf, |id, payload| {
        if id == ID_SEEK {
            let mut seek_id: Option<u32> = None;
            let mut seek_pos: Option<u64> = None;
            iter_elements(payload, |cid, cpayload| {
                match cid {
                    ID_SEEK_ID => seek_id = Some(read_uint(cpayload) as u32),
                    ID_SEEK_POSITION => seek_pos = Some(read_uint(cpayload)),
                    _ => {}
                }
                true
            });
            if let (Some(sid), Some(spos)) = (seek_id, seek_pos) {
                out.push((sid, spos));
            }
        }
        true
    });
}

fn parse_info(buf: &[u8]) -> MkvInfo {
    let mut info = MkvInfo {
        timestamp_scale: 1_000_000,
        ..MkvInfo::default()
    };
    iter_elements(buf, |id, payload| {
        match id {
            0x2AD7B1 => info.timestamp_scale = read_uint(payload),
            0x4489 => info.duration_ticks = read_float(payload),
            0x7BA9 => info.title = read_utf8(payload),
            _ => {}
        }
        true
    });
    info
}

fn map_mkv_codec(codec_id: &str) -> String {
    match codec_id {
        "V_MPEG4/ISO/AVC" => "h264".to_owned(),
        "V_MPEGH/ISO/HEVC" => "hevc".to_owned(),
        "V_AV1" => "av1".to_owned(),
        "V_VP9" => "vp9".to_owned(),
        "V_VP8" => "vp8".to_owned(),
        "V_MPEG2" => "mpeg2video".to_owned(),
        "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/SP" => "mpeg4".to_owned(),
        "A_OPUS" => "opus".to_owned(),
        "A_VORBIS" => "vorbis".to_owned(),
        "A_FLAC" => "flac".to_owned(),
        "A_AC3" => "ac3".to_owned(),
        "A_EAC3" => "eac3".to_owned(),
        "A_TRUEHD" => "truehd".to_owned(),
        "A_MPEG/L3" => "mp3".to_owned(),
        "A_MPEG/L2" => "mp2".to_owned(),
        "S_TEXT/ASS" => "ass".to_owned(),
        "S_TEXT/SSA" => "ssa".to_owned(),
        "S_TEXT/UTF8" => "subrip".to_owned(),
        "S_TEXT/WEBVTT" => "webvtt".to_owned(),
        "S_HDMV/PGS" => "hdmv_pgs_subtitle".to_owned(),
        "S_VOBSUB" => "dvd_subtitle".to_owned(),
        other if other.starts_with("A_AAC") => "aac".to_owned(),
        other if other.starts_with("A_DTS") => "dts".to_owned(),
        other if other.starts_with("A_PCM/") => "pcm_s16le".to_owned(),
        other => other.to_ascii_lowercase(),
    }
}

fn parse_tracks(buf: &[u8], out: &mut Vec<ProbeStream>) {
    iter_elements(buf, |id, payload| {
        if id == 0xAE
            && let Some(stream) = parse_track_entry(payload)
        {
            out.push(stream);
        }
        true
    });
}

fn parse_track_entry(buf: &[u8]) -> Option<ProbeStream> {
    let mut kind = StreamKind::Other;
    let mut codec = String::new();
    let mut codec_private: Option<&[u8]> = None;
    let mut width: Option<i32> = None;
    let mut height: Option<i32> = None;
    let mut channels: Option<i32> = None;
    let mut language: Option<String> = None;
    let mut lang_ietf: Option<String> = None;
    let mut title: Option<String> = None;
    let mut is_default = true;
    let mut is_forced = false;
    let mut hdr_format: Option<String> = None;
    let mut tech = crate::tech_meta::StreamTechMeta::default();

    iter_elements(buf, |id, payload| {
        match id {
            0x83 => {
                kind = match read_uint(payload) {
                    1 => StreamKind::Video,
                    2 => StreamKind::Audio,
                    17 => StreamKind::Subtitle,
                    _ => StreamKind::Other,
                };
            }
            0x86 => {
                if let Some(raw) = read_utf8(payload) {
                    codec = map_mkv_codec(&raw);
                }
            }
            0x63A2 => codec_private = Some(payload),
            0x88 => is_default = read_uint(payload) != 0,
            0x55AA => is_forced = read_uint(payload) != 0,
            0x22B59C => language = read_utf8(payload),
            0x22B59D => lang_ietf = read_utf8(payload),
            0x536E => title = read_utf8(payload),
            0xE0 => parse_video(payload, &mut width, &mut height, &mut hdr_format, &mut tech),
            0xE1 => parse_audio(payload, &mut channels, &mut tech),
            0x41E4 => {
                if let Some(dovi) = crate::dovi::find_dovi_in_mkv_mapping(payload) {
                    tech.apply_dovi(dovi);
                    hdr_format = Some("dolby_vision".to_owned());
                } else if payload.windows(4).any(|w| w == b"dvcC" || w == b"dvvC") {
                    hdr_format = Some("dolby_vision".to_owned());
                }
            }
            _ => {}
        }
        true
    });

    if !kind.is_persistable() || codec.is_empty() {
        return None;
    }
    let (profile, level) = codec_private
        .and_then(|cp| parse_codec_profile_level(&codec, cp))
        .unwrap_or((None, None));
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
        language: lang_ietf.or(language),
        title,
        is_default,
        is_forced,
        hdr_format,
        file_name: None,
        mime_type: None,
        tech,
    })
}

fn parse_video(
    buf: &[u8],
    width: &mut Option<i32>,
    height: &mut Option<i32>,
    hdr_format: &mut Option<String>,
    tech: &mut crate::tech_meta::StreamTechMeta,
) {
    iter_elements(buf, |id, payload| {
        match id {
            0xB0 => *width = i32::try_from(read_uint(payload)).ok(),
            0xBA => *height = i32::try_from(read_uint(payload)).ok(),
            0x55B0 => parse_colour(payload, hdr_format, tech),
            _ => {}
        }
        true
    });
}

fn parse_colour(
    buf: &[u8],
    hdr_format: &mut Option<String>,
    tech: &mut crate::tech_meta::StreamTechMeta,
) {
    iter_elements(buf, |id, payload| {
        match id {
            0x55B1 => {
                tech.color_space =
                    crate::tech_meta::mkv_matrix_name(read_uint(payload)).map(str::to_owned);
            }
            0x55B2 => {
                tech.bit_depth = i32::try_from(read_uint(payload)).ok().filter(|&b| b > 0);
            }
            0x55BA => {
                let code = read_uint(payload);
                tech.color_transfer = crate::tech_meta::mkv_transfer_name(code).map(str::to_owned);
                if hdr_format.is_none() {
                    match code {
                        16 => *hdr_format = Some("hdr10".to_owned()),
                        18 => *hdr_format = Some("hlg".to_owned()),
                        _ => {}
                    }
                }
            }
            0x55BB => {
                tech.color_primaries =
                    crate::tech_meta::mkv_primaries_name(read_uint(payload)).map(str::to_owned);
            }
            0x55BC => {
                tech.hdr_max_cll = i32::try_from(read_uint(payload)).ok().filter(|&v| v > 0);
            }
            0x55BD => {
                tech.hdr_max_fall = i32::try_from(read_uint(payload)).ok().filter(|&v| v > 0);
            }
            _ => {}
        }
        true
    });
}

/// Extract `(profile, level)` from `avcC` (H.264) or `hvcC` (HEVC) configuration records.
pub(crate) fn parse_codec_profile_level(
    codec: &str,
    data: &[u8],
) -> Option<(Option<String>, Option<i32>)> {
    match codec {
        "h264" if data.len() >= 4 && data[0] == 1 => {
            let profile = match data[1] {
                66 => Some(if (data[2] & 0x40) != 0 {
                    "Constrained Baseline"
                } else {
                    "Baseline"
                }),
                77 => Some("Main"),
                88 => Some("Extended"),
                100 => Some("High"),
                110 => Some("High 10"),
                122 => Some("High 4:2:2"),
                244 => Some("High 4:4:4 Predictive"),
                _ => None,
            }
            .map(str::to_owned);
            let level = (data[3] > 0).then_some(i32::from(data[3]));
            Some((profile, level))
        }
        "hevc" if data.len() >= 13 && data[0] == 1 => {
            let profile = match data[1] & 0x1F {
                1 => Some("Main"),
                2 => Some("Main 10"),
                3 => Some("Main Still Picture"),
                4 => Some("Rext"),
                _ => None,
            }
            .map(str::to_owned);
            let level = (data[12] > 0).then_some(i32::from(data[12]));
            Some((profile, level))
        }
        _ => None,
    }
}

fn parse_audio(
    buf: &[u8],
    channels: &mut Option<i32>,
    tech: &mut crate::tech_meta::StreamTechMeta,
) {
    iter_elements(buf, |id, payload| {
        match id {
            0x9F => *channels = i32::try_from(read_uint(payload)).ok(),
            0xB5 => {
                if let Some(hz) = read_float(payload)
                    && hz > 0.0
                {
                    tech.sample_rate = Some(hz.round() as i32);
                }
            }
            0x6264 => {
                tech.audio_bit_depth = i32::try_from(read_uint(payload)).ok().filter(|&b| b > 0);
            }
            _ => {}
        }
        true
    });
}

fn parse_chapters(buf: &[u8], out: &mut Vec<ProbeChapter>) {
    iter_elements(buf, |id, payload| {
        if id == 0x45B9 {
            iter_elements(payload, |cid, cpayload| {
                if cid == 0xB6
                    && let Some(ch) = parse_chapter_atom(cpayload)
                {
                    out.push(ch);
                }
                true
            });
        }
        true
    });
}

fn parse_chapter_atom(buf: &[u8]) -> Option<ProbeChapter> {
    let mut start_ms: Option<i64> = None;
    let mut end_ms: Option<i64> = None;
    let mut title: Option<String> = None;
    iter_elements(buf, |id, payload| {
        match id {
            0x91 => start_ms = i64::try_from(read_uint(payload) / 1_000_000).ok(),
            0x92 => end_ms = i64::try_from(read_uint(payload) / 1_000_000).ok(),
            0x80 if title.is_none() => {
                iter_elements(payload, |did, dpayload| {
                    if did == 0x85 {
                        title = read_utf8(dpayload);
                        return false;
                    }
                    true
                });
            }
            _ => {}
        }
        true
    });
    Some(ProbeChapter {
        start_ms: start_ms?,
        end_ms,
        title,
    })
}

fn parse_attachments(buf: &[u8], out: &mut Vec<ProbeStream>) {
    iter_elements(buf, |id, payload| {
        if id == 0x61A7
            && let Some(att) = parse_attached_file(payload)
        {
            out.push(att);
        }
        true
    });
}

fn parse_attached_file(buf: &[u8]) -> Option<ProbeStream> {
    let mut file_name: Option<String> = None;
    let mut mime_type: Option<String> = None;
    iter_elements(buf, |id, payload| {
        match id {
            0x466E => file_name = read_utf8(payload),
            0x4660 => mime_type = read_utf8(payload),
            _ => {}
        }
        true
    });
    build_attachment_stream(file_name, mime_type)
}

pub(crate) fn build_attachment_stream(
    file_name: Option<String>,
    mime_type: Option<String>,
) -> Option<ProbeStream> {
    if file_name.is_none() && mime_type.is_none() {
        return None;
    }
    let codec = mime_type
        .clone()
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    Some(ProbeStream {
        index: 0,
        kind: StreamKind::Attachment,
        codec,
        profile: None,
        level: None,
        width: None,
        height: None,
        channels: None,
        bit_rate: None,
        language: None,
        title: None,
        is_default: false,
        is_forced: false,
        hdr_format: None,
        file_name,
        mime_type,
        tech: crate::tech_meta::StreamTechMeta::default(),
    })
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    fn elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::from(id);
        let len = body.len() as u64;
        if len < 0x7F {
            out.push((len as u8) | 0x80);
        } else {
            let v = (len as u16) | 0x4000;
            out.extend_from_slice(&v.to_be_bytes());
        }
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn parses_synthetic_mkv_header() {
        let doc_type = elem(&[0x42, 0x82], b"matroska");
        let ebml = elem(&[0x1A, 0x45, 0xDF, 0xA3], &doc_type);

        let mut info_body = Vec::new();
        info_body.extend(elem(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()));
        info_body.extend(elem(&[0x44, 0x89], &90_000.0f64.to_be_bytes()));
        info_body.extend(elem(&[0x7B, 0xA9], b"Test Film"));
        let info = elem(&[0x15, 0x49, 0xA9, 0x66], &info_body);

        let mut video_body = Vec::new();
        video_body.extend(elem(&[0xB0], &1920u16.to_be_bytes()));
        video_body.extend(elem(&[0xBA], &1080u16.to_be_bytes()));
        let mut track_v = Vec::new();
        track_v.extend(elem(&[0x83], &[1]));
        track_v.extend(elem(&[0x86], b"V_MPEGH/ISO/HEVC"));
        track_v.extend(elem(&[0xE0], &video_body));

        let mut audio_body = Vec::new();
        audio_body.extend(elem(&[0x9F], &[6]));
        let mut track_a = Vec::new();
        track_a.extend(elem(&[0x83], &[2]));
        track_a.extend(elem(&[0x86], b"A_EAC3"));
        track_a.extend(elem(&[0x22, 0xB5, 0x9C], b"eng"));
        track_a.extend(elem(&[0xE1], &audio_body));

        let mut tracks_body = Vec::new();
        tracks_body.extend(elem(&[0xAE], &track_v));
        tracks_body.extend(elem(&[0xAE], &track_a));
        let tracks = elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks_body);

        let mut seg_body = Vec::new();
        seg_body.extend(info);
        seg_body.extend(tracks);
        let segment = elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

        let mut bytes = Vec::new();
        bytes.extend(ebml);
        bytes.extend(segment);

        let probed = probe_mkv_from_head(Path::new("test.mkv"), &bytes, 1_000_000)
            .expect("should parse synthetic mkv");
        assert_eq!(probed.duration_ms, 90_000);
        assert_eq!(probed.title.as_deref(), Some("Test Film"));
        assert_eq!(probed.streams.len(), 2);
        assert_eq!(probed.streams[0].codec, "hevc");
        assert_eq!(probed.streams[0].width, Some(1920));
        assert_eq!(probed.streams[0].height, Some(1080));
        assert_eq!(probed.streams[1].codec, "eac3");
        assert_eq!(probed.streams[1].channels, Some(6));
        assert_eq!(probed.streams[1].language.as_deref(), Some("eng"));
    }
}
