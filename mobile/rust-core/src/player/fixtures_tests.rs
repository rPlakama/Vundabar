//! Real-world fixture demux tests. Fixtures were generated with ffmpeg and are
//! checked into `mobile/rust-core/tests/fixtures` (audio + tiny 160x120 video).
//! They validate the streaming parsers against genuine encoder output rather
//! than only synthetic byte patterns.

use std::path::PathBuf;
use std::sync::Arc;

use crate::player::demux_flac::FlacDemuxer;
use crate::player::demux_mp3::Mp3Demuxer;
use crate::player::mkv_stream::MkvStreamDemuxer;
use crate::player::mp4_file::Mp4FileDemuxer;
use crate::player::demux_ogg::OggDemuxer;
use crate::player::demux_wav::WavDemuxer;
use crate::player::reader::MediaSource;
use crate::player::source::LocalFileSource;
use crate::player::{DemuxPacket, TrackKind};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

async fn open_source(name: &str) -> Arc<MediaSource> {
    let path = fixture(name);
    let local = LocalFileSource::open(&path)
        .unwrap_or_else(|err| panic!("open fixture {}: {err}", path.display()));
    Arc::new(MediaSource::Local(local))
}

fn summarize(packets: &[DemuxPacket]) -> (usize, i64, i64, Vec<i64>) {
    let mut audio = 0usize;
    let mut video = 0usize;
    let mut min_pts = i64::MAX;
    let mut max_end = 0i64;
    let mut pts = Vec::new();
    for packet in packets {
        match packet.kind {
            TrackKind::Audio => audio += 1,
            TrackKind::Video => video += 1,
            TrackKind::Subtitle => {}
        }
        min_pts = min_pts.min(packet.pts_us);
        max_end = max_end.max(packet.pts_us + packet.duration_us);
        pts.push(packet.pts_us);
    }
    if packets.is_empty() {
        min_pts = 0;
    }
    (audio + video, min_pts, max_end, pts)
}

#[tokio::test]
async fn real_mp3_cbr_demux_and_seek() {
    let mut demuxer = Mp3Demuxer::open(open_source("tone.mp3").await, 0)
        .await
        .unwrap_or_else(|err| panic!("mp3 open: {err}"));
    assert_eq!(demuxer.track().codec_id, "mp3");
    assert_eq!(demuxer.track().sample_rate, Some(44_100));
    assert_eq!(demuxer.track().channels, Some(2));
    let expected_ms = demuxer.duration_ms();
    assert!((450..=550).contains(&expected_ms), "duration {expected_ms}");

    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("mp3 packet: {err}"))
    {
        packets.push(packet);
    }
    assert!(packets.len() > 10, "only {} packets", packets.len());
    let (count, min_pts, max_end, _) = summarize(&packets);
    assert_eq!(count, packets.len());
    assert_eq!(min_pts, 0);
    let total_ms = max_end / 1_000;
    assert!((450..=550).contains(&total_ms), "packet total {total_ms} ms");

    demuxer.seek(250).await.unwrap_or_else(|err| panic!("mp3 seek: {err}"));
    let first = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("mp3 seek packet: {err}"))
        .unwrap_or_else(|| panic!("no packet after seek"));
    assert!(
        (230_000..=280_000).contains(&first.pts_us),
        "seek pts {}",
        first.pts_us
    );
}

#[tokio::test]
async fn real_mp3_vbr_uses_xing_duration_and_toc_seek() {
    let mut demuxer = Mp3Demuxer::open(open_source("tone_vbr.mp3").await, 0)
        .await
        .unwrap_or_else(|err| panic!("vbr mp3 open: {err}"));
    let duration = demuxer.duration_ms();
    assert!((950..=1_050).contains(&duration), "vbr duration {duration}");
    demuxer.seek(500).await.unwrap_or_else(|err| panic!("vbr seek: {err}"));
    let first = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("vbr seek packet: {err}"))
        .unwrap_or_else(|| panic!("no packet after seek"));
    assert!(
        (350_000..=650_000).contains(&first.pts_us),
        "vbr seek pts {}",
        first.pts_us
    );
}

async fn collect_flac(name: &str) -> (FlacDemuxer, Vec<DemuxPacket>) {
    let mut demuxer = FlacDemuxer::open(open_source(name).await, 0)
        .await
        .unwrap_or_else(|err| panic!("flac open {name}: {err}"));
    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("flac packet {name}: {err}"))
    {
        packets.push(packet);
    }
    (demuxer, packets)
}

