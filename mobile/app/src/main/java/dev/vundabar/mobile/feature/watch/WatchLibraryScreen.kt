package dev.vundabar.mobile.feature.watch

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.VideoLibrary
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.WatchItemsQuery
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LibraryTile
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.WatchCard
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/** Watch library index: typed Watch libraries (Films / Series / Anime) as tiles. */
@Composable
fun WatchLibrariesScreen(
    onOpenLibrary: (Long) -> Unit,
    viewModel: WatchLibrariesViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val tv = LocalIsTelevision.current
    when {
        state.loading && state.libraries.isEmpty() -> LoadingState("Loading libraries…")
        state.error != null && state.libraries.isEmpty() -> ErrorState(
            message = state.error.orEmpty(),
            onRetry = viewModel::load,
            title = "Couldn't load libraries",
        )
        state.libraries.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Watch libraries", subtitle = "Typed libraries available to your account")
            EmptyState(
                title = "No Watch libraries yet",
                message = "An administrator can add a Watch library from the admin dashboard (or configuration).",
                icon = Icons.Rounded.VideoLibrary,
            )
        }
        else -> LazyVerticalGrid(
            columns = GridCells.Adaptive(minSize = if (tv) 190.dp else 150.dp),
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 28.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                PageHeading(
                    title = "Watch libraries",
                    subtitle = "Films, series and anime available to your account",
                )
            }
            items(state.libraries, key = { it.id }) { library ->
                LibraryTile(
                    library = library,
                    onClick = { onOpenLibrary(library.id) },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

/** Watch library grid with facet filters, sort chips and keyset pagination. */
@Composable
fun WatchLibraryScreen(
    onOpenItem: (Long) -> Unit,
    onBack: () -> Unit,
    viewModel: WatchLibraryViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val tv = LocalIsTelevision.current
    val gridState = rememberLazyGridState()
    val page = state.page

    val shouldLoadMore by remember(gridState) {
        derivedStateOf {
            val total = gridState.layoutInfo.totalItemsCount
            val lastVisible = gridState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            total > 0 && lastVisible >= total - 8
        }
    }
    LaunchedEffect(shouldLoadMore, page.loadingMore, page.loading, page.nextCursor) {
        if (shouldLoadMore && page.canLoadMore) viewModel.loadMore()
    }

    when {
        page.loading && page.items.isEmpty() && page.error == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = state.library?.name ?: "Library", onBack = onBack)
            LoadingState("Loading library…")
        }
        page.error != null && page.items.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = state.library?.name ?: "Library", onBack = onBack)
            ErrorState(message = page.error.orEmpty(), onRetry = viewModel::reload, title = "Couldn't load this library")
        }
        else -> LazyVerticalGrid(
            columns = GridCells.Adaptive(minSize = if (tv) 160.dp else 140.dp),
            state = gridState,
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                PageHeading(
                    title = state.library?.name ?: "Library",
                    subtitle = buildString {
                        state.library?.let { lib ->
                            append(lib.kind.label)
                            lib.entryCount?.let { append(" · $it items") }
                        }
                    }.ifBlank { null },
                    onBack = onBack,
                )
            }
            item(span = { GridItemSpan(maxLineSpan) }) {
                FilterHeader(state, viewModel)
            }
            if (page.items.isEmpty() && !page.loading) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    EmptyState(
                        title = "No items match these filters",
                        message = "Try clearing a filter or choosing a different sort.",
                        icon = Icons.Rounded.VideoLibrary,
                        actionLabel = if (state.hasActiveFilters) "Clear filters" else null,
                        onAction = if (state.hasActiveFilters) viewModel::clearFilters else null,
                    )
                }
            }
            items(page.items, key = { it.id }) { item ->
                WatchCard(
                    item = item,
                    onClick = { onOpenItem(item.id) },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            item(span = { GridItemSpan(maxLineSpan) }) {
                Box(modifier = Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                    when {
                        page.loadingMore -> Row(verticalAlignment = Alignment.CenterVertically) {
                            CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp)
                            Spacer(Modifier.width(8.dp))
                            Text("Loading more…", style = MaterialTheme.typography.bodySmall)
                        }
                        page.error != null -> Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                text = page.error.orEmpty(),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                            )
                            Spacer(Modifier.width(8.dp))
                            TextButton(onClick = viewModel::loadMore) { Text("Retry") }
                        }
                        page.endReached && page.items.isNotEmpty() -> Text(
                            text = "End of library",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun FilterHeader(state: WatchLibraryUiState, viewModel: WatchLibraryViewModel) {
    val sortOptions = listOf(
        "title" to "Title",
        "year" to "Year",
        "added" to "Added",
        "duration" to "Duration",
        "rating" to "Rating",
    )
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        LazyRow(
            contentPadding = PaddingValues(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                FilterChip(
                    selected = state.unwatched,
                    onClick = viewModel::toggleUnwatched,
                    label = { Text("Unwatched") },
                    leadingIcon = if (state.unwatched) {
                        { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                    } else {
                        null
                    },
                )
            }
            items(sortOptions) { (value, label) ->
                val selected = state.sort == value
                FilterChip(
                    selected = selected,
                    onClick = { viewModel.selectSort(value) },
                    label = {
                        Text(
                            if (selected) "$label ${if (state.order == "asc") "↑" else "↓"}" else label,
                        )
                    },
                )
            }
            item {
                TextButton(onClick = viewModel::reload) {
                    Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(4.dp))
                    Text("Refresh")
                }
            }
        }
        val genres = state.facets.genres
        if (genres.isNotEmpty()) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(genres.take(16)) { genre ->
                    FilterChip(
                        selected = state.genre == genre,
                        onClick = { viewModel.toggleGenre(genre) },
                        label = { Text(genre) },
                    )
                }
            }
        }
        val years = state.facets.years
        if (years.isNotEmpty()) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(years.sortedDescending().take(12)) { year ->
                    FilterChip(
                        selected = state.year == year,
                        onClick = { viewModel.toggleYear(year) },
                        label = { Text(year.toString()) },
                    )
                }
            }
        }
        if (state.hasActiveFilters) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Filters active",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = viewModel::clearFilters) { Text("Clear filters") }
            }
        }
    }
}
