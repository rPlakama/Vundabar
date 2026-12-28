package dev.vundabar.mobile.feature.watch

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.History
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.SpaceCollectionDetail
import dev.vundabar.mobile.ui.components.SpaceCollectionsList
import dev.vundabar.mobile.ui.components.SpaceFavoritesGrid
import dev.vundabar.mobile.ui.components.SpaceListStatePane
import dev.vundabar.mobile.ui.components.WatchCard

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

    SpaceListStatePane(
        title = title,
        loading = state.loading,
        error = state.error,
        onBack = onBack,
        onRetry = { viewModel.load(mode, collectionId) },
    ) {
        when (mode) {
            WatchListMode.COLLECTIONS -> SpaceCollectionsList(
                title = title,
                subtitle = "Ordered lists of films, episodes and series",
                emptyMessage = "Create a collection here, or add a title to a collection from its detail screen.",
                collections = state.collections,
                busy = state.busy,
                actionError = state.actionError,
                message = state.message,
                onBack = onBack,
                onOpenCollection = onOpenCollection,
                onCreate = viewModel::createCollection,
                onDelete = viewModel::deleteCollection,
            )
            WatchListMode.COLLECTION -> SpaceCollectionDetail(
                title = title,
                entries = state.collectionDetail?.entries.orEmpty(),
                seriesRoutePrefix = "/watch/series/",
                emptyMessage = "Open a film or series and use “Add to collection” to populate it.",
                actionError = state.actionError,
                onBack = onBack,
                onOpenEntry = onOpenItem,
                onOpenSeries = onOpenSeries,
                onRemove = { entryId -> collectionId?.let { viewModel.removeFromCollection(it, entryId) } },
            )
            else -> SpaceFavoritesGrid(
                title = if (mode == WatchListMode.LIKES) "Watch Likes" else "Watch History",
                countLabel = "${state.items.size} title${if (state.items.size == 1) "" else "s"}",
                items = state.items,
                key = { it.id },
                actionError = state.actionError,
                emptyTitle = if (mode == WatchListMode.LIKES) "No favorites yet" else "Nothing watched yet",
                emptyMessage = if (mode == WatchListMode.LIKES) {
                    "Tap the heart on a film or episode to keep it here."
                } else {
                    "Titles you start watching appear here with their progress."
                },
                emptyIcon = if (mode == WatchListMode.LIKES) Icons.Rounded.Favorite else Icons.Rounded.History,
                onBack = onBack,
            ) { item ->
                WatchCard(item = item, onClick = { onOpenItem(item.id) }, modifier = Modifier.fillMaxWidth())
            }
        }
    }
}
