package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.ServerCredentials
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Controller behaviour tests against the in-memory [FakeListenEngine]:
 * queue seeding/auth/URL mapping, transport commands, snapshot-driven state,
 * rollback on command failure, service lifecycle hand-off, handle re-seeding
 * after service destruction and graceful degradation without the native `.so`.
 */
class ListenPlaybackControllerTest {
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
        coverUrl = "/api/v1/listen/cover/3",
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

    private fun apiKeyCredentials() = ServerCredentials(
        baseUrl = "https://vundabar.example",
        authMode = AuthMode.ApiKey,
        apiKey = "vnd_secret_token",
    )

    @Test
    fun playQueueSeedsNativeQueueWithResolvedUrlsAuthAndMetadata() {
        val h = Harness(credentials = FakeCredentialsSource(apiKeyCredentials()))
        h.controller.playQueue(tracks, startIndex = 1, contextLabel = "Album 1")

        val state = h.controller.state.value
        assertTrue(state.isNative)
        assertTrue(state.isPlaying)
        assertFalse(state.isBuffering)
        assertFalse(state.isEnded)
        assertNull(state.error)
        assertEquals(3, state.queue.size)
        assertEquals(1, state.currentIndex)
        assertEquals(2L, state.current?.id)
        assertEquals("Two", state.current?.title)
        assertEquals("Album 1", state.contextLabel)
        assertEquals(180_000L, state.durationMs)
        assertEquals(0L, state.positionMs)
        assertFalse(state.shuffle)
        assertEquals("off", state.repeat)
        assertTrue(state.isAudioOnly)
        assertEquals(1, h.launcher.starts)

        val command = h.engine.commands.single()
        assertEquals("set_queue", command.action)
        assertEquals(listOf(1L, 2L, 3L), command.items?.map { it.itemId })
        assertEquals(1, command.startIndex)
        assertFalse(command.shuffle!!)
        assertEquals("off", command.repeat)
        assertTrue(command.autoplay!!)

        val item = command.items!![1]
        assertEquals(2L, item.itemId)
        assertEquals("https://vundabar.example/api/v1/listen/stream/direct/2", item.url)
        assertEquals("https://vundabar.example/api/v1/listen/cover/2", item.coverUrl)
        assertEquals("https://vundabar.example", item.baseUrl)
        assertEquals("Authorization", item.authHeaderName)
        assertEquals("Bearer vnd_secret_token", item.authHeaderValue)
        assertNull(item.csrfToken)
        assertEquals("Two", item.title)
        assertEquals("Artist 2", item.artist)
        assertEquals("Album 2", item.album)
        assertEquals(180_000L, item.durationMs)
        assertFalse(item.isLocalFile)
        assertFalse(item.isHls)
        assertEquals(0L, item.startPositionMs)
        h.release()
    }

    @Test
    fun cookieCredentialsForwardCookieHeaderAndCsrfToken() {
        val creds = ServerCredentials(
            baseUrl = "https://v.example",
            authMode = AuthMode.Cookie,
            sessionToken = "sess-123",
            csrfToken = "csrf-456",
        )
        val h = Harness(credentials = FakeCredentialsSource(creds))
        h.controller.playQueue(listOf(one), startIndex = 0, contextLabel = "Liked")

        val item = h.engine.commands.single().items!!.single()
        assertEquals("https://v.example/api/v1/listen/stream/direct/1", item.url)
        assertEquals("https://v.example", item.baseUrl)
        assertEquals("Cookie", item.authHeaderName)
        assertEquals("vundabar_session=sess-123", item.authHeaderValue)
        assertEquals("csrf-456", item.csrfToken)
        assertEquals("Liked", h.controller.state.value.contextLabel)
        h.release()
    }

    @Test
    fun localFileTracksKeepPathAndSkipResolutionAndAuth() {
        val local = testTrack(
            9L,
            title = "Local Song",
            url = "/data/user/0/dev.vundabar.mobile/files/offline/song.flac",
            isLocalFile = true,
            coverUrl = null,
        )
        val h = Harness(credentials = FakeCredentialsSource(apiKeyCredentials()))
        h.controller.playQueue(listOf(local))

        val item = h.engine.commands.single().items!!.single()
        assertEquals("/data/user/0/dev.vundabar.mobile/files/offline/song.flac", item.url)
        assertTrue(item.isLocalFile)
        assertNull(item.baseUrl)
        assertNull(item.authHeaderName)
        assertNull(item.authHeaderValue)
        assertNull(item.csrfToken)
        assertNull(item.coverUrl)
        assertTrue(h.controller.state.value.isPlaying)
        h.release()
    }

