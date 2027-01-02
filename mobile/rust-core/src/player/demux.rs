//! Unified streaming demuxer opening + dispatch.
//!
//! Selection order: HLS hint → magic-byte sniffing of the bounded source →
//! MIME type / URL extension fallback. Every branch is bounded: only metadata
//! (MP4 `moov`, MKV `Info`/`Tracks`/`Cues`/`SeekHead`, HLS init) is buffered,
//! never media payloads or whole files.

use std::sync::Arc;

use crate::player::audio_demux::{AudioDemuxer, ContainerKind, sniff_container};
use crate::player::demux_flac::FlacDemuxer;
use crate::player::demux_hls::HlsFmp4Demuxer;
use crate::player::demux_mp3::Mp3Demuxer;
use crate::player::demux_ogg::OggDemuxer;
use crate::player::demux_wav::WavDemuxer;
use crate::player::http::HttpConfig;
use crate::player::mkv_stream::MkvStreamDemuxer;
use crate::player::mp4_file::Mp4FileDemuxer;
use crate::player::queue::is_audio_only_hint;
use crate::player::reader::MediaSource;
use crate::player::{DemuxPacket, DemuxTrack, QueueItem};

/// Metadata for an opened stream.
#[derive(Debug, Clone)]
pub struct StreamInfo {
    pub tracks: Vec<DemuxTrack>,
    pub duration_ms: i64,
    pub container: &'static str,
    pub audio_only: bool,
}

/// Opening hints derived from a queue item / legacy open request.
#[derive(Debug, Clone, Default)]
pub struct DemuxHint {
    pub is_hls: bool,
    pub audio_only: bool,
    pub hls_start_ms: i64,
    pub duration_ms: i64,
    pub mime_type: Option<String>,
}

impl DemuxHint {
    #[must_use]
    pub fn from_item(item: &QueueItem) -> Self {
        Self {
            is_hls: item.is_hls,
            audio_only: is_audio_only_hint(item) && !item.is_hls,
            hls_start_ms: item.hls_start_ms.max(0),
            duration_ms: item.duration_ms.max(0),
            mime_type: item.mime_type.clone(),
        }
    }
}

enum DemuxerKind {
    Mp4(Mp4FileDemuxer),
    Mkv(MkvStreamDemuxer),
    Hls(HlsFmp4Demuxer),
    Audio(AudioDemuxer),
}

/// Opened streaming demuxer plus its static [`StreamInfo`].
pub struct StreamDemuxer {
    kind: DemuxerKind,
    info: StreamInfo,
}

impl StreamDemuxer {
    /// Open a stream. For HLS, `source` may be `None` (the playlist/segment
    /// fetcher uses `http_config` directly). For all other containers a
    /// bounded [`MediaSource`] is required.
    pub async fn open(
        source: Option<Arc<MediaSource>>,
        url: &str,
        hint: &DemuxHint,
        http_config: &HttpConfig,
    ) -> Result<Self, String> {
        if hint.is_hls {
            let demuxer = HlsFmp4Demuxer::open(
                url,
                http_config,
                hint.hls_start_ms,
                hint.duration_ms,
                hint.audio_only,
            )
            .await?;
            let tracks = demuxer.tracks().to_vec();
            let info = StreamInfo {
                tracks,
                duration_ms: demuxer.duration_ms(),
                container: "hls_fmp4",
                audio_only: demuxer.is_audio_only(),
            };
            return Ok(Self {
                kind: DemuxerKind::Hls(demuxer),
                info,
            });
        }
        let source = source.ok_or_else(|| "internal: missing media source".to_owned())?;
        let mut kind = sniff_container(&source).await?;
        if kind == ContainerKind::Unknown {
            kind = crate::player::audio_demux::infer_container(hint.mime_type.as_deref(), url);
        }
        match kind {
            ContainerKind::Mp4 => {
                let demuxer =
                    Mp4FileDemuxer::open(Arc::clone(&source), hint.audio_only, hint.duration_ms)
                        .await?;
                let tracks = demuxer.tracks().to_vec();
                let info = StreamInfo {
                    tracks,
                    duration_ms: demuxer.duration_ms(),
                    container: "mp4",
                    audio_only: demuxer.is_audio_only(),
                };
                Ok(Self {
                    kind: DemuxerKind::Mp4(demuxer),
                    info,
                })
            }
            ContainerKind::Mkv => {
                let demuxer =
                    MkvStreamDemuxer::open(Arc::clone(&source), hint.audio_only, hint.duration_ms)
                        .await?;
                let tracks = demuxer.tracks().to_vec();
                let info = StreamInfo {
                    tracks,
                    duration_ms: demuxer.duration_ms(),
                    container: "mkv",
                    audio_only: demuxer.is_audio_only(),
                };
                Ok(Self {
                    kind: DemuxerKind::Mkv(demuxer),
                    info,
                })
            }
            ContainerKind::Flac => {
                let demuxer = FlacDemuxer::open(source, hint.duration_ms).await?;
                build_audio_info(
                    DemuxerKind::Audio(AudioDemuxer::Flac(demuxer)),
                    "flac",
                )
            }
            ContainerKind::Ogg => {
                let demuxer = OggDemuxer::open(source, hint.duration_ms).await?;
                build_audio_info(
                    DemuxerKind::Audio(AudioDemuxer::Ogg(demuxer)),
                    "ogg",
                )
            }
            ContainerKind::Wav => {
                let demuxer = WavDemuxer::open(source).await?;
                build_audio_info(
                    DemuxerKind::Audio(AudioDemuxer::Wav(demuxer)),
                    "wav",
                )
            }
            ContainerKind::Aiff => {
                let demuxer = crate::player::demux_aiff::AiffDemuxer::open(source).await?;
                build_audio_info(
                    DemuxerKind::Audio(AudioDemuxer::Aiff(demuxer)),
                    "aiff",
                )
            }
            ContainerKind::Adts => {
                let demuxer =
                    crate::player::demux_adts::AdtsDemuxer::open(source, hint.duration_ms).await?;
                build_audio_info(
                    DemuxerKind::Audio(AudioDemuxer::Adts(demuxer)),
                    "aac",
                )
            }
            ContainerKind::Mp3 => {
                let demuxer = Mp3Demuxer::open(source, hint.duration_ms).await?;
                build_audio_info(
                    DemuxerKind::Audio(AudioDemuxer::Mp3(demuxer)),
                    "mp3",
                )
            }
            ContainerKind::Unknown => Err("unrecognized media container".to_owned()),
        }
    }

