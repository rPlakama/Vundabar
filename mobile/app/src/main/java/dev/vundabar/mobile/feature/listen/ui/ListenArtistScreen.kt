package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenArtistDetailDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.CircularArtwork
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.Shelf
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/** Artist detail: circular hero, Play artist, albums shelf and artist tracks. */
@Composable
fun ListenArtistScreen(
    player: ListenPlayerViewModel,
    onOpenAlbum: (Long) -> Unit,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    viewModel: ListenArtistViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val dynamicPalette = LocalDynamicCoverPalette.current
    val detail = state.detail
    when {
        state.loading && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Artist", onBack = onBack)
            LoadingState("Loading artist…")
        }
        state.error != null && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Artist", onBack = onBack)
            ErrorState(
                message = state.error.orEmpty(),
                onRetry = viewModel::load,
                title = "Couldn't load this artist",
            )
        }
        detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Artist", onBack = onBack)
            LoadingState("Loading artist…")
        }
        else -> CoverThemeScope(
            palette = detail.palette,
            seed = detail.artist.paletteSeed,
            enabled = dynamicPalette,
        ) {
            ListenArtistContent(
                detail = detail,
                nowPlaying = nowPlaying,
                actionError = state.actionError,
                notice = actions.notice,
                onBack = onBack,
                onOpenAlbum = onOpenAlbum,
                onPlayFrom = { index ->
                    actions.play(detail.tracks, index, listenArtistContextLabel(detail.artist))
                },
                onToggleLike = viewModel::toggleLike,
            )
        }
    }
}

@Composable
private fun ListenArtistContent(
    detail: ListenArtistDetailDto,
    nowPlaying: ListenNowPlayingSummary,
    actionError: String?,
    notice: String?,
    onBack: () -> Unit,
    onOpenAlbum: (Long) -> Unit,
    onPlayFrom: (Int) -> Unit,
    onToggleLike: (ListenTrackCard) -> Unit,
) {
    val artist = detail.artist
    val playable = detail.tracks.any { it.playable }
    val tileWidth = if (LocalConfiguration.current.screenWidthDp >= 600) 148.dp else 136.dp
    WideContent(maxWidth = 960.dp) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            item(key = "heading") {
                PageHeading(title = artist.name, subtitle = "Artist", onBack = onBack)
            }
            val banner = notice?.takeIf { it.isNotBlank() } ?: actionError
            if (!banner.isNullOrBlank()) {
                item(key = "banner") {
                    ErrorBanner(
                        message = banner,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
            item(key = "hero") {
                ArtistHero(
                    detail = detail,
                    playable = playable,
                    onPlay = { onPlayFrom(0) },
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            if (detail.albums.isNotEmpty()) {
                item(key = "albums") {
                    Shelf(title = "Albums", itemCount = detail.albums.size) {
                        items(detail.albums, key = { "artist-album-${it.id}" }) { album ->
                            ListenAlbumTile(
                                album = album,
                                onClick = { onOpenAlbum(album.id) },
                                modifier = Modifier.width(tileWidth),
                            )
                        }
                    }
                }
            }
            if (detail.tracks.isNotEmpty()) {
                item(key = "tracks-header") {
                    SectionHeader(
                        title = "Tracks",
                        subtitle = "${detail.tracks.size} track${if (detail.tracks.size == 1) "" else "s"}",
                    )
                }
                itemsIndexed(detail.tracks, key = { _, track -> "artist-track-${track.id}" }) { index, track ->
                    ListenTrackRow(
                        track = track,
                        subtitle = listenTrackSubtitle(track),
                        onClick = { onPlayFrom(index) },
                        onToggleLike = { onToggleLike(track) },
                        isCurrent = nowPlaying.isCurrent(track.id),
                        isPlaying = nowPlaying.isPlaying,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
            if (detail.albums.isEmpty() && detail.tracks.isEmpty()) {
                item(key = "empty") {
                    EmptyState(
                        title = "No albums or tracks yet",
                        message = "This artist has no indexed albums or tracks in your accessible libraries.",
                        icon = Icons.Rounded.Person,
                    )
                }
            }
        }
    }
}

@Composable
private fun ArtistHero(
    detail: ListenArtistDetailDto,
    playable: Boolean,
    onPlay: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val artist = detail.artist
    BoxWithConstraints(modifier = modifier) {
        val wide = maxWidth >= 560.dp
        val artSize = if (wide) 112.dp else 96.dp
        if (wide) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                ArtistArt(artist = artist, size = artSize)
                ArtistInfo(
                    artist = artist,
                    playable = playable,
                    onPlay = onPlay,
                    modifier = Modifier.weight(1f),
                    alignStart = true,
                )
            }
        } else {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                ArtistArt(artist = artist, size = artSize)
                ArtistInfo(
                    artist = artist,
                    playable = playable,
                    onPlay = onPlay,
                    modifier = Modifier.fillMaxWidth(),
                    alignStart = false,
                )
            }
        }
    }
}

@Composable
private fun ArtistArt(artist: ListenArtistCard, size: Dp) {
    CircularArtwork(
        path = artist.coverUrl,
        contentDescription = "Artwork for ${artist.name}",
        seed = artist.paletteSeed ?: listenFallbackSeed(artist.id),
        size = size,
    )
}

@Composable
private fun ArtistInfo(
    artist: ListenArtistCard,
    playable: Boolean,
    onPlay: () -> Unit,
    modifier: Modifier = Modifier,
    alignStart: Boolean,
) {
    val alignment = if (alignStart) Alignment.Start else Alignment.CenterHorizontally
    val textAlign = if (alignStart) TextAlign.Start else TextAlign.Center
    Column(modifier = modifier, horizontalAlignment = alignment) {
        Text(
            text = listenArtistMeta(artist),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = textAlign,
        )
        Spacer(Modifier.height(10.dp))
        Button(
            onClick = onPlay,
            enabled = playable,
            modifier = Modifier.focusHighlight(CircleShape),
        ) {
            Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(6.dp))
            Text("Play artist")
        }
        if (!playable) {
            Text(
                text = "No playable audio files are available for this artist yet.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = textAlign,
                modifier = Modifier.padding(top = 6.dp),
            )
        }
    }
}
