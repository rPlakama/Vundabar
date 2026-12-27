//! Client-side view state, navigation history, and reader preferences for `ShellView`.

use vundabar_types::{
    AdminOverview, AdminUserDto, Ao3SearchResponse, ApiKeyDto, CollectionDetailDto, CollectionDto,
    LibraryDto, PageManifestDto, PaletteScheme, ReadChapterContent, ReadListDto, ReadSeriesDetail,
    ReadSeriesPage, ReadWorkDetail, ReadWorksPage, ScheduledTaskDto, SearchResponse, SessionDto,
    WatchItemDetail, WatchItemsPage, WatchListDto, WatchSeriesDetail, WatchSeriesSummary,
};

use crate::ui::route::Route;
use crate::ui::theme::ThemeMode;

/// Reading surface preset for the native GPUI Novel Reader (1:1 with Web & Android).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderSurfacePreset {
    #[default]
    AppTheme,
    WarmPaper,
    Sepia,
    SoftSage,
    DeepSlate,
    OledBlack,
}

impl ReaderSurfacePreset {
    pub const ALL: [Self; 6] = [
        Self::AppTheme,
        Self::WarmPaper,
        Self::Sepia,
        Self::SoftSage,
        Self::DeepSlate,
        Self::OledBlack,
    ];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::AppTheme => "App theme",
            Self::WarmPaper => "Warm Paper",
            Self::Sepia => "Sepia",
            Self::SoftSage => "Soft Sage",
            Self::DeepSlate => "Deep Slate",
            Self::OledBlack => "OLED Black",
        }
    }

    #[must_use]
    pub fn colors(self) -> Option<(u32, u32)> {
        match self {
            Self::AppTheme => None,
            Self::WarmPaper => Some((0xF9F5EB, 0x241E16)),
            Self::Sepia => Some((0xF1E5CD, 0x352718)),
            Self::SoftSage => Some((0xEBF1EA, 0x1D2A21)),
            Self::DeepSlate => Some((0x181D24, 0xDDE4EE)),
            Self::OledBlack => Some((0x000000, 0xE6E6E6)),
        }
    }
}

/// Novel reader typography & layout settings.
#[derive(Debug, Clone, Copy)]
pub struct NovelPrefs {
    pub preset: ReaderSurfacePreset,
    pub font_size: f32,
    pub line_height: f32,
    pub max_width_px: f32,
}

impl Default for NovelPrefs {
    fn default() -> Self {
        Self {
            preset: ReaderSurfacePreset::AppTheme,
            font_size: 18.0,
            line_height: 1.65,
            max_width_px: 720.0,
        }
    }
}

/// Full client-side cache for the currently active route.
#[derive(Debug, Default)]
pub struct ViewData {
    pub loading: bool,
    pub error: Option<String>,
    pub active_palette: Option<PaletteScheme>,

    // Watch
    pub watch_lib_tab_series: bool,
    pub watch_lib_sort: String,
    pub watch_lib_unwatched: bool,
    pub watch_items_page: Option<WatchItemsPage>,
    pub watch_series_list: Vec<WatchSeriesSummary>,
    pub watch_item: Option<WatchItemDetail>,
    pub watch_series: Option<WatchSeriesDetail>,
    pub watch_series_season_idx: usize,
    pub watch_likes: Option<WatchListDto>,
    pub watch_history: Option<WatchListDto>,
    pub watch_collections: Vec<CollectionDto>,
    pub watch_collection_detail: Option<CollectionDetailDto>,

    // Read
    pub read_lib_tab_series: bool,
    pub read_lib_sort: String,
    pub read_lib_unread: bool,
    pub read_works_page: Option<ReadWorksPage>,
    pub read_series_page: Option<ReadSeriesPage>,
    pub read_work: Option<ReadWorkDetail>,
    pub read_series: Option<ReadSeriesDetail>,
    pub read_likes: Option<ReadListDto>,
    pub read_history: Option<ReadListDto>,
    pub read_collections: Vec<CollectionDto>,
    pub read_collection_detail: Option<CollectionDetailDto>,
    pub ao3_results: Option<Ao3SearchResponse>,

    // Readers
    pub reader_hud_hidden: bool,
    pub reader_show_toc: bool,
    pub reader_show_settings: bool,
    pub reader_show_original: bool,
    pub novel_prefs: NovelPrefs,
    pub novel_work: Option<ReadWorkDetail>,
    pub novel_chapter: Option<ReadChapterContent>,
    pub manga_work: Option<ReadWorkDetail>,
    pub manga_manifest: Option<PageManifestDto>,
    pub manga_webtoon: bool,
    pub manga_zoom: f32,

    // Split dropdown menus open state
    pub primary_menu_open: bool,
    pub like_menu_open: bool,

    // Search
    pub search_response: Option<SearchResponse>,

    // Account & Admin
    pub api_keys: Vec<ApiKeyDto>,
    pub created_api_key_token: Option<String>,
    pub sessions: Vec<SessionDto>,
    pub admin_overview: Option<AdminOverview>,
    pub admin_libraries: Vec<LibraryDto>,
    pub admin_users: Vec<AdminUserDto>,
    pub admin_tasks: Vec<ScheduledTaskDto>,
}

/// Top-level navigation + theme state owned by [`crate::ui::shell::ShellView`].
pub struct NavState {
    pub route: Route,
    pub history: Vec<Route>,
    pub theme_mode: ThemeMode,
    pub data: ViewData,
}

impl Default for NavState {
    fn default() -> Self {
        Self {
            route: Route::WatchHome,
            history: Vec::new(),
            theme_mode: ThemeMode::Dark,
            data: ViewData {
                manga_zoom: 1.0,
                watch_lib_sort: "title".to_owned(),
                read_lib_sort: "title".to_owned(),
                ..Default::default()
            },
        }
    }
}
