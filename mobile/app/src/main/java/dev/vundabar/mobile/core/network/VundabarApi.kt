package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.AnnotationDto
import dev.vundabar.mobile.core.network.dto.Ao3AutocompleteResponse
import dev.vundabar.mobile.core.network.dto.Ao3HandoffRequest
import dev.vundabar.mobile.core.network.dto.Ao3ImportRequest
import dev.vundabar.mobile.core.network.dto.Ao3ImportResponse
import dev.vundabar.mobile.core.network.dto.Ao3KnownTagsResponse
import dev.vundabar.mobile.core.network.dto.Ao3LoginRequest
import dev.vundabar.mobile.core.network.dto.Ao3PingResponse
import dev.vundabar.mobile.core.network.dto.Ao3SearchResponse
import dev.vundabar.mobile.core.network.dto.Ao3SessionStatus
import dev.vundabar.mobile.core.network.dto.Ao3TagSearchResponse
import dev.vundabar.mobile.core.network.dto.Ao3TagWorksResponse
import dev.vundabar.mobile.core.network.dto.Ao3TokenResponse
import dev.vundabar.mobile.core.network.dto.Ao3WorkDetail
import dev.vundabar.mobile.core.network.dto.ApiKeyDto
import dev.vundabar.mobile.core.network.dto.ApplyIdentifyRequest
import dev.vundabar.mobile.core.network.dto.ApplyIdentifyResponse
import dev.vundabar.mobile.core.network.dto.AuthMeResponse
import dev.vundabar.mobile.core.network.dto.AuthStatusResponse
import dev.vundabar.mobile.core.network.dto.BookmarkDto
import dev.vundabar.mobile.core.network.dto.ChangePasswordRequest
import dev.vundabar.mobile.core.network.dto.CollectionDetailDto
import dev.vundabar.mobile.core.network.dto.CollectionDto
import dev.vundabar.mobile.core.network.dto.CollectionItemsRequest
import dev.vundabar.mobile.core.network.dto.CreateAnnotationRequest
import dev.vundabar.mobile.core.network.dto.CreateApiKeyRequest
import dev.vundabar.mobile.core.network.dto.CreateBookmarkRequest
import dev.vundabar.mobile.core.network.dto.CreateCollectionRequest
import dev.vundabar.mobile.core.network.dto.CreateTranslationJobRequest
import dev.vundabar.mobile.core.network.dto.CreatedApiKeyResponse
import dev.vundabar.mobile.core.network.dto.FavoriteRequest
import dev.vundabar.mobile.core.network.dto.HealthResponse
import dev.vundabar.mobile.core.network.dto.IdentifySearchResponse
import dev.vundabar.mobile.core.network.dto.LikeRequest
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.ListenAlbumDetailDto
import dev.vundabar.mobile.core.network.dto.ListenAlbumsPage
import dev.vundabar.mobile.core.network.dto.ListenArtistDetailDto
import dev.vundabar.mobile.core.network.dto.ListenArtistsPage
import dev.vundabar.mobile.core.network.dto.ListenFacetsDto
import dev.vundabar.mobile.core.network.dto.ListenHistoryListDto
import dev.vundabar.mobile.core.network.dto.ListenHomeDto
import dev.vundabar.mobile.core.network.dto.ListenLikeRequest
import dev.vundabar.mobile.core.network.dto.ListenLyricsDto
import dev.vundabar.mobile.core.network.dto.ListenProgressUpdateRequest
import dev.vundabar.mobile.core.network.dto.ListenProgressUpdateResponse
import dev.vundabar.mobile.core.network.dto.ListenTrackDetailDto
import dev.vundabar.mobile.core.network.dto.ListenTrackListDto
import dev.vundabar.mobile.core.network.dto.ListenTracksPage
import dev.vundabar.mobile.core.network.dto.LoginRequest
import dev.vundabar.mobile.core.network.dto.NeighborsDto
import dev.vundabar.mobile.core.network.dto.OkResponse
import dev.vundabar.mobile.core.network.dto.PageManifestDto
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.PlaybackInfoRequest
import dev.vundabar.mobile.core.network.dto.QrApproveRequest
import dev.vundabar.mobile.core.network.dto.QrLookupResponse
import dev.vundabar.mobile.core.network.dto.QrRedeemRequest
import dev.vundabar.mobile.core.network.dto.QrRedeemResponse
import dev.vundabar.mobile.core.network.dto.QrStartRequest
import dev.vundabar.mobile.core.network.dto.QrStartResponse
import dev.vundabar.mobile.core.network.dto.ReadChapterContent
import dev.vundabar.mobile.core.network.dto.ReadFacetsDto
import dev.vundabar.mobile.core.network.dto.ReadHomeDto
import dev.vundabar.mobile.core.network.dto.ReadListDto
import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.ReadSeriesDetail
import dev.vundabar.mobile.core.network.dto.ReadSeriesPage
import dev.vundabar.mobile.core.network.dto.ReadWorkDetail
import dev.vundabar.mobile.core.network.dto.ReadWorksPage
import dev.vundabar.mobile.core.network.dto.SearchResponse
import dev.vundabar.mobile.core.network.dto.ServerMetaResponse
import dev.vundabar.mobile.core.network.dto.SessionDto
import dev.vundabar.mobile.core.network.dto.SetupRequest
import dev.vundabar.mobile.core.network.dto.SignOutAllResponse
import dev.vundabar.mobile.core.network.dto.TranslationAuditDto
import dev.vundabar.mobile.core.network.dto.TranslationJobDto
import dev.vundabar.mobile.core.network.dto.TranslationPrefsDto
import dev.vundabar.mobile.core.network.dto.TranslationPrefsUpdate
import dev.vundabar.mobile.core.network.dto.TrickplayManifestDto
import dev.vundabar.mobile.core.network.dto.UpdateAnnotationRequest
import dev.vundabar.mobile.core.network.dto.UserPreferencesDto
import dev.vundabar.mobile.core.network.dto.WatchHomeDto
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.network.dto.WatchListDto
import dev.vundabar.mobile.core.network.dto.WatchProgressDto
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import dev.vundabar.mobile.core.network.dto.WatchSeriesDetail
import dev.vundabar.mobile.core.network.dto.WatchSeriesPage
import dev.vundabar.mobile.core.network.dto.WatchItemsPage
import dev.vundabar.mobile.core.network.dto.WatchFacetsDto
import kotlinx.serialization.json.JsonElement
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.Header
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.PUT
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.QueryMap
import okhttp3.RequestBody
import okhttp3.ResponseBody
import retrofit2.Response

