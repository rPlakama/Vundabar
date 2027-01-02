package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.ApiException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * Small optimistic-free like coordinator shared by the Listen screens.
 *
 * Taps are serialized per track id: while a request is in flight, repeated
 * taps are ignored instead of racing. On success [onChanged] receives the
 * server-confirmed `liked` value; failures surface through [onError] without
 * mutating local state. The submit lambda is injected so this stays pure-JVM
 * testable without a Retrofit implementation.
 */
internal class ListenLikeController(
    private val scope: CoroutineScope,
    private val submit: suspend (trackId: Long, liked: Boolean) -> Unit,
    private val onChanged: (trackId: Long, liked: Boolean) -> Unit,
    private val onError: (String) -> Unit,
) {
    private val inFlight = mutableSetOf<Long>()

    fun toggle(trackId: Long, currentLiked: Boolean) {
        if (trackId <= 0L) return
        if (!inFlight.add(trackId)) return
        val next = !currentLiked
        scope.launch {
            val failure = try {
                submit(trackId, next)
                null
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                e.userMessage()
            } catch (e: Throwable) {
                e.message?.takeIf { it.isNotBlank() } ?: "Could not update like."
            } finally {
                inFlight.remove(trackId)
            }
            if (failure == null) onChanged(trackId, next) else onError(failure)
        }
    }
}
