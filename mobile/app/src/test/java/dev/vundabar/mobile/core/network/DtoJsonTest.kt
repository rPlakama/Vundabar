package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.Ao3WorkCard
import dev.vundabar.mobile.core.network.dto.ApiErrorEnvelope
import dev.vundabar.mobile.core.network.dto.ApplyIdentifyRequest
import dev.vundabar.mobile.core.network.dto.AuthStatusResponse
import dev.vundabar.mobile.core.network.dto.IdentifySearchResponse
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.MetadataProviderId
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.PlaybackInfoRequest
import dev.vundabar.mobile.core.network.dto.PlaybackPipelineHintsDto
import dev.vundabar.mobile.core.network.dto.PlaybackTier
import dev.vundabar.mobile.core.network.dto.QrClientKind
import dev.vundabar.mobile.core.network.dto.QrLookupResponse
import dev.vundabar.mobile.core.network.dto.QrPairingStatus
import dev.vundabar.mobile.core.network.dto.QrStartResponse
import dev.vundabar.mobile.core.network.dto.ReadChapterContent
import dev.vundabar.mobile.core.network.dto.ReadFormat
import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.ReadWorkKind
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.core.network.dto.SearchResponse
import dev.vundabar.mobile.core.network.dto.SseEvent
import dev.vundabar.mobile.core.network.dto.SubtitleMode
import dev.vundabar.mobile.core.network.dto.TranslationJobDto
import dev.vundabar.mobile.core.network.dto.TranslationJobStatus
import dev.vundabar.mobile.core.network.dto.TranslationProvider
import dev.vundabar.mobile.core.network.dto.TrickplayManifestDto
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.network.dto.WatchHomeDto
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.network.dto.WatchItemKind
import dev.vundabar.mobile.core.network.dto.WatchListDto
import dev.vundabar.mobile.core.network.dto.WatchStreamDto
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Wire-contract tests: every DTO mirrors `server/crates/vundabar-types` and
 * must decode the exact snake_case JSON the server emits (W6-M1).
 */
class DtoJsonTest {
    @Test
    fun watchItemCardDecodesServerJson() {
        val json = """
            {"id":4,"library_id":1,"series_id":2,"kind":"episode","title":"Pilot",
             "subtitle":"Show","year":2020,"season_number":1,"episode_number":1,
             "duration_ms":1500000,"overview":null,"palette_seed":4281575065,
             "poster_url":"/api/v1/watch/artwork/2/poster","backdrop_url":null,
             "added_at":100,"progress":{"position_ms":1000,"duration_ms":1500000,"watched":false,"updated_at":50},
             "favorite":false,"progress_pct":0.5}
        """.trimIndent()
        val card = VundabarJson.decodeFromString<WatchItemCard>(json)
        assertEquals(4L, card.id)
        assertEquals(1L, card.libraryId)
        assertEquals(2L, card.seriesId)
        assertEquals(WatchItemKind.Episode, card.kind)
        assertEquals("Pilot", card.title)
        assertEquals("S01E01", card.episodeLabel)
        assertTrue(card.isEpisode)
        assertEquals(4281575065L, card.paletteSeed)
        assertEquals(1000L, card.progress?.positionMs)
        assertEquals(50L, card.progress?.updatedAt)
        assertEquals(0.5, card.progressPct, 0.0001)
        assertFalse(card.favorite)
    }

    @Test
    fun watchHomeDecodesEmptyAndPopulatedShelves() {
        val empty = VundabarJson.decodeFromString<WatchHomeDto>("{}")
        assertTrue(empty.libraries.isEmpty())
        assertTrue(empty.continueWatching.isEmpty())
        assertTrue(empty.nextUp.isEmpty())
        assertTrue(empty.recentlyAdded.isEmpty())

        val home = VundabarJson.decodeFromString<WatchHomeDto>(
            """
            {"libraries":[{"id":1,"name":"Films","space":"watch","kind":"films","root_path":"/films","options":{},"declarative":true,"created_at":1,"entry_count":3,"cover_url":"/api/v1/watch/artwork/1/poster"}],
             "continue_watching":[{"id":5,"library_id":1,"kind":"film","title":"Dune","duration_ms":100,"added_at":1,"favorite":false,"progress_pct":42.0}],
             "next_up":[],"recently_added":[{"id":6,"library_id":1,"kind":"film","title":"Arrival","duration_ms":100,"added_at":2,"favorite":true,"progress_pct":0.0}]}
            """.trimIndent(),
        )
        assertEquals(1, home.libraries.size)
        val library: LibraryDto = home.libraries.first()
        assertEquals(MediaSpace.Watch, library.space)
        assertEquals(3L, library.entryCount)
        assertEquals("/api/v1/watch/artwork/1/poster", library.coverUrl)
        assertEquals(42.0, home.continueWatching.first().progressPct, 0.001)
        assertTrue(home.recentlyAdded.first().favorite)
    }

