package dev.vundabar.mobile.feature.watch

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.FilterList
import androidx.compose.material.icons.rounded.GridView
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Tv
import androidx.compose.material.icons.rounded.VideoLibrary
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.dto.WatchSeriesListItem
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.CardProgressBar
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.InlineLoading
import dev.vundabar.mobile.ui.components.LibraryTile
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.WatchCard
import dev.vundabar.mobile.ui.components.focusHighlight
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

/**
 * Watch library browser with Web-parity contextual M3 tabs:
 * - Series / Anime: Series | Genres & Filters | Unwatched | Items (default: Series)
 * - Films / default: Items | Series | Genres & Filters | Unwatched (default: Items)
 */
@Composable
fun WatchLibraryScreen(
    onOpenItem: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onBack: () -> Unit,
    viewModel: WatchLibraryViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val tv = LocalIsTelevision.current
    val itemsGridState = rememberLazyGridState()
    val seriesGridState = rememberLazyGridState()
    val page = state.page
    val seriesPage = state.seriesPage

    val shouldLoadMoreItems by remember(itemsGridState) {
        derivedStateOf {
            val total = itemsGridState.layoutInfo.totalItemsCount
            val lastVisible = itemsGridState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            total > 0 && lastVisible >= total - 8
        }
    }
    LaunchedEffect(state.tab, shouldLoadMoreItems, page.loadingMore, page.loading, page.nextCursor, page.error) {
        if ((state.tab == WatchLibraryTab.Items || state.tab == WatchLibraryTab.Unwatched) &&
            shouldLoadMoreItems && page.canLoadMore && page.error == null
        ) {
            viewModel.loadMore()
        }
    }

    val shouldLoadMoreSeries by remember(seriesGridState) {
        derivedStateOf {
            val total = seriesGridState.layoutInfo.totalItemsCount
            val lastVisible = seriesGridState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            total > 0 && lastVisible >= total - 6
        }
    }
    LaunchedEffect(state.tab, shouldLoadMoreSeries, seriesPage.loadingMore, seriesPage.loading, seriesPage.nextCursor, seriesPage.error) {
        if (state.tab == WatchLibraryTab.Series && shouldLoadMoreSeries && seriesPage.canLoadMore && seriesPage.error == null) {
            viewModel.loadMoreSeries()
        }
    }

    val subtitle = watchLibrarySubtitle(state.library, state.itemsTotal)
    if (state.resolvingTab) {
        Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = state.library?.name ?: "Library", subtitle = subtitle, onBack = onBack)
            LoadingState("Loading library…")
        }
        return
    }

    val selectedIndex = state.tabs.indexOf(state.tab).coerceAtLeast(0)
    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(
            title = state.library?.name ?: "Library",
            subtitle = subtitle,
            onBack = onBack,
        )
        PrimaryScrollableTabRow(
            selectedTabIndex = selectedIndex,
            edgePadding = 16.dp,
        ) {
            state.tabs.forEach { tab ->
                Tab(
                    selected = state.tab == tab,
                    onClick = { viewModel.selectTab(tab) },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.CardShape),
                    text = { Text(tab.label, maxLines = 1) },
                )
            }
        }

        when (state.tab) {
            WatchLibraryTab.Series -> WatchSeriesTab(
                page = seriesPage,
                tv = tv,
                gridState = seriesGridState,
                onOpenSeries = onOpenSeries,
                onRetry = viewModel::reload,
                onLoadMore = viewModel::loadMoreSeries,
                onShowAllItems = { viewModel.selectTab(WatchLibraryTab.Items) },
            )

            WatchLibraryTab.Filters -> WatchFiltersTab(
                state = state,
                viewModel = viewModel,
            )

            WatchLibraryTab.Items, WatchLibraryTab.Unwatched -> WatchItemsTab(
                state = state,
                tv = tv,
                gridState = itemsGridState,
                onOpenItem = onOpenItem,
                onRetry = viewModel::reload,
                onLoadMore = viewModel::loadMore,
                onSelectSort = viewModel::selectSortOption,
                onOpenFilters = { viewModel.selectTab(WatchLibraryTab.Filters) },
                onRemoveFilter = viewModel::removeFilter,
                onClearFilters = viewModel::clearFilters,
                onShowAllItems = { viewModel.selectTab(WatchLibraryTab.Items) },
            )
        }
    }
}

