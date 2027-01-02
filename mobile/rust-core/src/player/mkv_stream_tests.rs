use std::sync::Arc;

use super::*;
use crate::player::reader::MediaSource;
use crate::player::source::LocalFileSource;
use crate::player::test_support::temp_path;

fn ebml_id(id: u32) -> Vec<u8> {
    if id <= 0xFF {
        vec![id as u8]
    } else if id <= 0xFFFF {
        vec![(id >> 8) as u8, id as u8]
    } else if id <= 0xFF_FFFF {
        vec![(id >> 16) as u8, (id >> 8) as u8, id as u8]
    } else {
        id.to_be_bytes().to_vec()
    }
}

fn ebml_size(size: u64) -> Vec<u8> {
    for len in 1..=8usize {
        let max = (1u64 << (7 * len)) - 1;
        if size < max {
            let bytes = size.to_be_bytes();
            let mut out = vec![0u8; len];
            out.copy_from_slice(&bytes[8 - len..]);
            out[0] |= 1u8 << (8 - len);
            return out;
        }
    }
    vec![0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
}

const UNKNOWN: [u8; 1] = [0xFF];

fn elem(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out = ebml_id(id);
    out.extend_from_slice(&ebml_size(body.len() as u64));
    out.extend_from_slice(body);
    out
}

fn elem_unknown(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out = ebml_id(id);
    out.extend_from_slice(&UNKNOWN);
    out.extend_from_slice(body);
    out
}

fn uint_elem(id: u32, value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let first = bytes.iter().position(|byte| *byte != 0).unwrap_or(7);
    elem(id, &bytes[first..])
}

fn float_elem(id: u32, value: f64) -> Vec<u8> {
    elem(id, &value.to_be_bytes())
}

fn string_elem(id: u32, value: &str) -> Vec<u8> {
    elem(id, value.as_bytes())
}

fn simple_block(track: u8, rel_ts: i16, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![0x80 | track, (rel_ts >> 8) as u8, rel_ts as u8, flags];
    body.extend_from_slice(payload);
    elem(ID_SIMPLE_BLOCK, &body)
}

fn synthetic_mkv() -> Vec<u8> {
    let mut header = elem(0x1A45_DFA3, &[]);
    let info = elem(
        0x1549_A966,
        &[
            uint_elem(0x2AD7_B1, 1_000_000),
            float_elem(0x4489, 400.0),
        ]
        .concat(),
    );
    let audio = elem(
        0xE1,
        &[
            float_elem(0xB5, 48_000.0),
            uint_elem(0x9F, 2),
        ]
        .concat(),
    );
    let entry = elem(
        0xAE,
        &[
            uint_elem(0xD7, 1),
            uint_elem(0x83, 2),
            string_elem(0x86, "A_OPUS"),
            audio,
        ]
        .concat(),
    );
    let tracks = elem(0x1654_AE6B, &entry);

    // Block 1: Xiph lacing, 2 frames [1,2,3] and [4,5,6,7].
    let xiph_payload = [0x01, 0x03, 1, 2, 3, 4, 5, 6, 7];
    // Block 2 at +100 ticks: fixed lacing, 2 equal 4-byte frames.
    let fixed_payload = [0x01, 10, 11, 12, 13, 14, 15, 16, 17];
    // Block 3 at +200 ticks: EBML lacing sizes [2, 5, 3].
    // count=3 -> first size (unsigned 2) + one signed delta (5-2=+3 => 0xC2).
    let ebml_payload = [0x02, 0x82, 0xC2, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30];
    let cluster_body = [
        uint_elem(0xE7, 0),
        simple_block(1, 0, 0x80 | 0x02, &xiph_payload),
        simple_block(1, 100, 0x80 | 0x04, &fixed_payload),
        simple_block(1, 200, 0x80 | 0x06, &ebml_payload),
    ]
    .concat();
    let cluster = elem_unknown(ID_CLUSTER, &cluster_body);
    let segment = elem_unknown(ID_SEGMENT, &[info, tracks, cluster].concat());
    header.extend_from_slice(&segment);
    header
}

async fn open_mkv(name: &str, bytes: &[u8]) -> Result<MkvStreamDemuxer, String> {
    let path = temp_path(name);
    std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
    let source = Arc::new(MediaSource::Local(
        LocalFileSource::open(&path).map_err(|err| err.to_string())?,
    ));
    let demuxer = MkvStreamDemuxer::open(source, true, 0).await;
    let _ = std::fs::remove_file(&path);
    demuxer
}

#[test]
fn lacing_modes_unpack_expected_frames() {
    let xiph = [0x01, 0x03, 1, 2, 3, 4, 5, 6, 7];
    let frames = split_laced_frames(&xiph, 0x82).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(frames, vec![vec![1, 2, 3], vec![4, 5, 6, 7]]);

    let fixed = [0x01, 10, 11, 12, 13, 14, 15, 16, 17];
    let frames = split_laced_frames(&fixed, 0x84).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(frames, vec![vec![10, 11, 12, 13], vec![14, 15, 16, 17]]);

    let ebml = [0x02, 0x82, 0xC2, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30];
    let frames = split_laced_frames(&ebml, 0x86).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        frames,
        vec![vec![21, 22], vec![23, 24, 25, 26, 27], vec![28, 29, 30]]
    );

    let plain = [1u8, 2, 3];
    assert_eq!(
        split_laced_frames(&plain, 0x80).unwrap_or_default(),
        vec![vec![1, 2, 3]]
    );
    assert!(split_laced_frames(&[0x01, 0x03, 1], 0x82).is_err());
    assert!(split_laced_frames(&[0x01, 1, 2, 3], 0x84).is_err());
}