/**
 * Typed Retrofit surface for the Vundabar `/api/v1/...` HTTP API + SSE bootstrap.
 *
 * Paths are relative; `BaseUrlInterceptor` rewrites the placeholder host to the
 * user-configured server origin at request time, so switching servers never
 * rebuilds the Retrofit instance. Mutations whose success payload is not
 * contractually fixed decode as [JsonElement] and callers ignore the body.
 */
interface VundabarApi {

    // ---- Public bootstrap / health ----------------------------------------
    @GET("api/v1/health")
    suspend fun health(): HealthResponse

    @GET("api/v1/meta")
    suspend fun meta(): ServerMetaResponse

    @POST("api/v1/sync/progress")
    suspend fun syncProgressRaw(
        @Header("Content-Type") contentType: String = dev.vundabar.mobile.core.sync.Lz4BlockCodec.CONTENT_TYPE,
        @Header("Accept") accept: String = dev.vundabar.mobile.core.sync.Lz4BlockCodec.CONTENT_TYPE,
        @Body body: RequestBody,
    ): ResponseBody

    // ---- Auth & account ----------------------------------------------------
    @GET("api/v1/auth/status")
    suspend fun authStatus(): AuthStatusResponse

    @POST("api/v1/auth/setup")
    suspend fun setup(@Body body: SetupRequest): AuthMeResponse

    @POST("api/v1/auth/login")
    suspend fun login(@Body body: LoginRequest): AuthMeResponse

