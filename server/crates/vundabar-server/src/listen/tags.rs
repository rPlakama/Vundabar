//! Minimal read-only embedded tag reader for Listen audio files.
//!
//! `vundabar_probe::audio` exposes title / artist / album / track / year /
//! MusicBrainz ids but not genres or free-form tags (its public
//! `AudioProbeMeta` has no genre field and the probe crate is outside this
//! task's write scope), so the Listen scanner extracts `GENRE` and `TAG`
//! values here from the same container headers the probe reads:
//!
//! * FLAC `VORBIS_COMMENT` blocks (`GENRE=`, `TAG=` / `TAGS=`),
//! * OGG Opus (`OpusTags`) and Vorbis (`\x03vorbis`) comment headers,
//! * MP3 ID3v2.3/2.4 `TCON` (with ID3v1 numeric genre resolution) and `TXXX`
//!   frames whose description is `GENRE`, `TAG` or `TAGS`.
//!
//! Only the first 512 KiB of a file is read, never anything is written, and
//! every parser failure degrades to "no embedded tags" — tag extraction can
//! never fail a scan. Genres feed `listen_genres`/`listen_track_genres`;
//! genres are also mirrored into `listen_tags`/`listen_track_tags` (plus
//! explicit `TAG` values) so `@tag` search browsing works in the Listen space.

use std::io::Read as _;
use std::path::Path;

/// Maximum header window inspected for embedded tags.
const TAG_READ_BYTES: u64 = 512 * 1024;
/// Upper bound on parsed genres/tags per track.
const MAX_VALUES: usize = 32;
/// Upper bound on one genre/tag value in characters.
const MAX_VALUE_CHARS: usize = 128;

/// Genres and tags extracted from one audio file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbeddedTags {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
}

/// Read-only tag extraction for one audio file. Never fails: unreadable or
/// unrecognized files yield empty tags.
#[must_use]
pub fn extract_embedded_tags(path: &Path) -> EmbeddedTags {
    let Ok(file) = std::fs::File::open(path) else {
        return EmbeddedTags::default();
    };
    let mut head = Vec::new();
    let _ = file.take(TAG_READ_BYTES).read_to_end(&mut head);
    parse_embedded_tags(&head)
}

/// Parse genre/tag values from a container header window (pure; unit-testable).
#[must_use]
pub fn parse_embedded_tags(head: &[u8]) -> EmbeddedTags {
    let mut raw: Vec<(String, String)> = Vec::new();
    if head.starts_with(b"fLaC") {
        collect_flac_comments(head, &mut raw);
    } else if head.starts_with(b"OggS") {
        collect_ogg_comments(head, &mut raw);
    } else if head.starts_with(b"ID3") {
        collect_mp3_tags(head, &mut raw);
    }
    let mut tags = EmbeddedTags::default();
    for (key, value) in raw {
        let trimmed = value.trim().trim_end_matches('\0').trim();
        if trimmed.is_empty() {
            continue;
        }
        let cleaned: String = trimmed.chars().take(MAX_VALUE_CHARS).collect();
        match key.as_str() {
            "GENRE" => push_unique(&mut tags.genres, &cleaned),
            "TAG" | "TAGS" | "VUNDABAR_TAG" => push_unique(&mut tags.tags, &cleaned),
            _ => {}
        }
    }
    tags.genres.truncate(MAX_VALUES);
    tags.tags.truncate(MAX_VALUES);
    tags
}

fn push_unique(target: &mut Vec<String>, value: &str) {
    if target.len() >= MAX_VALUES {
        return;
    }
    if !target
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        target.push(value.to_owned());
    }
}

fn u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn synchsafe_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let b = bytes.get(offset..offset.checked_add(4)?)?;
    if b.iter().any(|&value| value > 0x7F) {
        return None;
    }
    Some(
        (u32::from(b[0]) << 21)
            | (u32::from(b[1]) << 14)
            | (u32::from(b[2]) << 7)
            | u32::from(b[3]),
    )
}

