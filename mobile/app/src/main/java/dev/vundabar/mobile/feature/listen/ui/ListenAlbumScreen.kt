package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenAlbumDetailDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Album detail: dynamic cover-derived palette scope, 1:1 cover hero, Play /
 * Artist actions and the ordered track list with per-row like toggles. Tapping
 * a track plays the album queue from that row.
 */
@Composable
fun ListenAlbumScreen(
    player: ListenPlayerViewModel,
    onOpenArtist: (Long) -> Unit,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    viewModel: ListenAlbumViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val nowPlaying by player.nowPlaying.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val dynamicPalette = LocalDynamicCoverPalette.current
    val detail = state.detail
    when {
        state.loading && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Album", onBack = onBack)
            LoadingState("Loading album…")
        }
        state.error != null && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Album", onBack = onBack)
            ErrorState(
                message = state.error.orEmpty(),
                onRetry = viewModel::load,
                title = "Couldn't load this album",
            )
        }
        detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Album", onBack = onBack)
            LoadingState("Loading album…")
        }
        else -> CoverThemeScope(
            palette = detail.palette,
            seed = detail.album.paletteSeed,
            enabled = dynamicPalette,
        ) {
            ListenAlbumContent(
                detail = detail,
                nowPlaying = nowPlaying,
                actionError = state.actionError,
                notice = actions.notice,
                onBack = onBack,
                onOpenArtist = onOpenArtist,
                onPlayFrom = { index ->
                    actions.play(detail.tracks, index, listenAlbumContextLabel(detail.album))
                },
                onToggleLike = viewModel::toggleLike,
            )
        }
    }
}

@Composable
private fun ListenAlbumContent(
    detail: ListenAlbumDetailDto,
    nowPlaying: ListenNowPlayingSummary,
    actionError: String?,
    notice: String?,
    onBack: () -> Unit,
    onOpenArtist: (Long) -> Unit,
    onPlayFrom: (Int) -> Unit,
    onToggleLike: (ListenTrackCard) -> Unit,
) {
    val album = detail.album
    val playable = detail.tracks.any { it.playable }
    WideContent(maxWidth = 960.dp) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            item(key = "heading") {
                PageHeading(title = album.title, onBack = onBack)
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
                AlbumHero(
                    detail = detail,
                    playable = playable,
                    onPlay = { onPlayFrom(0) },
                    onOpenArtist = onOpenArtist,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            if (detail.tracks.isNotEmpty()) {
                item(key = "tracks-header") {
                    SectionHeader(
                        title = "Tracks",
                        subtitle = "${detail.tracks.size} track${if (detail.tracks.size == 1) "" else "s"}",
                    )
                }
                itemsIndexed(detail.tracks, key = { _, track -> "album-track-${track.id}" }) { index, track ->
                    ListenTrackRow(
                        track = track,
                        subtitle = listenTrackSubtitle(track),
                        showArtwork = false,
                        leading = {
                            Text(
                                text = "${track.trackNo ?: (index + 1)}",
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        },
                        onClick = { onPlayFrom(index) },
                        onToggleLike = { onToggleLike(track) },
                        isCurrent = nowPlaying.isCurrent(track.id),
                        isPlaying = nowPlaying.isPlaying,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            } else {
                item(key = "tracks-empty") {
                    EmptyState(
                        title = "No tracks in this album",
                        message = "This album has no indexed tracks yet. Run another library scan from the admin dashboard.",
                        icon = Icons.Rounded.MusicNote,
                    )
                }
            }
        }
    }
}

@Composable
private fun AlbumHero(
    detail: ListenAlbumDetailDto,
    playable: Boolean,
    onPlay: () -> Unit,
    onOpenArtist: (Long) -> Unit,
    modifier: Modifier = Modifier,
) {
    val album = detail.album
    BoxWithConstraints(modifier = modifier) {
        val wide = maxWidth >= 560.dp
        val availableWidth = maxWidth
        val artistName = album.artistName.trim().ifBlank { "Unknown Artist" }
        if (wide) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                AlbumCover(album = album, size = 184.dp)
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = artistName,
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = listenAlbumMeta(album),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(12.dp))
                    AlbumActions(
                        album = album,
                        playable = playable,
                        onPlay = onPlay,
                        onOpenArtist = onOpenArtist,
                    )
                }
            }
        } else {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                AlbumCover(album = album, size = minOf(availableWidth - 32.dp, 232.dp))
                Spacer(Modifier.height(12.dp))
                Text(
                    text = artistName,
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = listenAlbumMeta(album),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(12.dp))
                AlbumActions(
                    album = album,
                    playable = playable,
                    onPlay = onPlay,
                    onOpenArtist = onOpenArtist,
                )
            }
        }
    }
}

@Composable
private fun AlbumCover(album: ListenAlbumCard, size: Dp) {
    ArtworkImage(
        path = album.coverUrl,
        contentDescription = "Cover art for ${album.title}",
        seed = album.paletteSeed ?: listenFallbackSeed(album.id),
        modifier = Modifier.size(size),
        cornerRadius = 18.dp,
        monogram = album.title,
        contentScale = ContentScale.Crop,
    )
}

@Composable
private fun AlbumActions(
    album: ListenAlbumCard,
    playable: Boolean,
    onPlay: () -> Unit,
    onOpenArtist: (Long) -> Unit,
) {
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Button(
            onClick = onPlay,
            enabled = playable,
            modifier = Modifier.focusHighlight(CircleShape),
        ) {
            Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(6.dp))
            Text("Play")
        }
        val artistId = album.artistId
        if (artistId != null) {
            FilledTonalButton(
                onClick = { onOpenArtist(artistId) },
                modifier = Modifier.focusHighlight(CircleShape),
            ) {
                Icon(Icons.Rounded.Person, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text("Artist")
            }
        }
    }
    if (!playable) {
        Text(
            text = "No playable audio files are available for this album yet.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(top = 6.dp),
        )
    }
}