    @Test
    fun pauseResumeSeekClampAndVolume() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)
        assertTrue(h.controller.state.value.isPlaying)

        h.controller.togglePlayPause()
        var state = h.controller.state.value
        assertFalse(state.isPlaying)
        assertFalse(state.isBuffering)
        assertEquals("paused", h.engine.snap.state)
        assertEquals(1, h.engine.pauseCalls)
        assertEquals(1, h.launcher.starts)
        assertEquals(1, h.engine.commands.size)

        h.controller.togglePlayPause()
        state = h.controller.state.value
        assertTrue(state.isPlaying)
        assertEquals(1, h.engine.playCalls)
        assertEquals(1, h.launcher.starts)

        h.controller.seekTo(45_000L)
        assertEquals(45_000L, h.controller.state.value.positionMs)
        assertEquals(45_000L, h.engine.seekCalls.last())

        h.controller.seekTo(-10L)
        assertEquals(0L, h.controller.state.value.positionMs)
        assertEquals(0L, h.engine.seekCalls.last())

        h.controller.seekTo(999_999L)
        assertEquals(120_000L, h.controller.state.value.positionMs)
        assertEquals(120_000L, h.engine.seekCalls.last())

        h.controller.pause()
        assertFalse(h.controller.state.value.isPlaying)

        h.controller.setVolume(0.35f)
        assertEquals(0.35f, h.engine.volumeCalls.last(), 0.0001f)
        h.controller.setVolume(-2f)
        assertEquals(0f, h.engine.volumeCalls.last(), 0.0001f)
        h.controller.setVolume(3f)
        assertEquals(1f, h.engine.volumeCalls.last(), 0.0001f)
        val calls = h.engine.volumeCalls.size
        h.controller.setVolume(Float.NaN)
        assertEquals(calls, h.engine.volumeCalls.size)
        h.release()
    }

    @Test
    fun toggleWhileBufferingPauses() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)
        h.engine.snap = h.engine.snap.copy(state = "buffering")
        h.controller.refreshSnapshot()
        assertTrue(h.controller.state.value.isBuffering)
        assertFalse(h.controller.state.value.isPlaying)
        h.controller.togglePlayPause()
        assertFalse(h.controller.state.value.isBuffering)
        assertFalse(h.controller.state.value.isPlaying)
        assertEquals(1, h.engine.pauseCalls)
        h.release()
    }

    @Test
    fun nextPreviousRestartThresholdAndWrap() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)
        h.controller.next()
        var state = h.controller.state.value
        assertEquals(1, state.currentIndex)
        assertEquals(2L, state.current?.id)
        assertTrue(state.isPlaying)
        assertEquals("next", h.engine.commands.last().action)

        // Past 3s: previous restarts the current track instead of stepping back.
        h.controller.seekTo(5_000L)
        h.controller.previous()
        state = h.controller.state.value
        assertEquals(1, state.currentIndex)
        assertEquals(0L, state.positionMs)
        assertEquals("previous", h.engine.commands.last().action)

        // At the start: previous restarts the first track.
        h.controller.previous()
        state = h.controller.state.value
        assertEquals(0, state.currentIndex)
        assertEquals(1L, state.current?.id)
        assertEquals(0L, state.positionMs)

        // Repeat-all wraps at the end.
        h.controller.cycleRepeat()
        assertEquals("all", h.controller.state.value.repeat)
        h.controller.playIndex(2)
        assertEquals(2, h.controller.state.value.currentIndex)
        h.controller.next()
        state = h.controller.state.value
        assertEquals(0, state.currentIndex)
        assertTrue(state.isPlaying)
        assertFalse(state.isEnded)
        h.release()
    }

    @Test
    fun endedQueueMapsAndPlayReplaysSelectedItem() {
        val h = Harness()
        h.controller.playQueue(listOf(one, two), startIndex = 0)
        h.controller.next()
        assertEquals(1, h.controller.state.value.currentIndex)
        h.controller.next()
        val ended = h.controller.state.value
        assertTrue(ended.isEnded)
        assertFalse(ended.isPlaying)
        assertFalse(ended.isBuffering)
        assertNull(ended.error)
        assertEquals(1, ended.currentIndex)
        assertEquals(2L, ended.current?.id)
        assertEquals(180_000L, ended.positionMs)

        h.controller.play()
        val resumed = h.controller.state.value
        assertTrue(resumed.isPlaying)
        assertFalse(resumed.isEnded)
        assertEquals(1, resumed.currentIndex)
        assertEquals(0L, resumed.positionMs)
        assertEquals("play_index", h.engine.commands.last().action)
        assertEquals(1, h.engine.commands.last().index)
        h.release()
    }

    @Test
    fun playIndexSelectsTrackAndInvalidIndexIsIgnored() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)
        val before = h.engine.commands.size
        h.controller.playIndex(9)
        assertEquals(0, h.controller.state.value.currentIndex)
        assertEquals(before, h.engine.commands.size)
        assertNull(h.controller.state.value.error)

        h.controller.playIndex(2)
        val state = h.controller.state.value
        assertEquals("play_index", h.engine.commands.last().action)
        assertEquals(2, h.engine.commands.last().index)
        assertEquals(2, state.currentIndex)
        assertEquals(3L, state.current?.id)
        assertEquals(200_000L, state.durationMs)
        assertEquals(0L, state.positionMs)
        assertTrue(state.isPlaying)
        h.release()
    }

    @Test
    fun shuffleRepeatCommandsAndSnapshotAuthority() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)

        h.controller.setShuffle(true)
        assertEquals("set_shuffle", h.engine.commands.last().action)
        assertTrue(h.engine.commands.last().enabled!!)
        assertTrue(h.controller.state.value.shuffle)

        h.controller.setShuffle(false)
        assertFalse(h.engine.commands.last().enabled!!)
        assertFalse(h.controller.state.value.shuffle)

        h.controller.cycleRepeat()
        assertEquals("cycle_repeat", h.engine.commands.last().action)
        assertEquals("all", h.controller.state.value.repeat)
        h.controller.cycleRepeat()
        assertEquals("one", h.controller.state.value.repeat)
        h.controller.cycleRepeat()
        assertEquals("off", h.controller.state.value.repeat)

        // Snapshot values win once the engine reports a queue.
        h.engine.snap = h.engine.snap.copy(shuffle = true, repeat = "all")
        h.controller.refreshSnapshot()
        assertTrue(h.controller.state.value.shuffle)
        assertEquals("all", h.controller.state.value.repeat)
        h.release()
    }

    @Test
    fun queueEditsMirrorWebSemanticsAndForwardCommands() {
        val h = Harness()
        h.controller.playQueue(listOf(one, two), startIndex = 0, contextLabel = "Mix")
        h.controller.seekTo(4_000L)

        h.controller.enqueue(three)
        assertEquals("enqueue", h.engine.commands.last().action)
        assertEquals(3L, h.engine.commands.last().item?.itemId)
        var state = h.controller.state.value
        assertEquals(listOf(1L, 2L, 3L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertEquals(4_000L, state.positionMs)
        assertTrue(state.isPlaying)

        val four = testTrack(4L, title = "Four", durationMs = 90_000L)
        h.controller.playNext(four)
        assertEquals("play_next", h.engine.commands.last().action)
        assertEquals(4L, h.engine.commands.last().item?.itemId)
        state = h.controller.state.value
        assertEquals(listOf(1L, 4L, 2L, 3L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertEquals(4_000L, state.positionMs)

        h.controller.removeAt(2) // remove "Two"
        assertEquals("remove_at", h.engine.commands.last().action)
        assertEquals(2, h.engine.commands.last().index)
        state = h.controller.state.value
        assertEquals(listOf(1L, 4L, 3L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertEquals(4_000L, state.positionMs)

        h.controller.move(0, 2) // move "One" to the end; selection follows it
        assertEquals("move", h.engine.commands.last().action)
        assertEquals(0, h.engine.commands.last().from)
        assertEquals(2, h.engine.commands.last().to)
        state = h.controller.state.value
        assertEquals(listOf(4L, 3L, 1L), state.queue.map { it.id })
        assertEquals(2, state.currentIndex)
        assertEquals(1L, state.current?.id)
        assertEquals(4_000L, state.positionMs)
        assertTrue(state.isPlaying)

        h.controller.removeAt(2) // remove the current track -> next slot becomes current
        state = h.controller.state.value
        assertEquals(listOf(4L, 3L), state.queue.map { it.id })
        assertEquals(1, state.currentIndex)
        assertEquals(3L, state.current?.id)
        assertEquals(0L, state.positionMs)
        h.release()
    }

    @Test
    fun commandRejectionsRollBackMirrorAndSurfaceErrorUntilNextSuccess() {
        val h = Harness()
        h.controller.playQueue(listOf(one, two), startIndex = 0)
        h.engine.rejectCommands = true

        h.controller.enqueue(three)
        assertEquals(ListenPlaybackErrors.NATIVE_COMMAND_FAILED, h.controller.state.value.error)
        assertEquals(listOf(1L, 2L), h.controller.state.value.queue.map { it.id })
        assertEquals(0, h.controller.state.value.currentIndex)
        assertTrue(h.controller.state.value.isPlaying)

        h.controller.setShuffle(true)
        assertEquals(ListenPlaybackErrors.NATIVE_COMMAND_FAILED, h.controller.state.value.error)
        assertFalse(h.controller.state.value.shuffle)
        h.controller.cycleRepeat()
        assertEquals("off", h.controller.state.value.repeat)
        h.controller.playIndex(1)
        assertEquals(0, h.controller.state.value.currentIndex)
        h.controller.removeAt(0)
        assertEquals(listOf(1L, 2L), h.controller.state.value.queue.map { it.id })
        h.controller.move(0, 1)
        assertEquals(listOf(1L, 2L), h.controller.state.value.queue.map { it.id })

        h.engine.rejectCommands = false
        h.controller.next()
        assertNull(h.controller.state.value.error)
        assertEquals(1, h.controller.state.value.currentIndex)
        assertTrue(h.controller.state.value.isPlaying)
        h.release()
    }

    @Test
    fun snapshotErrorStopsPlaybackAndHealthySnapshotClearsIt() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 0)
        h.engine.snap = h.engine.snap.copy(state = "error", error = "decoder init failed")
        h.controller.refreshSnapshot()
        var state = h.controller.state.value
        assertEquals("decoder init failed", state.error)
        assertFalse(state.isPlaying)
        assertFalse(state.isBuffering)
        assertEquals(0, state.currentIndex)

        h.engine.snap = h.engine.snap.copy(state = "playing", error = null)
        h.controller.refreshSnapshot()
        state = h.controller.state.value
        assertNull(state.error)
        assertTrue(state.isPlaying)
        h.release()
    }

    @Test
    fun clearDestroysHandleStopsServiceAndResetsState() {
        val h = Harness()
        h.controller.playQueue(tracks, startIndex = 1, contextLabel = "Mix")
        h.controller.seekTo(1_000L)
        h.controller.clear()

        val state = h.controller.state.value
        assertTrue(state.queue.isEmpty())
        assertEquals(-1, state.currentIndex)
        assertNull(state.current)
        assertFalse(state.isPlaying)
        assertFalse(state.isBuffering)
        assertFalse(state.isEnded)
        assertFalse(state.isAudioOnly)
        assertNull(state.error)
        assertNull(state.contextLabel)
        assertEquals(0L, state.positionMs)
        assertEquals(0L, state.durationMs)
        assertTrue(state.isNative)

        assertEquals("clear", h.engine.commands.last().action)
        assertEquals(1, h.engine.destroyCount)
        assertEquals(1, h.launcher.starts)
        assertEquals(1, h.launcher.stops)
        h.release()
    }

    @Test
    fun removingLastTrackReleasesHandleAndStopsService() {
        val h = Harness()
        h.controller.playQueue(listOf(one), startIndex = 0)
        h.controller.removeAt(0)

        val state = h.controller.state.value
        assertTrue(state.queue.isEmpty())
        assertEquals(-1, state.currentIndex)
        assertNull(state.current)
        assertFalse(state.isPlaying)
        assertEquals("remove_at", h.engine.commands.last().action)
        assertEquals(1, h.engine.destroyCount)
        assertEquals(1, h.launcher.stops)
        h.release()
    }

    @Test
    fun enqueueBeforePlayOnlyMirrorsThenPlaySeedsQueue() {
        val h = Harness()
        h.controller.enqueue(one)
        var state = h.controller.state.value
        assertEquals(listOf(1L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertTrue(state.isNative)
        assertFalse(state.isPlaying)
        assertTrue(h.engine.commands.isEmpty())
        assertEquals(0, h.launcher.starts)
        assertEquals(0, h.engine.createCount)

        h.controller.playNext(two)
        state = h.controller.state.value
        assertEquals(listOf(1L, 2L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertTrue(h.engine.commands.isEmpty())
        assertEquals(0, h.launcher.starts)

        h.controller.play()
        state = h.controller.state.value
        assertTrue(state.isPlaying)
        assertEquals(0, state.currentIndex)
        assertEquals(1L, state.current?.id)
        assertEquals(1, h.engine.createCount)
        assertEquals(1, h.launcher.starts)
        val command = h.engine.commands.single()
        assertEquals("set_queue", command.action)
        assertEquals(listOf(1L, 2L), command.items?.map { it.itemId })
        assertEquals(0, command.startIndex)
        assertTrue(command.autoplay!!)
        h.release()
    }

    @Test
    fun serviceDestroyedReleasesHandleAndNextPlayReseedsMirroredQueue() {
        val h = Harness()
        h.controller.playQueue(listOf(one, two), startIndex = 1, contextLabel = "Mix")
        h.controller.onServiceDestroyed()

        var state = h.controller.state.value
        assertFalse(state.isPlaying)
        assertFalse(state.isBuffering)
        assertEquals(listOf(1L, 2L), state.queue.map { it.id })
        assertEquals(1, state.currentIndex)
        assertEquals(2L, state.current?.id)
        assertTrue(state.isNative)
        assertEquals(1, h.engine.destroyCount)
        assertEquals(1, h.launcher.starts)

        h.controller.play()
        state = h.controller.state.value
        assertTrue(state.isPlaying)
        assertEquals(1, state.currentIndex)
        assertEquals(2L, state.current?.id)
        assertEquals(2, h.engine.createCount)
        assertEquals(2, h.launcher.starts)
        val setQueue = h.engine.commands.last { it.action == "set_queue" }
        assertEquals(listOf(1L, 2L), setQueue.items?.map { it.itemId })
        assertEquals(1, setQueue.startIndex)
        assertTrue(setQueue.autoplay!!)
        h.release()
    }

    @Test
    fun engineCreateFailureDegradesThenRecoversOnRetry() {
        val h = Harness()
        h.engine.rejectCreate = true
        h.controller.playQueue(listOf(one), startIndex = 0, contextLabel = "Mix")
        var state = h.controller.state.value
        assertFalse(state.isNative)
        assertFalse(state.isPlaying)
        assertEquals(ListenPlaybackErrors.ENGINE_START_FAILED, state.error)
        assertEquals(listOf(1L), state.queue.map { it.id })
        assertEquals(0, state.currentIndex)
        assertEquals(0, h.launcher.starts)
        assertTrue(h.engine.commands.isEmpty())

        h.engine.rejectCreate = false
        h.controller.play()
        state = h.controller.state.value
        assertTrue(state.isNative)
        assertTrue(state.isPlaying)
        assertNull(state.error)
        assertEquals(2, h.engine.createCount)
        assertEquals(1, h.launcher.starts)
        assertEquals("set_queue", h.engine.commands.single().action)
        h.release()
    }

    @Test
    fun foregroundServiceRejectionDoesNotBlockPlaybackAndRetriesOnNextPlay() {
        val h = Harness(launcher = FakeServiceLauncher(acceptStart = false))
        h.controller.playQueue(listOf(one), startIndex = 0)
        assertTrue(h.controller.state.value.isPlaying)
        assertNull(h.controller.state.value.error)
        assertEquals(1, h.launcher.starts)

        h.controller.togglePlayPause()
        assertFalse(h.controller.state.value.isPlaying)
        assertEquals(1, h.launcher.starts)

        h.controller.togglePlayPause()
        assertTrue(h.controller.state.value.isPlaying)
        assertEquals(2, h.launcher.starts)
        assertNull(h.controller.state.value.error)
        h.release()
    }

    @Test
    fun unavailableEngineDegradesGracefullyWithoutNativeCalls() {
        val engine = FakeListenEngine(isAvailable = false)
        val h = Harness(engine = engine)
        assertFalse(h.controller.state.value.isNative)

        h.controller.playQueue(tracks, startIndex = 1, contextLabel = "Mix")
        var state = h.controller.state.value
        assertFalse(state.isNative)
        assertEquals(listOf(1L, 2L, 3L), state.queue.map { it.id })
        assertEquals(1, state.currentIndex)
        assertEquals(2L, state.current?.id)
        assertEquals("Mix", state.contextLabel)
        assertFalse(state.isPlaying)
        assertFalse(state.isBuffering)
        assertEquals(ListenPlaybackErrors.NATIVE_UNAVAILABLE, state.error)
        assertEquals(0, engine.createCount)
        assertEquals(0, h.launcher.starts)
        assertTrue(engine.commands.isEmpty())

        h.controller.play()
        assertEquals(ListenPlaybackErrors.NATIVE_UNAVAILABLE, h.controller.state.value.error)
        assertFalse(h.controller.state.value.isPlaying)

        h.controller.next()
        state = h.controller.state.value
        assertEquals(2, state.currentIndex)
        assertEquals(3L, state.current?.id)
        assertFalse(state.isNative)
        assertFalse(state.isPlaying)
        assertNotNull(state.error)

        h.controller.setShuffle(true)
        assertTrue(h.controller.state.value.shuffle)
        h.controller.cycleRepeat()
        assertEquals("all", h.controller.state.value.repeat)
        assertTrue(engine.commands.isEmpty())
        assertEquals(0, engine.createCount)

        h.controller.next() // repeat-all wraps locally
        state = h.controller.state.value
        assertEquals(0, state.currentIndex)
        assertFalse(state.isEnded)

        h.controller.seekTo(12_000L)
        assertEquals(12_000L, h.controller.state.value.positionMs)
        assertTrue(engine.seekCalls.isEmpty())

        h.controller.playIndex(2)
        state = h.controller.state.value
        assertEquals(2, state.currentIndex)
        assertEquals(3L, state.current?.id)
        assertFalse(state.isNative)

        h.controller.playNext(one)
        state = h.controller.state.value
        assertEquals(4, state.queue.size)
        assertEquals(listOf(1L, 2L, 3L, 1L), state.queue.map { it.id })

        h.controller.move(3, 0)
        state = h.controller.state.value
        assertEquals(listOf(1L, 1L, 2L, 3L), state.queue.map { it.id })
        assertEquals(3, state.currentIndex)

        h.controller.removeAt(0)
        state = h.controller.state.value
        assertEquals(listOf(1L, 2L, 3L), state.queue.map { it.id })
        assertEquals(2, state.currentIndex)

        h.controller.clear()
        state = h.controller.state.value
        assertTrue(state.queue.isEmpty())
        assertEquals(-1, state.currentIndex)
        assertNull(state.error)
        assertFalse(state.isNative)
        assertEquals(0, engine.createCount)
        assertTrue(engine.commands.isEmpty())
        h.release()
    }

    @Test
    fun emptyAndInvalidOperationsAreQuietNoOps() {
        val h = Harness()
        h.controller.play()
        h.controller.pause()
        h.controller.togglePlayPause()
        h.controller.next()
        h.controller.previous()
        h.controller.seekTo(500L)
        h.controller.playIndex(0)
        h.controller.removeAt(0)
        h.controller.move(0, 1)
        h.controller.playQueue(emptyList())

        val state = h.controller.state.value
        assertTrue(state.queue.isEmpty())
        assertEquals(-1, state.currentIndex)
        assertFalse(state.isPlaying)
        assertEquals(0L, state.positionMs)
        assertNull(state.error)
        assertTrue(state.isNative)
        assertEquals(0, h.engine.createCount)
        assertEquals(0, h.launcher.starts)
        assertTrue(h.engine.commands.isEmpty())
        h.release()
    }
}
