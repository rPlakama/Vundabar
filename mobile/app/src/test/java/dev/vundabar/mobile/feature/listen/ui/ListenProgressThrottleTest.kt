package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackState
import dev.vundabar.mobile.feature.listen.playback.ListenQueueTrack
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Pure state-machine tests for throttled Listen progress write-back. */
class ListenProgressThrottleTest {
    private val throttle = ListenProgressThrottle()

    private fun state(
        trackId: Long? = 1L,
        positionMs: Long = 0L,
        durationMs: Long = 180_000L,
        isPlaying: Boolean = true,
        isBuffering: Boolean = false,
        isEnded: Boolean = false,
        queueIds: List<Long> = listOfNotNull(trackId),
    ): ListenPlaybackState {
        val queue = queueIds.map { ListenQueueTrack(id = it, title = "Track $it", durationMs = durationMs) }
        val current = trackId?.let { id ->
            queue.firstOrNull { it.id == id } ?: ListenQueueTrack(id = id, title = "Track $id", durationMs = durationMs)
        }
        return ListenPlaybackState(
            queue = queue,
            currentIndex = current?.let { queue.indexOfFirst { track -> track.id == it.id } } ?: -1,
            current = current,
            isPlaying = isPlaying,
            isBuffering = isBuffering,
            positionMs = positionMs,
            durationMs = durationMs,
            isEnded = isEnded,
        )
    }

    private fun report(trackId: Long, positionMs: Long, durationMs: Long = 180_000L, completed: Boolean = false) =
        ListenProgressReport(trackId, positionMs, durationMs, completed)

    @Test
    fun noisyStartIsIgnoredUntilMinimumPosition() {
        assertTrue(throttle.onState(state(positionMs = 0L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 500L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 2_999L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 3_000L)).isEmpty())
    }

    @Test
    fun heartbeatReportsEveryTenSecondsOfAudioProgress() {
        throttle.onState(state(positionMs = 0L))
        assertTrue(throttle.onState(state(positionMs = 5_000L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 9_999L)).isEmpty())
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        assertTrue(throttle.onState(state(positionMs = 15_000L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 19_999L)).isEmpty())
        assertEquals(listOf(report(1L, 20_000L)), throttle.onState(state(positionMs = 20_000L)))
        assertTrue(throttle.onState(state(positionMs = 20_250L)).isEmpty())
    }

    @Test
    fun forwardSeekOfAtLeastHeartbeatReportsImmediately() {
        throttle.onState(state(positionMs = 0L))
        assertEquals(listOf(report(1L, 12_000L)), throttle.onState(state(positionMs = 12_000L)))
    }

    @Test
    fun shortForwardSeekWaitsForHeartbeat() {
        throttle.onState(state(positionMs = 0L))
        assertTrue(throttle.onState(state(positionMs = 9_000L)).isEmpty())
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
    }

