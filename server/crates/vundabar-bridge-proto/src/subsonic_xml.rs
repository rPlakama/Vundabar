//! Minimal Subsonic / OpenSubsonic XML serializer and closed endpoint policy
//! shared across `vundabar-server` and `vundabar-external`.
//!
//! Converts the standard JSON envelope (`{ "subsonic-response": { ... } }`)
//! into `<subsonic-response xmlns="http://subsonic.org/restapi" ...>` with
//! zero extra dependencies.

use serde_json::{Map, Value};
use vundabar_types::ApiKeyScope;

/// Closed allowlist of JSON/XML Subsonic endpoints routed over the bridge.
pub const SUBSONIC_JSON_ENDPOINTS: &[&str] = &[
    "ping",
    "getOpenSubsonicExtensions",
    "getLicense",
    "getUser",
    "getMusicFolders",
    "getArtists",
    "getIndexes",
    "getGenres",
    "getAlbumList",
    "getAlbumList2",
    "getAlbum",
    "getArtist",
    "getStarred",
    "getStarred2",
    "getPlaylists",
    "getPlaylist",
    "getSongsByGenre",
    "getRandomSongs",
    "search3",
    "scrobble",
    "star",
    "unstar",
    "getLyricsBySongId",
];

/// Closed allowlist of streaming/binary Subsonic endpoints routed over the bridge.
pub const SUBSONIC_STREAM_ENDPOINTS: &[&str] = &["stream", "download", "getCoverArt"];

#[must_use]
pub fn is_subsonic_json_endpoint(name: &str) -> bool {
    SUBSONIC_JSON_ENDPOINTS.contains(&name)
}

#[must_use]
pub fn is_subsonic_stream_endpoint(name: &str) -> bool {
    SUBSONIC_STREAM_ENDPOINTS.contains(&name)
}

#[must_use]
pub fn is_subsonic_write_endpoint(name: &str) -> bool {
    matches!(name, "scrobble" | "star" | "unstar")
}

#[must_use]
pub fn subsonic_required_scope(name: &str) -> Option<ApiKeyScope> {
    match name {
        "getOpenSubsonicExtensions" | "ping" | "getLicense" | "getUser" => None,
        "scrobble" | "star" | "unstar" => Some(ApiKeyScope::WriteProgress),
        _ => Some(ApiKeyScope::ReadListen),
    }
}

/// Strip a trailing `.view` suffix from a Subsonic endpoint path segment.
#[must_use]
pub fn normalize_subsonic_endpoint(raw: &str) -> &str {
    raw.strip_suffix(".view").unwrap_or(raw)
}

/// True when `value` looks like a 32-char MD5 hex token (unsupported auth mode).
#[must_use]
pub fn looks_like_md5_token(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Decode an even-length hex string as UTF-8 (used for Subsonic `p=enc:<hex>`).
#[must_use]
pub fn hex_decode_utf8(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let digit = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    for pair in bytes.as_chunks::<2>().0 {
        let high = digit(pair[0])?;
        let low = digit(pair[1])?;
        out.push((high << 4) | low);
    }
    String::from_utf8(out).ok()
}

/// Percent-decode an `application/x-www-form-urlencoded` component (`+` -> space).
#[must_use]
pub fn percent_decode_form(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse an `application/x-www-form-urlencoded` payload into key/value pairs,
/// joining repeated `id` / `albumId` / `artistId` parameters with commas.
pub fn parse_subsonic_urlencoded(input: &str, mut on_pair: impl FnMut(String, String)) {
    for pair in input.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode_form(k_raw);
        if key.is_empty() {
            continue;
        }
        on_pair(key, percent_decode_form(v_raw));
    }
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { "true" } else { "false" }.to_owned()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        Value::Array(_) | Value::Object(_) => None,
    }
}

fn write_element(out: &mut String, tag: &str, value: &Value, is_root: bool) {
    match value {
        Value::Object(map) => write_object(out, tag, map, is_root),
        Value::Array(items) => {
            for item in items {
                write_element(out, tag, item, false);
            }
        }
        scalar => {
            if let Some(text) = scalar_text(scalar) {
                out.push('<');
                out.push_str(tag);
                out.push('>');
                out.push_str(&escape_xml(&text));
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
    }
}

fn write_object(out: &mut String, tag: &str, map: &Map<String, Value>, is_root: bool) {
    // Subsonic `genre` and OpenSubsonic `line` elements store `value` as text body.
    let text_body = if matches!(tag, "genre" | "line") {
        map.get("value").and_then(Value::as_str)
    } else {
        None
    };

    out.push('<');
    out.push_str(tag);
    if is_root {
        out.push_str(" xmlns=\"http://subsonic.org/restapi\"");
    }

    let mut children: Vec<(&str, &Value)> = Vec::new();
    for (key, val) in map {
        if matches!(tag, "genre" | "line") && key == "value" {
            continue;
        }
        match val {
            Value::Null => {}
            Value::Object(_) => children.push((key, val)),
            Value::Array(items) => {
                for item in items {
                    children.push((key, item));
                }
            }
            scalar => {
                if let Some(text) = scalar_text(scalar) {
                    out.push(' ');
                    out.push_str(key);
                    out.push_str("=\"");
                    out.push_str(&escape_xml(&text));
                    out.push('"');
                }
            }
        }
    }

    if children.is_empty() && text_body.is_none() {
        out.push_str("/>");
        return;
    }

    out.push('>');
    if let Some(text) = text_body {
        out.push_str(&escape_xml(text));
    }
    for (child_tag, child_val) in children {
        write_element(out, child_tag, child_val, false);
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

/// Serialize a Subsonic JSON envelope (`{ "subsonic-response": { ... } }`) as XML.
#[must_use]
pub fn envelope_to_xml(envelope: &Value) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    if let Some(inner) = envelope.get("subsonic-response").and_then(Value::as_object) {
        write_object(&mut out, "subsonic-response", inner, true);
    } else {
        out.push_str(
            "<subsonic-response xmlns=\"http://subsonic.org/restapi\" status=\"failed\" version=\"1.16.1\" openSubsonic=\"true\"><error code=\"0\" message=\"serialization failure\"/></subsonic-response>",
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_root_attributes_genres_and_escaping() {
        let env = json!({
            "subsonic-response": {
                "status": "ok",
                "version": "1.16.1",
                "openSubsonic": true,
                "genres": {
                    "genre": [
                        { "value": "Rock & Roll", "songCount": 3, "albumCount": 1 }
                    ]
                }
            }
        });
        let xml = envelope_to_xml(&env);
        assert!(xml.contains("xmlns=\"http://subsonic.org/restapi\""));
        assert!(xml.contains("status=\"ok\""));
        assert!(xml.contains("openSubsonic=\"true\""));
        assert!(xml.contains("<genre albumCount=\"1\" songCount=\"3\">Rock &amp; Roll</genre>"));
    }

    #[test]
    fn allowlist_and_hex_helpers() {
        assert!(is_subsonic_json_endpoint("getOpenSubsonicExtensions"));
        assert!(is_subsonic_json_endpoint("getArtists"));
        assert!(is_subsonic_stream_endpoint("stream"));
        assert!(!is_subsonic_json_endpoint("../etc/passwd"));
        assert_eq!(normalize_subsonic_endpoint("getArtists.view"), "getArtists");
        assert_eq!(hex_decode_utf8("766e645f31").as_deref(), Some("vnd_1"));
        assert!(looks_like_md5_token("0123456789abcdef0123456789abcdef"));
    }
}
