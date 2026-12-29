package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.dto.JobStatus
import dev.vundabar.mobile.core.network.dto.ScanPhase
import dev.vundabar.mobile.core.network.dto.SseEvent
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * Silent offline-mode parity with the Web Shell (W5-W1/W5-W2):
 *
 * - SSE stream state drives the calm offline chip (no toast spam).
 * - While the stream is down, a 5s `GET /api/v1/health` probe runs in the
 *   background; once healthy the client marks itself online and reconnects SSE
 *   immediately, replaying queued progress through `ProgressSyncManager`
 *   (started by the shell on the offline → online edge).
 */
@Singleton
class ConnectivityMonitor @Inject constructor(
    private val api: VundabarApi,
    private val stream: EventStreamClient,
    private val credentials: ServerCredentialsStore,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _online = MutableStateFlow(true)
    val online: StateFlow<Boolean> = _online.asStateFlow()

    private val _scanEvents = MutableStateFlow<ActiveScan?>(null)
    val activeScan: StateFlow<ActiveScan?> = _scanEvents.asStateFlow()

    private val _lastHello = MutableStateFlow<SseEvent.Hello?>(null)
    val lastHello: StateFlow<SseEvent.Hello?> = _lastHello.asStateFlow()

    val events: SharedFlow<SseEvent> get() = stream.events

    private var started = false

    fun start() {
        if (started) return
        started = true
        stream.start()
        scope.launch {
            stream.connected.collect { connected ->
                if (connected) {
                    _online.value = true
                } else {
                    if (stream.state.value != EventStreamState.Unsupported) {
                        _online.value = false
                    }
                    _scanEvents.value = null
                }
            }
        }
        scope.launch {
            while (isActive) {
                delay(HEALTH_PROBE_INTERVAL_MS)
                if (!_online.value && credentials.current()?.isConfigured == true) {
                    val healthy = runCatching { api.health() }.isSuccess
                    if (healthy) {
                        _online.value = true
                        if (!stream.state.value.isTerminal) {
                            stream.reconnect()
                        }
                    }
                }
            }
        }
        scope.launch {
            stream.events.collect { event ->
                when (event) {
                    is SseEvent.Hello -> _lastHello.value = event
                    is SseEvent.ScanProgress -> {
                        _scanEvents.value = if (event.done || event.phase == ScanPhase.Completed || event.phase == ScanPhase.Failed || event.phase == ScanPhase.Cancelled) {
                            null
                        } else {
                            ActiveScan(
                                libraryId = event.libraryId,
                                libraryName = event.libraryName,
                                space = event.space,
                                phase = event.phase,
                                filesDone = event.filesDone,
                                filesTotal = event.filesTotal,
                            )
                        }
                    }
                    is SseEvent.JobProgress -> {
                        if (event.done || event.status == JobStatus.Completed || event.status == JobStatus.Failed || event.status == JobStatus.Cancelled) {
                            // Individual job toasts are handled by the owning screen; nothing to track globally.
                        }
                    }
                    else -> Unit
                }
            }
        }
    }

    fun stop() {
        started = false
        stream.stop()
        _scanEvents.value = null
    }

    /** Force an immediate health probe + SSE reconnect (e.g. after reconnect button). */
    fun probeNow() {
        scope.launch {
            val healthy = runCatching { api.health() }.isSuccess
            if (healthy) {
                _online.value = true
                if (!stream.state.value.isTerminal) {
                    stream.reconnect()
                }
            } else {
                _online.value = false
            }
        }
    }

    companion object {
        const val HEALTH_PROBE_INTERVAL_MS: Long = 5_000L
    }
}

/** Compact snapshot of an in-flight library scan for the shell's scan HUD. */
data class ActiveScan(
    val libraryId: Long,
    val libraryName: String,
    val space: dev.vundabar.mobile.core.network.dto.MediaSpace,
    val phase: ScanPhase,
    val filesDone: Long,
    val filesTotal: Long,
) {
    val fraction: Float
        get() = if (filesTotal <= 0) 0f else (filesDone.toFloat() / filesTotal.toFloat()).coerceIn(0f, 1f)
}
