use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::player::http::HttpAuth;
use crate::player::test_support::{MockRequest, MockResponse, MockServer};

fn mp4_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(body);
    out
}

fn stsd_entry(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let entry = mp4_box(fourcc, body);
    let mut stsd_body = vec![0u8; 8];
    stsd_body[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&entry);
    mp4_box(b"stsd", &stsd_body)
}

fn make_trak(kind: &[u8; 4], track_id: u32, timescale: u32, entry_fourcc: &[u8; 4], entry_body: &[u8]) -> Vec<u8> {
    let mut tkhd = vec![0u8; 16];
    tkhd[12..16].copy_from_slice(&track_id.to_be_bytes());
    let mut mdhd = vec![0u8; 16];
    mdhd[12..16].copy_from_slice(&timescale.to_be_bytes());
    let mut hdlr = vec![0u8; 12];
    hdlr[8..12].copy_from_slice(kind);
    let stbl = mp4_box(b"stbl", &stsd_entry(entry_fourcc, entry_body));
    let minf = mp4_box(b"minf", &stbl);
    let mdia = mp4_box(b"mdia", &[mp4_box(b"mdhd", &mdhd), mp4_box(b"hdlr", &hdlr), minf].concat());
    mp4_box(b"trak", &[mp4_box(b"tkhd", &tkhd), mdia].concat())
}

