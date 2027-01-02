package dev.vundabar.mobile.feature.listen.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.downloads.DownloadCoordinator
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.ListenLyricsDto
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackController
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackState
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

/**
 * Cheap playback summary for list screens. It only changes when the current
 * track or the play/pause state changes (never on the 250 ms position poll),
 * so track lists do not recompose continuously during playback.
 */
data class ListenNowPlayingSummary(
    val trackId: Long? = null,
    val isPlaying: Boolean = false,
) {
    fun isCurrent(trackId: Long): Boolean = trackId > 0L && this.trackId == trackId
}

/**
 * UI-facing facade over the app-singleton [ListenPlaybackController] plus the
 * [ListenProgressReporter] lifecycle.
 *
 * `MainShell` creates one Activity-scoped instance (shared by the mini player
 * and every Listen route) and passes it to the screens, so all entry points
 * drive the same controller and progress reporter. The reporter is started
 * here, once the signed-in shell mounts.
 */
@HiltViewModel
class ListenPlayerViewModel @Inject constructor(
    private val controller: ListenPlaybackController,
    private val reporter: ListenProgressReporter,
    private val downloadCoordinator: DownloadCoordinator,
    private val api: VundabarApi,
) : ViewModel() {
    val state: StateFlow<ListenPlaybackState> = controller.state

    val nowPlaying: StateFlow<ListenNowPlayingSummary> = controller.state
        .map { current ->
            ListenNowPlayingSummary(
                trackId = current.current?.id?.takeIf { it > 0L },
                isPlaying = current.isPlaying && !current.isBuffering,
            )
        }
        .distinctUntilChanged()
        .stateIn(viewModelScope, SharingStarted.Eagerly, ListenNowPlayingSummary())

    private val _pendingPlay = MutableStateFlow(false)

    /** `true` while a play request is still being applied by the controller (avoids a "nothing playing" flash). */
    val pendingPlay: StateFlow<Boolean> = _pendingPlay.asStateFlow()

    init {
        reporter.start()
        viewModelScope.launch {
            controller.state.collect { current ->
                // Clear the starting overlay once the queue is visible or the
                // controller surfaced an error (failed command leaves the queue empty).
                if (current.queue.isNotEmpty() || current.error != null) _pendingPlay.value = false
            }
        }
    }

    private val _lyricsCache = MutableStateFlow<Map<Long, ListenLyricsUiState>>(emptyMap())
    val lyricsCache: StateFlow<Map<Long, ListenLyricsUiState>> = _lyricsCache.asStateFlow()

    /** Fetch and cache lyrics for [trackId] (local `.lrc` first, LRCLIB fallback). */
    fun loadLyricsFor(trackId: Long) {
        if (trackId <= 0L) return
        val existing = _lyricsCache.value[trackId]
        if (existing != null && (existing.loaded || existing.loading)) return
        _lyricsCache.value = _lyricsCache.value + (trackId to ListenLyricsUiState(loading = true))
        viewModelScope.launch {
            val next = try {
                val dto: ListenLyricsDto = api.listenTrackLyrics(trackId)
                val body = dto.displayText
                ListenLyricsUiState(
                    loaded = true,
                    loading = false,
                    instrumental = dto.instrumental,
                    text = body,
                    sourceLabel = dto.sourceLabel,
                    error = if (body == null && !dto.instrumental) "No lyrics available." else null,
                )
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                ListenLyricsUiState(
                    loaded = true,
                    loading = false,
                    error = e.message ?: "No lyrics available.",
                )
            }
            _lyricsCache.value = _lyricsCache.value + (trackId to next)
        }
    }

    /** Replace the queue and start playing, preferring offline downloaded files when present. */
    fun play(request: ListenPlayRequest) {
        if (controller.state.value.queue.isEmpty()) _pendingPlay.value = true
        val resolved = request.tracks.map { track ->
            val localUri = downloadCoordinator.localAudioUri(track.id)
            if (localUri != null) track.copy(url = localUri, isLocalFile = true) else track
        }
        controller.playQueue(resolved, request.startIndex, request.contextLabel)
    }

    fun togglePlayPause() = controller.togglePlayPause()

    fun previous() = controller.previous()

    fun next() = controller.next()

    fun seekTo(positionMs: Long) = controller.seekTo(positionMs)

    fun playIndex(index: Int) = controller.playIndex(index)

    fun setShuffle(enabled: Boolean) = controller.setShuffle(enabled)

    fun cycleRepeat() = controller.cycleRepeat()

    fun removeAt(index: Int) = controller.removeAt(index)

    fun move(from: Int, to: Int) = controller.move(from, to)

    fun clear() = controller.clear()
}
