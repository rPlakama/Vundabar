package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.dto.ListenAlbumDetailDto
import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistDetailDto
import dev.vundabar.mobile.core.network.dto.ListenHistoryListDto
import dev.vundabar.mobile.core.network.dto.ListenHomeDto
import dev.vundabar.mobile.core.network.dto.ListenLikeRequest
import dev.vundabar.mobile.core.network.dto.ListenProgressUpdateRequest
import dev.vundabar.mobile.core.network.dto.ListenProgressUpdateResponse
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.core.network.dto.ListenTrackDetailDto
import dev.vundabar.mobile.core.network.dto.ListenTrackListDto
import dev.vundabar.mobile.core.network.dto.ListenTracksPage
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.LibraryKind
import dev.vundabar.mobile.core.network.dto.VundabarJson
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Wire-contract tests for `ListenDtos.kt`: every DTO decodes the exact JSON
 * shape emitted by `server/crates/vundabar-types/src/listen.rs` (snake_case,
 * nullable `cover_url` / `stream_url` / `palette`, omitted options) and
 * encodes the exact request bodies the server expects.
 */
class ListenDtosTest {
    private val trackJson = """
        {"id":7,"title":"Morning Light","artist_id":3,"artist_name":"Ada","album_id":2,
         "album_title":"Dawn","duration_ms":180000,"track_no":1,"disc_no":1,"library_id":4,
         "cover_url":"/api/v1/listen/artwork/albums/2/cover","palette_seed":4281575065,
         "liked":true,"audio_file_id":9,"stream_url":"/api/v1/listen/stream/direct/9",
         "added_at":1700000000000,"unknown_future_field":"ignored"}
    """.trimIndent()

    @Test
    fun trackCardDecodesAllStableWireFields() {
        val card: ListenTrackCard = VundabarJson.decodeFromString(trackJson)
        assertEquals(7L, card.id)
        assertEquals("Morning Light", card.title)
        assertEquals(3L, card.artistId)
        assertEquals("Ada", card.artistName)
        assertEquals(2L, card.albumId)
        assertEquals("Dawn", card.albumTitle)
        assertEquals(180_000L, card.durationMs)
        assertEquals(1, card.trackNo)
        assertEquals(1, card.discNo)
        assertEquals(4L, card.libraryId)
        assertEquals("/api/v1/listen/artwork/albums/2/cover", card.coverUrl)
        assertEquals(4_281_575_065L, card.paletteSeed)
        assertTrue(card.liked)
        assertEquals(9L, card.audioFileId)
        assertEquals("/api/v1/listen/stream/direct/9", card.streamUrl)
        assertEquals(1_700_000_000_000L, card.addedAt)
        assertTrue(card.playable)
    }

    @Test
    fun trackCardToleratesNullsAndMissingOptionalFields() {
        val card: ListenTrackCard = VundabarJson.decodeFromString("""{"id":1}""")
        assertEquals(1L, card.id)
        assertEquals("", card.title)
        assertEquals("", card.artistName)
        assertNull(card.artistId)
        assertNull(card.albumId)
        assertNull(card.albumTitle)
        assertNull(card.coverUrl)
        assertNull(card.paletteSeed)
        assertNull(card.audioFileId)
        assertNull(card.streamUrl)
        assertFalse(card.liked)
        assertEquals(1, card.discNo)
        assertFalse(card.playable)

        val blank = VundabarJson.decodeFromString<ListenTrackCard>(
            """{"id":2,"stream_url":"   ","cover_url":null}""",
        )
        assertFalse(blank.playable)
    }

    @Test
    fun homeDecodesLibrariesShelvesAndContinueTracks() {
        val home: ListenHomeDto = VundabarJson.decodeFromString(
            """
            {"libraries":[{"id":4,"name":"Music","space":"listen","kind":"music","root_path":"/music",
                           "options":{},"declarative":true,"created_at":1,"entry_count":2,"cover_url":null}],
             "recent_tracks":[{"id":7,"title":"Morning Light","artist_name":"Ada","album_id":2,
                               "album_title":"Dawn","duration_ms":180000,"library_id":4,
                               "cover_url":null,"palette_seed":null,"liked":false,
                               "stream_url":"/api/v1/listen/stream/direct/9","added_at":10}],
             "recent_albums":[{"id":2,"title":"Dawn","artist_id":3,"artist_name":"Ada","year":2024,
                               "track_count":2,"duration_ms":380000,"library_id":4,
                               "cover_url":null,"palette_seed":null,"added_at":10}],
             "continue_tracks":[{"id":8,"title":"Evening","artist_name":"Ada","album_title":"Dawn",
                                 "duration_ms":200000,"library_id":4,"liked":true}]}
            """.trimIndent(),
        )
        assertEquals(1, home.libraries.size)
        val library = home.libraries.first()
        assertEquals(MediaSpace.Listen, library.space)
        assertEquals(LibraryKind.Music, library.kind)
        assertEquals(2L, library.entryCount)
        assertNull(library.coverUrl)
        assertEquals(1, home.recentTracks.size)
        assertEquals("/api/v1/listen/stream/direct/9", home.recentTracks.first().streamUrl)
        assertEquals(1, home.continueTracks.size)
        assertTrue(home.continueTracks.first().liked)
        assertTrue(home.continueTracks.first().streamUrl.isNullOrBlank())

        val empty: ListenHomeDto = VundabarJson.decodeFromString("{}")
        assertTrue(empty.libraries.isEmpty())
        assertTrue(empty.recentTracks.isEmpty())
        assertTrue(empty.recentAlbums.isEmpty())
        assertTrue(empty.continueTracks.isEmpty())
    }