#[tokio::test]
async fn parses_synthetic_mkv_with_unknown_sizes_and_lacing() {
    let mut demuxer = open_mkv("mkv-synth", &synthetic_mkv())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(demuxer.tracks().len(), 1);
    assert_eq!(demuxer.tracks()[0].codec_id, "A_OPUS");
    assert_eq!(demuxer.tracks()[0].sample_rate, Some(48_000));
    assert_eq!(demuxer.tracks()[0].channels, Some(2));
    assert_eq!(demuxer.duration_ms(), 400);
    assert!(demuxer.is_audio_only());

    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        packets.push(packet);
    }
    let data: Vec<Vec<u8>> = packets.iter().map(|packet| packet.data.clone()).collect();
    assert_eq!(
        data,
        vec![
            vec![1, 2, 3],
            vec![4, 5, 6, 7],
            vec![10, 11, 12, 13],
            vec![14, 15, 16, 17],
            vec![21, 22],
            vec![23, 24, 25, 26, 27],
            vec![28, 29, 30],
        ]
    );
    let pts: Vec<i64> = packets.iter().map(|packet| packet.pts_us).collect();
    assert_eq!(
        pts,
        vec![0, 0, 100_000, 100_000, 200_000, 200_000, 200_000]
    );
    assert!(packets.iter().all(|packet| packet.kind == TrackKind::Audio));
    assert!(packets.iter().all(|packet| packet.keyframe));
    assert_eq!(packets[0].track_number, 1);

    // Cue fallback: the cluster was recorded dynamically at pts 0. Seeking to
    // 100 ms restarts the cluster and skips the earlier audio block.
    demuxer.seek(100).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    assert_eq!(packet.pts_us, 100_000);
    assert_eq!(packet.data, vec![10, 11, 12, 13]);

    demuxer.seek(1_000).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn rejects_non_mkv_input() {
    assert!(open_mkv("mkv-garbage", b"definitely not matroska").await.is_err());
    let no_segment = elem(0x1A45_DFA3, &[]);
    assert!(open_mkv("mkv-nosegment", &no_segment).await.is_err());
}
