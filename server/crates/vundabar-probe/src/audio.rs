//! Pure-Rust native audio container and tag probe (FLAC, WAV/RIFF, OGG
//! Opus/Vorbis, MP3 with ID3v2 / Xing / Info / VBRI).
//!
//! Zero external crates and zero subprocesses: reads at most a 64 KiB header
//! (plus a 64 KiB tail `pread` for OGG duration, and O(1) offset jumps to skip
//! embedded cover payloads such as FLAC `PICTURE` and MP3 `APIC` frames).
//! Strictly read-only — source files are never modified.

use std::fs::File;
use std::path::Path;

use crate::ffprobe::ProbeError;

/// Header window read from the beginning of an audio file (64 KiB).
pub const AUDIO_HEAD_BYTES: usize = 64 * 1024;
/// Tail window read from the end of an OGG file for `granule_position` (64 KiB).
pub const AUDIO_TAIL_BYTES: usize = 64 * 1024;

const MAX_META_BLOCKS: usize = 256;
const MAX_TAG_BLOCK_BYTES: u64 = 1024 * 1024;
const MAX_VORBIS_COMMENTS: usize = 1024;
const MAX_ID3_FRAMES: usize = 512;

/// Native audio probe metadata extracted without spawning `ffprobe`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioProbeMeta {
    pub container: String,
    pub codec: String,
    pub sample_rate: Option<u32>,
    pub channels: Option<u8>,
    pub bits_per_sample: Option<u8>,
    pub duration_ms: Option<i64>,
    pub bit_rate: Option<u64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub isrc: Option<String>,
    pub mb_recording_id: Option<String>,
    pub mb_release_id: Option<String>,
    pub has_embedded_cover: bool,
    pub cover_offset: Option<u64>,
    pub cover_len: Option<u64>,
}

type ReadAtFn<'a> = &'a dyn Fn(u64, usize) -> Option<Vec<u8>>;

/// Read-only probe for a single audio file using `64 KiB` head + targeted
/// `pread` jumps (O(1) skip for embedded artwork payloads).
pub fn probe_audio_path(path: &Path) -> Result<AudioProbeMeta, ProbeError> {
    let file = File::open(path).map_err(|err| ProbeError::Io(err.to_string()))?;
    let file_size = file.metadata().map_err(|err| ProbeError::Io(err.to_string()))?.len();
    let head_len = usize::try_from(file_size.min(AUDIO_HEAD_BYTES as u64)).unwrap_or(0);
    let head = read_exact_at(&file, 0, head_len)
        .ok_or_else(|| ProbeError::Io("failed to read audio header".to_owned()))?;
    let reader = |offset: u64, len: usize| -> Option<Vec<u8>> {
        if offset >= file_size {
            return None;
        }
        let take = len.min(usize::try_from(file_size - offset).unwrap_or(usize::MAX));
        (take > 0).then(|| read_exact_at(&file, offset, take)).flatten()
    };
    probe_audio_internal(&head, None, file_size, Some(&reader)).ok_or_else(|| {
        ProbeError::Parse("unsupported or unrecognized audio container header".to_owned())
    })
}

/// Pure in-memory audio probe over pre-read `head` (and optional `tail`) slices.
#[must_use]
pub fn probe_audio_bytes(head: &[u8], tail: Option<&[u8]>, file_size: u64) -> Option<AudioProbeMeta> {
    probe_audio_internal(head, tail, file_size, None)
}

fn probe_audio_internal(
    head: &[u8],
    tail: Option<&[u8]>,
    file_size: u64,
    read_at: Option<ReadAtFn<'_>>,
) -> Option<AudioProbeMeta> {
    if head.starts_with(b"fLaC") {
        parse_flac(head, file_size, read_at)
    } else if head.len() >= 12 && head.get(0..4) == Some(b"RIFF") && head.get(8..12) == Some(b"WAVE") {
        parse_wav(head, read_at)
    } else if head.starts_with(b"OggS") {
        parse_ogg(head, tail, file_size, read_at)
    } else if head.starts_with(b"ID3") || find_mpeg_frame(head, 0).is_some() {
        parse_mp3(head, file_size, read_at)
    } else {
        None
    }
}

