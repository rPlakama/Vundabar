package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.AutoLoadMoreEffect
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.PaginationFooter
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/**
 * Listen library browser: Albums (adaptive grid) and Tracks (dense rows), both
 * keyset-paginated with auto-load near the end plus a manual footer
 * (Load more / Retry / end label). Clicking an album opens its detail; clicking
 * a track plays the loaded tracks from that row in library order.
 */
@Composable
fun ListenLibraryScreen(
    player: ListenPlayerViewModel,
    onOpenAlbum: (Long) -> Unit,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    viewModel: ListenLibraryViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val tv = LocalIsTelevision.current
    val albumGridState = rememberLazyGridState()
    val trackListState = rememberLazyListState()

    AutoLoadMoreEffect(
        gridState = albumGridState,
        page = state.albums,
        enabled = state.tab == ListenLibraryTab.Albums,
        prefetchThreshold = 6,
        onLoadMore = viewModel::loadMoreAlbums,
    )
    AutoLoadMoreListEffect(
        listState = trackListState,
        page = state.tracks,
        enabled = state.tab == ListenLibraryTab.Tracks,
        prefetchThreshold = 6,
        onLoadMore = viewModel::loadMoreTracks,
    )

    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(
            title = state.library?.name ?: "Music Library",
            subtitle = listenLibrarySubtitle(state.library),
            onBack = onBack,
        )
        PrimaryScrollableTabRow(
            selectedTabIndex = state.tab.ordinal,
            edgePadding = 16.dp,
        ) {
            ListenLibraryTab.entries.forEach { tab ->
                Tab(
                    selected = state.tab == tab,
                    onClick = { viewModel.selectTab(tab) },
                    text = { Text(tab.label, maxLines = 1) },
                )
            }
        }
        val notice = actions.notice
        if (!notice.isNullOrBlank() || state.actionError != null) {
            ErrorBanner(
                message = notice?.takeIf { it.isNotBlank() } ?: state.actionError.orEmpty(),
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
        }
        when (state.tab) {
            ListenLibraryTab.Albums -> ListenAlbumsPane(
                state = state,
                tv = tv,
                gridState = albumGridState,
                onOpenAlbum = onOpenAlbum,
                onRetry = { viewModel.loadAlbums(reset = true) },
                onLoadMore = viewModel::loadMoreAlbums,
            )
            ListenLibraryTab.Tracks -> ListenTracksPane(
                state = state,
                nowPlaying = nowPlaying,
                listState = trackListState,
                onPlay = { index, tracks -> actions.play(tracks, index, "Library · ${state.library?.name ?: "Music"}") },
                onToggleLike = viewModel::toggleLike,
                onRetry = { viewModel.loadTracks(reset = true) },
                onLoadMore = viewModel::loadMoreTracks,
            )
        }
    }
}

@Composable
private fun ListenAlbumsPane(
    state: ListenLibraryUiState,
    tv: Boolean,
    gridState: LazyGridState,
    onOpenAlbum: (Long) -> Unit,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
) {
    val page = state.albums
    when {
        page.loading && page.items.isEmpty() -> LoadingState("Loading albums…")
        page.error != null && page.items.isEmpty() -> ErrorState(
            message = page.error,
            onRetry = onRetry,
            title = "Couldn't load albums",
        )
        page.items.isEmpty() -> EmptyState(
            title = "No albums in this library",
            message = "Albums appear here once the library scanner has indexed music files with album metadata.",
            icon = Icons.Rounded.Album,
        )
        else -> WideContent(maxWidth = 960.dp) {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(minSize = if (tv) 176.dp else 136.dp),
                state = gridState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 24.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                items(page.items, key = { "album-${it.id}" }) { album ->
                    ListenAlbumTile(
                        album = album,
                        onClick = { onOpenAlbum(album.id) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                item(span = { GridItemSpan(maxLineSpan) }, key = "albums-footer") {
                    PaginationFooter(
                        page = page,
                        endLabel = "End of albums",
                        onLoadMore = onLoadMore,
                    )
                }
            }
        }
    }
}

@Composable
private fun ListenTracksPane(
    state: ListenLibraryUiState,
    nowPlaying: ListenNowPlayingSummary,
    listState: LazyListState,
    onPlay: (Int, List<ListenTrackCard>) -> Unit,
    onToggleLike: (ListenTrackCard) -> Unit,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
) {
    val page = state.tracks
    when {
        page.loading && page.items.isEmpty() -> LoadingState("Loading tracks…")
        page.error != null && page.items.isEmpty() -> ErrorState(
            message = page.error,
            onRetry = onRetry,
            title = "Couldn't load tracks",
        )
        page.items.isEmpty() -> EmptyState(
            title = "No tracks in this library",
            message = "Tracks appear here once the library scanner has indexed audio files.",
            icon = Icons.Rounded.MusicNote,
        )
        else -> WideContent(maxWidth = 960.dp) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                itemsIndexed(page.items, key = { _, track -> "track-${track.id}" }) { index, track ->
                    ListenTrackRow(
                        track = track,
                        subtitle = listenTrackSubtitle(track),
                        onClick = { onPlay(index, page.items) },
                        onToggleLike = { onToggleLike(track) },
                        isCurrent = nowPlaying.isCurrent(track.id),
                        isPlaying = nowPlaying.isPlaying,
                    )
                }
                item(key = "tracks-footer") {
                    PaginationFooter(
                        page = page,
                        endLabel = "End of tracks",
                        onLoadMore = onLoadMore,
                    )
                }
            }
        }
    }
}