    @Test
    fun pauseFlushesFinalPositionOnce() {
        throttle.onState(state(positionMs = 0L))
        assertTrue(throttle.onState(state(positionMs = 7_000L)).isEmpty())
        assertEquals(listOf(report(1L, 7_000L)), throttle.onState(state(positionMs = 7_000L, isPlaying = false)))
        assertTrue(throttle.onState(state(positionMs = 7_000L, isPlaying = false)).isEmpty())

        // Resume: the 10 s heartbeat counts from the flushed 7 s position.
        assertTrue(throttle.onState(state(positionMs = 7_000L, isPlaying = true)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 12_000L)).isEmpty())
        assertEquals(listOf(report(1L, 17_000L)), throttle.onState(state(positionMs = 17_000L)))
    }

    @Test
    fun pauseWithoutMeaningfulProgressDoesNotWrite() {
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        assertTrue(throttle.onState(state(positionMs = 11_000L, isPlaying = false)).isEmpty())
        // Track change flushes the un-reported 1 s tail.
        assertEquals(listOf(report(1L, 11_000L)), throttle.onState(state(trackId = 2L, positionMs = 0L)))
    }

    @Test
    fun bufferingDoesNotCountAsPause() {
        assertTrue(throttle.onState(state(positionMs = 7_000L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 7_000L, isPlaying = false, isBuffering = true)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 7_500L, isPlaying = true)).isEmpty())
        assertEquals(
            listOf(report(1L, 7_500L)),
            throttle.onState(state(positionMs = 7_500L, isPlaying = false)),
        )
    }

    @Test
    fun backwardSeekReportsImmediatelyIncludingZero() {
        throttle.onState(state(positionMs = 0L))
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        assertEquals(listOf(report(1L, 20_000L)), throttle.onState(state(positionMs = 20_000L)))
        // Seek back to 3 s while playing: report the new position at once.
        assertEquals(listOf(report(1L, 3_000L)), throttle.onState(state(positionMs = 3_000L)))
        // Seek back to the very start: progress 0 clears stale "continue listening" position.
        assertEquals(listOf(report(1L, 0L)), throttle.onState(state(positionMs = 0L)))
        assertTrue(throttle.onState(state(positionMs = 2_000L)).isEmpty())
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
    }

    @Test
    fun completionIsReportedOncePerPlayCycle() {
        throttle.onState(state(positionMs = 0L))
        // 178.6 s is inside the 1.5 s completion slack while still playing.
        assertEquals(listOf(report(1L, 178_600L, completed = true)), throttle.onState(state(positionMs = 178_600L)))
        assertTrue(throttle.onState(state(positionMs = 178_600L)).isEmpty())
        // Engine then reports ended at the exact duration: no duplicate completion.
        assertTrue(throttle.onState(state(positionMs = 180_000L, isPlaying = false, isEnded = true)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 180_000L, isPlaying = false, isEnded = true)).isEmpty())
    }

    @Test
    fun endedReportForcesCompletedAtDuration() {
        throttle.onState(state(positionMs = 0L))
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        val reports = throttle.onState(state(positionMs = 179_000L, isPlaying = false, isEnded = true))
        assertEquals(listOf(report(1L, 180_000L, completed = true)), reports)
        assertTrue(throttle.onState(state(positionMs = 180_000L, isPlaying = false, isEnded = true)).isEmpty())
    }

    @Test
    fun shortTrackCompletesWithoutPriorHeartbeat() {
        val reports = throttle.onState(state(positionMs = 7_000L, durationMs = 8_000L))
        assertEquals(listOf(report(1L, 7_000L, durationMs = 8_000L, completed = true)), reports)
        assertTrue(throttle.onState(state(positionMs = 7_500L, durationMs = 8_000L)).isEmpty())
    }

    @Test
    fun trackChangeFlushesOutgoingTrackThenTracksNextTrack() {
        throttle.onState(state(positionMs = 0L))
        assertTrue(throttle.onState(state(positionMs = 7_000L)).isEmpty())
        val change = throttle.onState(state(trackId = 2L, positionMs = 0L))
        assertEquals(listOf(report(1L, 7_000L)), change)
        // A second emission for track 2 (position still 0) must not repeat the flush.
        assertTrue(throttle.onState(state(trackId = 2L, positionMs = 250L)).isEmpty())
        assertEquals(listOf(report(2L, 10_000L)), throttle.onState(state(trackId = 2L, positionMs = 10_000L)))
    }

    @Test
    fun skippedShortTrackIsNotReportedOnTrackChange() {
        throttle.onState(state(positionMs = 2_000L))
        assertTrue(throttle.onState(state(trackId = 2L, positionMs = 0L)).isEmpty())
        assertEquals(listOf(report(2L, 10_000L)), throttle.onState(state(trackId = 2L, positionMs = 10_000L)))
    }

    @Test
    fun trackChangeAfterHeartbeatDoesNotRepeatSamePosition() {
        throttle.onState(state(positionMs = 0L))
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        assertTrue(throttle.onState(state(trackId = 2L, positionMs = 0L)).isEmpty())
    }

    @Test
    fun nearEndTrackChangeFlushesCompletion() {
        // 178 s: heartbeat reports, not yet inside completion slack.
        assertEquals(listOf(report(1L, 178_000L)), throttle.onState(state(positionMs = 178_000L)))
        // Paused at 179 s (inside slack, 1 s delta): no pause flush yet.
        assertTrue(throttle.onState(state(positionMs = 179_000L, isPlaying = false)).isEmpty())
        // Switching tracks while within the slack finalizes the outgoing track as completed.
        assertEquals(
            listOf(report(1L, 180_000L, completed = true)),
            throttle.onState(state(trackId = 2L, positionMs = 0L)),
        )
    }

    @Test
    fun clearingTheQueueFlushesLastKnownPositionAndResets() {
        throttle.onState(state(positionMs = 0L))
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        assertTrue(throttle.onState(state(positionMs = 13_000L)).isEmpty())
        val cleared = throttle.onState(ListenPlaybackState())
        assertEquals(listOf(report(1L, 13_000L)), cleared)
        assertTrue(throttle.onState(ListenPlaybackState()).isEmpty())
        // A fresh queue starts from a clean state.
        assertEquals(listOf(report(3L, 10_000L)), throttle.onState(state(trackId = 3L, positionMs = 10_000L)))
    }

    @Test
    fun clearingAfterPauseFlushDoesNotDuplicate() {
        assertTrue(throttle.onState(state(positionMs = 7_000L)).isEmpty())
        assertEquals(listOf(report(1L, 7_000L)), throttle.onState(state(positionMs = 7_000L, isPlaying = false)))
        assertTrue(throttle.onState(ListenPlaybackState()).isEmpty())
    }

    @Test
    fun repeatOneRestartStartsFreshCycle() {
        throttle.onState(state(positionMs = 0L))
        assertEquals(listOf(report(1L, 178_600L, completed = true)), throttle.onState(state(positionMs = 178_600L)))
        // Repeat-one restarts the same track at 0: no duplicate completion and no spurious 0 report.
        assertTrue(throttle.onState(state(positionMs = 0L)).isEmpty())
        assertTrue(throttle.onState(state(positionMs = 5_000L)).isEmpty())
        assertEquals(listOf(report(1L, 10_000L)), throttle.onState(state(positionMs = 10_000L)))
        assertEquals(listOf(report(1L, 178_600L, completed = true)), throttle.onState(state(positionMs = 178_600L)))
    }

    @Test
    fun invalidTrackIdFlushesPreviousTrackAndIgnoresPlaceholder() {
        assertTrue(throttle.onState(state(positionMs = 7_000L)).isEmpty())
        val reports = throttle.onState(state(trackId = 0L, positionMs = 0L))
        assertEquals(listOf(report(1L, 7_000L)), reports)
        assertTrue(throttle.onState(state(trackId = 0L, positionMs = 5_000L)).isEmpty())
    }

    @Test
    fun durationFallsBackToCurrentQueueTrackWhenStateDurationIsZero() {
        val s = state(positionMs = 20_000L, durationMs = 0L).copy(
            current = ListenQueueTrack(id = 1L, title = "Track 1", durationMs = 90_000L),
        )
        val reports = throttle.onState(s)
        assertEquals(listOf(report(1L, 20_000L, durationMs = 90_000L)), reports)
    }
}