#[tokio::test]
async fn real_flac_16bit_and_24bit_decode_frame_boundaries() {
    for (name, expected_rate, expected_bps) in [("tone.flac", 44_100u32, 16u8), ("tone24.flac", 48_000, 24)] {
        let (mut demuxer, packets) = collect_flac(name).await;
        assert_eq!(demuxer.track().codec_id, "flac");
        assert_eq!(demuxer.track().sample_rate, Some(expected_rate));
        assert_eq!(demuxer.track().channels, Some(2));
        let csd = &demuxer.track().codec_private;
        assert_eq!(csd.len(), 42);
        assert_eq!(&csd[..4], b"fLaC");
        assert_eq!(csd[4], 0x80);
        let packed = u64::from_be_bytes([
            csd[18], csd[19], csd[20], csd[21], csd[22], csd[23], csd[24], csd[25],
        ]);
        let bps = ((packed >> 36) & 0x1F) + 1;
        assert_eq!(bps, u64::from(expected_bps), "{name}: bit depth");
        assert!(packets.len() >= 2, "{name}: {} frames", packets.len());
        let (_, min_pts, max_end, pts) = summarize(&packets);
        assert_eq!(min_pts, 0);
        assert!(pts.windows(2).all(|pair| pair[0] < pair[1]), "{name}: pts not increasing");
        let duration = demuxer.duration_ms();
        assert!((450..=1_050).contains(&duration), "{name}: duration {duration}");
        let total_ms = max_end / 1_000;
        assert!(
            (duration - total_ms).abs() <= 60,
            "{name}: packets total {total_ms} vs header {duration}"
        );

        demuxer.seek(250).await.unwrap_or_else(|err| panic!("{name} seek: {err}"));
        let first = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{name} seek packet: {err}"))
            .unwrap_or_else(|| panic!("{name}: no packet after seek"));
        assert!(
            (200_000..=290_000).contains(&first.pts_us),
            "{name}: seek pts {}",
            first.pts_us
        );
    }
}

#[tokio::test]
async fn real_ogg_opus_and_vorbis_demux_and_seek() {
    for (name, codec, expected_rate) in [
        ("tone.opus.ogg", "opus", 48_000u32),
        ("tone.vorbis.ogg", "vorbis", 44_100),
    ] {
        let mut demuxer = OggDemuxer::open(open_source(name).await, 0)
            .await
            .unwrap_or_else(|err| panic!("ogg open {name}: {err}"));
        assert_eq!(demuxer.track().codec_id, codec);
        assert_eq!(demuxer.track().sample_rate, Some(expected_rate));
        assert_eq!(demuxer.track().channels, Some(2));
        if codec == "opus" {
            assert_eq!(demuxer.track().extra_codec_config.len(), 2);
        } else {
            assert_eq!(demuxer.track().extra_codec_config.len(), 1);
        }
        let mut packets = Vec::new();
        while let Some(packet) = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("ogg packet {name}: {err}"))
        {
            packets.push(packet);
        }
        assert!(packets.len() >= 10, "{name}: only {} packets", packets.len());
        let (_, min_pts, max_end, pts) = summarize(&packets);
        assert_eq!(min_pts, 0);
        assert!(pts.windows(2).all(|pair| pair[0] <= pair[1]), "{name}: non-monotonic pts");
        let duration = demuxer.duration_ms();
        assert!((450..=1_050).contains(&duration), "{name}: duration {duration}");
        let total_ms = max_end / 1_000;
        assert!(
            (duration - total_ms).abs() <= 80,
            "{name}: packets total {total_ms} vs header {duration}"
        );

        demuxer.seek(250).await.unwrap_or_else(|err| panic!("{name} seek: {err}"));
        let first = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("{name} seek packet: {err}"))
            .unwrap_or_else(|| panic!("{name}: no packet after seek"));
        assert!(
            (180_000..=320_000).contains(&first.pts_us),
            "{name}: seek pts {}",
            first.pts_us
        );
    }
}

#[tokio::test]
async fn real_wav_demuxes_pcm_and_seeks() {
    let mut demuxer = WavDemuxer::open(open_source("tone.wav").await)
        .await
        .unwrap_or_else(|err| panic!("wav open: {err}"));
    assert_eq!(demuxer.track().codec_id, "pcm_s16le");
    assert_eq!(demuxer.track().sample_rate, Some(8_000));
    assert_eq!(demuxer.track().channels, Some(1));
    assert!((450..=550).contains(&demuxer.duration_ms()));
    let mut frames = 0i64;
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("wav packet: {err}"))
    {
        frames += packet.data.len() as i64 / 2;
        assert_eq!(packet.kind, TrackKind::Audio);
    }
    assert_eq!(frames, 4_000);
    demuxer.seek(250).await.unwrap_or_else(|err| panic!("wav seek: {err}"));
    let first = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("wav seek packet: {err}"))
        .unwrap_or_else(|| panic!("no packet after seek"));
    assert_eq!(first.pts_us, 250_000);
}


