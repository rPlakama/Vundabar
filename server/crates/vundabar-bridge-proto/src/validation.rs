//! Pre-IPC and airlock input validation helpers.

use vundabar_types::MAX_SEARCH_LIMIT;

use crate::dto::ExternalError;
use crate::protocol::{ByteRange, ExternalRequest};

/// Generated API keys have shape `vnd_` + 43 url-safe base64 chars (47 total).
/// Accept a tight length band so malformed headers never cross IPC.
pub const MIN_BEARER_TOKEN_LEN: usize = 32;
pub const MAX_BEARER_TOKEN_LEN: usize = 128;

/// Maximum cursor length accepted on list endpoints.
pub const MAX_CURSOR_LEN: usize = 256;

/// Maximum relative resource path length for EPUB/book assets.
pub const MAX_RESOURCE_PATH_LEN: usize = 256;

/// Maximum search query length.
pub const MAX_SEARCH_QUERY_LEN: usize = 256;

/// Maximum backup file name length.
pub const MAX_BACKUP_FILE_NAME_LEN: usize = 128;

/// Strict backup file-name policy: non-empty, <= 128 chars, ends with `.db`,
/// no leading dot, and only ASCII alphanumerics plus `.`, `_`, `-`.
pub fn validate_backup_file_name(name: &str) -> Result<(), ExternalError> {
    if name.is_empty()
        || name.len() > MAX_BACKUP_FILE_NAME_LEN
        || name.starts_with('.')
        || !name.ends_with(".db")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(ExternalError::bad_request("invalid backup file name"));
    }
    Ok(())
}

/// Validate a Bearer token format locally before sending any IPC frame.
#[must_use]
pub fn is_valid_bearer_token_format(token: &str) -> bool {
    if !token.starts_with("vnd_") {
        return false;
    }
    if token.len() < MIN_BEARER_TOKEN_LEN || token.len() > MAX_BEARER_TOKEN_LEN {
        return false;
    }
    token[4..]
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Ensure a numeric entity ID is strictly positive.
pub fn validate_positive_id(id: i64, field: &str) -> Result<i64, ExternalError> {
    if id <= 0 {
        return Err(ExternalError::bad_request(format!(
            "{field} must be a positive integer"
        )));
    }
    Ok(id)
}

/// Validate pagination cursor length and ASCII safety.
pub fn validate_cursor(cursor: Option<&str>) -> Result<(), ExternalError> {
    let Some(c) = cursor else {
        return Ok(());
    };
    if c.len() > MAX_CURSOR_LEN {
        return Err(ExternalError::bad_request("cursor exceeds maximum length"));
    }
    if !c.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(ExternalError::bad_request(
            "cursor contains invalid characters",
        ));
    }
    Ok(())
}

/// Validate artwork kind (`poster`, `backdrop`, `thumb`, etc.).
pub fn validate_artwork_kind(kind: &str) -> Result<(), ExternalError> {
    if kind.is_empty() || kind.len() > 32 {
        return Err(ExternalError::bad_request("invalid artwork kind"));
    }
    if !kind
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ExternalError::bad_request("invalid artwork kind"));
    }
    Ok(())
}

/// Strictly validate an embedded reader resource path (`no ..`, no leading `/`).
pub fn validate_resource_path(path: &str) -> Result<(), ExternalError> {
    if path.is_empty() || path.len() > MAX_RESOURCE_PATH_LEN {
        return Err(ExternalError::bad_request("invalid resource path"));
    }
    if path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return Err(ExternalError::bad_request("invalid resource path"));
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return Err(ExternalError::bad_request("encoded traversal rejected"));
    }
    for segment in path.split('/') {
        if segment == ".." || segment == "." || segment.is_empty() {
            return Err(ExternalError::bad_request("invalid resource path segment"));
        }
    }
    Ok(())
}

/// Parse a strict boolean environment/config string (`1|true|yes|on` / `0|false|no|off`).
pub fn parse_env_bool(value: &str, key: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(format!("invalid boolean for {key}: {value}")),
    }
}

/// Parse an optional `u32` environment override falling back to YAML or default.
pub fn parse_env_u32(
    env_val: Option<String>,
    yaml_val: Option<u32>,
    default: u32,
    field: &str,
) -> Result<u32, String> {
    match env_val {
        Some(v) => v
            .parse::<u32>()
            .map_err(|_| format!("invalid {field}: {v}")),
        None => Ok(yaml_val.unwrap_or(default)),
    }
}

