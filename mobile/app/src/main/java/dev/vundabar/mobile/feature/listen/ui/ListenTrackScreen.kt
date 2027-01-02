package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.core.network.dto.ListenTrackDetailDto
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatBytes
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.components.formatRelativeAge
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Track detail (`listen/track/{trackId}`): reached from search hits and used
 * for the full metadata view. Play starts the single-track queue; Like,
 * Album and Artist actions route to their screens/APIs.
 */
@Composable
fun ListenTrackScreen(
    player: ListenPlayerViewModel,
    onOpenAlbum: (Long) -> Unit,
    onOpenArtist: (Long) -> Unit,
    onOpenNow: () -> Unit,
    onBack: () -> Unit,
    viewModel: ListenTrackViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val actions = rememberListenPlayActions(player, onOpenNow)
    val dynamicPalette = LocalDynamicCoverPalette.current
    val detail = state.detail
    when {
        state.loading && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Track", onBack = onBack)
            LoadingState("Loading track…")
        }
        state.error != null && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Track", onBack = onBack)
            ErrorState(
                message = state.error.orEmpty(),
                onRetry = viewModel::load,
                title = "Couldn't load this track",
            )
        }
        detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Track", onBack = onBack)
            LoadingState("Loading track…")
        }
        else -> CoverThemeScope(
            palette = detail.palette,
            seed = detail.palette?.seedArgb ?: detail.track.paletteSeed,
            enabled = dynamicPalette,
        ) {
            ListenTrackContent(
                detail = detail,
                actionError = state.actionError,
                notice = actions.notice,
                onBack = onBack,
                onPlay = { actions.play(listOf(detail.track), 0, "Track · ${detail.track.title}") },
                onToggleLike = viewModel::toggleLike,
                onOpenAlbum = onOpenAlbum,
                onOpenArtist = onOpenArtist,
            )
        }
    }
}

@Composable
private fun ListenTrackContent(
    detail: ListenTrackDetailDto,
    actionError: String?,
    notice: String?,
    onBack: () -> Unit,
    onPlay: () -> Unit,
    onToggleLike: () -> Unit,
    onOpenAlbum: (Long) -> Unit,
    onOpenArtist: (Long) -> Unit,
) {
    val track = detail.track
    WideContent(maxWidth = 840.dp) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item(key = "heading") {
                PageHeading(title = "Track", onBack = onBack)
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
                TrackHero(
                    detail = detail,
                    onPlay = onPlay,
                    onToggleLike = onToggleLike,
                    onOpenAlbum = onOpenAlbum,
                    onOpenArtist = onOpenArtist,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            item(key = "facts") {
                TrackFacts(detail = detail, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
            }
        }
    }
}

@Composable
private fun TrackHero(
    detail: ListenTrackDetailDto,
    onPlay: () -> Unit,
    onToggleLike: () -> Unit,
    onOpenAlbum: (Long) -> Unit,
    onOpenArtist: (Long) -> Unit,
    modifier: Modifier = Modifier,
) {
    val track = detail.track
    BoxWithConstraints(modifier = modifier) {
        val wide = maxWidth >= 560.dp
        val coverSize = if (wide) 184.dp else minOf(maxWidth - 32.dp, 232.dp)
        if (wide) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(20.dp),
            ) {
                TrackCover(track = track, size = coverSize)
                TrackInfo(
                    track = track,
                    playable = track.playable,
                    onPlay = onPlay,
                    onToggleLike = onToggleLike,
                    onOpenAlbum = onOpenAlbum,
                    onOpenArtist = onOpenArtist,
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
                TrackCover(track = track, size = coverSize)
                TrackInfo(
                    track = track,
                    playable = track.playable,
                    onPlay = onPlay,
                    onToggleLike = onToggleLike,
                    onOpenAlbum = onOpenAlbum,
                    onOpenArtist = onOpenArtist,
                    modifier = Modifier.fillMaxWidth(),
                    alignStart = false,
                )
            }
        }
    }
}

