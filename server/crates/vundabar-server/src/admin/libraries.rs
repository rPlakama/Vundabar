//! Admin library management: CRUD (`/api/v1/admin/libraries`), read-only path
//! validation (`/libraries/validate`), and scan controls (`/libraries/{id}/scan`,
//! `/scan`, `/scan/cancel`, `/scans`).
//!
//! Safety rules enforced here:
//! * roots must be absolute, existing, readable directories (`paths::validate_library_root`);
//! * roots must not overlap each other (same root, nesting either way);
//! * roots must not be inside (or contain) the server storage directories
//!   (`data_dir`, `cache_dir`, `transcode_dir`) — library roots are read-only;
//! * declared-in-config (`declarative`) libraries are read-only over HTTP and
//!   imperative CRUD is rejected when `imperative_libraries` is disabled.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as PathParam, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde_json::json;
use vundabar_types::admin::{
    LibraryUpsertRequest, PathValidationRequest, PathValidationResponse, ScanProgressDto,
};
use vundabar_types::{
    ErrorCode, LibraryDto, LibraryKind, MediaSpace, OkResponse, ScanAccepted, ScanRequest,
};

use crate::activity::log_admin;
use crate::auth::acl::{LibraryRow, get_library, library_dtos, list_library_rows};
use crate::auth::extractors::AdminUser;
use crate::config::Config;
use crate::db::now_ms;
use crate::error::{AppError, AppResult};
use crate::http::extract::ApiJson;
use crate::state::AppState;

use super::OptionalApiJson;

/// Maximum number of files counted by the shallow path probe.
const MAX_DETECTED_FILES: u64 = 100_000;
/// Maximum directory depth for the shallow media-file probe.
const PROBE_MAX_DEPTH: usize = 5;

/// How two canonical paths overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlap {
    Same,
    /// `a` is inside `b`.
    Inside,
    /// `b` is inside `a`.
    Contains,
}

fn overlap_between(a: &Path, b: &Path) -> Option<Overlap> {
    if a == b {
        Some(Overlap::Same)
    } else if a.starts_with(b) {
        Some(Overlap::Inside)
    } else if b.starts_with(a) {
        Some(Overlap::Contains)
    } else {
        None
    }
}

/// Canonicalize when possible; fall back to the raw path.
fn canonical_dir(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Server storage directories that must never overlap a library root.
fn storage_dirs(config: &Config) -> Vec<(&'static str, PathBuf)> {
    [
        ("data_dir", &config.data_dir),
        ("cache_dir", &config.cache_dir),
        ("transcode_dir", &config.transcode_dir),
    ]
    .into_iter()
    .map(|(label, dir)| (label, canonical_dir(dir)))
    .collect()
}

/// Whether `path` has a media-ish extension (optionally restricted to a space).
fn is_media_file(path: &Path, space: Option<MediaSpace>) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let is_watch = || vundabar_probe::naming::is_video_extension(ext);
    let is_read = || {
        let ext = ext.to_ascii_lowercase();
        matches!(
            ext.as_str(),
            "epub"
                | "cbz"
                | "cbr"
                | "cb7"
                | "pdf"
                | "djvu"
                | "mobi"
                | "azw3"
                | "fb2"
                | "txt"
                | "html"
                | "htm"
                | "xhtml"
                | "docx"
                | "rtf"
                | "md"
        )
    };
    let is_listen = || {
        let ext = ext.to_ascii_lowercase();
        matches!(
            ext.as_str(),
            "flac"
                | "mp3"
                | "wav"
                | "ogg"
                | "oga"
                | "opus"
                | "m4a"
                | "aac"
                | "wv"
                | "ape"
                | "dsf"
                | "dff"
                | "aiff"
                | "aif"
        )
    };
    match space {
        Some(MediaSpace::Watch) => is_watch(),
        Some(MediaSpace::Read) => is_read(),
        Some(MediaSpace::Listen) => is_listen(),
        None => is_watch() || is_read() || is_listen(),
    }
}

/// Shallow, bounded count of media-ish files under `root`.
fn count_media_files(root: &Path, space: Option<MediaSpace>) -> Option<u64> {
    let mut count = 0u64;
    for entry in walkdir::WalkDir::new(root)
        .max_depth(PROBE_MAX_DEPTH)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if is_media_file(entry.path(), space) {
            count = count.saturating_add(1);
            if count >= MAX_DETECTED_FILES {
                break;
            }
        }
    }
    Some(count)
}

