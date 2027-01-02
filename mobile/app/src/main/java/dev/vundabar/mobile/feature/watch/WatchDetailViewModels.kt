package dev.vundabar.mobile.feature.watch

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.CollectionDetailDto
import dev.vundabar.mobile.core.network.dto.CollectionDto
import dev.vundabar.mobile.core.network.dto.CollectionItemsRequest
import dev.vundabar.mobile.core.network.dto.CreateCollectionRequest
import dev.vundabar.mobile.core.network.dto.FavoriteRequest
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.PlayedRequest
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.network.dto.WatchSeriesDetail
import dev.vundabar.mobile.core.rust.RustWatchDownloadRecord
import dev.vundabar.mobile.core.downloads.DownloadCoordinator
import dev.vundabar.mobile.core.downloads.DownloadQueuePolicy
import dev.vundabar.mobile.core.downloads.DownloadScope
import dev.vundabar.mobile.core.downloads.DownloadStatus
import dev.vundabar.mobile.core.sync.WatchDownloadManager
import dev.vundabar.mobile.core.sync.WatchDownloadQuality
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class WatchDetailUiState(
    val loading: Boolean = true,
    val detail: WatchItemDetail? = null,
    val error: String? = null,
    val favorite: Boolean = false,
    val played: Boolean = false,
    val busy: Boolean = false,
    val collections: List<CollectionDto> = emptyList(),
    val message: String? = null,
    val actionError: String? = null,
    val loadingCollections: Boolean = false,
    val download: RustWatchDownloadRecord? = null,
    val downloading: Boolean = false,
)

