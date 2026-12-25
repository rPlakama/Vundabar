package dev.vundabar.mobile.feature.watch.player

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.PlaybackInfoRequest
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.sync.ProgressSyncManager
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class PlayerUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val detail: WatchItemDetail? = null,
    val playback: PlaybackInfo? = null,
    val selectedAudioIndex: Int? = null,
    val selectedSubtitle: SubtitleTrackDto? = null,
    /** Initial/resume position for the current playback plan. */
    val startPositionMs: Long = 0L,
    val authHeaders: Map<String, String> = emptyMap(),
    val baseUrl: String = "",
    val tierLabel: String = "",
    val message: String? = null,
    val ended: Boolean = false,
)

/**
 * Playback planner client: negotiates `POST /watch/items/{id}/playback-info`
 * (Direct Play vs HLS remux/transcode), manages audio-track renegotiation and
 * subtitle selection, and reports throttled progress through
 * [ProgressSyncManager] so offline watch progress queues and reconciles.
 */
@HiltViewModel
class PlayerViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
    private val credentials: ServerCredentialsStore,
    private val sync: ProgressSyncManager,
) : ViewModel() {
    val itemId: Long = savedStateHandle.get<Long>("itemId") ?: 0L

    private val _state = MutableStateFlow(PlayerUiState())
    val state: StateFlow<PlayerUiState> = _state.asStateFlow()

    private var lastReportedPositionMs: Long = -1L
    private var lastReportedAtMs: Long = 0L

    init {
        load()
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            val creds = credentials.current()
            try {
                val detail = runCatching { api.watchItem(itemId) }.getOrNull()
                val progress = detail?.item?.progress
                val resumeAt = if (progress != null && !progress.watched && progress.positionMs > 5_000L && (detail.item.progressPct < 95.0)) {
                    progress.positionMs
                } else {
                    0L
                }
                val plan = api.playbackInfo(
                    itemId,
                    PlaybackInfoRequest(startPositionMs = resumeAt.takeIf { it > 0L }),
                )
                _state.value = PlayerUiState(
                    loading = false,
                    error = null,
                    detail = detail,
                    playback = plan,
                    selectedAudioIndex = plan.selectedAudioIndex,
                    selectedSubtitle = PlayerMediaFactory.defaultSubtitle(plan),
                    startPositionMs = resumeAt,
                    authHeaders = PlayerMediaFactory.authHeaders(creds),
                    baseUrl = creds?.baseUrl.orEmpty(),
                    tierLabel = plan.tier.label,
                )
            } catch (e: ApiException) {
                _state.value = _state.value.copy(
                    loading = false,
                    error = e.userMessage(),
                    authHeaders = PlayerMediaFactory.authHeaders(creds),
                    baseUrl = creds?.baseUrl.orEmpty(),
                )
            }
        }
    }

    /** Renegotiate playback with a different audio stream while preserving position. */
    fun chooseAudio(streamIndex: Int?, atPositionMs: Long) {
        val current = _state.value
        if (current.playback == null || current.selectedAudioIndex == streamIndex) return
        viewModelScope.launch {
            _state.value = current.copy(message = null)
            try {
                val plan = api.playbackInfo(
                    itemId,
                    PlaybackInfoRequest(
                        audioStreamIndex = streamIndex,
                        subtitleStreamIndex = current.selectedSubtitle?.index,
                        startPositionMs = atPositionMs,
                    ),
                )
                _state.value = _state.value.copy(
                    playback = plan,
                    selectedAudioIndex = plan.selectedAudioIndex,
                    selectedSubtitle = current.selectedSubtitle?.let { sel -> plan.subtitleTracks.firstOrNull { it.index == sel.index } } ?: PlayerMediaFactory.defaultSubtitle(plan),
                    startPositionMs = atPositionMs,
                    ended = false,
                )
            } catch (e: ApiException) {
                _state.value = _state.value.copy(message = e.userMessage())
            }
        }
    }

    /** Pick a side-loaded WebVTT subtitle track, or null for off. */
    fun chooseSubtitle(subtitle: SubtitleTrackDto?) {
        _state.value = _state.value.copy(selectedSubtitle = subtitle)
    }

    /** Throttled progress report (called every ~5s while playing and on pause/exit). */
    fun reportProgress(positionMs: Long, durationMs: Long, force: Boolean = false) {
        if (positionMs < 0L || durationMs <= 0L) return
        val now = System.currentTimeMillis()
        val moved = kotlin.math.abs(positionMs - lastReportedPositionMs)
        if (!force && moved < 3_000L && now - lastReportedAtMs < 15_000L) return
        lastReportedPositionMs = positionMs
        lastReportedAtMs = now
        viewModelScope.launch {
            runCatching { sync.reportWatchProgress(itemId, positionMs, durationMs, watched = null) }
        }
    }

    /** Playback reached the end: mark watched and offer the next episode. */
    fun reportEnded(positionMs: Long, durationMs: Long) {
        if (_state.value.ended) return
        _state.value = _state.value.copy(ended = true)
        lastReportedPositionMs = durationMs
        lastReportedAtMs = System.currentTimeMillis()
        viewModelScope.launch {
            runCatching { sync.reportWatchProgress(itemId, durationMs, durationMs, watched = true) }
        }
    }

    fun clearMessage() {
        _state.value = _state.value.copy(message = null)
    }

    fun dismissEnded() {
        _state.value = _state.value.copy(ended = false)
    }

    /** Best-effort HLS session cleanup when leaving the player. */
    fun stopSession() {
        val sessionId = _state.value.playback?.sessionId
            ?: _state.value.playback?.hls?.sessionId
        if (sessionId != null) {
            viewModelScope.launch { runCatching { api.stopPlaybackSession(sessionId) } }
        }
    }

    override fun onCleared() {
        stopSession()
        super.onCleared()
    }
}