/// Resolved HTTP byte-range bounds against a known total file size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedByteRange {
    pub status: u16,
    pub start: u64,
    pub length: u64,
    pub content_range: Option<String>,
}

fn unsatisfiable_range(total: u64, msg: &'static str) -> ExternalError {
    let mut err = ExternalError::new(416, "range_not_satisfiable", msg);
    err.content_range = Some(format!("bytes */{total}"));
    err
}

/// Resolve an optional [`ByteRange`] against a known `total` byte length.
/// Returns a `416` [`ExternalError`] carrying `content_range: bytes */{total}`
/// when unsatisfiable.
pub fn resolve_byte_range(
    range: Option<ByteRange>,
    total: u64,
) -> Result<ResolvedByteRange, ExternalError> {
    let Some(r) = range else {
        return Ok(ResolvedByteRange {
            status: 200,
            start: 0,
            length: total,
            content_range: None,
        });
    };
    if total == 0 || r.start >= total {
        return Err(unsatisfiable_range(total, "requested range unavailable"));
    }
    let end = r.end.map_or(total - 1, |e| e.min(total - 1));
    if end < r.start {
        return Err(unsatisfiable_range(total, "invalid range"));
    }
    Ok(ResolvedByteRange {
        status: 206,
        start: r.start,
        length: end - r.start + 1,
        content_range: Some(format!("bytes {}-{end}/{total}", r.start)),
    })
}

/// Single HTTP byte-range specification supporting both `start-[end]` and suffix `-len`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexibleByteRange {
    From { start: u64, end: Option<u64> },
    Suffix { len: u64 },
}

/// Parsing strictness policy for single HTTP `Range: bytes=...` headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRangeParseMode {
    /// Edge/IPC strict mode: exact lowercase `bytes=`, no inner whitespace,
    /// no suffix ranges, descriptive `400` errors.
    Strict,
    /// Direct-streaming flexible mode: case-insensitive `bytes=`, trims inner
    /// whitespace, accepts suffix `-len` ranges.
    Flexible,
}

/// Parse a single HTTP `Range: bytes=...` header under the requested policy.
pub fn parse_single_byte_range_with_mode(
    header: &str,
    mode: ByteRangeParseMode,
) -> Result<FlexibleByteRange, ExternalError> {
    let trimmed = header.trim();
    if trimmed.contains(',') {
        return Err(ExternalError::bad_request(
            "multi-range requests not supported",
        ));
    }
    let (unit, spec) = trimmed
        .split_once('=')
        .ok_or_else(|| ExternalError::bad_request("unsupported range unit"))?;
    let valid_unit = match mode {
        ByteRangeParseMode::Strict => unit == "bytes",
        ByteRangeParseMode::Flexible => unit.trim().eq_ignore_ascii_case("bytes"),
    };
    if !valid_unit {
        return Err(ExternalError::bad_request("unsupported range unit"));
    }
    let spec = match mode {
        ByteRangeParseMode::Strict => spec,
        ByteRangeParseMode::Flexible => spec.trim(),
    };
    if spec.is_empty() {
        return Err(ExternalError::bad_request("malformed byte range"));
    }
    let (first, last) = spec
        .split_once('-')
        .ok_or_else(|| ExternalError::bad_request("malformed byte range"))?;
    let (first, last) = match mode {
        ByteRangeParseMode::Strict => (first, last),
        ByteRangeParseMode::Flexible => (first.trim(), last.trim()),
    };
    if first.is_empty() {
        return match mode {
            ByteRangeParseMode::Strict => Err(ExternalError::bad_request(
                "suffix byte ranges not supported",
            )),
            ByteRangeParseMode::Flexible => {
                let len = last
                    .parse::<u64>()
                    .map_err(|_| ExternalError::bad_request("invalid range suffix"))?;
                if len == 0 {
                    return Err(ExternalError::bad_request("invalid range suffix"));
                }
                Ok(FlexibleByteRange::Suffix { len })
            }
        };
    }
    let start = first
        .parse::<u64>()
        .map_err(|_| ExternalError::bad_request("invalid range start"))?;
    let end = if last.is_empty() {
        None
    } else {
        let parsed = last
            .parse::<u64>()
            .map_err(|_| ExternalError::bad_request("invalid range end"))?;
        if parsed < start {
            return Err(ExternalError::bad_request("range end precedes start"));
        }
        Some(parsed)
    };
    Ok(FlexibleByteRange::From { start, end })
}

