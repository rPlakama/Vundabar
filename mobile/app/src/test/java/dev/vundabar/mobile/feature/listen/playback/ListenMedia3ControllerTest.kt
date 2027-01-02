package dev.vundabar.mobile.feature.listen.playback

import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Controller-level tests for the public methods added for the Media3 adapter:
 * [ListenPlaybackController.setRepeat] (direct `off`/`all`/`one` reached through
 * the native `cycle_repeat` command) and
 * [ListenPlaybackController.replaceQueue] (`Player.setMediaItems` semantics:
 * paused mirror-only replacement, paused native swap + start position, autoplay
 * replacement, rollback on rejection and clear on empty).
 */
class ListenMedia3ControllerTest {
    private val one = testTrack(
        1L,
        title = "One",
        artist = "Artist 1",
        album = "Album 1",
        durationMs = 120_000L,
    )
    private val two = testTrack(
        2L,
        title = "Two",
        artist = "Artist 2",
        album = "Album 2",
        durationMs = 180_000L,
    )
    private val three = testTrack(
        3L,
        title = "Three",
        artist = "Artist 3",
        album = "Album 3",
        durationMs = 200_000L,
    )
    private val tracks = listOf(one, two, three)

    private class Harness(
        val engine: FakeListenEngine = FakeListenEngine(),
        val credentials: FakeCredentialsSource = FakeCredentialsSource(),
        val launcher: FakeServiceLauncher = FakeServiceLauncher(),
    ) {
        val controller = ListenPlaybackController(engine, credentials, launcher, Dispatchers.Unconfined)

        fun release() {
            controller.release()
        }
    }

    // ---------------------------------------------------------------------
    // Media3 adapter support: direct repeat mode + paused queue replacement
    // ---------------------------------------------------------------------

