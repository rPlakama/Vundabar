//! Streaming progressive ISO-BMFF (`MP4` / `M4A` / `MOV`) demuxer.
//!
//! The top-level box scan skips `mdat` by offset (no payload buffering, works
//! for `moov`-at-end files) and reads only the bounded `moov` box (<= 32 MiB).
//! Sample tables (`stts`/`ctts`/`stsc`/`stsz`/`stco`/`co64`/`stss`) are turned
//! into a compact per-track sample index; samples are then read on demand
//! through per-track sliding windows over the bounded [`MediaSource`].
//!
//! This covers Watch direct-play MP4/MOV and Listen M4A/AAC tracks. HLS fMP4
//! segments are handled separately by `demux_hls`.

use std::sync::Arc;

use crate::player::demux_mp4::{Mp4Init, parse_mvhd, parse_trak, read_box, u32_be};
use crate::player::ndk_media::codec_id_to_mime;
use crate::player::reader::{MediaSource, StreamReader};
use crate::player::{DemuxPacket, DemuxTrack, TrackKind};

const MAX_MOOV_BYTES: usize = 32 * 1024 * 1024;
const MAX_SAMPLES_PER_TRACK: usize = 2_000_000;
const MAX_CHUNKS: usize = 4_000_000;
const MAX_PACKET_BYTES: usize = 16 * 1024 * 1024;
const TRACK_WINDOW_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy)]
struct SampleEntry {
    pts_us: i64,
    duration_us: i64,
    offset: u64,
    size: u32,
    keyframe: bool,
}

struct TrackRuntime {
    demux_track: DemuxTrack,
    samples: Vec<SampleEntry>,
    keyframes: Vec<(i64, usize)>,
    next: usize,
    reader: StreamReader,
    active: bool,
    is_video: bool,
}

/// Progressive MP4/M4A streaming demuxer.
pub struct Mp4FileDemuxer {
    runtimes: Vec<TrackRuntime>,
    tracks: Vec<DemuxTrack>,
    duration_ms: i64,
    audio_skip_until_us: i64,
    audio_track: Option<u32>,
    video_track: Option<u32>,
    audio_only: bool,
}

