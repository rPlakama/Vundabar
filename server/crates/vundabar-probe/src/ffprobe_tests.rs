use super::*;
use std::path::PathBuf;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/watch-library")
        .join(rel)
}

const SAMPLE_JSON: &str = r#"{
  "streams": [
    {"index": 0, "codec_name": "h264", "profile": "Main", "codec_type": "video",
     "width": 320, "height": 180, "level": 12, "disposition": {"default": 0, "forced": 0},
     "tags": {"ENCODER": "Lavc"}},
    {"index": 1, "codec_name": "aac", "profile": "LC", "codec_type": "audio", "channels": 2,
     "bit_rate": "64000", "disposition": {"default": 1, "forced": 0},
     "tags": {"language": "eng", "title": "English"}},
    {"index": 2, "codec_name": "subrip", "codec_type": "subtitle",
     "disposition": {"default": 0, "forced": 1}, "tags": {"language": "eng", "title": "English"}},
    {"index": 3, "codec_type": "attachment", "tags": {"filename": "Font.ttf", "mimetype": "font/ttf"}},
    {"index": 4, "codec_name": "bin_data", "codec_type": "data"}
  ],
  "chapters": [
    {"start_time": "0.000000", "end_time": "0.750000", "tags": {"title": "Opening"}},
    {"start_time": "0.750000", "end_time": "1.500000", "tags": {"title": "Closing"}}
  ],
  "format": {"format_name": "matroska,webm", "duration": "1.500000", "size": "53277",
             "bit_rate": "280220", "tags": {"title": "Sample"}}
}"#;

#[test]
fn parses_streams_chapters_and_attachments() {
    let probe = probe_json(SAMPLE_JSON).expect("parse sample");
    assert_eq!(probe.format_name, "matroska,webm");
    assert_eq!(probe.duration_ms, 1500);
    assert_eq!(probe.size_bytes, 53277);
    assert_eq!(probe.bit_rate, Some(280220));
    assert_eq!(probe.title.as_deref(), Some("Sample"));
    assert_eq!(probe.streams.len(), 5);

    let video = probe.video_stream().expect("video");
    assert_eq!(video.index, 0);
    assert_eq!(video.codec, "h264");
    assert_eq!(video.profile.as_deref(), Some("Main"));
    assert_eq!(video.level, Some(12));
    assert_eq!((video.width, video.height), (Some(320), Some(180)));
    assert_eq!(video.hdr_format, None);

    let audios: Vec<&ProbeStream> = probe.streams_of(StreamKind::Audio).collect();
    assert_eq!(audios.len(), 1);
    assert_eq!(audios[0].language.as_deref(), Some("eng"));
    assert_eq!(audios[0].title.as_deref(), Some("English"));
    assert_eq!(audios[0].channels, Some(2));
    assert_eq!(audios[0].bit_rate, Some(64000));
    assert!(audios[0].is_default);
    assert!(!audios[0].is_forced);

    let subs: Vec<&ProbeStream> = probe.streams_of(StreamKind::Subtitle).collect();
    assert_eq!(subs.len(), 1);
    assert!(subs[0].is_forced);
    assert_eq!(subs[0].codec, "subrip");

    let attachments: Vec<&ProbeStream> = probe.attachment_streams().collect();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].file_name.as_deref(), Some("Font.ttf"));
    assert_eq!(attachments[0].mime_type.as_deref(), Some("font/ttf"));
    assert_eq!(attachments[0].codec, "font/ttf");
    assert_eq!(attachments[0].index, 3);

    // Data streams are exposed but marked non-persistable.
    let data: Vec<&ProbeStream> = probe.streams_of(StreamKind::Other).collect();
    assert_eq!(data.len(), 1);
    assert!(!data[0].kind.is_persistable());

    assert_eq!(probe.chapters.len(), 2);
    assert_eq!(probe.chapters[0].start_ms, 0);
    assert_eq!(probe.chapters[0].end_ms, Some(750));
    assert_eq!(probe.chapters[0].title.as_deref(), Some("Opening"));
    assert_eq!(probe.chapters[1].start_ms, 750);
    assert_eq!(probe.chapters[1].end_ms, Some(1500));
}

#[test]
fn tolerates_missing_sections_and_derives_duration() {
    let probe =
        probe_json(r#"{"streams": [{"index": 0, "codec_type": "video", "duration": "2.25"}]}"#)
            .expect("tolerant parse");
    assert_eq!(probe.duration_ms, 2250);
    assert_eq!(probe.size_bytes, 0);
    assert_eq!(probe.chapters.len(), 0);
    assert_eq!(
        probe.video_stream().map(|s| s.codec.as_str()),
        Some("unknown")
    );

    let empty = probe_json("{}").expect("empty object parses");
    assert_eq!(empty.duration_ms, 0);
    assert!(empty.streams.is_empty());
    assert!(empty.chapters.is_empty());

    assert!(probe_json("not json").is_err());
    assert!(probe_json("[]").is_err());
}

#[test]
fn detects_hdr_signalling() {
    assert_eq!(parse_seconds_to_ms("0.750000"), Some(750));
    assert_eq!(parse_seconds_to_ms("1.5"), Some(1500));
    assert_eq!(parse_seconds_to_ms("bad"), None);
    let hdr = probe_json(
        r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"hevc",
            "color_transfer":"smpte2084"}]}"#,
    )
    .expect("hdr parse");
    assert_eq!(
        hdr.video_stream().and_then(|s| s.hdr_format.as_deref()),
        Some("hdr10")
    );
    let dovi = probe_json(
        r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"hevc",
            "side_data_list":[{"side_data_type":"Dolby Vision Configuration"}]}]}"#,
    )
    .expect("dovi parse");
    assert_eq!(
        dovi.video_stream().and_then(|s| s.hdr_format.as_deref()),
        Some("dolby_vision")
    );
}

