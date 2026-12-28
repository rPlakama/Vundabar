package dev.vundabar.mobile.ui.components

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
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.dto.CollectionDto
import dev.vundabar.mobile.core.network.dto.CollectionEntryDto
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/** Shared loading / error wrapper for Watch and Read list destinations. */
@Composable
fun SpaceListStatePane(
    title: String,
    loading: Boolean,
    error: String?,
    onBack: () -> Unit,
    onRetry: () -> Unit,
    content: @Composable () -> Unit,
) {
    WideContent(maxWidth = 960.dp) {
        when {
            loading -> Column(modifier = Modifier.fillMaxSize()) {
                PageHeading(title = title, onBack = onBack)
                LoadingState("Loading…")
            }
            error != null -> Column(modifier = Modifier.fillMaxSize()) {
                PageHeading(title = title, onBack = onBack)
                ErrorState(message = error, onRetry = onRetry)
            }
            else -> content()
        }
    }
}

/** Shared Likes/History poster grid used by both Watch and Read spaces. */
@Composable
fun <T> SpaceFavoritesGrid(
    title: String,
    countLabel: String,
    items: List<T>,
    key: (T) -> Any,
    actionError: String?,
    emptyTitle: String,
    emptyMessage: String,
    emptyIcon: ImageVector,
    onBack: () -> Unit,
    itemContent: @Composable (T) -> Unit,
) {
    val tv = LocalIsTelevision.current
    LazyVerticalGrid(
        columns = GridCells.Adaptive(minSize = if (tv) 160.dp else 140.dp),
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            PageHeading(title = title, subtitle = countLabel, onBack = onBack)
        }
        if (actionError != null) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                ErrorBanner(message = actionError, modifier = Modifier.padding(horizontal = 16.dp))
            }
        }
        if (items.isEmpty()) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                EmptyState(title = emptyTitle, message = emptyMessage, icon = emptyIcon)
            }
        }
        items(items, key = key) { entry -> itemContent(entry) }
    }
}

/** Shared Collections index list with inline create input and delete buttons. */
@Composable
fun SpaceCollectionsList(
    title: String,
    subtitle: String,
    emptyMessage: String,
    collections: List<CollectionDto>,
    busy: Boolean,
    actionError: String?,
    message: String?,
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
        item { PageHeading(title = title, subtitle = subtitle, onBack = onBack) }
        if (actionError != null) {
            item { ErrorBanner(message = actionError, modifier = Modifier.padding(horizontal = 16.dp)) }
        }
        if (message != null) {
            item {
                MessageBanner(message = message, modifier = Modifier.padding(horizontal = 16.dp))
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
                    enabled = newName.isNotBlank() && !busy,
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(4.dp))
                    Text("Create")
                }
            }
        }
        if (collections.isEmpty()) {
            item {
                EmptyState(
                    title = "No collections yet",
                    message = emptyMessage,
                    icon = Icons.Rounded.Collections,
                )
            }
        }
        items(collections, key = { it.id }) { collection ->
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
                    IconButton(onClick = { onDelete(collection.id) }, enabled = !busy) {
                        Icon(Icons.Rounded.Delete, contentDescription = "Delete ${collection.name}")
                    }
                }
            }
        }
    }
}

/** Shared Collection detail list with entry routing and remove buttons. */
@Composable
fun SpaceCollectionDetail(
    title: String,
    entries: List<CollectionEntryDto>,
    seriesRoutePrefix: String,
    emptyMessage: String,
    actionError: String?,
    onBack: () -> Unit,
    onOpenEntry: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onRemove: (Long) -> Unit,
) {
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
        if (actionError != null) {
            item { ErrorBanner(message = actionError, modifier = Modifier.padding(horizontal = 16.dp)) }
        }
        if (entries.isEmpty()) {
            item {
                EmptyState(
                    title = "This collection is empty",
                    message = emptyMessage,
                    icon = Icons.Rounded.Collections,
                )
            }
        }
        items(entries, key = { "${it.space}-${it.entryId}" }) { entry ->
            val isSeries = entry.route.startsWith(seriesRoutePrefix)
            ListThumbRow(
                title = entry.title,
                subtitle = buildString {
                    entry.subtitle?.takeIf { it.isNotBlank() }?.let { append(it) }
                    entry.year?.let { if (isNotEmpty()) append(" · "); append(it) }
                },
                artworkPath = null,
                seed = entry.paletteSeed,
                onClick = { if (isSeries) onOpenSeries(entry.entryId) else onOpenEntry(entry.entryId) },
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