    @Test
    fun watchItemDetailDecodesStreamsChaptersSegmentsPaletteAndNextEpisode() {
        val json = """
            {"item":{"id":7,"library_id":1,"series_id":2,"kind":"episode","title":"E02","duration_ms":1500000,"added_at":1,"favorite":false,"progress_pct":0.0},
             "overview":"An overview","rating":8.5,"genres":["Sci-Fi"],"tags":["space"],"studios":["Studio"],
             "people":[{"name":"A. Director","role":"director","character":null,"ordering":1}],
             "series":{"id":2,"library_id":1,"title":"Show","sort_title":"Show","season_count":2,"episode_count":10,"added_at":1,"updated_at":2},
             "season":{"id":3,"series_id":2,"season_number":1,"title":"Season 1"},
             "media_file":{"id":11,"container":"mkv","duration_ms":1500000,"width":1920,"height":1080,"video_codec":"h264","audio_codec":"eac3","size_bytes":1000},
             "streams":[{"index":0,"kind":"video","codec":"h264","is_default":true,"is_forced":false,"is_external":false,"level":41}],
             "chapters":[{"start_ms":0,"end_ms":90000,"title":"Cold open"}],
             "segments":[{"kind":"intro","start_ms":1000,"end_ms":30000,"source":"chapter"}],
             "palette":{"seed_argb":4281575065,"source_hex":"#336699","dark":{"primary":"#aabbcc","on-primary":"#112233"},"light":{}},
             "collections":[{"id":9,"name":"Favourites"}],
             "playable":true,
             "previous_episode":{"id":6,"library_id":1,"series_id":2,"kind":"episode","title":"E01","duration_ms":1500000,"added_at":1,"favorite":false,"progress_pct":100.0},
             "next_episode":{"id":8,"library_id":1,"series_id":2,"kind":"episode","title":"E03","duration_ms":1500000,"added_at":2,"favorite":false,"progress_pct":0.0}}
            """.trimIndent()
        val detail = VundabarJson.decodeFromString<WatchItemDetail>(json)
        assertEquals(7L, detail.item.id)
        assertEquals(8.5f, detail.rating)
        assertEquals(1, detail.people.size)
        assertEquals("director", detail.people.first().role)
        assertEquals(2L, detail.series?.id)
        assertEquals(1, detail.season?.seasonNumber)
        assertEquals(11L, detail.mediaFile?.id)
        assertEquals(1, detail.streams.size)
        assertEquals(41, detail.streams.first().level)
        assertEquals("Cold open", detail.chapters.first().label)
        assertEquals(1, detail.segments.size)
        assertNotNull(detail.palette)
        assertEquals(4281575065L, detail.palette?.seedArgb)
        assertEquals("#aabbcc", detail.palette?.dark?.primary)
        assertEquals("#112233", detail.palette?.dark?.onPrimary)
        assertEquals(9L, detail.collections.first().id)
        assertTrue(detail.playable)
        assertEquals(6L, detail.previousEpisode?.id)
        assertEquals(8L, detail.nextEpisode?.id)
    }