/// Parse a Vorbis comment payload (`vendor_len`, vendor, count, `KEY=VALUE`…).
fn parse_vorbis_comments(payload: &[u8], out: &mut Vec<(String, String)>) {
    let Some(vendor_len) = u32_le(payload, 0).and_then(|value| usize::try_from(value).ok()) else {
        return;
    };
    let Some(mut pos) = 4usize.checked_add(vendor_len) else {
        return;
    };
    let Some(count) = u32_le(payload, pos).and_then(|value| usize::try_from(value).ok()) else {
        return;
    };
    pos = pos.saturating_add(4);
    for _ in 0..count.min(1024) {
        let Some(len) = u32_le(payload, pos).and_then(|value| usize::try_from(value).ok()) else {
            break;
        };
        let Some(start) = pos.checked_add(4) else {
            break;
        };
        let Some(end) = start.checked_add(len) else {
            break;
        };
        let Some(entry) = payload.get(start..end) else {
            break;
        };
        pos = end;
        let Ok(entry) = std::str::from_utf8(entry) else {
            continue;
        };
        if let Some((key, value)) = entry.split_once('=') {
            out.push((key.trim().to_ascii_uppercase(), value.to_owned()));
        }
    }
}

fn collect_flac_comments(head: &[u8], out: &mut Vec<(String, String)>) {
    let mut offset = 4usize;
    for _ in 0..256 {
        let Some(hdr_end) = offset.checked_add(4) else {
            break;
        };
        let Some(hdr) = head.get(offset..hdr_end) else {
            break;
        };
        let is_last = (hdr[0] & 0x80) != 0;
        let block_type = hdr[0] & 0x7F;
        let block_len = u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]) as usize;
        let payload_start = hdr_end;
        let payload_end = payload_start.saturating_add(block_len);
        if block_type == 4
            && block_len <= 1024 * 1024
            && let Some(payload) = head.get(payload_start..payload_end)
        {
            parse_vorbis_comments(payload, out);
        }
        if is_last {
            break;
        }
        offset = payload_end;
        if offset >= head.len() {
            break;
        }
    }
}

struct OggPageView<'a> {
    header_type: u8,
    serial: u32,
    body: &'a [u8],
    next_offset: usize,
}

fn parse_ogg_page(head: &[u8], start: usize) -> Option<OggPageView<'_>> {
    let hdr = head.get(start..start.checked_add(27)?)?;
    if &hdr[0..4] != b"OggS" || hdr[4] != 0 {
        return None;
    }
    let serial = u32_le(hdr, 14)?;
    let header_type = hdr[5];
    let seg_count = usize::from(*hdr.get(26)?);
    let seg_start = start.checked_add(27)?;
    let seg_end = seg_start.checked_add(seg_count)?;
    let segments = head.get(seg_start..seg_end)?;
    let body_len = segments.iter().fold(0usize, |acc, &b| acc + usize::from(b));
    let body_end = seg_end.checked_add(body_len)?;
    Some(OggPageView {
        header_type,
        serial,
        body: head.get(seg_end..body_end)?,
        next_offset: body_end,
    })
}

fn collect_ogg_comments(head: &[u8], out: &mut Vec<(String, String)>) {
    let Some(first) = parse_ogg_page(head, 0) else {
        return;
    };
    let serial = first.serial;
    let mut tag_buf: Vec<u8> = Vec::new();
    let mut pos = first.next_offset;
    for _ in 0..16 {
        let Some(page) = parse_ogg_page(head, pos) else {
            break;
        };
        pos = page.next_offset;
        if page.serial != serial {
            continue;
        }
        let is_cont = (page.header_type & 0x01) != 0;
        if tag_buf.is_empty() {
            if page.body.starts_with(b"OpusTags") {
                tag_buf.extend_from_slice(&page.body[8..]);
            } else if page.body.starts_with(b"\x03vorbis") {
                tag_buf.extend_from_slice(&page.body[7..]);
            } else if !is_cont {
                break;
            }
        } else if is_cont {
            let room = (1024 * 1024usize).saturating_sub(tag_buf.len());
            let take = room.min(page.body.len());
            tag_buf.extend_from_slice(&page.body[..take]);
        } else {
            break;
        }
    }
    if !tag_buf.is_empty() {
        parse_vorbis_comments(&tag_buf, out);
    }
}

fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let unit = if big_endian {
            u16::from_be_bytes([pair[0], pair[1]])
        } else {
            u16::from_le_bytes([pair[0], pair[1]])
        };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

fn decode_id3_text(encoding: u8, bytes: &[u8]) -> String {
    match encoding {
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
        _ => String::new(),
    }
}

/// ID3v1 genre names (indices 0..=79; the Winamp extensions are left as
/// numeric when encountered).
const ID3V1_GENRES: &[&str] = &[
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychadelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
];

fn id3v1_genre_name(index: u32) -> Option<&'static str> {
    ID3V1_GENRES.get(usize::try_from(index).ok()?).copied()
}

