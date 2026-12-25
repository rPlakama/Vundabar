//! Pure-Rust HLS fMP4 playlist parser, `hls_start_ms` offset clock, and
//! bounded startup/rebuffer runway helpers for the native Android player.

/// Minimum buffered runway (ms) required before starting playback on HLS.
pub const HLS_START_RUNWAY_MS: i64 = 4_000;
/// Minimum buffered runway (ms) required to resume after a mid-stream rebuffer.
pub const HLS_REBUFFER_RUNWAY_MS: i64 = 3_000;
/// Periodic session heartbeat interval (well under server's 45s idle timeout).
pub const HLS_HEARTBEAT_SECS: u64 = 15;

#[derive(Debug, Clone, PartialEq)]
pub struct HlsSegment {
    pub uri: String,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HlsPlaylist {
    pub map_uri: Option<String>,
    pub segments: Vec<HlsSegment>,
    pub ended: bool,
}

/// Resolve a relative HLS URI against the playlist URL.
#[must_use]
pub fn resolve_hls_uri(playlist_url: &str, uri: &str) -> String {
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return uri.to_owned();
    }
    if uri.starts_with('/') {
        if let Some(scheme_end) = playlist_url.find("://") {
            let rest = &playlist_url[scheme_end + 3..];
            if let Some(path_start) = rest.find('/') {
                return format!("{}{uri}", &playlist_url[..scheme_end + 3 + path_start]);
            }
        }
        return uri.to_owned();
    }
    match playlist_url.rfind('/') {
        Some(idx) => format!("{}{uri}", &playlist_url[..=idx]),
        None => uri.to_owned(),
    }
}

/// Parse an fMP4 HLS event or VOD media playlist.
#[must_use]
pub fn parse_hls_playlist(text: &str, playlist_url: &str) -> HlsPlaylist {
    let mut playlist = HlsPlaylist::default();
    let mut pending_ms: Option<i64> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(start) = rest.find("URI=\"") {
                let after = &rest[start + 5..];
                if let Some(end) = after.find('"') {
                    playlist.map_uri = Some(resolve_hls_uri(playlist_url, &after[..end]));
                }
            }
        } else if line.starts_with("#EXT-X-ENDLIST") {
            playlist.ended = true;
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let num = rest.split(',').next().unwrap_or("").trim();
            if let Ok(secs) = num.parse::<f64>()
                && secs.is_finite()
                && secs > 0.0
            {
                pending_ms = Some((secs * 1000.0).round() as i64);
            }
        } else if !line.starts_with('#')
            && let Some(dur_ms) = pending_ms.take()
        {
            playlist.segments.push(HlsSegment {
                uri: resolve_hls_uri(playlist_url, line),
                duration_ms: dur_ms,
            });
        }
    }
    playlist
}

/// Compute absolute media position for an HLS session (`hls_start_ms + local_ms`).
#[must_use]
pub fn absolute_hls_position_ms(
    hls_start_ms: i64,
    media_start_ms: i64,
    local_ms: i64,
    duration_ms: i64,
) -> i64 {
    let rel = (local_ms - media_start_ms).max(0);
    let pos = hls_start_ms.saturating_add(rel);
    if duration_ms > 0 {
        pos.clamp(0, duration_ms)
    } else {
        pos.max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_growing_and_ended_fmp4_playlists() {
        let m3u8 = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.002,\nseg_00000.m4s\n#EXTINF:2.0,\nseg_00001.m4s\n#EXT-X-ENDLIST\n";
        let pl = parse_hls_playlist(
            m3u8,
            "https://vundabar.test/api/v1/watch/stream/hls/s1/stream.m3u8",
        );
        assert!(pl.ended);
        assert_eq!(
            pl.map_uri.as_deref(),
            Some("https://vundabar.test/api/v1/watch/stream/hls/s1/init.mp4")
        );
        assert_eq!(pl.segments.len(), 2);
        assert_eq!(pl.segments[0].duration_ms, 2002);
        assert_eq!(
            pl.segments[1].uri,
            "https://vundabar.test/api/v1/watch/stream/hls/s1/seg_00001.m4s"
        );
    }

    #[test]
    fn hls_clock_rebases_non_zero_tfdt_cleanly() {
        assert_eq!(absolute_hls_position_ms(60_000, 83, 5_083, 120_000), 65_000);
        assert_eq!(absolute_hls_position_ms(60_000, 83, 40, 120_000), 60_000);
    }
}
