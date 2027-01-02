package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure state-machine tests for [ListenPlaybackStateMapper]: native snapshot
 * states (`idle`/`loading`/`buffering`/`playing`/`paused`/`ended`/`error`),
 * queue selection, metadata overrides, error retention/clearing and the
 * native-unavailable degradation path.
 */
class ListenPlaybackStateMapperTest {
    private val t1 = testTrack(1L, "One", artist = "Artist 1", album = "Album 1", durationMs = 120_000L, coverUrl = "/c1.jpg")
    private val t2 = testTrack(2L, "Two", artist = "Artist 2", album = "Album 2", durationMs = 180_000L, coverUrl = "/c2.jpg")
    private val t3 = testTrack(3L, "Three", artist = "Artist 3", album = "Album 3", durationMs = 200_000L)

    private fun mirror(
        queue: List<ListenQueueTrack> = listOf(t1, t2, t3),
        currentIndex: Int = 0,
        shuffle: Boolean = false,
        repeat: String = "off",
        contextLabel: String? = "Mix",
    ) = ListenQueueMirror(queue, currentIndex, shuffle, repeat, contextLabel)

    private fun stateFor(
        mirror: ListenQueueMirror = mirror(),
        previous: ListenPlaybackState = ListenPlaybackStateMapper.applyQueue(
            ListenPlaybackStateMapper.initial(true),
            mirror,
            resetPlayback = true,
        ),
    ): ListenPlaybackState = previous

    @Test
    fun initialStateReflectsNativeAvailability() {
        val native = ListenPlaybackStateMapper.initial(true)
        assertEquals(emptyList<ListenQueueTrack>(), native.queue)
        assertEquals(-1, native.currentIndex)
        assertNull(native.current)
        assertFalse(native.isPlaying)
        assertFalse(native.isBuffering)
        assertFalse(native.isEnded)
        assertEquals(0L, native.positionMs)
        assertEquals(0L, native.durationMs)
        assertFalse(native.shuffle)
        assertEquals("off", native.repeat)
        assertNull(native.error)
        assertTrue(native.isNative)
        assertFalse(native.isAudioOnly)
        assertNull(native.contextLabel)

        assertFalse(ListenPlaybackStateMapper.initial(false).isNative)
    }

    @Test
    fun playingSnapshotMapsTransportQueueMetadataAndModes() {
        val m = mirror()
        val previous = stateFor(m)
        val snapshot = RustPlayerSnapshot(
            state = "playing",
            positionMs = 12_345L,
            durationMs = 181_000L,
            queueIndex = 1,
            queueLen = 3,
            shuffle = true,
            repeat = "all",
            currentTitle = "Two (Remaster)",
            currentArtist = "Artist 2 feat. X",
            currentAlbum = "Album 2 Deluxe",
            currentCoverUrl = "https://host/c2-deluxe.jpg",
            isAudioOnly = true,
        )
        val mapped = ListenPlaybackStateMapper.applySnapshot(previous, m, snapshot, isNative = true)
        assertTrue(mapped.isPlaying)
        assertFalse(mapped.isBuffering)
        assertFalse(mapped.isEnded)
        assertTrue(mapped.isNative)
        assertEquals(1, mapped.currentIndex)
        assertEquals(3, mapped.queue.size)
        assertEquals(12_345L, mapped.positionMs)
        assertEquals(181_000L, mapped.durationMs)
        assertTrue(mapped.shuffle)
        assertEquals("all", mapped.repeat)
        assertTrue(mapped.isAudioOnly)
        assertEquals("Mix", mapped.contextLabel)
        assertNull(mapped.error)
        val current = mapped.current!!
        assertEquals(2L, current.id)
        assertEquals("Two (Remaster)", current.title)
        assertEquals("Artist 2 feat. X", current.artist)
        assertEquals("Album 2 Deluxe", current.album)
        assertEquals("https://host/c2-deluxe.jpg", current.coverUrl)
        // Queue order is preserved (shuffle never reorders items).
        assertEquals(listOf(1L, 2L, 3L), mapped.queue.map { it.id })
        // Original mirror track is not mutated.
        assertEquals("Two", t2.title)
    }

