//! Pure-Rust codec identifier mapping shared by every demuxer and pipeline.
//!
//! The Android NDK FFI wrappers live in `ndk_ffi` and the threaded Android
//! pipeline in `android_pipeline` (both `#[cfg(target_os = "android")]`).
//! Keeping the MIME mapping platform-independent lets host tests validate
//! stream selection and the host pipeline without compiling any NDK code.

/// Map MKV/MP4/Ogg/FLAC codec identifiers to Android `AMediaCodec` MIME types.
#[must_use]
pub fn codec_id_to_mime(codec_id: &str) -> Option<&'static str> {
    let lower = codec_id.trim().to_ascii_lowercase();
    match lower.as_str() {
        "v_mpeg4/iso/avc" | "avc1" | "avc3" | "h264" | "x264" => Some("video/avc"),
        "v_mpegh/iso/hevc" | "hvc1" | "hev1" | "hevc" | "h265" => Some("video/hevc"),
        "v_vp9" | "vp09" | "vp9" => Some("video/x-vnd.on2.vp9"),
        "v_av1" | "av01" | "av1" => Some("video/av01"),
        "a_aac" | "mp4a" | "aac" | "aac_latm" | "mp4a.40.2" => Some("audio/mp4a-latm"),
        "a_opus" | "opus" => Some("audio/opus"),
        "a_mpeg/l3" | "mp3" | "mpeg/l3" => Some("audio/mpeg"),
        "a_flac" | "flac" => Some("audio/flac"),
        "a_ac3" | "ac-3" | "ac3" => Some("audio/ac3"),
        "a_eac3" | "ec-3" | "eac3" => Some("audio/eac3"),
        "a_vorbis" | "vorbis" => Some("audio/vorbis"),
        "a_alac" | "alac" => Some("audio/alac"),
        _ => None,
    }
}

/// Whether a codec id denotes raw interleaved PCM (handled without a codec).
#[must_use]
pub fn is_raw_pcm_codec(codec_id: &str) -> bool {
    let lower = codec_id.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_f64le"
    )
}


use crate::player::DemuxTrack;

const FLAC_BLOCK_HEADER: [u8; 4] = [0x80, 0x00, 0x00, 0x22];
const OPUS_PREROLL_NS: i64 = 80_000_000;
const OPUS_SAMPLE_RATE: i64 = 48_000;

/// Build the `csd-0..csd-n` buffers for `AMediaFormat_setBuffer`.
///
/// Normalises the container-specific codec private data:
/// - MP4 `mp4a` carries an `esds` box body; Android wants the raw
///   AudioSpecificConfig (`csd-0`).
/// - FLAC wants `"fLaC" + STREAMINFO block header + 34-byte STREAMINFO`.
/// - Opus wants `OpusHead` plus codec-delay (`csd-1`) and seek-preroll
///   (`csd-2`) in nanoseconds; MP4 `dOps` bodies are converted to `OpusHead`.
/// - Vorbis wants identification (`csd-0`) and setup (`csd-1`) headers.
/// - H.264/H.265/VP9/AV1 payloads are passed through as `csd-0`.
pub fn codec_configs(track: &DemuxTrack) -> Result<Vec<(String, Vec<u8>)>, String> {
    let codec = track.codec_id.trim().to_ascii_lowercase();
    if codec_id_to_mime(&track.codec_id).is_none() {
        return Err(format!("unsupported codec: {}", track.codec_id));
    }
    let private = track.codec_private.as_slice();
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    match codec.as_str() {
        "a_aac" | "mp4a" | "aac" | "mp4a.40.2" | "aac_latm" => {
            let asc = normalize_aac_private(private)?;
            if !asc.is_empty() {
                out.push(("csd-0".to_owned(), asc));
            }
        }
        "a_flac" | "flac" => {
            out.push(("csd-0".to_owned(), normalize_flac_private(private)?));
        }
        "a_opus" | "opus" => {
            let (head, pre_skip) = normalize_opus_private(private)?;
            let delay_ns = i64::from(pre_skip)
                .saturating_mul(1_000_000_000)
                / OPUS_SAMPLE_RATE;
            out.push(("csd-0".to_owned(), head));
            out.push(("csd-1".to_owned(), delay_ns.to_le_bytes().to_vec()));
            out.push(("csd-2".to_owned(), OPUS_PREROLL_NS.to_le_bytes().to_vec()));
        }
        "a_vorbis" | "vorbis" => {
            if private.starts_with(&[0x01]) && private.get(1..7) == Some(b"vorbis") {
                out.push(("csd-0".to_owned(), private.to_vec()));
            } else if !private.is_empty() {
                return Err("vorbis identification header missing".to_owned());
            }
            if let Some(setup) = track.extra_codec_config.first()
                && setup.get(1..7) == Some(b"vorbis")
            {
                out.push(("csd-1".to_owned(), setup.clone()));
            } else if !out.is_empty() {
                return Err("vorbis setup header missing".to_owned());
            }
        }
        _ => {
            if !private.is_empty() {
                out.push(("csd-0".to_owned(), private.to_vec()));
            }
        }
    }
    Ok(out)
}

