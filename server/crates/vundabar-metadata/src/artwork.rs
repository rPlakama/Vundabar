//! Deterministic local artwork discovery, raster decoding and HCT palette
//! extraction for Watch items and series.
//!
//! * [`discover_artwork`] scans one directory (a film folder, a series folder,
//!   or a season/episode folder) for conventional artwork file names:
//!   `poster|folder|cover` (poster), `backdrop|fanart|banner` (backdrop),
//!   `logo|clearart` (logo), `thumb|landscape` (thumb) with
//!   `jpg|jpeg|png|webp` extensions. Discovery is read-only and deterministic.
//! * [`decode_artwork`] sniffs the raster MIME (SVG is always rejected), decodes
//!   with the `image` crate for real dimensions, hashes the bytes (ETag /
//!   cache key) and derives the Material 3 HCT palette through
//!   [`vundabar_theme::dominant_seed_rgba`] + [`vundabar_theme::palette_for_seed`].
//!   Palettes are computed from a bounded thumbnail (never full-resolution
//!   pixel copies) and only when the call succeeds.
//!
//! Database/cache persistence (`media.db:artwork_cache` + `palette_cache`,
//! files under `config.cache_dir/artwork/...`) is performed by the server
//! (`watch::artwork_store`) so this crate stays free of SQLite and never
//! writes anywhere near a library root.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use vundabar_types::PaletteScheme;

/// Maximum artwork bytes accepted for decode (matches the HTTP image cap).
pub const MAX_ARTWORK_BYTES: usize = 12 * 1024 * 1024;
/// Longest edge, in pixels, of the image used for palette extraction.
pub const MAX_PALETTE_SAMPLE: u32 = 128;

/// Artwork slots stored in `media.db:artwork_cache.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ArtworkKind {
    Poster,
    Backdrop,
    Logo,
    Thumb,
}

impl ArtworkKind {
    /// All artwork kinds in discovery/preference order.
    pub const ALL: [Self; 4] = [Self::Poster, Self::Backdrop, Self::Logo, Self::Thumb];

    /// Wire/DB string (`poster` | `backdrop` | `logo` | `thumb`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Backdrop => "backdrop",
            Self::Logo => "logo",
            Self::Thumb => "thumb",
        }
    }

    /// Parse a wire/DB artwork kind.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "poster" => Some(Self::Poster),
            "backdrop" => Some(Self::Backdrop),
            "logo" => Some(Self::Logo),
            "thumb" => Some(Self::Thumb),
            _ => None,
        }
    }

    /// Conventional file-name stems for this slot, in preference order.
    #[must_use]
    pub fn base_names(self) -> &'static [&'static str] {
        match self {
            Self::Poster => &["poster", "folder", "cover"],
            Self::Backdrop => &["backdrop", "fanart", "banner"],
            Self::Logo => &["logo", "clearart"],
            Self::Thumb => &["thumb", "landscape"],
        }
    }
}

/// Supported raster extensions in preference order.
const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// One artwork file discovered in a media directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredArtwork {
    pub kind: ArtworkKind,
    pub path: PathBuf,
}

/// Raster artwork decode + palette result.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedArtwork {
    /// SHA-256 of the original file bytes, lowercase hex (ETag + content hash).
    pub content_hash: String,
    /// Sniffed raster MIME (`image/jpeg`, `image/png`, `image/webp`, ...).
    pub mime_type: String,
    /// Intrinsic image width in pixels.
    pub width: u32,
    /// Intrinsic image height in pixels.
    pub height: u32,
    /// Dominant ARGB seed for the HCT palette (`None` for fully transparent art).
    pub palette_seed: Option<u32>,
    /// Full dark + light Material 3 scheme for `palette_seed`.
    pub palette: Option<PaletteScheme>,
}

/// Artwork decode failures (all safe to surface as a skipped artwork, never a
/// scan failure).
#[derive(Debug, Clone, thiserror::Error)]
pub enum ArtworkError {
    #[error("Artwork could not be recognized as a raster image")]
    Unrecognized,
    #[error("Artwork type '{0}' is not accepted (raster images only, no SVG)")]
    Unsupported(String),
    #[error("Artwork could not be decoded: {0}")]
    Decode(String),
    #[error("Artwork exceeds the {MAX_ARTWORK_BYTES}-byte limit")]
    TooLarge,
}

/// SHA-256 hex digest of `bytes` (lowercase).
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Discover conventional artwork files inside `dir` (read-only, deterministic).
///
/// Only regular files directly inside `dir` are considered. At most one file
/// per [`ArtworkKind`] is returned, in [`ArtworkKind::ALL`] order.
#[must_use]
pub fn discover_artwork(dir: &Path) -> Vec<DiscoveredArtwork> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    // Lowercase file name -> actual path; BTreeMap keeps iteration sorted.
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        files
            .entry(name.to_ascii_lowercase())
            .or_insert(entry.path());
    }
    let mut out = Vec::new();
    for kind in ArtworkKind::ALL {
        'kinds: for base in kind.base_names() {
            for ext in IMAGE_EXTENSIONS {
                let candidate = format!("{base}.{ext}");
                if let Some(path) = files.get(&candidate) {
                    out.push(DiscoveredArtwork {
                        kind,
                        path: path.clone(),
                    });
                    break 'kinds;
                }
            }
        }
    }
    out
}

