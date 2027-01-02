//! Closed RPC request enum for the isolated external bridge.
//!
//! No generic path or HTTP method forwarding exists here: every reachable
//! operation is an explicit enum variant. Admin, auth mutation, AO3, metadata
//! identify, cover-proxy, translation, and trickplay/transcode routes are
//! structurally absent and impossible to invoke across the bridge.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use vundabar_types::{
    ApiKeyScope, BackupRestoreRequest, CreateBookmarkRequest, CreateUserRequest,
    LibraryUpsertRequest, MediaSpace, PathValidationRequest, PlaybackInfoRequest,
    ReadProgressUpdate, ReadWorksQuery, ServerSettingsUpdate, UpdateTaskRequest, UpdateUserRequest,
    WatchItemsQuery, WatchProgressUpdate,
};

/// Parsed single HTTP byte range (`bytes=start-end` or `bytes=start-`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteRange {
    pub start: u64,
    pub end: Option<u64>,
}

/// Envelope sent from `vundabar-external` to `vundabar-internal`.
///
/// Implements `Debug` manually so `bearer_token` is always redacted.
#[derive(Clone, Serialize, Deserialize)]
pub struct ExternalEnvelope {
    pub bearer_token: Option<String>,
    pub request: ExternalRequest,
}

impl fmt::Debug for ExternalEnvelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let token_marker = if self.bearer_token.is_some() {
            "[redacted]"
        } else {
            "<none>"
        };
        f.debug_struct("ExternalEnvelope")
            .field("bearer_token", &token_marker)
            .field("request", &self.request.op_name())
            .finish()
    }
}

/// Closed set of safe operations exposed through `vundabar-external`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExternalRequest {
    // Health & Identity
    Health,
    AuthMe,

    // Search & Collections
    Search {
        space: MediaSpace,
        q: String,
        limit: Option<u32>,
    },
    ListCollections {
        space: MediaSpace,
    },
    GetCollection {
        id: i64,
    },

    // Watch Browse
    WatchHome,
    WatchLibraries,
    WatchLibraryItems {
        library_id: i64,
        query: WatchItemsQuery,
    },
    WatchLibraryFacets {
        library_id: i64,
    },
    WatchItemDetail {
        id: i64,
    },
    WatchSeriesDetail {
        id: i64,
    },
    WatchLikes,
    WatchHistory,
    WatchContinue,

    // Watch Media
    WatchArtwork {
        id: i64,
        kind: String,
        is_series: bool,
    },
    WatchPlaybackInfo {
        id: i64,
        req: PlaybackInfoRequest,
    },
    WatchDirectStream {
        media_file_id: i64,
        range: Option<ByteRange>,
        head_only: bool,
    },
    WatchSubtitle {
        media_file_id: i64,
        stream_index: i32,
        raw: bool,
    },
    WatchFont {
        media_file_id: i64,
        attachment_index: i32,
    },
    WatchHlsFile {
        session_id: String,
        file: String,
    },
    WatchSessionHeartbeat {
        session_id: String,
    },
    WatchSessionDelete {
        session_id: String,
    },

    // Read Browse & Content
    ReadHome,
    ReadLibraries,
    ReadLibraryWorks {
        library_id: i64,
        query: ReadWorksQuery,
    },
    ReadWorkDetail {
        id: i64,
    },
    ReadSeriesDetail {
        id: i64,
    },
    ReadArtwork {
        id: i64,
        kind: String,
        is_series: bool,
    },
    ReadPageManifest {
        work_id: i64,
    },
    ReadPage {
        work_id: i64,
        page_idx: u32,
    },
    ReadChapter {
        work_id: i64,
        chapter_idx: u32,
        lang: Option<String>,
        original: bool,
    },
    ReadResource {
        work_id: i64,
        path: String,
    },
    ReadLikes,
    ReadHistory,
    ReadContinue,

    // Optional Progress Sync (gated by `allow_writes` AND `write:progress`)
    WatchUpdateProgress {
        id: i64,
        update: WatchProgressUpdate,
    },
    WatchSetPlayed {
        id: i64,
        played: bool,
    },
    WatchSetFavorite {
        id: i64,
        favorite: bool,
    },
    ReadUpdateProgress {
        work_id: i64,
        update: ReadProgressUpdate,
    },
    ReadSetFavorite {
        work_id: i64,
        favorite: bool,
    },
    ReadCreateBookmark {
        work_id: i64,
        req: CreateBookmarkRequest,
    },
    ReadDeleteBookmark {
        work_id: i64,
        bookmark_id: i64,
    },
    CollectionAddItem {
        collection_id: i64,
        space: MediaSpace,
        entry_id: i64,
    },
    CollectionRemoveItem {
        collection_id: i64,
        space: MediaSpace,
        entry_id: i64,
    },

    // Opt-in Admin Surface (requires `allow_admin = true` on all tiers + Admin role + `admin` scope)
    AdminOverview,
    AdminListLibraries,
    AdminCreateLibrary {
        req: LibraryUpsertRequest,
    },
    AdminUpdateLibrary {
        id: i64,
        req: LibraryUpsertRequest,
    },
    AdminDeleteLibrary {
        id: i64,
    },
    AdminValidateLibraryPath {
        req: PathValidationRequest,
    },
    AdminPatchLibraryOptions {
        id: i64,
        patch: Map<String, Value>,
    },
    AdminScanLibrary {
        id: i64,
    },
    AdminScanAll {
        library_id: Option<i64>,
    },
    AdminCancelScan {
        library_id: Option<i64>,
    },
    AdminListScans,
    AdminListUsers,
    AdminCreateUser {
        req: CreateUserRequest,
    },
    AdminUpdateUser {
        id: i64,
        req: UpdateUserRequest,
    },
    AdminDeleteUser {
        id: i64,
    },
    AdminAccessMatrix,
    AdminListSessions,
    AdminDeleteSession {
        id: i64,
    },
    AdminListApiKeys,
    AdminDeleteExternalApiKeys,
    AdminDeleteApiKey {
        id: i64,
    },
    AdminGetSettings,
    AdminPutSettings {
        update: ServerSettingsUpdate,
    },
    AdminListTasks,
    AdminListTaskRuns {
        task_id: Option<i64>,
        limit: Option<i64>,
    },
    AdminPatchTask {
        id: i64,
        req: UpdateTaskRequest,
    },
    AdminRunTask {
        id: i64,
    },
    AdminCancelTask {
        id: i64,
    },
    AdminListActivity {
        kind: Option<String>,
        level: Option<String>,
        cursor: Option<String>,
        limit: Option<i64>,
    },
    AdminPruneActivity {
        retention_days: Option<i64>,
    },
    AdminListBackups,
    AdminExportBackup,
    AdminDownloadBackup {
        file_name: String,
    },
    AdminRestoreBackup {
        req: BackupRestoreRequest,
    },

    // Subsonic / OpenSubsonic bridge (closed allowlist validated in `validation.rs`)
    Subsonic {
        endpoint: String,
        params: BTreeMap<String, String>,
    },
    SubsonicStream {
        endpoint: String,
        id: String,
        range: Option<ByteRange>,
        head_only: bool,
        format: Option<String>,
        max_bit_rate: Option<u32>,
    },
}