@Composable
private fun TrackCover(track: ListenTrackCard, size: Dp) {
    ArtworkImage(
        path = track.coverUrl,
        contentDescription = "Cover art for ${track.title}",
        seed = track.paletteSeed ?: listenFallbackSeed(track.id),
        modifier = Modifier.size(size),
        cornerRadius = 18.dp,
        monogram = track.title,
    )
}

@Composable
private fun TrackInfo(
    track: ListenTrackCard,
    playable: Boolean,
    onPlay: () -> Unit,
    onToggleLike: () -> Unit,
    onOpenAlbum: (Long) -> Unit,
    onOpenArtist: (Long) -> Unit,
    modifier: Modifier = Modifier,
    alignStart: Boolean,
) {
    val alignment = if (alignStart) Alignment.Start else Alignment.CenterHorizontally
    val textAlign = if (alignStart) TextAlign.Start else TextAlign.Center
    Column(modifier = modifier, horizontalAlignment = alignment) {
        Text(
            text = track.title,
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            textAlign = textAlign,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            text = track.artistName.trim().ifBlank { "Unknown Artist" },
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = textAlign,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        track.albumTitle?.takeIf { it.isNotBlank() }?.let { album ->
            Text(
                text = album,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = textAlign,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.height(12.dp))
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
            FilledTonalButton(
                onClick = onToggleLike,
                modifier = Modifier.focusHighlight(CircleShape),
            ) {
                Icon(
                    imageVector = if (track.liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(Modifier.width(6.dp))
                Text(if (track.liked) "Liked" else "Like")
            }
            track.albumId?.let { albumId ->
                FilledTonalButton(
                    onClick = { onOpenAlbum(albumId) },
                    modifier = Modifier.focusHighlight(CircleShape),
                ) {
                    Icon(Icons.Rounded.Album, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Album")
                }
            }
            track.artistId?.let { artistId ->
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
                text = "This track has no playable audio file yet.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 6.dp),
            )
        }
    }
}

@Composable
private fun TrackFacts(detail: ListenTrackDetailDto, modifier: Modifier = Modifier) {
    val track = detail.track
    val shape = ListenCardShape
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerLow, shape)
            .border(1.dp, listenOutlineColor(), shape)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (detail.genres.isNotEmpty()) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                detail.genres.forEach { genre -> StatusChip(text = genre) }
            }
        }
        TrackFactRow("Duration", formatDuration(track.durationMs))
        TrackFactRow(
            label = "Plays",
            value = buildString {
                append(detail.playCount)
                append(" play")
                if (detail.playCount != 1L) append("s")
                detail.lastPlayedAt?.takeIf { it > 0L }?.let { append(" · last ${formatRelativeAge(it)}") }
            },
        )
        detail.audio?.let { audio ->
            listenAudioSummary(audio)?.let { TrackFactRow("Audio", it) }
            val fileParts = buildList {
                audio.channels?.takeIf { it > 0 }?.let { add("$it channel${if (it == 1) "" else "s"}") }
                audio.fsSize.takeIf { it > 0L }?.let { add(formatBytes(it)) }
            }
            if (fileParts.isNotEmpty()) TrackFactRow("File", fileParts.joinToString(" · "))
        }
        detail.albumArtistName?.takeIf { it.isNotBlank() }?.let { albumArtist ->
            if (albumArtist != track.artistName) TrackFactRow("Album artist", albumArtist)
        }
        detail.progress?.takeIf { it.positionMs > 0L || it.completed }?.let { progress ->
            TrackFactRow(
                label = "Saved progress",
                value = if (progress.completed) {
                    "Completed"
                } else {
                    "${formatDuration(progress.positionMs)} / ${formatDuration(progress.durationMs)}"
                },
            )
        }
        detail.overview?.takeIf { it.isNotBlank() }?.let { overview ->
            Text(
                text = overview,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
    }
}

@Composable
private fun TrackFactRow(label: String, value: String) {
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.width(96.dp),
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.weight(1f),
        )
    }
}
