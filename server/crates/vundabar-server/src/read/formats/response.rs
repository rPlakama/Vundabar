//! Re-exports shared binary response and ETag helpers from [`crate::http::response`].

pub use crate::http::response::{
    ARTWORK_CACHE, ARTWORK_VERSIONED_CACHE, IMMUTABLE_CACHE, binary_response, etag_for,
    etag_from_hash, etag_matches,
};
