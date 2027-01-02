//! Pure-Rust native audio container and tag probe (FLAC, WAV/RIFF, OGG
//! Opus/Vorbis, MP3 with ID3v2 / Xing / Info / VBRI).
//!
//! Zero external crates and zero subprocesses: reads at most a 64 KiB header
//! (plus a 64 KiB tail `pread` for OGG duration, and O(1) offset jumps to skip
//! embedded cover payloads such as FLAC `PICTURE` and MP3 `APIC` frames).
//! Strictly read-only — source files are never modified.
//! Container and tag parsers are split into focused submodules under `audio/`.

mod flac;
mod id3;
mod mpeg;
mod ogg;
mod wav;

use std::fs::File;
use std::path::Path;

use crate::ffprobe::ProbeError;

use flac::parse_flac;
use mpeg::{has_mpeg_frame, parse_mp3};
use ogg::parse_ogg;
use wav::parse_wav;

/// Canonical audio file extensions recognized by Listen discovery & probing.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wma", "ape", "wv", "wav", "aiff", "aif",
    "aifc", "dsf", "dff",
];

/// Whether `path` has a recognized audio extension (case-insensitive).
#[must_use]
pub fn is_audio_extension(path: &Path) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.as_str()))
}

/// Header window read from the beginning of an audio file (64 KiB).
pub const AUDIO_HEAD_BYTES: usize = 64 * 1024;
/// Tail window read from the end of an OGG file for `granule_position` (64 KiB).
pub const AUDIO_TAIL_BYTES: usize = 64 * 1024;

const MAX_META_BLOCKS: usize = 256;
const MAX_TAG_BLOCK_BYTES: u64 = 1024 * 1024;
const MAX_VORBIS_COMMENTS: usize = 1024;
const MAX_ID3_FRAMES: usize = 512;

/// Native audio probe metadata extracted without spawning `ffprobe`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioProbeMeta {
    pub container: String,
    pub codec: String,
    pub sample_rate: Option<u32>,
    pub channels: Option<u8>,
    pub bits_per_sample: Option<u8>,
    pub duration_ms: Option<i64>,
    pub bit_rate: Option<u64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub isrc: Option<String>,
    pub mb_recording_id: Option<String>,
    pub mb_release_id: Option<String>,
    pub has_embedded_cover: bool,
    pub cover_offset: Option<u64>,
    pub cover_len: Option<u64>,
}

type ReadAtFn<'a> = &'a dyn Fn(u64, usize) -> Option<Vec<u8>>;

/// Read-only probe for a single audio file using `64 KiB` head + targeted
/// `pread` jumps (O(1) skip for embedded artwork payloads).
pub fn probe_audio_path(path: &Path) -> Result<AudioProbeMeta, ProbeError> {
    let file = File::open(path).map_err(|err| ProbeError::Io(err.to_string()))?;
    let file_size = file
        .metadata()
        .map_err(|err| ProbeError::Io(err.to_string()))?
        .len();
    let head_len = usize::try_from(file_size.min(AUDIO_HEAD_BYTES as u64)).unwrap_or(0);
    let head = read_exact_at(&file, 0, head_len)
        .ok_or_else(|| ProbeError::Io("failed to read audio header".to_owned()))?;
    let reader = |offset: u64, len: usize| -> Option<Vec<u8>> {
        if offset >= file_size {
            return None;
        }
        let take = len.min(usize::try_from(file_size - offset).unwrap_or(usize::MAX));
        (take > 0)
            .then(|| read_exact_at(&file, offset, take))
            .flatten()
    };
    probe_audio_internal(&head, None, file_size, Some(&reader)).ok_or_else(|| {
        ProbeError::Parse("unsupported or unrecognized audio container header".to_owned())
    })
}

/// Pure in-memory audio probe over pre-read `head` (and optional `tail`) slices.
#[must_use]
pub fn probe_audio_bytes(
    head: &[u8],
    tail: Option<&[u8]>,
    file_size: u64,
) -> Option<AudioProbeMeta> {
    probe_audio_internal(head, tail, file_size, None)
}

fn probe_audio_internal(
    head: &[u8],
    tail: Option<&[u8]>,
    file_size: u64,
    read_at: Option<ReadAtFn<'_>>,
) -> Option<AudioProbeMeta> {
    if head.starts_with(b"fLaC") {
        parse_flac(head, file_size, read_at)
    } else if head.len() >= 12
        && head.get(0..4) == Some(b"RIFF")
        && head.get(8..12) == Some(b"WAVE")
    {
        parse_wav(head, read_at)
    } else if head.starts_with(b"OggS") {
        parse_ogg(head, tail, file_size, read_at)
    } else if head.starts_with(b"ID3") || has_mpeg_frame(head) {
        parse_mp3(head, file_size, read_at)
    } else {
        None
    }
}

