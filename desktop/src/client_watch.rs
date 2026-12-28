//! Watch Space, Universal Search, Collections, and Playback HTTP endpoints.

use vundabar_types::{
    CollectionDetailDto, CollectionDto, CollectionItemsRequest, CreateCollectionRequest,
    FavoriteRequest, MediaSpace, OkResponse, PlaybackInfo, PlaybackInfoRequest,
    PlaybackPreferencesDto, PlayedRequest, SearchResponse, WatchApplyIdentifyRequest,
    WatchApplyIdentifyResponse, WatchFacetsDto, WatchIdentifySearchResponse, WatchItemDetail,
    WatchItemsPage, WatchItemsQuery, WatchListDto, WatchProgressUpdate, WatchSeriesDetail,
    WatchSeriesSummary,
};

use crate::client::{ApiClientError, VundabarClient, encode_query_component};

impl VundabarClient {
    // -----------------------------------------------------------------------
    // Scoped & Universal Search
    // -----------------------------------------------------------------------

    /// `GET /api/v1/search?space={all|watch|read}&q=...&limit=...`
    pub async fn search_scoped(
        &self,
        space: &str,
        query: &str,
        limit: u32,
    ) -> Result<SearchResponse, ApiClientError> {
        let sp = encode_query_component(space);
        let q = encode_query_component(query);
        let path = format!("/api/v1/search?space={sp}&q={q}&limit={limit}");
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/search?space=all&q=...&limit=...`
    pub async fn search(&self, query: &str, limit: u32) -> Result<SearchResponse, ApiClientError> {
        self.search_scoped("all", query, limit).await
    }

    // -----------------------------------------------------------------------
    // Watch Catalog & Facets
    // -----------------------------------------------------------------------

    /// `GET /api/v1/watch/libraries/{id}/facets`
    pub async fn watch_library_facets(
        &self,
        library_id: i64,
    ) -> Result<WatchFacetsDto, ApiClientError> {
        self.get_json(
            &format!("/api/v1/watch/libraries/{library_id}/facets"),
            true,
        )
        .await
    }

    /// `GET /api/v1/watch/libraries/{id}/items`
    pub async fn watch_library_items(
        &self,
        library_id: i64,
        query: &WatchItemsQuery,
    ) -> Result<WatchItemsPage, ApiClientError> {
        let mut params = vec![format!("limit={}", query.limit.unwrap_or(48))];
        if let Some(ref s) = query.sort
            && !s.is_empty()
        {
            params.push(format!("sort={}", encode_query_component(s)));
        }
        if let Some(ref o) = query.order
            && !o.is_empty()
        {
            params.push(format!("order={}", encode_query_component(o)));
        }
        if query.unwatched == Some(true) {
            params.push("unwatched=true".to_owned());
        }
        if let Some(ref g) = query.genre
            && !g.is_empty()
        {
            params.push(format!("genre={}", encode_query_component(g)));
        }
        if let Some(y) = query.year {
            params.push(format!("year={y}"));
        }
        if let Some(ref st) = query.studio
            && !st.is_empty()
        {
            params.push(format!("studio={}", encode_query_component(st)));
        }
        if let Some(ref p) = query.person
            && !p.is_empty()
        {
            params.push(format!("person={}", encode_query_component(p)));
        }
        if let Some(ref tg) = query.tag
            && !tg.is_empty()
        {
            params.push(format!("tag={}", encode_query_component(tg)));
        }
        if let Some(ref c) = query.cursor
            && !c.is_empty()
        {
            params.push(format!("cursor={}", encode_query_component(c)));
        }
        let path = format!(
            "/api/v1/watch/libraries/{library_id}/items?{}",
            params.join("&")
        );
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/watch/libraries/{id}/series`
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

    /// `GET /api/v1/watch/items/{id}`
    pub async fn watch_item_detail(&self, item_id: i64) -> Result<WatchItemDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/watch/items/{item_id}"), true)
            .await
    }

