//! Unified dispatch for pure-Rust streaming audio demuxers (MP3, FLAC, Ogg
//! Opus/Vorbis, WAV PCM). Used by the Listen path over authenticated HTTP
//! Range streams as well as local/offline files.

use std::sync::Arc;

use crate::player::demux_adts::AdtsDemuxer;
use crate::player::demux_aiff::AiffDemuxer;
use crate::player::demux_flac::FlacDemuxer;
use crate::player::demux_mp3::Mp3Demuxer;
use crate::player::demux_ogg::OggDemuxer;
use crate::player::demux_wav::WavDemuxer;
use crate::player::reader::MediaSource;
use crate::player::{DemuxPacket, DemuxTrack};

/// Container families recognised by magic-byte sniffing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind {
    Mp4,
    Mkv,
    Flac,
    Ogg,
    Wav,
    Aiff,
    Adts,
    Mp3,
    Unknown,
}

/// Sniff the container family from the first bytes of a stream. ID3v2-prefixed
/// streams are classified by the payload that follows the tag so ID3+FLAC is
/// not mistaken for MP3.
pub async fn sniff_container(source: &Arc<MediaSource>) -> Result<ContainerKind, String> {
    let mut offset = 0u64;
    for _ in 0..4 {
        let head = source
            .read_at(offset, 32)
            .await
            .map_err(|err| format!("media probe failed: {err}"))?;
        if head.is_empty() {
            return Ok(ContainerKind::Unknown);
        }
        if head.len() >= 10 && &head[..3] == b"ID3" {
            let size = ((u64::from(head[6] & 0x7F)) << 21)
                | ((u64::from(head[7] & 0x7F)) << 14)
                | ((u64::from(head[8] & 0x7F)) << 7)
                | u64::from(head[9] & 0x7F);
            let mut skip = 10 + size;
            if head[5] & 0x10 != 0 {
                skip = skip.saturating_add(10);
            }
            offset = offset.saturating_add(skip);
            continue;
        }
        return Ok(match magic_kind(&head) {
            ContainerKind::Unknown if offset > 0 => ContainerKind::Mp3,
            kind => kind,
        });
    }
    Ok(ContainerKind::Unknown)
}

fn magic_kind(head: &[u8]) -> ContainerKind {
    if head.len() >= 4 && &head[..4] == b"fLaC" {
        return ContainerKind::Flac;
    }
    if head.len() >= 4 && &head[..4] == b"OggS" {
        return ContainerKind::Ogg;
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return ContainerKind::Wav;
    }
    if head.len() >= 4 && head[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return ContainerKind::Mkv;
    }
    if head.len() >= 8 {
        let fourcc = &head[4..8];
        if matches!(
            fourcc,
            b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"styp" | b"mfra"
        ) {
            return ContainerKind::Mp4;
        }
    }
    if head.len() >= 12
        && &head[..4] == b"FORM"
        && (&head[8..12] == b"AIFF" || &head[8..12] == b"AIFC")
    {
        return ContainerKind::Aiff;
    }
    if head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xF6) == 0xF0 {
        return ContainerKind::Adts;
    }
    if head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0 {
        return ContainerKind::Mp3;
    }
    ContainerKind::Unknown
}

fn hint_kind(mime_type: Option<&str>, url: &str) -> ContainerKind {
    let mime = mime_type.unwrap_or("").trim().to_ascii_lowercase();
    if mime == "audio/mpeg" || mime == "audio/mp3" {
        return ContainerKind::Mp3;
    }
    if mime == "audio/flac" || mime == "audio/x-flac" {
        return ContainerKind::Flac;
    }
    if mime == "audio/ogg" || mime == "audio/opus" || mime == "audio/vorbis" {
        return ContainerKind::Ogg;
    }
    if mime == "audio/wav" || mime == "audio/x-wav" || mime == "audio/wave" {
        return ContainerKind::Wav;
    }
    if mime == "audio/aiff" || mime == "audio/x-aiff" {
        return ContainerKind::Aiff;
    }
    if mime == "audio/aac" || mime == "audio/aacp" {
        return ContainerKind::Adts;
    }
    if mime.contains("mp4") || mime == "audio/x-m4a" || mime == "audio/m4a" {
        return ContainerKind::Mp4;
    }
    if mime.contains("matroska") || mime == "video/webm" || mime == "audio/webm" {
        return ContainerKind::Mkv;
    }
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    if path.ends_with(".mp3") {
        ContainerKind::Mp3
    } else if path.ends_with(".flac") || path.ends_with(".fl") {
        ContainerKind::Flac
    } else if path.ends_with(".ogg") || path.ends_with(".oga") || path.ends_with(".opus") {
        ContainerKind::Ogg
    } else if path.ends_with(".wav") {
        ContainerKind::Wav
    } else if path.ends_with(".aiff") || path.ends_with(".aif") || path.ends_with(".aifc") {
        ContainerKind::Aiff
    } else if path.ends_with(".aac") {
        ContainerKind::Adts
    } else if path.ends_with(".m4a") || path.ends_with(".mp4") || path.ends_with(".mov") {
        ContainerKind::Mp4
    } else if path.ends_with(".mkv") || path.ends_with(".webm") || path.ends_with(".mka") {
        ContainerKind::Mkv
    } else {
        ContainerKind::Unknown
    }
}

/// Pure-Rust audio demuxer dispatch.
pub enum AudioDemuxer {
    Mp3(Mp3Demuxer),
    Flac(FlacDemuxer),
    Ogg(OggDemuxer),
    Wav(WavDemuxer),
    Aiff(AiffDemuxer),
    Adts(AdtsDemuxer),
}