/** Film/episode detail: play/resume, offline download, favorite, mark played, collections. */
@HiltViewModel
class WatchDetailViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
    private val watchDownloads: WatchDownloadManager,
    private val downloadCoordinator: DownloadCoordinator,
) : ViewModel() {
    val itemId: Long = savedStateHandle.get<Long>("itemId") ?: 0L

    private val _state = MutableStateFlow(WatchDetailUiState())
    val state: StateFlow<WatchDetailUiState> = _state.asStateFlow()

    init {
        load()
        viewModelScope.launch {
            watchDownloads.refresh()
            watchDownloads.downloads.collect { list ->
                val rec = list.firstOrNull { it.itemId == itemId }
                update { it.copy(download = rec, downloading = rec?.status == "downloading") }
            }
        }
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            try {
                val detail = api.watchItem(itemId)
                _state.value = _state.value.copy(
                    loading = false,
                    detail = detail,
                    error = null,
                    favorite = detail.item.favorite,
                    played = detail.item.progress?.watched ?: false,
                )
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
    }

    fun clearMessage() = update { it.copy(message = null, actionError = null) }

    fun toggleFavorite() {
        val current = _state.value
        if (current.busy || current.detail == null) return
        val next = !current.favorite
        update { it.copy(favorite = next, busy = true, actionError = null) }
        viewModelScope.launch {
            try {
                api.watchFavorite(itemId, FavoriteRequest(next))
                update { it.copy(busy = false, message = if (next) "Added to favorites." else "Removed from favorites.") }
            } catch (e: ApiException) {
                update { it.copy(busy = false, favorite = !next, actionError = e.userMessage()) }
            }
        }
    }

    fun togglePlayed() {
        val current = _state.value
        if (current.busy || current.detail == null) return
        val next = !current.played
        update { it.copy(played = next, busy = true, actionError = null) }
        viewModelScope.launch {
            try {
                api.watchPlayed(itemId, PlayedRequest(next))
                update { it.copy(busy = false, message = if (next) "Marked as watched." else "Marked as unwatched.") }
            } catch (e: ApiException) {
                update { it.copy(busy = false, played = !next, actionError = e.userMessage()) }
            }
        }
    }

    fun loadCollections() {
        if (_state.value.loadingCollections) return
        update { it.copy(loadingCollections = true) }
        viewModelScope.launch {
            runCatching { api.collections(MediaSpace.Watch.wire) }
                .onSuccess { list -> update { it.copy(collections = list, loadingCollections = false) } }
                .onFailure { update { it.copy(loadingCollections = false) } }
        }
    }

    fun addToCollection(collectionId: Long) {
        viewModelScope.launch {
            try {
                api.addCollectionItem(collectionId, CollectionItemsRequest(MediaSpace.Watch, itemId))
                update { it.copy(message = "Added to collection.") }
            } catch (e: ApiException) {
                update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    fun createCollectionAndAdd(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) {
            update { it.copy(actionError = "Enter a collection name.") }
            return
        }
        viewModelScope.launch {
            try {
                val created = api.createCollection(CreateCollectionRequest(MediaSpace.Watch, trimmed))
                api.addCollectionItem(created.id, CollectionItemsRequest(MediaSpace.Watch, itemId))
                update {
                    it.copy(
                        collections = it.collections + created,
                        message = "Created “${created.name}” and added this item.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    fun downloadOffline(quality: WatchDownloadQuality) {
        val detail = _state.value.detail ?: return
        val media = detail.mediaFile ?: run {
            update { it.copy(actionError = "No downloadable media file for this item.") }
            return
        }
        downloadCoordinator.enqueueWatch(
            itemId = itemId,
            mediaFileId = media.id,
            title = detail.item.title,
            container = media.container,
            quality = quality,
        )
        update {
            it.copy(
                downloading = true,
                actionError = null,
                message = "Queued “${detail.item.title}” (${quality.label}) in Download Manager.",
            )
        }
    }

    fun deleteOfflineDownload() {
        downloadCoordinator.cancelAndDelete(DownloadQueuePolicy.taskIdForWatch(itemId))
        update { it.copy(download = null, downloading = false, message = "Removed offline download.") }
    }

    private fun update(transform: (WatchDetailUiState) -> WatchDetailUiState) {
        _state.value = transform(_state.value)
    }
}

data class WatchSeriesUiState(
    val loading: Boolean = true,
    val detail: WatchSeriesDetail? = null,
    val error: String? = null,
    val selectedSeason: Int = 0,
    val selectedIds: Set<Long> = emptySet(),
    val busy: Boolean = false,
    val collections: List<CollectionDto> = emptyList(),
    val message: String? = null,
    val actionError: String? = null,
)

/** Series detail: seasons, episodes, next up, similar, bulk watched actions & collections. */
@HiltViewModel
class WatchSeriesViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val seriesId: Long = savedStateHandle.get<Long>("seriesId") ?: 0L

    private val _state = MutableStateFlow(WatchSeriesUiState())
    val state: StateFlow<WatchSeriesUiState> = _state.asStateFlow()

    init {
        load()
    }

    fun load() {
        _state.value = _state.value.copy(loading = true, error = null)
        viewModelScope.launch {
            try {
                val detail = api.watchSeries(seriesId)
                val defaultSeason = detail.nextUp?.seasonNumber?.let { nextNum ->
                    detail.seasons.indexOfFirst { it.season.seasonNumber == nextNum }.takeIf { it >= 0 }
                } ?: 0
                _state.value = _state.value.copy(
                    loading = false,
                    detail = detail,
                    error = null,
                    selectedSeason = defaultSeason.coerceIn(0, (detail.seasons.size - 1).coerceAtLeast(0)),
                    selectedIds = emptySet(),
                )
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
    }

    fun selectSeason(index: Int) = update {
        val maxIdx = ((it.detail?.seasons?.size ?: 1) - 1).coerceAtLeast(0)
        it.copy(selectedSeason = index.coerceIn(0, maxIdx), selectedIds = emptySet())
    }

    fun clearMessage() = update { it.copy(message = null, actionError = null) }

    private fun currentSeasonEpisodes(): List<WatchItemCard> {
        val seasons = _state.value.detail?.seasons.orEmpty()
        if (seasons.isEmpty()) return emptyList()
        val idx = _state.value.selectedSeason.coerceIn(0, seasons.lastIndex)
        return seasons[idx].episodes
    }

    private fun allSeriesEpisodes(): List<WatchItemCard> =
        _state.value.detail?.seasons.orEmpty().flatMap { it.episodes }

    fun toggleSelect(episodeId: Long) {
        update { s ->
            val next = if (episodeId in s.selectedIds) s.selectedIds - episodeId else s.selectedIds + episodeId
            s.copy(selectedIds = next)
        }
    }

    fun toggleSelectAll() {
        val episodes = currentSeasonEpisodes()
        if (episodes.isEmpty()) return
        val seasonIds = episodes.map { it.id }.toSet()
        update { s ->
            s.copy(selectedIds = if (s.selectedIds.containsAll(seasonIds)) emptySet() else seasonIds)
        }
    }

    fun markSelected(watched: Boolean) {
        val chosen = currentSeasonEpisodes().filter { it.id in _state.value.selectedIds }
        if (chosen.isNotEmpty()) markEpisodes(chosen, watched)
    }

    fun markEpisode(episode: WatchItemCard, watched: Boolean) = markEpisodes(listOf(episode), watched)

    fun markWatchedUpTo(target: WatchItemCard) {
        val all = allSeriesEpisodes()
        val idx = all.indexOfFirst { it.id == target.id }
        if (idx >= 0) markEpisodes(all.take(idx + 1), watched = true)
    }

    fun markSeason(watched: Boolean) {
        val episodes = currentSeasonEpisodes()
        if (episodes.isNotEmpty()) markEpisodes(episodes, watched)
    }

    fun markAllSeries(watched: Boolean) {
        val episodes = allSeriesEpisodes()
        if (episodes.isNotEmpty()) markEpisodes(episodes, watched)
    }

    private fun markEpisodes(episodes: List<WatchItemCard>, watched: Boolean) {
        if (episodes.isEmpty() || _state.value.busy) return
        update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            var ok = 0
            var fail = 0
            for (ep in episodes) {
                val res = runCatching { api.watchPlayed(ep.id, PlayedRequest(watched)) }
                if (res.isSuccess) ok += 1 else fail += 1
            }
            val refreshed = runCatching { api.watchSeries(seriesId) }.getOrNull()
            update { s ->
                val detail = refreshed ?: s.detail
                val maxSeason = ((detail?.seasons?.size ?: 1) - 1).coerceAtLeast(0)
                s.copy(
                    busy = false,
                    detail = detail,
                    selectedSeason = s.selectedSeason.coerceIn(0, maxSeason),
                    selectedIds = emptySet(),
                    message = when {
                        ok > 0 && fail == 0 -> if (watched) {
                            "Marked $ok episode${if (ok == 1) "" else "s"} as watched."
                        } else {
                            "Reset progress for $ok episode${if (ok == 1) "" else "s"}."
                        }
                        ok > 0 -> "Updated $ok of ${episodes.size} episodes ($fail failed)."
                        else -> null
                    },
                    actionError = if (ok == 0) "Could not update episode progress." else null,
                )
            }
        }
    }

    fun loadCollections() {
        viewModelScope.launch {
            runCatching { api.collections(MediaSpace.Watch.wire) }
                .onSuccess { list -> update { it.copy(collections = list) } }
        }
    }

    fun addToCollection(collectionId: Long) {
        viewModelScope.launch {
            try {
                api.addCollectionItem(collectionId, CollectionItemsRequest(MediaSpace.Watch, seriesId))
                update { it.copy(message = "Added series to collection.") }
            } catch (e: ApiException) {
                update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    fun createCollectionAndAdd(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) {
            update { it.copy(actionError = "Enter a collection name.") }
            return
        }
        viewModelScope.launch {
            try {
                val created = api.createCollection(CreateCollectionRequest(MediaSpace.Watch, trimmed))
                api.addCollectionItem(created.id, CollectionItemsRequest(MediaSpace.Watch, seriesId))
                update { it.copy(collections = it.collections + created, message = "Created “${created.name}” and added the series.") }
            } catch (e: ApiException) {
                update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    private fun update(transform: (WatchSeriesUiState) -> WatchSeriesUiState) {
        _state.value = transform(_state.value)
    }
}

enum class WatchListMode { LIKES, HISTORY, COLLECTIONS, COLLECTION }

data class WatchListsUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val items: List<WatchItemCard> = emptyList(),
    val collections: List<CollectionDto> = emptyList(),
    val collectionDetail: CollectionDetailDto? = null,
    val busy: Boolean = false,
    val message: String? = null,
    val actionError: String? = null,
)

/** Likes / History / Collections / Collection detail for the Watch space. */
@HiltViewModel
class WatchListsViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(WatchListsUiState())
    val state: StateFlow<WatchListsUiState> = _state.asStateFlow()

    fun load(mode: WatchListMode, collectionId: Long? = null) {
        _state.value = WatchListsUiState(loading = true)
        viewModelScope.launch {
            try {
                when (mode) {
                    WatchListMode.LIKES -> {
                        val list = api.watchLikes()
                        _state.value = WatchListsUiState(loading = false, items = list.items)
                    }
                    WatchListMode.HISTORY -> {
                        val list = api.watchHistory()
                        _state.value = WatchListsUiState(loading = false, items = list.items)
                    }
                    WatchListMode.COLLECTIONS -> {
                        val collections = api.collections(MediaSpace.Watch.wire)
                        _state.value = WatchListsUiState(loading = false, collections = collections)
                    }
                    WatchListMode.COLLECTION -> {
                        if (collectionId == null) {
                            _state.value = WatchListsUiState(loading = false, error = "Collection not found.")
                        } else {
                            val detail = api.collection(collectionId)
                            _state.value = WatchListsUiState(loading = false, collectionDetail = detail)
                        }
                    }
                }
            } catch (e: ApiException) {
                _state.value = WatchListsUiState(loading = false, error = e.userMessage())
            }
        }
    }

    fun createCollection(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) return
        viewModelScope.launch {
            update { it.copy(busy = true, actionError = null, message = null) }
            try {
                val created = api.createCollection(CreateCollectionRequest(MediaSpace.Watch, trimmed))
                val collections = api.collections(MediaSpace.Watch.wire)
                update { it.copy(busy = false, collections = collections, message = "Created “${created.name}”.") }
            } catch (e: ApiException) {
                update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun deleteCollection(id: Long) {
        viewModelScope.launch {
            update { it.copy(busy = true, actionError = null, message = null) }
            try {
                api.deleteCollection(id)
                val collections = api.collections(MediaSpace.Watch.wire)
                update { it.copy(busy = false, collections = collections, message = "Collection deleted.") }
            } catch (e: ApiException) {
                update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun removeFromCollection(collectionId: Long, entryId: Long) {
        viewModelScope.launch {
            try {
                api.removeCollectionItem(collectionId, entryId)
                val detail = api.collection(collectionId)
                update { it.copy(collectionDetail = detail) }
            } catch (e: ApiException) {
                update { it.copy(actionError = e.userMessage()) }
            }
        }
    }

    fun clearMessage() = update { it.copy(message = null, actionError = null) }

    private fun update(transform: (WatchListsUiState) -> WatchListsUiState) {
        _state.value = transform(_state.value)
    }
}