#[cfg(unix)]
fn read_exact_at(file: &File, offset: u64, len: usize) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt as _;
    let mut buf = vec![0u8; len];
    let mut done = 0usize;
    while done < len {
        match file.read_at(&mut buf[done..], offset.saturating_add(done as u64)) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    buf.truncate(done);
    Some(buf)
}

#[cfg(not(unix))]
fn read_exact_at(_file: &File, _offset: u64, _len: usize) -> Option<Vec<u8>> {
    None
}

fn fetch_slice(head: &[u8], read_at: Option<ReadAtFn<'_>>, offset: u64, len: usize) -> Option<Vec<u8>> {
    if let Ok(s) = usize::try_from(offset)
        && let Some(end) = s.checked_add(len)
        && let Some(slice) = head.get(s..end)
    {
        return Some(slice.to_vec());
    }
    read_at.and_then(|r| r(offset, len))
}

fn u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}
fn u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}
fn i64_le(b: &[u8], off: usize) -> Option<i64> {
    let s = b.get(off..off.checked_add(8)?)?;
    Some(i64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn clean_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
fn parse_index_tag(raw: &str) -> Option<u32> {
    raw.split('/').next()?.trim().parse::<u32>().ok().filter(|&n| n > 0)
}
fn parse_year_tag(raw: &str) -> Option<i32> {
    let prefix = raw.trim().get(0..4)?;
    prefix.bytes().all(|b| b.is_ascii_digit()).then(|| prefix.parse::<i32>().ok()).flatten().filter(|&y| (1000..=2999).contains(&y))
}
fn duration_ms_from_ratio(num: u128, denom: u128) -> Option<i64> {
    (denom > 0 && num > 0).then(|| i64::try_from(num / denom).ok().filter(|&ms| ms > 0)).flatten()
}
fn bitrate_from_size_and_duration(size_bytes: u64, duration_ms: i64) -> Option<u64> {
    if size_bytes == 0 || duration_ms <= 0 {
        return None;
    }
    let dur = u128::from(duration_ms.cast_unsigned());
    u64::try_from(u128::from(size_bytes).saturating_mul(8_000) / dur).ok().filter(|&b| b > 0)
}

fn apply_vorbis_comments(data: &[u8], meta: &mut AudioProbeMeta) {
    let Some(vendor_len) = u32_le(data, 0).and_then(|v| usize::try_from(v).ok()) else { return };
    let Some(mut pos) = 4usize.checked_add(vendor_len) else { return };
    let Some(count) = u32_le(data, pos).and_then(|v| usize::try_from(v).ok()) else { return };
    pos = pos.saturating_add(4);

    for _ in 0..count.min(MAX_VORBIS_COMMENTS) {
        let Some(len) = u32_le(data, pos).and_then(|v| usize::try_from(v).ok()) else { break };
        let Some(start) = pos.checked_add(4) else { break };
        let Some(end) = start.checked_add(len) else { break };
        let Some(entry_bytes) = data.get(start..end) else { break };
        pos = end;
        let Ok(entry) = std::str::from_utf8(entry_bytes) else { continue };
        let Some((key, val)) = entry.split_once('=') else { continue };
        let Some(clean) = clean_value(val) else { continue };
        match key.trim().to_ascii_uppercase().as_str() {
            "TITLE" if meta.title.is_none() => meta.title = Some(clean),
            "ARTIST" if meta.artist.is_none() => meta.artist = Some(clean),
            "ALBUMARTIST" | "ALBUM ARTIST" if meta.album_artist.is_none() => meta.album_artist = Some(clean),
            "ALBUM" if meta.album.is_none() => meta.album = Some(clean),
            "TRACKNUMBER" if meta.track_no.is_none() => meta.track_no = parse_index_tag(&clean),
            "DISCNUMBER" if meta.disc_no.is_none() => meta.disc_no = parse_index_tag(&clean),
            "DATE" | "YEAR" if meta.year.is_none() => meta.year = parse_year_tag(&clean),
            "ISRC" if meta.isrc.is_none() => meta.isrc = Some(clean),
            "MUSICBRAINZ_TRACKID" if meta.mb_recording_id.is_none() => meta.mb_recording_id = Some(clean),
            "MUSICBRAINZ_ALBUMID" if meta.mb_release_id.is_none() => meta.mb_release_id = Some(clean),
            _ => {}
        }
    }
}

fn parse_flac(head: &[u8], file_size: u64, read_at: Option<ReadAtFn<'_>>) -> Option<AudioProbeMeta> {
    if !head.starts_with(b"fLaC") {
        return None;
    }
    let mut meta = AudioProbeMeta {
        container: "flac".to_owned(),
        codec: "flac".to_owned(),
        ..AudioProbeMeta::default()
    };
    let (mut offset, mut saw_streaminfo) = (4u64, false);
    for _ in 0..MAX_META_BLOCKS {
        let hdr = fetch_slice(head, read_at, offset, 4)?;
        let is_last = (hdr[0] & 0x80) != 0;
        let block_type = hdr[0] & 0x7F;
        let block_len = u64::from(u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]));
        let payload_start = offset.checked_add(4)?;
        let next_offset = payload_start.checked_add(block_len)?;
        match block_type {
            0 if block_len >= 18 => {
                if let Some(p) = fetch_slice(head, read_at, payload_start, 34.min(block_len as usize))
                    && p.len() >= 18
                {
                    let sr = (u32::from(p[10]) << 12) | (u32::from(p[11]) << 4) | (u32::from(p[12]) >> 4);
                    let total_samples = (u64::from(p[13] & 0x0F) << 32)
                        | u64::from(u32::from_be_bytes([p[14], p[15], p[16], p[17]]));
                    meta.sample_rate = (sr > 0).then_some(sr);
                    meta.channels = Some(((p[12] >> 1) & 0x07) + 1);
                    meta.bits_per_sample = Some((((p[12] & 0x01) << 4) | (p[13] >> 4)) + 1);
                    if sr > 0 && total_samples > 0 {
                        meta.duration_ms = duration_ms_from_ratio(
                            u128::from(total_samples).saturating_mul(1000),
                            u128::from(sr),
                        );
                    }
                    saw_streaminfo = true;
                }
            }
            4 if block_len <= MAX_TAG_BLOCK_BYTES => {
                if let Ok(len) = usize::try_from(block_len)
                    && let Some(p) = fetch_slice(head, read_at, payload_start, len)
                {
                    apply_vorbis_comments(&p, &mut meta);
                }
            }
            // O(1) skip: record PICTURE payload offset and length without reading image bytes.
            6 if !meta.has_embedded_cover && block_len > 0 => {
                meta.has_embedded_cover = true;
                meta.cover_offset = Some(payload_start);
                meta.cover_len = Some(block_len);
            }
            _ => {}
        }
        if is_last || (file_size > 0 && next_offset > file_size) {
            break;
        }
        offset = next_offset;
    }
    if !saw_streaminfo {
        return None;
    }
    if let Some(dur) = meta.duration_ms {
        meta.bit_rate = bitrate_from_size_and_duration(file_size, dur);
    }
    Some(meta)
}