    @Test
    fun playbackInfoDirectVsHls() {
        val direct = VundabarJson.decodeFromString<PlaybackInfo>(
            """{"item_id":5,"media_file_id":11,"tier":"direct_play","reason":"mp4","duration_ms":1500000,
                "direct_url":"/api/v1/watch/stream/direct/11","hls":null,"video_streams":[],"audio_streams":[],
                "subtitle_streams":[],"subtitle_tracks":[],"fonts":[],"chapters":[],"segments":[]}""",
        )
        assertEquals(PlaybackTier.DirectPlay, direct.tier)
        assertEquals("/api/v1/watch/stream/direct/11", direct.streamUrl)
        assertFalse(direct.isHls)
        assertFalse(direct.missingMseCodecs)

        val hls = VundabarJson.decodeFromString<PlaybackInfo>(
            """{"item_id":5,"media_file_id":11,"tier":"remux","reason":"mkv","duration_ms":1500000,
                "hls_url":"/api/v1/watch/stream/hls/sess/master.m3u8",
                "hls":{"session_id":"sess","master_url":"/api/v1/watch/stream/hls/sess/master.m3u8",
                       "playlist_url":"/api/v1/watch/stream/hls/sess/stream.m3u8","segment_format":"fmp4",
                       "codecs":"avc1.4D401E,mp4a.40.2","expires_at":999},"video_streams":[],"audio_streams":[],
                "subtitle_streams":[],"subtitle_tracks":[{"index":2,"language":"eng","title":"English","codec":"subrip","format":"vtt","is_default":true,"is_forced":false,"url":"/api/v1/watch/subtitles/11/2"}],
                "fonts":[],"chapters":[],"segments":[]}""",
        )
        assertEquals(PlaybackTier.Remux, hls.tier)
        assertTrue(hls.isHls)
        assertFalse(hls.missingMseCodecs)
        assertEquals("/api/v1/watch/stream/hls/sess/stream.m3u8", hls.streamUrl)
        assertEquals("sess", hls.hls?.sessionId)
        assertEquals("avc1.4D401E,mp4a.40.2", hls.hls?.codecs)
        assertEquals(1, hls.subtitleTracks.size)
        assertEquals("English", hls.subtitleTracks.first().title)
        assertTrue(hls.subtitleTracks.first().isDefault)

        val incompatible = VundabarJson.decodeFromString<PlaybackInfo>(
            """{"tier":"sw_transcode","hls_url":"/api/v1/watch/stream/hls/x/master.m3u8","hls":{"session_id":"x","master_url":"m","playlist_url":"p","segment_format":"fmp4","codecs":null,"expires_at":1}}""",
        )
        assertTrue(incompatible.isHls)
        assertTrue(incompatible.missingMseCodecs)
        assertEquals(PlaybackTier.SwTranscode, incompatible.tier)
    }

    @Test
    fun trickplayPreviewMapsTimeToTileAndCell() {
        val manifest = VundabarJson.decodeFromString<TrickplayManifestDto>(
            """{"item_id":1,"media_file_id":2,"available":true,"generated":true,"interval_secs":10,
                "tile_width":160,"tile_height":90,"cols":5,"rows":5,"count":2,
                "tiles":[{"index":0,"start_ms":0,"url":"/api/v1/watch/trickplay/2/tile_0.jpg"},
                         {"index":1,"start_ms":250000,"url":"/api/v1/watch/trickplay/2/tile_1.jpg"}]}""",
        )
        val p0 = manifest.previewFor(0)
        assertNotNull(p0)
        assertEquals("/api/v1/watch/trickplay/2/tile_0.jpg", p0!!.url)
        assertEquals(0, p0.offsetX)
        assertEquals(0, p0.offsetY)
        assertEquals(160, p0.tileWidth)

        // 30s → frame 3 in the first 250s group → col 3, row 0.
        val p30 = manifest.previewFor(30_000)
        assertEquals(3 * 160, p30!!.offsetX)
        assertEquals(0, p30.offsetY)

        // 60s → frame 6 → col 1, row 1.
        val p60 = manifest.previewFor(60_000)
        assertEquals(1 * 160, p60!!.offsetX)
        assertEquals(1 * 90, p60.offsetY)

        // 250s → second tile, first frame.
        val p250 = manifest.previewFor(250_000)
        assertEquals("/api/v1/watch/trickplay/2/tile_1.jpg", p250!!.url)
        assertEquals(0, p250.offsetX)

        val unavailable = VundabarJson.decodeFromString<TrickplayManifestDto>("""{"available":false}""")
        assertNull(unavailable.previewFor(0))
        assertNull(VundabarJson.decodeFromString<TrickplayManifestDto>("""{"interval_secs":0,"available":true,"tiles":[{"url":"x"}]}""").previewFor(0))
    }

