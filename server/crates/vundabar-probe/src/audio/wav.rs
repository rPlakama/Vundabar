//! RIFF/WAVE header probing (`fmt ` and `data` chunks).

use super::{
    AudioProbeMeta, MAX_META_BLOCKS, ReadAtFn, duration_ms_from_ratio, fetch_slice, u16_le, u32_le,
};

pub(super) fn parse_wav(head: &[u8], read_at: Option<ReadAtFn<'_>>) -> Option<AudioProbeMeta> {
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
        let Some(hdr) = fetch_slice(head, read_at, offset, 8) else {
            break;
        };
        let chunk_size = u64::from(u32_le(&hdr, 4)?);
        let payload_start = offset.checked_add(8)?;
        let next_offset = payload_start.checked_add(chunk_size.checked_add(chunk_size & 1)?)?;
        if &hdr[0..4] == b"fmt " && chunk_size >= 16 {
            if let Some(p) = fetch_slice(head, read_at, payload_start, 16)
                && let (Some(fmt), Some(ch), Some(sr), Some(br), Some(bps)) = (
                    u16_le(&p, 0),
                    u16_le(&p, 2),
                    u32_le(&p, 4),
                    u32_le(&p, 8),
                    u16_le(&p, 14),
                )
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
        meta.duration_ms = duration_ms_from_ratio(
            u128::from(bytes).saturating_mul(1000),
            u128::from(byte_rate),
        );
    }
    Some(meta)
}
