//! Typed [`UiRequest`] RPC union exchanged between `vundabar-desktop-ui` and the
//! headless core daemon over `daemon.sock`.

use serde::{Deserialize, Serialize};
use vundabar_types::{
    Ao3HandoffRequest, Ao3LoginRequest, Ao3SearchQuery, ApiKeyScope, ApplyIdentifyRequest,
    CreateAnnotationRequest, CreateBookmarkRequest, CreateTranslationJobRequest, CreateUserRequest,
    LibraryUpsertRequest, MediaSpace, MetadataLocksUpdate, MetadataMatchRequest,
    PathValidationRequest, PlaybackPreferencesDto, ReadWorksQuery, ServerSettingsUpdate,
    TranslationPrefsUpdate, UpdateAnnotationRequest, UpdateTaskRequest, UpdateUserRequest,
    WatchApplyIdentifyRequest, WatchItemsQuery,
};

use crate::prefs::DesktopPrefs;
use crate::protocol::DesktopSpace;

/// Typed intent / RPC dispatched from the UI child to the core daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum UiRequest {
    // --- Shell, Auth, Prefs & Offline ---
    SetSpace {
        space: DesktopSpace,
    },
    RefreshHome,
    SetServer {
        server_url: String,
        api_key: Option<String>,
    },
    SetupAdmin {
        server_url: String,
        username: String,
        password: String,
    },
    Login {
        server_url: String,
        username: String,
        password: String,
    },
    Logout,
    QuitCore,
    GetPrefs,
    SavePrefs {
        prefs: DesktopPrefs,
    },
    PurgeCache,
    SetCacheLimit {
        bytes: i64,
    },

    // --- Artwork / Page Asset Cache ---
    FetchAsset {
        path: String,
    },

    // --- Universal & Space-Scoped Search ---
    Search {
        query: String,
        limit: u32,
    },
    SearchScoped {
        space: String,
        query: String,
        limit: u32,
    },

    // --- Watch Space ---
    GetWatchLibraryFacets {
        library_id: i64,
    },
    GetWatchLibraryItems {
        library_id: i64,
        query: WatchItemsQuery,
    },
    GetWatchLibrarySeries {
        library_id: i64,
    },
    GetWatchItem {
        item_id: i64,
    },
    GetWatchSeries {
        series_id: i64,
    },
    SetWatchFavorite {
        item_id: i64,
        favorite: bool,
    },
    SetWatchSeriesFavorite {
        series_id: i64,
        favorite: bool,
    },
    SetWatchPlayed {
        item_id: i64,
        played: bool,
    },
    BulkSetWatchPlayed {
        item_ids: Vec<i64>,
        played: bool,
    },
    GetWatchLikes {
        cursor: Option<String>,
    },
    GetWatchHistory {
        cursor: Option<String>,
    },
    GetWatchCollections,
    GetWatchCollectionDetail {
        collection_id: i64,
    },
    WatchItemIdentify {
        item_id: i64,
        query: String,
    },
    WatchItemIdentifyApply {
        item_id: i64,
        req: WatchApplyIdentifyRequest,
    },
    WatchSeriesIdentify {
        series_id: i64,
        query: String,
    },
    WatchSeriesIdentifyApply {
        series_id: i64,
        req: WatchApplyIdentifyRequest,
    },
    GetWatchPlaybackPrefs,
    SaveWatchPlaybackPrefs {
        prefs: PlaybackPreferencesDto,
    },

    // --- Native mpv Playback Controller ---
    PlayWatchItem {
        item_id: i64,
        start_secs: f64,
        audio_stream_index: Option<i32>,
        subtitle_stream_index: Option<i32>,
        force_transcode: bool,
    },
    PlayerTogglePause,
    PlayerSeek {
        delta_secs: f64,
    },
    PlayerSeekAbsolute {
        pos_secs: f64,
    },
    PlayerSetAudioTrack {
        aid: i64,
    },
    PlayerSetSubtitleTrack {
        sid: i64,
    },
    PlayerSetSubtitleDelay {
        delay_secs: f64,
    },
    PlayerSetSpeed {
        speed: f64,
    },
    PlayerSetVolume {
        volume: f64,
    },
    PlayerToggleMute,
    PlayerJumpChapter {
        chapter_idx: i64,
    },
    PlayerSwitchFallbackHls,
    PlayerPlayNext,
    PlayerStop,

    // --- Read Space ---
    GetReadLibraryFacets {
        library_id: i64,
    },
    GetReadLibraryWorks {
        library_id: i64,
        query: ReadWorksQuery,
    },
    GetReadLibrarySeries {
        library_id: i64,
    },
    GetReadWork {
        work_id: i64,
    },
    GetReadWorkNeighbors {
        work_id: i64,
    },
    GetReadSeries {
        series_id: i64,
    },
    GetReadPages {
        work_id: i64,
    },
    GetReadChapter {
        work_id: i64,
        chapter_idx: i64,
        original: bool,
    },
    SetReadLike {
        work_id: i64,
        liked: bool,
    },
    UpdateReadProgress {
        work_id: i64,
        chapter_idx: Option<i64>,
        block_idx: Option<i64>,
        char_offset: Option<i64>,
        page: Option<i64>,
        pct: Option<f64>,
    },
    ResetReadProgress {
        work_id: i64,
    },
    BulkUpdateReadProgress {
        work_ids: Vec<i64>,
        mark_read: bool,
    },
    GetReadLikes {
        cursor: Option<String>,
    },
    GetReadHistory {
        cursor: Option<String>,
    },
    GetReadCollections,
    GetReadCollectionDetail {
        collection_id: i64,
    },

    // --- Read Bookmarks & Annotations ---
    ListReadBookmarks {
        work_id: i64,
    },
    CreateReadBookmark {
        work_id: i64,
        req: CreateBookmarkRequest,
    },
    DeleteReadBookmark {
        bookmark_id: i64,
    },
    ListReadAnnotations {
        work_id: i64,
    },
    CreateReadAnnotation {
        work_id: i64,
        req: CreateAnnotationRequest,
    },
    UpdateReadAnnotation {
        annotation_id: i64,
        req: UpdateAnnotationRequest,
    },
    DeleteReadAnnotation {
        annotation_id: i64,
    },

    // --- Read Identify ---
    ReadWorkIdentify {
        work_id: i64,
        query: String,
    },
    ReadWorkIdentifyApply {
        work_id: i64,
        req: ApplyIdentifyRequest,
    },
    ReadSeriesIdentify {
        series_id: i64,
        query: String,
    },
    ReadSeriesIdentifyApply {
        series_id: i64,
        req: ApplyIdentifyRequest,
    },

    // --- AO3 Extended ---
    Ao3GetSession,
    Ao3DeleteSession,
    Ao3HandoffSession {
        req: Ao3HandoffRequest,
    },
    Ao3ImportCookies {
        req: Ao3HandoffRequest,
    },
    Ao3LoginSession {
        req: Ao3LoginRequest,
    },
    Ao3PingSession,
    Ao3RefreshToken,
    Ao3Search {
        query: Ao3SearchQuery,
    },
    Ao3GetWork {
        ao3_id: String,
    },
    Ao3Import {
        ao3_work_id: i64,
        target_language: Option<String>,
    },
    Ao3Autocomplete {
        term: String,
        kind: Option<String>,
    },
    Ao3KnownTags,
    Ao3SearchTags {
        query: String,
    },
    Ao3TagWorks {
        tag: String,
        page: u32,
    },

    // --- Translations ---
    TranslationsGetPrefs,
    TranslationsSavePrefs {
        update: TranslationPrefsUpdate,
    },
    TranslationsListJobs,
    TranslationsCreateJob {
        req: CreateTranslationJobRequest,
    },
    TranslationsCancelJob {
        job_id: String,
    },
    TranslationsRetryJob {
        job_id: String,
    },
    TranslationsAudit,

    // --- Collections Mutation ---
    CreateCollection {
        space: MediaSpace,
        name: String,
    },
    AddToCollection {
        collection_id: i64,
        space: MediaSpace,
        entry_id: i64,
    },
    RemoveFromCollection {
        collection_id: i64,
        entry_id: i64,
    },
    DeleteCollection {
        collection_id: i64,
    },

    // --- Account Security ---
    ChangePassword {
        current_password: String,
        new_password: String,
    },
    SignOutAll,
    RevokeSession {
        session_id: i64,
    },
    ListApiKeys,
    CreateApiKey {
        name: String,
        scopes: Vec<ApiKeyScope>,
        allow_external: bool,
    },
    RevokeApiKey {
        key_id: i64,
    },
    ListSessions,

    // --- Admin Dashboard (6 Tabs) ---
    GetAdminOverview,
    GetAdminLibraries,
    CreateAdminLibrary {
        req: LibraryUpsertRequest,
    },
    ValidateAdminLibrary {
        req: PathValidationRequest,
    },
    UpdateAdminLibrary {
        library_id: i64,
        req: LibraryUpsertRequest,
    },
    DeleteAdminLibrary {
        library_id: i64,
    },
    PatchAdminLibraryOptions {
        library_id: i64,
        options: serde_json::Value,
    },
    TriggerLibraryScan {
        library_id: i64,
    },
    TriggerScanAll,
    CancelScan {
        library_id: Option<i64>,
    },
    GetAdminScans,
    GetAdminMetadataQueue,
    ApproveAdminMetadata {
        id: i64,
    },
    RejectAdminMetadata {
        id: i64,
    },
    GetAdminMetadataReview,
    DismissAdminMetadataReview {
        work_id: i64,
    },
    GetAdminMetadataLocks,
    UpdateAdminMetadataLocks {
        req: MetadataLocksUpdate,
    },
    StartAdminMetadataMatch {
        req: MetadataMatchRequest,
    },
    GetAdminUsers,
    CreateAdminUser {
        req: CreateUserRequest,
    },
    UpdateAdminUser {
        user_id: i64,
        req: UpdateUserRequest,
    },
    DeleteAdminUser {
        user_id: i64,
    },
    GetAdminAccessMatrix,
    GetAdminSessions,
    RevokeAdminSession {
        session_id: i64,
    },
    GetAdminApiKeys,
    RevokeAdminApiKey {
        key_id: i64,
    },
    RevokeAllExternalApiKeys,
    GetAdminTasks,
    UpdateAdminTask {
        task_id: i64,
        req: UpdateTaskRequest,
    },
    RunAdminTask {
        task_id: i64,
    },
    CancelAdminTask {
        task_id: i64,
    },
    GetAdminTaskRuns,
    GetAdminActivity {
        kind: Option<String>,
        level: Option<String>,
        cursor: Option<String>,
    },
    PruneAdminActivity {
        keep_days: i64,
    },
    GetAdminSettings,
    SaveAdminSettings {
        update: ServerSettingsUpdate,
    },
    ListAdminBackups,
    ExportAdminBackup,
    DownloadAdminBackup {
        file_name: String,
    },
    RestoreAdminBackup {
        file_name: String,
        confirm: bool,
    },
}
