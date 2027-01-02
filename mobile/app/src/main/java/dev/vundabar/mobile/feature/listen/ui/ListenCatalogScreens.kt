package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.ArrowDownward
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.CalendarMonth
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FilterList
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Style
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ListenFacetItem
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.AutoLoadMoreEffect
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.PaginationFooter
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/**
 * Listen library browser with five M3 tabs:
 * Artists | Albums (default) | Songs | Years | Genres.
 * Includes icon-only filter button, collapsible sort/filter panel, active
 * chips, and TV-safe D-pad focus support.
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
    val activeTabFocus = remember { FocusRequester() }
    val artistGridState = rememberLazyGridState()
    val albumGridState = rememberLazyGridState()
    val trackListState = rememberLazyListState()

    LaunchedEffect(tv) {
        if (tv) runCatching { activeTabFocus.requestFocus() }
    }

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
                val tabModifier = if (tab == state.tab) {
                    Modifier.focusRequester(activeTabFocus).focusHighlight(FocusHighlightDefaults.ButtonShape)
                } else {
                    Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape)
                }
                Tab(
                    selected = state.tab == tab,
                    onClick = { viewModel.selectTab(tab) },
                    modifier = tabModifier,
                    text = { Text(tab.label, maxLines = 1) },
                )
            }
        }
        val showSearchAndFilter = state.sortOptions.isNotEmpty()
        if (showSearchAndFilter) {
            LibraryFilterBar(
                state = state,
                onSearchChange = viewModel::updateSearchQuery,
                onSearchSubmit = viewModel::applySearch,
                onTogglePanel = viewModel::toggleFiltersPanel,
                onSelectSort = viewModel::selectSort,
                onToggleOrder = viewModel::toggleSortOrder,
                onSelectYear = viewModel::setYearFilter,
                onSelectGenre = viewModel::setGenreFilter,
                onToggleLiked = { viewModel.setLikedOnly(!state.likedOnly) },
                onClearAll = viewModel::clearFilters,
            )
        }
        val notice = actions.notice
        if (!notice.isNullOrBlank() || state.actionError != null) {
            ErrorBanner(
                message = notice?.takeIf { it.isNotBlank() } ?: state.actionError.orEmpty(),
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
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
private fun LibraryFilterBar(
    state: ListenLibraryUiState,
    onSearchChange: (String) -> Unit,
    onSearchSubmit: () -> Unit,
    onTogglePanel: () -> Unit,
    onSelectSort: (ListenSortOption) -> Unit,
    onToggleOrder: () -> Unit,
    onSelectYear: (String?) -> Unit,
    onSelectGenre: (String?) -> Unit,
    onToggleLiked: () -> Unit,
    onClearAll: () -> Unit,
) {
    Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        Column(
            modifier = Modifier.widthIn(max = 960.dp).fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(
                    value = state.searchQuery,
                    onValueChange = onSearchChange,
                    placeholder = { Text("Search ${state.tab.label.lowercase()}…") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { onSearchSubmit() }),
                    modifier = Modifier.weight(1f),
                )
                if (state.filtersExpanded || state.hasActiveFilters) {
                    FilledIconButton(
                        onClick = onTogglePanel,
                        modifier = Modifier.focusHighlight(CircleShape),
                    ) {
                        Icon(Icons.Rounded.FilterList, contentDescription = "Filter and sort")
                    }
                } else {
                    FilledTonalIconButton(
                        onClick = onTogglePanel,
                        modifier = Modifier.focusHighlight(CircleShape),
                    ) {
                        Icon(Icons.Rounded.FilterList, contentDescription = "Filter and sort")
                    }
                }
            }

            // Active filter chips
            if (state.yearFilter != null || state.genreFilter != null || (state.tab == ListenLibraryTab.Songs && state.likedOnly)) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    state.yearFilter?.let { yr ->
                        FilterChip(
                            selected = true,
                            onClick = { onSelectYear(null) },
                            label = { Text("Year: $yr") },
                            trailingIcon = { Icon(Icons.Rounded.Close, contentDescription = "Clear year", modifier = Modifier.size(16.dp)) },
                            modifier = Modifier.focusHighlight(CircleShape),
                        )
                    }
                    state.genreFilter?.let { g ->
                        FilterChip(
                            selected = true,
                            onClick = { onSelectGenre(null) },
                            label = { Text("Genre: $g") },
                            trailingIcon = { Icon(Icons.Rounded.Close, contentDescription = "Clear genre", modifier = Modifier.size(16.dp)) },
                            modifier = Modifier.focusHighlight(CircleShape),
                        )
                    }
                    if (state.tab == ListenLibraryTab.Songs && state.likedOnly) {
                        FilterChip(
                            selected = true,
                            onClick = onToggleLiked,
                            label = { Text("Favorites") },
                            trailingIcon = { Icon(Icons.Rounded.Close, contentDescription = "Clear favorites", modifier = Modifier.size(16.dp)) },
                            modifier = Modifier.focusHighlight(CircleShape),
                        )
                    }
                }
            }

            AnimatedVisibility(visible = state.filtersExpanded) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.surfaceContainerLow, ListenCardShape)
                        .border(1.dp, listenOutlineColor(), ListenCardShape)
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text("Sort by", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        state.sortOptions.forEach { opt ->
                            FilterChip(
                                selected = state.sortBy == opt.value,
                                onClick = { onSelectSort(opt) },
                                label = { Text(opt.label) },
                                modifier = Modifier.focusHighlight(CircleShape),
                            )
                        }
                        FilterChip(
                            selected = state.sortOrder == "desc",
                            onClick = onToggleOrder,
                            label = { Text(if (state.sortOrder == "desc") "Desc" else "Asc") },
                            leadingIcon = {
                                Icon(
                                    imageVector = if (state.sortOrder == "desc") Icons.Rounded.ArrowDownward else Icons.Rounded.ArrowUpward,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                            },
                            modifier = Modifier.focusHighlight(CircleShape),
                        )
                    }

                    if (state.tab == ListenLibraryTab.Albums || state.tab == ListenLibraryTab.Songs) {
                        if (state.years.items.isNotEmpty()) {
                            Text("Year", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                state.years.items.take(12).forEach { y ->
                                    FilterChip(
                                        selected = state.yearFilter == y.value,
                                        onClick = { onSelectYear(if (state.yearFilter == y.value) null else y.value) },
                                        label = { Text(y.label) },
                                        modifier = Modifier.focusHighlight(CircleShape),
                                    )
                                }
                            }
                        }
                        if (state.genres.items.isNotEmpty()) {
                            Text("Genre", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                state.genres.items.take(14).forEach { g ->
                                    FilterChip(
                                        selected = state.genreFilter == g.value,
                                        onClick = { onSelectGenre(if (state.genreFilter == g.value) null else g.value) },
                                        label = { Text(g.label) },
                                        modifier = Modifier.focusHighlight(CircleShape),
                                    )
                                }
                            }
                        }
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (state.tab == ListenLibraryTab.Songs) {
                            FilterChip(
                                selected = state.likedOnly,
                                onClick = onToggleLiked,
                                label = { Text("Favorites only") },
                                leadingIcon = { Icon(Icons.Rounded.Favorite, contentDescription = null, modifier = Modifier.size(16.dp)) },
                                modifier = Modifier.focusHighlight(CircleShape),
                            )
                        } else {
                            Spacer(Modifier.width(1.dp))
                        }
                        TextButton(
                            onClick = onClearAll,
                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                        ) { Text("Clear") }
                    }
                }
            }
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
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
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
            message = "Try clearing filters or scanning the library from Admin → Libraries.",
            icon = Icons.Rounded.Album,
        )
        else -> WideContent(maxWidth = 960.dp) {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(minSize = if (tv) 176.dp else 136.dp),
                state = gridState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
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
            message = "Try clearing filters or scanning the library from Admin → Libraries.",
            icon = Icons.Rounded.MusicNote,
        )
        else -> WideContent(maxWidth = 960.dp) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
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
    emptyIcon: ImageVector,
    onSelect: (ListenFacetItem) -> Unit,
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
