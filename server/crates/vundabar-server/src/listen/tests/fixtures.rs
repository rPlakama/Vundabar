//! Synthetic FLAC/PNG fixture builders and the shared Listen test dataset.
//!
//! The repository ships no audio binaries; every Listen test writes tiny valid
//! FLAC headers (STREAMINFO + VORBIS_COMMENT + optional PICTURE) plus
//! deterministic padding bytes at test time, and uses generated solid-colour
//! PNGs as embedded / sibling cover art.

use std::path::{Path, PathBuf};

/// Minimal valid 8x8 solid-colour PNG (decodable by `image`, usable as cover).
pub fn sample_png(rgb: [u8; 3]) -> Vec<u8> {
    let mut image = image::RgbaImage::new(8, 8);
    for pixel in image.pixels_mut() {
        *pixel = image::Rgba([rgb[0], rgb[1], rgb[2], 255]);
    }
    let mut bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut bytes);
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .expect("encode png");
    bytes
}

/// Declarative description of one synthetic FLAC file.
#[derive(Debug, Clone)]
pub struct FlacSpec {
    pub title: String,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub tag: Option<String>,
    pub duration_secs: u32,
    pub cover_png: Option<Vec<u8>>,
    pub pad_bytes: usize,
}

impl FlacSpec {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_owned(),
            artist: None,
            album_artist: None,
            album: None,
            track_no: None,
            disc_no: None,
            year: None,
            genre: None,
            tag: None,
            duration_secs: 120,
            cover_png: None,
            pad_bytes: 4096,
        }
    }

    pub fn artist(mut self, value: &str) -> Self {
        self.artist = Some(value.to_owned());
        self
    }

    pub fn album_artist(mut self, value: &str) -> Self {
        self.album_artist = Some(value.to_owned());
        self
    }

    pub fn album(mut self, value: &str) -> Self {
        self.album = Some(value.to_owned());
        self
    }

    pub fn track_no(mut self, value: u32) -> Self {
        self.track_no = Some(value);
        self
    }

    pub fn disc_no(mut self, value: u32) -> Self {
        self.disc_no = Some(value);
        self
    }

    pub fn year(mut self, value: &str) -> Self {
        self.year = Some(value.to_owned());
        self
    }

    pub fn genre(mut self, value: &str) -> Self {
        self.genre = Some(value.to_owned());
        self
    }

    pub fn tag(mut self, value: &str) -> Self {
        self.tag = Some(value.to_owned());
        self
    }

    pub fn duration_secs(mut self, value: u32) -> Self {
        self.duration_secs = value;
        self
    }

    pub fn cover_png(mut self, value: Vec<u8>) -> Self {
        self.cover_png = Some(value);
        self
    }

    pub fn pad_bytes(mut self, value: usize) -> Self {
        self.pad_bytes = value;
        self
    }
}

fn vorbis_comment(entries: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(b"test");
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (key, value) in entries {
        let line = format!("{key}={value}");
        out.extend_from_slice(&(line.len() as u32).to_le_bytes());
        out.extend_from_slice(line.as_bytes());
    }
    out
}

