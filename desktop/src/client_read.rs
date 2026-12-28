//! Read Space, Bookmarks, Annotations, Identify, AO3 Extended, and Translations HTTP endpoints.

use vundabar_types::{
    AnnotationDto, Ao3AutocompleteResponse, Ao3HandoffRequest, Ao3ImportRequest, Ao3ImportResponse,
    Ao3KnownTagsResponse, Ao3LoginRequest, Ao3PingResponse, Ao3SearchQuery, Ao3SearchResponse,
    Ao3SessionStatus, Ao3TagSearchResponse, Ao3TagWorksResponse, Ao3TokenResponse, Ao3WorkDetail,
    ApplyIdentifyRequest, ApplyIdentifyResponse, BookmarkDto, CreateAnnotationRequest,
    CreateBookmarkRequest, CreateTranslationJobRequest, IdentifySearchResponse, LikeRequest,
    NeighborsDto, OkResponse, PageManifestDto, ReadChapterContent, ReadFacetsDto, ReadListDto,
    ReadProgressUpdate, ReadSeriesDetail, ReadSeriesPage, ReadWorkDetail, ReadWorksPage,
    ReadWorksQuery, TranslationAuditDto, TranslationJobDto, TranslationPrefsDto,
    TranslationPrefsUpdate, UpdateAnnotationRequest,
};

use crate::client::{ApiClientError, VundabarClient, encode_query_component};

impl VundabarClient {
    // -----------------------------------------------------------------------
    // Read Catalog, Facets, Progress & Readers
    // -----------------------------------------------------------------------

    /// `GET /api/v1/read/libraries/{id}/facets`
    pub async fn read_library_facets(
        &self,
        library_id: i64,
    ) -> Result<ReadFacetsDto, ApiClientError> {
        self.get_json(&format!("/api/v1/read/libraries/{library_id}/facets"), true)
            .await
    }

