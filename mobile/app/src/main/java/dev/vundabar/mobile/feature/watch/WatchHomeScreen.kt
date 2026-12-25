package dev.vundabar.mobile.feature.watch

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.VideoLibrary
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LibraryTile
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.Shelf
import dev.vundabar.mobile.ui.components.WatchCard

/**
 * Isolated Watch Home: library tiles, Continue Watching, Next Up and Recently
 * Added shelves. Reached from the Watch space switcher; never mixes Read data.
 */
@Composable
fun WatchHomeScreen(
    onOpenItem: (Long) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenLibrary: (Long) -> Unit,
    onOpenLibraries: () -> Unit,
    onOpenHistory: () -> Unit,
    viewModel: WatchHomeViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    when {
        state.loading && state.home == null -> LoadingState("Loading Watch Home…")
        state.error != null && state.home == null -> ErrorState(
            message = state.error.orEmpty(),
            onRetry = viewModel::load,
            title = "Couldn't load Watch Home",
        )
        else -> {
            val home = state.home ?: return
            val allEmpty = home.continueWatching.isEmpty() && home.nextUp.isEmpty() &&
                home.recentlyAdded.isEmpty() && home.libraries.isEmpty()
            if (allEmpty) {
                EmptyState(
                    title = "Your Watch space is empty",
                    message = "Scan a Watch library from the admin dashboard, or check that your account has access to a library.",
                    icon = Icons.Rounded.VideoLibrary,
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
                        title = "Watch",
                        subtitle = "Films, series and anime across your libraries",
                    )
                }
                if (state.error != null) {
                    item {
                        Text(
                            text = state.error.orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.padding(horizontal = 16.dp),
                        )
                    }
                }
                item {
                    Shelf(
                        title = "Libraries",
                        itemCount = home.libraries.size,
                        seeAllLabel = "All libraries",
                        onSeeAll = onOpenLibraries,
                    ) {
                        items(home.libraries, key = { "lib-${it.id}" }) { library ->
                            LibraryTile(library = library, onClick = { onOpenLibrary(library.id) })
                        }
                    }
                }
                item {
                    Shelf(
                        title = "Continue Watching",
                        itemCount = home.continueWatching.size,
                        seeAllLabel = "History",
                        onSeeAll = onOpenHistory,
                    ) {
                        items(home.continueWatching, key = { "cw-${it.id}" }) { item ->
                            WatchCard(item = item, onClick = { onOpenItem(item.id) })
                        }
                    }
                }
                item {
                    Shelf(
                        title = "Next Up",
                        itemCount = home.nextUp.size,
                        seeAllLabel = "History",
                        onSeeAll = onOpenHistory,
                    ) {
                        items(home.nextUp, key = { "nu-${it.id}" }) { item ->
                            WatchCard(item = item, onClick = { onOpenItem(item.id) })
                        }
                    }
                }
                home.libraryShelves.forEach { shelf ->
                    if (shelf.items.isNotEmpty()) {
                        item(key = "lib-shelf-${shelf.library.id}") {
                            Shelf(
                                title = shelf.library.name,
                                itemCount = shelf.items.size,
                                seeAllLabel = "Open",
                                onSeeAll = { onOpenLibrary(shelf.library.id) },
                                onTitleClick = { onOpenLibrary(shelf.library.id) },
                            ) {
                                items(shelf.items, key = { "ls-${shelf.library.id}-${it.id}" }) { item ->
                                    WatchCard(item = item, onClick = { onOpenItem(item.id) })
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
                        items(home.recentlyAdded, key = { "ra-${it.id}" }) { item ->
                            WatchCard(item = item, onClick = { onOpenItem(item.id) })
                        }
                    }
                }
            }
        }
    }
}