/// Validate a raw root path, mapping `paths::validate_library_root` errors into
/// typed validation errors.
fn validate_root(raw: &str) -> AppResult<PathBuf> {
    match crate::paths::validate_library_root(raw) {
        Ok(path) => Ok(path),
        Err((code, message)) => Err(AppError::validation(message)
            .with_details(json!({ "field": "root_path", "code": code }))),
    }
}

fn check_storage_overlap(root: &Path, storage: &[(&'static str, PathBuf)]) -> AppResult<()> {
    for (label, dir) in storage {
        match overlap_between(root, dir) {
            Some(Overlap::Same) | Some(Overlap::Inside) => {
                return Err(AppError::validation(format!(
                    "root_path must not be inside the server storage directory ({label})"
                ))
                .with_details(json!({
                    "field": "root_path",
                    "code": "storage_overlap",
                    "reason": "root_inside_storage",
                    "storage": label,
                })));
            }
            Some(Overlap::Contains) => {
                return Err(AppError::validation(format!(
                    "root_path must not contain the server storage directory ({label}); library roots are strictly read-only"
                ))
                .with_details(json!({
                    "field": "root_path",
                    "code": "storage_overlap",
                    "reason": "storage_inside_root",
                    "storage": label,
                })));
            }
            None => {}
        }
    }
    Ok(())
}

fn check_existing_overlap(
    root: &Path,
    existing: &[(i64, String, String)],
    exclude_id: Option<i64>,
) -> AppResult<()> {
    for (id, name, other_root) in existing {
        if Some(*id) == exclude_id {
            continue;
        }
        let other = canonical_dir(Path::new(other_root));
        let (reason, message) = match overlap_between(root, &other) {
            Some(Overlap::Same) => (
                "same_root",
                format!("root_path is already used by library '{name}'"),
            ),
            Some(Overlap::Inside) => (
                "inside_existing",
                format!("root_path is inside the root of existing library '{name}'"),
            ),
            Some(Overlap::Contains) => (
                "contains_existing",
                format!("root_path contains the root of existing library '{name}'"),
            ),
            None => continue,
        };
        return Err(AppError::validation(message).with_details(json!({
            "field": "root_path",
            "code": "root_overlap",
            "reason": reason,
            "library_id": id,
            "library_name": name,
        })));
    }
    Ok(())
}

/// A validated create/update payload (canonical root path + normalized options).
struct ValidatedLibrary {
    name: String,
    space: MediaSpace,
    kind: LibraryKind,
    root_path: String,
    options_json: String,
}

async fn validate_upsert(
    state: &AppState,
    req: &LibraryUpsertRequest,
    exclude_id: Option<i64>,
) -> AppResult<ValidatedLibrary> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(AppError::validation("library name must be 1–64 characters")
            .with_details(json!({ "field": "name" })));
    }
    if req.kind.space() != req.space {
        return Err(AppError::validation(format!(
            "kind '{}' does not belong to space '{}'",
            req.kind.as_str(),
            req.space.as_str()
        ))
        .with_details(json!({
            "field": "kind",
            "space": req.space.as_str(),
            "kind": req.kind.as_str(),
        })));
    }
    let options = if req.options.is_null() {
        json!({})
    } else {
        req.options.clone()
    };
    if !options.is_object() {
        return Err(
            AppError::validation("library options must be a JSON object")
                .with_details(json!({ "field": "options" })),
        );
    }

    let existing: Vec<(i64, String, String)> = list_library_rows(&state.db, None)
        .await?
        .into_iter()
        .map(|lib| (lib.id, lib.name, lib.root_path))
        .collect();
    let name_lower = name.to_lowercase();
    for (id, other_name, _) in &existing {
        if Some(*id) != exclude_id && other_name.to_lowercase() == name_lower {
            return Err(AppError::conflict(format!(
                "a library named '{other_name}' already exists"
            ))
            .with_details(json!({ "field": "name", "code": "duplicate_name" })));
        }
    }

    let storage = storage_dirs(&state.config);
    let root_raw = req.root_path.clone();
    let root_path = tokio::task::spawn_blocking(move || -> AppResult<String> {
        let root = validate_root(&root_raw)?;
        check_storage_overlap(&root, &storage)?;
        check_existing_overlap(&root, &existing, exclude_id)?;
        Ok(root.to_string_lossy().into_owned())
    })
    .await
    .map_err(|_| AppError::internal("path validation task failed"))??;

    Ok(ValidatedLibrary {
        name: name.to_owned(),
        space: req.space,
        kind: req.kind,
        root_path,
        options_json: options.to_string(),
    })
}

