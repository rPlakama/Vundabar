//! Streaming HLS fMP4 (CMAF) demuxer.
//!
//! Playlists are fetched with the same bounded retry helper as the rest of the
//! engine (`503`-tolerant, auth/CSRF headers mirroring Watch sessions). The
//! media playlist is VOD/append-only: the init segment is fetched once and each
//! media segment is fetched individually under a hard 32 MiB cap, demuxed into
//! access units, and released. Packet timestamps are normalised to the absolute
//! media timeline (`hls_start_ms + relative position`) so the engine can treat
//! HLS and direct play identically.
//!
//! Seeking re-fetches the playlist and jumps directly to the segment covering
//! the requested absolute position (relative to `hls_start_ms`); no earlier
//! segments are downloaded.

use std::collections::VecDeque;

use crate::player::demux_mp4::{Mp4Init, demux_fmp4_segment, parse_mp4_init};
use crate::player::hls::{HlsPlaylist, parse_hls_playlist};
use crate::player::http::{
    HttpConfig, MAX_HLS_INIT_BYTES, MAX_HLS_SEGMENT_BYTES, MAX_PLAYLIST_BYTES, build_client,
    fetch_bytes_bounded, fetch_text,
};
use crate::player::ndk_media::codec_id_to_mime;
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const PLAYLIST_REFRESH_ATTEMPTS: u32 = 24;
const PLAYLIST_REFRESH_DELAY_MS: u64 = 250;
const MAX_PLAYLIST_REFRESHES: u32 = 256;

/// HLS fMP4 streaming demuxer.
pub struct HlsFmp4Demuxer {
    client: reqwest::Client,
    config: HttpConfig,
    playlist_url: String,
    playlist: HlsPlaylist,
    init: Mp4Init,
    tracks: Vec<DemuxTrack>,
    duration_ms: i64,
    hls_start_ms: i64,
    media_start_us: Option<i64>,
    pts_offset_us: i64,
    segment_index: usize,
    pending: VecDeque<DemuxPacket>,
    seek_floor_us: i64,
    audio_track: Option<u32>,
    video_track: Option<u32>,
    audio_only: bool,
    refreshes: u32,
}

impl HlsFmp4Demuxer {
    /// Open an HLS fMP4 playlist. `hls_start_ms` is the absolute media time
    /// represented by the first packet in the playlist (0 for playlists that
    /// begin at the start of the media).
    pub async fn open(
        playlist_url: &str,
        config: &HttpConfig,
        hls_start_ms: i64,
        duration_hint_ms: i64,
        audio_only: bool,
    ) -> Result<Self, String> {
        let client = build_client().map_err(|err| format!("hls client: {err}"))?;
        let playlist = fetch_playlist(&client, config, playlist_url).await?;
        let map_uri = playlist
            .map_uri
            .clone()
            .ok_or_else(|| "HLS media playlist has no EXT-X-MAP init segment".to_owned())?;
        let init_bytes = fetch_bytes_bounded(&client, config, &map_uri, MAX_HLS_INIT_BYTES)
            .await
            .map_err(|err| format!("HLS init segment: {err}"))?;
        let init = parse_mp4_init(&init_bytes)
            .ok_or_else(|| "invalid HLS fMP4 init segment".to_owned())?;
        if init.tracks.is_empty() {
            return Err("HLS init segment has no tracks".to_owned());
        }
        let tracks = init.tracks.clone();
        let mut video_track = None;
        if !audio_only {
            for track in &tracks {
                if track.kind == TrackKind::Video
                    && codec_id_to_mime(&track.codec_id).is_some()
                {
                    video_track = Some(track.track_number);
                    break;
                }
            }
        }
        let audio_track = tracks
            .iter()
            .find(|track| track.kind == TrackKind::Audio && codec_id_to_mime(&track.codec_id).is_some())
            .or_else(|| tracks.iter().find(|track| track.kind == TrackKind::Audio))
            .map(|track| track.track_number);
        if audio_track.is_none() && video_track.is_none() {
            return Err("HLS stream has no supported audio/video tracks".to_owned());
        }
        let playlist_duration_ms: i64 = playlist.segments.iter().map(|seg| seg.duration_ms).sum();
        let duration_ms = if duration_hint_ms > 0 {
            duration_hint_ms
        } else {
            hls_start_ms.max(0).saturating_add(playlist_duration_ms)
        };
        let hls_start_ms = hls_start_ms.max(0);
        Ok(Self {
            client,
            config: config.clone(),
            playlist_url: playlist_url.to_owned(),
            playlist,
            init,
            tracks,
            duration_ms,
            hls_start_ms,
            media_start_us: None,
            pts_offset_us: hls_start_ms.saturating_mul(1_000),
            segment_index: 0,
            pending: VecDeque::new(),
            seek_floor_us: 0,
            audio_track,
            video_track,
            audio_only: video_track.is_none(),
            refreshes: 0,
        })
    }

