package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.CalendarMonth
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Style
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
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
 * Listen library browser with five M3 tabs:
 * Artists | Albums (default) | Songs | Years | Genres.
 */
@Composable
fun ListenLibraryScreen(
    player: ListenPlayerViewModel,
    onOpenAlbum: (Long) -> Unit,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    onOpenArtist: (Long) -> Unit = {},
    viewModel: ListenLibraryViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val tv = LocalIsTelevision.current
    val artistGridState = rememberLazyGridState()
    val albumGridState = rememberLazyGridState()
    val trackListState = rememberLazyListState()

    AutoLoadMoreEffect(
        gridState = artistGridState,
        page = state.artists,
        enabled = state.tab == ListenLibraryTab.Artists,
        prefetchThreshold = 6,
        onLoadMore = viewModel::loadMoreArtists,
    )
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
        enabled = state.tab == ListenLibraryTab.Songs,
        prefetchThreshold = 6,
        onLoadMore = viewModel::loadMoreTracks,
    )

    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(
            title = state.library?.name ?: "Library",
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
        val activeFilter = when {
            state.yearFilter != null -> "Year: ${state.yearFilter}"
            state.genreFilter != null -> "Genre: ${state.genreFilter}"
            else -> null
        }
        if (activeFilter != null && (state.tab == ListenLibraryTab.Albums || state.tab == ListenLibraryTab.Songs)) {
            Row(modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) {
                FilterChip(
                    selected = true,
                    onClick = viewModel::clearFilters,
                    label = { Text(activeFilter) },
                    trailingIcon = { Icon(Icons.Rounded.Close, contentDescription = "Clear filter") },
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
            ListenLibraryTab.Artists -> ListenArtistsPane(
                state = state,
                tv = tv,
                gridState = artistGridState,
                onOpenArtist = onOpenArtist,
                onRetry = { viewModel.loadArtists(reset = true) },
                onLoadMore = viewModel::loadMoreArtists,
            )
            ListenLibraryTab.Albums -> ListenAlbumsPane(
                state = state,
                tv = tv,
                gridState = albumGridState,
                onOpenAlbum = onOpenAlbum,
                onRetry = { viewModel.loadAlbums(reset = true) },
                onLoadMore = viewModel::loadMoreAlbums,
            )
            ListenLibraryTab.Songs -> ListenTracksPane(
                state = state,
                nowPlaying = nowPlaying,
                listState = trackListState,
                onPlay = { index, tracks -> actions.play(tracks, index, "Library · ${state.library?.name ?: "Music"}") },
                onToggleLike = viewModel::toggleLike,
                onRetry = { viewModel.loadTracks(reset = true) },
                onLoadMore = viewModel::loadMoreTracks,
            )
            ListenLibraryTab.Years -> ListenFacetsPane(
                facetState = state.years,
                emptyTitle = "No release years yet",
                emptyMessage = "Years appear when scanned files carry year tags.",
                emptyIcon = Icons.Rounded.CalendarMonth,
                onSelect = { viewModel.filterByYear(it.value) },
                onRetry = viewModel::loadYears,
            )
            ListenLibraryTab.Genres -> ListenFacetsPane(
                facetState = state.genres,
                emptyTitle = "No genres yet",
                emptyMessage = "Genres appear when scanned files carry genre tags.",
                emptyIcon = Icons.Rounded.Style,
                onSelect = { viewModel.filterByGenre(it.value) },
                onRetry = viewModel::loadGenres,
            )
        }
    }
}

@Composable
private fun ListenArtistsPane(
    state: ListenLibraryUiState,
    tv: Boolean,
    gridState: LazyGridState,
    onOpenArtist: (Long) -> Unit,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
) {
    val page = state.artists
    when {
        page.loading && page.items.isEmpty() -> LoadingState("Loading artists…")
        page.error != null && page.items.isEmpty() -> ErrorState(
            message = page.error,
            onRetry = onRetry,
            title = "Couldn't load artists",
        )
        page.items.isEmpty() -> EmptyState(
            title = "No artists in this library",
            message = "Artists appear once the library scanner indexes audio files with artist tags.",
            icon = Icons.Rounded.Person,
        )
        else -> WideContent(maxWidth = 960.dp) {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(minSize = if (tv) 176.dp else 136.dp),
                state = gridState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 24.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(page.items, key = { "artist-${it.id}" }) { artist ->
                    ListenArtistTile(
                        artist = artist,
                        onClick = { onOpenArtist(artist.id) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                item(span = { GridItemSpan(maxLineSpan) }, key = "artists-footer") {
                    PaginationFooter(page = page, endLabel = "End of artists", onLoadMore = onLoadMore)
                }
            }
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
                    PaginationFooter(page = page, endLabel = "End of albums", onLoadMore = onLoadMore)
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
        page.loading && page.items.isEmpty() -> LoadingState("Loading songs…")
        page.error != null && page.items.isEmpty() -> ErrorState(
            message = page.error,
            onRetry = onRetry,
            title = "Couldn't load songs",
        )
        page.items.isEmpty() -> EmptyState(
            title = "No songs in this library",
            message = "Songs appear here once the library scanner has indexed audio files.",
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
                    PaginationFooter(page = page, endLabel = "End of songs", onLoadMore = onLoadMore)
                }
            }
        }
    }
}

@Composable
private fun ListenFacetsPane(
    facetState: ListenFacetListState,
    emptyTitle: String,
    emptyMessage: String,
    emptyIcon: androidx.compose.ui.graphics.vector.ImageVector,
    onSelect: (dev.vundabar.mobile.core.network.dto.ListenFacetItem) -> Unit,
    onRetry: () -> Unit,
) {
    when {
        facetState.loading && facetState.items.isEmpty() -> LoadingState("Loading…")
        facetState.error != null && facetState.items.isEmpty() -> ErrorState(
            message = facetState.error,
            onRetry = onRetry,
            title = "Couldn't load items",
        )
        facetState.items.isEmpty() -> EmptyState(title = emptyTitle, message = emptyMessage, icon = emptyIcon)
        else -> WideContent(maxWidth = 960.dp) {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(facetState.items, key = { it.value }) { facet ->
                    ListenFacetRow(facet = facet, onClick = { onSelect(facet) })
                }
            }
        }
    }
}