fn build_init() -> Vec<u8> {
    let mut mvhd = vec![0u8; 20];
    mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
    mvhd[16..20].copy_from_slice(&2000u32.to_be_bytes());
    let mut avc1 = vec![0u8; 78];
    avc1[24..26].copy_from_slice(&160u16.to_be_bytes());
    avc1[26..28].copy_from_slice(&120u16.to_be_bytes());
    avc1.extend_from_slice(&mp4_box(b"avcC", &[0x01, 0x64, 0x00, 0x1F, 0xFF]));
    let mut mp4a = vec![0u8; 28];
    mp4a[16..18].copy_from_slice(&2u16.to_be_bytes());
    mp4a[24..26].copy_from_slice(&44_100u16.to_be_bytes());
    let video = make_trak(b"vide", 1, 90_000, b"avc1", &avc1);
    let audio = make_trak(b"soun", 2, 48_000, b"mp4a", &mp4a);
    let mut trex_v = vec![0u8; 24];
    trex_v[4..8].copy_from_slice(&1u32.to_be_bytes());
    trex_v[12..16].copy_from_slice(&45_000u32.to_be_bytes());
    trex_v[16..20].copy_from_slice(&6u32.to_be_bytes());
    let mut trex_a = vec![0u8; 24];
    trex_a[4..8].copy_from_slice(&2u32.to_be_bytes());
    trex_a[12..16].copy_from_slice(&48_000u32.to_be_bytes());
    trex_a[16..20].copy_from_slice(&4u32.to_be_bytes());
    let mvex = mp4_box(b"mvex", &[mp4_box(b"trex", &trex_v), mp4_box(b"trex", &trex_a)].concat());
    let moov = mp4_box(b"moov", &[mp4_box(b"mvhd", &mvhd), video, audio, mvex].concat());
    [mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isomiso2"), moov].concat()
}

struct TrafSpec {
    track_id: u32,
    base_ticks: u32,
    samples: Vec<(u32, Vec<u8>)>,
}

fn build_traf(spec: &TrafSpec, data_offset: u32) -> Vec<u8> {
    let mut tfhd_body = vec![0u8; 8];
    tfhd_body[4..8].copy_from_slice(&spec.track_id.to_be_bytes());
    let mut tfdt_body = vec![0u8; 8];
    tfdt_body[4..8].copy_from_slice(&spec.base_ticks.to_be_bytes());
    let mut trun_body = Vec::new();
    trun_body.extend_from_slice(&0x0000_0301u32.to_be_bytes());
    trun_body.extend_from_slice(&(spec.samples.len() as u32).to_be_bytes());
    trun_body.extend_from_slice(&data_offset.to_be_bytes());
    for (duration, payload) in &spec.samples {
        trun_body.extend_from_slice(&duration.to_be_bytes());
        trun_body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    }
    let traf = mp4_box(
        b"traf",
        &[mp4_box(b"tfhd", &tfhd_body), mp4_box(b"tfdt", &tfdt_body), mp4_box(b"trun", &trun_body)].concat(),
    );
    traf
}

fn build_segment(specs: &[TrafSpec]) -> Vec<u8> {
    // First pass with zero offsets to measure moof size, then rebuild with real offsets.
    let placeholder: Vec<u8> = specs.iter().flat_map(|spec| build_traf(spec, 0)).collect();
    let moof_len = 8 + placeholder.len();
    let mut payload_offsets = Vec::new();
    let mut running = 0usize;
    for spec in specs {
        payload_offsets.push(running);
        for (_, payload) in &spec.samples {
            running += payload.len();
        }
    }
    let mut trafs = Vec::new();
    for (spec, offset) in specs.iter().zip(payload_offsets.iter()) {
        let data_offset = (moof_len + 8 + *offset) as u32;
        trafs.extend_from_slice(&build_traf(spec, data_offset));
    }
    let mut payload = Vec::new();
    for spec in specs {
        for (_, bytes) in &spec.samples {
            payload.extend_from_slice(bytes);
        }
    }
    let moof = mp4_box(b"moof", &trafs);
    let mdat = mp4_box(b"mdat", &payload);
    [moof, mdat].concat()
}

fn seg0() -> Vec<u8> {
    // Audio 1s sample at 0; video two 0.5s samples at 0, 45000.
    build_segment(&[
        TrafSpec {
            track_id: 2,
            base_ticks: 0,
            samples: vec![(48_000, vec![0xA0, 0xA1, 0xA2, 0xA3])],
        },
        TrafSpec {
            track_id: 1,
            base_ticks: 0,
            samples: vec![
                (45_000, vec![0x10, 0x11, 0x12, 0x13, 0x14, 0x15]),
                (45_000, vec![0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B]),
            ],
        },
    ])
}

fn seg1() -> Vec<u8> {
    build_segment(&[
        TrafSpec {
            track_id: 2,
            base_ticks: 48_000,
            samples: vec![(48_000, vec![0xA4, 0xA5, 0xA6, 0xA7])],
        },
        TrafSpec {
            track_id: 1,
            base_ticks: 90_000,
            samples: vec![
                (45_000, vec![0x20, 0x21, 0x22, 0x23, 0x24, 0x25]),
                (45_000, vec![0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B]),
            ],
        },
    ])
}

fn playlist() -> String {
    "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:1\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:1.0,\nseg_00000.m4s\n#EXTINF:1.0,\nseg_00001.m4s\n#EXT-X-ENDLIST\n".to_owned()
}

fn serve(name: &str) -> MockResponse {
    match name {
        "stream.m3u8" => MockResponse::new(200)
            .with_header("Content-Type", "application/vnd.apple.mpegurl")
            .with_body(playlist()),
        "init.mp4" => MockResponse::new(200).with_body(build_init()),
        "seg_00000.m4s" => MockResponse::new(200).with_body(seg0()),
        "seg_00001.m4s" => MockResponse::new(200).with_body(seg1()),
        _ => MockResponse::new(404),
    }
}

fn file_name(request: &MockRequest) -> String {
    request
        .target
        .rsplit('/')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .to_owned()
}

fn fast_config() -> HttpConfig {
    HttpConfig::with_auth(HttpAuth::new(
        Some("Authorization".to_owned()),
        Some("Bearer hls-token".to_owned()),
        None,
    ))
    .with_retry_delay(Duration::from_millis(1))
    .with_max_attempts(3)
}

#[tokio::test]
async fn hls_demuxes_fmp4_segments_normalises_pts_and_seeks() {
    let server = MockServer::start(|request| {
        if request.header("authorization") != Some("Bearer hls-token") {
            return MockResponse::new(401);
        }
        serve(&file_name(request))
    });
    let url = server.url("/hls/stream.m3u8");
    let mut demuxer = HlsFmp4Demuxer::open(&url, &fast_config(), 0, 0, false)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(server.requests().iter().all(|request| request.method == "GET"));
    assert_eq!(demuxer.tracks().len(), 2);
    assert_eq!(demuxer.duration_ms(), 2_000);
    assert!(!demuxer.is_audio_only());
    assert!(demuxer.video_track().is_some());
    assert!(demuxer.selected_audio_track().is_some());

    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        packets.push(packet);
    }
    assert_eq!(packets.len(), 6);
    let mut audio: Vec<_> = packets
        .iter()
        .filter(|packet| packet.kind == TrackKind::Audio)
        .map(|packet| (packet.pts_us, packet.data.clone()))
        .collect();
    let mut video: Vec<_> = packets
        .iter()
        .filter(|packet| packet.kind == TrackKind::Video)
        .map(|packet| (packet.pts_us, packet.data.clone()))
        .collect();
    audio.sort_by_key(|(pts, _)| *pts);
    video.sort_by_key(|(pts, _)| *pts);
    assert_eq!(
        audio,
        vec![
            (0, vec![0xA0, 0xA1, 0xA2, 0xA3]),
            (1_000_000, vec![0xA4, 0xA5, 0xA6, 0xA7]),
        ]
    );
    assert_eq!(
        video.iter().map(|(pts, _)| *pts).collect::<Vec<_>>(),
        vec![0, 500_000, 1_000_000, 1_500_000]
    );
    assert_eq!(video[0].1, vec![0x10, 0x11, 0x12, 0x13, 0x14, 0x15]);
    assert_eq!(video[3].1, vec![0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B]);

    // Seek to 1200 ms -> segment 1 only; audio sample 0..1s is skipped because
    // it ends before the target, while the 1s..2s sample is emitted.
    let before_seek_requests = server.requests().len();
    demuxer.seek(1_200).await.unwrap_or_else(|err| panic!("{err}"));
    let first = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after seek"));
    assert!((1_000_000..=1_200_000).contains(&first.pts_us));
    let after_requests = server.requests();
    let new_names: Vec<String> = after_requests[before_seek_requests..]
        .iter()
        .map(file_name)
        .collect();
    assert_eq!(new_names, vec!["seg_00001.m4s".to_owned()]);
    let mut after = vec![first];
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        after.push(packet);
    }
    assert_eq!(after.len(), 3);
    assert!(after.iter().all(|packet| packet.pts_us >= 1_000_000));

    // Seek backward to 500 ms -> segment 0.
    demuxer.seek(500).await.unwrap_or_else(|err| panic!("{err}"));
    let first = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("packet after backward seek"));
    assert!(first.pts_us <= 500_000);

    // Past the end -> EOS.
    demuxer.seek(5_000).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn hls_start_offset_maps_relative_playlist_to_absolute_timeline() {
    let server = MockServer::start(|request| serve(&file_name(request)));
    let url = server.url("/hls/stream.m3u8");
    let mut demuxer = HlsFmp4Demuxer::open(&url, &fast_config(), 60_000, 0, true)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(demuxer.is_audio_only());
    assert_eq!(demuxer.duration_ms(), 62_000);
    assert_eq!(demuxer.hls_start_ms(), 60_000);
    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        assert_eq!(packet.kind, TrackKind::Audio);
        packets.push(packet.pts_us);
    }
    assert_eq!(packets, vec![60_000_000, 61_000_000]);

    demuxer.seek(61_000).await.unwrap_or_else(|err| panic!("{err}"));
    let packet = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("no packet"));
    assert_eq!(packet.pts_us, 61_000_000);
    assert!(
        demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .is_none()
    );
}

