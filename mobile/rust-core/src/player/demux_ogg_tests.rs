use std::sync::Arc;

use super::*;
use crate::player::reader::MediaSource;
use crate::player::source::LocalFileSource;
use crate::player::test_support::temp_path;

const SERIAL: u32 = 0x1234_5678;

fn opus_head(channels: u8, pre_skip: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"OpusHead");
    out.push(1);
    out.push(channels);
    out.extend_from_slice(&pre_skip.to_le_bytes());
    out.extend_from_slice(&48_000u32.to_le_bytes());
    out.extend_from_slice(&0i16.to_le_bytes());
    out.push(0);
    out
}

fn opus_tags() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"OpusTags");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

fn vorbis_ident(channels: u8, sample_rate: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x01vorbis");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.push(channels);
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.push(0xB8);
    out.push(1);
    out
}

fn vorbis_comment() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x03vorbis");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.push(1);
    out
}

fn vorbis_setup() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x05vorbis");
    out.extend_from_slice(&[0xAA; 40]);
    out
}

fn packet_segments(packets: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
    let mut segments = Vec::new();
    let mut payload = Vec::new();
    for packet in packets {
        let mut remaining = packet.len();
        let mut pos = 0usize;
        while remaining >= 255 {
            segments.push(255u8);
            payload.extend_from_slice(&packet[pos..pos + 255]);
            pos += 255;
            remaining -= 255;
        }
        segments.push(remaining as u8);
        payload.extend_from_slice(&packet[pos..]);
    }
    (segments, payload)
}

fn packet_page(header_type: u8, granule: u64, seq: u32, packets: &[Vec<u8>]) -> Vec<u8> {
    let (segments, payload) = packet_segments(packets);
    encode_page(header_type, granule, SERIAL, seq, &segments, &payload)
}

fn opus_audio_packet(tag: u8) -> Vec<u8> {
    // config 19 (CELT FB 20 ms), code 0 (one frame) => TOC 0x98, 960 samples.
    vec![0x98, tag, 0x01, 0x02]
}

async fn open_ogg(name: &str, bytes: &[u8], hint_ms: i64) -> Result<OggDemuxer, String> {
    let path = temp_path(name);
    std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
    let source = Arc::new(MediaSource::Local(
        LocalFileSource::open(&path).map_err(|err| err.to_string())?,
    ));
    let demuxer = OggDemuxer::open(source, hint_ms).await;
    let _ = std::fs::remove_file(&path);
    demuxer
}