    @POST("api/v1/auth/logout")
    suspend fun logout(): JsonElement

    @GET("api/v1/auth/me")
    suspend fun me(): AuthMeResponse

    @POST("api/v1/auth/password")
    suspend fun changePassword(@Body body: ChangePasswordRequest): JsonElement

    @POST("api/v1/auth/sign-out-all")
    suspend fun signOutAll(): SignOutAllResponse

    @GET("api/v1/auth/sessions")
    suspend fun sessions(): List<SessionDto>

    @DELETE("api/v1/auth/sessions/{id}")
    suspend fun deleteSession(@Path("id") id: Long): JsonElement

    @GET("api/v1/auth/api-keys")
    suspend fun apiKeys(): List<ApiKeyDto>

    @POST("api/v1/auth/api-keys")
    suspend fun createApiKey(@Body body: CreateApiKeyRequest): CreatedApiKeyResponse

    @DELETE("api/v1/auth/api-keys/{id}")
    suspend fun deleteApiKey(@Path("id") id: Long): JsonElement

    @POST("api/v1/auth/qr/start")
    suspend fun qrStart(@Body body: QrStartRequest): QrStartResponse

    @GET("api/v1/auth/qr/lookup")
    suspend fun qrLookup(
        @Query("code") code: String,
        @Query("pair_id") pairId: String? = null,
    ): QrLookupResponse

    @POST("api/v1/auth/qr/approve")
    suspend fun qrApprove(@Body body: QrApproveRequest): OkResponse

    @POST("api/v1/auth/qr/redeem")
    suspend fun qrRedeem(@Body body: QrRedeemRequest): QrRedeemResponse

    // ---- Synchronized account preferences ----------------------------------
    @GET("api/v1/account/preferences")
    suspend fun accountPreferences(
        @Header("If-None-Match") ifNoneMatch: String? = null,
    ): Response<UserPreferencesDto>

    @PATCH("api/v1/account/preferences")
    suspend fun patchAccountPreferences(
        @Header("If-Match") ifMatch: String? = null,
        @Body body: RequestBody,
    ): Response<UserPreferencesDto>

    // ---- Collections (shared across spaces) -------------------------------
    @GET("api/v1/collections")
    suspend fun collections(@Query("space") space: String): List<CollectionDto>

    @POST("api/v1/collections")
    suspend fun createCollection(@Body body: CreateCollectionRequest): CollectionDto

    @GET("api/v1/collections/{id}")
    suspend fun collection(@Path("id") id: Long): CollectionDetailDto

    @DELETE("api/v1/collections/{id}")
    suspend fun deleteCollection(@Path("id") id: Long): JsonElement

    @POST("api/v1/collections/{id}/items")
    suspend fun addCollectionItem(@Path("id") id: Long, @Body body: CollectionItemsRequest): JsonElement

    @DELETE("api/v1/collections/{id}/items/{entryId}")
    suspend fun removeCollectionItem(@Path("id") id: Long, @Path("entryId") entryId: Long): JsonElement

    // ---- Hybrid search ----------------------------------------------------
    @GET("api/v1/search")
    suspend fun search(
        @Query("space") space: String,
        @Query("q") q: String,
        @Query("limit") limit: Int? = null,
    ): SearchResponse

    // ---- Watch Space -------------------------------------------------------
    @GET("api/v1/watch/home")
    suspend fun watchHome(): WatchHomeDto

    @GET("api/v1/watch/libraries")
    suspend fun watchLibraries(): List<LibraryDto>

    @GET("api/v1/watch/libraries/{id}/items")
    suspend fun watchItems(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String>,
    ): WatchItemsPage

    @GET("api/v1/watch/libraries/{id}/series")
    suspend fun watchLibrarySeries(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String> = emptyMap(),
    ): WatchSeriesPage

    @GET("api/v1/watch/libraries/{id}/facets")
    suspend fun watchFacets(@Path("id") id: Long): WatchFacetsDto

    @GET("api/v1/watch/items/{id}")
    suspend fun watchItem(@Path("id") id: Long): WatchItemDetail

