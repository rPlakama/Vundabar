package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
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
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Artist detail following the unified entry stack:
 * <Cover> -> <Action buttons (Play, Shuffle)> -> <Description / Resumé> -> <Albums & Tracks>
 */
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
                onShuffle = {
                    player.setShuffle(true)
                    actions.play(detail.tracks, 0, listenArtistContextLabel(detail.artist))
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
    onShuffle: () -> Unit,
    onToggleLike: (ListenTrackCard) -> Unit,
) {
    val artist = detail.artist
    val playable = detail.tracks.any { it.playable }
    val tileWidth = if (LocalConfiguration.current.screenWidthDp >= 600) 148.dp else 136.dp
    WideContent(maxWidth = 960.dp) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item(key = "heading") {
                PageHeading(title = artist.name, subtitle = "Artist", onBack = onBack)
            }
            val banner = notice?.takeIf { it.isNotBlank() } ?: actionError
            if (!banner.isNullOrBlank()) {
                item(key = "banner") {
                    ErrorBanner(message = banner, modifier = Modifier.padding(horizontal = 16.dp))
                }
            }
            // 1. <Cover>
            item(key = "cover") {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    CircularArtwork(
                        path = artist.coverUrl,
                        contentDescription = "Artwork for ${artist.name}",
                        seed = artist.paletteSeed ?: listenFallbackSeed(artist.id),
                        size = 160.dp,
                    )
                    Spacer(Modifier.height(12.dp))
                    Text(
                        text = artist.name,
                        style = MaterialTheme.typography.headlineSmall,
                        fontWeight = FontWeight.Bold,
                        textAlign = TextAlign.Center,
                    )
                    Text(
                        text = buildList {
                            detail.disambiguation?.takeIf { it.isNotBlank() }?.let { add(it) }
                            add(listenArtistMeta(artist))
                        }.joinToString(" · "),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            }
            // 2. <Action buttons>
            item(key = "actions") {
                FlowRow(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Button(onClick = { onPlayFrom(0) }, enabled = playable, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Play")
                    }
                    FilledTonalButton(onClick = onShuffle, enabled = playable, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.Shuffle, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Shuffle")
                    }
                }
            }
            // 3. <Description / Resumé>
            if (!detail.bio.isNullOrBlank() || detail.genres.isNotEmpty()) {
                item(key = "resume") {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp)
                            .background(MaterialTheme.colorScheme.surfaceContainerLow, ListenCardShape)
                            .border(1.dp, listenOutlineColor(), ListenCardShape)
                            .padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        detail.bio?.takeIf { it.isNotBlank() }?.let {
                            Text(text = it, style = MaterialTheme.typography.bodyMedium)
                        }
                        if (detail.genres.isNotEmpty()) {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                detail.genres.forEach { StatusChip(text = it) }
                            }
                        }
                    }
                }
            }
            // 4. <Albums & Tracks>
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
                        title = "Songs",
                        subtitle = "${detail.tracks.size} song${if (detail.tracks.size == 1) "" else "s"}",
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
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
                    )
                }
            }
            if (detail.albums.isEmpty() && detail.tracks.isEmpty()) {
                item(key = "empty") {
                    EmptyState(
                        title = "No albums or songs yet",
                        message = "This artist has no indexed albums or songs in your accessible libraries.",
                        icon = Icons.Rounded.Person,
                    )
                }
            }
        }
    }
}