    @Test
    fun bufferingLoadingAndOpeningMapToBuffering() {
        val m = mirror()
        val previous = stateFor(m)
        for (engineState in listOf("buffering", "loading", "opening")) {
            val mapped = ListenPlaybackStateMapper.applySnapshot(
                previous,
                m,
                RustPlayerSnapshot(state = engineState, queueIndex = 0, queueLen = 3),
                isNative = true,
            )
            assertTrue("$engineState should buffer", mapped.isBuffering)
            assertFalse("$engineState should not play", mapped.isPlaying)
            assertFalse(mapped.isEnded)
        }
    }

    @Test
    fun pausedAndIdleClearTransportFlags() {
        val m = mirror()
        val previous = stateFor(m).copy(isPlaying = true, positionMs = 5_000L)
        for (engineState in listOf("paused", "idle")) {
            val mapped = ListenPlaybackStateMapper.applySnapshot(
                previous,
                m,
                RustPlayerSnapshot(state = engineState, positionMs = 5_000L, queueIndex = 1, queueLen = 3),
                isNative = true,
            )
            assertFalse("$engineState should not play", mapped.isPlaying)
            assertFalse(mapped.isBuffering)
            assertFalse(mapped.isEnded)
            assertEquals(5_000L, mapped.positionMs)
            assertEquals(1, mapped.currentIndex)
        }
    }

