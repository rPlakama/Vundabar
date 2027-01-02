package dev.vundabar.mobile.feature.watch.player

import androidx.media3.common.C
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.Timeline
import androidx.media3.common.VideoSize
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure JVM coverage of [WatchMedia3StateFactory]: MediaItem/Timeline metadata,
 * playback-state mapping, command gating, position/buffered projection and the
 * one-shot rendered-first-frame flag. No `SimpleBasePlayer` is constructed, so
 * the mapping contract is verified without Android's main `Looper`.
 */
class WatchMedia3StateFactoryTest {
    private fun windowOf(state: SimpleBasePlayer.State): Timeline.Window =
        state.timeline.getWindow(0, Timeline.Window())

    @Test
    fun idleWithoutMediaHasEmptyTimelineAndCommandSet() {
        val snapshot = testWatchSnapshot(
            hasMedia = false,
            phase = WatchEnginePhase.Idle,
            isPlaying = false,
            positionMs = 0L,
            durationMs = 0L,
            bufferedAheadMs = 0L,
        )
        val state = WatchMedia3StateFactory.buildState(snapshot)

        assertTrue(state.timeline.isEmpty())
        assertEquals(Player.STATE_IDLE, state.playbackState)
        assertFalse(state.playWhenReady)
        assertFalse(state.isLoading)
        assertNull(state.playerError)

        // `Player.Commands` uses Android's `SparseBooleanArray`, which is
        // stubbed in local unit tests, so assert the pure command-code list the
        // state builder feeds into `Player.Commands.Builder`.
        val commands = WatchMedia3StateFactory.commandCodesFor(snapshot)
        assertEquals(11, commands.size)
        assertTrue(commands.contains(Player.COMMAND_PLAY_PAUSE))
        assertTrue(commands.contains(Player.COMMAND_STOP))
        assertTrue(commands.contains(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM))
        assertTrue(commands.contains(Player.COMMAND_SEEK_BACK))
        assertTrue(commands.contains(Player.COMMAND_SEEK_FORWARD))
        assertTrue(commands.contains(Player.COMMAND_SET_SPEED_AND_PITCH))
        assertTrue(commands.contains(Player.COMMAND_SET_VIDEO_SURFACE))
        assertTrue(commands.contains(Player.COMMAND_GET_TIMELINE))
        assertTrue(commands.contains(Player.COMMAND_GET_CURRENT_MEDIA_ITEM))
        assertTrue(commands.contains(Player.COMMAND_GET_METADATA))
        assertTrue(commands.contains(Player.COMMAND_RELEASE))
        assertFalse(commands.contains(Player.COMMAND_SEEK_TO_NEXT))
        assertFalse(commands.contains(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM))
        assertFalse(commands.contains(Player.COMMAND_SEEK_TO_PREVIOUS))
        assertFalse(commands.contains(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM))
        // Building the real Media3 set must not throw in this environment.
        assertNotNull(WatchMedia3StateFactory.commandsFor(snapshot))
    }

    @Test
    fun playingMapsTimelineMetadataPositionAndCommands() {
        val snapshot = testWatchSnapshot(
            title = "The Long Night",
            artist = "Winterfall · S01E02",
            album = "Season 1",
            artworkUrl = "https://vb.example/poster.jpg",
            durationMs = 600_000L,
            positionMs = 12_000L,
            bufferedAheadMs = 30_000L,
            playbackSpeed = 1.25f,
            phase = WatchEnginePhase.Ready,
            isPlaying = true,
            videoWidth = 1920,
            videoHeight = 1080,
            hasPreviousEpisode = true,
            hasNextEpisode = true,
        )
        val state = WatchMedia3StateFactory.buildState(snapshot)

        assertEquals(Player.STATE_READY, state.playbackState)
        assertTrue(state.playWhenReady)
        assertFalse(state.isLoading)
        assertNull(state.playerError)
        assertEquals(Player.REPEAT_MODE_OFF, state.repeatMode)
        assertFalse(state.shuffleModeEnabled)
        assertEquals(1.25f, state.playbackParameters.speed)
        assertEquals(10_000L, state.seekBackIncrementMs)
        assertEquals(10_000L, state.seekForwardIncrementMs)
        assertEquals(10_000L, state.maxSeekToPreviousPositionMs)
        assertEquals(1920, state.videoSize.width)
        assertEquals(1080, state.videoSize.height)

        assertEquals(1, state.timeline.windowCount)
        assertEquals(1, state.timeline.periodCount)
        val window = windowOf(state)
        assertEquals(600_000L, window.durationMs)
        assertEquals("watch:42", window.mediaItem.mediaId)
        assertEquals("watch-uid:42", window.uid)
        assertEquals("The Long Night", window.mediaItem.mediaMetadata.title)
        assertEquals("Winterfall · S01E02", window.mediaItem.mediaMetadata.artist)
        assertEquals("Season 1", window.mediaItem.mediaMetadata.albumTitle)
        assertEquals(600_000L, window.mediaItem.mediaMetadata.durationMs)
        assertEquals(MediaMetadata.MEDIA_TYPE_VIDEO, window.mediaItem.mediaMetadata.mediaType)
        assertEquals(true, window.mediaItem.mediaMetadata.isPlayable)
        assertTrue(window.isSeekable)

        assertEquals("The Long Night", state.currentMetadata.title)
        assertEquals("The Long Night", state.playlistMetadata.title)
        assertEquals(12_000L, state.contentPositionMsSupplier.get())
        assertEquals(42_000L, state.contentBufferedPositionMsSupplier.get())
        assertEquals(30_000L, state.totalBufferedDurationMsSupplier.get())

        val commands = WatchMedia3StateFactory.commandCodesFor(snapshot)
        assertEquals(15, commands.size)
        assertTrue(commands.contains(Player.COMMAND_SEEK_TO_NEXT))
        assertTrue(commands.contains(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM))
        assertTrue(commands.contains(Player.COMMAND_SEEK_TO_PREVIOUS))
        assertTrue(commands.contains(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM))
        assertTrue(state.timeline.getNextWindowIndex(0, Player.REPEAT_MODE_OFF, false) == C.INDEX_UNSET)
    }

