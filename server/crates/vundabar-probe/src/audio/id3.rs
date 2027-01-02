//! ID3v2 tag parsing for MP3 headers (text frames, `TXXX`, `APIC` offsets).

use super::{
    AudioProbeMeta, MAX_ID3_FRAMES, ReadAtFn, clean_value, fetch_slice, parse_index_tag,
    parse_year_tag,
};

fn synchsafe_u32(b: &[u8]) -> Option<u32> {
    if b.len() < 4 || b[0..4].iter().any(|&x| x > 0x7F) {
        return None;
    }
    Some(
        (u32::from(b[0]) << 21)
            | (u32::from(b[1]) << 14)
            | (u32::from(b[2]) << 7)
            | u32::from(b[3]),
    )
}

fn decode_utf16(bytes: &[u8], be: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for p in bytes.as_chunks::<2>().0 {
        let u = if be {
            u16::from_be_bytes([p[0], p[1]])
        } else {
            u16::from_le_bytes([p[0], p[1]])
        };
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

fn decode_id3_text(encoding: u8, bytes: &[u8]) -> Option<String> {
    let text = match encoding {
        0 => bytes
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| char::from(b))
            .collect(),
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

pub(super) fn parse_id3v2(
    head: &[u8],
    read_at: Option<ReadAtFn<'_>>,
    meta: &mut AudioProbeMeta,
) -> u64 {
    if head.len() < 10 || !head.starts_with(b"ID3") {
        return 0;
    }
    let (major, flags) = (head[3], head[5]);
    let Some(tag_size) = synchsafe_u32(&head[6..10]).map(u64::from) else {
        return 0;
    };
    let audio_start = 10u64
        .saturating_add(tag_size)
        .saturating_add(if (flags & 0x10) != 0 { 10 } else { 0 });
    if major != 3 && major != 4 {
        return audio_start;
    }
    let mut pos = 10u64;
    let tag_end = 10u64.saturating_add(tag_size);
    if (flags & 0x40) != 0
        && let Some(ext) = fetch_slice(head, read_at, pos, 4).filter(|b| b.len() == 4)
    {
        let ext_len = if major == 4 {
            let Some(len) = synchsafe_u32(&ext) else {
                return audio_start;
            };
            u64::from(len)
        } else {
            u64::from(u32::from_be_bytes([ext[0], ext[1], ext[2], ext[3]])).saturating_add(4)
        };
        if ext_len == 0 || pos.saturating_add(ext_len) > tag_end {
            return audio_start;
        }
        pos = pos.saturating_add(ext_len);
    }
    for _ in 0..MAX_ID3_FRAMES {
        if pos.saturating_add(10) > tag_end {
            break;
        }
        let Some(hdr) = fetch_slice(head, read_at, pos, 10).filter(|b| b.len() == 10) else {
            break;
        };
        if hdr[0] == 0 {
            break;
        }
        let frame_size = if major == 4 {
            match synchsafe_u32(&hdr[4..8]) {
                Some(s) => u64::from(s),
                None => break,
            }
        } else {
            u64::from(u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]))
        };
        let frame_flags = hdr[9];
        let payload_offset = pos.saturating_add(10);
        let Some(next) = payload_offset
            .checked_add(frame_size)
            .filter(|&end| end <= tag_end)
        else {
            break;
        };
        let dli_skip = if major == 4 && (frame_flags & 0x01) != 0 {
            4u64
        } else {
            0u64
        };
        if &hdr[0..4] == b"APIC" {
            // Skip APIC payload completely; record only offset and length.
            if !meta.has_embedded_cover && frame_size > dli_skip {
                meta.has_embedded_cover = true;
                meta.cover_offset = Some(payload_offset.saturating_add(dli_skip));
                meta.cover_len = Some(frame_size.saturating_sub(dli_skip));
            }
        } else if frame_size > dli_skip
            && frame_size <= 1024 * 1024
            && let Ok(size) = usize::try_from(frame_size - dli_skip)
            && let Some(payload) =
                fetch_slice(head, read_at, payload_offset.saturating_add(dli_skip), size)
            && payload.len() == size
            && !payload.is_empty()
        {
            apply_id3_frame(&hdr[0..4], &payload, meta);
        }
        pos = next;
    }
    audio_start
}

fn apply_id3_frame(id: &[u8], payload: &[u8], meta: &mut AudioProbeMeta) {
    let (enc, body) = (payload[0], &payload[1..]);
    if id == b"TXXX" {
        let sep = match enc {
            1 | 2 => body
                .as_chunks::<2>()
                .0
                .iter()
                .position(|p| *p == [0, 0])
                .map(|i| (i * 2, 2)),
            _ => body.iter().position(|&b| b == 0).map(|i| (i, 1)),
        };
        if let Some((idx, width)) = sep
            && let Some(desc) = decode_id3_text(enc, &body[..idx])
            && let Some(val) = decode_id3_text(enc, &body[idx + width..])
        {
            match desc.to_ascii_lowercase().as_str() {
                "musicbrainz track id" if meta.mb_recording_id.is_none() => {
                    meta.mb_recording_id = Some(val)
                }
                "musicbrainz album id" if meta.mb_release_id.is_none() => {
                    meta.mb_release_id = Some(val)
                }
                _ => {}
            }
        }
        return;
    }
    let Some(val) = decode_id3_text(enc, body) else {
        return;
    };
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