fn normalize_aac_private(private: &[u8]) -> Result<Vec<u8>, String> {
    if private.is_empty() {
        return Err("aac codec configuration missing".to_owned());
    }
    if let Some(asc) = extract_audio_specific_config(private) {
        return Ok(asc);
    }
    // MKV stores the AudioSpecificConfig directly.
    Ok(private.to_vec())
}

fn extract_audio_specific_config(data: &[u8]) -> Option<Vec<u8>> {
    let mut offsets: Vec<usize> = vec![0];
    if data.len() >= 4 && data[..4] == [0, 0, 0, 0] {
        offsets.insert(0, 4);
    }
    for start in offsets {
        if let Some(asc) = parse_descriptor_list(&data[start..]) {
            return Some(asc);
        }
    }
    None
}

fn parse_descriptor_list(buf: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    while pos < buf.len() {
        let tag = buf[pos];
        pos += 1;
        let (len, used) = read_descriptor_len(&buf[pos..])?;
        pos += used;
        if pos.saturating_add(len) > buf.len() {
            return None;
        }
        let body = &buf[pos..pos + len];
        match tag {
            0x03 => {
                if let Some(asc) = parse_es_descriptor(body) {
                    return Some(asc);
                }
            }
            0x04 => {
                if let Some(asc) = parse_decoder_config_descriptor(body) {
                    return Some(asc);
                }
            }
            0x05 => {
                if (2..=16).contains(&body.len()) {
                    return Some(body.to_vec());
                }
            }
            _ => {}
        }
        pos += len;
    }
    None
}

fn parse_es_descriptor(body: &[u8]) -> Option<Vec<u8>> {
    if body.len() < 3 {
        return None;
    }
    let flags = body[2];
    let mut pos = 3usize;
    if flags & 0x80 != 0 {
        pos += 2;
    }
    if flags & 0x40 != 0 {
        let url_len = usize::from(*body.get(pos)?);
        pos += 1 + url_len;
    }
    if flags & 0x20 != 0 {
        pos += 2;
    }
    if pos >= body.len() {
        return None;
    }
    parse_descriptor_list(&body[pos..])
}

fn parse_decoder_config_descriptor(body: &[u8]) -> Option<Vec<u8>> {
    // objectTypeIndication(1) + streamType(1) + bufferSizeDB(3) +
    // maxBitrate(4) + avgBitrate(4) = 13 bytes.
    if body.len() < 13 {
        return None;
    }
    parse_descriptor_list(&body[13..])
}

