package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.material.icons.rounded.ArrowDropDown
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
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
                notice = actions.notice ?: state.notice,
                onBack = onBack,
                onPlay = { actions.play(listOf(detail.track), 0, "Track · ${detail.track.title}") },
                onToggleLike = viewModel::toggleLike,
                onDownload = viewModel::downloadTrack,
                downloaded = state.downloaded,
                onOpenAlbum = onOpenAlbum,
                onOpenArtist = onOpenArtist,
                lyrics = state.lyrics,
                onLoadLyrics = viewModel::loadLyrics,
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
    onDownload: () -> Unit,
    downloaded: Boolean,
    onOpenAlbum: (Long) -> Unit,
    onOpenArtist: (Long) -> Unit,
    lyrics: ListenLyricsUiState,
    onLoadLyrics: () -> Unit,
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
            // 1. <Cover>
            item(key = "cover") {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    TrackCover(track = track, size = 220.dp)
                    Spacer(Modifier.height(12.dp))
                    Text(
                        text = track.title,
                        style = MaterialTheme.typography.headlineSmall,
                        fontWeight = FontWeight.Bold,
                        textAlign = TextAlign.Center,
                        maxLines = 3,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = listOfNotNull(
                            track.artistName.trim().ifBlank { "Unknown Artist" },
                            track.albumTitle?.takeIf { it.isNotBlank() },
                        ).joinToString(" · "),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            }
            // 2. <Action buttons> — Play + compact Favorite split dropdown (Download, Album, Artist)
            item(key = "actions") {
                var menuOpen by remember { mutableStateOf(false) }
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Button(onClick = onPlay, enabled = track.playable, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Play")
                    }
                    Box {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            FilledTonalButton(onClick = onToggleLike, modifier = Modifier.focusHighlight(CircleShape)) {
                                Icon(
                                    imageVector = if (track.liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                                    contentDescription = null,
                                    modifier = Modifier.size(18.dp),
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(if (track.liked) "Favorited" else "Favorite")
                            }
                            FilledTonalButton(
                                onClick = { menuOpen = true },
                                contentPadding = PaddingValues(horizontal = 8.dp),
                                modifier = Modifier.focusHighlight(CircleShape),
                            ) {
                                Icon(Icons.Rounded.ArrowDropDown, contentDescription = "More track actions")
                            }
                        }
                        DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                            if (track.audioFileId != null || track.playable) {
                                DropdownMenuItem(
                                    text = { Text(if (downloaded) "Downloaded" else "Download") },
                                    leadingIcon = { Icon(Icons.Rounded.Download, contentDescription = null) },
                                    modifier = Modifier.focusHighlight(dev.vundabar.mobile.ui.components.FocusHighlightDefaults.ButtonShape),
                                    onClick = {
                                        menuOpen = false
                                        onDownload()
                                    },
                                )
                            }
                            track.albumId?.let { albumId ->
                                DropdownMenuItem(
                                    text = { Text("Album") },
                                    leadingIcon = { Icon(Icons.Rounded.Album, contentDescription = null) },
                                    modifier = Modifier.focusHighlight(dev.vundabar.mobile.ui.components.FocusHighlightDefaults.ButtonShape),
                                    onClick = {
                                        menuOpen = false
                                        onOpenAlbum(albumId)
                                    },
                                )
                            }
                            track.artistId?.let { artistId ->
                                DropdownMenuItem(
                                    text = { Text("Artist") },
                                    leadingIcon = { Icon(Icons.Rounded.Person, contentDescription = null) },
                                    modifier = Modifier.focusHighlight(dev.vundabar.mobile.ui.components.FocusHighlightDefaults.ButtonShape),
                                    onClick = {
                                        menuOpen = false
                                        onOpenArtist(artistId)
                                    },
                                )
                            }
                        }
                    }
                }
                if (!track.playable) {
                    Text(
                        text = "This track has no playable audio file yet.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
            // 3. <Description / Resumé>
            item(key = "facts") {
                TrackFacts(
                    detail = detail,
                    lyrics = lyrics,
                    onLoadLyrics = onLoadLyrics,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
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
private fun TrackFacts(
    detail: ListenTrackDetailDto,
    lyrics: ListenLyricsUiState,
    onLoadLyrics: () -> Unit,
    modifier: Modifier = Modifier,
) {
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
        Spacer(Modifier.height(4.dp))
        when {
            !lyrics.loaded && !lyrics.loading -> {
                FilledTonalButton(onClick = onLoadLyrics, modifier = Modifier.focusHighlight(CircleShape)) {
                    Text("Load lyrics")
                }
            }
            lyrics.loading -> {
                Text(
                    text = "Loading lyrics…",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            lyrics.instrumental -> {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Instrumental", style = MaterialTheme.typography.titleSmall)
                    lyrics.sourceLabel?.let { StatusChip(text = it) }
                }
            }
            !lyrics.text.isNullOrBlank() -> {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Lyrics", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    lyrics.sourceLabel?.let { StatusChip(text = it) }
                }
                Text(
                    text = lyrics.text,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
            else -> {
                Text(
                    text = lyrics.error ?: "No lyrics found.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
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
