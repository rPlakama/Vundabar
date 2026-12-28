package dev.vundabar.mobile.feature.read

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
import dev.vundabar.mobile.ui.components.ReadCard
import dev.vundabar.mobile.ui.components.SpaceCollectionDetail
import dev.vundabar.mobile.ui.components.SpaceCollectionsList
import dev.vundabar.mobile.ui.components.SpaceFavoritesGrid
import dev.vundabar.mobile.ui.components.SpaceListStatePane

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

    SpaceListStatePane(
        title = title,
        loading = state.loading,
        error = state.error,
        onBack = onBack,
        onRetry = { viewModel.load(mode, collectionId) },
    ) {
        when (mode) {
            ReadListMode.COLLECTIONS -> SpaceCollectionsList(
                title = title,
                subtitle = "Ordered collections of works and series",
                emptyMessage = "Create a collection here, or add a work from its detail screen.",
                collections = state.collections,
                busy = state.busy,
                actionError = state.actionError,
                message = state.message,
                onBack = onBack,
                onOpenCollection = onOpenCollection,
                onCreate = viewModel::createCollection,
                onDelete = viewModel::deleteCollection,
            )
            ReadListMode.COLLECTION -> SpaceCollectionDetail(
                title = title,
                entries = state.collectionDetail?.entries.orEmpty(),
                seriesRoutePrefix = "/read/series/",
                emptyMessage = "Open a work and use “Add to collection” to populate it.",
                actionError = state.actionError,
                onBack = onBack,
                onOpenEntry = onOpenWork,
                onOpenSeries = onOpenSeries,
                onRemove = { entryId -> collectionId?.let { viewModel.removeFromCollection(it, entryId) } },
            )
            else -> SpaceFavoritesGrid(
                title = title,
                countLabel = "${state.works.size} work${if (state.works.size == 1) "" else "s"}",
                items = state.works,
                key = { it.id },
                actionError = state.actionError,
                emptyTitle = if (mode == ReadListMode.LIKES) "No liked works yet" else "Nothing read yet",
                emptyMessage = if (mode == ReadListMode.LIKES) {
                    "Tap Like on a work's detail screen to keep it here."
                } else {
                    "Works you open in the reader appear here with your progress."
                },
                emptyIcon = if (mode == ReadListMode.LIKES) Icons.Rounded.Favorite else Icons.Rounded.History,
                onBack = onBack,
            ) { work ->
                ReadCard(work = work, onClick = { onOpenWork(work.id) }, modifier = Modifier.fillMaxWidth())
            }
        }
    }
}