/// Build a probe-supported FLAC byte stream (STREAMINFO + VORBIS_COMMENT +
/// optional PICTURE + deterministic padding bytes).
pub fn build_flac(spec: &FlacSpec) -> Vec<u8> {
    let mut out = b"fLaC".to_vec();
    let sample_rate = 44_100u32;
    let total_samples = u64::from(spec.duration_secs.max(1)) * u64::from(sample_rate);
    let mut streaminfo = [0u8; 34];
    streaminfo[10] = (sample_rate >> 12) as u8;
    streaminfo[11] = (sample_rate >> 4) as u8;
    // channels-1 = 1 (stereo) => bits 1..3; bits-per-sample-1 = 15 => bits 4..8
    // (high nibble in byte 13, low nibble in byte 12), sample count low 4 bits
    // in byte 13.
    streaminfo[12] = (((sample_rate & 0x0F) as u8) << 4) | 0x02;
    streaminfo[13] = 0xF0 | (((total_samples >> 32) & 0x0F) as u8);
    streaminfo[14..18].copy_from_slice(&(total_samples as u32).to_be_bytes());
    out.extend_from_slice(&[0x00, 0x00, 0x00, 34]);
    out.extend_from_slice(&streaminfo);

    let mut comments: Vec<(String, String)> = vec![("TITLE".to_owned(), spec.title.clone())];
    if let Some(artist) = &spec.artist {
        comments.push(("ARTIST".to_owned(), artist.clone()));
    }
    if let Some(album_artist) = &spec.album_artist {
        comments.push(("ALBUMARTIST".to_owned(), album_artist.clone()));
    }
    if let Some(album) = &spec.album {
        comments.push(("ALBUM".to_owned(), album.clone()));
    }
    if let Some(track_no) = spec.track_no {
        comments.push(("TRACKNUMBER".to_owned(), track_no.to_string()));
    }
    if let Some(disc_no) = spec.disc_no {
        comments.push(("DISCNUMBER".to_owned(), disc_no.to_string()));
    }
    if let Some(year) = &spec.year {
        comments.push(("DATE".to_owned(), year.clone()));
    }
    if let Some(genre) = &spec.genre {
        comments.push(("GENRE".to_owned(), genre.clone()));
    }
    if let Some(tag) = &spec.tag {
        comments.push(("TAG".to_owned(), tag.clone()));
    }
    let vc = vorbis_comment(&comments);
    let has_cover = spec.cover_png.is_some();
    out.push(0x04 | if has_cover { 0x00 } else { 0x80 });
    out.extend_from_slice(&(vc.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(&vc);

    if let Some(png) = &spec.cover_png {
        let mut picture = Vec::new();
        picture.extend_from_slice(&3u32.to_be_bytes());
        picture.extend_from_slice(&9u32.to_be_bytes());
        picture.extend_from_slice(b"image/png");
        picture.extend_from_slice(&0u32.to_be_bytes());
        picture.extend_from_slice(&8u32.to_be_bytes());
        picture.extend_from_slice(&8u32.to_be_bytes());
        picture.extend_from_slice(&24u32.to_be_bytes());
        picture.extend_from_slice(&0u32.to_be_bytes());
        picture.extend_from_slice(&(png.len() as u32).to_be_bytes());
        picture.extend_from_slice(png);
        out.push(0x06 | 0x80);
        out.extend_from_slice(&(picture.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&picture);
    }

    for index in 0..spec.pad_bytes {
        out.push(((index * 37 + 11) % 251) as u8);
    }
    out
}

/// Write one synthetic FLAC under `root/rel_path`, creating parent dirs.
pub fn write_flac(root: &Path, rel_path: &str, spec: &FlacSpec) -> PathBuf {
    let path = root.join(rel_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create dirs");
    }
    std::fs::write(&path, build_flac(spec)).expect("write flac");
    path
}

/// Padding appended after the FLAC headers so synthetic files are ~300 KiB and
/// report a non-zero bitrate (a 4 KiB "180 s" file would round to 0 kbps).
pub const SYNTHETIC_AUDIO_PAD: usize = 300_000;

/// Fixed metadata for the Music library fixture used across tests.
pub const TITLE_MORNING: &str = "Morning Light";
pub const TITLE_EVENING: &str = "Evening Glow";
pub const TITLE_CITY: &str = "City Lights";
pub const TITLE_FIRST: &str = "First Signal";
pub const TITLE_SECRET: &str = "Secret Track";
pub const ALBUM_DAWN: &str = "Dawn";
pub const ALBUM_NIGHT: &str = "Night";
pub const ALBUM_FIRST: &str = "First";
pub const ALBUM_HIDDEN: &str = "Hidden Album";
pub const ARTIST_ADA: &str = "Ada";
pub const ARTIST_BETA: &str = "Beta";
pub const ARTIST_GAMMA: &str = "Gamma";
pub const GENRE_AMBIENT: &str = "Ambient";
pub const GENRE_ELECTRONIC: &str = "Electronic";
pub const GENRE_ROCK: &str = "Rock";
pub const GENRE_JAZZ: &str = "Jazz";

/// Seed the accessible "Music" library fixture:
/// * Ada / Dawn: "Morning Light" (embedded cover, 180 s, Ambient) +
///   "Evening Glow" (200 s, Ambient);
/// * Ada / Night: "City Lights" (sibling `cover.png`, 150 s, Electronic,
///   `TAG=late-night`);
/// * Beta / First: "First Signal" (no cover, 120 s, Rock).
pub fn seed_music_library(root: &Path) {
    let red = sample_png([200, 40, 40]);
    write_flac(
        root,
        "Ada/Dawn/01 Morning Light.flac",
        &FlacSpec::new(TITLE_MORNING)
            .artist(ARTIST_ADA)
            .album_artist(ARTIST_ADA)
            .album(ALBUM_DAWN)
            .track_no(1)
            .disc_no(1)
            .year("2024-05-01")
            .genre(GENRE_AMBIENT)
            .duration_secs(180)
            .pad_bytes(SYNTHETIC_AUDIO_PAD)
            .cover_png(red),
    );
    write_flac(
        root,
        "Ada/Dawn/02 Evening Glow.flac",
        &FlacSpec::new(TITLE_EVENING)
            .artist(ARTIST_ADA)
            .album_artist(ARTIST_ADA)
            .album(ALBUM_DAWN)
            .track_no(2)
            .disc_no(1)
            .year("2024-05-01")
            .genre(GENRE_AMBIENT)
            .duration_secs(200)
            .pad_bytes(SYNTHETIC_AUDIO_PAD),
    );
    write_flac(
        root,
        "Ada/Night/01 City Lights.flac",
        &FlacSpec::new(TITLE_CITY)
            .artist(ARTIST_ADA)
            .album_artist(ARTIST_ADA)
            .album(ALBUM_NIGHT)
            .track_no(1)
            .disc_no(1)
            .year("2023-01-15")
            .genre(GENRE_ELECTRONIC)
            .tag("late-night")
            .duration_secs(150)
            .pad_bytes(SYNTHETIC_AUDIO_PAD),
    );
    let blue = sample_png([20, 80, 200]);
    std::fs::write(root.join("Ada/Night/cover.png"), blue).expect("write sibling cover");
    write_flac(
        root,
        "Bands/Beta/01 First Signal.flac",
        &FlacSpec::new(TITLE_FIRST)
            .artist(ARTIST_BETA)
            .album_artist(ARTIST_BETA)
            .album(ALBUM_FIRST)
            .track_no(1)
            .disc_no(1)
            .year("2022-09-10")
            .genre(GENRE_ROCK)
            .duration_secs(120)
            .pad_bytes(SYNTHETIC_AUDIO_PAD),
    );
}

/// Seed the "Other" (hidden for ungranted members) library fixture:
/// Gamma / Hidden Album: "Secret Track" (90 s, Jazz).
pub fn seed_hidden_library(root: &Path) {
    write_flac(
        root,
        "Gamma/01 Secret Track.flac",
        &FlacSpec::new(TITLE_SECRET)
            .artist(ARTIST_GAMMA)
            .album_artist(ARTIST_GAMMA)
            .album(ALBUM_HIDDEN)
            .track_no(1)
            .disc_no(1)
            .year("2021-03-03")
            .genre(GENRE_JAZZ)
            .duration_secs(90)
            .pad_bytes(SYNTHETIC_AUDIO_PAD),
    );
}

/// Snapshot of every path + size + content hash under `root` (read-only guard).
pub fn tree_fingerprint(root: &Path) -> Vec<(String, u64, String)> {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let bytes = std::fs::read(&path).unwrap_or_default();
                let hash = crate::read::formats::media::sha256_bytes_hex(&bytes);
                entries.push((
                    path.strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned(),
                    bytes.len() as u64,
                    hash,
                ));
            }
        }
    }
    entries.sort();
    entries
}
