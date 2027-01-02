package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenHistoryItemDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.feature.listen.playback.ListenQueueTrack
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Queue mapping tests: server `stream_url` pass-through, playable filtering and start-index remapping. */
class ListenPlaybackMappingTest {
    private fun card(
        id: Long,
        title: String = "Track $id",
        streamUrl: String? = "/api/v1/listen/stream/direct/$id",
        coverUrl: String? = "/api/v1/listen/artwork/albums/$id/cover",
        durationMs: Long = 180_000L,
    ) = ListenTrackCard(
        id = id,
        title = title,
        artistId = 3L,
        artistName = "Ada",
        albumId = 2L,
        albumTitle = "Dawn",
        durationMs = durationMs,
        trackNo = id.toInt(),
        discNo = 1,
        libraryId = 4L,
        coverUrl = coverUrl,
        paletteSeed = 0x112233L,
        liked = false,
        audioFileId = id,
        streamUrl = streamUrl,
        addedAt = 10L,
    )

    @Test
    fun toQueueTrackUsesServerStreamUrlVerbatim() {
        val mapped = card(9).toQueueTrack()
        assertEquals(9L, mapped.id)
        assertEquals("Track 9", mapped.title)
        assertEquals("Ada", mapped.artist)
        assertEquals("Dawn", mapped.album)
        assertEquals("/api/v1/listen/artwork/albums/9/cover", mapped.coverUrl)
        assertEquals(180_000L, mapped.durationMs)
        // The raw relative stream URL is handed to the controller, which resolves origin + auth.
        assertEquals("/api/v1/listen/stream/direct/9", mapped.url)
        assertFalse(mapped.isLocalFile)
        assertFalse(mapped.isHls)
        assertEquals(0L, mapped.startPositionMs)
        assertTrue(mapped.hasCover)
    }

    @Test
    fun toQueueTrackKeepsMissingCoverAndAlbumNulls() {
        val mapped = card(3, coverUrl = null).copy(albumTitle = null).toQueueTrack()
        assertNull(mapped.coverUrl)
        assertEquals("", mapped.album)
        assertFalse(mapped.hasCover)
        assertEquals("/api/v1/listen/stream/direct/3", mapped.url)
    }

    @Test
    fun buildPlayRequestSkipsUnplayableTracksAndRemapsStartIndex() {
        val cards = listOf(
            card(1, streamUrl = null),
            card(2, streamUrl = "  "),
            card(3),
            card(4),
            card(5, streamUrl = null),
        )
        // Clicking index 1 (unplayable) starts at the next playable track, id 3.
        val fromUnplayable = buildListenPlayRequest(cards, startIndex = 1, contextLabel = "Album · Dawn")
        assertNotNull(fromUnplayable)
        assertEquals(listOf(3L, 4L), fromUnplayable!!.tracks.map { it.id })
        assertEquals(0, fromUnplayable.startIndex)
        assertEquals("Album · Dawn", fromUnplayable.contextLabel)
        assertEquals("/api/v1/listen/stream/direct/3", fromUnplayable.tracks.first().url)

        // Clicking index 3 keeps the selected track.
        val fromPlayable = buildListenPlayRequest(cards, startIndex = 3, contextLabel = "Album · Dawn")
        assertEquals(1, fromPlayable!!.startIndex)
        assertEquals(4L, fromPlayable.tracks[fromPlayable.startIndex].id)

        // Out-of-range indexes (negative or past the end) fall back to the first playable track.
        assertEquals(0, buildListenPlayRequest(cards, startIndex = 99)!!.startIndex)
        assertEquals(0, buildListenPlayRequest(cards, startIndex = -4)!!.startIndex)
    }

    @Test
    fun buildPlayRequestReturnsNullWhenNothingIsPlayable() {
        val cards = listOf(card(1, streamUrl = null), card(2, streamUrl = ""))
        assertNull(buildListenPlayRequest(cards, 0, "Album"))
        assertNull(buildListenPlayRequest(emptyList(), 0, null))
    }

    @Test
    fun blankContextLabelBecomesNull() {
        val request = buildListenPlayRequest(listOf(card(1)), 0, "   ")
        assertNotNull(request)
        assertNull(request!!.contextLabel)
    }

    @Test
    fun historyTracksMapInDisplayOrder() {
        val items = listOf(
            ListenHistoryItemDto(track = card(7), playedAt = 2L, positionMs = 10L, durationMs = 180_000L, completed = false),
            ListenHistoryItemDto(track = card(8), playedAt = 1L, positionMs = 180_000L, durationMs = 180_000L, completed = true),
        )
        assertEquals(listOf(7L,8L), listenHistoryTracks(items).map { it.id })
        val request = buildListenPlayRequest(listenHistoryTracks(items), 1, "History")
        assertEquals(1, request?.startIndex)
        assertEquals(listOf(7L,8L), request?.tracks?.map { it.id })
    }

    @Test
    fun contextLabelsNameTheQueueSource() {
        val album = ListenAlbumCard(id = 2, title = "Dawn", artistName = "Ada", trackCount = 2, durationMs = 1_000, libraryId = 4)
        val artist = ListenArtistCard(id = 3, name = "Ada", libraryId = 4, albumCount = 2, trackCount = 3)
        assertEquals("Album · Dawn", listenAlbumContextLabel(album))
        assertEquals("Artist · Ada", listenArtistContextLabel(artist))
    }

    @Test
    fun fallbackSeedIsDeterministicAndBoundedTo24Bits() {
        val first = listenFallbackSeed(7L)
        assertEquals(first, listenFallbackSeed(7L))
        assertTrue(first in 0L..0xFFFFFFL)
        assertEquals(0L, listenFallbackSeed(0L))
        assertTrue(listenFallbackSeed(8L) in 0L..0xFFFFFFL)
    }

    @Test
    fun queueKeysStayStableAcrossMovesAndDistinguishDuplicates() {
        val queue = listOf(
            ListenQueueTrack(id = 10),
            ListenQueueTrack(id = 20),
            ListenQueueTrack(id = 10),
        )
        val before = queue.indices.map { listenQueueItemKey(queue, it) }
        assertEquals(listOf("queue-10-0", "queue-20-0", "queue-10-1"), before)

        // Move id 20 to the front: keys follow the tracks, so LazyColumn keeps row identity/focus.
        val moved = listOf(queue[1], queue[0], queue[2])
        val after = moved.indices.map { listenQueueItemKey(moved, it) }
        assertEquals(listOf("queue-20-0", "queue-10-0", "queue-10-1"), after)
        assertEquals(before.toSet(), after.toSet())
    }
}
