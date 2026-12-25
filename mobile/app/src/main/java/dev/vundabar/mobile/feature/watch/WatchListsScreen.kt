package dev.vundabar.mobile.feature.watch

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.History
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.ListThumbRow
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WatchCard
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.components.formatRuntime

/**
 * Watch Likes / History / Collections / Collection detail screens.
 * Collections map resolved entries back to `/watch/item/:id` or
 * `/watch/series/:id` routes.
 */
@Composable
fun WatchListsScreen(
    mode: WatchListMode,
    collectionId: Long?,
    onBack: () -> Unit,
    onOpenItem: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenCollection: (Long) -> Unit,
    viewModel: WatchListsViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    LaunchedEffect(mode, collectionId) { viewModel.load(mode, collectionId) }

    val title = when (mode) {
        WatchListMode.LIKES -> "Likes"
        WatchListMode.HISTORY -> "History"
        WatchListMode.COLLECTIONS -> "Collections"
        WatchListMode.COLLECTION -> state.collectionDetail?.collection?.name ?: "Collection"
    }

    WideContent(maxWidth = 960.dp) {
    when {
        state.loading -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = title, onBack = onBack)
            LoadingState("Loading…")
        }
        state.error != null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = title, onBack = onBack)
            ErrorState(message = state.error.orEmpty(), onRetry = { viewModel.load(mode, collectionId) })
        }
        mode == WatchListMode.COLLECTIONS -> CollectionsList(
            state = state,
            title = title,
            onBack = onBack,
            onOpenCollection = onOpenCollection,
            onCreate = viewModel::createCollection,
            onDelete = viewModel::deleteCollection,
        )
        mode == WatchListMode.COLLECTION -> CollectionDetail(
            state = state,
            title = title,
            onBack = onBack,
            onOpenItem = onOpenItem,
            onOpenSeries = onOpenSeries,
            onRemove = { entryId -> collectionId?.let { viewModel.removeFromCollection(it, entryId) } },
        )
        else -> FavoritesGrid(
            state = state,
            mode = mode,
            onBack = onBack,
            onOpenItem = onOpenItem,
        )
    }
    }
}

@Composable
private fun FavoritesGrid(
    state: WatchListsUiState,
    mode: WatchListMode,
    onBack: () -> Unit,
    onOpenItem: (Long) -> Unit,
) {
    val tv = LocalIsTelevision.current
    val title = if (mode == WatchListMode.LIKES) "Watch Likes" else "Watch History"
    LazyVerticalGrid(
        columns = GridCells.Adaptive(minSize = if (tv) 160.dp else 140.dp),
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            PageHeading(title = title, subtitle = "${state.items.size} title${if (state.items.size == 1) "" else "s"}", onBack = onBack)
        }
        if (state.actionError != null) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                ErrorBanner(message = state.actionError.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp))
            }
        }
        if (state.items.isEmpty()) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                EmptyState(
                    title = if (mode == WatchListMode.LIKES) "No favorites yet" else "Nothing watched yet",
                    message = if (mode == WatchListMode.LIKES) {
                        "Tap the heart on a film or episode to keep it here."
                    } else {
                        "Titles you start watching appear here with their progress."
                    },
                    icon = if (mode == WatchListMode.LIKES) Icons.Rounded.Favorite else Icons.Rounded.History,
                )
            }
        }
        items(state.items, key = { it.id }) { item ->
            WatchCard(item = item, onClick = { onOpenItem(item.id) }, modifier = Modifier.fillMaxWidth())
        }
    }
}

@Composable
private fun CollectionsList(
    state: WatchListsUiState,
    title: String,
    onBack: () -> Unit,
    onOpenCollection: (Long) -> Unit,
    onCreate: (String) -> Unit,
    onDelete: (Long) -> Unit,
) {
    var newName by remember { mutableStateOf("") }
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item { PageHeading(title = title, subtitle = "Ordered lists of films, episodes and series", onBack = onBack) }
        if (state.actionError != null) {
            item { ErrorBanner(message = state.actionError.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
        }
        if (state.message != null) {
            item {
                Surface(
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                ) { Text(state.message.orEmpty(), modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall) }
            }
        }
        item {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(
                    value = newName,
                    onValueChange = { newName = it },
                    label = { Text("New collection") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                Button(
                    onClick = {
                        if (newName.isNotBlank()) {
                            onCreate(newName)
                            newName = ""
                        }
                    },
                    enabled = newName.isNotBlank() && !state.busy,
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(4.dp))
                    Text("Create")
                }
            }
        }
        if (state.collections.isEmpty()) {
            item {
                EmptyState(
                    title = "No collections yet",
                    message = "Create a collection here, or add a title to a collection from its detail screen.",
                    icon = Icons.Rounded.Collections,
                )
            }
        }
        items(state.collections, key = { it.id }) { collection ->
            FocusableSurface(
                onClick = { onOpenCollection(collection.id) },
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            ) {
                Row(modifier = Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.Collections, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                    Spacer(Modifier.width(12.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(collection.name, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        Text(
                            "${collection.entryCount} entr${if (collection.entryCount == 1L) "y" else "ies"}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    IconButton(onClick = { onDelete(collection.id) }, enabled = !state.busy) {
                        Icon(Icons.Rounded.Delete, contentDescription = "Delete ${collection.name}")
                    }
                }
            }
        }
    }
}

@Composable
private fun CollectionDetail(
    state: WatchListsUiState,
    title: String,
    onBack: () -> Unit,
    onOpenItem: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onRemove: (Long) -> Unit,
) {
    val entries = state.collectionDetail?.entries.orEmpty()
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            PageHeading(
                title = title,
                subtitle = "${entries.size} entr${if (entries.size == 1) "y" else "ies"}",
                onBack = onBack,
            )
        }
        if (state.actionError != null) {
            item { ErrorBanner(message = state.actionError.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
        }
        if (entries.isEmpty()) {
            item {
                EmptyState(
                    title = "This collection is empty",
                    message = "Open a film or series and use “Add to collection” to populate it.",
                    icon = Icons.Rounded.Collections,
                )
            }
        }
        items(entries, key = { "${it.space}-${it.entryId}" }) { entry ->
            val isSeries = entry.route.startsWith("/watch/series/")
            ListThumbRow(
                title = entry.title,
                subtitle = buildString {
                    entry.subtitle?.takeIf { it.isNotBlank() }?.let { append(it) }
                    entry.year?.let { if (isNotEmpty()) append(" · "); append(it) }
                },
                artworkPath = null,
                seed = entry.paletteSeed,
                onClick = { if (isSeries) onOpenSeries(entry.entryId) else onOpenItem(entry.entryId) },
                modifier = Modifier.padding(horizontal = 16.dp),
                trailing = {
                    IconButton(onClick = { onRemove(entry.entryId) }) {
                        Icon(Icons.Rounded.Delete, contentDescription = "Remove from collection")
                    }
                },
                leadingBadge = if (isSeries) "Series" else null,
            )
        }
    }
}

@Suppress("unused")
@Composable
private fun RuntimeLabel(ms: Long) {
    StatusChip(text = formatRuntime(ms))
}