#[tokio::test]
async fn real_m4a_aac_audio_only_demux_and_seek() {
    let mut demuxer = Mp4FileDemuxer::open(open_source("tone.m4a").await, true, 0)
        .await
        .unwrap_or_else(|err| panic!("m4a open: {err}"));
    assert!(demuxer.is_audio_only());
    let tracks = demuxer.tracks();
    let audio: Vec<_> = tracks.iter().filter(|t| t.kind == TrackKind::Audio).collect();
    assert_eq!(audio.len(), 1);
    assert_eq!(audio[0].codec_id, "mp4a");
    assert_eq!(audio[0].sample_rate, Some(44_100));
    assert_eq!(audio[0].channels, Some(2));
    assert!(!audio[0].codec_private.is_empty());
    let duration = demuxer.duration_ms();
    assert!((450..=550).contains(&duration), "m4a duration {duration}");

    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("m4a packet: {err}"))
    {
        assert_eq!(packet.kind, TrackKind::Audio);
        packets.push(packet);
    }
    assert!(packets.len() > 15, "m4a packets {}", packets.len());
    let (_, min_pts, max_end, _) = summarize(&packets);
    assert_eq!(min_pts, 0);
    assert!((450..=600).contains(&(max_end / 1_000)), "m4a total {} ms", max_end / 1_000);

    demuxer.seek(250).await.unwrap_or_else(|err| panic!("m4a seek: {err}"));
    let first = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("m4a seek packet: {err}"))
        .unwrap_or_else(|| panic!("no packet after seek"));
    assert!(
        (200_000..=290_000).contains(&first.pts_us),
        "m4a seek pts {}",
        first.pts_us
    );
}

async fn collect_video_mp4(name: &str) -> (Mp4FileDemuxer, Vec<DemuxPacket>) {
    let mut demuxer = Mp4FileDemuxer::open(open_source(name).await, false, 0)
        .await
        .unwrap_or_else(|err| panic!("mp4 open {name}: {err}"));
    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("mp4 packet {name}: {err}"))
    {
        packets.push(packet);
    }
    (demuxer, packets)
}

#[tokio::test]
async fn real_mp4_video_interleaves_audio_and_video_with_moov_at_end() {
    for name in ["sample.mp4", "sample_moov_end.mp4"] {
        let (mut demuxer, packets) = collect_video_mp4(name).await;
        let tracks = demuxer.tracks();
        assert!(tracks.iter().any(|t| t.kind == TrackKind::Video && t.codec_id == "avc1"));
        assert!(tracks.iter().any(|t| t.kind == TrackKind::Audio && t.codec_id == "mp4a"));
        let video_track = demuxer.video_track().unwrap_or(0);
        assert!(video_track > 0);
        let video_packets: Vec<_> = packets
            .iter()
            .filter(|packet| packet.kind == TrackKind::Video)
            .collect();
        let audio_packets: Vec<_> = packets
            .iter()
            .filter(|packet| packet.kind == TrackKind::Audio)
            .collect();
        assert!(video_packets.len() >= 7, "{name}: video {}", video_packets.len());
        assert!(audio_packets.len() >= 15, "{name}: audio {}", audio_packets.len());
        assert!(video_packets[0].keyframe, "{name}: first video frame must be a keyframe");
        assert!(
            video_packets.iter().any(|packet| !packet.keyframe),
            "{name}: expected non-keyframe video samples"
        );
        assert!(video_packets[0].data.len() > 4, "{name}: avc sample too small");
        let first_len = u32::from_be_bytes([
            video_packets[0].data[0],
            video_packets[0].data[1],
            video_packets[0].data[2],
            video_packets[0].data[3],
        ]) as usize;
        assert!(
            first_len > 0 && first_len + 4 <= video_packets[0].data.len(),
            "AVCC length prefix {first_len} vs sample {}",
            video_packets[0].data.len()
        );
        assert!(audio_packets[0].data.len() > 1, "{name}: aac sample too small");
        let (_, min_pts, max_end, _) = summarize(&packets);
        assert_eq!(min_pts, 0);
        let total_ms = max_end / 1_000;
        assert!((550..=900).contains(&total_ms), "{name}: total {total_ms} ms");
        let duration_ms = demuxer.duration_ms();
        assert!((550..=900).contains(&duration_ms), "{name}: duration {duration_ms} ms");

        // Seek to 300 ms: video restarts on a keyframe at or before target,
        // audio restarts on the first sample ending after target.
        demuxer.seek(300).await.unwrap_or_else(|err| panic!("{name} seek: {err}"));
        let video_after = loop {
            let packet = demuxer
                .next_packet()
                .await
                .unwrap_or_else(|err| panic!("{name} seek packet: {err}"))
                .unwrap_or_else(|| panic!("{name}: no packet after seek"));
            if packet.kind == TrackKind::Video {
                break packet;
            }
            assert!(packet.pts_us <= 320_000, "{name}: post-seek audio pts {}", packet.pts_us);
        };
        assert!(video_after.keyframe, "{name}: seek must resume on a keyframe");
        assert!(
            (0..=310_000).contains(&video_after.pts_us),
            "{name}: keyframe pts {}",
            video_after.pts_us
        );
        let mut saw_late_video = false;
        for _ in 0..12 {
            let Some(packet) = demuxer
                .next_packet()
                .await
                .unwrap_or_else(|err| panic!("{name} post-seek packet: {err}"))
            else {
                break;
            };
            if packet.kind == TrackKind::Video && packet.pts_us >= 280_000 {
                saw_late_video = true;
                break;
            }
        }
        assert!(saw_late_video, "{name}: never reached video past seek target");
    }
}