/// Discover only one artwork slot in `dir`.
#[must_use]
pub fn discover_kind(dir: &Path, kind: ArtworkKind) -> Option<PathBuf> {
    discover_artwork(dir)
        .into_iter()
        .find(|found| found.kind == kind)
        .map(|found| found.path)
}

/// Decode one artwork file's bytes, sniffing the raster MIME (SVG rejected) and
/// computing the HCT palette from a bounded thumbnail.
///
/// CPU/IO bound: call from `spawn_blocking` in server code.
pub fn decode_artwork(bytes: &[u8]) -> Result<DecodedArtwork, ArtworkError> {
    if bytes.len() > MAX_ARTWORK_BYTES {
        return Err(ArtworkError::TooLarge);
    }
    let mime = crate::http_safe::sniff_image_mime(bytes).ok_or(ArtworkError::Unrecognized)?;
    if !crate::http_safe::is_raster_image_mime(mime) {
        return Err(ArtworkError::Unsupported(mime.to_owned()));
    }
    let image =
        image::load_from_memory(bytes).map_err(|err| ArtworkError::Decode(err.to_string()))?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return Err(ArtworkError::Decode("image has zero dimensions".to_owned()));
    }
    let rgba = image.to_rgba8();
    let (sample_width, sample_height, sample) =
        if width > MAX_PALETTE_SAMPLE || height > MAX_PALETTE_SAMPLE {
            let scale = f64::from(MAX_PALETTE_SAMPLE) / f64::from(width.max(height));
            let target_width = (f64::from(width) * scale)
                .round()
                .clamp(1.0, f64::from(MAX_PALETTE_SAMPLE)) as u32;
            let target_height = (f64::from(height) * scale)
                .round()
                .clamp(1.0, f64::from(MAX_PALETTE_SAMPLE)) as u32;
            let thumb = image::imageops::thumbnail(&rgba, target_width, target_height);
            (thumb.width(), thumb.height(), thumb.into_raw())
        } else {
            (width, height, rgba.into_raw())
        };
    let palette_seed = vundabar_theme::dominant_seed_rgba(sample_width, sample_height, &sample);
    let palette = palette_seed.map(vundabar_theme::palette_for_seed);
    Ok(DecodedArtwork {
        content_hash: sha256_hex(bytes),
        mime_type: mime.to_owned(),
        width,
        height,
        palette_seed,
        palette,
    })
}