fn parse_wav(head: &[u8], read_at: Option<ReadAtFn<'_>>) -> Option<AudioProbeMeta> {
    if head.len() < 12 || head.get(0..4) != Some(b"RIFF") || head.get(8..12) != Some(b"WAVE") {
        return None;
    }
    let mut meta = AudioProbeMeta {
        container: "wav".to_owned(),
        codec: "pcm".to_owned(),
        ..AudioProbeMeta::default()
    };
    let (mut offset, mut byte_rate, mut data_size, mut saw_fmt) = (12u64, 0u32, None, false);
    for _ in 0..MAX_META_BLOCKS {
        let Some(hdr) = fetch_slice(head, read_at, offset, 8) else { break };
        let chunk_size = u64::from(u32_le(&hdr, 4)?);
        let payload_start = offset.checked_add(8)?;
        let next_offset = payload_start.checked_add(chunk_size.checked_add(chunk_size & 1)?)?;
        if &hdr[0..4] == b"fmt " && chunk_size >= 16 {
            if let Some(p) = fetch_slice(head, read_at, payload_start, 16)
                && let (Some(fmt), Some(ch), Some(sr), Some(br), Some(bps)) =
                    (u16_le(&p, 0), u16_le(&p, 2), u32_le(&p, 4), u32_le(&p, 8), u16_le(&p, 14))
            {
                meta.codec = match fmt {
                    1 | 0xFFFE => "pcm",
                    3 if bps == 32 => "pcm_f32le",
                    3 => "pcm_float",
                    _ => "wav",
                }
                .to_owned();
                byte_rate = br;
                meta.channels = u8::try_from(ch).ok().filter(|&c| c > 0);
                meta.sample_rate = (sr > 0).then_some(sr);
                meta.bits_per_sample = u8::try_from(bps).ok().filter(|&b| b > 0);
                meta.bit_rate = (br > 0).then_some(u64::from(br).saturating_mul(8));
                saw_fmt = true;
            }
        } else if &hdr[0..4] == b"data" {
            data_size = Some(chunk_size);
            if saw_fmt {
                break;
            }
        }
        if next_offset <= offset {
            break;
        }
        offset = next_offset;
    }
    if !saw_fmt {
        return None;
    }
    if let Some(bytes) = data_size
        && byte_rate > 0
    {
        meta.duration_ms =
            duration_ms_from_ratio(u128::from(bytes).saturating_mul(1000), u128::from(byte_rate));
    }
    Some(meta)
}

