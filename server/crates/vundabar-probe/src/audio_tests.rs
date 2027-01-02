//! Synthetic byte-stream unit tests for [`super`] (zero external audio files).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

use super::*;

fn push_vc(out: &mut Vec<u8>, tags: &[(&str, &str)]) {
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(b"test");
    out.extend_from_slice(&(tags.len() as u32).to_le_bytes());
    for (k, v) in tags {
        let line = format!("{k}={v}");
        out.extend_from_slice(&(line.len() as u32).to_le_bytes());
        out.extend_from_slice(line.as_bytes());
    }
}

fn flac_block(t: u8, last: bool, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![t | if last { 0x80 } else { 0 }];
    b.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
    b.extend_from_slice(payload);
    b
}

fn streaminfo(sr: u32, ch: u8, bps: u8, samples: u64) -> [u8; 34] {
    let mut p = [0u8; 34];
    p[10] = (sr >> 12) as u8;
    p[11] = (sr >> 4) as u8;
    p[12] = (((sr & 0x0F) as u8) << 4) | (((ch - 1) & 0x07) << 1) | (((bps - 1) >> 4) & 0x01);
    p[13] = (((bps - 1) & 0x0F) << 4) | (((samples >> 32) & 0x0F) as u8);
    p[14..18].copy_from_slice(&(samples as u32).to_be_bytes());
    p
}

fn ogg_page(serial: u32, granule: i64, ht: u8, body: &[u8]) -> Vec<u8> {
    let mut p = b"OggS\x00".to_vec();
    p.push(ht);
    p.extend_from_slice(&granule.to_le_bytes());
    p.extend_from_slice(&serial.to_le_bytes());
    p.extend_from_slice(&[0u8; 8]);
    let (mut rem, mut segs) = (body.len(), Vec::new());
    while rem >= 255 {
        segs.push(255u8);
        rem -= 255;
    }
    segs.push(rem as u8);
    p.push(segs.len() as u8);
    p.extend_from_slice(&segs);
    p.extend_from_slice(body);
    p
}

fn id3_frame(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut f = id.to_vec();
    f.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(payload);
    f
}

#[test]
fn parses_flac_metadata_and_skips_picture_offset() {
    let mut bytes = b"fLaC".to_vec();
    bytes.extend_from_slice(&flac_block(0, false, &streaminfo(44_100, 2, 16, 441_000)));
    let pic_off = (bytes.len() + 4) as u64;
    bytes.extend_from_slice(&flac_block(6, false, &[0xAA; 128]));
    let mut vc = Vec::new();
    push_vc(
        &mut vc,
        &[
            ("TITLE", "Morning Light"),
            ("ARTIST", "Ada"),
            ("ALBUMARTIST", "Ada Band"),
            ("ALBUM", "Dawn"),
            ("TRACKNUMBER", "3/10"),
            ("DISCNUMBER", "1/2"),
            ("DATE", "2024-05-01"),
            ("ISRC", "USRC17607839"),
            ("MUSICBRAINZ_TRACKID", "rec-1"),
            ("MUSICBRAINZ_ALBUMID", "rel-1"),
        ],
    );
    bytes.extend_from_slice(&flac_block(4, true, &vc));
    let m = probe_audio_bytes(&bytes, None, bytes.len() as u64).expect("flac");
    assert_eq!(m.container, "flac");
    assert_eq!(m.codec, "flac");
    assert_eq!(
        (m.sample_rate, m.channels, m.bits_per_sample),
        (Some(44_100), Some(2), Some(16))
    );
    assert_eq!(m.duration_ms, Some(10_000));
    assert_eq!(m.title.as_deref(), Some("Morning Light"));
    assert_eq!(m.artist.as_deref(), Some("Ada"));
    assert_eq!(m.album_artist.as_deref(), Some("Ada Band"));
    assert_eq!(m.album.as_deref(), Some("Dawn"));
    assert_eq!(
        (m.track_no, m.disc_no, m.year),
        (Some(3), Some(1), Some(2024))
    );
    assert_eq!(m.isrc.as_deref(), Some("USRC17607839"));
    assert_eq!(m.mb_recording_id.as_deref(), Some("rec-1"));
    assert_eq!(m.mb_release_id.as_deref(), Some("rel-1"));
    assert_eq!(
        (m.has_embedded_cover, m.cover_offset, m.cover_len),
        (true, Some(pic_off), Some(128))
    );
}