    /// `GET /api/v1/watch/series/{id}`
    pub async fn watch_series_detail(
        &self,
        series_id: i64,
    ) -> Result<WatchSeriesDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/watch/series/{series_id}"), true)
            .await
    }

    /// `POST /api/v1/watch/items/{id}/favorite`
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

    /// `POST /api/v1/watch/series/{id}/favorite`
    pub async fn watch_set_series_favorite(
        &self,
        series_id: i64,
        favorite: bool,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(
            &format!("/api/v1/watch/series/{series_id}/favorite"),
            &FavoriteRequest { favorite },
        )
        .await
    }

    /// `POST /api/v1/watch/items/{id}/played`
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

    /// `POST /api/v1/watch/items/{id}/progress`
    pub async fn watch_update_progress(
        &self,
        item_id: i64,
        update: &WatchProgressUpdate,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(&format!("/api/v1/watch/items/{item_id}/progress"), update)
            .await
    }

    /// `POST /api/v1/watch/items/{id}/playback-info` (desktop native `mpv` profile).
    pub async fn watch_playback_info(
        &self,
        item_id: i64,
        audio_stream_index: Option<i32>,
        subtitle_stream_index: Option<i32>,
        force_transcode: bool,
        prefs: Option<&PlaybackPreferencesDto>,
    ) -> Result<PlaybackInfo, ApiClientError> {
        let req = PlaybackInfoRequest {
            audio_stream_index,
            subtitle_stream_index,
            force_transcode: force_transcode.then_some(true),
            preferred_audio_language: prefs.and_then(|p| p.audio_language.clone()),
            preferred_subtitle_language: prefs.and_then(|p| p.subtitle_language.clone()),
            subtitle_mode: prefs.map(|p| p.subtitle_mode),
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
            supports_multi_audio_direct: Some(true),
            device_class: Some("desktop".into()),
            ..Default::default()
        };
        self.post_json(
            &format!("/api/v1/watch/items/{item_id}/playback-info"),
            &req,
        )
        .await
    }

    /// `GET /api/v1/watch/playback/preferences`
    pub async fn watch_get_playback_prefs(&self) -> Result<PlaybackPreferencesDto, ApiClientError> {
        self.get_json("/api/v1/watch/playback/preferences", true)
            .await
    }

    /// `PUT /api/v1/watch/playback/preferences`
    pub async fn watch_put_playback_prefs(
        &self,
        prefs: &PlaybackPreferencesDto,
    ) -> Result<PlaybackPreferencesDto, ApiClientError> {
        self.put_json("/api/v1/watch/playback/preferences", prefs)
            .await
    }

    /// `GET /api/v1/watch/likes`
    pub async fn watch_likes(&self, cursor: Option<&str>) -> Result<WatchListDto, ApiClientError> {
        let mut path = "/api/v1/watch/likes?limit=100".to_owned();
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            path.push_str(&format!("&cursor={}", encode_query_component(c)));
        }
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/watch/history`
    pub async fn watch_history(
        &self,
        cursor: Option<&str>,
    ) -> Result<WatchListDto, ApiClientError> {
        let mut path = "/api/v1/watch/history?limit=100".to_owned();
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            path.push_str(&format!("&cursor={}", encode_query_component(c)));
        }
        self.get_json(&path, true).await
    }

    // -----------------------------------------------------------------------
    // Watch Identify
    // -----------------------------------------------------------------------

    /// `GET /api/v1/watch/items/{id}/identify?q=...`
    pub async fn watch_item_identify(
        &self,
        item_id: i64,
        query: &str,
    ) -> Result<WatchIdentifySearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        self.get_json(
            &format!("/api/v1/watch/items/{item_id}/identify?q={q}"),
            true,
        )
        .await
    }

    /// `POST /api/v1/watch/items/{id}/identify/apply`
    pub async fn watch_item_identify_apply(
        &self,
        item_id: i64,
        req: &WatchApplyIdentifyRequest,
    ) -> Result<WatchApplyIdentifyResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/watch/items/{item_id}/identify/apply"),
            req,
        )
        .await
    }

    /// `GET /api/v1/watch/series/{id}/identify?q=...`
    pub async fn watch_series_identify(
        &self,
        series_id: i64,
        query: &str,
    ) -> Result<WatchIdentifySearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        self.get_json(
            &format!("/api/v1/watch/series/{series_id}/identify?q={q}"),
            true,
        )
        .await
    }

    /// `POST /api/v1/watch/series/{id}/identify/apply`
    pub async fn watch_series_identify_apply(
        &self,
        series_id: i64,
        req: &WatchApplyIdentifyRequest,
    ) -> Result<WatchApplyIdentifyResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/watch/series/{series_id}/identify/apply"),
            req,
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Shared Collections (Watch & Read)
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

    /// `GET /api/v1/collections/{id}`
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

    /// `POST /api/v1/collections/{id}/items`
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

    /// `DELETE /api/v1/collections/{id}/items/{entry_id}`
    pub async fn remove_from_collection(
        &self,
        collection_id: i64,
        entry_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!(
            "/api/v1/collections/{collection_id}/items/{entry_id}"
        ))
        .await
    }

    /// `DELETE /api/v1/collections/{id}`
    pub async fn delete_collection(
        &self,
        collection_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/collections/{collection_id}"))
            .await
    }
}