/// Parse a single HTTP `Range: bytes=...` header leniently: case-insensitive
/// `bytes=` unit, trimmed whitespace around tokens, `start-`, `start-end`, and
/// suffix `-len` forms. Returns `None` for multi-range or malformed headers.
#[must_use]
pub fn parse_single_byte_range_flexible(header: &str) -> Option<FlexibleByteRange> {
    parse_single_byte_range_with_mode(header, ByteRangeParseMode::Flexible).ok()
}

/// Parse and resolve a single flexible HTTP `Range` header against `total`,
/// reusing [`resolve_byte_range`] for core bounds checks and `416` envelopes.
pub fn resolve_flexible_byte_range(
    header: &str,
    total: u64,
) -> Result<ResolvedByteRange, ExternalError> {
    match parse_single_byte_range_flexible(header) {
        None => Err(unsatisfiable_range(total, "invalid range")),
        Some(FlexibleByteRange::From { start, end }) => {
            resolve_byte_range(Some(ByteRange { start, end }), total)
        }
        Some(FlexibleByteRange::Suffix { len }) => {
            if total == 0 || len == 0 {
                return Err(unsatisfiable_range(total, "requested range unavailable"));
            }
            let start = total.saturating_sub(len);
            resolve_byte_range(
                Some(ByteRange {
                    start,
                    end: Some(total - 1),
                }),
                total,
            )
        }
    }
}

/// Parse a single HTTP `Range: bytes=start-end` header.
/// Multi-range requests, suffix ranges, and inverted windows are rejected.
pub fn parse_single_byte_range(header: &str) -> Result<ByteRange, ExternalError> {
    match parse_single_byte_range_with_mode(header, ByteRangeParseMode::Strict)? {
        FlexibleByteRange::From { start, end } => Ok(ByteRange { start, end }),
        FlexibleByteRange::Suffix { .. } => Err(ExternalError::bad_request(
            "suffix byte ranges not supported",
        )),
    }
}

/// Validate an HLS session identifier shape (`[A-Za-z0-9_-]`, 1..=64 bytes).
pub fn validate_session_id(id: &str) -> Result<(), ExternalError> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(ExternalError::bad_request("invalid session_id"));
    }
    Ok(())
}

/// Strictly allow only VOD HLS playlist, init, and 5-digit segment filenames.
pub fn validate_hls_file(file: &str) -> Result<(), ExternalError> {
    if matches!(file, "master.m3u8" | "stream.m3u8" | "init.mp4") {
        return Ok(());
    }
    if let Some(rest) = file.strip_prefix("seg_")
        && let Some(digits) = rest.strip_suffix(".m4s")
        && digits.len() == 5
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Ok(());
    }
    Err(ExternalError::not_found("HLS resource not found"))
}

