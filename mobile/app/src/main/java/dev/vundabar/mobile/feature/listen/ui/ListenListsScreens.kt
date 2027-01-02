package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.History
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.PaginationFooter
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatDuration

/**
 * Liked Music: liked tracks newest first with keyset pagination. Tapping a row
 * plays the loaded liked queue; unliking removes the row after the server
 * confirms the toggle.
 */
@Composable
fun ListenLikesScreen(
    player: ListenPlayerViewModel,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    viewModel: ListenLikesViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val listState = rememberLazyListState()
    val page = state.page

    AutoLoadMoreListEffect(
        listState = listState,
        page = page,
        prefetchThreshold = 6,
        onLoadMore = viewModel::loadMore,
    )

    val title = "Liked Music"
    val countLabel = "${page.items.size} track${if (page.items.size == 1) "" else "s"}"
    val banner = actions.notice?.takeIf { it.isNotBlank() } ?: state.actionError
    when {
        page.loading && page.items.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = title, subtitle = "Liked tracks across your libraries", onBack = onBack)
            LoadingState("Loading liked tracks…")
        }
        page.error != null && page.items.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = title, subtitle = "Liked tracks across your libraries", onBack = onBack)
            ErrorState(
                message = page.error,
                onRetry = { viewModel.load(reset = true) },
                title = "Couldn't load liked tracks",
            )
        }
        else -> WideContent(maxWidth = 840.dp) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                item(key = "heading") {
                    PageHeading(
                        title = title,
                        subtitle = if (page.items.isEmpty()) "Liked tracks across your libraries" else countLabel,
                        onBack = onBack,
                    )
                }
                if (!banner.isNullOrBlank()) {
                    item(key = "banner") {
                        ErrorBanner(
                            message = banner,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                        )
                    }
                }
                if (page.items.isEmpty()) {
                    item(key = "empty") {
                        EmptyState(
                            title = "No liked tracks yet",
                            message = "Tap the heart on any track to keep it here for quick listening.",
                            icon = Icons.Rounded.Favorite,
                        )
                    }
                } else {
                    itemsIndexed(page.items, key = { _, track -> "liked-${track.id}" }) { index, track ->
                        ListenTrackRow(
                            track = track,
                            subtitle = listenTrackSubtitle(track),
                            onClick = { actions.play(page.items, index, "Liked") },
                            onToggleLike = { viewModel.toggleLike(track) },
                            isCurrent = nowPlaying.isCurrent(track.id),
                            isPlaying = nowPlaying.isPlaying,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
                        )
                    }
                    item(key = "footer") {
                        PaginationFooter(
                            page = page,
                            endLabel = "End of liked tracks",
                            onLoadMore = viewModel::loadMore,
                        )
                    }
                }
            }
        }
    }
}

/**
 * Listen History: play-history entries newest first, showing completion and
 * relative play time. Tapping a row replays the loaded history as a queue.
 */
@Composable
fun ListenHistoryScreen(
    player: ListenPlayerViewModel,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    viewModel: ListenHistoryViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val listState = rememberLazyListState()
    val page = state.page

    AutoLoadMoreListEffect(
        listState = listState,
        page = page,
        prefetchThreshold = 6,
        onLoadMore = viewModel::loadMore,
    )

    val title = "Listen History"
    val countLabel = "${page.items.size} play${if (page.items.size == 1) "" else "s"}"
    val banner = actions.notice?.takeIf { it.isNotBlank() } ?: state.actionError
    when {
        page.loading && page.items.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = title, subtitle = "Recently played tracks", onBack = onBack)
            LoadingState("Loading history…")
        }
        page.error != null && page.items.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = title, subtitle = "Recently played tracks", onBack = onBack)
            ErrorState(
                message = page.error,
                onRetry = { viewModel.load(reset = true) },
                title = "Couldn't load history",
            )
        }
        else -> WideContent(maxWidth = 840.dp) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                item(key = "heading") {
                    PageHeading(
                        title = title,
                        subtitle = if (page.items.isEmpty()) "Recently played tracks" else countLabel,
                        onBack = onBack,
                    )
                }
                if (!banner.isNullOrBlank()) {
                    item(key = "banner") {
                        ErrorBanner(
                            message = banner,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                        )
                    }
                }
                if (page.items.isEmpty()) {
                    item(key = "empty") {
                        EmptyState(
                            title = "Nothing played yet",
                            message = "Tracks you listen to appear here with their playback progress and completion.",
                            icon = Icons.Rounded.History,
                        )
                    }
                } else {
                    itemsIndexed(
                        page.items,
                        key = { index, item -> "history-${item.track.id}-$index" },
                    ) { index, item ->
                        ListenTrackRow(
                            track = item.track,
                            subtitle = listenHistorySubtitle(item),
                            trailingText = formatDuration(item.durationMs.takeIf { it > 0L } ?: item.track.durationMs),
                            onClick = {
                                actions.play(listenHistoryTracks(page.items), index, "History")
                            },
                            onToggleLike = { viewModel.toggleLike(item.track) },
                            isCurrent = nowPlaying.isCurrent(item.track.id),
                            isPlaying = nowPlaying.isPlaying,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
                        )
                    }
                    item(key = "footer") {
                        PaginationFooter(
                            page = page,
                            endLabel = "End of history",
                            onLoadMore = viewModel::loadMore,
                        )
                    }
                }
            }
        }
    }
}

/**
 * Playlists destination: the server Listen API does not expose playlist
 * collections yet, so this is an honest M3 empty state that routes to Likes
 * and History instead of a placeholder screen.
 */
@Composable
fun ListenListsScreen(
    onOpenLikes: () -> Unit,
    onOpenHistory: () -> Unit,
    onBack: () -> Unit,
) {
    BackHandler(onBack = onBack)
    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(title = "Playlists", onBack = onBack)
        EmptyState(
            title = "Playlists aren't available yet",
            message = "The server doesn't expose Listen playlist collections yet. Your liked tracks and play history are ready in the meantime.",
            icon = Icons.AutoMirrored.Rounded.QueueMusic,
            actionLabel = "Open Liked Music",
            onAction = onOpenLikes,
        )
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(
                onClick = onOpenHistory,
                modifier = Modifier.focusHighlight(CircleShape),
            ) {
                Text(
                    text = "Open Listen History",
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }
    }
}
