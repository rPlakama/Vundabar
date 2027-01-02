package dev.vundabar.mobile.feature.listen.playback

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure JVM tests for [ListenMedia3Mapping]: controller state -> Media3
 * `SimpleBasePlayer.State` (timeline/queue, current item, metadata, transport
 * flags, position/duration, repeat/shuffle, error, available commands),
 * MediaItem queue round-tripping and the range-move step planner.
 */
class ListenMedia3MappingTest {
    private val one = testTrack(
        1L,
        title = "One",
        artist = "Artist 1",
        album = "Album 1",
        coverUrl = "/api/v1/listen/cover/1",
        durationMs = 120_000L,
    )
    private val two = testTrack(
        2L,
        title = "Two",
        artist = "Artist 2",
        album = "Album 2",
        coverUrl = "/api/v1/listen/cover/2",
        durationMs = 180_000L,
    )
    private val three = testTrack(
        3L,
        title = "Three",
        artist = "Artist 3",
        album = "Album 3",
        durationMs = 200_000L,
    )

    private fun listenState(
        queue: List<ListenQueueTrack> = emptyList(),
        currentIndex: Int = if (queue.isEmpty()) -1 else 0,
        isPlaying: Boolean = false,
        isBuffering: Boolean = false,
        isEnded: Boolean = false,
        positionMs: Long = 0L,
        durationMs: Long = queue.getOrNull(currentIndex)?.durationMs ?: 0L,
        shuffle: Boolean = false,
        repeat: String = ListenRepeat.OFF,
        error: String? = null,
        contextLabel: String? = null,
        isNative: Boolean = true,
    ): ListenPlaybackState = ListenPlaybackState(
        queue = queue,
        currentIndex = currentIndex,
        current = queue.getOrNull(currentIndex),
        isPlaying = isPlaying,
        isBuffering = isBuffering,
        positionMs = positionMs,
        durationMs = durationMs,
        shuffle = shuffle,
        repeat = repeat,
        error = error,
        isNative = isNative,
        contextLabel = contextLabel,
        isEnded = isEnded,
    )

    private fun windowDurationMs(state: androidx.media3.common.SimpleBasePlayer.State, index: Int): Long =
        state.timeline.getWindow(index, Timeline.Window()).durationMs

    // ---------------------------------------------------------------------
    // State mapping
    // ---------------------------------------------------------------------

    @Test
    fun emptyStateMapsToIdleWithEmptyTimelineAndNoPosition() {
        val mapped = ListenMedia3Mapping.mapState(listenState(emptyList()))

        assertEquals(Player.STATE_IDLE, mapped.playbackState)
        assertFalse(mapped.playWhenReady)
        assertFalse(mapped.isLoading)
        assertNull(mapped.playerError)
        assertTrue(mapped.timeline.isEmpty())
        assertEquals(C.INDEX_UNSET, mapped.currentMediaItemIndex)
        assertEquals(0L, mapped.contentPositionMsSupplier.get())
        assertTrue(mapped.getPlaylist().isEmpty())
        assertEquals(MediaMetadata.EMPTY, mapped.playlistMetadata)
    }