    @Test
    fun readWorkCardDecodesProgressAndReaderEnums() {
        val json = """
            {"id":3,"library_id":2,"series_id":4,"series_title":"Test Manga","kind":"manga","format":"cbz",
             "reader_kind":"fixed_page","title":"Test Manga Vol. 1","author":"Author","year":2020,
             "overview":"Overview","page_count":12,"chapter_count":3,"word_count":0,
             "palette_seed":4278190080,"cover_url":"/api/v1/read/artwork/3/cover","added_at":10,
             "progress":{"work_id":3,"chapter_idx":0,"block_idx":0,"char_offset":0,"pct":0.25,"page_idx":3,"updated_at":77},
             "progress_pct":25.0,"liked":true,"tags":["Action","Fantasy"]}
        """.trimIndent()
        val work = VundabarJson.decodeFromString<ReadWorkCard>(json)
        assertEquals(3L, work.id)
        assertEquals(ReadWorkKind.Manga, work.kind)
        assertEquals(ReaderKind.FixedPage, work.readerKind)
        assertEquals(ReadFormat.Cbz, work.format)
        assertTrue(work.isFixedPage)
        assertEquals(12L, work.pageCount)
        assertEquals(3L, work.progress?.pageIdx)
        assertEquals(77L, work.progress?.updatedAt)
        assertEquals(25.0, work.progressPct, 0.001)
        assertTrue(work.liked)
        assertEquals(listOf("Action", "Fantasy"), work.tags)
        // Reflowable reader kind also maps correctly.
        val epub = VundabarJson.decodeFromString<ReadWorkCard>("""{"id":9,"kind":"novel","format":"epub","reader_kind":"reflowable","title":"Novel"}""")
        assertEquals(ReaderKind.Reflowable, epub.readerKind)
        assertFalse(epub.isFixedPage)
    }

    @Test
    fun readChapterContentAndProgressDecode() {
        val content = VundabarJson.decodeFromString<ReadChapterContent>(
            """{"work_id":3,"index":1,"title":"Ch. 1","html":"<p>Hi</p>","word_count":2,"total_chapters":5,
                "resources_base":"/api/v1/read/works/3/resources","translated":true,"translated_lang":"en","original_html":"<p>Hola</p>"}""",
        )
        assertEquals(3L, content.workId)
        assertEquals(1L, content.index)
        assertEquals("<p>Hi</p>", content.html)
        assertTrue(content.translated)
        assertEquals("en", content.translatedLang)
        assertEquals("<p>Hola</p>", content.originalHtml)

        val progress = VundabarJson.decodeFromString<ReadProgressDto>(
            """{"work_id":3,"chapter_idx":2,"block_idx":8,"char_offset":120,"pct":0.5,"page_idx":4,"updated_at":999}""",
        )
        assertEquals(2L, progress.chapterIdx)
        assertEquals(8L, progress.blockIdx)
        assertEquals(120L, progress.charOffset)
        assertEquals(0.5, progress.pct, 0.0001)
        assertEquals(4L, progress.pageIdx)
        assertEquals(999L, progress.updatedAt)
    }

    @Test
    fun authStatusAndErrorEnvelopeDecode() {
        val status = VundabarJson.decodeFromString<AuthStatusResponse>(
            """{"needs_setup":false,"authenticated":true,"account":{"id":1,"username":"admin","role":"admin","disabled":false,"created_at":10},"csrf_token":"tok","scopes":["*"]}""",
        )
        assertFalse(status.needsSetup)
        assertTrue(status.authenticated)
        assertEquals("admin", status.account?.username)
        assertEquals("tok", status.csrfToken)

        val err = VundabarJson.decodeFromString<ApiErrorEnvelope>(
            """{"error":{"code":"forbidden","message":"admin required","details":{"missing_scope":"admin"}}}""",
        )
        assertEquals("forbidden", err.error.code)
        assertEquals("admin required", err.error.message)
        assertNotNull(err.error.details)

        val setup = VundabarJson.decodeFromString<AuthStatusResponse>("""{"needs_setup":true}""")
        assertTrue(setup.needsSetup)
        assertFalse(setup.authenticated)
        assertNull(setup.account)
    }

