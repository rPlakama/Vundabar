package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackState
import dev.vundabar.mobile.feature.listen.playback.ListenRepeat

/**
 * One throttled write-back for `POST /api/v1/listen/tracks/{id}/progress`.
 *
 * [positionMs] is clamped to the known duration; [completed] is `true` once
 * when the track reaches its end (or the engine reports `ended`), which lets
 * the server finalize play history and increment the play count.
 */
data class ListenProgressReport(
    val trackId: Long,
    val positionMs: Long,
    val durationMs: Long,
    val completed: Boolean,
)

/**
 * Pure progress write-back state machine (no Android/coroutine dependencies).
 *
 * Policy — deterministic and position-based, so a 250 ms snapshot stream never
 * floods the server:
 *  - noisy starts are ignored until [minPositionMs] of playback;
 *  - a heartbeat is emitted every [heartbeatMs] of audio progress (a forward
 *    seek of at least that size therefore flushes immediately);
 *  - pausing flushes the final position once the segment advanced by at least
 *    [pauseFlushMs];
 *  - seeking backwards by at least [seekBackMs] reports the new position right
 *    away (including `0`, which clears stale "continue listening" progress);
 *  - finishing a track reports `completed = true` once per play cycle;
 *  - switching tracks / clearing the queue flushes the outgoing track before
 *    tracking the next one, and a repeat-one / manual replay after completion
 *    starts a fresh cycle.
 */
class ListenProgressThrottle(
    private val minPositionMs: Long = DEFAULT_MIN_POSITION_MS,
    private val heartbeatMs: Long = DEFAULT_HEARTBEAT_MS,
    private val pauseFlushMs: Long = DEFAULT_PAUSE_FLUSH_MS,
    private val seekBackMs: Long = DEFAULT_SEEK_BACK_MS,
    private val completionSlackMs: Long = DEFAULT_COMPLETION_SLACK_MS,
) {
    private var trackedTrackId: Long? = null
    private var trackedDurationMs: Long = 0L
    private var lastKnownPositionMs: Long = 0L
    private var lastKnownCompleted: Boolean = false
    private var lastReportedPositionMs: Long = 0L
    private var lastReportedCompleted: Boolean = false
    private var wasActive: Boolean = false

    /** Feed one playback state snapshot and return zero or more reports. */
    fun onState(state: ListenPlaybackState): List<ListenProgressReport> {
        val reports = mutableListOf<ListenProgressReport>()
        val current = state.current
        val trackId = current?.id?.takeIf { it > 0L }
        if (trackId == null) {
            flushTracked(reports)
            reset()
            return reports
        }
        if (trackId != trackedTrackId) {
            flushTracked(reports)
            reset()
            trackedTrackId = trackId
        }
        val durationMs = state.durationMs.takeIf { it > 0L } ?: current.durationMs.coerceAtLeast(0L)
        val positionMs = state.positionMs.coerceAtLeast(0L)
        trackedDurationMs = durationMs
        lastKnownPositionMs = positionMs

        val playing = state.isPlaying
        val active = playing || state.isBuffering
        val completedNow = state.isEnded ||
            (playing && durationMs > 0L && positionMs >= durationMs - completionSlackMs)

        // Repeat-one loop or manual replay after completion starts a fresh cycle.
        if (lastReportedCompleted && positionMs < lastReportedPositionMs - seekBackMs) {
            lastReportedCompleted = false
            lastReportedPositionMs = 0L
        }

        if (completedNow) {
            lastKnownCompleted = true
            if (!lastReportedCompleted) {
                val reportPosition = when {
                    state.isEnded && durationMs > 0L -> durationMs
                    durationMs > 0L -> positionMs.coerceAtMost(durationMs)
                    else -> positionMs
                }
                reports += ListenProgressReport(trackId, reportPosition, durationMs, completed = true)
                lastReportedPositionMs = reportPosition
                lastReportedCompleted = true
            }
            wasActive = active
            return reports
        }
        lastKnownCompleted = false

        // Backward seek: keep the server aligned with the new position (0 resets progress).
        if (lastReportedPositionMs - positionMs >= seekBackMs ||
            (positionMs < minPositionMs && lastReportedPositionMs >= minPositionMs)
        ) {
            reports += ListenProgressReport(trackId, positionMs, durationMs, completed = false)
            lastReportedPositionMs = positionMs
            wasActive = active
            return reports
        }

        if (wasActive && !active && positionMs >= minPositionMs && positionMs - lastReportedPositionMs >= pauseFlushMs) {
            // Pause / stop: capture the final position of this listening segment.
            reports += ListenProgressReport(trackId, positionMs, durationMs, completed = false)
            lastReportedPositionMs = positionMs
        } else if (positionMs >= minPositionMs && positionMs - lastReportedPositionMs >= heartbeatMs) {
            reports += ListenProgressReport(trackId, positionMs, durationMs, completed = false)
            lastReportedPositionMs = positionMs
        }
        wasActive = active
        return reports
    }

    /** Forget everything tracked (used when playback is torn down). */
    fun reset() {
        trackedTrackId = null
        trackedDurationMs = 0L
        lastKnownPositionMs = 0L
        lastKnownCompleted = false
        lastReportedPositionMs = 0L
        lastReportedCompleted = false
        wasActive = false
    }

    private fun flushTracked(reports: MutableList<ListenProgressReport>) {
        val trackId = trackedTrackId ?: return
        val position = lastKnownPositionMs
        val duration = trackedDurationMs
        val completed = lastKnownCompleted ||
            (duration > 0L && position >= duration - completionSlackMs)
        if (completed) {
            if (lastReportedCompleted) return
            val reportPosition = if (duration > 0L) duration else position
            if (reportPosition > 0L) {
                reports += ListenProgressReport(trackId, reportPosition, duration, completed = true)
            }
            return
        }
        if (position < minPositionMs) return
        if (position <= lastReportedPositionMs && lastReportedPositionMs - position < seekBackMs) return
        reports += ListenProgressReport(trackId, position, duration, completed = false)
    }

    companion object {
        /** Ignore accidental taps shorter than this before writing progress. */
        const val DEFAULT_MIN_POSITION_MS: Long = 3_000L

        /** Report every 10 s of audio progress while playing. */
        const val DEFAULT_HEARTBEAT_MS: Long = 10_000L

        /** Flush on pause once the segment advanced at least 2 s. */
        const val DEFAULT_PAUSE_FLUSH_MS: Long = 2_000L

        /** A backward jump of 5 s or more is treated as a seek and reported immediately. */
        const val DEFAULT_SEEK_BACK_MS: Long = 5_000L

        /** Treat positions within 1.5 s of the end as finished (engine state may lag). */
        const val DEFAULT_COMPLETION_SLACK_MS: Long = 1_500L
    }
}

/** Human-readable repeat mode label shared by the Now Playing control and tests. */
fun listenRepeatLabel(repeat: String?): String = when (ListenRepeat.normalize(repeat)) {
    ListenRepeat.ALL -> "All"
    ListenRepeat.ONE -> "One"
    else -> "Off"
}
