use std::sync::Arc;

use super::*;
use crate::player::flac_bitstream::{flac_crc16, flac_crc8};
use crate::player::reader::MediaSource;
use crate::player::source::LocalFileSource;
use crate::player::test_support::temp_path;

fn utf8_number(value: u64) -> Vec<u8> {
    if value < 0x80 {
        return vec![value as u8];
    }
    let (len, prefix) = if value < 0x800 {
        (2usize, 0xC0u8)
    } else if value < 0x1_0000 {
        (3, 0xE0)
    } else if value < 0x20_0000 {
        (4, 0xF0)
    } else if value < 0x400_0000 {
        (5, 0xF8)
    } else if value < 0x8000_0000 {
        (6, 0xFC)
    } else {
        (7, 0xFE)
    };
    let mut out = vec![0u8; len];
    let mut remaining = value;
    for idx in (1..len).rev() {
        out[idx] = 0x80 | ((remaining & 0x3F) as u8);
        remaining >>= 6;
    }
    let first_bits = 7 - len;
    let mask = if first_bits == 0 {
        0
    } else {
        (1u8 << first_bits) - 1
    };
    out[0] = prefix | ((remaining as u8) & mask);
    out
}

fn streaminfo_body(
    blocksize: u16,
    sample_rate: u32,
    channels: u8,
    bps: u8,
    total_samples: u64,
) -> Vec<u8> {
    let mut body = vec![0u8; 34];
    body[0..2].copy_from_slice(&blocksize.to_be_bytes());
    body[2..4].copy_from_slice(&blocksize.to_be_bytes());
    let packed = ((u64::from(sample_rate) & 0x000F_FFFF) << 44)
        | ((u64::from(channels - 1) & 0x07) << 41)
        | ((u64::from(bps - 1) & 0x1F) << 36)
        | (total_samples & 0x0000_000F_FFFF_FFFF);
    body[10..18].copy_from_slice(&packed.to_be_bytes());
    body
}

fn constant_frame(
    blocksize_code: u8,
    number: u64,
    variable: bool,
    channels: u8,
    bps: u8,
) -> Vec<u8> {
    let mut out = Vec::new();
    let first = 0xFFF8u16 | u16::from(variable);
    out.extend_from_slice(&first.to_be_bytes());
    // rate code 0 (STREAMINFO), size code 0 (STREAMINFO), channel assignment = channels-1.
    out.push(blocksize_code << 4);
    out.push(((channels - 1) << 4) & 0xF0);
    out.extend_from_slice(&utf8_number(number));
    let crc = flac_crc8(&out);
    out.push(crc);
    // CONSTANT zero subframes: 1 zero bit + 000000 + 0 wasted + bps zero bits.
    let per_channel = ((8 + u32::from(bps)) + 7) / 8;
    out.extend(std::iter::repeat_n(0u8, per_channel as usize * usize::from(channels)));
    let crc16 = flac_crc16(&out);
    out.extend_from_slice(&crc16.to_be_bytes());
    out
}

fn flac_file(
    blocksize: u16,
    sample_rate: u32,
    channels: u8,
    bps: u8,
    total_samples: u64,
    frames: &[Vec<u8>],
    seektable: Option<&[(u64, u64)]>,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"fLaC");
    let has_seek = seektable.is_some();
    out.push(if has_seek { 0x00 } else { 0x80 });
    out.extend_from_slice(&[0x00, 0x00, 0x22]);
    out.extend_from_slice(&streaminfo_body(blocksize, sample_rate, channels, bps, total_samples));
    if let Some(points) = seektable {
        out.push(0x83);
        let len = (points.len() * 18) as u32;
        out.extend_from_slice(&[(len >> 16) as u8, (len >> 8) as u8, len as u8]);
        for &(sample, offset) in points {
            out.extend_from_slice(&sample.to_be_bytes());
            out.extend_from_slice(&offset.to_be_bytes());
            out.extend_from_slice(&blocksize.to_be_bytes());
        }
    }
    for frame in frames {
        out.extend_from_slice(frame);
    }
    out
}

async fn open_flac(name: &str, bytes: &[u8], hint_ms: i64) -> Result<FlacDemuxer, String> {
    let path = temp_path(name);
    std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
    let source = Arc::new(MediaSource::Local(
        LocalFileSource::open(&path).map_err(|err| err.to_string())?,
    ));
    let demuxer = FlacDemuxer::open(source, hint_ms).await;
    let _ = std::fs::remove_file(&path);
    demuxer
}

fn fixed_frames(count: u64) -> Vec<Vec<u8>> {
    (0..count).map(|n| constant_frame(1, n, false, 2, 16)).collect()
}

#[test]
fn crc_functions_match_standard_check_vectors() {
    assert_eq!(flac_crc8(b"123456789"), 0xF4);
    assert_eq!(flac_crc16(b"123456789"), 0xFEE8);
}

