package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.LibraryKind
import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenAudioFileDto
import dev.vundabar.mobile.core.network.dto.ListenHistoryItemDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.core.network.dto.MediaSpace
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Pure Listen UI helpers: query maps, pagination transitions, labels and like overlays. */
class ListenUiLogicTest {
    @Test
    fun queryBuildersMatchServerParameters() {
        assertEquals(mapOf("limit" to "48"), listenAlbumsQuery())
        assertEquals(mapOf("limit" to "48", "cursor" to "abc"), listenAlbumsQuery(cursor = "abc"))
        assertEquals(mapOf("limit" to "48"), listenAlbumsQuery(cursor = "   "))
        assertEquals(mapOf("limit" to "48"), listenTracksQuery(cursor = null))
        assertEquals(mapOf("limit" to "48", "cursor" to "next"), listenTracksQuery(cursor = "next"))
        assertEquals(mapOf("limit" to "50"), listenListQuery())
        assertEquals(mapOf("limit" to "50", "cursor" to "c1"), listenListQuery(cursor = "c1"))
        assertEquals(mapOf("limit" to "12", "cursor" to "c2"), listenListQuery(cursor = "c2", limit = 12))
    }

    @Test
    fun pagedStateTransitionsResetAppendAndKeepItemsOnError() {
        val initial: PagedUiState<Int> = PagedUiState(loading = false)
        assertFalse(initial.loading)

        val loadingReset = initial.startListenPage(reset = true)
        assertTrue(loadingReset.loading)
        assertFalse(loadingReset.loadingMore)
        assertTrue(loadingReset.items.isEmpty())

        val first = loadingReset.applyListenPage(listOf(1, 2), nextCursor = "cursor-2")
        assertFalse(first.loading)
        assertFalse(first.loadingMore)
        assertEquals(listOf(1, 2), first.items)
        assertEquals("cursor-2", first.nextCursor)
        assertFalse(first.endReached)
        assertTrue(first.canLoadMore)

        val loadingMore = first.startListenPage(reset = false)
        assertFalse(loadingMore.loading)
        assertTrue(loadingMore.loadingMore)
        assertEquals(listOf(1, 2), loadingMore.items)
        assertNull(loadingMore.error)

        val second = loadingMore.applyListenPage(listOf(3), nextCursor = null)
        assertEquals(listOf(1, 2, 3), second.items)
        assertNull(second.nextCursor)
        assertTrue(second.endReached)
        assertFalse(second.canLoadMore)

        // Blank cursors count as the end of the list, not as another page.
        val blankCursor = PagedUiState<Int>(loading = false).applyListenPage(listOf(9), nextCursor = "  ")
        assertNull(blankCursor.nextCursor)
        assertTrue(blankCursor.endReached)

        // A failed load-more keeps already loaded items and exposes the error.
        val failed = first.startListenPage(reset = false).failListenPage("offline")
        assertEquals(listOf(1, 2), failed.items)
        assertEquals("offline", failed.error)
        assertFalse(failed.loading)
        assertFalse(failed.loadingMore)
        assertFalse(failed.endReached)
        assertEquals("cursor-2", failed.nextCursor)
    }

    @Test
    fun trackSubtitleJoinsArtistAndAlbumWithoutDuplicates() {
        val base = ListenTrackCard(id = 1, title = "Song", artistName = "Ada", albumTitle = "Dawn")
        assertEquals("Ada · Dawn", listenTrackSubtitle(base))
        assertEquals("Ada", listenTrackSubtitle(base.copy(albumTitle = null)))
        assertEquals("Ada", listenTrackSubtitle(base.copy(albumTitle = "   ")))
        assertEquals("Ada", listenTrackSubtitle(base.copy(albumTitle = "Ada")))
        assertEquals("Unknown Artist · Dawn", listenTrackSubtitle(base.copy(artistName = "  ")))
        assertEquals("Unknown Artist", listenTrackSubtitle(base.copy(artistName = "", albumTitle = null)))
    }

    @Test
    fun albumMetaIncludesYearTrackCountAndRuntime() {
        val album = ListenAlbumCard(
            id = 2,
            title = "Dawn",
            artistName = "Ada",
            year = 2024,
            trackCount = 2,
            durationMs = 380_000L,
            libraryId = 4,
        )
        assertEquals("2024 · 2 tracks · 6m", listenAlbumMeta(album))
        assertEquals("1 track · 1h 5m", listenAlbumMeta(album.copy(year = null, trackCount = 1, durationMs = 3_900_000L)))
        assertEquals("3 tracks", listenAlbumMeta(album.copy(year = null, trackCount = 3, durationMs = 0L)))
    }

