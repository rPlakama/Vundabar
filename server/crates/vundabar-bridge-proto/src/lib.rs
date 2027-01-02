//! Shared IPC protocol, Musika-standard 8-byte LE framing, safe `SO_PEERCRED`
//! helpers, sanitized DTOs, and request validators for Vundabar's 3-tier
//! external bridge: `vundabar-external` <-> `vundabar-internal` <-> `vundabar-server`.
//!
//! This crate intentionally forbids `unsafe` code and links zero C libraries.

#![forbid(unsafe_code)]

pub mod dto;
pub mod framing;
pub mod peercred;
pub mod protocol;
pub mod ratelimit;
#[cfg(feature = "runtime")]
pub mod runtime;
pub mod subsonic_xml;
pub mod validation;

pub use dto::{
    ExternalError, ExternalJsonResponse, InternalAuthCheckRequest, InternalAuthCheckResponse,
    InternalRpcRequest, InternalRpcResponse, PublicLibraryDto, RpcResponse, StreamHeader,
    VerifiedCaller, hex_encode_32, strip_library_root_path,
};
pub use framing::{
    CONTROL_FRAME_TIMEOUT, FRAME_HEADER_BYTES, FrameError, FrameHeader, FrameKind,
    IPC_PROTOCOL_VERSION, MAX_CONTROL_FRAME_BYTES, MAX_STREAM_CHUNK_BYTES, STREAM_CHUNK_TIMEOUT,
    read_control_frame, read_control_frame_opt, read_control_frame_timeout, read_frame_header,
    read_stream_chunk, read_stream_chunk_into, read_stream_chunk_into_timeout, write_control_frame,
    write_control_frame_timeout, write_protocol_error, write_stream_chunk,
    write_stream_chunk_timeout, write_stream_eof, write_stream_eof_timeout,
};
pub use peercred::{
    SocketLock, bind_group_socket, bind_group_socket_locked, serve_unix_listener, verify_peer_uid,
};
pub use protocol::{ByteRange, ExternalEnvelope, ExternalRequest};
pub use ratelimit::KeyedRateLimiter;
pub use subsonic_xml::{
    SUBSONIC_JSON_ENDPOINTS, SUBSONIC_STREAM_ENDPOINTS,
    envelope_to_xml as subsonic_envelope_to_xml, hex_decode_utf8, is_subsonic_json_endpoint,
    is_subsonic_stream_endpoint, is_subsonic_write_endpoint, looks_like_md5_token,
    normalize_subsonic_endpoint, parse_subsonic_urlencoded, subsonic_required_scope,
};
pub use validation::{
    ByteRangeParseMode, FlexibleByteRange, MAX_BACKUP_FILE_NAME_LEN, is_valid_bearer_token_format,
    parse_env_bool, parse_env_u32, parse_single_byte_range, parse_single_byte_range_flexible,
    parse_single_byte_range_with_mode, resolve_byte_range, resolve_flexible_byte_range,
    validate_artwork_kind, validate_backup_file_name, validate_cursor, validate_positive_id,
    validate_request, validate_resource_path,
};
