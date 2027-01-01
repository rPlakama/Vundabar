//! RBAC/ACL primitives shared by every catalog, search, stream, reader and
//! admin route.
//!
//! * Authentication produces an [`AuthContext`] carrying the account, the
//!   credential kind (cookie session vs. Bearer API key) and the effective
//!   scopes.
//! * `require_admin` gates `/api/v1/admin/*`.
//! * `require_library_access` + `accessible_library_ids` gate every Watch/Read
//!   catalog item, stream, page, artwork and search result. Admins bypass ACLs;
//!   members only see libraries granted in `account_library_access`.

use serde_json::Value;
use sqlx::Row;
use vundabar_types::{AccountDto, AccountRole, ApiKeyScope, LibraryDto, LibraryKind, MediaSpace};

use crate::auth::api_keys::ResolvedApiKey;
use crate::auth::session::ResolvedSession;
use crate::auth::tokens::{CSRF_HEADER, SESSION_COOKIE, cookie_value, csrf_matches};
use crate::db::Db;
use crate::error::{AppError, AppResult};

/// How the current request authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    Session { session_id: i64, csrf_token: String },
    ApiKey { key_id: i64 },
}

/// Effective identity for one request.
#[derive(Debug, Clone)]
pub struct AuthContext {
    pub account: AccountDto,
    pub credential: Credential,
    pub scopes: Vec<ApiKeyScope>,
}

impl AuthContext {
    /// Build the context for a cookie session. Admin sessions carry every
    /// scope; member sessions carry the user scopes.
    #[must_use]
    pub fn from_session(session: ResolvedSession) -> Self {
        let scopes = match session.account.role {
            AccountRole::Admin => ApiKeyScope::all().to_vec(),
            AccountRole::Member => vec![
                ApiKeyScope::ReadWatch,
                ApiKeyScope::ReadRead,
                ApiKeyScope::ReadListen,
                ApiKeyScope::WriteProgress,
            ],
        };
        Self {
            account: session.account,
            credential: Credential::Session {
                session_id: session.session_id,
                csrf_token: session.csrf_token,
            },
            scopes,
        }
    }

    /// Build the context for a Bearer API key. API keys only carry the scopes
    /// explicitly granted to them (even for admin accounts).
    #[must_use]
    pub fn from_api_key(key: ResolvedApiKey) -> Self {
        Self {
            account: key.account,
            credential: Credential::ApiKey { key_id: key.key_id },
            scopes: key.scopes,
        }
    }

    /// Session id when authenticated with a cookie session.
    #[must_use]
    pub fn session_id(&self) -> Option<i64> {
        match &self.credential {
            Credential::Session { session_id, .. } => Some(*session_id),
            Credential::ApiKey { .. } => None,
        }
    }

    /// API key id when authenticated with a Bearer key.
    #[must_use]
    pub fn api_key_id(&self) -> Option<i64> {
        match &self.credential {
            Credential::ApiKey { key_id } => Some(*key_id),
            Credential::Session { .. } => None,
        }
    }

    /// Session CSRF token (None for Bearer credentials).
    #[must_use]
    pub fn csrf_token(&self) -> Option<&str> {
        match &self.credential {
            Credential::Session { csrf_token, .. } => Some(csrf_token),
            Credential::ApiKey { .. } => None,
        }
    }

    /// Whether the credential carries the given scope.
    #[must_use]
    pub fn has_scope(&self, scope: ApiKeyScope) -> bool {
        self.scopes.contains(&scope)
    }

