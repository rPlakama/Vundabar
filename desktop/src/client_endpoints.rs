//! Extended `/api/v1/*` endpoint methods on [`VundabarClient`].
//!
//! Covers Search, Watch catalog/detail/playback/lists, Read catalog/detail/
//! readers/lists/AO3, Collections, Account API keys/sessions, and Admin.

use vundabar_types::{
    AdminOverview, AdminUserDto, Ao3ImportRequest, Ao3ImportResponse, Ao3SearchResponse,
    ApiKeyDto, ApiKeyScope, CollectionDetailDto, CollectionDto, CollectionItemsRequest,
    CreateApiKeyRequest, CreateCollectionRequest, CreatedApiKeyResponse, FavoriteRequest,
    LibraryDto, LikeRequest, MediaSpace, OkResponse, PageManifestDto, PlaybackInfo,
    PlaybackInfoRequest, PlayedRequest, ReadChapterContent, ReadListDto, ReadProgressUpdate,
    ReadSeriesDetail, ReadSeriesPage, ReadWorkDetail, ReadWorksPage, ScanAccepted,
    ScheduledTaskDto, SearchResponse, SessionDto, WatchItemDetail, WatchItemsPage, WatchListDto,
    WatchProgressUpdate, WatchSeriesDetail, WatchSeriesSummary,
};

use crate::client::{ApiClientError, VundabarClient, encode_query_component};

impl VundabarClient {
    // -----------------------------------------------------------------------
    // Universal Search
    // -----------------------------------------------------------------------