    #[must_use]
    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    #[must_use]
    pub fn container(&self) -> &'static str {
        self.info.container
    }

    /// For HLS streams, whether the media playlist has ended (`#EXT-X-ENDLIST`).
    /// Returns `None` for non-HLS containers.
    #[must_use]
    pub fn playlist_ended(&self) -> Option<bool> {
        match &self.kind {
            DemuxerKind::Hls(demuxer) => Some(demuxer.playlist_ended()),
            _ => None,
        }
    }

    /// Select the active audio track (no-op for single-track audio demuxers).
    pub fn select_audio(&mut self, track_number: Option<u32>) -> bool {
        let Some(track_number) = track_number else {
            return true;
        };
        match &mut self.kind {
            DemuxerKind::Mp4(demuxer) => demuxer.select_audio(track_number),
            DemuxerKind::Mkv(demuxer) => demuxer.select_audio(track_number),
            DemuxerKind::Hls(demuxer) => demuxer.select_audio(track_number),
            DemuxerKind::Audio(_) => track_number == 1,
        }
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        match &mut self.kind {
            DemuxerKind::Mp4(demuxer) => demuxer.next_packet().await,
            DemuxerKind::Mkv(demuxer) => demuxer.next_packet().await,
            DemuxerKind::Hls(demuxer) => demuxer.next_packet().await,
            DemuxerKind::Audio(demuxer) => demuxer.next_packet().await,
        }
    }

    /// Reposition all tracks to `target_ms` on the absolute media timeline.
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        match &mut self.kind {
            DemuxerKind::Mp4(demuxer) => demuxer.seek(target_ms).await,
            DemuxerKind::Mkv(demuxer) => demuxer.seek(target_ms).await,
            DemuxerKind::Hls(demuxer) => demuxer.seek(target_ms).await,
            DemuxerKind::Audio(demuxer) => demuxer.seek(target_ms).await,
        }
    }
}

fn build_audio_info(kind: DemuxerKind, container: &'static str) -> Result<StreamDemuxer, String> {
    let DemuxerKind::Audio(audio) = &kind else {
        return Err("internal: expected audio demuxer".to_owned());
    };
    let track = audio.track().clone();
    let duration_ms = audio.duration_ms();
    let info = StreamInfo {
        tracks: vec![track],
        duration_ms,
        container,
        audio_only: true,
    };
    Ok(StreamDemuxer { kind, info })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_marks_listen_items_audio_only_but_not_watch() {
        let listen = QueueItem {
            url: "https://vundabar.test/api/v1/listen/stream/direct/7".to_owned(),
            ..QueueItem::default()
        };
        let hint = DemuxHint::from_item(&listen);
        assert!(hint.audio_only);
        assert!(!hint.is_hls);

        let watch = QueueItem {
            url: "https://vundabar.test/api/v1/watch/stream/direct/9".to_owned(),
            duration_ms: 1_234,
            ..QueueItem::default()
        };
        let hint = DemuxHint::from_item(&watch);
        assert!(!hint.audio_only);
        assert_eq!(hint.duration_ms, 1_234);

        let watch_hls = QueueItem {
            url: "https://vundabar.test/api/v1/watch/stream/hls/s1/stream.m3u8".to_owned(),
            is_hls: true,
            hls_start_ms: 60_000,
            ..QueueItem::default()
        };
        let hint = DemuxHint::from_item(&watch_hls);
        assert!(hint.is_hls);
        assert!(!hint.audio_only);
        assert_eq!(hint.hls_start_ms, 60_000);
    }
}
