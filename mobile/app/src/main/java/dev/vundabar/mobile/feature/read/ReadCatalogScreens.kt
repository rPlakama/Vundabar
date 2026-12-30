package dev.vundabar.mobile.feature.read

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Book
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ReadSeriesSummary
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.CardProgressBar
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LibraryTile
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.ReadCard
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.components.Shelf

/** Isolated Read Home: Continue Reading, per-library shelves and Recently Added. */
@Composable
fun ReadHomeScreen(
    onOpenWork: (Long) -> Unit,
    onOpenLibrary: (Long) -> Unit,
    onOpenLibraries: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenSearch: () -> Unit,
    viewModel: ReadHomeViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        viewModel.refreshOnResume()
    }
    when {
        state.loading && state.home == null -> LoadingState("Loading Read Home…")
        state.error != null && state.home == null -> ErrorState(
            message = state.error.orEmpty(),
            onRetry = { viewModel.load() },
            title = "Couldn't load Read Home",
        )
        else -> {
            val home = state.home ?: return
            val hasAnyContent = home.continueReading.isNotEmpty() || home.recentlyAdded.isNotEmpty() ||
                home.libraryShelves.any { it.works.isNotEmpty() }
            if (!hasAnyContent) {
                EmptyState(
                    title = "Your Read space is empty",
                    message = "Scan a Read library (manga, novels or books) from the admin dashboard, or import a work through AO3.",
                    icon = Icons.Rounded.Book,
                    actionLabel = if (home.libraries.isNotEmpty()) "Open libraries" else "Search",
                    onAction = if (home.libraries.isNotEmpty()) onOpenLibraries else onOpenSearch,
                )
                return
            }
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                item {
                    PageHeading(
                        title = "Read",
                        subtitle = "Manga, novels, books, AO3 and translations",
                    )
                }
                item {
                    Shelf(
                        title = "Continue Reading",
                        itemCount = home.continueReading.size,
                        seeAllLabel = "History",
                        onSeeAll = onOpenHistory,
                    ) {
                        items(home.continueReading, key = { "cr-${it.id}" }) { work ->
                            ReadCard(work = work, onClick = { onOpenWork(work.id) })
                        }
                    }
                }
                home.libraryShelves.forEach { shelf ->
                    if (shelf.works.isNotEmpty()) {
                        item(key = "read-shelf-${shelf.library.id}") {
                            Shelf(
                                title = shelf.library.name,
                                itemCount = shelf.works.size,
                                seeAllLabel = "Open",
                                onSeeAll = { onOpenLibrary(shelf.library.id) },
                                onTitleClick = { onOpenLibrary(shelf.library.id) },
                            ) {
                                items(shelf.works, key = { "rs-${shelf.library.id}-${it.id}" }) { work ->
                                    ReadCard(work = work, onClick = { onOpenWork(work.id) })
                                }
                            }
                        }
                    }
                }
                item {
                    Shelf(
                        title = "Recently Added",
                        itemCount = home.recentlyAdded.size,
                        seeAllLabel = "Libraries",
                        onSeeAll = onOpenLibraries,
                    ) {
                        items(home.recentlyAdded, key = { "ra-${it.id}" }) { work ->
                            ReadCard(work = work, onClick = { onOpenWork(work.id) })
                        }
                    }
                }
            }
        }
    }
}