impl Mp4FileDemuxer {
    /// Open a progressive MP4/M4A stream. `audio_only` disables video track
    /// emission (Listen M4A files may carry cover/video tracks).
    pub async fn open(
        source: Arc<MediaSource>,
        audio_only: bool,
        duration_hint_ms: i64,
    ) -> Result<Self, String> {
        let mut probe = StreamReader::new(Arc::clone(&source), 0);
        let total_len = probe
            .total_len()
            .await
            .map_err(|err| format!("mp4 length unavailable: {err}"))?;
        if total_len < 8 {
            return Err("mp4 stream too short".to_owned());
        }
        let moov = read_moov_box(&mut probe, total_len).await?;
        let mut init = Mp4Init::default();
        let mut specs: Vec<(DemuxTrack, Vec<SampleEntry>)> = Vec::new();
        let mut pos = 0usize;
        while pos < moov.len() {
            let Some(box_slice) = read_box(&moov[pos..]) else {
                break;
            };
            match &box_slice.fourcc {
                b"mvhd" => parse_mvhd(box_slice.body, &mut init),
                b"trak" => {
                    if let Some((track, timescale)) = parse_trak(box_slice.body) {
                        let samples = if track.kind == TrackKind::Subtitle {
                            Vec::new()
                        } else {
                            parse_sample_tables(box_slice.body, timescale, total_len)?
                        };
                        specs.push((track, samples));
                    }
                }
                _ => {}
            }
            pos += box_slice.total_len;
        }
        if specs.is_empty() {
            return Err("mp4 contains no playable tracks".to_owned());
        }
        let tracks: Vec<DemuxTrack> = specs.iter().map(|(track, _)| track.clone()).collect();
        let mut video_track = None;
        if !audio_only {
            for (track, _) in &specs {
                if track.kind == TrackKind::Video
                    && codec_id_to_mime(&track.codec_id).is_some()
                {
                    video_track = Some(track.track_number);
                    break;
                }
            }
        }
        let mut audio_track = None;
        for (track, _) in &specs {
            if track.kind == TrackKind::Audio && codec_id_to_mime(&track.codec_id).is_some() {
                audio_track = Some(track.track_number);
                break;
            }
        }
        if audio_track.is_none() {
            audio_track = specs
                .iter()
                .find(|(track, _)| track.kind == TrackKind::Audio)
                .map(|(track, _)| track.track_number);
        }
        if video_track.is_none() && audio_track.is_none() {
            return Err("mp4 has no supported audio/video tracks".to_owned());
        }
        let mut runtimes = Vec::new();
        let mut max_end_us = 0i64;
        for (track, samples) in specs {
            if track.kind == TrackKind::Subtitle {
                continue;
            }
            if let Some(last) = samples.last() {
                max_end_us = max_end_us.max(last.pts_us.saturating_add(last.duration_us));
            }
            let is_video = track.kind == TrackKind::Video;
            let active = if is_video {
                video_track == Some(track.track_number)
            } else {
                audio_track == Some(track.track_number)
            };
            let mut keyframes: Vec<(i64, usize)> = samples
                .iter()
                .enumerate()
                .filter(|(_, sample)| sample.keyframe)
                .map(|(idx, sample)| (sample.pts_us, idx))
                .collect();
            keyframes.sort_unstable_by_key(|(pts, _)| *pts);
            let reader = StreamReader::with_window(Arc::clone(&source), 0, TRACK_WINDOW_BYTES);
            runtimes.push(TrackRuntime {
                demux_track: track,
                samples,
                keyframes,
                next: 0,
                reader,
                active,
                is_video,
            });
        }
        let duration_ms = if init.duration_ms > 0 {
            init.duration_ms
        } else if max_end_us > 0 {
            (max_end_us / 1_000).max(0)
        } else {
            duration_hint_ms.max(0)
        };
        Ok(Self {
            runtimes,
            tracks,
            duration_ms,
            audio_skip_until_us: 0,
            audio_track,
            video_track,
            audio_only: video_track.is_none(),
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

    /// Switch the active audio track (intended before playback starts; resets
    /// that track's cursor).
    pub fn select_audio(&mut self, track_number: u32) -> bool {
        let Some(target) = self.runtimes.iter().position(|runtime| {
            runtime.demux_track.track_number == track_number && !runtime.is_video
        }) else {
            return false;
        };
        for runtime in &mut self.runtimes {
            if !runtime.is_video {
                runtime.active = false;
            }
        }
        if let Some(runtime) = self.runtimes.get_mut(target) {
            runtime.active = true;
            runtime.next = 0;
            runtime.reader.seek(0);
        }
        self.audio_track = Some(track_number);
        true
    }

    pub async fn next_packet(&mut self) -> Result<Option<DemuxPacket>, String> {
        {
            for runtime in &mut self.runtimes {
                if !runtime.active || runtime.is_video {
                    continue;
                }
                while let Some(sample) = runtime.samples.get(runtime.next) {
                    if sample.pts_us.saturating_add(sample.duration_us)
                        <= self.audio_skip_until_us
                    {
                        runtime.next += 1;
                    } else {
                        break;
                    }
                }
            }
            let mut chosen: Option<(usize, usize, i64, u32)> = None;
            for (ri, runtime) in self.runtimes.iter().enumerate() {
                if !runtime.active {
                    continue;
                }
                let Some(sample) = runtime.samples.get(runtime.next) else {
                    continue;
                };
                let candidate = (sample.pts_us, runtime.demux_track.track_number);
                let replace = match chosen {
                    None => true,
                    Some((_, _, best_pts, best_track)) => {
                        candidate.0 < best_pts
                            || (candidate.0 == best_pts && candidate.1 < best_track)
                    }
                };
                if replace {
                    chosen = Some((ri, runtime.next, candidate.0, candidate.1));
                }
            }
            let Some((ri, sample_idx, _, _)) = chosen else {
                return Ok(None);
            };
            let sample = self.runtimes[ri]
                .samples
                .get(sample_idx)
                .copied()
                .ok_or_else(|| "mp4 sample index out of range".to_owned())?;
            if sample.size as usize > MAX_PACKET_BYTES {
                return Err(format!(
                    "mp4 sample too large: {} bytes > {MAX_PACKET_BYTES}",
                    sample.size
                ));
            }
            let runtime = &mut self.runtimes[ri];
            runtime.next = sample_idx.saturating_add(1);
            runtime.reader.seek(sample.offset);
            let data = runtime
                .reader
                .read_exact(sample.size as usize)
                .await
                .map_err(|err| format!("mp4 sample read failed: {err}"))?;
            let track_number = runtime.demux_track.track_number;
            let kind = runtime.demux_track.kind;
            return Ok(Some(DemuxPacket {
                track_number,
                kind,
                pts_us: sample.pts_us,
                duration_us: sample.duration_us,
                keyframe: sample.keyframe,
                data,
            }));
        }
    }

    /// Reposition every track: video resumes from the closest keyframe at or
    /// before the target, audio from the first sample ending after the target.
    pub async fn seek(&mut self, target_ms: i64) -> Result<(), String> {
        let target_us = target_ms.max(0).saturating_mul(1_000);
        self.audio_skip_until_us = target_us;
        for runtime in &mut self.runtimes {
            if runtime.samples.is_empty() {
                runtime.next = 0;
                continue;
            }
            if runtime.is_video {
                let kf_pos = runtime
                    .keyframes
                    .partition_point(|(pts, _)| *pts <= target_us);
                let index = if kf_pos == 0 {
                    runtime.keyframes.first().map_or(0, |(_, idx)| *idx)
                } else {
                    runtime
                        .keyframes
                        .get(kf_pos - 1)
                        .map_or(0, |(_, idx)| *idx)
                };
                runtime.next = index;
                if let Some(sample) = runtime.samples.get(index) {
                    runtime.reader.seek(sample.offset);
                }
            } else {
                let index = runtime.samples.partition_point(|sample| {
                    sample.pts_us.saturating_add(sample.duration_us) <= target_us
                });
                runtime.next = index;
                if let Some(sample) = runtime.samples.get(index) {
                    runtime.reader.seek(sample.offset);
                }
            }
        }
        Ok(())
    }
}

async fn read_moov_box(reader: &mut StreamReader, total_len: u64) -> Result<Vec<u8>, String> {
    let mut pos = 0u64;
    while pos.saturating_add(8) <= total_len {
        reader.seek(pos);
        let head = reader
            .read_exact(8)
            .await
            .map_err(|err| format!("mp4 box header failed: {err}"))?;
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let fourcc = [head[4], head[5], head[6], head[7]];
        let (size, header_len) = if size32 == 1 {
            let ext = reader
                .read_exact(8)
                .await
                .map_err(|err| format!("mp4 large box header failed: {err}"))?;
            (
                u64::from_be_bytes([
                    ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7],
                ]),
                16u64,
            )
        } else if size32 == 0 {
            (total_len.saturating_sub(pos), 8u64)
        } else {
            (u64::from(size32), 8u64)
        };
        if size < header_len || pos.saturating_add(size) > total_len {
            return Err(format!(
                "invalid mp4 box size {size} at offset {pos} (file {total_len})"
            ));
        }
        if &fourcc == b"moov" {
            let body_len = usize::try_from(size - header_len)
                .map_err(|_| "mp4 moov length overflow".to_owned())?;
            if body_len > MAX_MOOV_BYTES {
                return Err(format!("mp4 moov too large ({body_len} bytes)"));
            }
            return reader
                .read_exact(body_len)
                .await
                .map_err(|err| format!("mp4 moov read failed: {err}"));
        }
        pos = pos.saturating_add(size);
    }
    Err("mp4 has no moov box".to_owned())
}

fn find_child<'a>(body: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
    let mut pos = 0usize;
    while pos < body.len() {
        let b = read_box(&body[pos..])?;
        if &b.fourcc == fourcc {
            return Some(b.body);
        }
        pos += b.total_len;
    }
    None
}

fn parse_sample_tables(
    trak_body: &[u8],
    timescale: u32,
    total_len: u64,
) -> Result<Vec<SampleEntry>, String> {
    let mdia = find_child(trak_body, b"mdia").ok_or_else(|| "mp4 trak missing mdia".to_owned())?;
    let minf = find_child(mdia, b"minf").ok_or_else(|| "mp4 trak missing minf".to_owned())?;
    let stbl = find_child(minf, b"stbl").ok_or_else(|| "mp4 trak missing stbl".to_owned())?;
    let mut stts = None;
    let mut ctts = None;
    let mut stsc = None;
    let mut stsz = None;
    let mut stco = None;
    let mut co64 = None;
    let mut stss = None;
    let mut pos = 0usize;
    while pos < stbl.len() {
        let Some(b) = read_box(&stbl[pos..]) else {
            break;
        };
        match &b.fourcc {
            b"stts" => stts = Some(b.body),
            b"ctts" => ctts = Some(b.body),
            b"stsc" => stsc = Some(b.body),
            b"stsz" => stsz = Some(b.body),
            b"stco" => stco = Some(b.body),
            b"co64" => co64 = Some(b.body),
            b"stss" => stss = Some(b.body),
            _ => {}
        }
        pos += b.total_len;
    }
    let stts = stts.ok_or_else(|| "mp4 track missing stts".to_owned())?;
    let stsc = stsc.ok_or_else(|| "mp4 track missing stsc".to_owned())?;
    let stsz = stsz.ok_or_else(|| "mp4 track missing stsz".to_owned())?;
    let chunk_offsets = if let Some(body) = co64 {
        parse_co64(body)?
    } else if let Some(body) = stco {
        parse_stco(body)?
    } else {
        return Err("mp4 track missing stco/co64".to_owned());
    };
    let (sample_count, default_size, sizes) = parse_stsz(stsz)?;
    if sample_count as usize > MAX_SAMPLES_PER_TRACK {
        return Err(format!(
            "mp4 track has too many samples ({sample_count} > {MAX_SAMPLES_PER_TRACK})"
        ));
    }
    if sample_count == 0 {
        return Ok(Vec::new());
    }
    let stts_entries = parse_stts(stts)?;
    let ctts_offsets = match ctts {
        Some(body) => Some(expand_ctts(parse_ctts(body)?, sample_count as usize)?),
        None => None,
    };
    let stsc_entries = parse_stsc(stsc)?;
    if stsc_entries.first().map(|(first, _)| *first) != Some(1) {
        return Err("mp4 stsc does not start at chunk 1".to_owned());
    }
    let sync_map = match stss {
        Some(body) => Some(parse_stss(body, sample_count)?),
        None => None,
    };
    let sizes_ref: &[u32] = &sizes;
    assemble_samples(
        sample_count,
        default_size,
        sizes_ref,
        &stts_entries,
        ctts_offsets.as_deref(),
        &stsc_entries,
        &chunk_offsets,
        sync_map.as_deref(),
        timescale,
        total_len,
    )
}

fn parse_stts(body: &[u8]) -> Result<Vec<(u32, u32)>, String> {
    let count = u32_be(body, 4).ok_or_else(|| "truncated stts".to_owned())? as usize;
    if body.len() < 8 + count.saturating_mul(8) {
        return Err("truncated stts entries".to_owned());
    }
    let mut entries = Vec::with_capacity(count.min(65_536));
    for idx in 0..count {
        let off = 8 + idx * 8;
        let sample_count = u32_be(body, off).unwrap_or(0);
        let delta = u32_be(body, off + 4).unwrap_or(0);
        if sample_count == 0 {
            continue;
        }
        entries.push((sample_count, delta));
        if entries.len() > MAX_SAMPLES_PER_TRACK {
            return Err("stts entry count exceeds sample budget".to_owned());
        }
    }
    if entries.is_empty() {
        return Err("stts has no sample durations".to_owned());
    }
    Ok(entries)
}

fn parse_ctts(body: &[u8]) -> Result<Vec<(u32, i64)>, String> {
    let version = body.first().copied().unwrap_or(0);
    let count = u32_be(body, 4).ok_or_else(|| "truncated ctts".to_owned())? as usize;
    if count > MAX_SAMPLES_PER_TRACK || body.len() < 8 + count.saturating_mul(8) {
        return Err("truncated ctts entries".to_owned());
    }
    let mut entries = Vec::with_capacity(count.min(65_536));
    for idx in 0..count {
        let off = 8 + idx * 8;
        let sample_count = u32_be(body, off).unwrap_or(0);
        let raw = u32_be(body, off + 4).unwrap_or(0);
        let offset = if version == 1 {
            i64::from(raw as i32)
        } else {
            i64::from(raw)
        };
        entries.push((sample_count, offset));
    }
    Ok(entries)
}

fn expand_ctts(entries: Vec<(u32, i64)>, sample_count: usize) -> Result<Vec<i64>, String> {
    let mut out = vec![0i64; sample_count];
    let mut cursor = 0usize;
    for (count, offset) in entries {
        let count = count as usize;
        if cursor >= sample_count {
            break;
        }
        let end = cursor.saturating_add(count).min(sample_count);
        for slot in out.iter_mut().take(end).skip(cursor) {
            *slot = offset;
        }
        cursor = end;
    }
    Ok(out)
}

fn parse_stsc(body: &[u8]) -> Result<Vec<(u32, u32)>, String> {
    let count = u32_be(body, 4).ok_or_else(|| "truncated stsc".to_owned())? as usize;
    if count > MAX_CHUNKS || body.len() < 8 + count.saturating_mul(12) {
        return Err("truncated stsc entries".to_owned());
    }
    let mut entries = Vec::with_capacity(count.min(65_536));
    for idx in 0..count {
        let off = 8 + idx * 12;
        let first_chunk = u32_be(body, off).unwrap_or(0);
        let samples_per_chunk = u32_be(body, off + 4).unwrap_or(0);
        entries.push((first_chunk, samples_per_chunk));
    }
    Ok(entries)
}

fn parse_stsz(body: &[u8]) -> Result<(u32, u32, Vec<u32>), String> {
    let default_size = u32_be(body, 4).ok_or_else(|| "truncated stsz".to_owned())?;
    let sample_count = u32_be(body, 8).ok_or_else(|| "truncated stsz count".to_owned())?;
    if sample_count as usize > MAX_SAMPLES_PER_TRACK {
        return Err(format!("stsz sample count too large: {sample_count}"));
    }
    let mut sizes = Vec::new();
    if default_size == 0 {
        let count = sample_count as usize;
        if body.len() < 12 + count.saturating_mul(4) {
            return Err("truncated stsz sample sizes".to_owned());
        }
        sizes.reserve(count.min(65_536));
        for idx in 0..count {
            sizes.push(u32_be(body, 12 + idx * 4).unwrap_or(0));
        }
    }
    Ok((sample_count, default_size, sizes))
}

fn parse_stco(body: &[u8]) -> Result<Vec<u64>, String> {
    let count = u32_be(body, 4).ok_or_else(|| "truncated stco".to_owned())? as usize;
    if count > MAX_CHUNKS || body.len() < 8 + count.saturating_mul(4) {
        return Err("truncated stco entries".to_owned());
    }
    let mut offsets = Vec::with_capacity(count.min(65_536));
    for idx in 0..count {
        offsets.push(u64::from(u32_be(body, 8 + idx * 4).unwrap_or(0)));
    }
    Ok(offsets)
}

fn parse_co64(body: &[u8]) -> Result<Vec<u64>, String> {
    let count = u32_be(body, 4).ok_or_else(|| "truncated co64".to_owned())? as usize;
    if count > MAX_CHUNKS || body.len() < 8 + count.saturating_mul(8) {
        return Err("truncated co64 entries".to_owned());
    }
    let mut offsets = Vec::with_capacity(count.min(65_536));
    for idx in 0..count {
        let off = 8 + idx * 8;
        let value = crate::player::demux_mp4::u64_be(body, off).unwrap_or(0);
        offsets.push(value);
    }
    Ok(offsets)
}

fn parse_stss(body: &[u8], sample_count: u32) -> Result<Vec<bool>, String> {
    let count = u32_be(body, 4).ok_or_else(|| "truncated stss".to_owned())? as usize;
    if count > MAX_SAMPLES_PER_TRACK || body.len() < 8 + count.saturating_mul(4) {
        return Err("truncated stss entries".to_owned());
    }
    let mut map = vec![false; sample_count as usize];
    for idx in 0..count {
        let number = u32_be(body, 8 + idx * 4).unwrap_or(0);
        if number >= 1 && number <= sample_count {
            map[(number - 1) as usize] = true;
        }
    }
    Ok(map)
}

#[allow(clippy::too_many_arguments)]
fn assemble_samples(
    sample_count: u32,
    default_size: u32,
    sizes: &[u32],
    stts: &[(u32, u32)],
    ctts: Option<&[i64]>,
    stsc: &[(u32, u32)],
    chunk_offsets: &[u64],
    sync_map: Option<&[bool]>,
    timescale: u32,
    total_len: u64,
) -> Result<Vec<SampleEntry>, String> {
    let count = sample_count as usize;
    let timescale = i128::from(timescale.max(1));
    let mut samples = Vec::with_capacity(count.min(65_536));
    let mut stts_idx = 0usize;
    let mut stts_left = stts.first().map_or(0, |(sample_count, _)| *sample_count);
    let mut stsc_idx = 0usize;
    let mut chunk_idx = 0usize;
    let mut samples_left_in_chunk = 0u32;
    let mut intra_offset = 0u64;
    let mut dts_ticks = 0u64;
    for idx in 0..count {
        while stts_left == 0 {
            stts_idx += 1;
            let Some((remaining, _)) = stts.get(stts_idx) else {
                return Err("stts does not cover all samples".to_owned());
            };
            stts_left = *remaining;
        }
        let duration_ticks = stts.get(stts_idx).map_or(0, |(_, delta)| *delta);
        stts_left -= 1;

        if samples_left_in_chunk == 0 {
            if chunk_idx >= chunk_offsets.len() {
                return Err("mp4 chunk table ends before samples".to_owned());
            }
            let chunk_number = (chunk_idx + 1) as u32;
            while stsc_idx + 1 < stsc.len()
                && stsc.get(stsc_idx + 1).is_some_and(|(first, _)| *first <= chunk_number)
            {
                stsc_idx += 1;
            }
            let samples_per_chunk = stsc.get(stsc_idx).map_or(0, |(_, count)| *count);
            if samples_per_chunk == 0 {
                return Err("mp4 stsc has zero samples per chunk".to_owned());
            }
            samples_left_in_chunk = samples_per_chunk;
            intra_offset = 0;
        }
        let size = if default_size != 0 {
            default_size
        } else {
            *sizes
                .get(idx)
                .ok_or_else(|| "mp4 stsz shorter than sample count".to_owned())?
        };
        let chunk_offset = *chunk_offsets
            .get(chunk_idx)
            .ok_or_else(|| "mp4 chunk offset missing".to_owned())?;
        let offset = chunk_offset
            .checked_add(intra_offset)
            .ok_or_else(|| "mp4 sample offset overflow".to_owned())?;
        let end = offset
            .checked_add(u64::from(size))
            .ok_or_else(|| "mp4 sample end overflow".to_owned())?;
        if end > total_len {
            return Err(format!(
                "mp4 sample [{offset}..{end}) exceeds file length {total_len}"
            ));
        }
        intra_offset = intra_offset.saturating_add(u64::from(size));
        samples_left_in_chunk -= 1;
        if samples_left_in_chunk == 0 {
            chunk_idx += 1;
        }
        let cts = ctts.and_then(|map| map.get(idx).copied()).unwrap_or(0);
        let pts_ticks = i128::from(dts_ticks) + i128::from(cts);
        let pts_us = if pts_ticks <= 0 {
            0
        } else {
            i64::try_from(pts_ticks * 1_000_000 / timescale).unwrap_or(i64::MAX)
        };
        let duration_us =
            i64::try_from(i128::from(duration_ticks) * 1_000_000 / timescale)
                .unwrap_or(i64::MAX);
        let keyframe = sync_map.and_then(|map| map.get(idx).copied()).unwrap_or(true);
        samples.push(SampleEntry {
            pts_us,
            duration_us,
            offset,
            size,
            keyframe,
        });
        dts_ticks = dts_ticks.saturating_add(u64::from(duration_ticks));
    }
    Ok(samples)
}

#[cfg(test)]
#[path = "mp4_file_tests.rs"]
mod tests;