/// Validate structural invariants on any `ExternalRequest`.
pub fn validate_request(req: &ExternalRequest) -> Result<(), ExternalError> {
    match req {
        ExternalRequest::Health
        | ExternalRequest::AuthMe
        | ExternalRequest::WatchHome
        | ExternalRequest::WatchLibraries
        | ExternalRequest::WatchLikes
        | ExternalRequest::WatchHistory
        | ExternalRequest::WatchContinue
        | ExternalRequest::ReadHome
        | ExternalRequest::ReadLibraries
        | ExternalRequest::ReadLikes
        | ExternalRequest::ReadHistory
        | ExternalRequest::ReadContinue
        | ExternalRequest::ListCollections { .. } => Ok(()),
        ExternalRequest::Search { q, limit, .. } => {
            if q.len() > MAX_SEARCH_QUERY_LEN {
                return Err(ExternalError::bad_request("search query too long"));
            }
            if let Some(l) = limit
                && *l > MAX_SEARCH_LIMIT
            {
                return Err(ExternalError::bad_request(format!(
                    "search limit exceeds {MAX_SEARCH_LIMIT}"
                )));
            }
            Ok(())
        }
        ExternalRequest::GetCollection { id }
        | ExternalRequest::WatchItemDetail { id }
        | ExternalRequest::WatchSeriesDetail { id }
        | ExternalRequest::ReadWorkDetail { id }
        | ExternalRequest::ReadSeriesDetail { id }
        | ExternalRequest::WatchUpdateProgress { id, .. }
        | ExternalRequest::WatchSetPlayed { id, .. }
        | ExternalRequest::WatchSetFavorite { id, .. } => {
            let _ = validate_positive_id(*id, "id")?;
            Ok(())
        }
        ExternalRequest::WatchLibraryItems { library_id, query } => {
            let _ = validate_positive_id(*library_id, "library_id")?;
            validate_cursor(query.cursor.as_deref())
        }
        ExternalRequest::WatchLibraryFacets { library_id } => {
            let _ = validate_positive_id(*library_id, "library_id")?;
            Ok(())
        }
        ExternalRequest::WatchArtwork { id, kind, .. }
        | ExternalRequest::ReadArtwork { id, kind, .. } => {
            let _ = validate_positive_id(*id, "id")?;
            validate_artwork_kind(kind)
        }
        ExternalRequest::WatchPlaybackInfo { id, .. } => {
            let _ = validate_positive_id(*id, "id")?;
            Ok(())
        }
        ExternalRequest::WatchDirectStream {
            media_file_id,
            range,
            ..
        } => {
            let _ = validate_positive_id(*media_file_id, "media_file_id")?;
            if let Some(r) = range
                && let Some(end) = r.end
                && end < r.start
            {
                return Err(ExternalError::bad_request("range end precedes start"));
            }
            Ok(())
        }
        ExternalRequest::WatchSubtitle {
            media_file_id,
            stream_index,
            ..
        } => {
            let _ = validate_positive_id(*media_file_id, "media_file_id")?;
            if *stream_index < 0 {
                return Err(ExternalError::bad_request("stream_index must be >= 0"));
            }
            Ok(())
        }
        ExternalRequest::WatchFont {
            media_file_id,
            attachment_index,
        } => {
            let _ = validate_positive_id(*media_file_id, "media_file_id")?;
            if *attachment_index < 0 {
                return Err(ExternalError::bad_request("attachment_index must be >= 0"));
            }
            Ok(())
        }
        ExternalRequest::WatchHlsFile { session_id, file } => {
            validate_session_id(session_id)?;
            validate_hls_file(file)
        }
        ExternalRequest::WatchSessionHeartbeat { session_id }
        | ExternalRequest::WatchSessionDelete { session_id } => validate_session_id(session_id),
        ExternalRequest::ReadLibraryWorks { library_id, query } => {
            let _ = validate_positive_id(*library_id, "library_id")?;
            validate_cursor(query.cursor.as_deref())
        }
        ExternalRequest::ReadPageManifest { work_id }
        | ExternalRequest::ReadPage { work_id, .. }
        | ExternalRequest::ReadUpdateProgress { work_id, .. }
        | ExternalRequest::ReadSetFavorite { work_id, .. }
        | ExternalRequest::ReadCreateBookmark { work_id, .. } => {
            let _ = validate_positive_id(*work_id, "work_id")?;
            Ok(())
        }
        ExternalRequest::ReadChapter { work_id, lang, .. } => {
            let _ = validate_positive_id(*work_id, "work_id")?;
            if let Some(l) = lang
                && (l.len() > 16
                    || !l
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
            {
                return Err(ExternalError::bad_request("invalid language tag"));
            }
            Ok(())
        }
        ExternalRequest::ReadResource { work_id, path } => {
            let _ = validate_positive_id(*work_id, "work_id")?;
            validate_resource_path(path)
        }
        ExternalRequest::ReadDeleteBookmark {
            work_id,
            bookmark_id,
        } => {
            let _ = validate_positive_id(*work_id, "work_id")?;
            let _ = validate_positive_id(*bookmark_id, "bookmark_id")?;
            Ok(())
        }
        ExternalRequest::CollectionAddItem {
            collection_id,
            entry_id,
            ..
        }
        | ExternalRequest::CollectionRemoveItem {
            collection_id,
            entry_id,
            ..
        } => {
            let _ = validate_positive_id(*collection_id, "collection_id")?;
            let _ = validate_positive_id(*entry_id, "entry_id")?;
            Ok(())
        }
        ExternalRequest::AdminOverview
        | ExternalRequest::AdminListLibraries
        | ExternalRequest::AdminCreateLibrary { .. }
        | ExternalRequest::AdminValidateLibraryPath { .. }
        | ExternalRequest::AdminScanAll { .. }
        | ExternalRequest::AdminCancelScan { .. }
        | ExternalRequest::AdminListScans
        | ExternalRequest::AdminListUsers
        | ExternalRequest::AdminCreateUser { .. }
        | ExternalRequest::AdminAccessMatrix
        | ExternalRequest::AdminListSessions
        | ExternalRequest::AdminListApiKeys
        | ExternalRequest::AdminDeleteExternalApiKeys
        | ExternalRequest::AdminGetSettings
        | ExternalRequest::AdminPutSettings { .. }
        | ExternalRequest::AdminListTasks
        | ExternalRequest::AdminListTaskRuns { .. }
        | ExternalRequest::AdminPruneActivity { .. }
        | ExternalRequest::AdminListBackups
        | ExternalRequest::AdminExportBackup => Ok(()),
        ExternalRequest::AdminUpdateLibrary { id, .. }
        | ExternalRequest::AdminDeleteLibrary { id }
        | ExternalRequest::AdminPatchLibraryOptions { id, .. }
        | ExternalRequest::AdminScanLibrary { id }
        | ExternalRequest::AdminUpdateUser { id, .. }
        | ExternalRequest::AdminDeleteUser { id }
        | ExternalRequest::AdminDeleteSession { id }
        | ExternalRequest::AdminDeleteApiKey { id }
        | ExternalRequest::AdminPatchTask { id, .. }
        | ExternalRequest::AdminRunTask { id }
        | ExternalRequest::AdminCancelTask { id } => {
            let _ = validate_positive_id(*id, "id")?;
            Ok(())
        }
        ExternalRequest::AdminListActivity { cursor, .. } => validate_cursor(cursor.as_deref()),
        ExternalRequest::AdminDownloadBackup { file_name } => validate_backup_file_name(file_name),
        ExternalRequest::AdminRestoreBackup { req } => validate_backup_file_name(&req.file_name),
        ExternalRequest::Subsonic { endpoint, params } => {
            if !crate::subsonic_xml::is_subsonic_json_endpoint(endpoint) {
                return Err(ExternalError::not_found("unknown subsonic endpoint"));
            }
            if params.len() > 32 {
                return Err(ExternalError::bad_request("too many subsonic parameters"));
            }
            for (k, v) in params {
                if k.len() > 64 || v.len() > 512 {
                    return Err(ExternalError::bad_request("subsonic parameter too long"));
                }
            }
            Ok(())
        }
        ExternalRequest::SubsonicStream {
            endpoint,
            id,
            range,
            format,
            ..
        } => {
            if !crate::subsonic_xml::is_subsonic_stream_endpoint(endpoint) {
                return Err(ExternalError::not_found("unknown subsonic stream endpoint"));
            }
            if id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(ExternalError::bad_request("invalid subsonic id"));
            }
            if let Some(r) = range
                && let Some(end) = r.end
                && end < r.start
            {
                return Err(ExternalError::bad_request("range end precedes start"));
            }
            if let Some(fmt) = format
                && (fmt.len() > 16 || !fmt.bytes().all(|b| b.is_ascii_alphanumeric()))
            {
                return Err(ExternalError::bad_request("invalid subsonic format"));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_token_format_guard() {
        let ok = format!("vnd_{}", "aB0_-".repeat(8));
        assert!(is_valid_bearer_token_format(&ok));
        assert!(!is_valid_bearer_token_format("vnd_short"));
        assert!(!is_valid_bearer_token_format(&format!(
            "bad_{}",
            "a".repeat(43)
        )));
        assert!(!is_valid_bearer_token_format(&format!(
            "vnd_{}!",
            "a".repeat(42)
        )));
    }

    #[test]
    fn resource_path_rejects_traversal() {
        assert!(validate_resource_path("images/cover.png").is_ok());
        assert!(validate_resource_path("../secret").is_err());
        assert!(validate_resource_path("a/../b").is_err());
        assert!(validate_resource_path("/etc/passwd").is_err());
        assert!(validate_resource_path("a%2e%2e/b").is_err());
        assert!(validate_resource_path("a\\b").is_err());
    }

    #[test]
    fn byte_range_parsing() {
        assert_eq!(
            parse_single_byte_range("bytes=0-1023").ok(),
            Some(ByteRange {
                start: 0,
                end: Some(1023)
            })
        );
        assert_eq!(
            parse_single_byte_range("bytes=500-").ok(),
            Some(ByteRange {
                start: 500,
                end: None
            })
        );
        assert!(parse_single_byte_range("bytes=0-1, 2-3").is_err());
        assert!(parse_single_byte_range("bytes=100-50").is_err());
        assert!(parse_single_byte_range("items=0-10").is_err());
        assert!(parse_single_byte_range("bytes=-500").is_err());
    }

    #[test]
    fn flexible_byte_range_parsing_and_resolution() {
        assert_eq!(
            parse_single_byte_range_flexible(" BYTES = 0 - 0 "),
            Some(FlexibleByteRange::From {
                start: 0,
                end: Some(0)
            })
        );
        assert_eq!(
            parse_single_byte_range_flexible("bytes=-100"),
            Some(FlexibleByteRange::Suffix { len: 100 })
        );
        assert_eq!(
            resolve_flexible_byte_range("bytes=-100", 1000).ok(),
            Some(ResolvedByteRange {
                status: 206,
                start: 900,
                length: 100,
                content_range: Some("bytes 900-999/1000".to_owned()),
            })
        );
        assert_eq!(
            resolve_flexible_byte_range("bytes=-5000", 1000).ok(),
            Some(ResolvedByteRange {
                status: 206,
                start: 0,
                length: 1000,
                content_range: Some("bytes 0-999/1000".to_owned()),
            })
        );
        for bad in [
            "bytes=1000-",
            "bytes=500-100",
            "bytes=abc",
            "bytes=0-1,2-3",
            "items=0-1",
            "bytes=-0",
        ] {
            let err = resolve_flexible_byte_range(bad, 1000);
            assert!(err.is_err(), "{bad}");
            assert_eq!(err.err().map(|e| e.status), Some(416), "{bad}");
        }
        assert!(resolve_flexible_byte_range("bytes=0-", 0).is_err());
        assert!(resolve_flexible_byte_range("bytes=-10", 0).is_err());
    }

    #[test]
    fn hls_validation_rejects_non_segment_files() {
        assert!(validate_session_id("abcDEF_012-xyz").is_ok());
        assert!(validate_session_id("").is_err());
        assert!(validate_session_id("../x").is_err());
        assert!(validate_session_id(&"a".repeat(65)).is_err());

        for ok in ["master.m3u8", "stream.m3u8", "init.mp4", "seg_00000.m4s"] {
            assert!(validate_hls_file(ok).is_ok(), "{ok}");
        }
        for bad in [
            "ffmpeg.log",
            "ffmpeg.m3u8",
            "seg_0000.m4s",
            "seg_00000.m4s.tmp",
            "../init.mp4",
            "dir/seg_00000.m4s",
        ] {
            assert!(validate_hls_file(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn backup_file_name_validation_and_search_limit() {
        assert!(validate_backup_file_name("library-20261230-120000.db").is_ok());
        assert!(validate_backup_file_name("a_1-2.db").is_ok());
        let too_long = format!("{}.db", "a".repeat(MAX_BACKUP_FILE_NAME_LEN));
        for bad in [
            "",
            ".hidden.db",
            "..db",
            "../library.db",
            "sub/library.db",
            "sub\\library.db",
            "library.txt",
            "library.db.bak",
            "lib rary.db",
            "lib%2e.db",
            too_long.as_str(),
        ] {
            assert!(validate_backup_file_name(bad).is_err(), "{bad}");
            assert!(
                validate_request(&ExternalRequest::AdminDownloadBackup {
                    file_name: bad.to_owned(),
                })
                .is_err(),
                "download {bad}"
            );
            assert!(
                validate_request(&ExternalRequest::AdminRestoreBackup {
                    req: vundabar_types::BackupRestoreRequest {
                        file_name: bad.to_owned(),
                        confirm: false,
                    },
                })
                .is_err(),
                "restore {bad}"
            );
        }
        assert!(
            validate_request(&ExternalRequest::Search {
                space: vundabar_types::MediaSpace::Watch,
                q: "test".to_owned(),
                limit: Some(MAX_SEARCH_LIMIT),
            })
            .is_ok()
        );
        assert!(
            validate_request(&ExternalRequest::Search {
                space: vundabar_types::MediaSpace::Watch,
                q: "test".to_owned(),
                limit: Some(MAX_SEARCH_LIMIT + 1),
            })
            .is_err()
        );
    }

    #[test]
    fn byte_range_mode_distinguishes_strict_and_flexible() {
        assert!(
            parse_single_byte_range_with_mode("BYTES=0-5", ByteRangeParseMode::Strict).is_err()
        );
        assert_eq!(
            parse_single_byte_range_with_mode("BYTES=0-5", ByteRangeParseMode::Flexible).ok(),
            Some(FlexibleByteRange::From {
                start: 0,
                end: Some(5)
            })
        );
        assert!(
            parse_single_byte_range_with_mode("bytes=-10", ByteRangeParseMode::Strict).is_err()
        );
        assert_eq!(
            parse_single_byte_range_with_mode("bytes=-10", ByteRangeParseMode::Flexible).ok(),
            Some(FlexibleByteRange::Suffix { len: 10 })
        );
    }
}
