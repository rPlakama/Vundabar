package dev.vundabar.mobile.feature.read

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
import dev.vundabar.mobile.ui.components.ReadCard
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/** Read Likes / History / Collections / Collection detail screens. */
@Composable
fun ReadListsScreen(
    mode: ReadListMode,
    collectionId: Long?,
    onBack: () -> Unit,
    onOpenWork: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenCollection: (Long) -> Unit,
    viewModel: ReadListsViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    LaunchedEffect(mode, collectionId) { viewModel.load(mode, collectionId) }

    val title = when (mode) {
        ReadListMode.LIKES -> "Read Likes"
        ReadListMode.HISTORY -> "Read History"
        ReadListMode.COLLECTIONS -> "Collections"
        ReadListMode.COLLECTION -> state.collectionDetail?.collection?.name ?: "Collection"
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
        mode == ReadListMode.COLLECTIONS -> ReadCollectionsList(
            state = state,
            title = title,
            onBack = onBack,
            onOpenCollection = onOpenCollection,
            onCreate = viewModel::createCollection,
            onDelete = viewModel::deleteCollection,
        )
        mode == ReadListMode.COLLECTION -> ReadCollectionDetail(
            state = state,
            title = title,
            onBack = onBack,
            onOpenWork = onOpenWork,
            onOpenSeries = onOpenSeries,
            onRemove = { entryId -> collectionId?.let { viewModel.removeFromCollection(it, entryId) } },
        )
        else -> ReadFavoritesGrid(state, mode, title, onBack, onOpenWork)
    }
    }
}

@Composable
private fun ReadFavoritesGrid(
    state: ReadListsUiState,
    mode: ReadListMode,
    title: String,
    onBack: () -> Unit,
    onOpenWork: (Long) -> Unit,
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
            PageHeading(
                title = title,
                subtitle = "${state.works.size} work${if (state.works.size == 1) "" else "s"}",
                onBack = onBack,
            )
        }
        if (state.works.isEmpty()) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                EmptyState(
                    title = if (mode == ReadListMode.LIKES) "No liked works yet" else "Nothing read yet",
                    message = if (mode == ReadListMode.LIKES) {
                        "Tap Like on a work's detail screen to keep it here."
                    } else {
                        "Works you open in the reader appear here with your progress."
                    },
                    icon = if (mode == ReadListMode.LIKES) Icons.Rounded.Favorite else Icons.Rounded.History,
                )
            }
        }
        items(state.works, key = { it.id }) { work ->
            ReadCard(work = work, onClick = { onOpenWork(work.id) }, modifier = Modifier.fillMaxWidth())
        }
    }
}

@Composable
private fun ReadCollectionsList(
    state: ReadListsUiState,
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
        item { PageHeading(title = title, subtitle = "Ordered collections of works and series", onBack = onBack) }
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
                    message = "Create a collection here, or add a work from its detail screen.",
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
private fun ReadCollectionDetail(
    state: ReadListsUiState,
    title: String,
    onBack: () -> Unit,
    onOpenWork: (Long) -> Unit,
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
                    message = "Open a work and use “Add to collection” to populate it.",
                    icon = Icons.Rounded.Collections,
                )
            }
        }
        items(entries, key = { "${it.space}-${it.entryId}" }) { entry ->
            val isSeries = entry.route.startsWith("/read/series/")
            ListThumbRow(
                title = entry.title,
                subtitle = buildString {
                    entry.subtitle?.takeIf { it.isNotBlank() }?.let { append(it) }
                    entry.year?.let { if (isNotEmpty()) append(" · "); append(it) }
                },
                artworkPath = null,
                seed = entry.paletteSeed,
                onClick = { if (isSeries) onOpenSeries(entry.entryId) else onOpenWork(entry.entryId) },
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
