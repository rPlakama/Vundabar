package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.dto.ListenProgressUpdateRequest
import dev.vundabar.mobile.feature.listen.playback.FakeCredentialsSource
import dev.vundabar.mobile.feature.listen.playback.FakeListenEngine
import dev.vundabar.mobile.feature.listen.playback.FakeServiceLauncher
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackController
import dev.vundabar.mobile.feature.listen.playback.testTrack
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * End-to-end reporter tests through the real [ListenPlaybackController] and
 * the in-memory fake engine: state snapshots at 250 ms cadence are throttled
 * into writes, and pause / seek / track change / completion flush correctly.
 */
class ListenProgressReporterTest {
    private val trackOne = testTrack(1L, title = "One", durationMs = 180_000L)
    private val trackTwo = testTrack(2L, title = "Two", durationMs = 120_000L)

    private class Harness(
        onSink: ((Long, ListenProgressUpdateRequest) -> Unit)? = null,
    ) {
        val engine = FakeListenEngine()
        val controller = ListenPlaybackController(
            engine = engine,
            credentialsSource = FakeCredentialsSource(),
            serviceLauncher = FakeServiceLauncher(),
            dispatcher = Dispatchers.Unconfined,
        )
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val submissions = mutableListOf<Pair<Long, ListenProgressUpdateRequest>>()
        val reporter = ListenProgressReporter(
            controller = controller,
            sink = ListenProgressSink { trackId, body ->
                onSink?.invoke(trackId, body)
                submissions += trackId to body
            },
            scope = scope,
        )

        fun start() = reporter.start()

        fun advance(positionMs: Long, state: String = "playing") {
            engine.snap = engine.snap.copy(positionMs = positionMs, state = state)
            controller.refreshSnapshot()
        }

        fun close() {
            scope.cancel()
        }
    }

    private fun harness(onSink: ((Long, ListenProgressUpdateRequest) -> Unit)? = null) = Harness(onSink).apply { start() }

    @Test
    fun throttlesHeartbeatsAndFlushesOnPauseAndTrackChange() {
        val h = harness()
        h.controller.playQueue(listOf(trackOne, trackTwo), startIndex = 0, contextLabel = "Album · Dawn")
        h.advance(5_000L)
        assertTrue(h.submissions.isEmpty())

        h.advance(10_000L)
        assertEquals(listOf(1L to ListenProgressUpdateRequest(10_000L, 180_000L, false)), h.submissions)

        h.advance(13_000L)
        assertEquals(1, h.submissions.size)

        // Pause flushes the un-reported 3 s tail.
        h.engine.snap = h.engine.snap.copy(state = "paused")
        h.controller.refreshSnapshot()
        assertEquals(2, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(13_000L, 180_000L, false), h.submissions.last())

        // Resume, then skip to the next track: track one's 15 s tail flushes before track two starts.
        h.controller.play()
        h.advance(15_000L)
        assertEquals(2, h.submissions.size)
        h.controller.next()
        assertEquals(3, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(15_000L, 180_000L, false), h.submissions.last())

        // Track two heartbeats use its own duration and never mix with track one's state.
        h.advance(10_000L)
        assertEquals(4, h.submissions.size)
        assertEquals(2L to ListenProgressUpdateRequest(10_000L, 120_000L, false), h.submissions.last())
        h.close()
    }

    @Test
    fun pauseFlushAndCompletionReachTheServerContract() {
        val h = harness()
        h.controller.playQueue(listOf(trackOne), startIndex = 0, contextLabel = "Liked")
        h.advance(7_000L)
        assertTrue(h.submissions.isEmpty())

        h.controller.pause()
        assertEquals(1, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(7_000L, 180_000L, false), h.submissions.single())

        h.controller.play()
        h.advance(178_600L)
        assertEquals(2, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(178_600L, 180_000L, true), h.submissions.last())

        // Engine `ended` at the exact duration: completion is not sent twice.
        h.advance(180_000L, state = "ended")
        assertEquals(2, h.submissions.size)
        h.close()
    }

    @Test
    fun queueClearFlushesLastKnownProgressThenGoesQuiet() {
        val h = harness()
        h.controller.playQueue(listOf(trackOne), startIndex = 0, contextLabel = null)
        h.advance(10_000L)
        h.advance(12_500L)
        assertEquals(1, h.submissions.size)

        h.controller.clear()
        assertEquals(2, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(12_500L, 180_000L, false), h.submissions.last())

        h.advance(0L)
        h.advance(5_000L)
        assertEquals(2, h.submissions.size)
        h.close()
    }

    @Test
    fun sinkFailureIsSwallowedAndNextHeartbeatRetries() {
        var attempts = 0
        val h = harness { _, _ ->
            attempts += 1
            if (attempts == 1) throw IllegalStateException("offline")
        }
        h.controller.playQueue(listOf(trackOne), 0, "Album")
        h.advance(10_000L)
        assertEquals(1, attempts)
        assertTrue("failed write is not recorded", h.submissions.isEmpty())

        h.advance(20_000L)
        assertEquals(2, attempts)
        assertEquals(listOf(1L to ListenProgressUpdateRequest(20_000L, 180_000L, false)), h.submissions)
        h.close()
    }

    @Test
    fun backwardSeekInControllerIsReportedImmediately() {
        val h = harness()
        h.controller.playQueue(listOf(trackOne), 0, "Album")
        h.advance(10_000L)
        h.advance(25_000L)
        assertEquals(2, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(25_000L, 180_000L, false), h.submissions.last())

        // Seeking back to the start reports 0 immediately, clearing stale progress on the server.
        h.controller.seekTo(0L)
        assertEquals(3, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(0L, 180_000L, false), h.submissions.last())

        // A small forward seek waits for the next heartbeat instead of flooding writes.
        h.controller.seekTo(3_000L)
        assertEquals(3, h.submissions.size)
        h.advance(13_000L)
        assertEquals(4, h.submissions.size)
        assertEquals(1L to ListenProgressUpdateRequest(13_000L, 180_000L, false), h.submissions.last())
        h.close()
    }
}