    /// Whether the caller is an admin with the `admin` scope.
    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.account.role == AccountRole::Admin && self.has_scope(ApiKeyScope::Admin)
    }

    /// Whether the caller's account bypasses per-library ACL grants (admin
    /// accounts keep library visibility even on non-`admin`-scoped API keys).
    #[must_use]
    pub fn bypasses_library_acl(&self) -> bool {
        self.account.role == AccountRole::Admin
    }

    /// Require a scope for this request.
    pub fn require_scope(&self, scope: ApiKeyScope) -> AppResult<()> {
        if self.has_scope(scope) {
            return Ok(());
        }
        Err(
            AppError::forbidden(format!("missing required scope '{}'", scope.as_str()))
                .with_details(serde_json::json!({ "required_scope": scope.as_str() })),
        )
    }

    /// Require an admin account + `admin` scope.
    pub fn require_admin(&self) -> AppResult<()> {
        if self.account.role != AccountRole::Admin {
            return Err(AppError::forbidden("admin role required"));
        }
        if !self.has_scope(ApiKeyScope::Admin) {
            return Err(
                AppError::forbidden("API key does not carry the 'admin' scope")
                    .with_details(serde_json::json!({ "required_scope": "admin" })),
            );
        }
        Ok(())
    }

    /// Enforce CSRF on cookie-authenticated mutations. Bearer API keys are not
    /// vulnerable to browser CSRF and are exempt.
    pub fn require_csrf(&self, headers: &axum::http::HeaderMap) -> AppResult<()> {
        match &self.credential {
            Credential::ApiKey { .. } => Ok(()),
            Credential::Session { csrf_token, .. } => {
                if csrf_matches(headers, csrf_token) {
                    Ok(())
                } else {
                    Err(AppError::new(
                        vundabar_types::ErrorCode::InvalidCsrf,
                        "missing or invalid CSRF token",
                    )
                    .with_details(serde_json::json!({ "header": CSRF_HEADER })))
                }
            }
        }
    }

    /// Scope names for `/auth/me`: `["*"]` for an admin session, otherwise the
    /// explicit scope list.
    #[must_use]
    pub fn scope_names(&self) -> Vec<String> {
        if matches!(self.credential, Credential::Session { .. })
            && self.account.role == AccountRole::Admin
        {
            return vec!["*".to_owned()];
        }
        self.scopes.iter().map(|s| s.as_str().to_owned()).collect()
    }

    /// Platform-independent description (never includes tokens).
    #[must_use]
    pub fn describe(&self) -> String {
        match &self.credential {
            Credential::Session { session_id, .. } => {
                format!("{} (session #{session_id})", self.account.username)
            }
            Credential::ApiKey { key_id } => {
                format!("{} (api key #{key_id})", self.account.username)
            }
        }
    }
}

/// Extract a session token from a `Cookie` header (unauthenticated helper).
#[must_use]
pub fn session_token_from_headers(headers: &axum::http::HeaderMap) -> Option<String> {
    cookie_value(headers, SESSION_COOKIE).map(str::to_owned)
}

/// Shared access rule: whether `auth` may read `library_id`.
#[must_use]
pub fn is_library_allowed(auth: &AuthContext, library_id: i64, granted: &[i64]) -> bool {
    auth.bypasses_library_acl() || granted.contains(&library_id)
}

/// Fetch all library ids the account can access in a space (admin account => all).
pub async fn accessible_library_ids(
    db: &Db,
    auth: &AuthContext,
    space: MediaSpace,
) -> AppResult<Vec<i64>> {
    if auth.bypasses_library_acl() {
        let rows =
            sqlx::query("SELECT id FROM libraries WHERE space = ?1 ORDER BY name COLLATE NOCASE")
                .bind(space.as_str())
                .fetch_all(db.library_ro())
                .await?;
        return rows
            .iter()
            .map(|row| row.try_get::<i64, _>("id").map_err(AppError::from))
            .collect();
    }
    let rows = sqlx::query(
        "SELECT l.id FROM libraries l
         JOIN account_library_access a ON a.library_id = l.id
         WHERE a.account_id = ?1 AND l.space = ?2
         ORDER BY l.name COLLATE NOCASE",
    )
    .bind(auth.account.id)
    .bind(space.as_str())
    .fetch_all(db.library_ro())
    .await?;
    rows.iter()
        .map(|row| row.try_get::<i64, _>("id").map_err(AppError::from))
        .collect()
}

