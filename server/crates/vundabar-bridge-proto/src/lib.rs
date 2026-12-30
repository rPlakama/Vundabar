//! Shared IPC protocol, length-prefixed framing, safe `SO_PEERCRED` helpers,
//! sanitized DTOs, and request validators for Vundabar's 3-tier external bridge:
//! `vundabar-external` <-> `vundabar-internal` <-> `vundabar-server`.
//!
//! This crate intentionally forbids `unsafe` code and links zero C libraries.

#![forbid(unsafe_code)]

pub mod dto;
pub mod framing;
pub mod peercred;
pub mod protocol;
pub mod ratelimit;
pub mod validation;

pub use dto::{
    ExternalError, ExternalJsonResponse, InternalAuthCheckRequest, InternalAuthCheckResponse,
    InternalRpcRequest, InternalRpcResponse, PublicLibraryDto, RpcResponse, StreamHeader,
    VerifiedCaller, hex_encode_32, strip_library_root_path,
};
pub use framing::{
    FrameError, MAX_CONTROL_FRAME_BYTES, MAX_STREAM_CHUNK_BYTES, read_control_frame,
    read_stream_chunk, read_stream_chunk_into, write_control_frame, write_stream_chunk,
    write_stream_eof,
};
pub use peercred::{bind_group_socket, serve_unix_listener, verify_peer_uid};
pub use protocol::{ByteRange, ExternalEnvelope, ExternalRequest};
pub use ratelimit::KeyedRateLimiter;
pub use validation::{
    FlexibleByteRange, is_valid_bearer_token_format, parse_env_bool, parse_env_u32,
    parse_single_byte_range, parse_single_byte_range_flexible, resolve_byte_range,
    resolve_flexible_byte_range, validate_artwork_kind, validate_cursor, validate_positive_id,
    validate_request, validate_resource_path,
};