/// Resolve an ID3v2 `TCON` content-type string: numeric `(17)` / `17` values map
/// through the ID3v1 table, `(17)Rock` keeps the textual suffix, other text is
/// returned as-is.
fn normalize_tcon(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('(')
        && let Some((number, tail)) = rest.split_once(')')
    {
        let suffix = tail.trim();
        if !suffix.is_empty() {
            return suffix.to_owned();
        }
        if let Ok(index) = number.trim().parse::<u32>() {
            if let Some(name) = id3v1_genre_name(index) {
                return name.to_owned();
            }
            return trimmed.to_owned();
        }
    }
    if let Ok(index) = trimmed.parse::<u32>()
        && let Some(name) = id3v1_genre_name(index)
    {
        return name.to_owned();
    }
    trimmed.to_owned()
}

fn collect_mp3_tags(head: &[u8], out: &mut Vec<(String, String)>) {
    if head.len() < 10 || !head.starts_with(b"ID3") {
        return;
    }
    let major = head[3];
    let flags = head[5];
    let Some(tag_size) = synchsafe_u32(head, 6).map(|value| value as usize) else {
        return;
    };
    if major != 3 && major != 4 {
        return;
    }
    let tag_end = 10usize.saturating_add(tag_size).min(head.len());
    let mut pos = 10usize;
    if (flags & 0x40) != 0
        && let Some(ext) = head.get(pos..pos.saturating_add(4))
    {
        let ext_len = if major == 4 {
            synchsafe_u32(ext, 0).unwrap_or(0) as usize
        } else {
            u32::from_be_bytes([ext[0], ext[1], ext[2], ext[3]]) as usize + 4
        };
        pos = pos.saturating_add(ext_len);
    }
    for _ in 0..512 {
        let Some(header) = head
            .get(pos..pos.saturating_add(10))
            .filter(|_| pos.saturating_add(10) <= tag_end)
        else {
            break;
        };
        if header[0] == 0 {
            break;
        }
        let frame_size = if major == 4 {
            match synchsafe_u32(&header[4..8], 0) {
                Some(size) => size as usize,
                None => break,
            }
        } else {
            u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize
        };
        let payload_start = pos.saturating_add(10);
        let Some(payload_end) = payload_start.checked_add(frame_size) else {
            break;
        };
        if payload_end > tag_end {
            break;
        }
        if let Some(payload) = head.get(payload_start..payload_end) {
            match &header[0..4] {
                b"TCON" => {
                    if let Some((&encoding, body)) = payload.split_first() {
                        let raw = decode_id3_text(encoding, body);
                        let genre = normalize_tcon(&raw);
                        if !genre.is_empty() {
                            out.push(("GENRE".to_owned(), genre));
                        }
                    }
                }
                b"TXXX" => {
                    if let Some((&encoding, body)) = payload.split_first() {
                        let (desc, value) = split_txxx(encoding, body);
                        let key = desc.trim().to_ascii_uppercase();
                        if matches!(key.as_str(), "GENRE" | "TAG" | "TAGS") {
                            let target = if key == "GENRE" { "GENRE" } else { "TAG" };
                            out.push((target.to_owned(), value));
                        }
                    }
                }
                _ => {}
            }
        }
        pos = payload_end;
    }
}

