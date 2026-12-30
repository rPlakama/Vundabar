//! Authentication, RBAC/ACL, cookie sessions, CSRF and scoped API keys.

pub mod accounts;
pub mod acl;
pub mod api_keys;
pub mod extractors;
pub mod handlers;
pub mod password;
pub mod qr_auth;
pub mod secret;
pub mod session;
pub mod tokens;

pub use acl::{
    AuthContext, Credential, accessible_libraries, accessible_library_ids, get_library,
    library_dtos, require_library_access, require_space_library_access,
};
pub use extractors::{AdminUser, AuthUser, OptionalAuth};
pub use handlers::router;
