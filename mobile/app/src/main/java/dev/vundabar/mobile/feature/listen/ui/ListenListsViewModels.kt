package dev.vundabar.mobile.feature.listen.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.ListenHistoryItemDto
import dev.vundabar.mobile.core.network.dto.ListenLikeRequest
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

// ---------------------------------------------------------------------------
// Liked music
// ---------------------------------------------------------------------------

data class ListenLikesUiState(
    val page: PagedUiState<ListenTrackCard> = PagedUiState(),
    val actionError: String? = null,
)

/** Liked tracks (newest like first), keyset-paginated; unliking removes the row. */
@HiltViewModel
class ListenLikesViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(ListenLikesUiState())
    val state: StateFlow<ListenLikesUiState> = _state.asStateFlow()
    private var loadJob: Job? = null
    private var loadSeq = 0L

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { trackId, liked -> api.listenLike(trackId, ListenLikeRequest(liked)) },
        onChanged = { trackId, liked ->
            _state.update { current ->
                val items = if (liked) {
                    current.page.items.withTrackLiked(trackId, true)
                } else {
                    current.page.items.filterNot { it.id == trackId }
                }
                current.copy(page = current.page.copy(items = items), actionError = null)
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        load(reset = true)
    }

    fun load(reset: Boolean = true) {
        val current = _state.value.page
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        loadJob?.cancel()
        val seq = ++loadSeq
        val cursor = if (reset) null else current.nextCursor
        _state.update { it.copy(page = it.page.startListenPage(reset), actionError = null) }
        loadJob = viewModelScope.launch {
            try {
                val response = api.listenLikes(listenListQuery(cursor = cursor))
                if (seq != loadSeq) return@launch
                _state.update { it.copy(page = it.page.applyListenPage(response.items, response.page.nextCursor)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != loadSeq) return@launch
                _state.update { it.copy(page = it.page.failListenPage(e.userMessage())) }
            }
        }
    }

    fun loadMore() = load(reset = false)

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)

}

// ---------------------------------------------------------------------------
// Play history
// ---------------------------------------------------------------------------

data class ListenHistoryUiState(
    val page: PagedUiState<ListenHistoryItemDto> = PagedUiState(),
    val actionError: String? = null,
)

/** Play history (newest play first), keyset-paginated; each row replays its track. */
@HiltViewModel
class ListenHistoryViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(ListenHistoryUiState())
    val state: StateFlow<ListenHistoryUiState> = _state.asStateFlow()
    private var loadJob: Job? = null
    private var loadSeq = 0L

    private val likes = ListenLikeController(
        scope = viewModelScope,
        submit = { trackId, liked -> api.listenLike(trackId, ListenLikeRequest(liked)) },
        onChanged = { trackId, liked ->
            _state.update { current ->
                current.copy(
                    page = current.page.copy(items = current.page.items.withHistoryLiked(trackId, liked)),
                    actionError = null,
                )
            }
        },
        onError = { message -> _state.update { it.copy(actionError = message) } },
    )

    init {
        load(reset = true)
    }

    fun load(reset: Boolean = true) {
        val current = _state.value.page
        if (!reset && (current.loading || current.loadingMore || current.nextCursor == null)) return
        loadJob?.cancel()
        val seq = ++loadSeq
        val cursor = if (reset) null else current.nextCursor
        _state.update { it.copy(page = it.page.startListenPage(reset), actionError = null) }
        loadJob = viewModelScope.launch {
            try {
                val response = api.listenHistory(listenListQuery(cursor = cursor))
                if (seq != loadSeq) return@launch
                _state.update { it.copy(page = it.page.applyListenPage(response.items, response.page.nextCursor)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                if (seq != loadSeq) return@launch
                _state.update { it.copy(page = it.page.failListenPage(e.userMessage())) }
            }
        }
    }

    fun loadMore() = load(reset = false)

    fun toggleLike(track: ListenTrackCard) = likes.toggle(track.id, track.liked)

}
