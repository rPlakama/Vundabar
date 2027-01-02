//! Pure-Rust ADTS AAC audio demuxer (`.aac` bare streams).
//!
//! Parses MPEG-2/4 ADTS 7- or 9-byte frame headers, extracts AudioSpecificConfig
//! (`codec_private`) for `AMediaCodec` (`audio/mp4a-latm`), and streams raw AAC
//! frames sequentially with accurate sample-rate PTS calculation.

use std::sync::Arc;

use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const ADTS_SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

struct AdtsHeader {
    header_len: usize,
    frame_len: usize,
    profile_obj_type: u8,
    sr_index: u8,
    channels: u8,
    sample_rate: u32,
}

fn parse_adts_header(hdr: &[u8]) -> Option<AdtsHeader> {
    if hdr.len() < 7 || hdr[0] != 0xFF || (hdr[1] & 0xF6) != 0xF0 {
        return None;
    }
    let protection_absent = (hdr[1] & 0x01) != 0;
    let header_len = if protection_absent { 7 } else { 9 };
    let profile_obj_type = ((hdr[2] >> 6) & 0x03) + 1;
    let sr_index = (hdr[2] >> 2) & 0x0F;
    let &sample_rate = ADTS_SAMPLE_RATES.get(usize::from(sr_index))?;
    let channels = ((hdr[2] & 0x01) << 2) | ((hdr[3] >> 6) & 0x03);
    let frame_len = (usize::from(hdr[3] & 0x03) << 11)
        | (usize::from(hdr[4]) << 3)
        | usize::from((hdr[5] >> 5) & 0x07);
    if frame_len < header_len || frame_len > 16 * 1024 {
        return None;
    }
    Some(AdtsHeader {
        header_len,
        frame_len,
        profile_obj_type,
        sr_index,
        channels: channels.max(1),
        sample_rate,
    })
}

fn audio_specific_config(profile: u8, sr_index: u8, channels: u8) -> Vec<u8> {
    let b0 = (profile << 3) | (sr_index >> 1);
    let b1 = ((sr_index & 0x01) << 7) | ((channels & 0x0F) << 3);
    vec![b0, b1]
}

pub struct AdtsDemuxer {
    reader: StreamReader,
    track: DemuxTrack,
    duration_ms: i64,
    first_offset: u64,
    total_len: u64,
    next_pts_us: i64,
    sample_rate: u32,
}

impl AdtsDemuxer {
    pub async fn open(source: Arc<MediaSource>, duration_hint_ms: i64) -> Result<Self, String> {
        let total_len = source
            .total_len()
            .await
            .map_err(|err| format!("ADTS length failed: {err}"))?;
        let probe_len = usize::try_from(total_len.min(64 * 1024)).unwrap_or(0);
        if probe_len < 7 {
            return Err("ADTS stream too short".to_owned());
        }
        let head = source
            .read_at(0, probe_len)
            .await
            .map_err(|err| format!("ADTS header read failed: {err}"))?;
        let mut start = 0usize;
        if head.starts_with(b"ID3") && head.len() >= 10 {
            let sz = ((head[6] as usize & 0x7F) << 21)
                | ((head[7] as usize & 0x7F) << 14)
                | ((head[8] as usize & 0x7F) << 7)
                | (head[9] as usize & 0x7F);
            start = (10 + sz).min(head.len());
        }
        let mut first = None;
        for idx in start..=head.len().saturating_sub(7) {
            if let Some(h) = parse_adts_header(&head[idx..]) {
                let next_ok = idx + h.frame_len + 7 > head.len()
                    || parse_adts_header(&head[idx + h.frame_len..]).is_some();
                if next_ok {
                    first = Some((idx as u64, h));
                    break;
                }
            }
        }
        let Some((first_offset, hdr)) = first else {
            return Err("no valid ADTS AAC frame found".to_owned());
        };
        let reader = StreamReader::new(source, first_offset);
        let csd = audio_specific_config(hdr.profile_obj_type, hdr.sr_index, hdr.channels);
        let duration_ms = duration_hint_ms.max(0);
        let track = DemuxTrack {
            track_number: 1,
            kind: TrackKind::Audio,
            codec_id: "aac".to_owned(),
            language: None,
            name: None,
            is_default: true,
            width: None,
            height: None,
            sample_rate: Some(hdr.sample_rate),
            channels: Some(u32::from(hdr.channels)),
            codec_private: csd,
            extra_codec_config: Vec::new(),
        };
        Ok(Self {
            reader,
            track,
            duration_ms,
            first_offset,
            total_len,
            next_pts_us: 0,
            sample_rate: hdr.sample_rate,
        })
    }

    #[must_use]
    pub fn track(&self) -> &DemuxTrack {
        &self.track
    }

    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        self.duration_ms
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        if self.reader.position().saturating_add(7) > self.total_len {
            return Ok(None);
        }
        let hdr_bytes = match self.reader.read_exact(7).await {
            Ok(b) => b,
            Err(_) => return Ok(None),
        };
        let Some(hdr) = parse_adts_header(&hdr_bytes) else {
            return Ok(None);
        };
        let extra_hdr = hdr.header_len.saturating_sub(7);
        if extra_hdr > 0 && self.reader.read_exact(extra_hdr).await.is_err() {
            return Ok(None);
        }
        let payload_len = hdr.frame_len.saturating_sub(hdr.header_len);
        let data = match self.reader.read_exact(payload_len).await {
            Ok(d) => d,
            Err(_) => return Ok(None),
        };
        let duration_us = (1024u64.saturating_mul(1_000_000) / u64::from(self.sample_rate.max(1))) as i64;
        let pts_us = self.next_pts_us;
        self.next_pts_us = self.next_pts_us.saturating_add(duration_us.max(1));
        Ok(Some(DemuxPacket {
            track_number: 1,
            kind: TrackKind::Audio,
            pts_us,
            duration_us: duration_us.max(1),
            keyframe: true,
            data,
        }))
    }

    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let clamped = target_ms.max(0);
        if self.duration_ms > 0 && self.total_len > self.first_offset {
            let audio_bytes = self.total_len - self.first_offset;
            let approx = self.first_offset
                + (u128::from(audio_bytes) * clamped as u128 / self.duration_ms as u128) as u64;
            let search_len = usize::try_from(self.total_len.saturating_sub(approx).min(16 * 1024)).unwrap_or(0);
            if search_len >= 7
                && let Ok(buf) = self.reader.source().read_at(approx, search_len).await
                && let Some(rel) = (0..=buf.len().saturating_sub(7)).find(|&i| parse_adts_header(&buf[i..]).is_some())
            {
                self.reader.seek(approx + rel as u64);
                self.next_pts_us = clamped.saturating_mul(1_000);
                return Ok(());
            }
        }
        self.reader.seek(self.first_offset);
        self.next_pts_us = 0;
        Ok(())
    }
}