fn read_descriptor_len(buf: &[u8]) -> Option<(usize, usize)> {
    let first = *buf.first()?;
    let mut len = usize::from(first & 0x7F);
    let mut used = 1usize;
    if first & 0x80 != 0 {
        len = 0;
        for index in 0..4 {
            let byte = *buf.get(index)?;
            len = (len << 7) | usize::from(byte & 0x7F);
            used = index + 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
    }
    Some((len, used))
}

fn normalize_flac_private(private: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(42);
    if private.starts_with(b"fLaC") {
        let take = private.len().min(42);
        out.extend_from_slice(&private[..take]);
        if take == 42 {
            return Ok(out);
        }
        // Truncated/missing STREAMINFO: fall through to the generic layouts.
        out.clear();
    }
    if private.starts_with(&FLAC_BLOCK_HEADER) && private.len() >= 38 {
        out.extend_from_slice(b"fLaC");
        out.extend_from_slice(&private[..38]);
        return Ok(out);
    }
    if private.len() >= 42 && private[4..8] == FLAC_BLOCK_HEADER {
        out.extend_from_slice(b"fLaC");
        out.extend_from_slice(&private[4..42]);
        return Ok(out);
    }
    if private.len() >= 34 {
        out.extend_from_slice(b"fLaC");
        out.extend_from_slice(&FLAC_BLOCK_HEADER);
        out.extend_from_slice(&private[..34]);
        return Ok(out);
    }
    Err("flac STREAMINFO missing".to_owned())
}

fn normalize_opus_private(private: &[u8]) -> Result<(Vec<u8>, u16), String> {
    if private.starts_with(b"OpusHead") {
        if private.len() < 19 {
            return Err("truncated OpusHead".to_owned());
        }
        let pre_skip = u16::from_le_bytes([private[10], private[11]]);
        return Ok((private.to_vec(), pre_skip));
    }
    // MP4 `dOps`: version(1), channels(1), pre_skip(2 BE), input_rate(4 BE),
    // output_gain(2 BE), mapping_family(1), [stream_count, coupled_count,
    // channel_mapping...]. Convert to a canonical OpusHead.
    if private.len() < 11 {
        return Err("opus codec configuration missing".to_owned());
    }
    let version = private[0];
    let channels = private[1];
    let pre_skip = u16::from_be_bytes([private[2], private[3]]);
    let input_rate = u32::from_be_bytes([private[4], private[5], private[6], private[7]]);
    let gain = i16::from_be_bytes([private[8], private[9]]);
    let mapping = private[10];
    let mut head = Vec::with_capacity(19 + private.len().saturating_sub(11));
    head.extend_from_slice(b"OpusHead");
    head.push(version);
    head.push(channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&input_rate.to_le_bytes());
    head.extend_from_slice(&gain.to_le_bytes());
    head.push(mapping);
    if mapping != 0 {
        if private.len() < 13 {
            return Err("truncated dOps channel mapping".to_owned());
        }
        let stream_count = private[11];
        let coupled_count = private[12];
        head.push(stream_count);
        head.push(coupled_count);
        head.extend_from_slice(&private[13..]);
    }
    Ok((head, pre_skip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_mkv_mp4_and_audio_codecs_to_android_mimes() {
        assert_eq!(codec_id_to_mime("V_MPEG4/ISO/AVC"), Some("video/avc"));
        assert_eq!(codec_id_to_mime("avc1"), Some("video/avc"));
        assert_eq!(codec_id_to_mime("hvc1"), Some("video/hevc"));
        assert_eq!(codec_id_to_mime("A_OPUS"), Some("audio/opus"));
        assert_eq!(codec_id_to_mime("ec-3"), Some("audio/eac3"));
        assert_eq!(codec_id_to_mime("mp4a"), Some("audio/mp4a-latm"));
        assert_eq!(codec_id_to_mime("Opus"), Some("audio/opus"));
        assert_eq!(codec_id_to_mime("fLaC"), Some("audio/flac"));
        assert_eq!(codec_id_to_mime("A_VORBIS"), Some("audio/vorbis"));
        assert_eq!(codec_id_to_mime("unknown"), None);
    }

    fn track(codec: &str, private: Vec<u8>, extra: Vec<Vec<u8>>) -> crate::player::DemuxTrack {
        crate::player::DemuxTrack {
            track_number: 1,
            kind: crate::player::TrackKind::Audio,
            codec_id: codec.to_owned(),
            language: None,
            name: None,
            width: None,
            height: None,
            sample_rate: Some(48_000),
            channels: Some(2),
            codec_private: private,
            extra_codec_config: extra,
            is_default: true,
        }
    }

    fn desc(tag: u8, body: &[u8]) -> Vec<u8> {
        assert!(body.len() < 128);
        let mut out = vec![tag, body.len() as u8];
        out.extend_from_slice(body);
        out
    }

    fn esds_with_asc(asc: &[u8]) -> Vec<u8> {
        let dsi = desc(0x05, asc);
        let mut decoder_config = vec![0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        decoder_config.extend_from_slice(&dsi);
        let mut es_body = vec![0x00, 0x01, 0x00];
        es_body.extend_from_slice(&desc(0x04, &decoder_config));
        let mut esds = vec![0, 0, 0, 0];
        esds.extend_from_slice(&desc(0x03, &es_body));
        esds
    }

    #[test]
    fn extracts_audio_specific_config_from_mp4_esds_and_mkv() {
        let esds = esds_with_asc(&[0x12, 0x10]);
        let configs = codec_configs(&track("mp4a", esds, Vec::new())).unwrap_or_default();
        assert_eq!(configs, vec![("csd-0".to_owned(), vec![0x12, 0x10])]);
        let configs = codec_configs(&track("A_AAC", vec![0x12, 0x10], Vec::new())).unwrap_or_default();
        assert_eq!(configs, vec![("csd-0".to_owned(), vec![0x12, 0x10])]);
    }

    #[test]
    fn normalises_flac_private_data_to_42_byte_csd() {
        let mut streaminfo = vec![0u8; 34];
        streaminfo[0] = 0x12;
        let mut mkv = vec![0x80, 0x00, 0x00, 0x22];
        mkv.extend_from_slice(&streaminfo);
        let configs = codec_configs(&track("A_FLAC", mkv.clone(), Vec::new())).unwrap_or_default();
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].0, "csd-0");
        assert_eq!(configs[0].1.len(), 42);
        assert_eq!(&configs[0].1[..4], b"fLaC");
        assert_eq!(&configs[0].1[4..8], &[0x80, 0x00, 0x00, 0x22]);
        assert_eq!(configs[0].1[8], 0x12);

        let mut dfla = vec![0, 0, 0, 0];
        dfla.extend_from_slice(&mkv);
        let configs = codec_configs(&track("fLaC", dfla, Vec::new())).unwrap_or_default();
        assert_eq!(configs[0].1.len(), 42);
        assert_eq!(&configs[0].1[..4], b"fLaC");
    }

    #[test]
    fn converts_opus_private_data_and_mp4_dops_to_csd_triplet() {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 2, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0, 0, 0]);
        let configs = codec_configs(&track("A_OPUS", head.clone(), Vec::new())).unwrap_or_default();
        assert_eq!(configs.len(), 3);
        assert_eq!(configs[0].1, head);
        let delay = i64::from_le_bytes(configs[1].1.clone().try_into().unwrap_or([0; 8]));
        assert_eq!(delay, 312 * 1_000_000_000 / 48_000);
        let preroll = i64::from_le_bytes(configs[2].1.clone().try_into().unwrap_or([0; 8]));
        assert_eq!(preroll, 80_000_000);

        // MP4 dOps: v0, 2 channels, pre_skip=312 BE, 48000 BE, gain=0, mapping=0.
        let dops = vec![0u8, 2, 0x01, 0x38, 0x00, 0x00, 0xBB, 0x80, 0, 0, 0];
        let configs = codec_configs(&track("Opus", dops, Vec::new())).unwrap_or_default();
        let head = &configs[0].1;
        assert_eq!(&head[..8], b"OpusHead");
        assert_eq!(head[8], 0);
        assert_eq!(head[9], 2);
        assert_eq!(u16::from_le_bytes([head[10], head[11]]), 312);
        assert_eq!(u32::from_le_bytes([head[12], head[13], head[14], head[15]]), 48_000);
        assert_eq!(head[18], 0);
    }

    #[test]
    fn passes_through_video_and_vorbis_headers() {
        let avcc = vec![0x01, 0x64, 0x00, 0x1F, 0xFF];
        let mut video = track("avc1", avcc.clone(), Vec::new());
        video.kind = crate::player::TrackKind::Video;
        let configs = codec_configs(&video).unwrap_or_default();
        assert_eq!(configs, vec![("csd-0".to_owned(), avcc)]);

        let mut ident = vec![0x01];
        ident.extend_from_slice(b"vorbis");
        ident.extend_from_slice(&[0u8; 16]);
        let mut setup = vec![0x05];
        setup.extend_from_slice(b"vorbis");
        setup.extend_from_slice(&[0u8; 8]);
        let configs = codec_configs(&track("A_VORBIS", ident.clone(), vec![setup.clone()])).unwrap_or_default();
        assert_eq!(
            configs,
            vec![("csd-0".to_owned(), ident), ("csd-1".to_owned(), setup)]
        );
    }

    #[test]
    fn identifies_raw_pcm_codecs() {
        assert!(is_raw_pcm_codec("pcm_s16le"));
        assert!(is_raw_pcm_codec("PCM_F32LE"));
        assert!(!is_raw_pcm_codec("mp3"));
        assert!(!is_raw_pcm_codec("aac"));
    }
}
