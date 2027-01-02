package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Headphones
import androidx.compose.material.icons.rounded.LibraryMusic
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.Shelf
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/**
 * Listen Home: displays Albums as a responsive adaptive grid by default (1:1
 * parity with Web `home.js` and natural 2D D-pad traversal), with library
 * switcher chips when multiple Listen libraries exist, plus Continue Listening
 * and Recent Songs below.
 */
@Composable
fun ListenHomeScreen(
    player: ListenPlayerViewModel,
    onOpenAlbum: (Long) -> Unit,
    onOpenLibrary: (Long) -> Unit,
    onOpenLibraries: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenNow: () -> Unit,
    viewModel: ListenHomeViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val tv = LocalIsTelevision.current
    val trackTileWidth = if (tv) 160.dp else 136.dp

    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        viewModel.refreshOnResume()
    }

    when {
        state.loading && state.home == null -> LoadingState("Loading Listen Home…")
        state.error != null && state.home == null -> ErrorState(
            message = state.error.orEmpty(),
            onRetry = { viewModel.load() },
            title = "Couldn't load Listen Home",
        )
        else -> {
            val home = state.home ?: return
            val albums = if (state.albums.isNotEmpty() || state.selectedLibraryId != null) {
                state.albums
            } else {
                home.recentAlbums
            }
            val hasMusic = home.continueTracks.isNotEmpty() || albums.isNotEmpty() ||
                home.recentTracks.isNotEmpty()
            val notice = actions.notice ?: state.actionError
            if (!hasMusic && home.libraries.isEmpty()) {
                Column(modifier = Modifier.fillMaxSize()) {
                    PageHeading(title = "Listen", subtitle = "Albums across your music libraries")
                    EmptyState(
                        title = "Your Listen space is empty",
                        message = "Scan a music library from the admin dashboard, or check that your account has access to a library.",
                        icon = Icons.Rounded.Headphones,
                    )
                }
                return
            }
            WideContent(maxWidth = 960.dp) {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(minSize = if (tv) 176.dp else 136.dp),
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 28.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    item(span = { GridItemSpan(maxLineSpan) }, key = "heading") {
                        PageHeading(
                            title = "Listen",
                            subtitle = "Albums across your music libraries",
                        )
                    }
                    if (state.error != null) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "refresh-error") {
                            ErrorBanner(message = state.error.orEmpty())
                        }
                    }
                    if (!notice.isNullOrBlank()) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "notice") {
                            ErrorBanner(message = notice)
                        }
                    }
                    if (home.libraries.size > 1) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "lib-chips") {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                FilterChip(
                                    selected = state.selectedLibraryId == null,
                                    onClick = { viewModel.selectLibrary(null) },
                                    label = { Text("All libraries") },
                                    modifier = Modifier.focusHighlight(CircleShape),
                                )
                                home.libraries.forEach { lib ->
                                    FilterChip(
                                        selected = state.selectedLibraryId == lib.id,
                                        onClick = { viewModel.selectLibrary(lib.id) },
                                        label = { Text(lib.name) },
                                        modifier = Modifier.focusHighlight(CircleShape),
                                    )
                                }
                            }
                        }
                    }
                    item(span = { GridItemSpan(maxLineSpan) }, key = "albums-header") {
                        val heading = state.selectedLibraryId?.let { id ->
                            home.libraries.firstOrNull { it.id == id }?.name
                        } ?: "Albums"
                        SectionHeader(
                            title = heading,
                            subtitle = if (state.loadingAlbums) "Loading…" else "${albums.size} album${if (albums.size == 1) "" else "s"}",
                            actionLabel = "Library",
                            onAction = {
                                val target = state.selectedLibraryId ?: home.libraries.firstOrNull()?.id
                                if (target != null) onOpenLibrary(target) else onOpenLibraries()
                            },
                        )
                    }
                    if (albums.isNotEmpty()) {
                        items(albums, key = { "home-album-${it.id}" }) { album ->
                            ListenAlbumTile(
                                album = album,
                                onClick = { onOpenAlbum(album.id) },
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    } else if (!state.loadingAlbums) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "no-albums") {
                            EmptyState(
                                title = "No albums yet",
                                message = "Run a scan on your music library from the admin dashboard.",
                                icon = Icons.Rounded.LibraryMusic,
                            )
                        }
                    }
                    if (home.continueTracks.isNotEmpty()) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "continue") {
                            Shelf(
                                title = "Continue Listening",
                                itemCount = home.continueTracks.size,
                                seeAllLabel = "History",
                                onSeeAll = onOpenHistory,
                            ) {
                                itemsIndexed(home.continueTracks, key = { _, track -> "home-continue-${track.id}" }) { index, track ->
                                    ListenTrackTile(
                                        track = track,
                                        onClick = { actions.play(home.continueTracks, index, "Continue listening") },
                                        onToggleLike = { viewModel.toggleLike(track) },
                                        isCurrent = nowPlaying.isCurrent(track.id),
                                        isPlaying = nowPlaying.isPlaying,
                                        modifier = Modifier.width(trackTileWidth),
                                    )
                                }
                            }
                        }
                    }
                    if (home.recentTracks.isNotEmpty()) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "recent-tracks-header") {
                            SectionHeader(
                                title = "Recent Songs",
                                subtitle = "${home.recentTracks.size} newest track${if (home.recentTracks.size == 1) "" else "s"}",
                            )
                        }
                        items(
                            count = home.recentTracks.size,
                            span = { GridItemSpan(maxLineSpan) },
                            key = { idx -> "home-track-${home.recentTracks[idx].id}" },
                        ) { index ->
                            val track = home.recentTracks[index]
                            ListenTrackRow(
                                track = track,
                                subtitle = listenTrackSubtitle(track),
                                onClick = { actions.play(home.recentTracks, index, "Recently added") },
                                onToggleLike = { viewModel.toggleLike(track) },
                                isCurrent = nowPlaying.isCurrent(track.id),
                                isPlaying = nowPlaying.isPlaying,
                            )
                        }
                    }
                }
            }
        }
    }
}

/**
 * Listen library index: all accessible music libraries as tonal tiles.
 */
@Composable
fun ListenLibrariesScreen(
    onOpenLibrary: (Long) -> Unit,
    onBack: () -> Unit,
    viewModel: ListenLibrariesViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val tv = LocalIsTelevision.current

    when {
        state.loading && state.libraries.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Music Libraries", onBack = onBack)
            LoadingState("Loading libraries…")
        }
        state.error != null && state.libraries.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Music Libraries", onBack = onBack)
            ErrorState(
                message = state.error.orEmpty(),
                onRetry = { viewModel.load() },
                title = "Couldn't load libraries",
            )
        }
        state.libraries.isEmpty() -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Music Libraries", onBack = onBack)
            EmptyState(
                title = "No music libraries yet",
                message = "An administrator can add a music library from the admin dashboard (or server configuration).",
                icon = Icons.Rounded.LibraryMusic,
            )
        }
        else -> WideContent(maxWidth = 960.dp) {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(minSize = if (tv) 200.dp else 150.dp),
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 28.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    PageHeading(
                        title = "Music Libraries",
                        subtitle = "${state.libraries.size} librar${if (state.libraries.size == 1) "y" else "ies"}",
                        onBack = onBack,
                    )
                }
                items(state.libraries, key = { it.id }) { library ->
                    ListenLibraryTile(
                        library = library,
                        onClick = { onOpenLibrary(library.id) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
}