/// Imperative library CRUD gate (`imperative_libraries: false` → 403).
fn require_imperative(state: &AppState) -> AppResult<()> {
    if state.config.imperative_libraries {
        return Ok(());
    }
    Err(AppError::forbidden(
        "library management is disabled: libraries are configured declaratively",
    )
    .with_details(json!({ "reason": "imperative_libraries_disabled" })))
}

/// Gate for PATCH/DELETE: declarative rows are read-only, then the imperative
/// feature flag is checked.
fn ensure_mutable(state: &AppState, library: &LibraryRow) -> AppResult<()> {
    if library.declarative {
        return Err(AppError::forbidden(format!(
            "library '{}' is declaratively configured and read-only in the admin API",
            library.name
        ))
        .with_details(json!({
            "reason": "declarative_library_read_only",
            "code": "declarative_library_read_only",
            "library_id": library.id,
        })));
    }
    require_imperative(state)
}

/// Build the read-only path validation response (never writes to the root).
async fn build_path_validation(
    state: &AppState,
    req: &PathValidationRequest,
) -> AppResult<PathValidationResponse> {
    let existing: Vec<(i64, String, String)> = list_library_rows(&state.db, None)
        .await?
        .into_iter()
        .map(|lib| (lib.id, lib.name, lib.root_path))
        .collect();
    let storage = storage_dirs(&state.config);
    let root_raw = req.root_path.clone();
    let space = req.space;
    let exclude = req.exclude_library_id;
    tokio::task::spawn_blocking(move || {
        validate_path_sync(&root_raw, space, &existing, &storage, exclude)
    })
    .await
    .map_err(|_| AppError::internal("path validation task failed"))
}

fn validate_path_sync(
    root_raw: &str,
    space: Option<MediaSpace>,
    existing: &[(i64, String, String)],
    storage: &[(&'static str, PathBuf)],
    exclude: Option<i64>,
) -> PathValidationResponse {
    let trimmed = root_raw.trim();
    let mut warnings: Vec<String> = Vec::new();
    let canonical = match crate::paths::validate_library_root(trimmed) {
        Ok(path) => path,
        Err((code, message)) => {
            return PathValidationResponse {
                valid: false,
                root_path: trimmed.to_owned(),
                code: Some(code.to_owned()),
                message,
                readable: false,
                writable: false,
                detected_files: None,
                warnings,
            };
        }
    };
    let writable = std::fs::metadata(&canonical)
        .map(|meta| !meta.permissions().readonly())
        .unwrap_or(false);
    let detected_files = count_media_files(&canonical, space);

    // Storage overlap is a hard error: library roots are read-only and caches
    // must never live inside a media root.
    let mut valid = true;
    let mut code: Option<String> = None;
    let mut message =
        "root_path is a readable directory and can be used as a library root".to_owned();
    for (label, dir) in storage {
        match overlap_between(&canonical, dir) {
            Some(Overlap::Same) | Some(Overlap::Inside) => {
                valid = false;
                code = Some("storage_overlap".to_owned());
                message =
                    format!("root_path must not be inside the server storage directory ({label})");
                warnings.push(message.clone());
            }
            Some(Overlap::Contains) => {
                valid = false;
                code = Some("storage_overlap".to_owned());
                message = format!(
                    "root_path contains the server storage directory ({label}); library roots are strictly read-only"
                );
                warnings.push(message.clone());
            }
            None => {}
        }
    }

    // Overlaps with existing libraries are non-fatal warnings here; create and
    // update reject them with a typed `root_overlap` validation error.
    for (id, name, other_root) in existing {
        if Some(*id) == exclude {
            continue;
        }
        let other = canonical_dir(Path::new(other_root));
        match overlap_between(&canonical, &other) {
            Some(Overlap::Same) => {
                warnings.push(format!("root_path is already used by library '{name}'"));
            }
            Some(Overlap::Inside) => {
                warnings.push(format!(
                    "root_path is inside the root of existing library '{name}'"
                ));
            }
            Some(Overlap::Contains) => {
                warnings.push(format!(
                    "root_path contains the root of existing library '{name}'"
                ));
            }
            None => {}
        }
    }
    if valid && !warnings.is_empty() {
        message = "root_path is readable, but conflicts with existing libraries; resolve the warnings before saving".to_owned();
    }

    PathValidationResponse {
        valid,
        root_path: canonical.to_string_lossy().into_owned(),
        code,
        message,
        readable: true,
        writable,
        detected_files,
        warnings,
    }
}

/// GET /api/v1/admin/libraries
pub async fn list_libraries(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<Vec<LibraryDto>>> {
    let rows = list_library_rows(&state.db, None).await?;
    Ok(Json(library_dtos(&state.db, rows).await?))
}

/// POST /api/v1/admin/libraries
pub async fn create_library(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    ApiJson(req): ApiJson<LibraryUpsertRequest>,
) -> AppResult<Json<LibraryDto>> {
    auth.require_csrf(&headers)?;
    require_imperative(&state)?;
    let valid = validate_upsert(&state, &req, None).await?;
    let now = now_ms();
    let result = sqlx::query(
        "INSERT INTO libraries (name, space, kind, root_path, options_json, declarative, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)",
    )
    .bind(&valid.name)
    .bind(valid.space.as_str())
    .bind(valid.kind.as_str())
    .bind(&valid.root_path)
    .bind(&valid.options_json)
    .bind(now)
    .execute(state.db.library())
    .await?;
    let id = result.last_insert_rowid();
    state.db.bump_meta_counter("library_rev").await?;
    state.db.bump_meta_counter("search_rev").await?;
    log_admin(
        &state.db,
        "admin.library_created",
        &format!(
            "library '{}' created ({}/{}) at {}",
            valid.name,
            valid.space.as_str(),
            valid.kind.as_str(),
            valid.root_path
        ),
        &auth.account,
        Some(id),
    )
    .await?;
    let row = get_library(&state.db, id).await?;
    Ok(Json(row.into_dto(Some(0), None)))
}

/// PATCH /api/v1/admin/libraries/{id} — full replacement (`LibraryUpsertRequest`).
pub async fn update_library(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
    ApiJson(req): ApiJson<LibraryUpsertRequest>,
) -> AppResult<Json<LibraryDto>> {
    auth.require_csrf(&headers)?;
    let existing = get_library(&state.db, id).await?;
    ensure_mutable(&state, &existing)?;
    let valid = validate_upsert(&state, &req, Some(id)).await?;
    let result = sqlx::query(
        "UPDATE libraries
         SET name = ?1, space = ?2, kind = ?3, root_path = ?4, options_json = ?5
         WHERE id = ?6",
    )
    .bind(&valid.name)
    .bind(valid.space.as_str())
    .bind(valid.kind.as_str())
    .bind(&valid.root_path)
    .bind(&valid.options_json)
    .bind(id)
    .execute(state.db.library())
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("library not found"));
    }
    state.db.bump_acl_epoch();
    state.db.bump_meta_counter("library_rev").await?;
    state.db.bump_meta_counter("search_rev").await?;
    log_admin(
        &state.db,
        "admin.library_updated",
        &format!(
            "library '{}' updated ({}/{}) at {}",
            valid.name,
            valid.space.as_str(),
            valid.kind.as_str(),
            valid.root_path
        ),
        &auth.account,
        Some(id),
    )
    .await?;
    let rows = vec![get_library(&state.db, id).await?];
    let dto = library_dtos(&state.db, rows)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::internal("library disappeared after update"))?;
    Ok(Json(dto))
}

