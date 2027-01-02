package dev.vundabar.mobile.feature.watch.player

import androidx.media3.common.Player
import androidx.media3.common.Timeline
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM coverage of [WatchMedia3StateProjector]: the one-shot rendered-first-frame
 * gating that lets `PlayerView` retire its shutter when the native engine starts
 * producing frames, including re-arming on episode reload and surface rebind.
 */
class WatchMedia3StateProjectorTest {
    private val idle = testWatchSnapshot(
        phase = WatchEnginePhase.Idle,
        isPlaying = false,
        surfaceAttached = false,
    )
    private val ready = testWatchSnapshot(
        phase = WatchEnginePhase.Ready,
        isPlaying = true,
        surfaceAttached = true,
        videoWidth = 1920,
        videoHeight = 1080,
    )

    @Test
    fun firstFrameFiresOnceAfterTheInitialStateRead() {
        var current = idle
        val projector = WatchMedia3StateProjector { current }

        assertFalse("initial read only seeds SimpleBasePlayer state", projector.readState().newlyRenderedFirstFrame)
        current = ready
        assertTrue("second read dispatches rendered-first-frame", projector.readState().newlyRenderedFirstFrame)
        assertFalse("signal is one-shot", projector.readState().newlyRenderedFirstFrame)
    }

    @Test
    fun alreadyReadyInitialReadDoesNotLoseFirstFrameForever() {
        var current = ready
        val projector = WatchMedia3StateProjector { current }

        assertFalse(projector.readState().newlyRenderedFirstFrame)
        assertTrue("next state update still opens the shutter", projector.readState().newlyRenderedFirstFrame)
        assertFalse(projector.readState().newlyRenderedFirstFrame)
    }

    @Test
    fun surfaceAttachmentIsRequiredBeforeFirstFrame() {
        var current = idle
        val projector = WatchMedia3StateProjector { current }
        projector.readState()

        current = ready.copy(surfaceAttached = false)
        assertFalse(projector.readState().newlyRenderedFirstFrame)

        current = ready
        assertTrue(projector.readState().newlyRenderedFirstFrame)
        assertFalse(projector.readState().newlyRenderedFirstFrame)
    }

    @Test
    fun loadGenerationChangeReArmsFirstFrameOnEpisodeReload() {
        var current = idle
        val projector = WatchMedia3StateProjector { current }
        projector.readState()

        current = ready.copy(loadGeneration = 2)
        assertTrue(projector.readState().newlyRenderedFirstFrame)
        assertFalse(projector.readState().newlyRenderedFirstFrame)

        current = ready.copy(loadGeneration = 3)
        assertTrue("new load generation re-arms the signal", projector.readState().newlyRenderedFirstFrame)
        assertFalse(projector.readState().newlyRenderedFirstFrame)
    }

    @Test
    fun resetFirstFrameReArmsAfterPlayerViewRebind() {
        var current = ready
        val projector = WatchMedia3StateProjector { current }
        projector.readState()
        assertTrue(projector.readState().newlyRenderedFirstFrame)
        assertFalse(projector.readState().newlyRenderedFirstFrame)

        projector.resetFirstFrame()
        assertTrue("new PlayerView binding waits for a fresh first frame", projector.readState().newlyRenderedFirstFrame)
        assertFalse(projector.readState().newlyRenderedFirstFrame)
    }

    @Test
    fun stateReadProjectsSnapshotFields() {
        val projector = WatchMedia3StateProjector {
            testWatchSnapshot(
                itemId = 7L,
                title = "Pilot",
                artist = "Series",
                durationMs = 120_000L,
                positionMs = 5_000L,
                phase = WatchEnginePhase.Ready,
                isPlaying = true,
            )
        }
        val state = projector.readState()
        assertEquals(Player.STATE_READY, state.playbackState)
        assertTrue(state.playWhenReady)
        assertEquals(1, state.timeline.windowCount)
        val window = state.timeline.getWindow(0, Timeline.Window())
        assertEquals("watch:7", window.mediaItem.mediaId)
        assertEquals("Pilot", state.currentMetadata.title)
        assertEquals(120_000L, window.durationMs)
        assertEquals(5_000L, state.contentPositionMsSupplier.get())
    }
}