    #[must_use]
    pub fn tracks(&self) -> &[DemuxTrack] {
        &self.tracks
    }

    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        self.duration_ms
    }

    #[must_use]
    pub fn is_audio_only(&self) -> bool {
        self.audio_only
    }

    #[must_use]
    pub fn selected_audio_track(&self) -> Option<u32> {
        self.audio_track
    }

    #[must_use]
    pub fn video_track(&self) -> Option<u32> {
        self.video_track
    }

    #[must_use]
    pub fn hls_start_ms(&self) -> i64 {
        self.hls_start_ms
    }

    /// Whether the last fetched media playlist carried `#EXT-X-ENDLIST`.
    #[must_use]
    pub fn playlist_ended(&self) -> bool {
        self.playlist.ended
    }

    /// Switch the active audio track (before playback starts).
    pub fn select_audio(&mut self, track_number: u32) -> bool {
        if !self
            .tracks
            .iter()
            .any(|track| track.track_number == track_number && track.kind == TrackKind::Audio)
        {
            return false;
        }
        self.audio_track = Some(track_number);
        self.pending.clear();
        true
    }

    fn is_track_enabled(&self, track_number: u32) -> bool {
        self.audio_track == Some(track_number) || self.video_track == Some(track_number)
    }

    fn normalise(&mut self, raw: Vec<DemuxPacket>) -> Vec<DemuxPacket> {
        if self.media_start_us.is_none()
            && let Some(first) = raw.first()
        {
            self.media_start_us = Some(first.pts_us);
            self.pts_offset_us = self
                .hls_start_ms
                .saturating_mul(1_000)
                .saturating_sub(first.pts_us);
        }
        raw.into_iter()
            .filter(|packet| self.is_track_enabled(packet.track_number))
            .map(|mut packet| {
                packet.pts_us = packet.pts_us.saturating_add(self.pts_offset_us).max(0);
                packet
            })
            .collect()
    }

    async fn fetch_segment(&mut self, index: usize) -> Result<(), String> {
        let Some(segment) = self.playlist.segments.get(index).cloned() else {
            return Err("HLS segment index out of range".to_owned());
        };
        let bytes = fetch_bytes_bounded(
            &self.client,
            &self.config,
            &segment.uri,
            MAX_HLS_SEGMENT_BYTES,
        )
        .await
        .map_err(|err| format!("HLS segment {index}: {err}"))?;
        let raw = demux_fmp4_segment(&bytes, &self.init);
        let packets = self.normalise(raw);
        self.pending.extend(packets);
        self.segment_index = index.saturating_add(1);
        Ok(())
    }

    /// Ensure the playlist is up to date before a seek or after the current
    /// segment list is exhausted. VOD playlists (`#EXT-X-ENDLIST`) are stable;
    /// append-only playlists are refreshed with bounded retries.
    async fn refresh_playlist(&mut self) -> Result<bool, String> {
        if self.playlist.ended {
            return Ok(false);
        }
        if self.refreshes >= MAX_PLAYLIST_REFRESHES {
            return Ok(false);
        }
        self.refreshes += 1;
        let updated = fetch_playlist(&self.client, &self.config, &self.playlist_url).await?;
        let grew = updated.segments.len() > self.playlist.segments.len();
        let ended = updated.ended;
        if grew {
            self.playlist = updated;
        } else {
            self.playlist.ended = ended;
        }
        Ok(grew)
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        loop {
            if let Some(packet) = self.pending.pop_front() {
                if packet.kind == TrackKind::Audio
                    && packet.pts_us < self.seek_floor_us
                    && packet.pts_us.saturating_add(packet.duration_us) <= self.seek_floor_us
                {
                    continue;
                }
                return Ok(Some(packet));
            }
            if self.segment_index < self.playlist.segments.len() {
                let index = self.segment_index;
                self.fetch_segment(index).await?;
                continue;
            }
            if self.playlist.ended {
                return Ok(None);
            }
            // Growing playlist: wait for new segments with bounded retries.
            let mut advanced = false;
            for attempt in 0..PLAYLIST_REFRESH_ATTEMPTS {
                if self.refresh_playlist().await? {
                    advanced = true;
                    break;
                }
                if self.playlist.ended {
                    return Ok(None);
                }
                tokio::time::sleep(std::time::Duration::from_millis(PLAYLIST_REFRESH_DELAY_MS))
                    .await;
                if attempt + 1 == PLAYLIST_REFRESH_ATTEMPTS {
                    break;
                }
            }
            if !advanced {
                return Ok(None);
            }
        }
    }

    /// Seek to an absolute media position (same timeline as the snapshot).
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_ms = target_ms.max(0);
        let target_us = target_ms.saturating_mul(1_000);
        if self.duration_ms > 0 && target_ms >= self.duration_ms {
            self.pending.clear();
            self.segment_index = self.playlist.segments.len();
            self.seek_floor_us = target_us;
            return Ok(());
        }
        // Refresh first so a growing playlist can seek into newly published
        // segments; VOD playlists are already ended and skip the fetch.
        if self.playlist.ended {
            // keep current playlist
        } else {
            let _ = self.refresh_playlist().await;
        }
        let relative_ms = (target_ms - self.hls_start_ms).max(0);
        let mut cumulative = 0i64;
        let mut chosen = 0usize;
        for (idx, segment) in self.playlist.segments.iter().enumerate() {
            if cumulative + segment.duration_ms > relative_ms {
                chosen = idx;
                break;
            }
            cumulative += segment.duration_ms;
            chosen = idx + 1;
        }
        self.pending.clear();
        self.segment_index = chosen;
        self.seek_floor_us = target_us;
        Ok(())
    }
}

async fn fetch_playlist(
    client: &reqwest::Client,
    config: &HttpConfig,
    url: &str,
) -> Result<HlsPlaylist, String> {
    let text = fetch_text(client, config, url, MAX_PLAYLIST_BYTES).await?;
    let playlist = parse_hls_playlist(&text, url);
    if playlist.segments.is_empty() && !playlist.ended {
        return Err("HLS playlist contains no segments".to_owned());
    }
    Ok(playlist)
}

#[cfg(test)]
#[path = "demux_hls_tests.rs"]
mod tests;
