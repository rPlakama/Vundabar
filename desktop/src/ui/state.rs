//! Client-side view state, navigation history, modal state, and reader prefs for `ShellView`.

use std::collections::HashSet;

use vundabar_types::{
    AccessMatrixDto, ActivityPageDto, AdminApiKeyDto, AdminOverview, AdminUserDto, AnnotationDto,
    Ao3KnownTagsResponse, Ao3SearchResponse, Ao3SessionStatus, Ao3TagSearchResponse,
    Ao3TagWorksResponse, Ao3WorkDetail, ApiKeyDto, ApiKeyScope, BackupInfoDto,
    BackupRestoreResponse, BookmarkDto, CollectionDetailDto, CollectionDto, IdentifyCandidate,
    LibraryDto, MediaSpace, MetadataLocksResponse, MetadataQueueResponse, PageManifestDto,
    PaletteScheme, PlaybackPreferencesDto, ReadChapterContent, ReadFacetsDto, ReadListDto,
    ReadSeriesDetail, ReadSeriesPage, ReadWorkDetail, ReadWorksPage, ScanProgressDto,
    ScheduledTaskDto, SearchResponse, ServerSettingsDto, SessionDto, TaskRunDto,
    TranslationAuditDto, TranslationJobDto, TranslationPrefsDto, WatchFacetsDto,
    WatchIdentifyCandidate, WatchItemDetail, WatchItemsPage, WatchListDto, WatchSeriesDetail,
    WatchSeriesSummary,
};

use crate::prefs::MpvPrefs;
use crate::ui::i18n::DesktopLocale;
use crate::ui::manga_layout::MangaReaderPrefs;
use crate::ui::novel_prefs::NovelReaderPrefs;
use crate::ui::route::Route;
use crate::ui::theme::ThemeMode;

/// Which destructive action a [`ModalState::Confirm`] executes when confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    DeleteCollection { collection_id: i64, is_read: bool },
    RevokeApiKey { key_id: i64 },
    RevokeSession { session_id: i64 },
    SignOutAll,
    DeleteAdminLibrary { library_id: i64 },
    DeleteAdminUser { user_id: i64 },
    RevokeAdminSession { session_id: i64 },
    RevokeAdminApiKey { key_id: i64 },
    RevokeAllExternalKeys,
    PurgeCache,
    ResetReadProgress { work_id: i64 },
    PruneActivity { keep_days: i64 },
    DisconnectAo3,
}

/// Active modal/overlay hosted by [`ShellView`].
#[derive(Debug, Clone)]
pub enum ModalState {
    None,
    MpvPlayback,
    KeyboardShortcuts,
    Confirm {
        title: String,
        body: String,
        confirm_label: String,
        action: ConfirmAction,
    },
    CreateCollection {
        space: MediaSpace,
    },
    AddToCollection {
        space: MediaSpace,
        entry_id: i64,
        title: String,
    },
    Identify {
        space: MediaSpace,
        is_series: bool,
        target_id: i64,
        initial_query: String,
    },
    Ao3Session {
        tab: usize, // 0=handoff, 1=cookies, 2=login
    },
    QueueTranslation {
        work_id: i64,
        work_title: String,
    },
    AnnotationEditor {
        work_id: i64,
        chapter_idx: i64,
        editing_id: Option<i64>,
        quote: String,
    },
    CreateApiKey,
    AdminLibrary {
        editing_id: Option<i64>,
        space: MediaSpace,
        kind: String,
        auto_match: bool,
        trickplay: bool,
    },
    AdminUser {
        editing_id: Option<i64>,
        is_admin: bool,
        disabled: bool,
    },
    AdminTaskEdit {
        task_id: i64,
        name: String,
        enabled: bool,
    },
    BackupRestore {
        file_name: String,
    },
}

/// Full client-side cache for active and recently visited routes.
#[derive(Debug, Default)]
pub struct ViewData {
    pub loading: bool,
    pub loading_more: bool,
    pub error: Option<String>,
    pub active_palette: Option<PaletteScheme>,
    pub modal: Option<ModalState>,
    pub nav_drawer_open: bool,

    // Search
    pub search_scope: String, // "all" | "watch" | "read"
    pub search_response: Option<SearchResponse>,

    // Watch
    pub watch_lib_tab_series: bool,
    pub watch_lib_sort: String,
    pub watch_lib_order: String,
    pub watch_lib_unwatched: bool,
    pub watch_lib_genre: Option<String>,
    pub watch_lib_year: Option<i32>,
    pub watch_lib_tag: Option<String>,
    pub watch_facets: Option<WatchFacetsDto>,
    pub watch_items_page: Option<WatchItemsPage>,
    pub watch_series_list: Vec<WatchSeriesSummary>,
    pub watch_item: Option<WatchItemDetail>,
    pub watch_series: Option<WatchSeriesDetail>,
    pub watch_series_season_idx: usize,
    pub watch_likes: Option<WatchListDto>,
    pub watch_history: Option<WatchListDto>,
    pub watch_collections: Vec<CollectionDto>,
    pub watch_collection_detail: Option<CollectionDetailDto>,
    pub watch_playback_prefs: PlaybackPreferencesDto,