    /// `GET /api/v1/search?space=all&q=...&limit=...`
    pub async fn search(&self, query: &str, limit: u32) -> Result<SearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        let path = format!("/api/v1/search?space=all&q={q}&limit={limit}");
        self.get_json(&path, true).await
    }

    // -----------------------------------------------------------------------
    // Watch Space
    // -----------------------------------------------------------------------

    /// `GET /api/v1/watch/libraries/:id/items`
    pub async fn watch_library_items(
        &self,
        library_id: i64,
        sort: Option<&str>,
        unwatched: Option<bool>,
        cursor: Option<&str>,
    ) -> Result<WatchItemsPage, ApiClientError> {
        let mut params = vec!["limit=48".to_owned()];
        if let Some(s) = sort.filter(|v| !v.is_empty()) {
            params.push(format!("sort={}", encode_query_component(s)));
        }
        if unwatched == Some(true) {
            params.push("unwatched=true".to_owned());
        }
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            params.push(format!("cursor={}", encode_query_component(c)));
        }
        let path = format!("/api/v1/watch/libraries/{library_id}/items?{}", params.join("&"));
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/watch/libraries/:id/series`
    pub async fn watch_library_series(
        &self,
        library_id: i64,
    ) -> Result<Vec<WatchSeriesSummary>, ApiClientError> {
        let path = format!("/api/v1/watch/libraries/{library_id}/series");
        let val: serde_json::Value = self.get_json(&path, true).await?;
        if let Some(arr) = val.get("series") {
            serde_json::from_value(arr.clone()).map_err(|e| ApiClientError::Decode(e.to_string()))
        } else {
            serde_json::from_value(val).map_err(|e| ApiClientError::Decode(e.to_string()))
        }
    }

    /// `GET /api/v1/watch/items/:id`
    pub async fn watch_item_detail(&self, item_id: i64) -> Result<WatchItemDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/watch/items/{item_id}"), true)
            .await
    }

    /// `GET /api/v1/watch/series/:id`
    pub async fn watch_series_detail(
        &self,
        series_id: i64,
    ) -> Result<WatchSeriesDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/watch/series/{series_id}"), true)
            .await
    }

    /// `POST /api/v1/watch/items/:id/favorite`
    pub async fn watch_set_favorite(
        &self,
        item_id: i64,
        favorite: bool,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(
            &format!("/api/v1/watch/items/{item_id}/favorite"),
            &FavoriteRequest { favorite },
        )
        .await
    }

    /// `POST /api/v1/watch/items/:id/played`
    pub async fn watch_set_played(
        &self,
        item_id: i64,
        watched: bool,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(
            &format!("/api/v1/watch/items/{item_id}/played"),
            &PlayedRequest { watched },
        )
        .await
    }

    /// `POST /api/v1/watch/items/:id/progress`
    pub async fn watch_update_progress(
        &self,
        item_id: i64,
        update: &WatchProgressUpdate,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(&format!("/api/v1/watch/items/{item_id}/progress"), update)
            .await
    }

    /// `POST /api/v1/watch/items/:id/playback-info` (desktop native mpv profile).
    pub async fn watch_playback_info(&self, item_id: i64) -> Result<PlaybackInfo, ApiClientError> {
        let req = PlaybackInfoRequest {
            supported_video_codecs: Some(vec![
                "h264".into(),
                "hevc".into(),
                "av1".into(),
                "vp9".into(),
            ]),
            supported_audio_codecs: Some(vec![
                "aac".into(),
                "opus".into(),
                "flac".into(),
                "ac3".into(),
                "eac3".into(),
                "truehd".into(),
                "dts".into(),
                "dts_hd_ma".into(),
            ]),
            supported_containers: Some(vec!["mkv".into(), "mp4".into(), "webm".into()]),
            supported_hdr_formats: Some(vec!["hdr10".into(), "hlg".into(), "dovi".into()]),
            ..Default::default()
        };
        self.post_json(&format!("/api/v1/watch/items/{item_id}/playback-info"), &req)
            .await
    }

    /// `GET /api/v1/watch/likes`
    pub async fn watch_likes(&self) -> Result<WatchListDto, ApiClientError> {
        self.get_json("/api/v1/watch/likes?limit=100", true).await
    }

    /// `GET /api/v1/watch/history`
    pub async fn watch_history(&self) -> Result<WatchListDto, ApiClientError> {
        self.get_json("/api/v1/watch/history?limit=100", true).await
    }

    // -----------------------------------------------------------------------
    // Read Space
    // -----------------------------------------------------------------------

    /// `GET /api/v1/read/libraries/:id/works`
    pub async fn read_library_works(
        &self,
        library_id: i64,
        sort: Option<&str>,
        unread: Option<bool>,
        cursor: Option<&str>,
    ) -> Result<ReadWorksPage, ApiClientError> {
        let mut params = vec!["limit=48".to_owned()];
        if let Some(s) = sort.filter(|v| !v.is_empty()) {
            params.push(format!("sort={}", encode_query_component(s)));
        }
        if unread == Some(true) {
            params.push("unread=true".to_owned());
        }
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            params.push(format!("cursor={}", encode_query_component(c)));
        }
        let path = format!("/api/v1/read/libraries/{library_id}/works?{}", params.join("&"));
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/read/libraries/:id/series`
    pub async fn read_library_series(
        &self,
        library_id: i64,
    ) -> Result<ReadSeriesPage, ApiClientError> {
        self.get_json(&format!("/api/v1/read/libraries/{library_id}/series"), true)
            .await
    }

    /// `GET /api/v1/read/works/:id`
    pub async fn read_work_detail(&self, work_id: i64) -> Result<ReadWorkDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}"), true)
            .await
    }

    /// `GET /api/v1/read/series/:id`
    pub async fn read_series_detail(
        &self,
        series_id: i64,
    ) -> Result<ReadSeriesDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/read/series/{series_id}"), true)
            .await
    }

    /// `GET /api/v1/read/works/:id/pages`
    pub async fn read_pages_manifest(
        &self,
        work_id: i64,
    ) -> Result<PageManifestDto, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}/pages"), true)
            .await
    }

    /// `GET /api/v1/read/works/:id/chapters/:idx`
    pub async fn read_chapter(
        &self,
        work_id: i64,
        chapter_idx: i64,
        original: bool,
    ) -> Result<ReadChapterContent, ApiClientError> {
        let suffix = if original { "?original=1" } else { "" };
        self.get_json(
            &format!("/api/v1/read/works/{work_id}/chapters/{chapter_idx}{suffix}"),
            true,
        )
        .await
    }

    /// `POST /api/v1/read/works/:id/like`
    pub async fn read_set_like(
        &self,
        work_id: i64,
        liked: bool,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(
            &format!("/api/v1/read/works/{work_id}/like"),
            &LikeRequest { liked },
        )
        .await
    }

    /// `POST /api/v1/read/works/:id/progress`
    pub async fn read_update_progress(
        &self,
        work_id: i64,
        update: &ReadProgressUpdate,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(&format!("/api/v1/read/works/{work_id}/progress"), update)
            .await
    }

    /// `GET /api/v1/read/likes`
    pub async fn read_likes(&self) -> Result<ReadListDto, ApiClientError> {
        self.get_json("/api/v1/read/likes?limit=100", true).await
    }

    /// `GET /api/v1/read/history`
    pub async fn read_history(&self) -> Result<ReadListDto, ApiClientError> {
        self.get_json("/api/v1/read/history?limit=100", true).await
    }

    /// `GET /api/v1/read/ao3/search`
    pub async fn ao3_search(
        &self,
        query: &str,
        page: u32,
    ) -> Result<Ao3SearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        self.get_json(&format!("/api/v1/read/ao3/search?q={q}&page={page}"), true)
            .await
    }

    /// `POST /api/v1/read/ao3/works/:id/import`
    pub async fn ao3_import(&self, ao3_work_id: i64) -> Result<Ao3ImportResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/read/ao3/works/{ao3_work_id}/import"),
            &Ao3ImportRequest {
                target_language: None,
            },
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Collections (Watch & Read)
    // -----------------------------------------------------------------------

    /// `GET /api/v1/collections?space=...`
    pub async fn list_collections(
        &self,
        space: MediaSpace,
    ) -> Result<Vec<CollectionDto>, ApiClientError> {
        let path = format!("/api/v1/collections?space={}", space.as_str());
        let val: serde_json::Value = self.get_json(&path, true).await?;
        if let Some(arr) = val.get("collections") {
            serde_json::from_value(arr.clone()).map_err(|e| ApiClientError::Decode(e.to_string()))
        } else {
            serde_json::from_value(val).map_err(|e| ApiClientError::Decode(e.to_string()))
        }
    }

    /// `GET /api/v1/collections/:id`
    pub async fn collection_detail(
        &self,
        collection_id: i64,
    ) -> Result<CollectionDetailDto, ApiClientError> {
        self.get_json(&format!("/api/v1/collections/{collection_id}"), true)
            .await
    }

    /// `POST /api/v1/collections`
    pub async fn create_collection(
        &self,
        space: MediaSpace,
        name: &str,
    ) -> Result<CollectionDto, ApiClientError> {
        self.post_json(
            "/api/v1/collections",
            &CreateCollectionRequest {
                space,
                name: name.to_owned(),
            },
        )
        .await
    }

    /// `POST /api/v1/collections/:id/items`
    pub async fn add_to_collection(
        &self,
        collection_id: i64,
        space: MediaSpace,
        entry_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/collections/{collection_id}/items"),
            &CollectionItemsRequest { space, entry_id },
        )
        .await
    }

    /// `DELETE /api/v1/collections/:id`
    pub async fn delete_collection(&self, collection_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/collections/{collection_id}"))
            .await
    }

    // -----------------------------------------------------------------------
    // Account & Admin
    // -----------------------------------------------------------------------

    /// `GET /api/v1/auth/api-keys`
    pub async fn list_api_keys(&self) -> Result<Vec<ApiKeyDto>, ApiClientError> {
        self.get_json("/api/v1/auth/api-keys", true).await
    }

    /// `POST /api/v1/auth/api-keys`
    pub async fn create_api_key(
        &self,
        name: &str,
    ) -> Result<CreatedApiKeyResponse, ApiClientError> {
        self.post_json(
            "/api/v1/auth/api-keys",
            &CreateApiKeyRequest {
                name: name.to_owned(),
                scopes: vec![
                    ApiKeyScope::ReadWatch,
                    ApiKeyScope::ReadRead,
                    ApiKeyScope::WriteProgress,
                ],
                allow_external: false,
            },
        )
        .await
    }

    /// `DELETE /api/v1/auth/api-keys/:id`
    pub async fn revoke_api_key(&self, key_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/auth/api-keys/{key_id}"))
            .await
    }

    /// `GET /api/v1/auth/sessions`
    pub async fn list_sessions(&self) -> Result<Vec<SessionDto>, ApiClientError> {
        self.get_json("/api/v1/auth/sessions", true).await
    }

    /// `GET /api/v1/admin/overview`
    pub async fn admin_overview(&self) -> Result<AdminOverview, ApiClientError> {
        self.get_json("/api/v1/admin/overview", true).await
    }

    /// `GET /api/v1/admin/libraries`
    pub async fn admin_libraries(&self) -> Result<Vec<LibraryDto>, ApiClientError> {
        self.get_json("/api/v1/admin/libraries", true).await
    }

    /// `POST /api/v1/admin/libraries/:id/scan`
    pub async fn admin_trigger_scan(&self, library_id: i64) -> Result<ScanAccepted, ApiClientError> {
        self.post_json(
            &format!("/api/v1/admin/libraries/{library_id}/scan"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `GET /api/v1/admin/users`
    pub async fn admin_users(&self) -> Result<Vec<AdminUserDto>, ApiClientError> {
        self.get_json("/api/v1/admin/users", true).await
    }

    /// `GET /api/v1/admin/tasks`
    pub async fn admin_tasks(&self) -> Result<Vec<ScheduledTaskDto>, ApiClientError> {
        self.get_json("/api/v1/admin/tasks", true).await
    }
}
