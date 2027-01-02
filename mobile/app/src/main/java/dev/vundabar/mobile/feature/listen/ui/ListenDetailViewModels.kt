package dev.vundabar.mobile.feature.listen.ui

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.downloads.DownloadCoordinator
import dev.vundabar.mobile.core.downloads.DownloadQueuePolicy
import dev.vundabar.mobile.core.downloads.DownloadStatus
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.ListenAlbumDetailDto
import dev.vundabar.mobile.core.network.dto.ListenArtistDetailDto
import dev.vundabar.mobile.core.network.dto.ListenLikeRequest
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.core.network.dto.ListenTrackDetailDto
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

// ---------------------------------------------------------------------------
// Album detail
// ---------------------------------------------------------------------------

data class ListenAlbumUiState(
    val loading: Boolean = true,
    val detail: ListenAlbumDetailDto? = null,
    val error: String? = null,
    val actionError: String? = null,
    val notice: String? = null,
    val downloadedTracks: Int = 0,
)

/** Album detail: album card + ordered tracks + palette, with like & download actions. */
@HiltViewModel
class ListenAlbumViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
    private val downloadCoordinator: DownloadCoordinator,
) : ViewModel() {
    private val albumId: Long = savedStateHandle.get<Long>("albumId") ?: 0L
    private val _state = MutableStateFlow(ListenAlbumUiState())
    val state: StateFlow<ListenAlbumUiState> = _state.asStateFlow()
    private var loadJob: Job? = null

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { trackId, liked -> api.listenLike(trackId, ListenLikeRequest(liked)) },
        onChanged = { trackId, liked ->
            _state.update { current ->
                val detail = current.detail ?: return@update current
                current.copy(
                    detail = detail.copy(tracks = detail.tracks.withTrackLiked(trackId, liked)),
                    actionError = null,
                )
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        load()
        viewModelScope.launch {
            downloadCoordinator.tasks.collect { tasks ->
                val detail = _state.value.detail ?: return@collect
                val trackIds = detail.tracks.map { it.id }.toSet()
                val done = tasks.count {
                    it.scope == dev.vundabar.mobile.core.downloads.DownloadScope.Listen &&
                        it.itemId in trackIds &&
                        it.status == DownloadStatus.Completed
                }
                _state.update { it.copy(downloadedTracks = done) }
            }
        }
    }

    fun downloadAlbum() {
        val detail = _state.value.detail ?: return
        val playable = detail.tracks.filter { it.audioFileId != null || it.playable }
        if (playable.isEmpty()) {
            _state.update { it.copy(actionError = "No downloadable audio files in this album.") }
            return
        }
        downloadCoordinator.enqueueListenAlbum(detail.album.title, playable)
        _state.update {
            it.copy(
                actionError = null,
                notice = "Queued ${playable.size} track${if (playable.size == 1) "" else "s"} in Download Manager.",
            )
        }
    }

    fun load() {
        loadJob?.cancel()
        _state.update { it.copy(loading = true, error = null, actionError = null) }
        loadJob = viewModelScope.launch {
            try {
                val detail = api.listenAlbum(albumId)
                _state.update { it.copy(loading = false, detail = detail, error = null) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update { it.copy(loading = false, error = e.userMessage()) }
            }
        }
    }

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)

    fun toggleAlbumLike() {
        val currentDetail = _state.value.detail ?: return
        val next = !currentDetail.liked
        _state.update {
            it.copy(
                detail = currentDetail.copy(liked = next),
                actionError = null,
            )
        }
        viewModelScope.launch {
            try {
                api.listenAlbumLike(albumId, ListenLikeRequest(next))
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update { st ->
                    val d = st.detail ?: return@update st.copy(actionError = e.userMessage())
                    st.copy(detail = d.copy(liked = !next), actionError = e.userMessage())
                }
            }
        }
    }

}

// ---------------------------------------------------------------------------
// Artist detail
// ---------------------------------------------------------------------------

data class ListenArtistUiState(
    val loading: Boolean = true,
    val detail: ListenArtistDetailDto? = null,
    val error: String? = null,
    val actionError: String? = null,
)

/** Artist detail: circular hero, albums shelf and artist tracks, with like toggles. */
@HiltViewModel
class ListenArtistViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    private val artistId: Long = savedStateHandle.get<Long>("artistId") ?: 0L
    private val _state = MutableStateFlow(ListenArtistUiState())
    val state: StateFlow<ListenArtistUiState> = _state.asStateFlow()
    private var loadJob: Job? = null

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { trackId, liked -> api.listenLike(trackId, ListenLikeRequest(liked)) },
        onChanged = { trackId, liked ->
            _state.update { current ->
                val detail = current.detail ?: return@update current
                current.copy(
                    detail = detail.copy(tracks = detail.tracks.withTrackLiked(trackId, liked)),
                    actionError = null,
                )
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        load()
    }

    fun load() {
        loadJob?.cancel()
        _state.update { it.copy(loading = true, error = null, actionError = null) }
        loadJob = viewModelScope.launch {
            try {
                val detail = api.listenArtist(artistId)
                _state.update { it.copy(loading = false, detail = detail, error = null) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update { it.copy(loading = false, error = e.userMessage()) }
            }
        }
    }

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)

}

// ---------------------------------------------------------------------------
// Track detail (search deep link `listen/track/{trackId}`)
// ---------------------------------------------------------------------------

data class ListenLyricsUiState(
    val loaded: Boolean = false,
    val loading: Boolean = false,
    val instrumental: Boolean = false,
    val text: String? = null,
    val sourceLabel: String? = null,
    val error: String? = null,
)

data class ListenTrackUiState(
    val loading: Boolean = true,
    val detail: ListenTrackDetailDto? = null,
    val error: String? = null,
    val actionError: String? = null,
    val notice: String? = null,
    val downloaded: Boolean = false,
    val lyrics: ListenLyricsUiState = ListenLyricsUiState(),
)

/** Track detail: cover, metadata, genres, audio facts, like & download actions. */
@HiltViewModel
class ListenTrackViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
    private val downloadCoordinator: DownloadCoordinator,
) : ViewModel() {
    private val trackId: Long = savedStateHandle.get<Long>("trackId") ?: 0L
    private val _state = MutableStateFlow(ListenTrackUiState())
    val state: StateFlow<ListenTrackUiState> = _state.asStateFlow()
    private var loadJob: Job? = null

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { id, liked -> api.listenLike(id, ListenLikeRequest(liked)) },
        onChanged = { id, liked ->
            _state.update { current ->
                val detail = current.detail ?: return@update current
                current.copy(
                    detail = detail.copy(track = detail.track.copy(liked = liked)),
                    actionError = null,
                )
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        load()
        viewModelScope.launch {
            val targetId = DownloadQueuePolicy.taskIdForListen(trackId)
            downloadCoordinator.tasks.collect { tasks ->
                val done = tasks.any { it.id == targetId && it.status == DownloadStatus.Completed }
                _state.update { it.copy(downloaded = done) }
            }
        }
    }

    fun load() {
        loadJob?.cancel()
        _state.update { it.copy(loading = true, error = null, actionError = null) }
        loadJob = viewModelScope.launch {
            try {
                val detail = api.listenTrack(trackId)
                _state.update { it.copy(loading = false, detail = detail, error = null) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update { it.copy(loading = false, error = e.userMessage()) }
            }
        }
    }

    fun toggleLike() {
        val track = _state.value.detail?.track ?: return
        likes.toggle(track.id, track.liked)
    }

    fun downloadTrack() {
        val detail = _state.value.detail ?: return
        val track = detail.track
        if (track.audioFileId == null && !track.playable) {
            _state.update { it.copy(actionError = "No downloadable audio file for this track.") }
            return
        }
        downloadCoordinator.enqueueListenTrack(track, albumTitle = track.albumTitle)
        _state.update {
            it.copy(
                actionError = null,
                notice = "Queued “${track.title}” in Download Manager.",
            )
        }
    }

    fun loadLyrics() {
        val current = _state.value.lyrics
        if (current.loading) return
        _state.update { it.copy(lyrics = ListenLyricsUiState(loading = true)) }
        viewModelScope.launch {
            try {
                val res = api.listenTrackLyrics(trackId)
                val body = res.displayText
                _state.update {
                    it.copy(
                        lyrics = ListenLyricsUiState(
                            loaded = true,
                            loading = false,
                            instrumental = res.instrumental,
                            text = body,
                            sourceLabel = res.sourceLabel,
                            error = if (body == null && !res.instrumental) "No lyrics found." else null,
                        ),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                _state.update {
                    it.copy(
                        lyrics = ListenLyricsUiState(
                            loaded = true,
                            loading = false,
                            error = e.userMessage(),
                        ),
                    )
                }
            }
        }
    }

}
