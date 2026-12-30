package dev.vundabar.mobile.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.PagedUiState

/**
 * Triggers [onLoadMore] once the user scrolls within [prefetchThreshold] items
 * of the end of [gridState]. Guards on `page.error == null` so a failed page
 * never spins into an automatic retry storm.
 */
@Composable
fun <T> AutoLoadMoreEffect(
    gridState: LazyGridState,
    page: PagedUiState<T>,
    enabled: Boolean = true,
    prefetchThreshold: Int = 8,
    onLoadMore: () -> Unit,
) {
    val currentOnLoadMore by rememberUpdatedState(onLoadMore)
    val shouldLoadMore by remember(gridState, prefetchThreshold) {
        derivedStateOf {
            val total = gridState.layoutInfo.totalItemsCount
            val lastVisible = gridState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            total > 0 && lastVisible >= total - prefetchThreshold
        }
    }
    LaunchedEffect(enabled, shouldLoadMore, page.loadingMore, page.loading, page.nextCursor, page.error) {
        if (enabled && shouldLoadMore && page.canLoadMore && page.error == null) {
            currentOnLoadMore()
        }
    }
}

/** Shared keyset pagination footer with loading spinner, error retry, manual Load more, and end label. */
@Composable
fun <T> PaginationFooter(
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
