package dev.vundabar.mobile.feature.read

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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Book
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LibraryTile
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.ReadCard
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.components.Shelf

/** Isolated Read Home: library tiles, Continue Reading and Recently Added shelves. */
@Composable
fun ReadHomeScreen(
    onOpenWork: (Long) -> Unit,
    onOpenLibrary: (Long) -> Unit,
    onOpenLibraries: () -> Unit,
    onOpenSearch: () -> Unit,
    viewModel: ReadHomeViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    when {
        state.loading && state.home == null -> LoadingState("Loading Read Home…")
        state.error != null && state.home == null -> ErrorState(
            message = state.error.orEmpty(),
            onRetry = viewModel::load,
            title = "Couldn't load Read Home",
        )
        else -> {
            val home = state.home ?: return
            val allEmpty = home.continueReading.isEmpty() && home.recentlyAdded.isEmpty() && home.libraries.isEmpty()
            if (allEmpty) {
                EmptyState(
                    title = "Your Read space is empty",
                    message = "Scan a Read library (manga, novels or books) from the admin dashboard, or import a work through AO3.",
                    icon = Icons.Rounded.Book,
                    actionLabel = "Search",
                    onAction = onOpenSearch,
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
                        title = "Libraries",
                        itemCount = home.libraries.size,
                        seeAllLabel = "All libraries",
                        onSeeAll = onOpenLibraries,
                    ) {
                        items(home.libraries, key = { "lib-${it.id}" }) { library ->
                            LibraryTile(
                                library = library,
                                onClick = { onOpenLibrary(library.id) },
                                icon = Icons.Rounded.Book,
                            )
                        }
                    }
                }
                item {
                    Shelf(
                        title = "Continue Reading",
                        itemCount = home.continueReading.size,
                        seeAllLabel = "History",
                        onSeeAll = onOpenLibraries,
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
            onRetry = viewModel::load,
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

/** Read library works grid with facets, `@tag`/`!@tag` search text, sort and paging. */
@Composable
fun ReadLibraryScreen(
    onOpenWork: (Long) -> Unit,
    onBack: () -> Unit,
    viewModel: ReadLibraryViewModel = hiltViewModel(),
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
            columns = GridCells.Adaptive(minSize = 140.dp),
            state = gridState,
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                PageHeading(
                    title = state.library?.name ?: "Library",
                    subtitle = state.library?.let { lib ->
                        "${lib.kind.label} · ${lib.entryCount ?: page.items.size} works"
                    },
                    onBack = onBack,
                )
            }
            item(span = { GridItemSpan(maxLineSpan) }) { ReadFilterHeader(state, viewModel) }
            if (page.items.isEmpty() && !page.loading) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    EmptyState(
                        title = "No works match these filters",
                        message = "Try a different search or clear the active filters.",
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

@Composable
private fun ReadFilterHeader(state: ReadLibraryUiState, viewModel: ReadLibraryViewModel) {
    val sortOptions = listOf("title" to "Title", "year" to "Year", "added" to "Added", "author" to "Author")
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        OutlinedTextField(
            value = state.queryText,
            onValueChange = viewModel::onQueryChange,
            placeholder = { Text("Search this library — @tag, !@tag") },
            singleLine = true,
            leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
            trailingIcon = {
                IconButton(onClick = viewModel::submitQuery) {
                    Icon(Icons.Rounded.Search, contentDescription = "Search library")
                }
            },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { viewModel.submitQuery() }),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
        )
        LazyRow(
            contentPadding = PaddingValues(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                FilterChip(
                    selected = state.unread,
                    onClick = viewModel::toggleUnread,
                    label = { Text("Unread") },
                    leadingIcon = if (state.unread) {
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
        val tags = state.facets.tags
        if (tags.isNotEmpty()) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(tags.take(16)) { tag ->
                    FilterChip(
                        selected = state.tag == tag,
                        onClick = { viewModel.toggleTag(tag) },
                        label = { Text("#$tag") },
                    )
                }
            }
        }
        val authors = state.facets.authors
        if (authors.isNotEmpty()) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(authors.take(12)) { author ->
                    FilterChip(
                        selected = state.author == author,
                        onClick = { viewModel.toggleAuthor(author) },
                        label = { Text(author, maxLines = 1) },
                    )
                }
            }
        }
        val kinds = state.facets.kinds
        if (kinds.isNotEmpty()) {
            LazyRow(
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(kinds) { kind ->
                    FilterChip(
                        selected = state.kind == kind,
                        onClick = { viewModel.toggleKind(kind) },
                        label = { Text(kind.replaceFirstChar { c -> c.uppercase() }) },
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