#[test]
fn flac_path_probe_skips_picture_larger_than_64k() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("big-art.flac");
    let mut big = b"fLaC".to_vec();
    big.extend_from_slice(&flac_block(0, false, &streaminfo(96_000, 2, 24, 192_000)));
    let big_off = (big.len() + 4) as u64;
    let pic_len = 80 * 1024usize;
    big.extend_from_slice(&flac_block(6, false, &vec![0x55; pic_len]));
    let mut vc = Vec::new();
    push_vc(&mut vc, &[("TITLE", "Past Cover")]);
    big.extend_from_slice(&flac_block(4, true, &vc));
    std::fs::write(&path, &big).expect("write");

    let m = probe_audio_path(&path).expect("probe flac path");
    assert_eq!(m.sample_rate, Some(96_000));
    assert_eq!(m.bits_per_sample, Some(24));
    assert_eq!(m.duration_ms, Some(2_000));
    assert_eq!(m.title.as_deref(), Some("Past Cover"));
    assert_eq!(m.cover_offset, Some(big_off));
    assert_eq!(m.cover_len, Some(pic_len as u64));
}

#[test]
fn parses_wav_and_ogg_opus_vorbis() {
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36u32 + 384_000).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&192_000u32.to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&384_000u32.to_le_bytes());
    let w = probe_audio_bytes(&wav, None, 384_044).expect("wav");
    assert_eq!((w.container.as_str(), w.codec.as_str()), ("wav", "pcm"));
    assert_eq!(
        (w.sample_rate, w.channels, w.bits_per_sample),
        (Some(48_000), Some(2), Some(16))
    );
    assert_eq!((w.duration_ms, w.bit_rate), (Some(2_000), Some(1_536_000)));

    let mut oh = b"OpusHead\x01\x02".to_vec();
    oh.extend_from_slice(&312u16.to_le_bytes());
    oh.extend_from_slice(&48_000u32.to_le_bytes());
    oh.extend_from_slice(&[0, 0, 0]);
    let mut ot = b"OpusTags".to_vec();
    push_vc(&mut ot, &[("TITLE", "Echo"), ("ARTIST", "Kai")]);
    let mut o_head = ogg_page(42, 0, 0x02, &oh);
    o_head.extend_from_slice(&ogg_page(42, 0, 0x00, &ot));
    let o_tail = ogg_page(42, 96_312, 0x04, b"end");
    let o = probe_audio_bytes(&o_head, Some(&o_tail), 20_000).expect("opus");
    assert_eq!((o.container.as_str(), o.codec.as_str()), ("ogg", "opus"));
    assert_eq!((o.sample_rate, o.duration_ms), (Some(48_000), Some(2_000)));
    assert_eq!(
        (o.title.as_deref(), o.artist.as_deref()),
        (Some("Echo"), Some("Kai"))
    );

    let mut vh = b"\x01vorbis\x00\x00\x00\x00\x02".to_vec();
    vh.extend_from_slice(&44_100u32.to_le_bytes());
    vh.extend_from_slice(&0u32.to_le_bytes());
    vh.extend_from_slice(&192_000u32.to_le_bytes());
    vh.extend_from_slice(&[0u8; 6]);
    let mut vt = b"\x03vorbis".to_vec();
    push_vc(&mut vt, &[("TITLE", "Mist"), ("ALBUM", "Fog")]);
    let mut v_head = ogg_page(7, 0, 0x02, &vh);
    v_head.extend_from_slice(&ogg_page(7, 0, 0x00, &vt));
    let v_tail = ogg_page(7, 132_300, 0x04, b"end");
    let v = probe_audio_bytes(&v_head, Some(&v_tail), 30_000).expect("vorbis");
    assert_eq!(
        (v.codec.as_str(), v.sample_rate, v.duration_ms),
        ("vorbis", Some(44_100), Some(3_000))
    );
    assert_eq!(
        (v.title.as_deref(), v.album.as_deref()),
        (Some("Mist"), Some("Fog"))
    );
}