    @Test
    fun setRepeatWalksNativeCycleToRequestedMode() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)

        // off -> one needs two native cycle_repeat steps (off -> all -> one).
        h.controller.setRepeat(ListenRepeat.ONE)
        var state = h.controller.state.value
        assertEquals("one", state.repeat)
        assertEquals(2, h.engine.commands.count { it.action == "cycle_repeat" })
        assertTrue(state.isPlaying)

        // one -> all is two steps as well (one -> off -> all).
        h.controller.setRepeat("all")
        state = h.controller.state.value
        assertEquals("all", state.repeat)
        assertEquals(4, h.engine.commands.count { it.action == "cycle_repeat" })

        // all -> off is two steps as well (all -> one -> off); only off -> all is a single step.
        h.controller.setRepeat("off")
        state = h.controller.state.value
        assertEquals("off", state.repeat)
        assertEquals(6, h.engine.commands.count { it.action == "cycle_repeat" })

        // Requesting the current mode again is a no-op.
        h.controller.setRepeat("off")
        assertEquals(6, h.engine.commands.count { it.action == "cycle_repeat" })
        assertEquals("off", h.controller.state.value.repeat)
        h.release()
    }

    @Test
    fun setRepeatWithoutHandleOnlyMirrorsAndSeedsOnNextPlay() {
        val h = Harness()
        h.controller.enqueue(one)
        h.controller.enqueue(two)
        h.controller.setRepeat("all")

        var state = h.controller.state.value
        assertEquals("all", state.repeat)
        assertTrue(h.engine.commands.isEmpty())
        assertEquals(0, h.engine.createCount)

        h.controller.play()
        state = h.controller.state.value
        assertTrue(state.isPlaying)
        val setQueue = h.engine.commands.single { it.action == "set_queue" }
        assertEquals("all", setQueue.repeat)
        assertEquals(listOf(1L, 2L), setQueue.items?.map { it.itemId })
        h.release()
    }

    @Test
    fun setRepeatOnUnavailableEngineUpdatesMirrorOnly() {
        val engine = FakeListenEngine(isAvailable = false)
        val h = Harness(engine = engine)
        h.controller.playQueue(tracks, startIndex = 1)

        h.controller.setRepeat("one")
        val state = h.controller.state.value
        assertEquals("one", state.repeat)
        assertFalse(state.isNative)
        assertNotNull(state.error)
        assertTrue(engine.commands.isEmpty())
        h.release()
    }

    @Test
    fun setRepeatPartialFailureKeepsAcceptedStepsAndSurfacesErrorUntilNextSuccess() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)
        // set_queue already consumed the first accepted command.
        h.engine.acceptOnlyCommands = 2

        // off -> one needs two cycles; the engine accepts only the first (off -> all).
        h.controller.setRepeat("one")
        var state = h.controller.state.value
        assertEquals("all", state.repeat)
        assertEquals(ListenPlaybackErrors.NATIVE_COMMAND_FAILED, state.error)
        assertEquals(2, h.engine.commands.count { it.action == "cycle_repeat" })

        h.engine.acceptOnlyCommands = -1
        h.controller.setRepeat("one")
        state = h.controller.state.value
        assertEquals("one", state.repeat)
        assertNull(state.error)
        h.release()
    }

    @Test
    fun replaceQueuePausedMirrorsQueueWithoutNativeOrServiceThenPlaySeeds() {
        val h = Harness()
        h.controller.replaceQueue(
            listOf(one, two),
            startIndex = 1,
            contextLabel = "Album · Mix",
            autoplay = false,
        )

        var state = h.controller.state.value
        assertEquals(listOf(1L, 2L), state.queue.map { it.id })
        assertEquals(1, state.currentIndex)
        assertEquals(2L, state.current?.id)
        assertEquals("Album · Mix", state.contextLabel)
        assertFalse(state.isPlaying)
        assertFalse(state.isBuffering)
        assertTrue(state.isNative)
        assertNull(state.error)
        assertEquals(0, h.engine.createCount)
        assertEquals(0, h.launcher.starts)
        assertTrue(h.engine.commands.isEmpty())

        h.controller.play()
        state = h.controller.state.value
        assertTrue(state.isPlaying)
        assertEquals(1, state.currentIndex)
        assertEquals(1, h.engine.createCount)
        val command = h.engine.commands.single()
        assertEquals("set_queue", command.action)
        assertEquals(1, command.startIndex)
        assertEquals(listOf(1L, 2L), command.items?.map { it.itemId })
        assertTrue(command.autoplay!!)
        assertEquals(1, h.launcher.starts)
        h.release()
    }

    @Test
    fun replaceQueuePausedWithExistingHandleSwapsQueueWithoutAutoplayThenSeeks() {
        val h = Harness()
        h.controller.playQueue(listOf(one, two), startIndex = 0)

        h.controller.replaceQueue(
            listOf(two, three),
            startIndex = 1,
            autoplay = false,
            startPositionMs = 42_000L,
        )

        val state = h.controller.state.value
        assertEquals(listOf(2L, 3L), state.queue.map { it.id })
        assertEquals(1, state.currentIndex)
        assertEquals(3L, state.current?.id)
        assertFalse(state.isPlaying)
        assertEquals(42_000L, state.positionMs)
        assertEquals(200_000L, state.durationMs)

        val setQueue = h.engine.commands.last { it.action == "set_queue" }
        assertEquals(listOf(2L, 3L), setQueue.items?.map { it.itemId })
        assertEquals(1, setQueue.startIndex)
        assertFalse(setQueue.autoplay!!)
        assertEquals(listOf(42_000L), h.engine.seekCalls)
        h.release()
    }

    @Test
    fun replaceQueueAutoplayReplacesQueueAndSeeksStartPosition() {
        val h = Harness()
        h.controller.replaceQueue(
            listOf(two, three),
            startIndex = 1,
            autoplay = true,
            startPositionMs = 5_000L,
        )

        val state = h.controller.state.value
        assertTrue(state.isPlaying)
        assertEquals(1, state.currentIndex)
        assertEquals(3L, state.current?.id)
        assertEquals(5_000L, state.positionMs)
        assertEquals(listOf(5_000L), h.engine.seekCalls)
        assertEquals(1, h.launcher.starts)

        val setQueue = h.engine.commands.first()
        assertEquals("set_queue", setQueue.action)
        assertEquals(listOf(2L, 3L), setQueue.items?.map { it.itemId })
        assertEquals(1, setQueue.startIndex)
        assertTrue(setQueue.autoplay!!)
        h.release()
    }

    @Test
    fun replaceQueuePausedCommandRejectionRollsBackMirrorAndKeepsPlayback() {
        val h = Harness()
        h.controller.playQueue(listOf(one, two), startIndex = 0)
        h.engine.rejectCommands = true

        h.controller.replaceQueue(listOf(three), startIndex = 0, contextLabel = "New", autoplay = false)

        val state = h.controller.state.value
        assertEquals(listOf(1L, 2L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertNull(state.contextLabel)
        assertTrue(state.isPlaying)
        assertEquals(ListenPlaybackErrors.NATIVE_COMMAND_FAILED, state.error)
        h.release()
    }

    @Test
    fun replaceQueueEmptyClearsAndStopsService() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)

        h.controller.replaceQueue(emptyList(), autoplay = false)

        val state = h.controller.state.value
        assertTrue(state.queue.isEmpty())
        assertEquals(-1, state.currentIndex)
        assertFalse(state.isPlaying)
        assertEquals("clear", h.engine.commands.last().action)
        assertEquals(1, h.engine.destroyCount)
        assertEquals(1, h.launcher.stops)
        h.release()
    }
}