    @GET("api/v1/watch/series/{id}")
    suspend fun watchSeries(@Path("id") id: Long): WatchSeriesDetail

    @POST("api/v1/watch/items/{id}/progress")
    suspend fun watchProgress(@Path("id") id: Long, @Body body: WatchProgressUpdate): WatchProgressDto

    @POST("api/v1/watch/items/{id}/played")
    suspend fun watchPlayed(@Path("id") id: Long, @Body body: dev.vundabar.mobile.core.network.dto.PlayedRequest): JsonElement

    @POST("api/v1/watch/items/{id}/favorite")
    suspend fun watchFavorite(@Path("id") id: Long, @Body body: FavoriteRequest): JsonElement

    @GET("api/v1/watch/likes")
    suspend fun watchLikes(): WatchListDto

    @GET("api/v1/watch/history")
    suspend fun watchHistory(): WatchListDto

    @GET("api/v1/watch/continue")
    suspend fun watchContinue(): WatchListDto

    @POST("api/v1/watch/items/{id}/playback-info")
    suspend fun playbackInfo(@Path("id") id: Long, @Body body: PlaybackInfoRequest): PlaybackInfo

    @GET("api/v1/watch/items/{id}/trickplay")
    suspend fun trickplay(@Path("id") id: Long): TrickplayManifestDto

    @POST("api/v1/watch/items/{id}/trickplay")
    suspend fun triggerTrickplay(@Path("id") id: Long): JsonElement

    @POST("api/v1/watch/playback/sessions/{sessionId}/heartbeat")
    suspend fun heartbeatPlaybackSession(@Path("sessionId") sessionId: String): JsonElement

    @DELETE("api/v1/watch/playback/sessions/{sessionId}")
    suspend fun stopPlaybackSession(@Path("sessionId") sessionId: String): JsonElement

    // ---- Read Space: catalog ----------------------------------------------
    @GET("api/v1/read/home")
    suspend fun readHome(): ReadHomeDto

    @GET("api/v1/read/libraries")
    suspend fun readLibraries(): List<LibraryDto>

    @GET("api/v1/read/libraries/{id}/works")
    suspend fun readWorks(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String>,
    ): ReadWorksPage

    @GET("api/v1/read/libraries/{id}/series")
    suspend fun readLibrarySeries(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String> = emptyMap(),
    ): ReadSeriesPage

    @GET("api/v1/read/libraries/{id}/facets")
    suspend fun readFacets(@Path("id") id: Long): ReadFacetsDto

    @GET("api/v1/read/works/{id}")
    suspend fun readWork(@Path("id") id: Long): ReadWorkDetail

    @GET("api/v1/read/series/{id}")
    suspend fun readSeries(@Path("id") id: Long): ReadSeriesDetail

    @GET("api/v1/read/works/{id}/neighbors")
    suspend fun readNeighbors(@Path("id") id: Long): NeighborsDto

    @POST("api/v1/read/works/{id}/progress")
    suspend fun readProgress(@Path("id") id: Long, @Body body: ReadProgressUpdate): ReadProgressDto

    @DELETE("api/v1/read/works/{id}/progress")
    suspend fun clearReadProgress(@Path("id") id: Long): JsonElement

    @POST("api/v1/read/works/{id}/like")
    suspend fun readLike(@Path("id") id: Long, @Body body: LikeRequest): JsonElement

    @GET("api/v1/read/likes")
    suspend fun readLikes(): ReadListDto

    @GET("api/v1/read/history")
    suspend fun readHistory(): ReadListDto

    @GET("api/v1/read/continue")
    suspend fun readContinue(): ReadListDto

    // ---- Read Space: reader ------------------------------------------------
    @GET("api/v1/read/works/{id}/pages")
    suspend fun pageManifest(@Path("id") id: Long): PageManifestDto

    @GET("api/v1/read/works/{id}/chapters/{idx}")
    suspend fun chapterContent(
        @Path("id") id: Long,
        @Path("idx") idx: Long,
        @Query("lang") lang: String? = null,
        @Query("original") original: Int? = null,
    ): ReadChapterContent