    @Test
    fun endedStateMapsToEndedAndClearsPreviousError() {
        val m = mirror(currentIndex = 2)
        val previous = stateFor(m).copy(isPlaying = true, error = "transient")
        val mapped = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(state = "ended", positionMs = 200_000L, durationMs = 200_000L, queueIndex = 2, queueLen = 3),
            isNative = true,
        )
        assertTrue(mapped.isEnded)
        assertFalse(mapped.isPlaying)
        assertFalse(mapped.isBuffering)
        assertNull(mapped.error)
        assertEquals(200_000L, mapped.positionMs)
        assertEquals(2, mapped.currentIndex)
    }

    @Test
    fun snapshotErrorWinsAndErrorStateWithoutMessageUsesGenericLabel() {
        val m = mirror()
        val previous = stateFor(m)
        val withMessage = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(state = "error", error = "decoder init failed", queueIndex = 1, queueLen = 3),
            isNative = true,
        )
        assertEquals("decoder init failed", withMessage.error)
        assertFalse(withMessage.isPlaying)
        assertFalse(withMessage.isBuffering)
        assertFalse(withMessage.isEnded)

        val withoutMessage = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(state = "error", error = "   ", queueIndex = 1, queueLen = 3),
            isNative = true,
        )
        assertEquals(ListenPlaybackErrors.PLAYBACK_ERROR, withoutMessage.error)
    }

    @Test
    fun healthyActiveStatesClearPreviousErrorWhilePausedAndIdleRetainIt() {
        val m = mirror()
        val failing = stateFor(m).copy(error = "old error")
        for (engineState in listOf("playing", "buffering", "loading", "opening", "ended")) {
            val mapped = ListenPlaybackStateMapper.applySnapshot(
                failing,
                m,
                RustPlayerSnapshot(state = engineState, queueIndex = 0, queueLen = 3),
                isNative = true,
            )
            assertNull("$engineState should clear stale error", mapped.error)
        }
        for (engineState in listOf("paused", "idle")) {
            val mapped = ListenPlaybackStateMapper.applySnapshot(
                failing,
                m,
                RustPlayerSnapshot(state = engineState, queueIndex = 0, queueLen = 3),
                isNative = true,
            )
            assertEquals("$engineState keeps error", "old error", mapped.error)
        }
    }

    @Test
    fun invalidSnapshotQueueIndexFallsBackToMirrorSelection() {
        val m = mirror(currentIndex = 2)
        val previous = stateFor(m)
        val outOfRange = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(state = "playing", queueIndex = 99, queueLen = 3, currentTitle = "Ghost"),
            isNative = true,
        )
        assertEquals(2, outOfRange.currentIndex)
        val fallbackCurrent = outOfRange.current!!
        assertEquals(3L, fallbackCurrent.id)
        // Metadata still applies to the fallback current track.
        assertEquals("Ghost", fallbackCurrent.title)

        val noSelection = ListenPlaybackStateMapper.applySnapshot(
            previous,
            mirror(currentIndex = -1),
            RustPlayerSnapshot(state = "playing", queueIndex = -1, queueLen = 3),
            isNative = true,
        )
        assertEquals(-1, noSelection.currentIndex)
        assertNull(noSelection.current)
    }

    @Test
    fun snapshotQueueFlagsAreAuthoritativeOnlyWhenQueueInfoIsPresent() {
        val m = mirror(shuffle = false, repeat = "off")
        val previous = stateFor(m)
        val fromSnapshot = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(state = "playing", queueIndex = 0, queueLen = 3, shuffle = true, repeat = "one"),
            isNative = true,
        )
        assertTrue(fromSnapshot.shuffle)
        assertEquals("one", fromSnapshot.repeat)

        val mirrorModes = mirror(shuffle = true, repeat = "all")
        val noQueueInfo = ListenPlaybackStateMapper.applySnapshot(
            stateFor(mirrorModes),
            mirrorModes,
            RustPlayerSnapshot(state = "idle", queueIndex = -1, queueLen = 0, shuffle = false, repeat = "off"),
            isNative = true,
        )
        assertTrue(noQueueInfo.shuffle)
        assertEquals("all", noQueueInfo.repeat)
    }

    @Test
    fun repeatIsNormalizedAndBlankOrNullMetadataKeepsTrackValues() {
        val m = mirror()
        val previous = stateFor(m)
        val mapped = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(
                state = "playing",
                queueIndex = 1,
                queueLen = 3,
                repeat = " ALL ",
                currentTitle = "   ",
                currentArtist = "",
                currentAlbum = "",
                currentCoverUrl = null,
            ),
            isNative = true,
        )
        assertEquals("all", mapped.repeat)
        val current = mapped.current!!
        assertEquals("Two", current.title)
        assertEquals("Artist 2", current.artist)
        assertEquals("Album 2", current.album)
        assertEquals("/c2.jpg", current.coverUrl)
    }

    @Test
    fun snapshotMetadataOverridesBlankCoverAndTitleIndividually() {
        val m = mirror()
        val previous = stateFor(m)
        val mapped = ListenPlaybackStateMapper.applySnapshot(
            previous,
            m,
            RustPlayerSnapshot(
                state = "playing",
                queueIndex = 0,
                queueLen = 3,
                currentTitle = "",
                currentArtist = "Guest",
                currentAlbum = "",
                currentCoverUrl = "/new-cover.jpg",
            ),
            isNative = true,
        )
        val current = mapped.current!!
        assertEquals("One", current.title)
        assertEquals("Guest", current.artist)
        assertEquals("Album 1", current.album)
        assertEquals("/new-cover.jpg", current.coverUrl)
    }

    @Test
    fun durationFallsBackToTrackDurationThenPreviousForSameTrack() {
        // Snapshot reports 0 duration -> fall back to the queue item duration.
        val m = mirror(currentIndex = 1)
        assertEquals(180_000L, ListenPlaybackStateMapper.applySnapshot(
            stateFor(m),
            m,
            RustPlayerSnapshot(state = "playing", queueIndex = 1, queueLen = 3, durationMs = 0L),
            isNative = true,
        ).durationMs)

        // Track duration also 0 but same track as before -> keep the last known duration.
        val zeroTrack = t2.copy(durationMs = 0L)
        val zeroMirror = mirror(queue = listOf(t1, zeroTrack, t3), currentIndex = 1)
        val previous = stateFor(zeroMirror).copy(currentIndex = 1, durationMs = 7_777L)
        assertEquals(7_777L, ListenPlaybackStateMapper.applySnapshot(
            previous,
            zeroMirror,
            RustPlayerSnapshot(state = "playing", queueIndex = 1, queueLen = 3, durationMs = 0L),
            isNative = true,
        ).durationMs)

        // Track changed and no durations are known -> 0 rather than the old track's duration.
        val changedTrack = ListenPlaybackStateMapper.applySnapshot(
            previous.copy(currentIndex = 0, durationMs = 9_999L),
            zeroMirror,
            RustPlayerSnapshot(state = "playing", queueIndex = 1, queueLen = 3, durationMs = 0L),
            isNative = true,
        )
        assertEquals(0L, changedTrack.durationMs)
    }

    @Test
    fun nullSnapshotKeepsMirrorAndUnavailableStateDegrades() {
        val m = mirror(currentIndex = 1)
        val playing = ListenPlaybackStateMapper.applySnapshot(
            stateFor(m),
            m,
            RustPlayerSnapshot(state = "playing", positionMs = 4_000L, queueIndex = 1, queueLen = 3),
            isNative = true,
        )
        val noSnapshot = ListenPlaybackStateMapper.applySnapshot(playing.copy(error = "cmd"), m, null, isNative = true)
        assertTrue(noSnapshot.isNative)
        assertTrue(noSnapshot.isPlaying)
        assertEquals("cmd", noSnapshot.error)
        assertEquals(listOf(1L, 2L, 3L), noSnapshot.queue.map { it.id })
        assertEquals(1, noSnapshot.currentIndex)

        val unavailable = ListenPlaybackStateMapper.applySnapshot(playing, m, RustPlayerSnapshot(state = "playing"), isNative = false)
        assertFalse(unavailable.isNative)
        assertFalse(unavailable.isPlaying)
        assertFalse(unavailable.isBuffering)
        assertFalse(unavailable.isEnded)
        assertEquals(listOf(1L, 2L, 3L), unavailable.queue.map { it.id })
        assertEquals(1, unavailable.currentIndex)
        assertEquals(2L, unavailable.current!!.id)
        assertNull(unavailable.error)
    }

    @Test
    fun unavailableMapperKeepsQueueVisibleAndSurfacesError() {
        val m = mirror(currentIndex = 1)
        val playing = stateFor(m).copy(isPlaying = true, isBuffering = true, isEnded = true, error = "old")
        val degraded = ListenPlaybackStateMapper.unavailable(playing, m)
        assertFalse(degraded.isNative)
        assertEquals(ListenPlaybackErrors.NATIVE_UNAVAILABLE, degraded.error)
        assertFalse(degraded.isPlaying)
        assertFalse(degraded.isBuffering)
        assertFalse(degraded.isEnded)
        assertEquals(listOf(1L, 2L, 3L), degraded.queue.map { it.id })
        assertEquals(1, degraded.currentIndex)
        assertEquals(2L, degraded.current!!.id)
        assertEquals(0L, degraded.positionMs)

        val custom = ListenPlaybackStateMapper.unavailable(playing, m, error = "custom")
        assertEquals("custom", custom.error)
    }

    @Test
    fun applyQueuePreservesProgressForSameTrackInPlaceEdits() {
        val m = mirror(currentIndex = 1)
        val playing = ListenPlaybackStateMapper.applySnapshot(
            stateFor(m),
            m,
            RustPlayerSnapshot(state = "playing", positionMs = 5_000L, durationMs = 180_000L, queueIndex = 1, queueLen = 3),
            isNative = true,
        )
        // Enqueue an extra item at the end: current track and progress unchanged.
        val appended = m.copy(queue = m.queue + testTrack(4L, "Four"))
        val afterAppend = ListenPlaybackStateMapper.applyQueue(playing, appended)
        assertEquals(1, afterAppend.currentIndex)
        assertEquals(5_000L, afterAppend.positionMs)
        assertEquals(180_000L, afterAppend.durationMs)
        assertTrue(afterAppend.isPlaying)
        assertEquals(4, afterAppend.queue.size)

        // Move the current item backwards: same track, progress retained, index remapped.
        val moved = m.copy(queue = listOf(t2, t1, t3), currentIndex = 0)
        val afterMove = ListenPlaybackStateMapper.applyQueue(playing, moved)
        assertEquals(0, afterMove.currentIndex)
        assertEquals(2L, afterMove.current!!.id)
        assertEquals(5_000L, afterMove.positionMs)
        assertEquals(180_000L, afterMove.durationMs)
        assertTrue(afterMove.isPlaying)
    }

    @Test
    fun applyQueueResetsProgressWhenCurrentTrackChangesButKeepsTransportUntilSnapshot() {
        val m = mirror(currentIndex = 1)
        val playing = ListenPlaybackStateMapper.applySnapshot(
            stateFor(m),
            m,
            RustPlayerSnapshot(state = "playing", positionMs = 5_000L, durationMs = 180_000L, queueIndex = 1, queueLen = 3),
            isNative = true,
        )
        val nextMirror = m.copy(currentIndex = 0)
        val after = ListenPlaybackStateMapper.applyQueue(playing, nextMirror)
        assertEquals(0, after.currentIndex)
        assertEquals(1L, after.current!!.id)
        assertEquals(0L, after.positionMs)
        assertEquals(120_000L, after.durationMs)
        assertTrue(after.isPlaying)
    }

    @Test
    fun applyQueueWithResetClearsTransportErrorAndEndedFlag() {
        val m = mirror(currentIndex = 1)
        val previous = stateFor(m).copy(
            isPlaying = true,
            isBuffering = true,
            isEnded = true,
            error = "old",
            positionMs = 4_000L,
        )
        val after = ListenPlaybackStateMapper.applyQueue(previous, m, resetPlayback = true)
        assertFalse(after.isPlaying)
        assertFalse(after.isBuffering)
        assertFalse(after.isEnded)
        assertNull(after.error)
        assertEquals(0L, after.positionMs)
        assertEquals(180_000L, after.durationMs)
        assertEquals(1, after.currentIndex)
    }

    @Test
    fun applyQueueEmptyResetsTransportDurationAndErrorButKeepsModes() {
        val m = mirror(currentIndex = 1, shuffle = true, repeat = "all", contextLabel = "Mix")
        val previous = stateFor(m).copy(
            isPlaying = true,
            isBuffering = true,
            isEnded = true,
            error = "old",
            positionMs = 4_000L,
            durationMs = 180_000L,
            isAudioOnly = true,
        )
        val empty = m.copy(queue = emptyList(), currentIndex = -1, contextLabel = null)
        val after = ListenPlaybackStateMapper.applyQueue(previous, empty)
        assertTrue(after.queue.isEmpty())
        assertEquals(-1, after.currentIndex)
        assertNull(after.current)
        assertFalse(after.isPlaying)
        assertFalse(after.isBuffering)
        assertFalse(after.isEnded)
        assertFalse(after.isAudioOnly)
        assertNull(after.error)
        assertEquals(0L, after.positionMs)
        assertEquals(0L, after.durationMs)
        assertTrue(after.shuffle)
        assertEquals("all", after.repeat)
        assertNull(after.contextLabel)
    }

    @Test
    fun emptyQueueSnapshotForcesIdleTransportAndAudioOnlyFalse() {
        val empty = ListenQueueMirror()
        val previous = ListenPlaybackStateMapper.initial(true).copy(isPlaying = true, isAudioOnly = true)
        val mapped = ListenPlaybackStateMapper.applySnapshot(
            previous,
            empty,
            RustPlayerSnapshot(state = "playing", positionMs = 500L, durationMs = 1_000L, queueIndex = 0, queueLen = 0, isAudioOnly = true),
            isNative = true,
        )
        assertFalse(mapped.isPlaying)
        assertFalse(mapped.isBuffering)
        assertFalse(mapped.isEnded)
        assertFalse(mapped.isAudioOnly)
        assertEquals(0L, mapped.positionMs)
        assertEquals(0L, mapped.durationMs)
        assertNull(mapped.current)
        assertEquals(-1, mapped.currentIndex)
    }

    @Test
    fun audioOnlyFlagFollowsSnapshotWhenQueueIsPresent() {
        val m = mirror()
        val previous = stateFor(m)
        assertTrue(
            ListenPlaybackStateMapper.applySnapshot(
                previous,
                m,
                RustPlayerSnapshot(state = "playing", queueIndex = 0, queueLen = 3, isAudioOnly = true),
                isNative = true,
            ).isAudioOnly,
        )
        assertFalse(
            ListenPlaybackStateMapper.applySnapshot(
                previous,
                m,
                RustPlayerSnapshot(state = "playing", queueIndex = 0, queueLen = 3, isAudioOnly = false),
                isNative = true,
            ).isAudioOnly,
        )
    }
}
