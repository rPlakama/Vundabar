//! OGG page framing and Opus/Vorbis identification/tag probing.

use super::{
    AUDIO_TAIL_BYTES, AudioProbeMeta, MAX_TAG_BLOCK_BYTES, ReadAtFn, apply_vorbis_comments,
    bitrate_from_size_and_duration, duration_ms_from_ratio, i64_le, u16_le, u32_le,
};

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
    let body_len = buf
        .get(seg_start..seg_end)?
        .iter()
        .fold(0usize, |acc, &b| acc + usize::from(b));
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
            && tail.get(i + 5).is_some_and(|&ht| ht <= 0x07)
            && parse_ogg_page(tail, i).is_some()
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

pub(super) fn parse_ogg(
    head: &[u8],
    tail: Option<&[u8]>,
    file_size: u64,
    read_at: Option<ReadAtFn<'_>>,
) -> Option<AudioProbeMeta> {
    let first = parse_ogg_page(head, 0)?;
    let mut meta = AudioProbeMeta {
        container: "ogg".to_owned(),
        ..AudioProbeMeta::default()
    };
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
        let Some(page) = parse_ogg_page(head, pos) else {
            break;
        };
        if page.serial == first.serial {
            let is_cont = (page.header_type & 0x01) != 0;
            if tag_buf.is_empty() && !is_cont {
                if page.body.starts_with(b"OpusTags") || page.body.starts_with(b"\x03vorbis") {
                    tag_buf.extend_from_slice(page.body);
                } else {
                    break;
                }
            } else if !tag_buf.is_empty() && is_cont {
                let take = (MAX_TAG_BLOCK_BYTES as usize)
                    .saturating_sub(tag_buf.len())
                    .min(page.body.len());
                tag_buf.extend_from_slice(&page.body[..take]);
            } else if !tag_buf.is_empty() {
                break;
            }
        }
        pos = page.next_offset;
    }
    if let Some(c) = tag_buf
        .strip_prefix(b"OpusTags")
        .or_else(|| tag_buf.strip_prefix(b"\x03vorbis"))
    {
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
        let eff = if meta.codec == "opus" {
            granule.saturating_sub(i64::from(pre_skip))
        } else {
            granule
        };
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