    // ---- Read Space: bookmarks / annotations ------------------------------
    @GET("api/v1/read/works/{id}/bookmarks")
    suspend fun bookmarks(@Path("id") id: Long): List<BookmarkDto>

    @POST("api/v1/read/works/{id}/bookmarks")
    suspend fun createBookmark(@Path("id") id: Long, @Body body: CreateBookmarkRequest): BookmarkDto

    @DELETE("api/v1/read/bookmarks/{id}")
    suspend fun deleteBookmark(@Path("id") id: Long): JsonElement

    @GET("api/v1/read/works/{id}/annotations")
    suspend fun annotations(@Path("id") id: Long): List<AnnotationDto>

    @POST("api/v1/read/works/{id}/annotations")
    suspend fun createAnnotation(@Path("id") id: Long, @Body body: CreateAnnotationRequest): AnnotationDto

    @PATCH("api/v1/read/annotations/{id}")
    suspend fun updateAnnotation(@Path("id") id: Long, @Body body: UpdateAnnotationRequest): AnnotationDto

    @DELETE("api/v1/read/annotations/{id}")
    suspend fun deleteAnnotation(@Path("id") id: Long): JsonElement

    // ---- AO3 hub -----------------------------------------------------------
    @GET("api/v1/read/ao3/session")
    suspend fun ao3Session(): Ao3SessionStatus

    @POST("api/v1/read/ao3/session/handoff")
    suspend fun ao3Handoff(@Body body: Ao3HandoffRequest): Ao3SessionStatus

    @POST("api/v1/read/ao3/session/cookies")
    suspend fun ao3ImportCookies(@Body body: Ao3HandoffRequest): Ao3SessionStatus

    @POST("api/v1/read/ao3/session/login")
    suspend fun ao3Login(@Body body: Ao3LoginRequest): Ao3SessionStatus

    @POST("api/v1/read/ao3/session/ping")
    suspend fun ao3Ping(): Ao3PingResponse

    @POST("api/v1/read/ao3/session/token")
    suspend fun ao3RefreshToken(): Ao3TokenResponse

    @DELETE("api/v1/read/ao3/session")
    suspend fun ao3Logout(): Ao3SessionStatus

    @GET("api/v1/read/ao3/search")
    suspend fun ao3Search(@QueryMap params: Map<String, String>): Ao3SearchResponse

    @GET("api/v1/read/ao3/autocomplete")
    suspend fun ao3Autocomplete(
        @Query("kind") kind: String,
        @Query("term") term: String,
        @Query("live") live: Boolean? = null,
        @Query("limit") limit: Int = 15,
    ): Ao3AutocompleteResponse

    @GET("api/v1/read/ao3/known-tags")
    suspend fun ao3KnownTags(
        @Query("q") q: String? = null,
        @Query("kind") kind: String? = null,
        @Query("limit") limit: Int = 60,
    ): Ao3KnownTagsResponse

    @GET("api/v1/read/ao3/tags/search")
    suspend fun ao3TagSearch(
        @Query("q") q: String,
        @Query("kind") kind: String? = null,
        @Query("live") live: Boolean? = null,
        @Query("limit") limit: Int = 50,
    ): Ao3TagSearchResponse

    @GET("api/v1/read/ao3/tags/works")
    suspend fun ao3TagWorks(
        @Query("name") tag: String,
        @QueryMap params: Map<String, String> = emptyMap(),
    ): Ao3TagWorksResponse

    @GET("api/v1/read/ao3/works/{ao3Id}")
    suspend fun ao3Work(@Path("ao3Id") ao3Id: String): Ao3WorkDetail

    @POST("api/v1/read/ao3/works/{ao3Id}/import")
    suspend fun ao3Import(@Path("ao3Id") ao3Id: String, @Body body: Ao3ImportRequest): Ao3ImportResponse

    // ---- Translation pipeline ---------------------------------------------
    @GET("api/v1/read/translations/prefs")
    suspend fun translationPrefs(): TranslationPrefsDto

