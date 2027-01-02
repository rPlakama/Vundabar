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
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDropDown
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Shuffle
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
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ListenAlbumDetailDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Album detail following the unified entry stack:
 * <Cover> -> <Action buttons (Play, Shuffle, Favorite, Artist)>
 *         -> <Description / Resumé> -> <Tracks>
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
                notice = actions.notice ?: state.notice,
                onBack = onBack,
                onOpenArtist = onOpenArtist,
                onPlayFrom = { index ->
                    actions.play(detail.tracks, index, listenAlbumContextLabel(detail.album))
                },
                onShuffle = {
                    player.setShuffle(true)
                    actions.play(detail.tracks, 0, listenAlbumContextLabel(detail.album))
                },
                onToggleAlbumLike = viewModel::toggleAlbumLike,
                onDownloadAlbum = viewModel::downloadAlbum,
                downloadedTracks = state.downloadedTracks,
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
    onShuffle: () -> Unit,
    onToggleAlbumLike: () -> Unit,
    onDownloadAlbum: () -> Unit,
    downloadedTracks: Int,
    onToggleLike: (ListenTrackCard) -> Unit,
) {
    val album = detail.album
    val playable = detail.tracks.any { it.playable }
    val artistName = album.artistName.trim().ifBlank { "Unknown Artist" }
    WideContent(maxWidth = 960.dp) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item(key = "heading") { PageHeading(title = album.title, onBack = onBack) }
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
                    ArtworkImage(
                        path = album.coverUrl,
                        contentDescription = "Cover art for ${album.title}",
                        seed = album.paletteSeed ?: listenFallbackSeed(album.id),
                        modifier = Modifier.size(220.dp),
                        cornerRadius = 18.dp,
                        monogram = album.title,
                        contentScale = ContentScale.Crop,
                    )
                    Spacer(Modifier.height(12.dp))
                    Text(
                        text = album.title,
                        style = MaterialTheme.typography.headlineSmall,
                        fontWeight = FontWeight.Bold,
                        textAlign = TextAlign.Center,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = "$artistName · ${listenAlbumMeta(album)}",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            }
            // 2. <Action buttons> — Play + compact Favorite split dropdown (Shuffle, Download, Artist)
            item(key = "actions") {
                var menuOpen by remember { mutableStateOf(false) }
                val allDone = detail.tracks.isNotEmpty() && downloadedTracks >= detail.tracks.size
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Button(onClick = { onPlayFrom(0) }, enabled = playable, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Play")
                    }
                    Box {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (detail.liked) {
                                Button(onClick = onToggleAlbumLike, modifier = Modifier.focusHighlight(CircleShape)) {
                                    Icon(Icons.Rounded.Favorite, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Spacer(Modifier.width(6.dp))
                                    Text("Favorited")
                                }
                            } else {
                                FilledTonalButton(onClick = onToggleAlbumLike, modifier = Modifier.focusHighlight(CircleShape)) {
                                    Icon(Icons.Rounded.FavoriteBorder, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Spacer(Modifier.width(6.dp))
                                    Text("Favorite")
                                }
                            }
                            FilledTonalButton(
                                onClick = { menuOpen = true },
                                contentPadding = PaddingValues(horizontal = 8.dp),
                                modifier = Modifier.focusHighlight(CircleShape),
                            ) {
                                Icon(Icons.Rounded.ArrowDropDown, contentDescription = "More album actions")
                            }
                        }
                        DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                            DropdownMenuItem(
                                text = { Text("Shuffle") },
                                leadingIcon = { Icon(Icons.Rounded.Shuffle, contentDescription = null) },
                                enabled = playable,
                                modifier = Modifier.focusHighlight(dev.vundabar.mobile.ui.components.FocusHighlightDefaults.ButtonShape),
                                onClick = {
                                    menuOpen = false
                                    onShuffle()
                                },
                            )
                            if (playable) {
                                DropdownMenuItem(
                                    text = { Text(if (allDone) "Downloaded" else "Download") },
                                    leadingIcon = { Icon(Icons.Rounded.Download, contentDescription = null) },
                                    modifier = Modifier.focusHighlight(dev.vundabar.mobile.ui.components.FocusHighlightDefaults.ButtonShape),
                                    onClick = {
                                        menuOpen = false
                                        onDownloadAlbum()
                                    },
                                )
                            }
                            album.artistId?.let { artistId ->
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
            }
            // 3. <Description / Resumé>
            val hasResume = !detail.overview.isNullOrBlank() || detail.genres.isNotEmpty() ||
                !detail.releaseDate.isNullOrBlank() || !detail.releaseType.isNullOrBlank() || !detail.label.isNullOrBlank()
            if (hasResume) {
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
                        detail.overview?.takeIf { it.isNotBlank() }?.let {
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
                        val metaParts = buildList {
                            detail.releaseDate?.takeIf { it.isNotBlank() }?.let { add("Released $it") }
                            detail.releaseType?.takeIf { it.isNotBlank() }?.let { add(it) }
                            detail.label?.takeIf { it.isNotBlank() }?.let { add(it) }
                            detail.catalogNumber?.takeIf { it.isNotBlank() }?.let { add(it) }
                        }
                        if (metaParts.isNotEmpty()) {
                            Text(
                                text = metaParts.joinToString(" · "),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
            // 4. <Tracks>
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
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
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