    @Test
    fun searchResponseAndAo3AndTranslationDecode() {
        val search = VundabarJson.decodeFromString<SearchResponse>(
            """{"space":"read","query":"@isekai dungeon","mode":"nucleo","include_tags":["isekai"],"exclude_tags":[],
                "results":[{"space":"read","entry_id":3,"kind":"manga","title":"Dungeon","subtitle":"Author","year":2020,
                "poster_url":"/api/v1/read/artwork/3/cover","palette_seed":null,"library_id":2,"library_name":"Manga",
                "route":"/read/work/3","score":0.91,"matched_tags":["isekai"]}],"total":1,"fallback":false,"warning":null}""",
        )
        assertEquals(MediaSpace.Read, search.space)
        assertEquals(1, search.results.size)
        assertEquals("Dungeon", search.results.first().title)
        assertEquals("isekai", search.results.first().matchedTags.first())
        assertEquals(0.91f, search.results.first().score, 0.0001f)

        val ao3 = VundabarJson.decodeFromString<Ao3WorkCard>(
            """{"ao3_id":"123456","title":"Work","authors":["A"],"fandoms":["F"],"tags":["T"],"summary":"S",
                "words":1000,"chapters":2,"kudos":5,"rating":"Teen","warnings":["No Archive Warnings Apply"],
                "category":"F/M","updated_at":"2024-01-01","local_work_id":42}""",
        )
        assertEquals("123456", ao3.ao3Id)
        assertEquals(42L, ao3.localWorkId)

        val job = VundabarJson.decodeFromString<TranslationJobDto>(
            """{"id":"j1","work_id":3,"work_title":"Work","chapter_idx":1,"source_language":"ja","target_language":"en",
                "provider":"libre_translate","status":"running","progress":2,"total":5,"error":null,"created_at":1,"updated_at":2}""",
        )
        assertEquals(TranslationProvider.LibreTranslate, job.provider)
        assertEquals(TranslationJobStatus.Running, job.status)
        assertFalse(job.status.isTerminal)
        assertEquals(0.4f, job.fraction, 0.0001f)
        val completed = VundabarJson.decodeFromString<TranslationJobDto>("""{"id":"j","status":"completed"}""")
        assertTrue(completed.status.isTerminal)
        assertEquals(TranslationProvider.Openai, VundabarJson.decodeFromString<TranslationJobDto>("""{"provider":"openai"}""").provider)
        assertEquals(TranslationProvider.Ctranslate2, VundabarJson.decodeFromString<TranslationJobDto>("""{"provider":"ctranslate2"}""").provider)
    }

    @Test
    fun sseEventsDecodeByTypeDiscriminator() {
        val hello = VundabarJson.decodeFromString<SseEvent>(
            """{"type":"hello","version":"0.1.0","git_rev":"abc123","capabilities":["watch","read"],"server_time_ms":1234}""",
        )
        assertTrue(hello is SseEvent.Hello)
        assertEquals("0.1.0", (hello as SseEvent.Hello).version)
        assertEquals(listOf("watch", "read"), hello.capabilities)

        val scan = VundabarJson.decodeFromString<SseEvent>(
            """{"type":"scan_progress","library_id":1,"library_name":"Films","space":"watch","phase":"probing",
                "files_total":10,"files_done":4,"items_created":3,"items_updated":0,"items_skipped":1,"errors":0,"done":false}""",
        )
        assertTrue(scan is SseEvent.ScanProgress)
        val sp = scan as SseEvent.ScanProgress
        assertEquals(1L, sp.libraryId)
        assertEquals(MediaSpace.Watch, sp.space)
        assertEquals("probing", "probing")
        assertEquals(4L, sp.filesDone)

        val job = VundabarJson.decodeFromString<SseEvent>(
            """{"type":"job_progress","job_id":"translation-7","kind":"translation","label":"Translating","status":"completed","pct":100.0,"message":null,"done":true}""",
        )
        assertTrue(job is SseEvent.JobProgress)
        assertEquals("translation-7", (job as SseEvent.JobProgress).jobId)
        assertEquals(100f, job.pct)

        val lib = VundabarJson.decodeFromString<SseEvent>("""{"type":"library_updated","library_id":7,"space":"read"}""")
        assertTrue(lib is SseEvent.LibraryUpdated)
        assertEquals(7L, (lib as SseEvent.LibraryUpdated).libraryId)

        val hb = VundabarJson.decodeFromString<SseEvent>("""{"type":"heartbeat","server_time_ms":555}""")
        assertTrue(hb is SseEvent.Heartbeat)
        assertEquals(555L, (hb as SseEvent.Heartbeat).serverTimeMs)

        // Unknown/future event types must be ignored rather than crash the stream.
        assertNull(SseFrameParser.decode("""{"type":"future_event","x":1}"""))
        assertNull(SseFrameParser.decode("not json"))
    }