#[test]
fn container_mapping_prefers_extension_then_format() {
    assert_eq!(
        container_for_path(Path::new("a/b.mkv"), "matroska,webm"),
        "mkv"
    );
    assert_eq!(
        container_for_path(Path::new("a/b.mp4"), "mov,mp4,m4a"),
        "mp4"
    );
    assert_eq!(
        container_for_path(Path::new("a/b.webm"), "matroska,webm"),
        "webm"
    );
    assert_eq!(
        container_for_path(Path::new("a/b.bin"), "matroska,webm"),
        "mkv"
    );
    assert_eq!(container_for_path(Path::new("a/b.bin"), "mpegts"), "ts");
    assert_eq!(container_for_path(Path::new("a/b.bin"), "weird"), "weird");
}

#[test]
fn probes_fixture_mkv_and_mp4_without_mutating_sources() {
    // The fixture root is read-only; snapshot sizes+mtime before/after.
    let root = fixture("");
    let e01 = fixture("Series/Test Show/Season 01/Test.Show.S01E01.1080p.mkv");
    let before = std::fs::metadata(&e01)
        .ok()
        .map(|m| (m.len(), m.modified().ok()));
    let probe = match probe_path(&e01) {
        Ok(probe) => probe,
        Err(err) if err.is_unavailable() => return,
        Err(err) => panic!("probe E01: {err}"),
    };
    let after = std::fs::metadata(&e01)
        .ok()
        .map(|m| (m.len(), m.modified().ok()));
    assert_eq!(before, after, "probing must not mutate the source file");
    assert!(root.exists());

    assert_eq!(probe.container(&e01), "mkv");
    assert_eq!(probe.duration_ms, 1521);
    assert!(probe.size_bytes > 10_000);

    let video = probe.video_stream().expect("video stream");
    assert_eq!(video.codec, "h264");
    assert_eq!(video.profile.as_deref(), Some("Main"));
    assert_eq!(video.level, Some(12));
    assert_eq!((video.width, video.height), (Some(320), Some(180)));

    let audio: Vec<&ProbeStream> = probe.streams_of(StreamKind::Audio).collect();
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[0].language.as_deref(), Some("eng"));
    assert_eq!(audio[0].title.as_deref(), Some("English"));
    assert!(audio[0].is_default);
    assert_eq!(audio[1].language.as_deref(), Some("jpn"));
    assert!(!audio[1].is_default);
    assert_eq!(audio[0].channels, Some(2));

    let subs: Vec<&ProbeStream> = probe.streams_of(StreamKind::Subtitle).collect();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].codec, "subrip");
    assert_eq!(subs[0].language.as_deref(), Some("eng"));

    let attachments: Vec<&ProbeStream> = probe.attachment_streams().collect();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0].file_name.as_deref(), Some("Font.ttf"));
    assert_eq!(attachments[0].mime_type.as_deref(), Some("font/ttf"));

    assert_eq!(probe.chapters.len(), 2);
    assert_eq!(probe.chapters[0].start_ms, 0);
    assert_eq!(probe.chapters[0].end_ms, Some(750));
    assert_eq!(probe.chapters[0].title.as_deref(), Some("Opening"));
    assert_eq!(probe.chapters[1].start_ms, 750);
    assert_eq!(probe.chapters[1].end_ms, Some(1500));
    assert_eq!(probe.chapters[1].title.as_deref(), Some("Closing"));

    // Film MP4: faststart H.264 + AAC, no chapters/attachments.
    let film = fixture("Films/Test Film (2020)/Test Film (2020).mp4");
    let film_probe = probe_path(&film).expect("probe film");
    assert_eq!(film_probe.container(&film), "mp4");
    assert_eq!(film_probe.duration_ms, 1500);
    assert_eq!(film_probe.streams_of(StreamKind::Audio).count(), 1);
    assert_eq!(film_probe.streams_of(StreamKind::Subtitle).count(), 0);
    assert_eq!(film_probe.attachment_streams().count(), 0);
    assert!(film_probe.chapters.is_empty());
    assert_eq!(
        film_probe.video_stream().map(|v| v.codec.as_str()),
        Some("h264")
    );

    // E02: single audio, no subs/chapters/attachments.
    let e02 = fixture("Series/Test Show/Season 01/Test.Show.S01E02.1080p.mkv");
    let e02_probe = probe_path(&e02).expect("probe E02");
    assert_eq!(e02_probe.streams_of(StreamKind::Audio).count(), 1);
    assert_eq!(e02_probe.streams_of(StreamKind::Subtitle).count(), 0);
    assert_eq!(e02_probe.attachment_streams().count(), 0);
    assert!(e02_probe.chapters.is_empty());
}

#[test]
fn probe_missing_file_reports_error_not_panic() {
    let missing = std::env::temp_dir().join("vundabar-probe-does-not-exist.mkv");
    match probe_path(&missing) {
        Err(ProbeError::FfprobeUnavailable) | Err(ProbeError::Exit { .. }) => {}
        other => panic!("unexpected probe result for missing file: {other:?}"),
    }
}
