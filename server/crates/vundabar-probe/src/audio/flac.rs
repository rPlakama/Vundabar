//! FLAC metadata-block probing (`STREAMINFO`, `VORBIS_COMMENT`, `PICTURE`).

use super::{
    AudioProbeMeta, MAX_META_BLOCKS, MAX_TAG_BLOCK_BYTES, ReadAtFn, apply_vorbis_comments,
    bitrate_from_size_and_duration, duration_ms_from_ratio, fetch_slice,
};

pub(super) fn parse_flac(
    head: &[u8],
    file_size: u64,
    read_at: Option<ReadAtFn<'_>>,
) -> Option<AudioProbeMeta> {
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
        let Some(hdr) = fetch_slice(head, read_at, offset, 4).filter(|h| h.len() == 4) else {
            break;
        };
        let is_last = (hdr[0] & 0x80) != 0;
        let block_type = hdr[0] & 0x7F;
        let block_len = u64::from(u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]));
        let payload_start = offset.checked_add(4)?;
        let next_offset = payload_start.checked_add(block_len)?;
        match block_type {
            0 if block_len >= 18 => {
                if let Some(p) =
                    fetch_slice(head, read_at, payload_start, 34.min(block_len as usize))
                    && p.len() >= 18
                {
                    let sr = (u32::from(p[10]) << 12)
                        | (u32::from(p[11]) << 4)
                        | (u32::from(p[12]) >> 4);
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