/** Read library index tiles. */
@Composable
fun ReadLibrariesScreen(
    onOpenLibrary: (Long) -> Unit,
    viewModel: ReadLibrariesViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val tv = LocalIsTelevision.current
    when {
        state.loading && state.libraries.isEmpty() -> LoadingState("Loading libraries…")
        state.error != null && state.libraries.isEmpty() -> ErrorState(
            message = state.error.orEmpty(),
            onRetry = { viewModel.load() },
            title = "Couldn't load libraries",
        )
        state.libraries.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Read libraries", subtitle = "Manga, novels and books available to your account")
            EmptyState(
                title = "No Read libraries yet",
                message = "An administrator can add a Read library from the admin dashboard (or configuration).",
                icon = Icons.Rounded.Book,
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
                PageHeading(title = "Read libraries", subtitle = "Manga, novels and books available to your account")
            }
            items(state.libraries, key = { it.id }) { library ->
                LibraryTile(
                    library = library,
                    onClick = { onOpenLibrary(library.id) },
                    icon = Icons.Rounded.Book,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

/** Read library browser with Web-parity tabs: Works | Series | Tags & Filters | Unread. */
@Composable
fun ReadLibraryScreen(
    onOpenWork: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onBack: () -> Unit,
    viewModel: ReadLibraryViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val gridState = rememberLazyGridState()
    val page = state.page
    val shouldLoadMore by remember(gridState) {
        derivedStateOf {
            val total = gridState.layoutInfo.totalItemsCount
            val lastVisible = gridState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            total > 0 && lastVisible >= total - 8
        }
    }
    LaunchedEffect(state.tab, shouldLoadMore, page.loadingMore, page.loading, page.nextCursor) {
        if ((state.tab == ReadLibraryTab.Works || state.tab == ReadLibraryTab.Unread) && shouldLoadMore && page.canLoadMore) {
            viewModel.loadMore()
        }
    }

    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(
            title = state.library?.name ?: "Library",
            subtitle = state.library?.let { lib ->
                "${lib.kind.label} · ${lib.entryCount ?: page.items.size} works"
            },
            onBack = onBack,
        )
        PrimaryScrollableTabRow(
            selectedTabIndex = state.tab.ordinal,
            edgePadding = 16.dp,
        ) {
            ReadLibraryTab.entries.forEach { tab ->
                Tab(
                    selected = state.tab == tab,
                    onClick = { viewModel.selectTab(tab) },
                    text = { Text(tab.label, maxLines = 1) },
                )
            }
        }

        when (state.tab) {
            ReadLibraryTab.Filters -> ReadFiltersTab(state = state, viewModel = viewModel)

            ReadLibraryTab.Series -> {
                when {
                    state.seriesLoading && state.series.isEmpty() -> LoadingState("Loading series…")
                    state.seriesError != null && state.series.isEmpty() -> ErrorState(
                        message = state.seriesError.orEmpty(),
                        onRetry = viewModel::loadSeries,
                        title = "Couldn't load series",
                    )
                    state.series.isEmpty() -> EmptyState(
                        title = "No series in this library yet",
                        message = "Works that belong to a series appear here together. Standalone works are under Works.",
                        icon = Icons.Rounded.Book,
                        actionLabel = "Browse works",
                        onAction = { viewModel.selectTab(ReadLibraryTab.Works) },
                    )
                    else -> LazyVerticalGrid(
                        columns = GridCells.Adaptive(minSize = 140.dp),
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 28.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        items(state.series, key = { "series-${it.id}" }) { series ->
                            ReadSeriesGridCard(
                                series = series,
                                onClick = { onOpenSeries(series.id) },
                            )
                        }
                    }
                }
            }

            ReadLibraryTab.Works, ReadLibraryTab.Unread -> {
                when {
                    page.loading && page.items.isEmpty() && page.error == null -> LoadingState("Loading library…")
                    page.error != null && page.items.isEmpty() -> ErrorState(
                        message = page.error.orEmpty(),
                        onRetry = viewModel::reload,
                        title = "Couldn't load this library",
                    )
                    else -> LazyVerticalGrid(
                        columns = GridCells.Adaptive(minSize = 140.dp),
                        state = gridState,
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 28.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        item(span = { GridItemSpan(maxLineSpan) }) {
                            ReadSortToolbar(state = state, viewModel = viewModel)
                        }
                        if (page.items.isEmpty() && !page.loading) {
                            item(span = { GridItemSpan(maxLineSpan) }) {
                                EmptyState(
                                    title = if (state.tab == ReadLibraryTab.Unread) "No unread works" else "No works match these filters",
                                    message = if (state.tab == ReadLibraryTab.Unread) {
                                        "Everything here has been read, or clear active filters."
                                    } else {
                                        "Try a different search or clear the active filters."
                                    },
                                    icon = Icons.Rounded.Book,
                                    actionLabel = if (state.hasActiveFilters) "Clear filters" else null,
                                    onAction = if (state.hasActiveFilters) viewModel::clearFilters else null,
                                )
                            }
                        }
                        items(page.items, key = { it.id }) { work ->
                            ReadCard(
                                work = work,
                                onClick = { onOpenWork(work.id) },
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
        }
    }
}

@Composable
private fun ReadSeriesGridCard(series: ReadSeriesSummary, onClick: () -> Unit) {
    val cardShape = RoundedCornerShape(topStart = 14.dp, topEnd = 14.dp, bottomStart = 6.dp, bottomEnd = 6.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(cardShape)
            .clickable(role = Role.Button, onClick = onClick),
    ) {
        Box(modifier = Modifier.fillMaxWidth().aspectRatio(2f / 3f).clip(RoundedCornerShape(14.dp))) {
            ArtworkImage(
                path = series.coverUrl,
                contentDescription = series.title,
                seed = series.paletteSeed,
                modifier = Modifier.fillMaxSize(),
                cornerRadius = 14.dp,
            )
            if (series.workCount > 0) {
                val volLabel = "${series.workCount} ${if (series.workCount == 1L) "vol" else "vols"}"
                StatusChip(text = volLabel, modifier = Modifier.align(Alignment.TopStart).padding(6.dp))
            }
            if (series.progressPct > 0.0) {
                CardProgressBar(progressPct = series.progressPct, modifier = Modifier.align(Alignment.BottomCenter))
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = series.title.ifBlank { "Series" },
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        val meta = listOfNotNull(
            "${series.workCount} ${if (series.workCount == 1L) "work" else "works"}",
            series.year?.toString(),
        ).joinToString(" · ")
        Text(
            text = meta,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(6.dp))
    }
}

@Composable
private fun ReadSortToolbar(state: ReadLibraryUiState, viewModel: ReadLibraryViewModel) {
    val sortOptions = listOf("title" to "Title", "year" to "Year", "added" to "Added", "author" to "Author")
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            items(sortOptions) { (value, label) ->
                val selected = state.sort == value
                FilterChip(
                    selected = selected,
                    onClick = { viewModel.selectSort(value) },
                    label = { Text(if (selected) "$label ${if (state.order == "asc") "↑" else "↓"}" else label) },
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
        if (state.hasActiveFilters) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                val active = listOfNotNull(
                    state.tag?.let { "#$it" },
                    state.author,
                    state.kind,
                    state.queryText.trim().takeIf { it.isNotBlank() },
                ).joinToString(" · ")
                Text(
                    text = "Filtered: $active",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = viewModel::clearFilters) { Text("Clear") }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ReadFiltersTab(state: ReadLibraryUiState, viewModel: ReadLibraryViewModel) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            OutlinedTextField(
                value = state.queryText,
                onValueChange = viewModel::onQueryChange,
                placeholder = { Text("Filter this library — @tag, !@tag") },
                singleLine = true,
                leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
                trailingIcon = {
                    IconButton(onClick = {
                        viewModel.submitQuery()
                        viewModel.selectTab(ReadLibraryTab.Works)
                    }) {
                        Icon(Icons.Rounded.Search, contentDescription = "Apply search")
                    }
                },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = {
                    viewModel.submitQuery()
                    viewModel.selectTab(ReadLibraryTab.Works)
                }),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (state.facets.tags.isNotEmpty()) {
            item {
                Text("Tags", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            }
            item {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    state.facets.tags.take(40).forEach { tag ->
                        FilterChip(
                            selected = state.tag == tag,
                            onClick = { viewModel.toggleTag(tag) },
                            label = { Text("#$tag") },
                            leadingIcon = if (state.tag == tag) {
                                { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                            } else {
                                null
                            },
                        )
                    }
                }
            }
        }
        if (state.facets.authors.isNotEmpty()) {
            item {
                Text("Authors", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            }
            item {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    state.facets.authors.take(24).forEach { author ->
                        FilterChip(
                            selected = state.author == author,
                            onClick = { viewModel.toggleAuthor(author) },
                            label = { Text(author, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        )
                    }
                }
            }
        }
        if (state.facets.kinds.isNotEmpty()) {
            item {
                Text("Format", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            }
            item {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    state.facets.kinds.forEach { kind ->
                        FilterChip(
                            selected = state.kind == kind,
                            onClick = { viewModel.toggleKind(kind) },
                            label = { Text(kind.replaceFirstChar { c -> c.uppercase() }) },
                        )
                    }
                }
            }
        }
        item {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button(
                    onClick = { viewModel.selectTab(ReadLibraryTab.Works) },
                    modifier = Modifier.weight(1f),
                ) {
                    Text("View works")
                }
                if (state.hasActiveFilters) {
                    OutlinedButton(onClick = viewModel::clearFilters) {
                        Text("Clear")
                    }
                }
            }
        }
    }
}