impl AudioDemuxer {
    /// Open an audio demuxer after container sniffing. `preferred` can be
    /// supplied by the caller when magic sniffing is inconclusive.
    pub async fn open(
        source: Arc<MediaSource>,
        duration_hint_ms: i64,
        preferred: ContainerKind,
    ) -> Result<Self, String> {
        let mut kind = sniff_container(&source).await?;
        if kind == ContainerKind::Unknown {
            kind = preferred;
        }
        match kind {
            ContainerKind::Flac => Ok(Self::Flac(
                FlacDemuxer::open(source, duration_hint_ms).await?,
            )),
            ContainerKind::Ogg => Ok(Self::Ogg(
                OggDemuxer::open(source, duration_hint_ms).await?,
            )),
            ContainerKind::Wav => Ok(Self::Wav(WavDemuxer::open(source).await?)),
            ContainerKind::Aiff => Ok(Self::Aiff(AiffDemuxer::open(source).await?)),
            ContainerKind::Adts => Ok(Self::Adts(
                AdtsDemuxer::open(source, duration_hint_ms).await?,
            )),
            ContainerKind::Mp3 => Ok(Self::Mp3(
                Mp3Demuxer::open(source, duration_hint_ms).await?,
            )),
            ContainerKind::Mp4 => Err("mp4 container must use the MP4 demuxer".to_owned()),
            ContainerKind::Mkv => Err("mkv container must use the MKV demuxer".to_owned()),
            ContainerKind::Unknown => Err("unrecognized audio container".to_owned()),
        }
    }

    #[must_use]
    pub fn track(&self) -> &DemuxTrack {
        match self {
            Self::Mp3(demuxer) => demuxer.track(),
            Self::Flac(demuxer) => demuxer.track(),
            Self::Ogg(demuxer) => demuxer.track(),
            Self::Wav(demuxer) => demuxer.track(),
            Self::Aiff(demuxer) => demuxer.track(),
            Self::Adts(demuxer) => demuxer.track(),
        }
    }

    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        match self {
            Self::Mp3(demuxer) => demuxer.duration_ms(),
            Self::Flac(demuxer) => demuxer.duration_ms(),
            Self::Ogg(demuxer) => demuxer.duration_ms(),
            Self::Wav(demuxer) => demuxer.duration_ms(),
            Self::Aiff(demuxer) => demuxer.duration_ms(),
            Self::Adts(demuxer) => demuxer.duration_ms(),
        }
    }

    #[must_use]
    pub fn container_name(&self) -> &'static str {
        match self {
            Self::Mp3(_) => "mp3",
            Self::Flac(_) => "flac",
            Self::Ogg(_) => "ogg",
            Self::Wav(_) => "wav",
            Self::Aiff(_) => "aiff",
            Self::Adts(_) => "aac",
        }
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        match self {
            Self::Mp3(demuxer) => demuxer.next_packet().await,
            Self::Flac(demuxer) => demuxer.next_packet().await,
            Self::Ogg(demuxer) => demuxer.next_packet().await,
            Self::Wav(demuxer) => demuxer.next_packet().await,
            Self::Aiff(demuxer) => demuxer.next_packet().await,
            Self::Adts(demuxer) => demuxer.next_packet().await,
        }
    }

    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        match self {
            Self::Mp3(demuxer) => demuxer.seek(target_ms).await,
            Self::Flac(demuxer) => demuxer.seek(target_ms).await,
            Self::Ogg(demuxer) => demuxer.seek(target_ms).await,
            Self::Wav(demuxer) => demuxer.seek(target_ms).await,
            Self::Aiff(demuxer) => demuxer.seek(target_ms).await,
            Self::Adts(demuxer) => demuxer.seek(target_ms).await,
        }
    }
}

/// Infer a container hint from a MIME type or URL extension (fallback when
/// magic sniffing is inconclusive).
#[must_use]
pub fn infer_container(mime_type: Option<&str>, url: &str) -> ContainerKind {
    hint_kind(mime_type, url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_sniffing_covers_supported_containers() {
        assert_eq!(magic_kind(b"fLaC\x80\x00\x00\x22"), ContainerKind::Flac);
        assert_eq!(magic_kind(b"OggS\x00\x02"), ContainerKind::Ogg);
        assert_eq!(
            magic_kind(b"RIFF\x00\x00\x00\x00WAVEfmt "),
            ContainerKind::Wav
        );
        assert_eq!(
            magic_kind(&[0x1A, 0x45, 0xDF, 0xA3, 0x80]),
            ContainerKind::Mkv
        );
        assert_eq!(magic_kind(b"\x00\x00\x00\x18ftypisom"), ContainerKind::Mp4);
        assert_eq!(magic_kind(&[0xFF, 0xFB, 0x90, 0x00]), ContainerKind::Mp3);
        assert_eq!(magic_kind(b"ID3\x04\x00\x00"), ContainerKind::Unknown);
        assert_eq!(magic_kind(b"nonsense"), ContainerKind::Unknown);
    }

    #[test]
    fn mime_and_extension_fallbacks() {
        assert_eq!(infer_container(Some("audio/flac"), "/x"), ContainerKind::Flac);
        assert_eq!(infer_container(Some("AUDIO/MPEG"), "/x"), ContainerKind::Mp3);
        assert_eq!(infer_container(None, "/api/v1/listen/stream/direct/5"), ContainerKind::Unknown);
        assert_eq!(infer_container(None, "/x/song.opus?token=1"), ContainerKind::Ogg);
        assert_eq!(infer_container(None, "/x/song.m4a"), ContainerKind::Mp4);
        assert_eq!(infer_container(None, "/x/movie.mkv"), ContainerKind::Mkv);
        assert_eq!(infer_container(Some("video/x-matroska"), "/x"), ContainerKind::Mkv);
    }
}