    @Test
    fun pausedStaysReadyWithPlayWhenReadyFalse() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(phase = WatchEnginePhase.Ready, isPlaying = false, positionMs = 4_000L),
        )
        assertEquals(Player.STATE_READY, state.playbackState)
        assertFalse(state.playWhenReady)
        assertFalse(state.isLoading)
        assertEquals(4_000L, state.contentPositionMsSupplier.get())
        assertEquals(1, state.timeline.windowCount)
    }

    @Test
    fun bufferingIsLoadingWithPlayWhenReadyTrue() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(
                phase = WatchEnginePhase.Buffering,
                isPlaying = false,
                surfaceAttached = true,
                videoWidth = 1920,
                videoHeight = 1080,
                positionMs = 3_000L,
                bufferedAheadMs = 7_000L,
            ),
        )
        assertEquals(Player.STATE_BUFFERING, state.playbackState)
        assertTrue(state.playWhenReady)
        assertTrue(state.isLoading)
        assertNull(state.playerError)
        assertFalse("first-frame cannot be emitted while buffering", state.newlyRenderedFirstFrame)
        assertEquals(1, state.timeline.windowCount)
        assertEquals(3_000L, state.contentPositionMsSupplier.get())
        assertEquals(10_000L, state.contentBufferedPositionMsSupplier.get())
    }

    @Test
    fun endedIsNotLoadingAndPlayWhenReadyFalse() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(
                phase = WatchEnginePhase.Ended,
                isPlaying = false,
                positionMs = 600_000L,
                bufferedAheadMs = 0L,
            ),
        )
        assertEquals(Player.STATE_ENDED, state.playbackState)
        assertFalse(state.playWhenReady)
        assertFalse(state.isLoading)
        assertNull(state.playerError)
        assertEquals(1, state.timeline.windowCount)
        assertEquals(600_000L, state.contentPositionMsSupplier.get())
    }

    @Test
    fun errorMapsToIdleWithPlaybackException() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(
                phase = WatchEnginePhase.Error,
                isPlaying = false,
                errorMessage = "Decoder exploded",
                positionMs = 15_000L,
            ),
        )
        assertEquals(Player.STATE_IDLE, state.playbackState)
        assertFalse(state.playWhenReady)
        assertFalse(state.isLoading)
        val error = state.playerError
        assertNotNull(error)
        assertEquals("Decoder exploded", error!!.message)
        assertEquals(PlaybackException.ERROR_CODE_UNSPECIFIED, error.errorCode)
        assertTrue("failed item stays in the timeline for metadata", state.timeline.windowCount == 1)
        assertEquals(15_000L, state.contentPositionMsSupplier.get())
    }

    @Test
    fun commandsGateSkipNextAndPreviousOnEpisodeNeighbours() {
        val none = WatchMedia3StateFactory.commandCodesFor(testWatchSnapshot())
        assertFalse(none.contains(Player.COMMAND_SEEK_TO_NEXT))
        assertFalse(none.contains(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM))
        assertFalse(none.contains(Player.COMMAND_SEEK_TO_PREVIOUS))
        assertFalse(none.contains(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM))

        val nextOnly = WatchMedia3StateFactory.commandCodesFor(testWatchSnapshot(hasNextEpisode = true))
        assertTrue(nextOnly.contains(Player.COMMAND_SEEK_TO_NEXT))
        assertTrue(nextOnly.contains(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM))
        assertFalse(nextOnly.contains(Player.COMMAND_SEEK_TO_PREVIOUS))
        assertFalse(nextOnly.contains(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM))

        val previousOnly = WatchMedia3StateFactory.commandCodesFor(testWatchSnapshot(hasPreviousEpisode = true))
        assertFalse(previousOnly.contains(Player.COMMAND_SEEK_TO_NEXT))
        assertFalse(previousOnly.contains(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM))
        assertTrue(previousOnly.contains(Player.COMMAND_SEEK_TO_PREVIOUS))
        assertTrue(previousOnly.contains(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM))

        val both = WatchMedia3StateFactory.commandCodesFor(
            testWatchSnapshot(hasPreviousEpisode = true, hasNextEpisode = true),
        )
        assertTrue(both.contains(Player.COMMAND_SEEK_TO_NEXT))
        assertTrue(both.contains(Player.COMMAND_SEEK_TO_PREVIOUS))
        assertEquals(15, both.size)
    }

    @Test
    fun firstFrameSignalIsOneShotAndRequiresReadySnapshot() {
        val ready = testWatchSnapshot(phase = WatchEnginePhase.Ready, isPlaying = true)
        assertTrue(WatchMedia3StateFactory.buildState(ready, emitFirstFrame = true).newlyRenderedFirstFrame)
        assertFalse(WatchMedia3StateFactory.buildState(ready, emitFirstFrame = false).newlyRenderedFirstFrame)

        val notReady = ready.copy(surfaceAttached = false)
        assertFalse(WatchMedia3StateFactory.buildState(notReady, emitFirstFrame = true).newlyRenderedFirstFrame)

        val noVideoSize = ready.copy(videoWidth = 0, videoHeight = 0)
        assertFalse(WatchMedia3StateFactory.buildState(noVideoSize, emitFirstFrame = true).newlyRenderedFirstFrame)

        val audioOnly = noVideoSize.copy(isAudioOnly = true)
        assertTrue(WatchMedia3StateFactory.buildState(audioOnly, emitFirstFrame = true).newlyRenderedFirstFrame)

        val buffering = ready.copy(phase = WatchEnginePhase.Buffering, isPlaying = false)
        assertFalse(WatchMedia3StateFactory.buildState(buffering, emitFirstFrame = true).newlyRenderedFirstFrame)
    }

    @Test
    fun positionAndBufferedClampToDuration() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(durationMs = 10_000L, positionMs = 12_000L, bufferedAheadMs = 30_000L),
        )
        val window = windowOf(state)
        assertEquals(10_000L, window.durationMs)
        assertEquals("position clamps to duration", 10_000L, state.contentPositionMsSupplier.get())
        assertEquals(10_000L, state.contentBufferedPositionMsSupplier.get())
        assertEquals("no buffered-ahead remains at the end", 0L, state.totalBufferedDurationMsSupplier.get())
    }

    @Test
    fun unknownDurationUsesTimeUnset() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(durationMs = 0L, positionMs = 0L, bufferedAheadMs = 0L),
        )
        assertEquals(1, state.timeline.windowCount)
        assertEquals(C.TIME_UNSET, windowOf(state).durationMs)
        assertEquals(0L, state.contentPositionMsSupplier.get())
        assertEquals(0L, state.contentBufferedPositionMsSupplier.get())
    }

    @Test
    fun missingVideoDimensionsFallBackToUnknownVideoSize() {
        val state = WatchMedia3StateFactory.buildState(
            testWatchSnapshot(videoWidth = 0, videoHeight = 1080),
        )
        assertEquals(VideoSize.UNKNOWN, state.videoSize)
    }

    @Test
    fun mediaMetadataCarriesTitleArtistAlbumDurationAndType() {
        val snapshot = testWatchSnapshot(
            title = "The Long Night",
            artist = "Winterfall · S01E02",
            album = "Season 1",
            durationMs = 600_000L,
            artworkUrl = null,
        )
        val metadata = WatchMedia3StateFactory.buildMediaMetadata(snapshot)
        assertEquals("The Long Night", metadata.title)
        assertEquals("Winterfall · S01E02", metadata.artist)
        assertEquals("Season 1", metadata.albumTitle)
        assertEquals(600_000L, metadata.durationMs)
        assertEquals(MediaMetadata.MEDIA_TYPE_VIDEO, metadata.mediaType)
        assertEquals(true, metadata.isPlayable)
        assertNull(metadata.artworkUri)

        val blank = WatchMedia3StateFactory.buildMediaMetadata(
            testWatchSnapshot(title = " ", artist = "", album = "", durationMs = 0L),
        )
        assertNull(blank.title)
        assertNull(blank.artist)
        assertNull(blank.albumTitle)
        assertNull(blank.durationMs)
        assertEquals("watch:42", WatchMedia3StateFactory.buildMediaItem(snapshot).mediaId)
    }

    @Test
    fun artworkUrlIsForwardedToMetadataBuilder() {
        // JVM unit tests see the stub `Uri.parse` (returns null) but the code
        // path must stay exercised: a non-null artwork URL never breaks state.
        val metadata = WatchMedia3StateFactory.buildMediaMetadata(
            testWatchSnapshot(artworkUrl = "https://vb.example/poster.jpg"),
        )
        assertEquals("The Long Night", metadata.title)
        assertEquals(MediaMetadata.MEDIA_TYPE_VIDEO, metadata.mediaType)
    }
}
