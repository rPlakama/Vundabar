package dev.vundabar.mobile.feature.watch.player

import androidx.media3.common.C
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM coverage of [WatchPlayerCommandRouter]: Media3 `Player` command codes
 * (play/pause, seek, skip, speed, stop, release) must map onto the existing
 * Watch actions — i.e. `RustPlayerBridge`/`PlayerViewModel` control paths — and
 * never onto ExoPlayer for the native path.
 */
class WatchPlayerCommandRouterTest {
    private val recorder = RecordingWatchActions()
    private val router = WatchPlayerCommandRouter { recorder.actions }

    @Test
    fun setPlayWhenReadyRoutesToPlayAndPause() {
        assertTrue(router.setPlayWhenReady(true).isDone)
        assertTrue(router.setPlayWhenReady(false).isDone)
        assertEquals(listOf("play", "pause"), recorder.events)
    }

    @Test
    fun seekInCurrentMediaItemRoutesAbsolutePosition() {
        assertTrue(router.seek(0, 42_500L, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM).isDone)
        assertEquals(listOf("seek:42500"), recorder.events)
        assertEquals(0, recorder.surfaceEvents.size)
    }

    @Test
    fun seekBackAndForwardUseTenSecondStep() {
        router.seek(0, 30_000L, Player.COMMAND_SEEK_BACK)
        router.seek(0, 30_000L, Player.COMMAND_SEEK_FORWARD)
        assertEquals(listOf("step:-10000", "step:10000"), recorder.events)
        assertEquals("seek step matches legacy media-key step", 10_000L, WATCH_SEEK_STEP_MS)
    }

    @Test
    fun skipCommandsRouteToEpisodeNeighbours() {
        router.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_TO_NEXT)
        router.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
        router.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_TO_PREVIOUS)
        router.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
        // `seekToPrevious()` on a one-item timeline reaches handleSeek with the
        // current index and position 0; the command code must still win.
        router.seek(0, 0L, Player.COMMAND_SEEK_TO_PREVIOUS)
        assertEquals(listOf("next", "next", "prev", "prev", "prev"), recorder.events)
    }

    @Test
    fun defaultPositionAndUnsetTargetsAreSanitised() {
        router.seek(0, C.TIME_UNSET, Player.COMMAND_SEEK_TO_DEFAULT_POSITION)
        assertEquals(listOf("seek:0"), recorder.events)

        recorder.events.clear()
        router.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
        router.seek(0, -1L, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
        assertEquals("unset index and negative positions are ignored", emptyList<String>(), recorder.events)
    }

    @Test
    fun setPlaybackParametersRoutesSpeedChange() {
        val future = router.setPlaybackParameters(PlaybackParameters(1.5f))
        assertTrue(future.isDone)
        assertEquals(listOf("speed:1.5"), recorder.events)
    }

    @Test
    fun stopAndReleaseRoute() {
        assertTrue(router.stop().isDone)
        assertTrue(router.release().isDone)
        assertEquals(listOf("stop", "release"), recorder.events)
    }
}