@Composable
private fun WatchSeriesTab(
    page: PagedUiState<WatchSeriesListItem>,
    tv: Boolean,
    gridState: androidx.compose.foundation.lazy.grid.LazyGridState,
    onOpenSeries: (Long) -> Unit,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
    onShowAllItems: () -> Unit,
) {
    when {
        page.loading && page.items.isEmpty() && page.error == null -> LoadingState("Loading series…")
        page.error != null && page.items.isEmpty() -> ErrorState(
            message = page.error.orEmpty(),
            onRetry = onRetry,
            title = "Could not load series",
        )
        page.items.isEmpty() && !page.loading -> EmptyState(
            title = "No series in this library",
            message = "Series appear here when episode files are grouped under a show folder. Films are listed under Items.",
            icon = Icons.Rounded.Tv,
            actionLabel = "Show all titles",
            onAction = onShowAllItems,
        )
        else -> LazyVerticalGrid(
            columns = GridCells.Adaptive(minSize = if (tv) 260.dp else 210.dp),
            state = gridState,
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 28.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Series",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = "Series with episodes in this library.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            items(page.items, key = { "series-${it.id}" }) { series ->
                WatchSeriesGridCard(
                    series = series,
                    onClick = { onOpenSeries(series.id) },
                )
            }
            item(span = { GridItemSpan(maxLineSpan) }) {
                PaginationFooter(
                    page = page,
                    endLabel = "End of series",
                    onLoadMore = onLoadMore,
                )
            }
        }
    }
}

@Composable
private fun WatchSeriesGridCard(
    series: WatchSeriesListItem,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val cardShape = RoundedCornerShape(16.dp)
    FocusableSurface(
        onClick = onClick,
        shape = cardShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 80.dp)
                .padding(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .width(60.dp)
                    .aspectRatio(2f / 3f)
                    .clip(RoundedCornerShape(10.dp)),
            ) {
                ArtworkImage(
                    path = series.posterUrl,
                    contentDescription = series.title,
                    seed = series.paletteSeed,
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = 10.dp,
                    monogram = series.title,
                )
                if (series.progressPct > 0.0) {
                    CardProgressBar(
                        progressPct = series.progressPct,
                        modifier = Modifier.align(Alignment.BottomCenter),
                    )
                }
            }
            Spacer(Modifier.width(12.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = series.title.ifBlank { "Series" },
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = series.countSubtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun WatchItemsTab(
    state: WatchLibraryUiState,
    tv: Boolean,
    gridState: androidx.compose.foundation.lazy.grid.LazyGridState,
    onOpenItem: (Long) -> Unit,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
    onSelectSort: (String, String) -> Unit,
    onOpenFilters: () -> Unit,
    onRemoveFilter: (WatchFilterKey) -> Unit,
    onClearFilters: () -> Unit,
    onShowAllItems: () -> Unit,
) {
    val page = state.page
    when {
        page.error != null && page.items.isEmpty() -> ErrorState(
            message = page.error.orEmpty(),
            onRetry = onRetry,
            title = "Could not load this library",
        )
        page.loading && page.items.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            WatchItemsToolbar(
                state = state,
                onSelectSort = onSelectSort,
                onOpenFilters = onOpenFilters,
                onRefresh = onRetry,
                onRemoveFilter = onRemoveFilter,
                onClearFilters = onClearFilters,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
            )
            LoadingState("Loading titles…")
        }
        else -> LazyVerticalGrid(
            columns = GridCells.Adaptive(minSize = if (tv) 160.dp else 140.dp),
            state = gridState,
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 28.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                WatchItemsToolbar(
                    state = state,
                    onSelectSort = onSelectSort,
                    onOpenFilters = onOpenFilters,
                    onRefresh = onRetry,
                    onRemoveFilter = onRemoveFilter,
                    onClearFilters = onClearFilters,
                )
            }
            if (page.items.isEmpty() && !page.loading) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    when {
                        state.hasActiveFilters -> EmptyState(
                            title = "No titles match these filters",
                            message = "Try removing a filter or choosing a different combination of facets.",
                            icon = Icons.Rounded.Search,
                            actionLabel = "Clear filters",
                            onAction = onClearFilters,
                        )
                        state.tab == WatchLibraryTab.Unwatched -> EmptyState(
                            title = "You are all caught up",
                            message = "No unwatched titles remain in this library. Switch to Items to browse everything.",
                            icon = Icons.Rounded.Check,
                            actionLabel = "Show all titles",
                            onAction = onShowAllItems,
                        )
                        else -> EmptyState(
                            title = "No titles in this library yet",
                            message = "An administrator can scan this library to add films and series.",
                            icon = Icons.Rounded.VideoLibrary,
                        )
                    }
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
                PaginationFooter(
                    page = page,
                    endLabel = "End of library",
                    onLoadMore = onLoadMore,
                )
            }
        }
    }
}