impl ExternalRequest {
    /// Stable low-cardinality operation name for structured logs and metrics.
    #[must_use]
    pub fn op_name(&self) -> &'static str {
        match self {
            Self::Health => "health",
            Self::AuthMe => "auth.me",
            Self::Search { .. } => "search",
            Self::ListCollections { .. } => "collections.list",
            Self::GetCollection { .. } => "collections.get",
            Self::WatchHome => "watch.home",
            Self::WatchLibraries => "watch.libraries",
            Self::WatchLibraryItems { .. } => "watch.library_items",
            Self::WatchLibraryFacets { .. } => "watch.library_facets",
            Self::WatchItemDetail { .. } => "watch.item_detail",
            Self::WatchSeriesDetail { .. } => "watch.series_detail",
            Self::WatchLikes => "watch.likes",
            Self::WatchHistory => "watch.history",
            Self::WatchContinue => "watch.continue",
            Self::WatchArtwork { .. } => "watch.artwork",
            Self::WatchPlaybackInfo { .. } => "watch.playback_info",
            Self::WatchDirectStream { .. } => "watch.direct_stream",
            Self::WatchSubtitle { .. } => "watch.subtitle",
            Self::WatchFont { .. } => "watch.font",
            Self::WatchHlsFile { .. } => "watch.hls_file",
            Self::WatchSessionHeartbeat { .. } => "watch.session_heartbeat",
            Self::WatchSessionDelete { .. } => "watch.session_delete",
            Self::ReadHome => "read.home",
            Self::ReadLibraries => "read.libraries",
            Self::ReadLibraryWorks { .. } => "read.library_works",
            Self::ReadWorkDetail { .. } => "read.work_detail",
            Self::ReadSeriesDetail { .. } => "read.series_detail",
            Self::ReadArtwork { .. } => "read.artwork",
            Self::ReadPageManifest { .. } => "read.page_manifest",
            Self::ReadPage { .. } => "read.page",
            Self::ReadChapter { .. } => "read.chapter",
            Self::ReadResource { .. } => "read.resource",
            Self::ReadLikes => "read.likes",
            Self::ReadHistory => "read.history",
            Self::ReadContinue => "read.continue",
            Self::WatchUpdateProgress { .. } => "watch.update_progress",
            Self::WatchSetPlayed { .. } => "watch.set_played",
            Self::WatchSetFavorite { .. } => "watch.set_favorite",
            Self::ReadUpdateProgress { .. } => "read.update_progress",
            Self::ReadSetFavorite { .. } => "read.set_favorite",
            Self::ReadCreateBookmark { .. } => "read.create_bookmark",
            Self::ReadDeleteBookmark { .. } => "read.delete_bookmark",
            Self::CollectionAddItem { .. } => "collections.add_item",
            Self::CollectionRemoveItem { .. } => "collections.remove_item",
            Self::AdminOverview => "admin.overview",
            Self::AdminListLibraries => "admin.libraries.list",
            Self::AdminCreateLibrary { .. } => "admin.libraries.create",
            Self::AdminUpdateLibrary { .. } => "admin.libraries.update",
            Self::AdminDeleteLibrary { .. } => "admin.libraries.delete",
            Self::AdminValidateLibraryPath { .. } => "admin.libraries.validate",
            Self::AdminPatchLibraryOptions { .. } => "admin.libraries.patch_options",
            Self::AdminScanLibrary { .. } => "admin.scan.library",
            Self::AdminScanAll { .. } => "admin.scan.all",
            Self::AdminCancelScan { .. } => "admin.scan.cancel",
            Self::AdminListScans => "admin.scans.list",
            Self::AdminListUsers => "admin.users.list",
            Self::AdminCreateUser { .. } => "admin.users.create",
            Self::AdminUpdateUser { .. } => "admin.users.update",
            Self::AdminDeleteUser { .. } => "admin.users.delete",
            Self::AdminAccessMatrix => "admin.access_matrix",
            Self::AdminListSessions => "admin.sessions.list",
            Self::AdminDeleteSession { .. } => "admin.sessions.delete",
            Self::AdminListApiKeys => "admin.api_keys.list",
            Self::AdminDeleteExternalApiKeys => "admin.api_keys.delete_external",
            Self::AdminDeleteApiKey { .. } => "admin.api_keys.delete",
            Self::AdminGetSettings => "admin.settings.get",
            Self::AdminPutSettings { .. } => "admin.settings.put",
            Self::AdminListTasks => "admin.tasks.list",
            Self::AdminListTaskRuns { .. } => "admin.tasks.runs",
            Self::AdminPatchTask { .. } => "admin.tasks.patch",
            Self::AdminRunTask { .. } => "admin.tasks.run",
            Self::AdminCancelTask { .. } => "admin.tasks.cancel",
            Self::AdminListActivity { .. } => "admin.activity.list",
            Self::AdminPruneActivity { .. } => "admin.activity.prune",
            Self::AdminListBackups => "admin.backup.list",
            Self::AdminExportBackup => "admin.backup.export",
            Self::AdminDownloadBackup { .. } => "admin.backup.download",
            Self::AdminRestoreBackup { .. } => "admin.backup.restore",
            Self::Subsonic { .. } => "listen.subsonic",
            Self::SubsonicStream { .. } => "listen.subsonic_stream",
        }
    }

    /// True if this variant targets the opt-in `/api/v1/admin/*` surface.
    #[must_use]
    pub fn is_admin(&self) -> bool {
        matches!(
            self,
            Self::AdminOverview
                | Self::AdminListLibraries
                | Self::AdminCreateLibrary { .. }
                | Self::AdminUpdateLibrary { .. }
                | Self::AdminDeleteLibrary { .. }
                | Self::AdminValidateLibraryPath { .. }
                | Self::AdminPatchLibraryOptions { .. }
                | Self::AdminScanLibrary { .. }
                | Self::AdminScanAll { .. }
                | Self::AdminCancelScan { .. }
                | Self::AdminListScans
                | Self::AdminListUsers
                | Self::AdminCreateUser { .. }
                | Self::AdminUpdateUser { .. }
                | Self::AdminDeleteUser { .. }
                | Self::AdminAccessMatrix
                | Self::AdminListSessions
                | Self::AdminDeleteSession { .. }
                | Self::AdminListApiKeys
                | Self::AdminDeleteExternalApiKeys
                | Self::AdminDeleteApiKey { .. }
                | Self::AdminGetSettings
                | Self::AdminPutSettings { .. }
                | Self::AdminListTasks
                | Self::AdminListTaskRuns { .. }
                | Self::AdminPatchTask { .. }
                | Self::AdminRunTask { .. }
                | Self::AdminCancelTask { .. }
                | Self::AdminListActivity { .. }
                | Self::AdminPruneActivity { .. }
                | Self::AdminListBackups
                | Self::AdminExportBackup
                | Self::AdminDownloadBackup { .. }
                | Self::AdminRestoreBackup { .. }
        )
    }

    /// True if this variant mutates user state (progress, favorites, bookmarks, collections).
    #[must_use]
    pub fn is_write(&self) -> bool {
        matches!(
            self,
            Self::WatchUpdateProgress { .. }
                | Self::WatchSetPlayed { .. }
                | Self::WatchSetFavorite { .. }
                | Self::ReadUpdateProgress { .. }
                | Self::ReadSetFavorite { .. }
                | Self::ReadCreateBookmark { .. }
                | Self::ReadDeleteBookmark { .. }
                | Self::CollectionAddItem { .. }
                | Self::CollectionRemoveItem { .. }
        ) || matches!(
            self,
            Self::Subsonic { endpoint, .. }
                if crate::subsonic_xml::is_subsonic_write_endpoint(endpoint)
        )
    }

    /// True for media/binary delivery endpoints subject to the stream rate bucket.
    #[must_use]
    pub fn is_media(&self) -> bool {
        matches!(
            self,
            Self::WatchArtwork { .. }
                | Self::WatchDirectStream { .. }
                | Self::WatchSubtitle { .. }
                | Self::WatchFont { .. }
                | Self::WatchHlsFile { .. }
                | Self::ReadArtwork { .. }
                | Self::ReadPage { .. }
                | Self::ReadResource { .. }
                | Self::SubsonicStream { .. }
        )
    }

    /// True for every operation that requires a verified external API key.
    #[must_use]
    pub fn requires_auth(&self) -> bool {
        !matches!(self, Self::Health)
            && !matches!(
                self,
                Self::Subsonic { endpoint, .. } if endpoint == "getOpenSubsonicExtensions"
            )
    }

    /// Required API key scope for this operation (`None` means any valid external key).
    #[must_use]
    pub fn required_scope(&self) -> Option<ApiKeyScope> {
        match self {
            Self::Health | Self::AuthMe => None,
            Self::Search { space, .. } | Self::ListCollections { space } => {
                Some(space_read_scope(*space))
            }
            Self::GetCollection { .. } => None, // checked against collection's space in core
            Self::WatchHome
            | Self::WatchLibraries
            | Self::WatchLibraryItems { .. }
            | Self::WatchLibraryFacets { .. }
            | Self::WatchItemDetail { .. }
            | Self::WatchSeriesDetail { .. }
            | Self::WatchLikes
            | Self::WatchHistory
            | Self::WatchContinue
            | Self::WatchArtwork { .. }
            | Self::WatchPlaybackInfo { .. }
            | Self::WatchDirectStream { .. }
            | Self::WatchSubtitle { .. }
            | Self::WatchFont { .. }
            | Self::WatchHlsFile { .. }
            | Self::WatchSessionHeartbeat { .. }
            | Self::WatchSessionDelete { .. } => Some(ApiKeyScope::ReadWatch),
            Self::ReadHome
            | Self::ReadLibraries
            | Self::ReadLibraryWorks { .. }
            | Self::ReadWorkDetail { .. }
            | Self::ReadSeriesDetail { .. }
            | Self::ReadArtwork { .. }
            | Self::ReadPageManifest { .. }
            | Self::ReadPage { .. }
            | Self::ReadChapter { .. }
            | Self::ReadResource { .. }
            | Self::ReadLikes
            | Self::ReadHistory
            | Self::ReadContinue => Some(ApiKeyScope::ReadRead),
            Self::WatchUpdateProgress { .. }
            | Self::WatchSetPlayed { .. }
            | Self::WatchSetFavorite { .. }
            | Self::ReadUpdateProgress { .. }
            | Self::ReadSetFavorite { .. }
            | Self::ReadCreateBookmark { .. }
            | Self::ReadDeleteBookmark { .. }
            | Self::CollectionAddItem { .. }
            | Self::CollectionRemoveItem { .. } => Some(ApiKeyScope::WriteProgress),
            Self::Subsonic { endpoint, .. } => {
                crate::subsonic_xml::subsonic_required_scope(endpoint)
            }
            Self::SubsonicStream { .. } => Some(ApiKeyScope::ReadListen),
            req if req.is_admin() => Some(ApiKeyScope::Admin),
            _ => None,
        }
    }
}

const fn space_read_scope(space: MediaSpace) -> ApiKeyScope {
    match space {
        MediaSpace::Watch => ApiKeyScope::ReadWatch,
        MediaSpace::Read => ApiKeyScope::ReadRead,
        MediaSpace::Listen => ApiKeyScope::ReadListen,
    }
}