#[tokio::test]
async fn real_mkv_video_demux_cues_and_seek() {
    let mut demuxer = MkvStreamDemuxer::open(open_source("sample.mkv").await, false, 0)
        .await
        .unwrap_or_else(|err| panic!("mkv open: {err}"));
    let tracks = demuxer.tracks();
    assert!(tracks.iter().any(|t| t.kind == TrackKind::Video && t.codec_id == "V_MPEG4/ISO/AVC"));
    assert!(tracks.iter().any(|t| t.kind == TrackKind::Audio && t.codec_id == "A_AAC"));
    let video_track = demuxer.video_track().unwrap_or(0);
    assert!(video_track > 0);
    let duration = demuxer.duration_ms();
    assert!((500..=800).contains(&duration), "mkv duration {duration}");
    assert!(!demuxer.is_audio_only());

    let mut packets = Vec::new();
    while let Some(packet) = demuxer
        .next_packet()
        .await
        .unwrap_or_else(|err| panic!("mkv packet: {err}"))
    {
        packets.push(packet);
    }
    let video: Vec<_> = packets
        .iter()
        .filter(|packet| packet.kind == TrackKind::Video)
        .collect();
    let audio: Vec<_> = packets
        .iter()
        .filter(|packet| packet.kind == TrackKind::Audio)
        .collect();
    assert!(video.len() >= 7, "mkv video {}", video.len());
    assert!(audio.len() >= 15, "mkv audio {}", audio.len());
    assert!(video[0].keyframe, "mkv first video frame must be keyframe");
    assert!(
        video.iter().any(|packet| !packet.keyframe),
        "mkv expected non-keyframe video frames"
    );
    let (_, min_pts, max_end, _) = summarize(&packets);
    assert_eq!(min_pts, 0);
    let total_ms = max_end / 1_000;
    assert!((500..=900).contains(&total_ms), "mkv total {total_ms} ms");

    // Seek to 300 ms and verify video resumes on a keyframe and reaches the target.
    demuxer.seek(300).await.unwrap_or_else(|err| panic!("mkv seek: {err}"));
    let video_after = loop {
        let packet = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("mkv seek packet: {err}"))
            .unwrap_or_else(|| panic!("mkv: no packet after seek"));
        if packet.kind == TrackKind::Video {
            break packet;
        }
        assert!(packet.pts_us <= 330_000, "mkv post-seek audio pts {}", packet.pts_us);
    };
    assert!(video_after.keyframe, "mkv seek must resume on a keyframe");
    assert!(
        video_after.pts_us <= 310_000,
        "mkv keyframe pts {}",
        video_after.pts_us
    );
    let mut saw_late_video = false;
    for _ in 0..12 {
        let Some(packet) = demuxer
            .next_packet()
            .await
            .unwrap_or_else(|err| panic!("mkv post-seek packet: {err}"))
        else {
            break;
        };
        if packet.kind == TrackKind::Video && packet.pts_us >= 280_000 {
            saw_late_video = true;
            break;
        }
    }
    assert!(saw_late_video, "mkv never reached video past seek target");
}
