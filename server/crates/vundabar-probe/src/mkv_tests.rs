use super::*;

fn elem(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(id);
    let len = body.len() as u64;
    if len < 0x7F {
        out.push((len as u8) | 0x80);
    } else {
        let v = (len as u16) | 0x4000;
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(body);
    out
}

#[test]
fn parses_synthetic_mkv_header() {
    let doc_type = elem(&[0x42, 0x82], b"matroska");
    let ebml = elem(&[0x1A, 0x45, 0xDF, 0xA3], &doc_type);

    let mut info_body = Vec::new();
    info_body.extend(elem(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()));
    info_body.extend(elem(&[0x44, 0x89], &90_000.0f64.to_be_bytes()));
    info_body.extend(elem(&[0x7B, 0xA9], b"Test Film"));
    let info = elem(&[0x15, 0x49, 0xA9, 0x66], &info_body);

    let mut video_body = Vec::new();
    video_body.extend(elem(&[0xB0], &1920u16.to_be_bytes()));
    video_body.extend(elem(&[0xBA], &1080u16.to_be_bytes()));
    let mut track_v = Vec::new();
    track_v.extend(elem(&[0x83], &[1]));
    track_v.extend(elem(&[0x86], b"V_MPEGH/ISO/HEVC"));
    track_v.extend(elem(&[0xE0], &video_body));

    let mut audio_body = Vec::new();
    audio_body.extend(elem(&[0x9F], &[6]));
    let mut track_a = Vec::new();
    track_a.extend(elem(&[0x83], &[2]));
    track_a.extend(elem(&[0x86], b"A_EAC3"));
    track_a.extend(elem(&[0x22, 0xB5, 0x9C], b"eng"));
    track_a.extend(elem(&[0xE1], &audio_body));

    let mut tracks_body = Vec::new();
    tracks_body.extend(elem(&[0xAE], &track_v));
    tracks_body.extend(elem(&[0xAE], &track_a));
    let tracks = elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks_body);

    let mut seg_body = Vec::new();
    seg_body.extend(info);
    seg_body.extend(tracks);
    let segment = elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

    let mut bytes = Vec::new();
    bytes.extend(ebml);
    bytes.extend(segment);

    let probed = probe_mkv_from_head(Path::new("test.mkv"), &bytes, 1_000_000)
        .expect("should parse synthetic mkv");
    assert_eq!(probed.duration_ms, 90_000);
    assert_eq!(probed.title.as_deref(), Some("Test Film"));
    assert_eq!(probed.streams.len(), 2);
    assert_eq!(probed.streams[0].codec, "hevc");
    assert_eq!(probed.streams[0].width, Some(1920));
    assert_eq!(probed.streams[0].height, Some(1080));
    assert_eq!(probed.streams[1].codec, "eac3");
    assert_eq!(probed.streams[1].channels, Some(6));
    assert_eq!(probed.streams[1].language.as_deref(), Some("eng"));
}