/// Split a `TXXX` frame body into `(description, value)` for the given text
/// encoding (UTF-16 descriptions end at a 2-byte NUL).
fn split_txxx(encoding: u8, body: &[u8]) -> (String, String) {
    if encoding == 1 || encoding == 2 {
        let mut index = 0usize;
        while index + 2 <= body.len() {
            if body[index] == 0 && body[index + 1] == 0 {
                let desc = decode_id3_text(encoding, &body[..index]);
                let value = decode_id3_text(encoding, &body[index + 2..]);
                return (desc, value);
            }
            index += 2;
        }
        return (String::new(), String::new());
    }
    match body.iter().position(|&b| b == 0) {
        Some(index) => (
            decode_id3_text(encoding, &body[..index]),
            decode_id3_text(encoding, &body[index + 1..]),
        ),
        None => (String::new(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vorbis_payload(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(b"test");
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (key, value) in entries {
            let line = format!("{key}={value}");
            out.extend_from_slice(&(line.len() as u32).to_le_bytes());
            out.extend_from_slice(line.as_bytes());
        }
        out
    }

    fn flac_with_comment(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        // STREAMINFO block (type 0, length 34), not last: type byte + 3-byte len.
        out.extend_from_slice(&[0x00, 0x00, 0x00, 34]);
        out.extend_from_slice(&[0u8; 34]);
        // VORBIS_COMMENT block (type 4), last.
        let payload = vorbis_payload(entries);
        out.push(4 | 0x80);
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn flac_genre_and_tag_comments_are_parsed() {
        let head = flac_with_comment(&[
            ("GENRE", "Ambient"),
            ("genre", "Electronic"),
            ("TAG", "late-night"),
            ("TITLE", "Morning Light"),
        ]);
        let tags = parse_embedded_tags(&head);
        assert_eq!(tags.genres, vec!["Ambient", "Electronic"]);
        assert_eq!(tags.tags, vec!["late-night"]);
    }

    fn ogg_page(serial: u32, header_type: u8, body: &[u8]) -> Vec<u8> {
        let mut page = b"OggS\x00".to_vec();
        page.push(header_type);
        page.extend_from_slice(&0i64.to_le_bytes());
        page.extend_from_slice(&serial.to_le_bytes());
        page.extend_from_slice(&[0u8; 8]);
        let (mut remaining, mut segments) = (body.len(), Vec::new());
        while remaining >= 255 {
            segments.push(255u8);
            remaining -= 255;
        }
        segments.push(remaining as u8);
        page.push(segments.len() as u8);
        page.extend_from_slice(&segments);
        page.extend_from_slice(body);
        page
    }

    #[test]
    fn ogg_opus_tags_are_parsed() {
        let mut head = ogg_page(
            7,
            0x02,
            b"OpusHead\x01\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00",
        );
        let mut tags_body = b"OpusTags".to_vec();
        tags_body.extend_from_slice(&vorbis_payload(&[("GENRE", "Jazz"), ("TAGS", "focus")]));
        head.extend_from_slice(&ogg_page(7, 0x00, &tags_body));
        let tags = parse_embedded_tags(&head);
        assert_eq!(tags.genres, vec!["Jazz"]);
        assert_eq!(tags.tags, vec!["focus"]);
    }

    fn id3_frame(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut frame = id.to_vec();
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(payload);
        frame
    }

    fn id3_with_frames(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for frame in frames {
            body.extend_from_slice(frame);
        }
        let mut head = b"ID3\x03\x00\x00".to_vec();
        let size = body.len() as u32;
        head.extend_from_slice(&[
            ((size >> 21) & 0x7F) as u8,
            ((size >> 14) & 0x7F) as u8,
            ((size >> 7) & 0x7F) as u8,
            (size & 0x7F) as u8,
        ]);
        head.extend_from_slice(&body);
        head
    }

    #[test]
    fn mp3_tcon_and_txxx_are_parsed() {
        let mut tcon = vec![0u8];
        tcon.extend_from_slice(b"Alternative");
        let mut txxx = vec![0u8];
        txxx.extend_from_slice(b"GENRE\0Shoegaze");
        let mut tag = vec![0u8];
        tag.extend_from_slice(b"TAG\0night-drive");
        let head = id3_with_frames(&[
            id3_frame(b"TCON", &tcon),
            id3_frame(b"TXXX", &txxx),
            id3_frame(b"TXXX", &tag),
        ]);
        let tags = parse_embedded_tags(&head);
        assert_eq!(tags.genres, vec!["Alternative", "Shoegaze"]);
        assert_eq!(tags.tags, vec!["night-drive"]);
    }

    #[test]
    fn id3v1_numeric_genres_are_resolved() {
        assert_eq!(normalize_tcon("(17)"), "Rock");
        assert_eq!(normalize_tcon("17"), "Rock");
        assert_eq!(normalize_tcon("(17)Hard Rock"), "Hard Rock");
        assert_eq!(normalize_tcon("Shoegaze"), "Shoegaze");
        assert_eq!(normalize_tcon("(250)"), "(250)");
    }

    #[test]
    fn unknown_or_truncated_headers_yield_no_tags() {
        assert_eq!(parse_embedded_tags(&[]), EmbeddedTags::default());
        assert_eq!(
            parse_embedded_tags(b"not audio at all").genres,
            Vec::<String>::new()
        );
        assert_eq!(
            parse_embedded_tags(b"ID3\x03\x00\x00\x7f\x7f\x7f\x7f").tags,
            Vec::<String>::new()
        );
    }
}
