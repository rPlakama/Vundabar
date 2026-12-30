//! HTTP support: shared security headers and typed JSON/query extractors that
//! reject with the standard API error envelope instead of plain text.

pub mod extract;
pub mod headers;
pub mod pagination;
pub mod response;