/// File extension (without dot) for a raster MIME type, for cache file names.
#[must_use]
pub fn extension_for_mime(mime: &str) -> &'static str {
    match crate::http_safe::base_mime(mime).as_str() {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        "image/avif" => "avif",
        _ => "bin",
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/watch-library")
    }

    #[test]
    fn discovers_fixture_film_and_series_artwork() {
        let film = fixtures().join("Films/Test Film (2020)");
        let found = discover_artwork(&film);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, ArtworkKind::Poster);
        assert_eq!(found[0].path, film.join("poster.jpg"));
        assert_eq!(found[1].kind, ArtworkKind::Backdrop);
        assert_eq!(found[1].path, film.join("backdrop.jpg"));

        let show = fixtures().join("Series/Test Show");
        let found = discover_artwork(&show);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, ArtworkKind::Poster);
        assert_eq!(found[1].kind, ArtworkKind::Backdrop);

        // Season folder carries no conventional artwork.
        let season = fixtures().join("Series/Test Show/Season 01");
        assert!(discover_artwork(&season).is_empty());
        assert!(discover_artwork(&fixtures().join("does-not-exist")).is_empty());
    }

    #[test]
    fn discovery_prefers_conventional_names_and_extensions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().to_path_buf();
        // poster.png exists alongside poster.jpg: jpg precedes png.
        std::fs::write(dir.join("poster.png"), b"not-an-image").expect("write png");
        std::fs::write(dir.join("poster.jpg"), b"not-an-image").expect("write jpg");
        std::fs::write(dir.join("fanart.webp"), b"x").expect("write fanart");
        std::fs::write(dir.join("banner.jpg"), b"x").expect("write banner");
        std::fs::write(dir.join("clearart.png"), b"x").expect("write clearart");
        std::fs::write(dir.join("thumb.jpg"), b"x").expect("write thumb");
        std::fs::write(dir.join("notes.txt"), b"x").expect("write notes");
        std::fs::create_dir(dir.join("poster.webp")).expect("mkdir");
        let found = discover_artwork(&dir);
        let kinds: Vec<ArtworkKind> = found.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ArtworkKind::Poster,
                ArtworkKind::Backdrop,
                ArtworkKind::Logo,
                ArtworkKind::Thumb
            ]
        );
        assert_eq!(found[0].path, dir.join("poster.jpg"));
        assert_eq!(found[1].path, dir.join("fanart.webp"));
        assert_eq!(found[2].path, dir.join("clearart.png"));
        assert_eq!(found[3].path, dir.join("thumb.jpg"));
        assert_eq!(
            discover_kind(&dir, ArtworkKind::Backdrop),
            Some(dir.join("fanart.webp"))
        );
        assert_eq!(
            discover_kind(&dir, ArtworkKind::Poster),
            Some(dir.join("poster.jpg"))
        );
    }

    #[test]
    fn decodes_fixture_posters_and_backdrops_with_palettes() {
        let film = fixtures().join("Films/Test Film (2020)");
        let poster = std::fs::read(film.join("poster.jpg")).expect("read poster");
        let decoded = decode_artwork(&poster).expect("decode film poster");
        assert_eq!(decoded.mime_type, "image/jpeg");
        assert_eq!((decoded.width, decoded.height), (320, 480));
        assert_eq!(decoded.content_hash.len(), 64);
        assert!(decoded.content_hash.bytes().all(|b| b.is_ascii_hexdigit()));
        let seed = decoded.palette_seed.expect("poster yields a seed");
        let palette = decoded.palette.as_ref().expect("poster yields a palette");
        assert_eq!(palette.seed_argb, seed);
        assert_eq!(palette.source_hex, vundabar_theme::source_hex(seed));
        assert_eq!(palette.dark.iter_pairs().count(), 36);
        assert_eq!(palette.light.iter_pairs().count(), 36);

        // Deterministic: same bytes -> identical seed, hash and scheme.
        let again = decode_artwork(&poster).expect("decode again");
        assert_eq!(again, decoded);

        let backdrop = std::fs::read(film.join("backdrop.jpg")).expect("read backdrop");
        let decoded_backdrop = decode_artwork(&backdrop).expect("decode backdrop");
        assert_eq!(
            (decoded_backdrop.width, decoded_backdrop.height),
            (640, 360)
        );
        assert_ne!(decoded_backdrop.content_hash, decoded.content_hash);
        assert!(decoded_backdrop.palette.is_some());

        // Film and show posters have distinct palettes (teal/orange vs indigo/magenta).
        let show = fixtures().join("Series/Test Show");
        let show_poster = std::fs::read(show.join("poster.jpg")).expect("read show poster");
        let decoded_show = decode_artwork(&show_poster).expect("decode show poster");
        assert!(decoded_show.palette.is_some());
        assert_ne!(decoded_show.palette_seed, decoded.palette_seed);
        assert_ne!(decoded_show.content_hash, decoded.content_hash);
    }

    #[test]
    fn decodes_synthetic_png_and_handles_transparency() {
        let solid = image::RgbaImage::from_pixel(4, 4, image::Rgba([0x33, 0x66, 0x99, 0xFF]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(solid)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .expect("encode png");
        let png = cursor.into_inner();
        let decoded = decode_artwork(&png).expect("decode png");
        assert_eq!(decoded.mime_type, "image/png");
        assert_eq!((decoded.width, decoded.height), (4, 4));
        assert_eq!(decoded.palette_seed, Some(0xFF33_6699));
        assert_eq!(extension_for_mime(&decoded.mime_type), "png");
        assert_eq!(
            decoded.palette.as_ref().map(|p| p.source_hex.as_str()),
            Some("#336699")
        );

        let clear = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(clear)
            .write_to(&mut cursor, image::ImageFormat::Png)
            .expect("encode clear png");
        let decoded_clear = decode_artwork(cursor.get_ref()).expect("decode clear png");
        assert_eq!(decoded_clear.palette_seed, None);
        assert_eq!(decoded_clear.palette, None);
    }

    #[test]
    fn rejects_svg_garbage_and_oversized_payloads() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><script>alert(1)</script></svg>"#;
        match decode_artwork(svg) {
            Err(ArtworkError::Unsupported(mime)) => assert_eq!(mime, "image/svg+xml"),
            other => panic!("SVG must be rejected, got {other:?}"),
        }
        assert!(matches!(
            decode_artwork(b"plain text"),
            Err(ArtworkError::Unrecognized)
        ));
        assert!(matches!(
            decode_artwork(b"\x89PNG\r\n\x1a\nnot-really-a-png"),
            Err(ArtworkError::Decode(_))
        ));
        let oversized = vec![0u8; MAX_ARTWORK_BYTES + 1];
        assert!(matches!(
            decode_artwork(&oversized),
            Err(ArtworkError::TooLarge)
        ));
        assert_eq!(extension_for_mime("image/jpeg; charset=binary"), "jpg");
    }

    #[test]
    fn artwork_kind_wire_names_round_trip() {
        for kind in ArtworkKind::ALL {
            assert_eq!(ArtworkKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(ArtworkKind::parse("poster"), Some(ArtworkKind::Poster));
        assert_eq!(ArtworkKind::parse("banner"), None);
        assert_eq!(ArtworkKind::parse("POSTER"), Some(ArtworkKind::Poster));
    }
}