struct OggPage<'a> {
    header_type: u8,
    serial: u32,
    body: &'a [u8],
    next_offset: usize,
}

fn parse_ogg_page(buf: &[u8], start: usize) -> Option<OggPage<'_>> {
    let hdr = buf.get(start..start.checked_add(27)?)?;
    if &hdr[0..4] != b"OggS" || hdr[4] != 0 {
        return None;
    }
    let serial = u32_le(hdr, 14)?;
    let seg_start = start.checked_add(27)?;
    let seg_end = seg_start.checked_add(usize::from(hdr[26]))?;
    let body_len = buf.get(seg_start..seg_end)?.iter().fold(0usize, |acc, &b| acc + usize::from(b));
    let body_end = seg_end.checked_add(body_len)?;
    Some(OggPage {
        header_type: hdr[5],
        serial,
        body: buf.get(seg_end..body_end)?,
        next_offset: body_end,
    })
}

fn last_ogg_granule(tail: &[u8], expected_serial: u32) -> Option<i64> {
    if tail.len() < 27 {
        return None;
    }
    let mut best = None;
    let mut i = tail.len() - 27;
    loop {
        if tail.get(i..i + 4) == Some(b"OggS")
            && tail.get(i + 4) == Some(&0)
            && let (Some(serial), Some(granule)) = (u32_le(tail, i + 14), i64_le(tail, i + 6))
            && granule > 0
        {
            if serial == expected_serial {
                return Some(granule);
            }
            best.get_or_insert(granule);
        }
        if i == 0 {
            break;
        }
        i -= 1;
    }
    best
}