    @Test
    fun artistAndLibraryMetadataArePluralized() {
        val artist = ListenArtistCard(id = 3, name = "Ada", libraryId = 4, albumCount = 2, trackCount = 3)
        assertEquals("2 albums · 3 tracks", listenArtistMeta(artist))
        assertEquals("1 album · 1 track", listenArtistMeta(artist.copy(albumCount = 1, trackCount = 1)))

        val library = LibraryDto(id = 4, name = "Music", space = MediaSpace.Listen, kind = LibraryKind.Music, entryCount = 42)
        assertEquals("Music · 42 tracks", listenLibrarySubtitle(library))
        assertEquals("Music · 1 track", listenLibrarySubtitle(library.copy(entryCount = 1)))
        assertEquals("Music", listenLibrarySubtitle(library.copy(entryCount = null)))
        assertNull(listenLibrarySubtitle(null))
    }

    @Test
    fun historySubtitleDescribesCompletionAndRelativeTime() {
        val now = 1_700_000_000_000L
        val twoHoursAgo = now - 2 * 3_600_000L
        val track = ListenTrackCard(id = 7, title = "Song", artistName = "Ada")

        val completed = ListenHistoryItemDto(
            track = track,
            playedAt = twoHoursAgo,
            positionMs = 180_000L,
            durationMs = 180_000L,
            completed = true,
        )
        assertEquals("Played · 2h ago · Ada", listenHistorySubtitle(completed, nowMs = now))

        val paused = completed.copy(completed = false, positionMs = 83_000L)
        assertEquals("Paused at 1:23 · 2h ago · Ada", listenHistorySubtitle(paused, nowMs = now))

        val started = completed.copy(completed = false, positionMs = 0L, track = track.copy(artistName = " "))
        assertEquals("Started · 2h ago", listenHistorySubtitle(started, nowMs = now))

        val justNow = completed.copy(playedAt = now - 5_000L)
        assertEquals("Played · just now · Ada", listenHistorySubtitle(justNow, nowMs = now))
    }

    @Test
    fun audioSummaryDescribesLosslessTechnicalFacts() {
        val flac = ListenAudioFileDto(
            id = 9,
            container = "flac",
            codec = "flac",
            sampleRate = 44_100,
            channels = 2,
            bitsPerSample = 16,
            bitRate = 900_000L,
            isLossless = true,
        )
        assertEquals("FLAC · 44.1 kHz · 16-bit · 900 kbps · Lossless", listenAudioSummary(flac))

        val aac = ListenAudioFileDto(id = 10, container = "m4a", codec = "aac", sampleRate = 48_000, bitRate = 128_000L)
        assertEquals("M4A · AAC · 48.0 kHz · 128 kbps", listenAudioSummary(aac))

        assertNull(listenAudioSummary(null))
        assertNull(listenAudioSummary(ListenAudioFileDto(id = 11)))
    }

    @Test
    fun likeOverlaysUpdateOnlyTheMatchingTrack() {
        val tracks = listOf(
            ListenTrackCard(id = 1, title = "One", liked = false),
            ListenTrackCard(id = 2, title = "Two", liked = true),
        )
        val liked = tracks.withTrackLiked(1L, true)
        assertTrue(liked[0].liked)
        assertTrue(liked[1].liked)
        assertEquals("One", liked[0].title)
        assertFalse(tracks.withTrackLiked(2L, false)[1].liked)
        assertEquals(tracks, tracks.withTrackLiked(99L, true))

        val history = listOf(
            ListenHistoryItemDto(track = tracks[0], playedAt = 1L),
            ListenHistoryItemDto(track = tracks[1], playedAt = 2L),
        )
        val updated = history.withHistoryLiked(1L, true)
        assertTrue(updated[0].track.liked)
        assertEquals(1L, updated[0].playedAt)
        assertTrue(updated[1].track.liked)
    }

    @Test
    fun queueMoveTargetsRespectBounds() {
        assertEquals(0, nextQueueMoveIndex(1, -1, 3))
        assertEquals(2, nextQueueMoveIndex(1, 1, 3))
        assertNull(nextQueueMoveIndex(0, -1, 3))
        assertNull(nextQueueMoveIndex(2, 1, 3))
        assertNull(nextQueueMoveIndex(1, 0, 3))
        assertNull(nextQueueMoveIndex(-1, 1, 3))
        assertNull(nextQueueMoveIndex(0, 1, 0))
    }

    @Test
    fun repeatLabelsCoverAllModesAndUnknownValues() {
        assertEquals("Off", listenRepeatLabel("off"))
        assertEquals("All", listenRepeatLabel("all"))
        assertEquals("One", listenRepeatLabel("one"))
        assertEquals("One", listenRepeatLabel("ONE"))
        assertEquals("Off", listenRepeatLabel(null))
        assertEquals("Off", listenRepeatLabel("bogus"))
    }
}