    /// `GET /api/v1/read/libraries/{id}/works`
    pub async fn read_library_works(
        &self,
        library_id: i64,
        query: &ReadWorksQuery,
    ) -> Result<ReadWorksPage, ApiClientError> {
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
        if query.unread == Some(true) {
            params.push("unread=true".to_owned());
        }
        if let Some(ref tg) = query.tag
            && !tg.is_empty()
        {
            params.push(format!("tag={}", encode_query_component(tg)));
        }
        if let Some(ref a) = query.author
            && !a.is_empty()
        {
            params.push(format!("author={}", encode_query_component(a)));
        }
        if let Some(ref k) = query.kind
            && !k.is_empty()
        {
            params.push(format!("kind={}", encode_query_component(k)));
        }
        if let Some(ref c) = query.cursor
            && !c.is_empty()
        {
            params.push(format!("cursor={}", encode_query_component(c)));
        }
        let path = format!(
            "/api/v1/read/libraries/{library_id}/works?{}",
            params.join("&")
        );
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/read/libraries/{id}/series`
    pub async fn read_library_series(
        &self,
        library_id: i64,
    ) -> Result<ReadSeriesPage, ApiClientError> {
        self.get_json(&format!("/api/v1/read/libraries/{library_id}/series"), true)
            .await
    }

    /// `GET /api/v1/read/works/{id}`
    pub async fn read_work_detail(&self, work_id: i64) -> Result<ReadWorkDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}"), true)
            .await
    }

    /// `GET /api/v1/read/works/{id}/neighbors`
    pub async fn read_work_neighbors(&self, work_id: i64) -> Result<NeighborsDto, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}/neighbors"), true)
            .await
    }

    /// `GET /api/v1/read/series/{id}`
    pub async fn read_series_detail(
        &self,
        series_id: i64,
    ) -> Result<ReadSeriesDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/read/series/{series_id}"), true)
            .await
    }

    /// `GET /api/v1/read/works/{id}/pages`
    pub async fn read_pages_manifest(
        &self,
        work_id: i64,
    ) -> Result<PageManifestDto, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}/pages"), true)
            .await
    }

    /// `GET /api/v1/read/works/{id}/chapters/{idx}`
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

    /// `POST /api/v1/read/works/{id}/like`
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

    /// `POST /api/v1/read/works/{id}/progress`
    pub async fn read_update_progress(
        &self,
        work_id: i64,
        update: &ReadProgressUpdate,
    ) -> Result<serde_json::Value, ApiClientError> {
        self.post_json(&format!("/api/v1/read/works/{work_id}/progress"), update)
            .await
    }

    /// `DELETE /api/v1/read/works/{id}/progress`
    pub async fn read_reset_progress(&self, work_id: i64) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/read/works/{work_id}/progress"))
            .await
    }

    /// `GET /api/v1/read/likes`
    pub async fn read_likes(&self, cursor: Option<&str>) -> Result<ReadListDto, ApiClientError> {
        let mut path = "/api/v1/read/likes?limit=100".to_owned();
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            path.push_str(&format!("&cursor={}", encode_query_component(c)));
        }
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/read/history`
    pub async fn read_history(&self, cursor: Option<&str>) -> Result<ReadListDto, ApiClientError> {
        let mut path = "/api/v1/read/history?limit=100".to_owned();
        if let Some(c) = cursor.filter(|v| !v.is_empty()) {
            path.push_str(&format!("&cursor={}", encode_query_component(c)));
        }
        self.get_json(&path, true).await
    }

    // -----------------------------------------------------------------------
    // Bookmarks & Annotations
    // -----------------------------------------------------------------------

    /// `GET /api/v1/read/works/{id}/bookmarks`
    pub async fn read_list_bookmarks(
        &self,
        work_id: i64,
    ) -> Result<Vec<BookmarkDto>, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}/bookmarks"), true)
            .await
    }

    /// `POST /api/v1/read/works/{id}/bookmarks`
    pub async fn read_create_bookmark(
        &self,
        work_id: i64,
        req: &CreateBookmarkRequest,
    ) -> Result<BookmarkDto, ApiClientError> {
        self.post_json(&format!("/api/v1/read/works/{work_id}/bookmarks"), req)
            .await
    }

    /// `DELETE /api/v1/read/bookmarks/{id}`
    pub async fn read_delete_bookmark(
        &self,
        bookmark_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/read/bookmarks/{bookmark_id}"))
            .await
    }

    /// `GET /api/v1/read/works/{id}/annotations`
    pub async fn read_list_annotations(
        &self,
        work_id: i64,
    ) -> Result<Vec<AnnotationDto>, ApiClientError> {
        self.get_json(&format!("/api/v1/read/works/{work_id}/annotations"), true)
            .await
    }

    /// `POST /api/v1/read/works/{id}/annotations`
    pub async fn read_create_annotation(
        &self,
        work_id: i64,
        req: &CreateAnnotationRequest,
    ) -> Result<AnnotationDto, ApiClientError> {
        self.post_json(&format!("/api/v1/read/works/{work_id}/annotations"), req)
            .await
    }

    /// `PATCH /api/v1/read/annotations/{id}`
    pub async fn read_update_annotation(
        &self,
        annotation_id: i64,
        req: &UpdateAnnotationRequest,
    ) -> Result<AnnotationDto, ApiClientError> {
        self.patch_json(&format!("/api/v1/read/annotations/{annotation_id}"), req)
            .await
    }

    /// `DELETE /api/v1/read/annotations/{id}`
    pub async fn read_delete_annotation(
        &self,
        annotation_id: i64,
    ) -> Result<OkResponse, ApiClientError> {
        self.delete_json(&format!("/api/v1/read/annotations/{annotation_id}"))
            .await
    }

    // -----------------------------------------------------------------------
    // Read Identify
    // -----------------------------------------------------------------------

    /// `GET /api/v1/read/works/{id}/identify?q=...`
    pub async fn read_work_identify(
        &self,
        work_id: i64,
        query: &str,
    ) -> Result<IdentifySearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        self.get_json(
            &format!("/api/v1/read/works/{work_id}/identify?q={q}"),
            true,
        )
        .await
    }

    /// `POST /api/v1/read/works/{id}/identify/apply`
    pub async fn read_work_identify_apply(
        &self,
        work_id: i64,
        req: &ApplyIdentifyRequest,
    ) -> Result<ApplyIdentifyResponse, ApiClientError> {
        self.post_json(&format!("/api/v1/read/works/{work_id}/identify/apply"), req)
            .await
    }

    /// `GET /api/v1/read/series/{id}/identify?q=...`
    pub async fn read_series_identify(
        &self,
        series_id: i64,
        query: &str,
    ) -> Result<IdentifySearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        self.get_json(
            &format!("/api/v1/read/series/{series_id}/identify?q={q}"),
            true,
        )
        .await
    }

    /// `POST /api/v1/read/series/{id}/identify/apply`
    pub async fn read_series_identify_apply(
        &self,
        series_id: i64,
        req: &ApplyIdentifyRequest,
    ) -> Result<ApplyIdentifyResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/read/series/{series_id}/identify/apply"),
            req,
        )
        .await
    }

    // -----------------------------------------------------------------------
    // AO3 Extended (Session, Search, Detail, Import, Tags & Autocomplete)
    // -----------------------------------------------------------------------

    /// `GET /api/v1/read/ao3/session`
    pub async fn ao3_get_session(&self) -> Result<Ao3SessionStatus, ApiClientError> {
        self.get_json("/api/v1/read/ao3/session", true).await
    }

    /// `DELETE /api/v1/read/ao3/session`
    pub async fn ao3_delete_session(&self) -> Result<OkResponse, ApiClientError> {
        self.delete_json("/api/v1/read/ao3/session").await
    }

    /// `POST /api/v1/read/ao3/session/handoff`
    pub async fn ao3_handoff_session(
        &self,
        req: &Ao3HandoffRequest,
    ) -> Result<Ao3SessionStatus, ApiClientError> {
        self.post_json("/api/v1/read/ao3/session/handoff", req)
            .await
    }

    /// `POST /api/v1/read/ao3/session/cookies`
    pub async fn ao3_import_cookies(
        &self,
        req: &Ao3HandoffRequest,
    ) -> Result<Ao3SessionStatus, ApiClientError> {
        self.post_json("/api/v1/read/ao3/session/cookies", req)
            .await
    }

    /// `POST /api/v1/read/ao3/session/login`
    pub async fn ao3_login_session(
        &self,
        req: &Ao3LoginRequest,
    ) -> Result<Ao3SessionStatus, ApiClientError> {
        self.post_json("/api/v1/read/ao3/session/login", req).await
    }

    /// `POST /api/v1/read/ao3/session/ping`
    pub async fn ao3_ping_session(&self) -> Result<Ao3PingResponse, ApiClientError> {
        self.post_json("/api/v1/read/ao3/session/ping", &serde_json::json!({}))
            .await
    }

    /// `POST /api/v1/read/ao3/session/token`
    pub async fn ao3_refresh_token(&self) -> Result<Ao3TokenResponse, ApiClientError> {
        self.post_json("/api/v1/read/ao3/session/token", &serde_json::json!({}))
            .await
    }

    /// `GET /api/v1/read/ao3/search`
    pub async fn ao3_search(
        &self,
        query: &Ao3SearchQuery,
    ) -> Result<Ao3SearchResponse, ApiClientError> {
        let mut params = Vec::new();
        if let Some(ref q) = query.q
            && !q.is_empty()
        {
            params.push(format!("q={}", encode_query_component(q)));
        }
        if let Some(ref f) = query.fandom
            && !f.is_empty()
        {
            params.push(format!("fandom={}", encode_query_component(f)));
        }
        if let Some(ref tg) = query.tag
            && !tg.is_empty()
        {
            params.push(format!("tag={}", encode_query_component(tg)));
        }
        if let Some(ref r) = query.rating
            && !r.is_empty()
        {
            params.push(format!("rating={}", encode_query_component(r)));
        }
        if let Some(ref s) = query.sort
            && !s.is_empty()
        {
            params.push(format!("sort={}", encode_query_component(s)));
        }
        params.push(format!("page={}", query.page.unwrap_or(1)));
        let path = format!("/api/v1/read/ao3/search?{}", params.join("&"));
        self.get_json(&path, true).await
    }

    /// `GET /api/v1/read/ao3/works/{ao3_id}`
    pub async fn ao3_work_detail(&self, ao3_id: &str) -> Result<Ao3WorkDetail, ApiClientError> {
        self.get_json(&format!("/api/v1/read/ao3/works/{ao3_id}"), true)
            .await
    }

    /// `POST /api/v1/read/ao3/works/{ao3_id}/import`
    pub async fn ao3_import(
        &self,
        ao3_work_id: i64,
        target_language: Option<String>,
    ) -> Result<Ao3ImportResponse, ApiClientError> {
        self.post_json(
            &format!("/api/v1/read/ao3/works/{ao3_work_id}/import"),
            &Ao3ImportRequest { target_language },
        )
        .await
    }

    /// `GET /api/v1/read/ao3/autocomplete`
    pub async fn ao3_autocomplete(
        &self,
        term: &str,
        kind: Option<&str>,
    ) -> Result<Ao3AutocompleteResponse, ApiClientError> {
        let mut params = vec![format!("term={}", encode_query_component(term))];
        if let Some(k) = kind.filter(|v| !v.is_empty()) {
            params.push(format!("kind={}", encode_query_component(k)));
        }
        self.get_json(
            &format!("/api/v1/read/ao3/autocomplete?{}", params.join("&")),
            true,
        )
        .await
    }

    /// `GET /api/v1/read/ao3/known-tags`
    pub async fn ao3_known_tags(&self) -> Result<Ao3KnownTagsResponse, ApiClientError> {
        self.get_json("/api/v1/read/ao3/known-tags?limit=48", true)
            .await
    }

    /// `GET /api/v1/read/ao3/tags/search`
    pub async fn ao3_search_tags(
        &self,
        query: &str,
    ) -> Result<Ao3TagSearchResponse, ApiClientError> {
        let q = encode_query_component(query);
        self.get_json(
            &format!("/api/v1/read/ao3/tags/search?q={q}&live=true"),
            true,
        )
        .await
    }

    /// `GET /api/v1/read/ao3/tags/works?name={tag}&page={page}` (slash/proxy-safe)
    pub async fn ao3_tag_works(
        &self,
        tag: &str,
        page: u32,
    ) -> Result<Ao3TagWorksResponse, ApiClientError> {
        let tg = encode_query_component(tag);
        self.get_json(
            &format!("/api/v1/read/ao3/tags/works?name={tg}&page={page}"),
            true,
        )
        .await
    }

    // -----------------------------------------------------------------------
    // Translations
    // -----------------------------------------------------------------------

    /// `GET /api/v1/read/translations/prefs`
    pub async fn translations_get_prefs(&self) -> Result<TranslationPrefsDto, ApiClientError> {
        self.get_json("/api/v1/read/translations/prefs", true).await
    }

    /// `PUT /api/v1/read/translations/prefs`
    pub async fn translations_put_prefs(
        &self,
        update: &TranslationPrefsUpdate,
    ) -> Result<TranslationPrefsDto, ApiClientError> {
        self.put_json("/api/v1/read/translations/prefs", update)
            .await
    }

    /// `GET /api/v1/read/translations/jobs`
    pub async fn translations_list_jobs(&self) -> Result<Vec<TranslationJobDto>, ApiClientError> {
        self.get_json("/api/v1/read/translations/jobs", true).await
    }

    /// `POST /api/v1/read/translations/jobs`
    pub async fn translations_create_job(
        &self,
        req: &CreateTranslationJobRequest,
    ) -> Result<TranslationJobDto, ApiClientError> {
        self.post_json("/api/v1/read/translations/jobs", req).await
    }

    /// `POST /api/v1/read/translations/jobs/{id}/cancel`
    pub async fn translations_cancel_job(
        &self,
        job_id: &str,
    ) -> Result<TranslationJobDto, ApiClientError> {
        self.post_json(
            &format!("/api/v1/read/translations/jobs/{job_id}/cancel"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `POST /api/v1/read/translations/jobs/{id}/retry`
    pub async fn translations_retry_job(
        &self,
        job_id: &str,
    ) -> Result<TranslationJobDto, ApiClientError> {
        self.post_json(
            &format!("/api/v1/read/translations/jobs/{job_id}/retry"),
            &serde_json::json!({}),
        )
        .await
    }

    /// `GET /api/v1/read/translations/audit`
    pub async fn translations_audit(&self) -> Result<Vec<TranslationAuditDto>, ApiClientError> {
        self.get_json("/api/v1/read/translations/audit?limit=100", true)
            .await
    }
}