fn parse_ogg(
    head: &[u8],
    tail: Option<&[u8]>,
    file_size: u64,
    read_at: Option<ReadAtFn<'_>>,
) -> Option<AudioProbeMeta> {
    let first = parse_ogg_page(head, 0)?;
    let mut meta = AudioProbeMeta { container: "ogg".to_owned(), ..AudioProbeMeta::default() };
    let (granule_rate, pre_skip, nominal_bitrate) =
        if first.body.starts_with(b"OpusHead") && first.body.len() >= 19 {
            meta.codec = "opus".to_owned();
            meta.channels = Some(first.body[9]);
            meta.sample_rate = Some(48_000);
            (48_000u32, u16_le(first.body, 10).unwrap_or(0), None)
        } else if first.body.starts_with(b"\x01vorbis") && first.body.len() >= 30 {
            let sr = u32_le(first.body, 12).unwrap_or(0);
            let br = u32_le(first.body, 20).unwrap_or(0);
            meta.codec = "vorbis".to_owned();
            meta.channels = Some(first.body[11]);
            meta.sample_rate = (sr > 0).then_some(sr);
            (sr, 0u16, (br > 0).then_some(u64::from(br)))
        } else {
            return None;
        };

    let (mut tag_buf, mut pos) = (Vec::new(), first.next_offset);
    for _ in 0..8 {
        let Some(page) = parse_ogg_page(head, pos) else { break };
        if page.serial == first.serial {
            let is_cont = (page.header_type & 0x01) != 0;
            if tag_buf.is_empty() && !is_cont {
                if page.body.starts_with(b"OpusTags") || page.body.starts_with(b"\x03vorbis") {
                    tag_buf.extend_from_slice(page.body);
                } else {
                    break;
                }
            } else if !tag_buf.is_empty() && is_cont {
                let take = (MAX_TAG_BLOCK_BYTES as usize).saturating_sub(tag_buf.len()).min(page.body.len());
                tag_buf.extend_from_slice(&page.body[..take]);
            } else if !tag_buf.is_empty() {
                break;
            }
        }
        pos = page.next_offset;
    }
    if let Some(c) = tag_buf.strip_prefix(b"OpusTags").or_else(|| tag_buf.strip_prefix(b"\x03vorbis")) {
        apply_vorbis_comments(c, &mut meta);
    }
    let owned_tail = if tail.is_none()
        && let Some(r) = read_at
    {
        let start = file_size.saturating_sub(AUDIO_TAIL_BYTES as u64);
        let len = usize::try_from(file_size.saturating_sub(start)).unwrap_or(0);
        (len > 0).then(|| r(start, len)).flatten()
    } else {
        None
    };
    let tail_slice = tail.or(owned_tail.as_deref()).unwrap_or(head);
    if granule_rate > 0
        && let Some(granule) = last_ogg_granule(tail_slice, first.serial)
    {
        let eff = if meta.codec == "opus" { granule.saturating_sub(i64::from(pre_skip)) } else { granule };
        if eff > 0 {
            meta.duration_ms = duration_ms_from_ratio(
                u128::from(eff.cast_unsigned()).saturating_mul(1000),
                u128::from(granule_rate),
            );
        }
    }
    meta.bit_rate = meta
        .duration_ms
        .and_then(|dur| bitrate_from_size_and_duration(file_size, dur))
        .or(nominal_bitrate);
    Some(meta)
}

fn synchsafe_u32(b: &[u8]) -> Option<u32> {
    if b.len() < 4 || b[0..4].iter().any(|&x| x > 0x7F) {
        return None;
    }
    Some((u32::from(b[0]) << 21) | (u32::from(b[1]) << 14) | (u32::from(b[2]) << 7) | u32::from(b[3]))
}

fn decode_utf16(bytes: &[u8], be: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for p in bytes.chunks_exact(2) {
        let u = if be { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) };
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

fn decode_id3_text(encoding: u8, bytes: &[u8]) -> Option<String> {
    let text = match encoding {
        0 => bytes.iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect(),
        1 if bytes.starts_with(&[0xFE, 0xFF]) => decode_utf16(&bytes[2..], true),
        1 if bytes.starts_with(&[0xFF, 0xFE]) => decode_utf16(&bytes[2..], false),
        1 => decode_utf16(bytes, false),
        2 => decode_utf16(bytes, true),
        3 => {
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        }
        _ => return None,
    };
    clean_value(&text)
}

fn parse_id3v2(head: &[u8], meta: &mut AudioProbeMeta) -> u64 {
    if head.len() < 10 || !head.starts_with(b"ID3") {
        return 0;
    }
    let (major, flags) = (head[3], head[5]);
    let Some(tag_size) = synchsafe_u32(&head[6..10]).map(u64::from) else { return 0 };
    let audio_start = 10u64.saturating_add(tag_size).saturating_add(if (flags & 0x10) != 0 { 10 } else { 0 });
    if major != 3 && major != 4 {
        return audio_start;
    }
    let mut pos = 10usize;
    let tag_end = usize::try_from(10u64.saturating_add(tag_size)).unwrap_or(head.len()).min(head.len());
    if (flags & 0x40) != 0
        && let Some(ext) = head.get(pos..pos.saturating_add(4))
    {
        let ext_len = if major == 4 {
            synchsafe_u32(ext).unwrap_or(0) as usize
        } else {
            u32::from_be_bytes([ext[0], ext[1], ext[2], ext[3]]) as usize + 4
        };
        pos = pos.saturating_add(ext_len);
    }
    for _ in 0..MAX_ID3_FRAMES {
        let Some(hdr) = head.get(pos..pos.saturating_add(10)).filter(|_| pos.saturating_add(10) <= tag_end) else {
            break;
        };
        if hdr[0] == 0 {
            break;
        }
        let frame_size = if major == 4 {
            match synchsafe_u32(&hdr[4..8]) { Some(s) => u64::from(s), None => break }
        } else {
            u64::from(u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]))
        };
        let payload_offset = pos.saturating_add(10);
        if &hdr[0..4] == b"APIC" {
            // Skip APIC payload completely; record only offset and length.
            if !meta.has_embedded_cover && frame_size > 0 {
                meta.has_embedded_cover = true;
                meta.cover_offset = Some(payload_offset as u64);
                meta.cover_len = Some(frame_size);
            }
        } else if let Ok(size) = usize::try_from(frame_size)
            && let Some(end) = payload_offset.checked_add(size)
            && end <= tag_end
            && let Some(payload) = head.get(payload_offset..end)
            && !payload.is_empty()
        {
            apply_id3_frame(&hdr[0..4], payload, meta);
        }
        let Some(next) = payload_offset.checked_add(usize::try_from(frame_size).unwrap_or(usize::MAX)) else {
            break;
        };
        pos = next;
    }
    audio_start
}