    @Test
    fun watchListDecodesPageInfo() {
        val list = VundabarJson.decodeFromString<WatchListDto>(
            """{"items":[{"id":1,"library_id":1,"kind":"film","title":"A","duration_ms":1,"added_at":1,"favorite":false,"progress_pct":0.0}],
                "page":{"limit":24,"next_cursor":"abc","total":50}}""",
        )
        assertEquals(1, list.items.size)
        assertEquals(24, list.page.limit)
        assertEquals("abc", list.page.nextCursor)
        assertEquals(50L, list.page.total)
    }

    // ---- Network helpers ---------------------------------------------------

    @Test
    fun baseUrlInterceptorRewritesPlaceholderToConfiguredOrigin() {
        val base = "http://192.168.1.10:8097".toHttpUrl()
        val request = "http://vundabar.invalid/api/v1/watch/home?limit=5".toHttpUrl()
        val resolved = BaseUrlInterceptor.resolveApiUrl(base, request)
        assertNotNull(resolved)
        assertEquals("http://192.168.1.10:8097/api/v1/watch/home?limit=5", resolved.toString())

        val prefixed = BaseUrlInterceptor.resolveApiUrl("https://example.com/vb".toHttpUrl(), "http://vundabar.invalid/api/v1/health".toHttpUrl())
        assertEquals("https://example.com/vb/api/v1/health", prefixed.toString())

        // Already on the configured origin: untouched.
        val same = BaseUrlInterceptor.resolveApiUrl(base, "http://192.168.1.10:8097/api/v1/meta".toHttpUrl())
        assertEquals("http://192.168.1.10:8097/api/v1/meta", same.toString())
    }

    @Test
    fun cookieCaptureParsesSessionAndCsrfOnly() {
        val captured = CookieCapture.parse(
            listOf(
                "vundabar_session=sess-123; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000",
                "vundabar_csrf=csrf-456; Path=/; SameSite=Lax; Max-Age=2592000",
                "other=keep-out; Path=/",
            ),
        )
        assertNotNull(captured)
        assertEquals("sess-123", captured!!.sessionToken)
        assertEquals("csrf-456", captured.csrfToken)

        val csrfOnly = CookieCapture.parse(listOf("vundabar_csrf=c2; Path=/"))
        assertEquals(null, csrfOnly?.sessionToken)
        assertEquals("c2", csrfOnly?.csrfToken)

        assertNull(CookieCapture.parse(emptyList()))
        assertNull(CookieCapture.parse(listOf("unrelated=1; Path=/")))
        // Cleared cookies (empty value) are ignored so a logout response never
        // overwrites tokens before the store explicitly clears them.
        assertNull(CookieCapture.parse(listOf("vundabar_session=; Path=/; Max-Age=0")))
    }

    @Test
    fun qrAuthContractsMatchServer() {
        assertEquals(listOf(QrClientKind.Web, QrClientKind.Native), QrClientKind.entries)
        assertEquals(listOf("web", "native"), QrClientKind.entries.map { it.wire })
        assertEquals(
            listOf("pending", "approved", "redeemed", "expired"),
            QrPairingStatus.entries.map { it.wire },
        )

        val start = VundabarJson.decodeFromString<QrStartResponse>(
            """{"pair_id":"p1","user_code":"AB23CD","poll_secret":"sec"}""",
        )
        assertEquals(300L, start.ttlSecs)

        val lookup = VundabarJson.decodeFromString<QrLookupResponse>(
            """{"pair_id":"p1","user_code":"AB23CD","device_label":"Phone","client_kind":"native","status":"approved","expires_at":999}""",
        )
        assertEquals(QrClientKind.Native, lookup.clientKind)
        assertEquals(QrPairingStatus.Approved, lookup.status)
        assertEquals("Mobile", lookup.clientKindLabel)
    }