    // Read
    pub read_lib_tab_series: bool,
    pub read_lib_sort: String,
    pub read_lib_order: String,
    pub read_lib_unread: bool,
    pub read_lib_tag: Option<String>,
    pub read_lib_kind: Option<String>,
    pub read_facets: Option<ReadFacetsDto>,
    pub read_works_page: Option<ReadWorksPage>,
    pub read_series_page: Option<ReadSeriesPage>,
    pub read_work: Option<ReadWorkDetail>,
    pub read_series: Option<ReadSeriesDetail>,
    pub read_series_selected: HashSet<i64>,
    pub read_likes: Option<ReadListDto>,
    pub read_history: Option<ReadListDto>,
    pub read_collections: Vec<CollectionDto>,
    pub read_collection_detail: Option<CollectionDetailDto>,

    // Identify candidates
    pub identify_loading: bool,
    pub identify_read_results: Vec<IdentifyCandidate>,
    pub identify_watch_results: Vec<WatchIdentifyCandidate>,
    pub identify_error: Option<String>,

    // AO3 Extended
    pub ao3_session: Option<Ao3SessionStatus>,
    pub ao3_rating_filter: String,
    pub ao3_sort_filter: String,
    pub ao3_page: u32,
    pub ao3_results: Option<Ao3SearchResponse>,
    pub ao3_work_detail: Option<Ao3WorkDetail>,
    pub ao3_known_tags: Option<Ao3KnownTagsResponse>,
    pub ao3_tag_search: Option<Ao3TagSearchResponse>,
    pub ao3_tag_works: Option<Ao3TagWorksResponse>,
    pub ao3_tag_page: u32,
    pub ao3_autocomplete: Vec<String>,
    pub ao3_disabled_notice: Option<String>,

    // Translations
    pub tr_prefs: Option<TranslationPrefsDto>,
    pub tr_jobs: Vec<TranslationJobDto>,
    pub tr_audit: Vec<TranslationAuditDto>,

    // Readers (Android parity)
    pub reader_hud_hidden: bool,
    pub reader_drawer_tab: usize, // 0=TOC, 1=Bookmarks, 2=Annotations
    pub reader_show_drawer: bool,
    pub reader_show_settings: bool,
    pub reader_show_search: bool,
    pub reader_show_original: bool,
    pub reader_search_query: String,
    pub reader_search_match_idx: usize,
    pub novel_prefs: NovelReaderPrefs,
    pub novel_page_idx: usize,
    pub novel_work: Option<ReadWorkDetail>,
    pub novel_chapter: Option<ReadChapterContent>,
    pub novel_bookmarks: Vec<BookmarkDto>,
    pub novel_annotations: Vec<AnnotationDto>,
    pub manga_prefs: MangaReaderPrefs,
    pub manga_work: Option<ReadWorkDetail>,
    pub manga_manifest: Option<PageManifestDto>,
    pub manga_bookmarks: Vec<BookmarkDto>,
    pub manga_pan_x: f32,
    pub manga_pan_y: f32,

    // Split dropdown menus open state
    pub primary_menu_open: bool,
    pub like_menu_open: bool,

    // Settings / Account / API key create state
    pub mpv_prefs: MpvPrefs,
    pub api_keys: Vec<ApiKeyDto>,
    pub created_api_key_token: Option<String>,
    pub new_key_scopes: HashSet<ApiKeyScope>,
    pub new_key_allow_external: bool,
    pub sessions: Vec<SessionDto>,

    // Admin (6 tabs)
    pub admin_overview: Option<AdminOverview>,
    pub admin_libraries: Vec<LibraryDto>,
    pub admin_scans: Vec<ScanProgressDto>,
    pub admin_validation_msg: Option<String>,
    pub admin_metadata_queue: Option<MetadataQueueResponse>,
    pub admin_metadata_review: Option<serde_json::Value>,
    pub admin_metadata_locks: Option<MetadataLocksResponse>,
    pub admin_users: Vec<AdminUserDto>,
    pub admin_access_matrix: Option<AccessMatrixDto>,
    pub admin_sessions: Vec<SessionDto>,
    pub admin_api_keys: Vec<AdminApiKeyDto>,
    pub admin_tasks: Vec<ScheduledTaskDto>,
    pub admin_task_runs: Vec<TaskRunDto>,
    pub admin_activity: Option<ActivityPageDto>,
    pub admin_activity_level: Option<String>,
    pub admin_activity_kind: Option<String>,
    pub admin_settings: Option<ServerSettingsDto>,
    pub admin_backups: Vec<BackupInfoDto>,
    pub admin_restore_preview: Option<BackupRestoreResponse>,
}

/// Top-level navigation + theme + locale state owned by [`crate::ui::shell::ShellView`].
pub struct NavState {
    pub route: Route,
    pub history: Vec<Route>,
    pub theme_mode: ThemeMode,
    pub locale: DesktopLocale,
    pub data: ViewData,
}

impl Default for NavState {
    fn default() -> Self {
        let mut default_scopes = HashSet::new();
        default_scopes.insert(ApiKeyScope::ReadWatch);
        default_scopes.insert(ApiKeyScope::ReadRead);
        default_scopes.insert(ApiKeyScope::WriteProgress);
        Self {
            route: Route::WatchHome,
            history: Vec::new(),
            theme_mode: ThemeMode::Dark,
            locale: DesktopLocale::En,
            data: ViewData {
                search_scope: "all".to_owned(),
                watch_lib_sort: "title".to_owned(),
                watch_lib_order: "asc".to_owned(),
                read_lib_sort: "title".to_owned(),
                read_lib_order: "asc".to_owned(),
                ao3_page: 1,
                ao3_tag_page: 1,
                new_key_scopes: default_scopes,
                ..Default::default()
            },
        }
    }
}