fn apply_id3_frame(id: &[u8], payload: &[u8], meta: &mut AudioProbeMeta) {
    let (enc, body) = (payload[0], &payload[1..]);
    if id == b"TXXX" {
        let sep = match enc {
            1 | 2 => body.chunks_exact(2).position(|p| p == [0, 0]).map(|i| (i * 2, 2)),
            _ => body.iter().position(|&b| b == 0).map(|i| (i, 1)),
        };
        if let Some((idx, width)) = sep
            && let Some(desc) = decode_id3_text(enc, &body[..idx])
            && let Some(val) = decode_id3_text(enc, &body[idx + width..])
        {
            match desc.to_ascii_lowercase().as_str() {
                "musicbrainz track id" if meta.mb_recording_id.is_none() => meta.mb_recording_id = Some(val),
                "musicbrainz album id" if meta.mb_release_id.is_none() => meta.mb_release_id = Some(val),
                _ => {}
            }
        }
        return;
    }
    let Some(val) = decode_id3_text(enc, body) else { return };
    match id {
        b"TIT2" if meta.title.is_none() => meta.title = Some(val),
        b"TPE1" if meta.artist.is_none() => meta.artist = Some(val),
        b"TPE2" if meta.album_artist.is_none() => meta.album_artist = Some(val),
        b"TALB" if meta.album.is_none() => meta.album = Some(val),
        b"TRCK" if meta.track_no.is_none() => meta.track_no = parse_index_tag(&val),
        b"TPOS" if meta.disc_no.is_none() => meta.disc_no = parse_index_tag(&val),
        b"TYER" | b"TDRC" if meta.year.is_none() => meta.year = parse_year_tag(&val),
        b"TSRC" if meta.isrc.is_none() => meta.isrc = Some(val),
        _ => {}
    }
}

struct MpegFrame {
    offset: usize,
    sample_rate: u32,
    bit_rate_bps: u64,
    channels: u8,
    samples_per_frame: u32,
    side_info_bytes: usize,
    frame_len: usize,
}

fn decode_mpeg_header(b: &[u8], offset: usize) -> Option<MpegFrame> {
    if b.len() < 4 || b[0] != 0xFF || (b[1] & 0xE0) != 0xE0 {
        return None;
    }
    let (ver, layer) = ((b[1] >> 3) & 0x03, (b[1] >> 1) & 0x03);
    let (br_idx, sr_idx) = (usize::from((b[2] >> 4) & 0x0F), usize::from((b[2] >> 2) & 0x03));
    let padding = usize::from((b[2] >> 1) & 0x01);
    if ver == 1 || layer == 0 || br_idx == 0 || br_idx == 15 || sr_idx == 3 {
        return None;
    }
    let sample_rate = match ver {
        3 => [44_100, 48_000, 32_000],
        2 => [22_050, 24_000, 16_000],
        _ => [11_025, 12_000, 8_000],
    }[sr_idx];
    let kbps: u32 = match (ver == 3, layer) {
        (true, 3) => [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448][br_idx],
        (true, 2) => [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384][br_idx],
        (true, 1) => [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320][br_idx],
        (false, 3) => [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256][br_idx],
        (false, _) => [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][br_idx],
    };
    let bit_rate_bps = u64::from(kbps) * 1_000;
    let channels = if ((b[3] >> 6) & 0x03) == 3 { 1 } else { 2 };
    let samples_per_frame = match (ver == 3, layer) {
        (_, 3) => 384,
        (_, 2) | (true, 1) => 1152,
        _ => 576,
    };
    let side_info_bytes = match (ver == 3, channels) {
        (true, 1) => 17,
        (true, _) => 32,
        (false, 1) => 9,
        (false, _) => 17,
    };
    let br_usize = usize::try_from(bit_rate_bps).unwrap_or(0);
    let frame_len = if layer == 3 {
        ((12 * br_usize) / sample_rate as usize + padding) * 4
    } else {
        let coef = if ver == 3 || layer == 2 { 144 } else { 72 };
        (coef * br_usize) / sample_rate as usize + padding
    };
    Some(MpegFrame { offset, sample_rate, bit_rate_bps, channels, samples_per_frame, side_info_bytes, frame_len })
}