@Composable
private fun WatchItemsToolbar(
    state: WatchLibraryUiState,
    onSelectSort: (String, String) -> Unit,
    onOpenFilters: () -> Unit,
    onRefresh: () -> Unit,
    onRemoveFilter: (WatchFilterKey) -> Unit,
    onClearFilters: () -> Unit,
    modifier: Modifier = Modifier,
) {
    var sortMenuOpen by remember { mutableStateOf(false) }
    val currentSort = currentWatchSortOption(state.sort, state.order)
    val actives = state.activeFilters
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            Box {
                OutlinedButton(
                    onClick = { sortMenuOpen = true },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Text("Sort: ${currentSort.label}", maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Spacer(Modifier.width(4.dp))
                    Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = null, modifier = Modifier.size(18.dp))
                }
                DropdownMenu(expanded = sortMenuOpen, onDismissRequest = { sortMenuOpen = false }) {
                    WATCH_SORT_OPTIONS.forEach { option ->
                        val selected = option.key == state.sort && option.order == state.order
                        DropdownMenuItem(
                            text = { Text(option.label) },
                            leadingIcon = if (selected) {
                                { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(18.dp)) }
                            } else {
                                null
                            },
                            onClick = {
                                sortMenuOpen = false
                                onSelectSort(option.key, option.order)
                            },
                        )
                    }
                }
            }
            TextButton(
                onClick = onOpenFilters,
                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                Icon(Icons.Rounded.FilterList, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text(if (state.activeFilterCount > 0) "Filters (${state.activeFilterCount})" else "All filters")
            }
            IconButton(
                onClick = onRefresh,
                modifier = Modifier.focusHighlight(CircleShape),
            ) {
                Icon(Icons.Rounded.Refresh, contentDescription = "Refresh")
            }
        }
        if (actives.isNotEmpty()) {
            LazyRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                items(actives, key = { it.key.name }) { entry ->
                    FilterChip(
                        selected = true,
                        onClick = { onRemoveFilter(entry.key) },
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                        label = { Text("${entry.label}: ${entry.value}", maxLines = 1) },
                        trailingIcon = {
                            Icon(Icons.Rounded.Close, contentDescription = "Remove filter", modifier = Modifier.size(16.dp))
                        },
                    )
                }
                item {
                    TextButton(
                        onClick = onClearFilters,
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) { Text("Clear filters") }
                }
            }
        }
        Text(
            text = watchItemsCountText(state),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun WatchFiltersTab(
    state: WatchLibraryUiState,
    viewModel: WatchLibraryViewModel,
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = "Genres & Filters",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = "Combine facets to narrow this library. Filters apply to the Items and Unwatched tabs.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        if (state.facetsLoading && state.facets.isEmpty()) {
            item { InlineLoading("Loading filters…") }
        } else if (state.facetsFailed && state.facets.isEmpty()) {
            item {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "Filters are unavailable right now.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    TextButton(
                        onClick = viewModel::retryFacets,
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) {
                        Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Retry filters")
                    }
                }
            }
        }
        if (state.facets.genres.isNotEmpty()) {
            item {
                FacetChipGroup(
                    label = "Genres",
                    values = state.facets.genres,
                    selectedValue = state.genre,
                    onToggle = { viewModel.toggleGenre(it) },
                )
            }
        }
        if (state.facets.years.isNotEmpty()) {
            val years = state.facets.years.sortedDescending().map(Int::toString)
            item {
                FacetChipGroup(
                    label = "Years",
                    values = years,
                    selectedValue = state.year?.toString(),
                    onToggle = { viewModel.toggleYear(it.toIntOrNull()) },
                )
            }
        }
        if (state.facets.studios.isNotEmpty()) {
            item {
                FacetChipGroup(
                    label = "Studios",
                    values = state.facets.studios,
                    selectedValue = state.studio,
                    onToggle = { viewModel.toggleStudio(it) },
                )
            }
        }
        if (state.facets.people.isNotEmpty()) {
            item {
                FacetChipGroup(
                    label = "People",
                    values = state.facets.people,
                    selectedValue = state.person,
                    onToggle = { viewModel.togglePerson(it) },
                )
            }
        }
        if (state.facets.tags.isNotEmpty()) {
            item {
                FacetChipGroup(
                    label = "Tags",
                    values = state.facets.tags,
                    selectedValue = state.tag,
                    onToggle = { viewModel.toggleTag(it) },
                )
            }
        }
        if (!state.facetsLoading && !state.facetsFailed && state.facets.isEmpty()) {
            item {
                Text(
                    text = "No facets available for this library.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        item {
            Spacer(Modifier.height(4.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Button(
                    onClick = { viewModel.selectTab(WatchLibraryTab.Items) },
                    modifier = Modifier
                        .weight(1f)
                        .focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(Icons.Rounded.GridView, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        if (state.activeFilterCount > 0) {
                            "Show matching titles (${state.activeFilterCount})"
                        } else {
                            "Show all titles"
                        },
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (state.hasActiveFilters) {
                    OutlinedButton(
                        onClick = viewModel::clearFilters,
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) {
                        Icon(Icons.Rounded.Close, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Clear filters")
                    }
                }
            }
        }
    }
}

@Composable
private fun FacetChipGroup(
    label: String,
    values: List<String>,
    selectedValue: String?,
    onToggle: (String) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = label,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            values.forEach { value ->
                val selected = selectedValue == value
                FilterChip(
                    selected = selected,
                    onClick = { onToggle(value) },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                    label = { Text(value, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    leadingIcon = if (selected) {
                        { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                    } else {
                        null
                    },
                )
            }
        }
    }
}

@Composable
private fun <T> PaginationFooter(
    page: PagedUiState<T>,
    endLabel: String,
    onLoadMore: () -> Unit,
) {
    Box(
        modifier = Modifier.fillMaxWidth().padding(16.dp),
        contentAlignment = Alignment.Center,
    ) {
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
                TextButton(
                    onClick = onLoadMore,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) { Text("Retry") }
            }
            page.canLoadMore -> FilledTonalButton(
                onClick = onLoadMore,
                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text("Load more")
            }
            page.endReached && page.items.isNotEmpty() -> Text(
                text = endLabel,
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