#[tokio::test]
async fn hls_retries_transient_503_segment_and_checks_track_filtering() {
    let failures = Arc::new(AtomicUsize::new(0));
    let failures_handler = Arc::clone(&failures);
    let server = MockServer::start(move |request| {
        let name = file_name(request);
        if name == "seg_00001.m4s" {
            let seen = failures_handler.fetch_add(1, Ordering::SeqCst);
            if seen < 2 {
                return MockResponse::new(503);
            }
        }
        serve(&name)
    });
    let url = server.url("/hls/stream.m3u8");
    let mut demuxer = HlsFmp4Demuxer::open(&url, &fast_config(), 0, 0, false)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut count = 0;
    while demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .is_some()
    {
        count += 1;
    }
    assert_eq!(count, 6);
    assert!(failures.load(Ordering::SeqCst) >= 2);

    // audio_only filters out video packets entirely.
    let mut audio = HlsFmp4Demuxer::open(&url, &fast_config(), 0, 0, true)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(audio.is_audio_only());
    let mut audio_pts = Vec::new();
    while let Some(packet) = audio
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        assert_eq!(packet.kind, TrackKind::Audio);
        audio_pts.push(packet.pts_us);
    }
    assert_eq!(audio_pts, vec![0, 1_000_000]);
}