/// Raw library row.
#[derive(Debug, Clone)]
pub struct LibraryRow {
    pub id: i64,
    pub name: String,
    pub space: MediaSpace,
    pub kind: LibraryKind,
    pub root_path: String,
    pub options: Value,
    pub declarative: bool,
    pub created_at: i64,
}

impl LibraryRow {
    fn from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<Self> {
        let space_raw: String = row.try_get("space")?;
        let kind_raw: String = row.try_get("kind")?;
        let space = MediaSpace::parse(&space_raw)
            .ok_or_else(|| AppError::internal("corrupt library space"))?;
        let kind = LibraryKind::parse(&kind_raw)
            .ok_or_else(|| AppError::internal("corrupt library kind"))?;
        let options_raw: String = row.try_get("options_json")?;
        let options = serde_json::from_str(&options_raw).unwrap_or_else(|_| serde_json::json!({}));
        Ok(Self {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            space,
            kind,
            root_path: row.try_get("root_path")?,
            options,
            declarative: row.try_get::<i64, _>("declarative")? != 0,
            created_at: row.try_get("created_at")?,
        })
    }

    /// Convert to the public DTO.
    #[must_use]
    pub fn into_dto(self, entry_count: Option<i64>, cover_url: Option<String>) -> LibraryDto {
        LibraryDto {
            id: self.id,
            name: self.name,
            space: self.space,
            kind: self.kind,
            root_path: self.root_path,
            options: self.options,
            declarative: self.declarative,
            created_at: self.created_at,
            entry_count,
            cover_url,
        }
    }
}

macro_rules! library_columns {
    () => {
        "id, name, space, kind, root_path, options_json, declarative, created_at"
    };
}

const SELECT_LIBRARY_BY_ID: &str = concat!(
    "SELECT ",
    library_columns!(),
    " FROM libraries WHERE id = ?1"
);
const SELECT_LIBRARIES_BY_SPACE: &str = concat!(
    "SELECT ",
    library_columns!(),
    " FROM libraries WHERE space = ?1 ORDER BY name COLLATE NOCASE"
);
const SELECT_LIBRARIES_ALL: &str = concat!(
    "SELECT ",
    library_columns!(),
    " FROM libraries ORDER BY space, name COLLATE NOCASE"
);

/// Fetch one library row by id.
pub async fn get_library(db: &Db, library_id: i64) -> AppResult<LibraryRow> {
    let row = sqlx::query(SELECT_LIBRARY_BY_ID)
        .bind(library_id)
        .fetch_optional(db.library_ro())
        .await?;
    match row {
        Some(row) => LibraryRow::from_row(&row),
        None => Err(AppError::not_found("library not found")),
    }
}

/// Fetch all libraries in a space (no ACL check; callers filter or are admin).
pub async fn list_library_rows(db: &Db, space: Option<MediaSpace>) -> AppResult<Vec<LibraryRow>> {
    let rows = match space {
        Some(space) => {
            sqlx::query(SELECT_LIBRARIES_BY_SPACE)
                .bind(space.as_str())
                .fetch_all(db.library_ro())
                .await?
        }
        None => {
            sqlx::query(SELECT_LIBRARIES_ALL)
                .fetch_all(db.library_ro())
                .await?
        }
    };
    rows.iter().map(LibraryRow::from_row).collect()
}

/// Batch entry counts for libraries: `(library_id, count)`.
pub async fn entry_counts(
    db: &Db,
    space: MediaSpace,
) -> AppResult<std::collections::HashMap<i64, i64>> {
    let rows = match space {
        MediaSpace::Watch => {
            sqlx::query(
                "SELECT library_id, count(*) AS c FROM watch_items WHERE kind IN ('film', 'episode') GROUP BY library_id",
            )
            .fetch_all(db.library_ro())
            .await?
        }
        MediaSpace::Read => {
            sqlx::query(
                "SELECT library_id, count(*) AS c FROM read_works WHERE library_id IS NOT NULL GROUP BY library_id",
            )
            .fetch_all(db.library_ro())
            .await?
        }
        MediaSpace::Listen => {
            sqlx::query("SELECT library_id, count(*) AS c FROM listen_tracks GROUP BY library_id")
                .fetch_all(db.library_ro())
                .await?
        }
    };
    let mut out = std::collections::HashMap::new();
    for row in rows {
        out.insert(
            row.try_get::<i64, _>("library_id")?,
            row.try_get::<i64, _>("c")?,
        );
    }
    Ok(out)
}