    @Test
    fun playingStateMapsQueueTimelineMetadataTransportAndProgress() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(
                queue = listOf(one, two, three),
                currentIndex = 1,
                isPlaying = true,
                positionMs = 42_000L,
                shuffle = true,
                repeat = ListenRepeat.ALL,
                contextLabel = "Album · Mix",
                isNative = true,
            ),
        )

        assertEquals(Player.STATE_READY, mapped.playbackState)
        assertTrue(mapped.playWhenReady)
        assertFalse(mapped.isLoading)
        assertNull(mapped.playerError)
        assertEquals(1, mapped.currentMediaItemIndex)
        assertEquals(3, mapped.timeline.windowCount)
        assertEquals(42_000L, mapped.contentPositionMsSupplier.get())
        assertEquals(Player.REPEAT_MODE_ALL, mapped.repeatMode)
        assertTrue(mapped.shuffleModeEnabled)

        // Queue -> MediaItems (ids, order, per-item metadata and track numbers).
        val playlist = mapped.getPlaylist()
        assertEquals(listOf("1", "2", "3"), playlist.map { it.mediaItem.mediaId })
        val itemMetadata = playlist.map { requireNotNull(it.mediaMetadata) { "playlist item metadata missing" } }
        assertEquals(listOf(1, 2, 3), itemMetadata.map { it.trackNumber })
        assertEquals(listOf(3, 3, 3), itemMetadata.map { it.totalTrackCount })
        assertEquals("One", itemMetadata[0].title.toString())
        assertEquals("Artist 1", itemMetadata[0].artist.toString())
        assertEquals("Album 1", itemMetadata[0].albumTitle.toString())
        assertEquals("Album · Mix", itemMetadata[0].subtitle.toString())
        assertEquals(120_000L, itemMetadata[0].durationMs)
        assertEquals("Two", itemMetadata[1].title.toString())
        assertEquals("Three", itemMetadata[2].title.toString())

        // Current metadata is the current queue item's metadata.
        assertEquals("Two", mapped.currentMetadata.title.toString())
        assertEquals("Artist 2", mapped.currentMetadata.artist.toString())
        assertEquals("Album 2", mapped.currentMetadata.albumTitle.toString())
        assertEquals("Album · Mix", mapped.currentMetadata.subtitle.toString())
        assertEquals("Album · Mix", mapped.playlistMetadata.title.toString())

        // Timeline durations: track metadata for other items, engine snapshot for the current one.
        assertEquals(120_000L, windowDurationMs(mapped, 0))
        assertEquals(180_000L, windowDurationMs(mapped, 1))
        assertEquals(200_000L, windowDurationMs(mapped, 2))

        // Audio attributes for MediaSession / focus policies; seek increments.
        assertEquals(C.USAGE_MEDIA, mapped.audioAttributes.usage)
        assertEquals(C.AUDIO_CONTENT_TYPE_MUSIC, mapped.audioAttributes.contentType)
        assertEquals(10_000L, mapped.seekBackIncrementMs)
        assertEquals(10_000L, mapped.seekForwardIncrementMs)
        assertEquals(LISTEN_RESTART_THRESHOLD_MS, mapped.maxSeekToPreviousPositionMs)
    }

    @Test
    fun currentItemDurationPrefersEngineSnapshotOverTrackMetadata() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(
                queue = listOf(one, two),
                currentIndex = 0,
                isPlaying = true,
                durationMs = 95_500L,
            ),
        )
        // Engine-reported duration wins for the current window; other items keep track metadata.
        assertEquals(95_500L, windowDurationMs(mapped, 0))
        assertEquals(180_000L, windowDurationMs(mapped, 1))
    }

    @Test
    fun bufferingStateMapsToBufferingWithPlayWhenReadyAndLoading() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(queue = listOf(one, two), currentIndex = 0, isBuffering = true, positionMs = 1_000L),
        )
        assertEquals(Player.STATE_BUFFERING, mapped.playbackState)
        assertTrue(mapped.playWhenReady)
        assertTrue(mapped.isLoading)
        assertNull(mapped.playerError)
    }

    @Test
    fun pausedStateMapsToReadyPausedWithPositionAndNoLoading() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(queue = listOf(one, two), currentIndex = 1, positionMs = 12_345L),
        )
        assertEquals(Player.STATE_READY, mapped.playbackState)
        assertFalse(mapped.playWhenReady)
        assertFalse(mapped.isLoading)
        assertNull(mapped.playerError)
        assertEquals(1, mapped.currentMediaItemIndex)
        assertEquals(12_345L, mapped.contentPositionMsSupplier.get())
    }

    @Test
    fun endedStateMapsToEndedWithPlayWhenReadyFalse() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(
                queue = listOf(one, two),
                currentIndex = 1,
                isEnded = true,
                positionMs = 180_000L,
            ),
        )
        assertEquals(Player.STATE_ENDED, mapped.playbackState)
        assertFalse(mapped.playWhenReady)
        assertFalse(mapped.isLoading)
        assertNull(mapped.playerError)
        assertEquals(180_000L, mapped.contentPositionMsSupplier.get())
    }

    @Test
    fun errorStateMapsToIdleWithPlaybackExceptionAndForcesIdleFlags() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(
                queue = listOf(one, two),
                currentIndex = 0,
                isBuffering = true,
                error = "decoder init failed",
            ),
        )
        // Media3 only permits player errors in STATE_IDLE.
        assertEquals(Player.STATE_IDLE, mapped.playbackState)
        assertFalse(mapped.playWhenReady)
        assertFalse(mapped.isLoading)
        val error = mapped.playerError
        assertNotNull(error)
        assertEquals("decoder init failed", error?.message)
        assertEquals(PlaybackException.ERROR_CODE_UNSPECIFIED, error?.errorCode)
    }

    @Test
    fun unavailableEngineErrorMapsToPlaybackExceptionWithVisibleQueue() {
        val mapped = ListenMedia3Mapping.mapState(
            listenState(
                queue = listOf(one, two),
                currentIndex = 1,
                error = ListenPlaybackErrors.NATIVE_UNAVAILABLE,
                isNative = false,
            ),
        )
        assertEquals(Player.STATE_IDLE, mapped.playbackState)
        assertEquals(ListenPlaybackErrors.NATIVE_UNAVAILABLE, mapped.playerError?.message)
        assertEquals(2, mapped.timeline.windowCount)
        assertEquals(1, mapped.currentMediaItemIndex)
    }

    @Test
    fun invalidCurrentIndexFallsBackToFirstItemAndEmptyQueueUsesUnset() {
        val outOfRange = ListenMedia3Mapping.mapState(
            listenState(queue = listOf(one, two), currentIndex = 9, isPlaying = false),
        )
        assertEquals(0, outOfRange.currentMediaItemIndex)
        assertEquals("One", outOfRange.currentMetadata.title.toString())

        val empty = ListenMedia3Mapping.mapState(listenState(emptyList(), isPlaying = true))
        assertEquals(C.INDEX_UNSET, empty.currentMediaItemIndex)
        assertEquals(Player.STATE_IDLE, empty.playbackState)
        assertFalse(empty.playWhenReady)
    }

    // ---------------------------------------------------------------------
    // Repeat / shuffle mapping
    // ---------------------------------------------------------------------

    @Test
    fun repeatModeMapsOffAllOneAndToleratesUnknownStrings() {
        assertEquals(Player.REPEAT_MODE_OFF, ListenMedia3Mapping.repeatMode(ListenRepeat.OFF))
        assertEquals(Player.REPEAT_MODE_ALL, ListenMedia3Mapping.repeatMode(ListenRepeat.ALL))
        assertEquals(Player.REPEAT_MODE_ONE, ListenMedia3Mapping.repeatMode(ListenRepeat.ONE))
        assertEquals(Player.REPEAT_MODE_ALL, ListenMedia3Mapping.repeatMode("ALL"))
        assertEquals(Player.REPEAT_MODE_OFF, ListenMedia3Mapping.repeatMode("bogus"))
        assertEquals(Player.REPEAT_MODE_OFF, ListenMedia3Mapping.repeatMode(""))
    }

    @Test
    fun repeatStringMapsMedia3ModesAndFallsBackToOff() {
        assertEquals(ListenRepeat.OFF, ListenMedia3Mapping.repeatString(Player.REPEAT_MODE_OFF))
        assertEquals(ListenRepeat.ALL, ListenMedia3Mapping.repeatString(Player.REPEAT_MODE_ALL))
        assertEquals(ListenRepeat.ONE, ListenMedia3Mapping.repeatString(Player.REPEAT_MODE_ONE))
        assertEquals(ListenRepeat.OFF, ListenMedia3Mapping.repeatString(42))
    }

    @Test
    fun stateRepeatAndShuffleProjectIntoSimpleBasePlayerState() {
        fun mapped(repeat: String, shuffle: Boolean) = ListenMedia3Mapping.mapState(
            listenState(queue = listOf(one), isPlaying = true, repeat = repeat, shuffle = shuffle),
        )

        assertEquals(Player.REPEAT_MODE_ONE, mapped(ListenRepeat.ONE, true).repeatMode)
        assertTrue(mapped(ListenRepeat.ONE, true).shuffleModeEnabled)
        assertEquals(Player.REPEAT_MODE_ALL, mapped(ListenRepeat.ALL, false).repeatMode)
        assertFalse(mapped(ListenRepeat.ALL, false).shuffleModeEnabled)
        assertEquals(Player.REPEAT_MODE_OFF, mapped("", false).repeatMode)
    }

    // ---------------------------------------------------------------------
    // Available commands
    // ---------------------------------------------------------------------

    @Test
    fun availableCommandsAdvertiseHandledSurfaceAndExcludeUnsupportedVolumeSpeed() {
        // `Player.Commands` is backed by android.util.SparseBooleanArray, a stub on
        // the JVM, so assert the pure code list and only smoke-check that building
        // the real Media3 Commands object does not throw.
        val commands = ListenMedia3Mapping.availableCommandCodes.toSet()
        listOf(
            Player.COMMAND_PLAY_PAUSE,
            Player.COMMAND_PREPARE,
            Player.COMMAND_STOP,
            Player.COMMAND_SEEK_TO_DEFAULT_POSITION,
            Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_PREVIOUS,
            Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
            Player.COMMAND_SEEK_TO_NEXT,
            Player.COMMAND_SEEK_TO_MEDIA_ITEM,
            Player.COMMAND_SEEK_BACK,
            Player.COMMAND_SEEK_FORWARD,
            Player.COMMAND_SET_SHUFFLE_MODE,
            Player.COMMAND_SET_REPEAT_MODE,
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
            Player.COMMAND_GET_TIMELINE,
            Player.COMMAND_GET_METADATA,
            Player.COMMAND_GET_AUDIO_ATTRIBUTES,
            Player.COMMAND_SET_MEDIA_ITEM,
            Player.COMMAND_CHANGE_MEDIA_ITEMS,
            Player.COMMAND_RELEASE,
        ).forEach { command ->
            assertTrue("expected command $command", commands.contains(command))
        }
        listOf(
            Player.COMMAND_SET_VOLUME,
            Player.COMMAND_SET_SPEED_AND_PITCH,
            Player.COMMAND_SET_TRACK_SELECTION_PARAMETERS,
            Player.COMMAND_SET_AUDIO_ATTRIBUTES,
        ).forEach { command ->
            assertFalse("unexpected command $command", commands.contains(command))
        }
        assertEquals(ListenMedia3Mapping.availableCommandCodes.size, commands.size)
        assertNotNull(ListenMedia3Mapping.availableCommands())
    }

    // ---------------------------------------------------------------------
    // Queue <-> MediaItem mapping
    // ---------------------------------------------------------------------

    @Test
    fun queueKeyIsUniqueForDuplicateIdsAndStableAcrossMoves() {
        val duplicate = one.copy(artist = "Artist 1 (reprise)")
        val queue = listOf(one, two, one, duplicate)
        val keys = queue.mapIndexed { index, track -> ListenMedia3Mapping.queueKey(track, index, queue) }
        assertEquals(4, keys.toSet().size)
        assertEquals(keys[0], ListenMedia3Mapping.queueKey(one, 0, queue))
        assertEquals("queue-1-0", keys[0])
        assertEquals("queue-1-1", keys[2])
        assertEquals("queue-1-2", keys[3])
    }

    @Test
    fun toMediaMetadataBuildsTitleArtistAlbumDurationAndContextSubtitle() {
        val metadata = ListenMedia3Mapping.toMediaMetadata(
            track = one,
            contextLabel = "Album · Album 1",
            trackNumber = 1,
            totalTracks = 12,
        )
        assertEquals("One", metadata.title.toString())
        assertEquals("Artist 1", metadata.artist.toString())
        assertEquals("Album 1", metadata.albumTitle.toString())
        assertEquals("Album · Album 1", metadata.subtitle.toString())
        assertEquals(120_000L, metadata.durationMs)
        assertEquals(1, metadata.trackNumber)
        assertEquals(12, metadata.totalTrackCount)

        // Blank fields are omitted rather than emitted as empty strings.
        val blank = ListenMedia3Mapping.toMediaMetadata(ListenQueueTrack(id = 9L))
        assertNull(blank.title)
        assertNull(blank.artist)
        assertNull(blank.albumTitle)
        assertNull(blank.subtitle)
        assertNull(blank.durationMs)
        assertNull(blank.trackNumber)
        assertNull(blank.totalTrackCount)
    }

    @Test
    fun toMediaItemCarriesMediaIdAndMetadata() {
        val item = ListenMedia3Mapping.toMediaItem(two, ListenMedia3Mapping.toMediaMetadata(two, "Mix"))
        assertEquals("2", item.mediaId)
        assertEquals("Two", item.mediaMetadata.title.toString())
        assertEquals("Artist 2", item.mediaMetadata.artist.toString())
        assertEquals("Album 2", item.mediaMetadata.albumTitle.toString())
        assertEquals("Mix", item.mediaMetadata.subtitle.toString())
    }

    @Test
    fun toQueueTrackReturnsOriginalKnownTrackIncludingNativeHints() {
        val hinted = ListenQueueTrack(
            id = 7L,
            title = "Hinted",
            artist = "Artist",
            album = "Album",
            coverUrl = "/cover/7",
            durationMs = 99_000L,
            url = "/stream/7",
            isLocalFile = false,
            isHls = true,
            mimeType = "audio/mpeg",
            tier = "high",
            codecs = "aac",
            sessionId = "sess-7",
            startPositionMs = 5_000L,
            hlsStartMs = 1_000L,
            preferSoftwareDecode = true,
        )
        val item = ListenMedia3Mapping.toMediaItem(hinted)
        // Known queue match wins and preserves every native-only hint.
        assertEquals(hinted, ListenMedia3Mapping.toQueueTrack(item, known = listOf(hinted, one)))
        assertEquals(hinted, ListenMedia3Mapping.toQueueTrack(item, known = listOf(one, hinted)))
    }

    @Test
    fun toQueueTrackReconstructsUnknownItemFromMetadata() {
        val item = MediaItem.Builder()
            .setMediaId("77")
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle("External")
                    .setArtist("Some Artist")
                    .setAlbumTitle("Some Album")
                    .setDurationMs(111_000L)
                    .build(),
            )
            .build()
        val track = ListenMedia3Mapping.toQueueTrack(item, known = listOf(one, two))
        assertEquals(77L, track.id)
        assertEquals("External", track.title)
        assertEquals("Some Artist", track.artist)
        assertEquals("Some Album", track.album)
        assertEquals(111_000L, track.durationMs)
        assertFalse(track.isHls)
        assertFalse(track.isLocalFile)
    }

    @Test
    fun toQueueTrackHandlesNonNumericMediaIdAndMissingMetadata() {
        val item = MediaItem.Builder().setMediaId("not-a-number").build()
        val track = ListenMedia3Mapping.toQueueTrack(item)
        assertEquals(0L, track.id)
        assertEquals("", track.title)
        assertEquals("", track.artist)
        assertEquals(0L, track.durationMs)
    }

    @Test
    fun toQueueTracksMapsBatchInOrder() {
        val items = listOf(
            ListenMedia3Mapping.toMediaItem(one),
            ListenMedia3Mapping.toMediaItem(two),
            MediaItem.Builder()
                .setMediaId("55")
                .setMediaMetadata(MediaMetadata.Builder().setTitle("Fifty Five").build())
                .build(),
        )
        val tracks = ListenMedia3Mapping.toQueueTracks(items, known = listOf(one, two, three))
        assertEquals(listOf(1L, 2L, 55L), tracks.map { it.id })
        assertEquals(one, tracks[0])
        assertEquals(two, tracks[1])
        assertEquals("Fifty Five", tracks[2].title)
    }

    // ---------------------------------------------------------------------
    // Range move planner
    // ---------------------------------------------------------------------

    @Test
    fun rangeMoveStepsReplayMedia3MoveItemsPermutation() {
        // Reference: AOSP/Media3 Util.moveItems removes [from, to) and inserts
        // the block at min(newIndex, remainingSize).
        fun reference(size: Int, from: Int, to: Int, newIndex: Int): List<Int> {
            val items = MutableList(size) { it }
            val removed = items.subList(from, to).toList()
            items.subList(from, to).clear()
            items.addAll(minOf(newIndex, items.size), removed)
            return items
        }

        fun applySteps(size: Int, steps: List<Pair<Int, Int>>): List<Int> {
            val items = MutableList(size) { it }
            for ((current, destination) in steps) {
                val moved = items.removeAt(current)
                items.add(destination, moved)
            }
            return items
        }

        for (size in 1..6) {
            for (from in 0..size) {
                for (to in from..size) {
                    for (newIndex in 0..size) {
                        val steps = ListenMedia3Mapping.rangeMoveSteps(size, from, to, newIndex)
                        val label = "size=$size from=$from to=$to newIndex=$newIndex steps=$steps"
                        if (from !in 0 until size || to <= from) {
                            assertEquals(label, emptyList<Pair<Int, Int>>(), steps)
                            continue
                        }
                        if (newIndex == from) {
                            assertEquals(label, emptyList<Pair<Int, Int>>(), steps)
                            continue
                        }
                        assertEquals(label, reference(size, from, to, newIndex), applySteps(size, steps))
                    }
                }
            }
        }
    }

    @Test
    fun rangeMoveStepsRejectsOutOfBoundsAndNoOpRanges() {
        assertTrue(ListenMedia3Mapping.rangeMoveSteps(0, 0, 1, 0).isEmpty())
        assertTrue(ListenMedia3Mapping.rangeMoveSteps(3, -1, 1, 0).isEmpty())
        assertTrue(ListenMedia3Mapping.rangeMoveSteps(3, 3, 4, 0).isEmpty())
        assertTrue(ListenMedia3Mapping.rangeMoveSteps(3, 1, 1, 2).isEmpty())
        assertTrue(ListenMedia3Mapping.rangeMoveSteps(3, 1, 4, 0).isEmpty())
        assertTrue(ListenMedia3Mapping.rangeMoveSteps(3, 1, 2, 1).isEmpty())
        assertEquals(listOf(1 to 3), ListenMedia3Mapping.rangeMoveSteps(4, 1, 2, 3))
        assertEquals(listOf(2 to 0, 3 to 1), ListenMedia3Mapping.rangeMoveSteps(4, 2, 4, 0))
        assertEquals(listOf(3 to 1), ListenMedia3Mapping.rangeMoveSteps(5, 1, 3, 2))
    }

    @Test
    fun playlistMetadataCarriesContextLabelOnlyWhenPresent() {
        val withLabel = ListenMedia3Mapping.mapState(
            listenState(queue = listOf(one), isPlaying = true, contextLabel = "Artist · Artist 1"),
        )
        assertEquals("Artist · Artist 1", withLabel.playlistMetadata.title.toString())
        assertEquals("Artist · Artist 1", withLabel.currentMetadata.subtitle.toString())

        val withoutLabel = ListenMedia3Mapping.mapState(listenState(queue = listOf(one), isPlaying = true))
        assertEquals(MediaMetadata.EMPTY, withoutLabel.playlistMetadata)
        assertNull(withoutLabel.currentMetadata.subtitle)
    }
}
