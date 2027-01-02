//! Pure-Rust SRT → WebVTT converter with charset detection (reusing
//! `chardetng` + `encoding_rs`) and sanitization via `subtitles_vtt`.
//!
//! Eliminates the second `ffmpeg` spawn on cold WebVTT requests for `.srt`
//! sidecars and freshly extracted embedded `.raw.srt` streams.

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::UTF_8;

use super::vtt::sanitize_webvtt_cow;

/// Decode raw subtitle bytes to UTF-8, fast-pathing valid UTF-8 and BOMs
/// before falling back to `chardetng`.
fn decode_to_utf8(bytes: &[u8]) -> Option<std::borrow::Cow<'_, str>> {
    if bytes.is_empty() {
        return None;
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        if let Ok(utf8) = std::str::from_utf8(rest) {
            return Some(std::borrow::Cow::Borrowed(utf8));
        }
        let (decoded, had_err) = UTF_8.decode_without_bom_handling(rest);
        return (!had_err).then(|| std::borrow::Cow::Owned(decoded.into_owned()));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (decoded, _, had_err) = encoding_rs::UTF_16LE.decode(rest);
        return (!had_err).then(|| std::borrow::Cow::Owned(decoded.into_owned()));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (decoded, _, had_err) = encoding_rs::UTF_16BE.decode(rest);
        return (!had_err).then(|| std::borrow::Cow::Owned(decoded.into_owned()));
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return Some(std::borrow::Cow::Borrowed(utf8));
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
    let sample_len = bytes.len().min(64 * 1024);
    detector.feed(&bytes[..sample_len], sample_len == bytes.len());
    let encoding = detector.guess(None, Utf8Detection::Allow);
    let (decoded, _, _) = encoding.decode(bytes);
    Some(std::borrow::Cow::Owned(decoded.into_owned()))
}

/// Convert a single SRT timing line (`HH:MM:SS,mmm --> HH:MM:SS,mmm ...`) into
/// WebVTT syntax (`.` decimal separators, preserving trailing cue settings).
/// Returns `None` if `line` is not a valid SRT/VTT timing line.
fn convert_timing_line(line: &str) -> Option<String> {
    let arrow = line.find("-->")?;
    let left = line[..arrow].trim();
    let right_all = line[arrow + 3..].trim_start();
    let (right, settings) = match right_all.find([' ', '\t']) {
        Some(idx) => (&right_all[..idx], right_all[idx..].trim()),
        None => (right_all, ""),
    };
    let start = normalize_timestamp(left)?;
    let end = normalize_timestamp(right)?;
    let mut out = String::with_capacity(start.len() + end.len() + settings.len() + 6);
    out.push_str(&start);
    out.push_str(" --> ");
    out.push_str(&end);
    if !settings.is_empty() {
        out.push(' ');
        out.push_str(settings);
    }
    Some(out)
}

fn normalize_timestamp(token: &str) -> Option<String> {
    let trimmed = token.trim();
    let mut sep_split = trimmed.splitn(2, [',', '.']);
    let hms = sep_split.next()?;
    let ms = sep_split.next().unwrap_or("000");
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let s: u32 = parts[2].parse().ok()?;
    if m > 59 || s > 59 || ms.is_empty() || ms.len() > 3 || !ms.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut padded_ms = String::with_capacity(3);
    padded_ms.push_str(ms);
    while padded_ms.len() < 3 {
        padded_ms.push('0');
    }
    Some(format!("{h:02}:{m:02}:{s:02}.{padded_ms}"))
}

fn is_sequence_number(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

/// Convert raw SRT bytes to sanitized WebVTT text.
/// Returns `None` if bytes are empty, undecodable, or contain no valid cues
/// (callers should fall back to `ffmpeg`).
pub fn srt_bytes_to_webvtt(bytes: &[u8]) -> Option<String> {
    let decoded = decode_to_utf8(bytes)?;
    let mut out = String::with_capacity(decoded.len().saturating_add(16));
    out.push_str("WEBVTT\n\n");

    let mut cue_count = 0usize;
    let lines: Vec<&str> = decoded
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut idx = 0usize;
    while idx < lines.len() {
        while idx < lines.len() && lines[idx].trim().is_empty() {
            idx += 1;
        }
        if idx >= lines.len() {
            break;
        }
        let timing_idx = if convert_timing_line(lines[idx]).is_some() {
            idx
        } else if is_sequence_number(lines[idx])
            && idx + 1 < lines.len()
            && convert_timing_line(lines[idx + 1]).is_some()
        {
            idx + 1
        } else {
            return None;
        };
        let timing = convert_timing_line(lines[timing_idx])?;
        let mut cursor = timing_idx + 1;
        let mut payload = Vec::new();
        while cursor < lines.len() && !lines[cursor].trim().is_empty() {
            payload.push(lines[cursor]);
            cursor += 1;
        }
        if !payload.is_empty() {
            if cue_count > 0 {
                out.push('\n');
            }
            out.push_str(&timing);
            out.push('\n');
            for text_line in payload {
                out.push_str(text_line);
                out.push('\n');
            }
            cue_count += 1;
        }
        idx = cursor;
    }

    if cue_count == 0 {
        return None;
    }
    sanitize_webvtt_cow(&out).map(std::borrow::Cow::into_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_standard_utf8_srt_with_crlf_and_settings() {
        let srt = b"\xEF\xBB\xBF1\r\n00:00:01,250 --> 00:00:03,500 align:start\r\nHello\r\nWorld\r\n\r\n2\r\n00:01:02,5 --> 00:01:04,000\r\nSecond cue\r\n";
        let vtt = srt_bytes_to_webvtt(srt).unwrap_or_default();
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.250 --> 00:00:03.500 align:start"));
        assert!(vtt.contains("Hello\nWorld"));
        assert!(vtt.contains("00:01:02.500 --> 00:01:04.000"));
        assert!(!vtt.contains('\r'));
    }

    #[test]
    fn sanitizes_script_tags_and_rejects_empty_or_invalid() {
        let srt = b"1\n00:00:01,000 --> 00:00:02,000\nHi <script>alert(1)</script>there\n";
        let vtt = srt_bytes_to_webvtt(srt).unwrap_or_default();
        assert!(!vtt.is_empty());
        assert!(!vtt.contains("<script"));
        assert!(vtt.contains("Hi"));
        assert!(srt_bytes_to_webvtt(b"").is_none());
        assert!(srt_bytes_to_webvtt(b"not an srt file").is_none());
    }

    #[test]
    fn decodes_windows_1252_srt() {
        // "Café" in Windows-1252: 0xE9 = é
        let mut srt = b"1\n00:00:01,000 --> 00:00:02,000\nCaf".to_vec();
        srt.push(0xE9);
        srt.push(b'\n');
        let vtt = srt_bytes_to_webvtt(&srt).unwrap_or_default();
        assert!(vtt.contains("00:00:01.000 --> 00:00:02.000"));
        assert!(vtt.contains("Caf"));
    }
}
