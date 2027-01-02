//! MPEG audio frame header decoding and MP3 duration probing (CBR, Xing/Info, VBRI).

use super::{
    AudioProbeMeta, ReadAtFn, bitrate_from_size_and_duration, duration_ms_from_ratio,
    id3::parse_id3v2, u32_be,
};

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
    let (br_idx, sr_idx) = (
        usize::from((b[2] >> 4) & 0x0F),
        usize::from((b[2] >> 2) & 0x03),
    );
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
        (true, 3) => [
            0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
        ][br_idx],
        (true, 2) => [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ][br_idx],
        (true, 1) => [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ][br_idx],
        // `layer == 0` returned above and `layer` is masked to `0..=3`, so only
        // `layer == 1` reaches this arm; it keeps the match exhaustive for u8.
        (true, _) => [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ][br_idx],
        (false, 3) => [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
        ][br_idx],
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
    Some(MpegFrame {
        offset,
        sample_rate,
        bit_rate_bps,
        channels,
        samples_per_frame,
        side_info_bytes,
        frame_len,
    })
}

fn find_mpeg_frame(buf: &[u8], start: usize) -> Option<MpegFrame> {
    let mut i = start;
    while i.saturating_add(4) <= buf.len() {
        if let Some(frame) = decode_mpeg_header(&buf[i..], i) {
            let xing_pos = i + 4 + frame.side_info_bytes;
            let has_xing = matches!(
                buf.get(xing_pos..xing_pos.saturating_add(4)),
                Some(b"Xing" | b"Info")
            );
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

pub(super) fn has_mpeg_frame(head: &[u8]) -> bool {
    find_mpeg_frame(head, 0).is_some()
}

pub(super) fn parse_mp3(
    head: &[u8],
    file_size: u64,
    read_at: Option<ReadAtFn<'_>>,
) -> Option<AudioProbeMeta> {
    let mut meta = AudioProbeMeta {
        container: "mp3".to_owned(),
        codec: "mp3".to_owned(),
        ..AudioProbeMeta::default()
    };
    let audio_start = parse_id3v2(head, read_at, &mut meta);
    let owned_buf;
    let frame_buf: &[u8] = if let Ok(s) = usize::try_from(audio_start)
        && s < head.len()
        && (head.len() - s >= 4096 || read_at.is_none())
    {
        &head[s..]
    } else {
        let r = read_at?;
        owned_buf = r(audio_start, 4096)?;
        &owned_buf
    };
    let frame = find_mpeg_frame(frame_buf, 0)?;
    meta.sample_rate = Some(frame.sample_rate);
    meta.channels = Some(frame.channels);
    meta.bit_rate = Some(frame.bit_rate_bps);
    let audio_bytes = file_size.saturating_sub(audio_start.saturating_add(frame.offset as u64));
    let xing_pos = frame.offset + 4 + frame.side_info_bytes;
    let vbri_pos = frame.offset + 36;
    let vbr_frames = if matches!(
        frame_buf.get(xing_pos..xing_pos + 4),
        Some(b"Xing" | b"Info")
    ) && u32_be(frame_buf, xing_pos + 4).is_some_and(|f| (f & 0x01) != 0)
    {
        u32_be(frame_buf, xing_pos + 8)
    } else if frame_buf.get(vbri_pos..vbri_pos + 4) == Some(b"VBRI") {
        u32_be(frame_buf, vbri_pos + 14)
    } else {
        None
    };
    if let Some(frames) = vbr_frames {
        meta.duration_ms = duration_ms_from_ratio(
            u128::from(frames)
                .saturating_mul(u128::from(frame.samples_per_frame))
                .saturating_mul(1000),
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
