package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.dto.SseEvent
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request

/** Connection lifecycle of the SSE event stream. */
enum class EventStreamState {
    /** Idle or explicitly stopped. */
    Idle,

    /** Attempting initial connection or backing off before retry. */
    Connecting,

    /** Actively connected to `/api/v1/events`. */
    Connected,

    /** Server responded 404 (e.g. an external server without `/api/v1/events`). */
    Unsupported,

    /** Server rejected SSE with 401 or 403 until credentials change or restart. */
    AuthFailed,
    ;

    val isTerminal: Boolean
        get() = this == Unsupported || this == AuthFailed
}

/**
 * Long-lived SSE connection to `GET /api/v1/events` with exponential reconnect
 * (1s → 30s, jitter-free deterministic backoff) and a cancellable underlying
 * call so sign-out/server-switch tears the stream down immediately.
 *
 * HTTP 404 (`Unsupported`) and 401/403 (`AuthFailed`) are terminal until the
 * server URL/credentials change or [restart] is called explicitly.
 *
 * Emits [events] to any number of collectors (scan HUD, translation jobs,
 * library refresh) and exposes [connected] for the silent offline chip.
 */
@Singleton
class EventStreamClient @Inject constructor(
    private val credentials: ServerCredentialsStore,
    private val baseClient: OkHttpClient,
) {
    private val _events = MutableSharedFlow<SseEvent>(extraBufferCapacity = 128)
    val events: SharedFlow<SseEvent> = _events.asSharedFlow()

    private val _connected = MutableStateFlow(false)
    val connected: StateFlow<Boolean> = _connected.asStateFlow()

    private val _state = MutableStateFlow(EventStreamState.Idle)
    val state: StateFlow<EventStreamState> = _state.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lifecycleLock = Any()
    private var loopJob: Job? = null
    private val started = AtomicBoolean(false)

    @Volatile
    private var activeCall: okhttp3.Call? = null

    @Volatile
    private var reconnectRequested: Boolean = false

    private val streamClient: OkHttpClient by lazy {
        baseClient.newBuilder()
            .readTimeout(25, TimeUnit.SECONDS)
            .build()
    }

    fun start() {
        synchronized(lifecycleLock) {
            if (!started.compareAndSet(false, true)) return
            loopJob = scope.launch { runLoop() }
        }
    }

    fun stop() {
        synchronized(lifecycleLock) {
            started.set(false)
            reconnectRequested = false
            val call = activeCall
            activeCall = null
            val job = loopJob
            loopJob = null
            call?.cancel()
            job?.cancel()
            _connected.value = false
            _state.value = EventStreamState.Idle
        }
    }

    /** Force an immediate reconnect (used after the health probe succeeds). */
    fun reconnect() {
        if (_state.value.isTerminal) return
        reconnectRequested = true
        activeCall?.cancel()
    }

    /** Restart the loop after signing in / switching server. */
    fun restart() {
        synchronized(lifecycleLock) {
            stop()
            start()
        }
    }

    private suspend fun runLoop() {
        var backoffMs = 1_000L
        while (scope.isActive) {
            val credentialsSnapshot = credentials.current()
            if (credentialsSnapshot == null || !credentialsSnapshot.isConfigured || !credentialsSnapshot.hasCredential) {
                _connected.value = false
                _state.value = EventStreamState.Idle
                delay(1_000)
                continue
            }
            try {
                _state.value = EventStreamState.Connecting
                connectOnce(credentialsSnapshot)
                // Clean EOF: reconnect quickly.
                _connected.value = false
                _state.value = EventStreamState.Connecting
                if (reconnectRequested) {
                    reconnectRequested = false
                    backoffMs = 1_000
                }
                delay(backoffMs)
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _connected.value = false
                val terminalState = terminalStateForStatus(e.status)
                if (terminalState != null) {
                    reconnectRequested = false
                    _state.value = terminalState
                    credentials.state.first { next -> !sameStreamTarget(credentialsSnapshot, next) }
                    backoffMs = 1_000L
                    continue
                }
                _state.value = EventStreamState.Connecting
                if (reconnectRequested) {
                    reconnectRequested = false
                    backoffMs = 1_000
                    continue
                }
                delay(backoffMs)
                backoffMs = (backoffMs * 2).coerceAtMost(30_000L)
            } catch (e: Exception) {
                _connected.value = false
                _state.value = EventStreamState.Connecting
                if (reconnectRequested) {
                    reconnectRequested = false
                    backoffMs = 1_000
                    continue
                }
                delay(backoffMs)
                backoffMs = (backoffMs * 2).coerceAtMost(30_000L)
            }
        }
    }

    private fun connectOnce(creds: ServerCredentials) {
        val url = ServerOrigin.resolve(creds.activeBaseUrl, "/api/v1/events")
        val request = AuthHeaders.apply(
            Request.Builder().url(url),
            creds,
            "GET",
            accept = "text/event-stream",
        ).build()
        val call = streamClient.newCall(request)
        activeCall = call
        try {
            call.execute().use { response ->
                if (!response.isSuccessful) {
                    terminalStateForStatus(response.code)?.let { _state.value = it }
                    _connected.value = false
                    throw ApiException(
                        code = "sse_http_${response.code}",
                        message = "event stream rejected (${response.code})",
                        status = response.code,
                    )
                }
                _state.value = EventStreamState.Connected
                _connected.value = true
                reconnectRequested = false
                val parser = SseFrameParser()
                val source = response.body?.source() ?: return
                while (scope.isActive) {
                    val line = source.readUtf8Line() ?: break
                    val payload = parser.feedLine(line) ?: continue
                    if (payload.isBlank()) continue
                    val event = SseFrameParser.decode(payload) ?: continue
                    _events.tryEmit(event)
                    if (event is SseEvent.Hello || event is SseEvent.Heartbeat) {
                        _connected.value = true
                    }
                }
            }
        } finally {
            if (activeCall === call) activeCall = null
            _connected.value = false
        }
    }

    private fun terminalStateForStatus(status: Int): EventStreamState? = when (status) {
        404 -> EventStreamState.Unsupported
        401, 403 -> EventStreamState.AuthFailed
        else -> null
    }

    private fun sameStreamTarget(a: ServerCredentials?, b: ServerCredentials?): Boolean {
        if (a == null || b == null) return false
        return a.activeBaseUrl == b.activeBaseUrl &&
            a.authMode == b.authMode &&
            a.sessionToken == b.sessionToken &&
            a.apiKey == b.apiKey
    }
}
