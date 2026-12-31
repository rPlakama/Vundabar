//! Magic-byte image MIME sniffing and MIME normalization.

/// Magic-byte image MIME sniffer. Returns the canonical MIME type for PNG,
/// JPEG, GIF, WebP, BMP, AVIF and SVG (as `image/svg+xml` — raster-only
/// callers must reject SVG explicitly, see [`is_raster_image_mime`]).
#[must_use]
pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("image/jpeg");
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some("image/bmp");
    }
    if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
    {
        return Some("image/avif");
    }
    // SVG: tolerate UTF-8 BOM, XML prolog and leading whitespace/comments.
    let head = &bytes[..bytes.len().min(1024)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("<svg")
        || ((trimmed.starts_with("<?xml") || trimmed.starts_with("<!--"))
            && text.to_ascii_lowercase().contains("<svg"))
    {
        return Some("image/svg+xml");
    }
    None
}

/// Return the canonical static MIME string for a raster image type (SVG is
/// excluded: it can execute script if navigated directly).
#[must_use]
pub fn canonical_raster_mime(raw: &str) -> Option<&'static str> {
    match base_mime(raw).as_str() {
        "image/png" => Some("image/png"),
        "image/jpeg" => Some("image/jpeg"),
        "image/gif" => Some("image/gif"),
        "image/webp" => Some("image/webp"),
        "image/bmp" => Some("image/bmp"),
        "image/avif" => Some("image/avif"),
        _ => None,
    }
}

/// Whether a MIME type is a raster image format safe to serve/cache as cover
/// art (SVG is excluded: it can execute script if navigated directly).
#[must_use]
pub fn is_raster_image_mime(mime: &str) -> bool {
    canonical_raster_mime(mime).is_some()
}

/// Normalize a MIME type to its base value (lowercase, parameters stripped).
#[must_use]
pub fn base_mime(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}
