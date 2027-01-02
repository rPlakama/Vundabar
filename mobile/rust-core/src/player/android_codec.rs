//! Codec format construction and PCM sample conversion for the Android
//! decode worker (kept separate so each source file stays under the 800-LOC
//! modularity budget).

use std::ffi::CString;
use std::sync::Arc;

use crate::player::DemuxTrack;
use crate::player::ndk_ffi::{
    AMEDIAFORMAT_KEY_CHANNEL_COUNT, AMEDIAFORMAT_KEY_HEIGHT, AMEDIAFORMAT_KEY_MIME,
    AMEDIAFORMAT_KEY_SAMPLE_RATE, AMEDIAFORMAT_KEY_WIDTH, MediaCodec, MediaFormat, SendWindow,
};
use crate::player::ndk_media::{codec_configs, codec_id_to_mime};

pub(super) fn pcm_output_to_f32(bytes: &[u8], encoding: i32) -> Result<Vec<f32>, String> {
    match encoding {
        2 => {
            let mut out = Vec::with_capacity(bytes.len() / 2);
            for chunk in bytes.chunks_exact(2) {
                out.push(f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32_768.0);
            }
            Ok(out)
        }
        4 => {
            let mut out = Vec::with_capacity(bytes.len() / 4);
            for chunk in bytes.chunks_exact(4) {
                out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            Ok(out)
        }
        3 => Ok(bytes
            .iter()
            .map(|byte| (f32::from(*byte) - 128.0) / 128.0)
            .collect()),
        other => Err(format!("unsupported decoder PCM encoding {other}")),
    }
}

fn build_format(track: &DemuxTrack) -> Result<(MediaFormat, &'static str), String> {
    let mime = codec_id_to_mime(&track.codec_id)
        .ok_or_else(|| format!("unsupported codec: {}", track.codec_id))?;
    let format = MediaFormat::new()?;
    format.set_string(AMEDIAFORMAT_KEY_MIME, mime);
    for (key, data) in codec_configs(track)? {
        let name = CString::new(key).map_err(|_| "invalid codec config key".to_owned())?;
        format.set_buffer(&name, &data);
    }
    Ok((format, mime))
}

pub(super) fn create_video_codec(
    track: &DemuxTrack,
    window: Option<&Arc<SendWindow>>,
) -> Result<MediaCodec, String> {
    let (format, mime) = build_format(track)?;
    if let (Some(width), Some(height)) = (track.width, track.height) {
        if let Ok(width) = i32::try_from(width) {
            format.set_int32(AMEDIAFORMAT_KEY_WIDTH, width);
        }
        if let Ok(height) = i32::try_from(height) {
            format.set_int32(AMEDIAFORMAT_KEY_HEIGHT, height);
        }
    }
    let mime_c = CString::new(mime).map_err(|_| "invalid mime type".to_owned())?;
    let mut codec = MediaCodec::create_decoder(&mime_c)?;
    let surface = window.map_or(std::ptr::null_mut(), |window| window.as_ptr());
    codec.configure(&format, surface)?;
    codec.start()?;
    Ok(codec)
}

pub(super) fn create_audio_codec(track: &DemuxTrack) -> Result<MediaCodec, String> {
    let (format, mime) = build_format(track)?;
    let channels = track.channels.unwrap_or(2).clamp(1, 8);
    let rate = track.sample_rate.unwrap_or(48_000).clamp(8_000, 192_000);
    format.set_int32(AMEDIAFORMAT_KEY_CHANNEL_COUNT, i32::try_from(channels).unwrap_or(2));
    if let Ok(rate) = i32::try_from(rate) {
        format.set_int32(AMEDIAFORMAT_KEY_SAMPLE_RATE, rate);
    }
    let mime_c = CString::new(mime).map_err(|_| "invalid mime type".to_owned())?;
    let mut codec = MediaCodec::create_decoder(&mime_c)?;
    codec.configure(&format, std::ptr::null_mut())?;
    codec.start()?;
    Ok(codec)
}