/// Convert rows to DTOs with entry counts (used by home/catalog/admin lists).
pub async fn library_dtos(db: &Db, rows: Vec<LibraryRow>) -> AppResult<Vec<LibraryDto>> {
    let mut watch_counts: Option<std::collections::HashMap<i64, i64>> = None;
    let mut read_counts: Option<std::collections::HashMap<i64, i64>> = None;
    let mut listen_counts: Option<std::collections::HashMap<i64, i64>> = None;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let counts = match row.space {
            MediaSpace::Watch => {
                if watch_counts.is_none() {
                    watch_counts = Some(entry_counts(db, MediaSpace::Watch).await?);
                }
                watch_counts.as_ref()
            }
            MediaSpace::Read => {
                if read_counts.is_none() {
                    read_counts = Some(entry_counts(db, MediaSpace::Read).await?);
                }
                read_counts.as_ref()
            }
            MediaSpace::Listen => {
                if listen_counts.is_none() {
                    listen_counts = Some(entry_counts(db, MediaSpace::Listen).await?);
                }
                listen_counts.as_ref()
            }
        };
        let count = counts.and_then(|map| map.get(&row.id).copied());
        out.push(row.into_dto(count, None));
    }
    Ok(out)
}

/// Whether `auth` may read `library_id` (admin accounts always return `true`).
pub async fn has_library_access(db: &Db, auth: &AuthContext, library_id: i64) -> AppResult<bool> {
    if auth.bypasses_library_acl() {
        return Ok(true);
    }
    let granted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_library_access WHERE account_id = ?1 AND library_id = ?2",
    )
    .bind(auth.account.id)
    .bind(library_id)
    .fetch_one(db.library_ro())
    .await?;
    Ok(granted > 0)
}

async fn check_library_acl(db: &Db, auth: &AuthContext, library_id: i64) -> AppResult<()> {
    if !has_library_access(db, auth, library_id).await? {
        return Err(AppError::forbidden(
            "you do not have access to this library",
        ));
    }
    Ok(())
}

/// Require that `auth` may access `library_id`; returns the library row.
/// Missing library => 404; ungranted library for a member => 403.
pub async fn require_library_access(
    db: &Db,
    auth: &AuthContext,
    library_id: i64,
) -> AppResult<LibraryRow> {
    let library = get_library(db, library_id).await?;
    check_library_acl(db, auth, library_id).await?;
    Ok(library)
}

/// Require access by space as well (prevents a Watch key reading Read
/// libraries of the same account when scopes are split). Checks `space`
/// before per-library ACL so cross-space IDs always return `404` instead of
/// leaking existence via `403`.
pub async fn require_space_library_access(
    db: &Db,
    auth: &AuthContext,
    space: MediaSpace,
    library_id: i64,
) -> AppResult<LibraryRow> {
    auth.require_scope(match space {
        MediaSpace::Watch => ApiKeyScope::ReadWatch,
        MediaSpace::Read => ApiKeyScope::ReadRead,
        MediaSpace::Listen => ApiKeyScope::ReadListen,
    })?;
    let library = get_library(db, library_id).await?;
    if library.space != space {
        return Err(AppError::not_found(match space {
            MediaSpace::Watch => "watch library not found",
            MediaSpace::Read => "read library not found",
            MediaSpace::Listen => "listen library not found",
        }));
    }
    check_library_acl(db, auth, library_id).await?;
    Ok(library)
}