    @Test
    fun albumDetailDecodesTracksPageAndNullablePalette() {
        val detail: ListenAlbumDetailDto = VundabarJson.decodeFromString(
            """
            {"album":{"id":2,"title":"Dawn","artist_id":3,"artist_name":"Ada","year":2024,
                      "track_count":2,"duration_ms":380000,"library_id":4,
                      "cover_url":"/api/v1/listen/artwork/albums/2/cover","palette_seed":4281575065},
             "tracks":[{"id":7,"title":"Morning Light","artist_name":"Ada","album_title":"Dawn",
                        "duration_ms":180000,"track_no":1,"disc_no":1,"library_id":4,
                        "stream_url":"/api/v1/listen/stream/direct/9","liked":false},
                       {"id":8,"title":"Evening","artist_name":"Ada","album_title":"Dawn",
                        "duration_ms":200000,"track_no":2,"disc_no":1,"library_id":4,
                        "stream_url":"/api/v1/listen/stream/direct/10","liked":true}],
             "palette":{"seed_argb":4281575065,"source_hex":"#336699","dark":{},"light":{}}}
            """.trimIndent(),
        )
        assertEquals("Dawn", detail.album.title)
        assertEquals(2024, detail.album.year)
        assertEquals(2L, detail.album.trackCount)
        assertEquals(2, detail.tracks.size)
        assertEquals(listOf(7L, 8L), detail.tracks.map { it.id })
        assertEquals(4_281_575_065L, detail.palette?.seedArgb)
        assertEquals("#336699", detail.palette?.sourceHex)

        val withoutCover: ListenAlbumDetailDto = VundabarJson.decodeFromString(
            """{"album":{"id":5,"title":"First","artist_name":"Beta","track_count":1,"duration_ms":1000,"library_id":4,"cover_url":null},"tracks":[],"palette":null}""",
        )
        assertNull(withoutCover.album.coverUrl)
        assertNull(withoutCover.palette)
        assertTrue(withoutCover.tracks.isEmpty())
    }

    @Test
    fun artistDetailAndTrackDetailDecode() {
        val artist: ListenArtistDetailDto = VundabarJson.decodeFromString(
            """
            {"artist":{"id":3,"name":"Ada","library_id":4,"album_count":2,"track_count":3,
                       "cover_url":"/api/v1/listen/artwork/albums/2/cover","palette_seed":4281575065},
             "albums":[{"id":2,"title":"Dawn","artist_id":3,"artist_name":"Ada","year":2024,
                        "track_count":2,"duration_ms":380000,"library_id":4,"cover_url":null}],
             "tracks":[],"palette":null}
            """.trimIndent(),
        )
        assertEquals("Ada", artist.artist.name)
        assertEquals(2L, artist.artist.albumCount)
        assertEquals(3L, artist.artist.trackCount)
        assertEquals(1, artist.albums.size)

        val track: ListenTrackDetailDto = VundabarJson.decodeFromString(
            """
            {"track":{"id":7,"title":"Morning Light","artist_id":3,"artist_name":"Ada","album_id":2,
                      "album_title":"Dawn","duration_ms":180000,"track_no":1,"disc_no":1,"library_id":4,
                      "cover_url":null,"palette_seed":null,"liked":true,"audio_file_id":9,
                      "stream_url":"/api/v1/listen/stream/direct/9","added_at":5},
             "audio":{"id":9,"track_id":7,"library_id":4,"container":"flac","codec":"flac",
                      "sample_rate":44100,"channels":2,"bits_per_sample":16,"bit_rate":900000,
                      "duration_ms":180000,"is_lossless":true,"fs_size":42000000,
                      "has_embedded_cover":true,"stream_url":"/api/v1/listen/stream/direct/9"},
             "genres":["Ambient"],"progress":{"position_ms":42000,"duration_ms":180000,"completed":false,"updated_at":99},
             "play_count":3,"last_played_at":100,"overview":"A calm opener.",
             "album_artist_name":"Ada","palette":null}
            """.trimIndent(),
        )
        assertEquals(7L, track.track.id)
        assertEquals(9L, track.audio?.id)
        assertTrue(track.audio?.isLossless == true)
        assertEquals(44_100, track.audio?.sampleRate)
        assertEquals(listOf("Ambient"), track.genres)
        assertEquals(42_000L, track.progress?.positionMs)
        assertEquals(3L, track.playCount)
        assertEquals("A calm opener.", track.overview)
        assertNull(track.palette)

        val bare: ListenTrackDetailDto = VundabarJson.decodeFromString(
            """{"track":{"id":1},"audio":null,"genres":[],"progress":null,"play_count":0,"last_played_at":null}""",
        )
        assertNull(bare.audio)
        assertTrue(bare.genres.isEmpty())
        assertNull(bare.progress)
        assertNull(bare.lastPlayedAt)
    }