/// DELETE /api/v1/admin/libraries/{id}
pub async fn delete_library(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let existing = get_library(&state.db, id).await?;
    ensure_mutable(&state, &existing)?;
    let result = sqlx::query("DELETE FROM libraries WHERE id = ?1")
        .bind(id)
        .execute(state.db.library())
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("library not found"));
    }
    state.db.bump_acl_epoch();
    state.db.bump_meta_counter("library_rev").await?;
    state.db.bump_meta_counter("search_rev").await?;
    // The library row is gone (activity_log.library_id would violate the FK),
    // so the deletion entry is recorded without a library id.
    log_admin(
        &state.db,
        "admin.library_deleted",
        &format!("library '{}' deleted", existing.name),
        &auth.account,
        None,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// POST /api/v1/admin/libraries/validate — read-only path probe.
pub async fn validate_library_path(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
    ApiJson(req): ApiJson<PathValidationRequest>,
) -> AppResult<Json<PathValidationResponse>> {
    let response = build_path_validation(&state, &req).await?;
    Ok(Json(response))
}

/// Start one scan for a library that is not already being scanned.
fn start_scan(state: &Arc<AppState>, library: &LibraryRow) -> AppResult<ScanProgressDto> {
    crate::scanners::spawn_library_scan(state, library, "manual")
}

/// POST /api/v1/admin/libraries/{id}/scan
pub async fn scan_library(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    PathParam(id): PathParam<i64>,
) -> AppResult<Json<ScanAccepted>> {
    auth.require_csrf(&headers)?;
    let library = get_library(&state.db, id).await?;
    let progress = start_scan(&state, &library)?;
    log_admin(
        &state.db,
        "admin.scan_started",
        &format!("manual scan started for library '{}'", library.name),
        &auth.account,
        Some(id),
    )
    .await?;
    Ok(Json(ScanAccepted {
        scan_id: progress.scan_id,
        libraries: vec![id],
    }))
}

/// POST /api/v1/admin/scan — scan one library when `library_id` is given, else
/// every configured library (skipping ones already being scanned).
pub async fn scan_all(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    OptionalApiJson(req): OptionalApiJson<ScanRequest>,
) -> AppResult<Json<ScanAccepted>> {
    auth.require_csrf(&headers)?;
    if let Some(id) = req.library_id {
        let library = get_library(&state.db, id).await?;
        let progress = start_scan(&state, &library)?;
        log_admin(
            &state.db,
            "admin.scan_started",
            &format!("manual scan started for library '{}'", library.name),
            &auth.account,
            Some(id),
        )
        .await?;
        return Ok(Json(ScanAccepted {
            scan_id: progress.scan_id,
            libraries: vec![id],
        }));
    }

    let libraries = list_library_rows(&state.db, None).await?;
    if libraries.is_empty() {
        return Err(AppError::conflict("no libraries are configured to scan")
            .with_details(json!({ "reason": "no_libraries" })));
    }
    let mut started: Vec<i64> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut first_scan_id: Option<String> = None;
    for library in &libraries {
        if state.jobs.scan_running_for(library.id) {
            continue;
        }
        match start_scan(&state, library) {
            Ok(progress) => {
                if first_scan_id.is_none() {
                    first_scan_id = Some(progress.scan_id);
                }
                started.push(library.id);
                names.push(library.name.clone());
            }
            Err(err) if err.code == ErrorCode::Conflict => continue,
            Err(err) => return Err(err),
        }
    }
    let Some(scan_id) = first_scan_id else {
        return Err(
            AppError::conflict("all libraries are already being scanned")
                .with_details(json!({ "reason": "all_libraries_scanning" })),
        );
    };
    log_admin(
        &state.db,
        "admin.scan_started",
        &format!(
            "manual scan started for {} library(ies): {}",
            started.len(),
            names.join(", ")
        ),
        &auth.account,
        if started.len() == 1 {
            Some(started[0])
        } else {
            None
        },
    )
    .await?;
    Ok(Json(ScanAccepted {
        scan_id,
        libraries: started,
    }))
}

/// POST /api/v1/admin/scan/cancel — cancel active scans for one library or all.
pub async fn cancel_scan(
    State(state): State<Arc<AppState>>,
    auth: AdminUser,
    headers: HeaderMap,
    OptionalApiJson(req): OptionalApiJson<ScanRequest>,
) -> AppResult<Json<OkResponse>> {
    auth.require_csrf(&headers)?;
    let (cancelled, library_id, label) = match req.library_id {
        Some(id) => {
            let library = get_library(&state.db, id).await?;
            let mut count = 0u32;
            for scan in state
                .jobs
                .active_scans()
                .into_iter()
                .filter(|scan| scan.library_id == id)
            {
                if state.jobs.cancel_scan(&scan.scan_id) {
                    count = count.saturating_add(1);
                }
            }
            (count, Some(id), format!("library '{}'", library.name))
        }
        None => (
            state.jobs.cancel_all_scans(),
            None,
            "all libraries".to_owned(),
        ),
    };
    log_admin(
        &state.db,
        "admin.scan_cancelled",
        &format!("scan cancel requested for {label} ({cancelled} active scan(s) cancelled)"),
        &auth.account,
        library_id,
    )
    .await?;
    Ok(Json(OkResponse::ok()))
}

/// GET /api/v1/admin/scans — active first, then recent finished scans.
pub async fn list_scans(
    State(state): State<Arc<AppState>>,
    _auth: AdminUser,
) -> AppResult<Json<Vec<ScanProgressDto>>> {
    Ok(Json(state.jobs.scans()))
}

/// Admin library + scan routes.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/v1/admin/libraries",
            get(list_libraries).post(create_library),
        )
        .route(
            "/api/v1/admin/libraries/validate",
            post(validate_library_path),
        )
        .route(
            "/api/v1/admin/libraries/{id}",
            patch(update_library).delete(delete_library),
        )
        .route("/api/v1/admin/libraries/{id}/scan", post(scan_library))
        .route("/api/v1/admin/scan", post(scan_all))
        .route("/api/v1/admin/scan/cancel", post(cancel_scan))
        .route("/api/v1/admin/scans", get(list_scans))
}