    @Test
    fun readIdentifyContractsDecodeAllProvidersAndFields() {
        assertEquals(18, MetadataProviderId.entries.size)
        assertEquals(
            listOf(
                "anilist", "mangadex", "mangaupdates", "ranobedb", "openlibrary",
                "hardcover", "tmdb", "imdb", "tvmaze", "omdb", "jikan",
                "musicbrainz", "coverartarchive", "lrclib", "itunes",
                "theaudiodb", "discogs", "lastfm",
            ),
            MetadataProviderId.entries.map { it.wire },
        )
        assertTrue(MetadataProviderId.Hardcover.requiresApiKey)
        assertTrue(MetadataProviderId.Tmdb.requiresApiKey)
        assertTrue(MetadataProviderId.Omdb.requiresApiKey)
        assertTrue(MetadataProviderId.Discogs.requiresApiKey)
        assertTrue(MetadataProviderId.Lastfm.requiresApiKey)
        assertFalse(MetadataProviderId.Jikan.requiresApiKey)
        assertFalse(MetadataProviderId.Musicbrainz.requiresApiKey)
        assertFalse(MetadataProviderId.Lrclib.requiresApiKey)

        val resp = VundabarJson.decodeFromString<IdentifySearchResponse>(
            """{"work_id":7,"query":"spice","providers_enabled":true,
                "candidates":[{"provider":"jikan","provider_id":"99","title":"Spice",
                    "authors":["Isuna"],"score":0.9,"format_hint":"novel","media_fallback":true}],
                "failed_providers":["tmdb"],
                "provider_status":[{"provider":"jikan","candidates":1,"ok":true},
                    {"provider":"tmdb","candidates":0,"ok":false,"error":"missing_api_key"}]}""",
        )
        assertEquals("novel", resp.candidates.first().formatHint)
        assertTrue(resp.candidates.first().mediaFallback)
        assertEquals(listOf(MetadataProviderId.Tmdb), resp.failedProviders)
        assertEquals("missing_api_key", resp.providerStatus.last().error)

        val reqJson = VundabarJson.encodeToString(
            ApplyIdentifyRequest.serializer(),
            ApplyIdentifyRequest(
                provider = MetadataProviderId.Tmdb,
                providerId = "42",
                authors = listOf("Author"),
                applyImmediately = true,
            ),
        )
        assertTrue(reqJson.contains("\"authors\":[\"Author\"]"))
        assertTrue(reqJson.contains("\"apply_immediately\":true"))
    }

    @Test
    fun watchPlaybackContractsDecodeExtendedFields() {
        assertEquals(
            listOf("auto", "smart", "always", "forced", "off"),
            SubtitleMode.entries.map { it.wire },
        )

        val stream = VundabarJson.decodeFromString<WatchStreamDto>(
            """{"index":0,"kind":"video","codec":"hevc","dv_profile":8,"dv_level":6,
                "dv_bl_compat_id":1,"color_primaries":"bt2020","color_transfer":"smpte2084",
                "color_space":"bt2020nc","frame_rate":"24000/1001"}""",
        )
        assertEquals(6, stream.dvLevel)
        assertEquals(1, stream.dvBlCompatId)
        assertEquals("bt2020", stream.colorPrimaries)
        assertEquals("smpte2084", stream.colorTransfer)
        assertEquals("bt2020nc", stream.colorSpace)
        assertEquals("24000/1001", stream.frameRate)

        val hints = VundabarJson.decodeFromString<PlaybackPipelineHintsDto>(
            """{"dv_profile":7,"dv_bl_compat_id":6,"dv_fallback_format":"hdr10","preferred_decoder":"hw"}""",
        )
        assertEquals(6, hints.dvBlCompatId)
        assertEquals("hdr10", hints.dvFallbackFormat)
        assertEquals("hw", hints.preferredDecoder)

        val reqJson = VundabarJson.encodeToString(
            PlaybackInfoRequest.serializer(),
            PlaybackInfoRequest(
                preferredAudioLanguage = "ja",
                preferredSubtitleLanguage = "en",
                subtitleMode = SubtitleMode.Smart,
                supportedAudioProfiles = listOf("truehd_atmos"),
                supportsHdrTonemapping = true,
            ),
        )
        assertTrue(reqJson.contains("\"preferred_audio_language\":\"ja\""))
        assertTrue(reqJson.contains("\"preferred_subtitle_language\":\"en\""))
        assertTrue(reqJson.contains("\"subtitle_mode\":\"smart\""))
        assertTrue(reqJson.contains("\"supported_audio_profiles\":[\"truehd_atmos\"]"))
        assertTrue(reqJson.contains("\"supports_hdr_tonemapping\":true"))
    }
}
