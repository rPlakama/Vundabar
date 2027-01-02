package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.dto.ListenProgressUpdateRequest
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackController
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Sink for throttled progress write-backs; injected so the reporter stays pure-JVM testable. */
fun interface ListenProgressSink {
    suspend fun submit(trackId: Long, body: ListenProgressUpdateRequest)
}

/**
 * App-singleton bridge that observes [ListenPlaybackController.state] and
 * writes throttled progress to `POST /api/v1/listen/tracks/{id}/progress`.
 *
 * Reporting is independent of which Listen screen is visible, so playback
 * started from Home / Album / Artist / Likes / History keeps recording progress
 * after the user navigates away or closes Now Playing to the mini player.
 * Writes are best-effort: a failed request is swallowed and the next heartbeat,
 * pause, track change or completion retries — a network blip never stalls the
 * collector or crashes playback.
 */
@Singleton
class ListenProgressReporter @Inject constructor(
    private val controller: ListenPlaybackController,
    private val sink: ListenProgressSink,
    private val scope: CoroutineScope,
) {
    private val throttle = ListenProgressThrottle()
    private var job: Job? = null

    /** Begin observing playback state; idempotent so every UI entry point can call it. */
    fun start() {
        if (job?.isActive == true) return
        job = scope.launch {
            controller.state.collect { state ->
                for (report in throttle.onState(state)) {
                    val body = ListenProgressUpdateRequest(
                        positionMs = report.positionMs,
                        durationMs = report.durationMs.takeIf { it > 0L },
                        completed = report.completed,
                    )
                    try {
                        sink.submit(report.trackId, body)
                    } catch (e: CancellationException) {
                        throw e
                    } catch (_: Throwable) {
                        // Best-effort write-back: the next report retries naturally.
                    }
                }
            }
        }
    }
}
