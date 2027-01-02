package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Headphones
import androidx.compose.material.icons.rounded.LibraryMusic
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
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/**
 * Listen Home: music libraries, Continue Listening, recently added albums and
 * tracks. Album tiles open album detail; tracks/Continue tiles start the queue
 * through the shared player and open Now Playing. Loading, empty and error
 * states reuse the app-wide M3 state components.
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
    val libraryTileWidth = if (tv) 220.dp else 200.dp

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
            val hasMusic = home.continueTracks.isNotEmpty() || home.recentAlbums.isNotEmpty() ||
                home.recentTracks.isNotEmpty()
            val notice = actions.notice ?: state.actionError
            if (!hasMusic && home.libraries.isEmpty()) {
                Column(modifier = Modifier.fillMaxSize()) {
                    PageHeading(title = "Listen", subtitle = "Music across your libraries")
                    EmptyState(
                        title = "Your Listen space is empty",
                        message = "Scan a music library from the admin dashboard, or check that your account has access to a library.",
                        icon = Icons.Rounded.Headphones,
                    )
                }
                return
            }
            WideContent(maxWidth = 960.dp) {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(bottom = 28.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    item(key = "heading") {
                        PageHeading(
                            title = "Listen",
                            subtitle = "Music across your libraries",
                        )
                    }
                    if (state.error != null) {
                        item(key = "refresh-error") {
                            ErrorBanner(
                                message = state.error.orEmpty(),
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                            )
                        }
                    }
                    if (!notice.isNullOrBlank()) {
                        item(key = "notice") {
                            ErrorBanner(
                                message = notice,
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                            )
                        }
                    }
                    if (home.libraries.isNotEmpty()) {
                        item(key = "libraries") {
                            Shelf(
                                title = "Music Libraries",
                                itemCount = home.libraries.size,
                                seeAllLabel = "All libraries",
                                onSeeAll = onOpenLibraries,
                            ) {
                                items(home.libraries, key = { "home-lib-${it.id}" }) { library ->
                                    ListenLibraryTile(
                                        library = library,
                                        onClick = { onOpenLibrary(library.id) },
                                        modifier = Modifier.width(libraryTileWidth),
                                    )
                                }
                            }
                        }
                    }
                    if (home.continueTracks.isNotEmpty()) {
                        item(key = "continue") {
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
                    if (home.recentAlbums.isNotEmpty()) {
                        item(key = "recent-albums") {
                            Shelf(
                                title = "Recently Added Albums",
                                itemCount = home.recentAlbums.size,
                                seeAllLabel = "Libraries",
                                onSeeAll = onOpenLibraries,
                            ) {
                                items(home.recentAlbums, key = { "home-album-${it.id}" }) { album ->
                                    ListenAlbumTile(
                                        album = album,
                                        onClick = { onOpenAlbum(album.id) },
                                        modifier = Modifier.width(trackTileWidth),
                                    )
                                }
                            }
                        }
                    }
                    if (home.recentTracks.isNotEmpty()) {
                        item(key = "recent-tracks-header") {
                            SectionHeader(
                                title = "Recently Added Tracks",
                                subtitle = "${home.recentTracks.size} newest track${if (home.recentTracks.size == 1) "" else "s"} across your libraries",
                            )
                        }
                        itemsIndexed(
                            home.recentTracks,
                            key = { _, track -> "home-track-${track.id}" },
                        ) { index, track ->
                            ListenTrackRow(
                                track = track,
                                subtitle = listenTrackSubtitle(track),
                                onClick = { actions.play(home.recentTracks, index, "Recently added") },
                                onToggleLike = { viewModel.toggleLike(track) },
                                isCurrent = nowPlaying.isCurrent(track.id),
                                isPlaying = nowPlaying.isPlaying,
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                            )
                        }
                    }
                    if (!hasMusic) {
                        item(key = "no-music") {
                            EmptyState(
                                title = "No music yet",
                                message = "Your music libraries are connected, but no tracks have been scanned yet. Run a scan from the admin dashboard and come back once it finishes.",
                                icon = Icons.Rounded.LibraryMusic,
                            )
                        }
                    }
                }
            }
        }
    }
}

/**
 * Listen library index: all accessible music libraries as tonal tiles. Reached
 * from Home ("All libraries") and the existing Listen folder destinations.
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