    @PUT("api/v1/read/translations/prefs")
    suspend fun updateTranslationPrefs(@Body body: TranslationPrefsUpdate): TranslationPrefsDto

    @POST("api/v1/read/translations/jobs")
    suspend fun createTranslationJob(@Body body: CreateTranslationJobRequest): TranslationJobDto

    @GET("api/v1/read/translations/jobs")
    suspend fun translationJobs(): List<TranslationJobDto>

    @GET("api/v1/read/translations/jobs/{id}")
    suspend fun translationJob(@Path("id") id: String): TranslationJobDto

    @POST("api/v1/read/translations/jobs/{id}/cancel")
    suspend fun cancelTranslationJob(@Path("id") id: String): TranslationJobDto

    @POST("api/v1/read/translations/jobs/{id}/retry")
    suspend fun retryTranslationJob(@Path("id") id: String): TranslationJobDto

    @GET("api/v1/read/translations/audit")
    suspend fun translationAudit(): List<TranslationAuditDto>

    // ---- Manual identify ---------------------------------------------------
    @GET("api/v1/read/works/{id}/identify")
    suspend fun identify(@Path("id") id: Long, @Query("q") q: String): IdentifySearchResponse

    @POST("api/v1/read/works/{id}/identify/apply")
    suspend fun applyIdentify(@Path("id") id: Long, @Body body: ApplyIdentifyRequest): ApplyIdentifyResponse

    // ---- Listen Space: catalog, user state and playback write-back --------
    @GET("api/v1/listen/home")
    suspend fun listenHome(): ListenHomeDto

    @GET("api/v1/listen/libraries")
    suspend fun listenLibraries(): List<LibraryDto>

    @GET("api/v1/listen/libraries/{id}/albums")
    suspend fun listenLibraryAlbums(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String> = emptyMap(),
    ): ListenAlbumsPage

    @GET("api/v1/listen/libraries/{id}/tracks")
    suspend fun listenLibraryTracks(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String> = emptyMap(),
    ): ListenTracksPage

    @GET("api/v1/listen/libraries/{id}/artists")
    suspend fun listenLibraryArtists(
        @Path("id") id: Long,
        @QueryMap params: Map<String, String> = emptyMap(),
    ): ListenArtistsPage

    @GET("api/v1/listen/libraries/{id}/genres")
    suspend fun listenLibraryGenres(@Path("id") id: Long): ListenFacetsDto

    @GET("api/v1/listen/libraries/{id}/years")
    suspend fun listenLibraryYears(@Path("id") id: Long): ListenFacetsDto

    @GET("api/v1/listen/albums/{id}")
    suspend fun listenAlbum(@Path("id") id: Long): ListenAlbumDetailDto

    @POST("api/v1/listen/albums/{id}/like")
    suspend fun listenAlbumLike(@Path("id") id: Long, @Body body: ListenLikeRequest): JsonElement

    @GET("api/v1/listen/artists/{id}")
    suspend fun listenArtist(@Path("id") id: Long): ListenArtistDetailDto

    @GET("api/v1/listen/tracks/{id}")
    suspend fun listenTrack(@Path("id") id: Long): ListenTrackDetailDto

    @GET("api/v1/listen/tracks/{id}/lyrics")
    suspend fun listenTrackLyrics(@Path("id") id: Long): ListenLyricsDto

    @POST("api/v1/listen/tracks/{id}/progress")
    suspend fun listenProgress(
        @Path("id") id: Long,
        @Body body: ListenProgressUpdateRequest,
    ): ListenProgressUpdateResponse

    @POST("api/v1/listen/tracks/{id}/like")
    suspend fun listenLike(@Path("id") id: Long, @Body body: ListenLikeRequest): JsonElement

    @GET("api/v1/listen/likes")
    suspend fun listenLikes(@QueryMap params: Map<String, String> = emptyMap()): ListenTrackListDto

    @GET("api/v1/listen/history")
    suspend fun listenHistory(@QueryMap params: Map<String, String> = emptyMap()): ListenHistoryListDto
}
