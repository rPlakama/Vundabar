package dev.vundabar.mobile.feature.watch.player

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM coverage of the Media3 `MediaSession.Callback.onMediaButtonEvent` key
 * table. Keycodes are compile-time Android constants, so the pure routing can
 * be verified without a `KeyEvent`/`Intent` instance.
 */
class WatchMediaKeyRouterTest {
    private val recorder = RecordingWatchActions()

    @Test
    fun mapsEveryLegacyMediaKeyCode() {
        assertEquals(WatchMediaKeyCommand.Play, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_PLAY))
        assertEquals(WatchMediaKeyCommand.Pause, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_PAUSE))
        assertEquals(WatchMediaKeyCommand.TogglePlay, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE))
        assertEquals(WatchMediaKeyCommand.TogglePlay, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_HEADSETHOOK))
        assertEquals(WatchMediaKeyCommand.SeekForward, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_FAST_FORWARD))
        assertEquals(WatchMediaKeyCommand.SeekBack, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_REWIND))
        assertEquals(WatchMediaKeyCommand.SkipNext, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_NEXT))
        assertEquals(WatchMediaKeyCommand.SkipNext, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_SKIP_FORWARD))
        assertEquals(WatchMediaKeyCommand.SkipPrevious, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_PREVIOUS))
        assertEquals(WatchMediaKeyCommand.SkipPrevious, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD))
        assertEquals(WatchMediaKeyCommand.Stop, WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_MEDIA_STOP))
    }

    @Test
    fun dispatchesPlayPauseAndToggle() {
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_PLAY, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_PAUSE, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_HEADSETHOOK, recorder.actions))
        assertEquals(listOf("play", "pause", "toggle", "toggle"), recorder.events)
    }

    @Test
    fun dispatchesSeekStepsAndEpisodeNeighbours() {
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_FAST_FORWARD, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_REWIND, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_NEXT, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_SKIP_FORWARD, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_PREVIOUS, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD, recorder.actions))
        assertTrue(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_MEDIA_STOP, recorder.actions))
        assertEquals(
            listOf("step:10000", "step:-10000", "next", "next", "prev", "prev", "stop"),
            recorder.events,
        )
    }

    @Test
    fun unknownKeysAreLeftToMedia3DefaultHandling() {
        assertNull(WatchMediaKeyRouter.commandFor(KeyEvent.KEYCODE_A))
        assertNull(WatchMediaKeyRouter.commandFor(9999))
        assertFalse(WatchMediaKeyRouter.dispatch(KeyEvent.KEYCODE_A, recorder.actions))
        assertFalse(WatchMediaKeyRouter.dispatch(9999, recorder.actions))
        assertTrue("unhandled keys must not trigger Watch actions", recorder.events.isEmpty())
    }

    @Test
    fun everyMappedKeyIsConsumed() {
        val mappedKeys = listOf(
            KeyEvent.KEYCODE_MEDIA_PLAY,
            KeyEvent.KEYCODE_MEDIA_PAUSE,
            KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE,
            KeyEvent.KEYCODE_HEADSETHOOK,
            KeyEvent.KEYCODE_MEDIA_FAST_FORWARD,
            KeyEvent.KEYCODE_MEDIA_REWIND,
            KeyEvent.KEYCODE_MEDIA_NEXT,
            KeyEvent.KEYCODE_MEDIA_SKIP_FORWARD,
            KeyEvent.KEYCODE_MEDIA_PREVIOUS,
            KeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD,
            KeyEvent.KEYCODE_MEDIA_STOP,
        )
        mappedKeys.forEach { keyCode ->
            assertTrue("key $keyCode should be consumed", WatchMediaKeyRouter.dispatch(keyCode, recorder.actions))
        }
        assertEquals(mappedKeys.size, recorder.events.size)
    }
}