    @Test
    fun pagesLikesAndHistoryDecodeCursorFields() {
        val page: ListenTracksPage = VundabarJson.decodeFromString(
            """
            {"library":{"id":4,"name":"Music","space":"listen","kind":"music","entry_count":53},
             "items":[{"id":7,"title":"Morning Light","artist_name":"Ada"}],
             "page":{"limit":48,"next_cursor":"abc","total":53},
             "next_cursor":"abc"}
            """.trimIndent(),
        )
        assertEquals("Music", page.library.name)
        assertEquals(1, page.items.size)
        assertEquals("abc", page.nextCursor)
        assertEquals("abc", page.page.nextCursor)
        assertEquals(53L, page.page.total)

        val likes: ListenTrackListDto = VundabarJson.decodeFromString(
            """{"items":[{"id":7,"title":"Morning Light","liked":true}],"page":{"limit":50,"next_cursor":null,"total":null}}""",
        )
        assertEquals(1, likes.items.size)
        assertTrue(likes.items.first().liked)
        assertNull(likes.page.nextCursor)

        val history: ListenHistoryListDto = VundabarJson.decodeFromString(
            """
            {"items":[{"track":{"id":7,"title":"Morning Light","artist_name":"Ada"},"played_at":1700000000000,
                       "position_ms":180000,"duration_ms":180000,"completed":true}],
             "page":{"limit":50,"next_cursor":null,"total":null}}
            """.trimIndent(),
        )
        val item = history.items.single()
        assertEquals(7L, item.track.id)
        assertEquals(1_700_000_000_000L, item.playedAt)
        assertEquals(180_000L, item.positionMs)
        assertTrue(item.completed)
    }

    @Test
    fun progressAndLikeRequestBodiesMatchServerContract() {
        val full = VundabarJson.encodeToString(
            ListenProgressUpdateRequest(positionMs = 42_000L, durationMs = 180_000L, completed = false),
        )
        val fullObject = Json.parseToJsonElement(full).jsonObject
        assertEquals("42000", fullObject["position_ms"].toString())
        assertEquals("180000", fullObject["duration_ms"].toString())
        // encodeDefaults = false: `completed = false` is omitted and the server defaults it to false.
        assertEquals(null, fullObject["completed"])

        // explicitNulls = false: an unknown duration is omitted, not sent as null.
        val minimal = VundabarJson.encodeToString(ListenProgressUpdateRequest(positionMs = 0L, completed = true))
        val minimalObject = Json.parseToJsonElement(minimal).jsonObject
        assertEquals(setOf("position_ms", "completed"), minimalObject.keys)
        assertEquals("0", minimalObject["position_ms"].toString())
        assertEquals("true", minimalObject["completed"].toString())

        // An explicit completion with duration keeps all three fields.
        val completed = Json.parseToJsonElement(
            VundabarJson.encodeToString(ListenProgressUpdateRequest(180_000L, 180_000L, true)),
        ).jsonObject
        assertEquals("180000", completed["position_ms"].toString())
        assertEquals("180000", completed["duration_ms"].toString())
        assertEquals("true", completed["completed"].toString())

        val like = VundabarJson.encodeToString(ListenLikeRequest(liked = true))
        assertEquals("""{"liked":true}""", like)
        // Unlike must still send the field explicitly (the server requires `liked`).
        assertEquals("""{"liked":false}""", VundabarJson.encodeToString(ListenLikeRequest(liked = false)))

        val response: ListenProgressUpdateResponse = VundabarJson.decodeFromString(
            """{"progress":{"position_ms":180000,"duration_ms":180000,"completed":true,"updated_at":123},
                "history_recorded":true,"play_count":4}""",
        )
        assertTrue(response.progress.completed)
        assertTrue(response.historyRecorded)
        assertEquals(4L, response.playCount)
        assertEquals(123L, response.progress.updatedAt)
    }

    @Test
    fun albumCardRoundTripsWithNullCover() {
        val card = ListenAlbumCard(
            id = 5,
            title = "First",
            artistId = null,
            artistName = "Beta",
            year = null,
            trackCount = 1,
            durationMs = 1000,
            libraryId = 4,
            coverUrl = null,
            paletteSeed = null,
            addedAt = 3,
        )
        val encoded = VundabarJson.encodeToString(card)
        val back = VundabarJson.decodeFromString<ListenAlbumCard>(encoded)
        assertEquals(card, back)
    }
}