#[test]
fn parses_mp3_id3v2_apic_xing_vbri_and_cbr() {
    let mut frames = Vec::new();
    for (id, p) in [
        (b"TIT2", b"\x03Night Drive".as_slice()),
        (b"TPE1", b"\x00Nova"),
        (b"TALB", b"\x03Neon"),
        (b"TRCK", b"\x0304/12"),
        (b"TPOS", b"\x032"),
        (b"TYER", b"\x032023"),
        (b"TSRC", b"\x03GBAYE0601498"),
        (b"TXXX", b"\x03MusicBrainz Track Id\0mb-rec-42"),
    ] {
        frames.extend_from_slice(&id3_frame(id, p));
    }
    let apic_off = (10 + frames.len() + 10) as u64;
    frames.extend_from_slice(&id3_frame(b"APIC", &vec![0xFF; 256]));
    let n = frames.len() as u32;
    let mut mp3 = b"ID3\x03\x00\x00".to_vec();
    mp3.extend_from_slice(&[
        ((n >> 21) & 0x7F) as u8,
        ((n >> 14) & 0x7F) as u8,
        ((n >> 7) & 0x7F) as u8,
        (n & 0x7F) as u8,
    ]);
    mp3.extend_from_slice(&frames);
    mp3.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    mp3.extend_from_slice(&[0u8; 32]);
    mp3.extend_from_slice(b"Xing");
    mp3.extend_from_slice(&1u32.to_be_bytes());
    mp3.extend_from_slice(&100u32.to_be_bytes());
    mp3.resize(mp3.len() + 300, 0);
    let m = probe_audio_bytes(&mp3, None, mp3.len() as u64).expect("mp3 xing");
    assert_eq!((m.container.as_str(), m.codec.as_str()), ("mp3", "mp3"));
    assert_eq!(
        (m.sample_rate, m.channels, m.duration_ms),
        (Some(44_100), Some(2), Some(2_612))
    );
    assert_eq!(m.title.as_deref(), Some("Night Drive"));
    assert_eq!(m.artist.as_deref(), Some("Nova"));
    assert_eq!(m.album.as_deref(), Some("Neon"));
    assert_eq!(
        (m.track_no, m.disc_no, m.year),
        (Some(4), Some(2), Some(2023))
    );
    assert_eq!(m.isrc.as_deref(), Some("GBAYE0601498"));
    assert_eq!(m.mb_recording_id.as_deref(), Some("mb-rec-42"));
    assert_eq!(
        (m.has_embedded_cover, m.cover_offset, m.cover_len),
        (true, Some(apic_off), Some(256))
    );

    let mut vbri = vec![0xFF, 0xFB, 0x90, 0x00];
    vbri.extend_from_slice(&[0u8; 32]);
    vbri.extend_from_slice(b"VBRI");
    vbri.extend_from_slice(&[0u8; 10]);
    vbri.extend_from_slice(&200u32.to_be_bytes());
    vbri.resize(417, 0);
    assert_eq!(
        probe_audio_bytes(&vbri, None, vbri.len() as u64)
            .expect("mp3 vbri")
            .duration_ms,
        Some(5_224)
    );

    let mut cbr = vec![0u8; 834];
    cbr[0..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    cbr[417..421].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    assert_eq!(
        probe_audio_bytes(&cbr, None, 16_000)
            .expect("mp3 cbr")
            .duration_ms,
        Some(1_000)
    );
}