#[tokio::test]
async fn opus_demuxes_headers_csd_packets_and_seeks_by_granule() {
    let head = opus_head(2, 312);
    let tags = opus_tags();
    let mut pages = Vec::new();
    pages.push(packet_page(0x02, 0, 0, &[head.clone()]));
    pages.push(packet_page(0x00, 0, 1, &[tags]));
    for page_idx in 0..3u32 {
        let packets: Vec<Vec<u8>> = (0..3u8)
            .map(|pkt| opus_audio_packet(page_idx as u8 * 10 + pkt))
            .collect();
        let granule = 312 + u64::from((page_idx + 1) * 3) * 960;
        let header = if page_idx == 2 { 0x04 } else { 0x00 };
        pages.push(packet_page(header, granule, 2 + page_idx, &packets));
    }
    let bytes: Vec<u8> = pages.concat();

    let mut demuxer = open_ogg("opus-basic", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(demuxer.track().codec_id, "opus");
    assert_eq!(demuxer.track().sample_rate, Some(48_000));
    assert_eq!(demuxer.track().channels, Some(2));
    assert_eq!(demuxer.track().codec_private, head);
    assert_eq!(demuxer.track().extra_codec_config.len(), 2);
    assert_eq!(
        demuxer.track().extra_codec_config[0],
        6_500_000i64.to_le_bytes()
    );
    assert_eq!(
        demuxer.track().extra_codec_config[1],
        80_000_000i64.to_le_bytes()
    );
    // (312 + 2880)*3? 9 audio packets * 960 samples = 8640 samples = 180 ms.
    assert_eq!(demuxer.duration_ms(), 180);

    let mut pts = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        assert_eq!(packet.kind, TrackKind::Audio);
        assert_eq!(packet.duration_us, 20_000);
        pts.push(packet.pts_us);
    }
    assert_eq!(
        pts,
        vec![
            0, 20_000, 40_000, 60_000, 80_000, 100_000, 120_000, 140_000, 160_000
        ]
    );

    // Seek to 100 ms: page granule 3192 (60 ms) is the last page ending before
    // 100 ms (granule 5112); playback resumes at the next page (100 ms) and
    // skips its earlier 60/80 ms packets.
    demuxer
        .seek(100)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    assert_eq!(packet.pts_us, 100_000);
    assert_eq!(packet.data[1], 12);

    // Seeking within a page drops fully-past packets but still emits the
    // straddling one.
    demuxer.seek(25).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after mid-page seek"));
    assert_eq!(packet.pts_us, 20_000);

    // Past the end: EOS.
    demuxer
        .seek(999)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn opus_packet_spanning_pages_is_reassembled() {
    let head = opus_head(1, 0);
    let tags = opus_tags();
    let big_packet = vec![0x98u8; 300];
    let mut pages = Vec::new();
    pages.push(packet_page(0x02, 0, 0, &[head]));
    pages.push(packet_page(0x00, 0, 1, &[tags]));
    // First page: 255-byte first segment (packet continues).
    pages.push(encode_page(
        0x00,
        u64::MAX,
        SERIAL,
        2,
        &[255u8],
        &big_packet[..255],
    ));
    // Continuation page: 45-byte remainder completes the 300-byte packet.
    pages.push(encode_page(
        0x01,
        960,
        SERIAL,
        3,
        &[45u8],
        &big_packet[255..],
    ));
    let bytes: Vec<u8> = pages.concat();

    let mut demuxer = open_ogg("opus-span", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("reassembled packet"));
    assert_eq!(packet.data.len(), 300);
    assert_eq!(packet.data, big_packet);
    assert_eq!(packet.pts_us, 0);
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn vorbis_uses_ident_and_setup_csd_and_granule_timestamps() {
    let ident = vorbis_ident(2, 44_100);
    let comment = vorbis_comment();
    let setup = vorbis_setup();
    let mut pages = Vec::new();
    pages.push(packet_page(0x02, 0, 0, &[ident.clone()]));
    pages.push(packet_page(0x00, 0, 1, &[comment]));
    pages.push(packet_page(0x00, 0, 2, &[setup.clone()]));
    pages.push(packet_page(0x00, 4_410, 3, &[vec![1u8; 12], vec![2u8; 12]]));
    pages.push(packet_page(0x04, 8_820, 4, &[vec![3u8; 12], vec![4u8; 12]]));
    let bytes: Vec<u8> = pages.concat();

    let mut demuxer = open_ogg("vorbis-basic", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(demuxer.track().codec_id, "vorbis");
    assert_eq!(demuxer.track().sample_rate, Some(44_100));
    assert_eq!(demuxer.track().channels, Some(2));
    assert_eq!(demuxer.track().codec_private, ident);
    assert_eq!(demuxer.track().extra_codec_config, vec![setup]);
    assert_eq!(demuxer.duration_ms(), 200);

    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        packets.push((packet.pts_us, packet.duration_us, packet.data[0]));
    }
    assert_eq!(
        packets,
        vec![
            (0, 50_000, 1),
            (50_000, 50_000, 2),
            (100_000, 50_000, 3),
            (150_000, 50_000, 4)
        ]
    );

    demuxer
        .seek(120)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    assert_eq!(packet.pts_us, 100_000);
    assert_eq!(packet.data[0], 3);
    let next = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("second packet"));
    assert_eq!(next.pts_us, 150_000);
}

#[tokio::test]
async fn corrupted_page_is_skipped_via_crc_resync() {
    let head = opus_head(2, 0);
    let tags = opus_tags();
    let mut pages = Vec::new();
    pages.push(packet_page(0x02, 0, 0, &[head]));
    pages.push(packet_page(0x00, 0, 1, &[tags]));
    pages.push(packet_page(0x00, 960, 2, &[opus_audio_packet(9)]));
    pages.push(packet_page(0x04, 1920, 3, &[opus_audio_packet(7)]));
    // Corrupt the first audio page payload; CRC should reject it and resync to
    // the final page.
    let corrupt_index = pages[2].len() - 1;
    pages[2][corrupt_index] ^= 0xFF;
    let bytes: Vec<u8> = pages.concat();

    let mut demuxer = open_ogg("opus-corrupt", &bytes, 0)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after resync"));
    assert_eq!(packet.data[1], 7);
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn rejects_non_ogg_and_unknown_codecs() {
    let not_ogg = vec![0x42u8; 4_096];
    assert!(open_ogg("ogg-garbage", &not_ogg, 0).await.is_err());

    let unknown = packet_page(0x02, 0, 0, &[b"fishead\0\0".to_vec()]);
    assert!(open_ogg("ogg-unknown", &unknown, 0).await.is_err());

    // Header pages only, no audio: still opens with zero duration and EOS.
    let head = opus_head(2, 0);
    let tags = opus_tags();
    let header_only = [
        packet_page(0x02, 0, 0, &[head]),
        packet_page(0x04, 0, 1, &[tags]),
    ]
    .concat();
    let mut demuxer = open_ogg("opus-headers-only", &header_only, 1_234)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(demuxer.duration_ms(), 1_234);
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}