/// Accessible + enriched library DTOs for a space.
pub async fn accessible_libraries(
    db: &Db,
    auth: &AuthContext,
    space: MediaSpace,
) -> AppResult<Vec<LibraryDto>> {
    let rows = list_library_rows(db, Some(space)).await?;
    let ids = accessible_library_ids(db, auth, space).await?;
    let filtered: Vec<LibraryRow> = rows.into_iter().filter(|l| ids.contains(&l.id)).collect();
    library_dtos(db, filtered).await
}

/// Admin-only wrapper extracting a library (kept for readability in handlers).
pub async fn admin_library(db: &Db, auth: &AuthContext, library_id: i64) -> AppResult<LibraryRow> {
    auth.require_admin()?;
    get_library(db, library_id).await
}

/// Marker used by tests to assert scope sets.
#[must_use]
pub fn member_scopes() -> Vec<ApiKeyScope> {
    vec![
        ApiKeyScope::ReadWatch,
        ApiKeyScope::ReadRead,
        ApiKeyScope::ReadListen,
        ApiKeyScope::WriteProgress,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_requires_role_and_scope() {
        let admin = AccountDto {
            id: 1,
            username: "root".into(),
            role: AccountRole::Admin,
            disabled: false,
            created_at: 0,
        };
        let session_ctx = AuthContext::from_session(ResolvedSession {
            session_id: 1,
            csrf_token: "csrf".into(),
            account: admin.clone(),
        });
        assert!(session_ctx.is_admin());
        assert!(session_ctx.require_admin().is_ok());
        assert_eq!(session_ctx.scope_names(), vec!["*".to_owned()]);

        let key_ctx = AuthContext::from_api_key(ResolvedApiKey {
            key_id: 5,
            account: admin.clone(),
            scopes: vec![ApiKeyScope::ReadWatch],
            allow_external: false,
        });
        assert!(!key_ctx.is_admin());
        assert!(key_ctx.require_admin().is_err());
        assert!(key_ctx.require_scope(ApiKeyScope::ReadWatch).is_ok());
        assert!(key_ctx.require_scope(ApiKeyScope::Admin).is_err());
        assert_eq!(key_ctx.scope_names(), vec!["read:watch".to_owned()]);
    }

    #[test]
    fn member_scopes_exclude_admin() {
        let member = AccountDto {
            id: 2,
            username: "bob".into(),
            role: AccountRole::Member,
            disabled: false,
            created_at: 0,
        };
        let ctx = AuthContext::from_session(ResolvedSession {
            session_id: 9,
            csrf_token: "c".into(),
            account: member,
        });
        assert!(!ctx.is_admin());
        assert!(ctx.require_admin().is_err());
        assert!(ctx.require_scope(ApiKeyScope::ReadWatch).is_ok());
        assert!(ctx.require_scope(ApiKeyScope::ReadRead).is_ok());
        assert!(ctx.require_scope(ApiKeyScope::ReadListen).is_ok());
        assert!(ctx.require_scope(ApiKeyScope::WriteProgress).is_ok());
        assert_eq!(ctx.scopes, member_scopes());
        assert!(!ctx.has_scope(ApiKeyScope::Admin));
    }

    #[test]
    fn csrf_required_for_sessions_only() {
        let member = AccountDto {
            id: 2,
            username: "bob".into(),
            role: AccountRole::Member,
            disabled: false,
            created_at: 0,
        };
        let mut headers = axum::http::HeaderMap::new();
        let ctx = AuthContext::from_session(ResolvedSession {
            session_id: 9,
            csrf_token: "tok".into(),
            account: member,
        });
        assert!(ctx.require_csrf(&headers).is_err());
        headers.insert(CSRF_HEADER, axum::http::HeaderValue::from_static("tok"));
        assert!(ctx.require_csrf(&headers).is_ok());

        let key_ctx = AuthContext::from_api_key(ResolvedApiKey {
            key_id: 1,
            account: AccountDto {
                id: 1,
                username: "a".into(),
                role: AccountRole::Admin,
                disabled: false,
                created_at: 0,
            },
            scopes: vec![ApiKeyScope::Admin],
            allow_external: false,
        });
        assert!(key_ctx.require_csrf(&axum::http::HeaderMap::new()).is_ok());
    }
}