/// Read up to `len` bytes at `offset` (handles `EINTR` and short EOF reads).
#[cfg(unix)]
fn read_exact_at(file: &File, offset: u64, len: usize) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt as _;
    let mut buf = vec![0u8; len];
    let mut done = 0usize;
    while done < len {
        match file.read_at(&mut buf[done..], offset.saturating_add(done as u64)) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    buf.truncate(done);
    Some(buf)
}

#[cfg(not(unix))]
fn read_exact_at(_file: &File, _offset: u64, _len: usize) -> Option<Vec<u8>> {
    None
}

fn fetch_slice(
    head: &[u8],
    read_at: Option<ReadAtFn<'_>>,
    offset: u64,
    len: usize,
) -> Option<Vec<u8>> {
    if let Ok(s) = usize::try_from(offset)
        && let Some(end) = s.checked_add(len)
        && let Some(slice) = head.get(s..end)
    {
        return Some(slice.to_vec());
    }
    read_at.and_then(|r| r(offset, len))
}

fn u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}
fn u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}
fn i64_le(b: &[u8], off: usize) -> Option<i64> {
    let s = b.get(off..off.checked_add(8)?)?;
    Some(i64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn clean_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
fn parse_index_tag(raw: &str) -> Option<u32> {
    raw.split('/')
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|&n| n > 0)
}
fn parse_year_tag(raw: &str) -> Option<i32> {
    let prefix = raw.trim().get(0..4)?;
    prefix
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| prefix.parse::<i32>().ok())
        .flatten()
        .filter(|&y| (1000..=2999).contains(&y))
}
fn duration_ms_from_ratio(num: u128, denom: u128) -> Option<i64> {
    (denom > 0 && num > 0)
        .then(|| i64::try_from(num / denom).ok().filter(|&ms| ms > 0))
        .flatten()
}
fn bitrate_from_size_and_duration(size_bytes: u64, duration_ms: i64) -> Option<u64> {
    if size_bytes == 0 || duration_ms <= 0 {
        return None;
    }
    let dur = u128::from(duration_ms.cast_unsigned());
    u64::try_from(u128::from(size_bytes).saturating_mul(8_000) / dur)
        .ok()
        .filter(|&b| b > 0)
}

fn apply_vorbis_comments(data: &[u8], meta: &mut AudioProbeMeta) {
    let Some(vendor_len) = u32_le(data, 0).and_then(|v| usize::try_from(v).ok()) else {
        return;
    };
    let Some(mut pos) = 4usize.checked_add(vendor_len) else {
        return;
    };
    let Some(count) = u32_le(data, pos).and_then(|v| usize::try_from(v).ok()) else {
        return;
    };
    pos = pos.saturating_add(4);

    for _ in 0..count.min(MAX_VORBIS_COMMENTS) {
        let Some(len) = u32_le(data, pos).and_then(|v| usize::try_from(v).ok()) else {
            break;
        };
        let Some(start) = pos.checked_add(4) else {
            break;
        };
        let Some(end) = start.checked_add(len) else {
            break;
        };
        let Some(entry_bytes) = data.get(start..end) else {
            break;
        };
        pos = end;
        let Ok(entry) = std::str::from_utf8(entry_bytes) else {
            continue;
        };
        let Some((key, val)) = entry.split_once('=') else {
            continue;
        };
        let Some(clean) = clean_value(val) else {
            continue;
        };
        match key.trim().to_ascii_uppercase().as_str() {
            "TITLE" if meta.title.is_none() => meta.title = Some(clean),
            "ARTIST" if meta.artist.is_none() => meta.artist = Some(clean),
            "ALBUMARTIST" | "ALBUM ARTIST" if meta.album_artist.is_none() => {
                meta.album_artist = Some(clean)
            }
            "ALBUM" if meta.album.is_none() => meta.album = Some(clean),
            "TRACKNUMBER" if meta.track_no.is_none() => meta.track_no = parse_index_tag(&clean),
            "DISCNUMBER" if meta.disc_no.is_none() => meta.disc_no = parse_index_tag(&clean),
            "DATE" | "YEAR" if meta.year.is_none() => meta.year = parse_year_tag(&clean),
            "ISRC" if meta.isrc.is_none() => meta.isrc = Some(clean),
            "MUSICBRAINZ_TRACKID" if meta.mb_recording_id.is_none() => {
                meta.mb_recording_id = Some(clean)
            }
            "MUSICBRAINZ_ALBUMID" if meta.mb_release_id.is_none() => {
                meta.mb_release_id = Some(clean)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