#[tokio::test]
async fn parses_streaminfo_csd_and_constant_frames() {
    let frames = fixed_frames(5);
    let bytes = flac_file(192, 44_100, 2, 16, 960, &frames, None);
    let mut demuxer = open_flac("flac-basic", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(demuxer.track().codec_id, "flac");
    assert_eq!(demuxer.track().sample_rate, Some(44_100));
    assert_eq!(demuxer.track().channels, Some(2));
    assert_eq!(demuxer.duration_ms(), 21);
    let csd = &demuxer.track().codec_private;
    assert_eq!(csd.len(), 42);
    assert_eq!(&csd[..4], b"fLaC");
    assert_csd_header(csd);
    assert_eq!(&csd[8..], streaminfo_body(192, 44_100, 2, 16, 960).as_slice());

    let mut pts = Vec::new();
    let mut lens = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        assert_eq!(packet.kind, TrackKind::Audio);
        assert!(packet.keyframe);
        pts.push(packet.pts_us);
        lens.push(packet.data.len());
        assert_eq!(packet.duration_us, 4_353);
    }
    assert_eq!(pts, vec![0, 4_353, 8_707, 13_061, 17_414]);
    assert_eq!(lens, vec![14, 14, 14, 14, 14]);
    assert_eq!(frames[0].len(), 14);
}

fn assert_csd_header(csd: &[u8]) {
    assert_eq!(csd[4], 0x80, "last metadata block flag set on csd-0");
    assert_eq!(&csd[5..8], &[0x00, 0x00, 0x22]);
}

#[tokio::test]
async fn seek_binary_searches_frames_without_seektable() {
    let frames = fixed_frames(5);
    let bytes = flac_file(192, 44_100, 2, 16, 960, &frames, None);
    let mut demuxer = open_flac("flac-seek", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    demuxer.seek(10).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    // 10 ms -> target sample 441 -> frame 2 starts at sample 384 (8707 us).
    assert_eq!(packet.pts_us, 8_707);

    demuxer.seek(20).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek to 20ms"));
    assert_eq!(packet.pts_us, 17_414);

    demuxer.seek(0).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek to 0"));
    assert_eq!(packet.pts_us, 0);

    demuxer.seek(500).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn seek_uses_seektable_offsets_when_present() {
    let frames = fixed_frames(5);
    let frame_len = frames[0].len() as u64;
    let points: Vec<(u64, u64)> = (0..5)
        .map(|n| (n * 192, n * frame_len))
        .collect();
    let bytes = flac_file(192, 44_100, 2, 16, 960, &frames, Some(&points));
    let mut demuxer = open_flac("flac-seektable", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    demuxer.seek(10).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    assert_eq!(packet.pts_us, 8_707);
    let next = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("next packet"));
    assert_eq!(next.pts_us, 13_061);
}

#[tokio::test]
async fn resyncs_after_junk_and_skips_frame_with_bad_crc16() {
    let frames = fixed_frames(5);
    let mut with_junk = Vec::new();
    for (idx, frame) in frames.iter().enumerate() {
        if idx == 2 {
            with_junk.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55]);
        }
        with_junk.extend_from_slice(frame);
    }
    let bytes = flac_file(192, 44_100, 2, 16, 960, &[with_junk], None);
    let mut demuxer = open_flac("flac-junk", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut pts = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        pts.push(packet.pts_us);
    }
    assert_eq!(pts, vec![0, 4_353, 8_707, 13_061, 17_414]);

    // Corrupt the CRC-16 of frame 2: it must be rejected and skipped.
    let mut corrupted = Vec::new();
    for (idx, frame) in frames.iter().enumerate() {
        let mut copy = frame.clone();
        if idx == 2 {
            let last = copy.len() - 1;
            copy[last] ^= 0xFF;
        }
        corrupted.extend_from_slice(&copy);
    }
    let bytes = flac_file(192, 44_100, 2, 16, 960, &[corrupted], None);
    let mut demuxer = open_flac("flac-corrupt", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut pts = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        pts.push(packet.pts_us);
    }
    assert_eq!(pts, vec![0, 4_353, 13_061, 17_414]);
}

#[tokio::test]
async fn handles_variable_blocking_and_truncated_tail() {
    let frames = vec![
        constant_frame(1, 0, true, 2, 16),
        constant_frame(1, 192, true, 2, 16),
        constant_frame(1, 384, true, 2, 16),
    ];
    let mut bytes = flac_file(192, 44_100, 2, 16, 576, &frames, None);
    bytes.extend_from_slice(&[0xFF, 0xF8, 0x12, 0x00, 0x00]);
    let mut demuxer = open_flac("flac-variable", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut pts = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        pts.push(packet.pts_us);
    }
    assert_eq!(pts, vec![0, 4_353, 8_707]);

    demuxer.seek(10).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    assert_eq!(packet.pts_us, 8_707);
}

#[tokio::test]
async fn rejects_missing_streaminfo_and_wrong_magic() {
    assert!(open_flac("flac-badmagic", b"not flac at all", 0).await.is_err());
    let mut bad = Vec::new();
    bad.extend_from_slice(b"fLaC");
    bad.extend_from_slice(&[0x80, 0x00, 0x00, 0x00]);
    assert!(open_flac("flac-nostreaminfo", &bad, 0).await.is_err());

    // Empty FLAC stream (STREAMINFO with zero samples) opens with hint duration.
    let empty = flac_file(4096, 48_000, 2, 16, 0, &[], None);
    let demuxer = open_flac("flac-empty", &empty, 1_500)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(demuxer.duration_ms(), 1_500);
}