fn find_mpeg_frame(buf: &[u8], start: usize) -> Option<MpegFrame> {
    let mut i = start;
    while i.saturating_add(4) <= buf.len() {
        if let Some(frame) = decode_mpeg_header(&buf[i..], i) {
            let xing_pos = i + 4 + frame.side_info_bytes;
            let has_xing = matches!(buf.get(xing_pos..xing_pos.saturating_add(4)), Some(b"Xing" | b"Info"));
            let has_vbri = buf.get(i.saturating_add(36)..i.saturating_add(40)) == Some(b"VBRI");
            let next_valid = i
                .checked_add(frame.frame_len)
                .and_then(|p| buf.get(p..p.checked_add(4)?))
                .is_some_and(|hdr| decode_mpeg_header(hdr, 0).is_some());
            if has_xing || has_vbri || next_valid {
                return Some(frame);
            }
        }
        i += 1;
    }
    None
}

fn parse_mp3(head: &[u8], file_size: u64, read_at: Option<ReadAtFn<'_>>) -> Option<AudioProbeMeta> {
    let mut meta = AudioProbeMeta {
        container: "mp3".to_owned(),
        codec: "mp3".to_owned(),
        ..AudioProbeMeta::default()
    };
    let audio_start = parse_id3v2(head, &mut meta);
    let frame_buf = if let Ok(s) = usize::try_from(audio_start)
        && s < head.len()
    {
        head[s..].to_vec()
    } else if let Some(r) = read_at {
        r(audio_start, 4096)?
    } else {
        return None;
    };
    let frame = find_mpeg_frame(&frame_buf, 0)?;
    meta.sample_rate = Some(frame.sample_rate);
    meta.channels = Some(frame.channels);
    meta.bit_rate = Some(frame.bit_rate_bps);
    let audio_bytes = file_size.saturating_sub(audio_start.saturating_add(frame.offset as u64));
    let xing_pos = frame.offset + 4 + frame.side_info_bytes;
    let vbri_pos = frame.offset + 36;
    let vbr_frames = if matches!(frame_buf.get(xing_pos..xing_pos + 4), Some(b"Xing" | b"Info"))
        && u32_be(&frame_buf, xing_pos + 4).is_some_and(|f| (f & 0x01) != 0)
    {
        u32_be(&frame_buf, xing_pos + 8)
    } else if frame_buf.get(vbri_pos..vbri_pos + 4) == Some(b"VBRI") {
        u32_be(&frame_buf, vbri_pos + 14)
    } else {
        None
    };
    if let Some(frames) = vbr_frames {
        meta.duration_ms = duration_ms_from_ratio(
            u128::from(frames).saturating_mul(u128::from(frame.samples_per_frame)).saturating_mul(1000),
            u128::from(frame.sample_rate),
        );
        if let Some(dur) = meta.duration_ms {
            meta.bit_rate = bitrate_from_size_and_duration(audio_bytes, dur).or(meta.bit_rate);
        }
    } else if frame.bit_rate_bps > 0 && audio_bytes > 0 {
        meta.duration_ms = duration_ms_from_ratio(
            u128::from(audio_bytes).saturating_mul(8_000),
            u128::from(frame.bit_rate_bps),
        );
    }
    Some(meta)
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
