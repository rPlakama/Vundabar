package dev.vundabar.mobile.feature.listen.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenFacetItem
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.CircularArtwork
import dev.vundabar.mobile.ui.components.OverlayActionButton
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

/** Shared tonal shapes used by Listen cards, rows and queue entries (M3 12–16dp scale). */
internal val ListenCardShape = RoundedCornerShape(14.dp)

/** Soft outline used on tonal surfaces to separate adjacent cards without shadows. */
@Composable
internal fun listenOutlineColor(): Color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f)

/**
 * Playback entry points for a Listen screen: turns server cards into a
 * playable [ListenPlayRequest] (skipping tracks without `stream_url`), starts
 * the controller and opens Now Playing. When nothing is playable, [notice]
 * carries a short inline message for the screen's `ErrorBanner`.
 */
@Stable
class ListenPlayActions internal constructor(
    private val player: ListenPlayerViewModel,
    private val openNowPlaying: () -> Unit,
) {
    var notice: String? by mutableStateOf(null)
        private set

    fun play(tracks: List<ListenTrackCard>, startIndex: Int, contextLabel: String) {
        val request = buildListenPlayRequest(tracks, startIndex, contextLabel)
        if (request == null) {
            notice = "No playable audio files in this list."
            return
        }
        notice = null
        player.play(request)
        openNowPlaying()
    }
}

@Composable
internal fun rememberListenPlayActions(
    player: ListenPlayerViewModel,
    onOpenNow: () -> Unit,
): ListenPlayActions {
    val latestOpenNow by rememberUpdatedState(onOpenNow)
    return remember(player) { ListenPlayActions(player) { latestOpenNow() } }
}

/** Inline like toggle (48dp target) used on track rows and queue-adjacent actions. */
@Composable
internal fun ListenLikeButton(
    liked: Boolean,
    title: String,
    onToggleLike: () -> Unit,
    modifier: Modifier = Modifier,
) {
    IconButton(
        onClick = onToggleLike,
        modifier = modifier.focusHighlight(CircleShape),
    ) {
        Icon(
            imageVector = if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
            contentDescription = if (liked) "Remove like from $title" else "Like $title",
            tint = if (liked) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Music library tile: tonal card with cover, name, kind chip and track count. */
@Composable
internal fun ListenLibraryTile(
    library: LibraryDto,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tv = LocalIsTelevision.current
    val interactions = remember { MutableInteractionSource() }
    val shape = RoundedCornerShape(16.dp)
    Column(
        modifier = modifier
            .background(MaterialTheme.colorScheme.surfaceContainerLow, shape)
            .border(1.dp, listenOutlineColor(), shape)
            .focusHighlight(shape, matchDescendants = false)
            .clip(shape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClickLabel = "Open library",
                onClick = onClick,
            )
            .semantics { contentDescription = "Open library ${library.name}" },
    ) {
        Box(modifier = Modifier.fillMaxWidth().height(if (tv) 128.dp else 112.dp)) {
            ArtworkImage(
                path = library.coverUrl,
                contentDescription = "",
                seed = null,
                modifier = Modifier.fillMaxSize(),
                cornerRadius = 0.dp,
                monogram = library.name,
            )
        }
        Column(modifier = Modifier.padding(12.dp)) {
            Text(
                text = library.name,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(4.dp))
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                StatusChip(text = library.kind.label)
                library.entryCount?.let { count ->
                    Text(
                        text = "$count track${if (count == 1L) "" else "s"}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/**
 * 1:1 album tile (square cover + title + artist). Callers control the width
 * (`Modifier.width(...)` in shelves, `Modifier.fillMaxWidth()` in grids).
 */
@Composable
internal fun ListenAlbumTile(
    album: ListenAlbumCard,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val interactions = remember { MutableInteractionSource() }
    Column(
        modifier = modifier
            .focusHighlight(ListenCardShape, matchDescendants = false)
            .clip(ListenCardShape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClickLabel = "Open album",
                onClick = onClick,
            )
            .semantics { contentDescription = "Open album ${album.title} by ${album.artistName}" },
    ) {
        Box(modifier = Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(14.dp))) {
            ArtworkImage(
                path = album.coverUrl,
                contentDescription = "",
                seed = album.paletteSeed ?: listenFallbackSeed(album.id),
                modifier = Modifier.fillMaxSize(),
                cornerRadius = 14.dp,
                monogram = album.title,
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = album.title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = album.artistName.trim().ifBlank { "Unknown Artist" },
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(4.dp))
    }
}

/**
 * 1:1 track tile for horizontal shelves (Continue Listening / recently added):
 * tap plays the shelf queue, the heart overlay toggles the like, and the
 * bottom-start badge marks the current track.
 */
@Composable
internal fun ListenTrackTile(
    track: ListenTrackCard,
    onClick: () -> Unit,
    onToggleLike: () -> Unit,
    modifier: Modifier = Modifier,
    isCurrent: Boolean = false,
    isPlaying: Boolean = false,
) {
    val interactions = remember { MutableInteractionSource() }
    Column(
        modifier = modifier
            .focusHighlight(ListenCardShape, matchDescendants = false)
            .clip(ListenCardShape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClickLabel = "Play track",
                onClick = onClick,
            )
            .semantics { contentDescription = "Play ${track.title} by ${track.artistName}" },
    ) {
        Box(modifier = Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(14.dp))) {
            ArtworkImage(
                path = track.coverUrl,
                contentDescription = "",
                seed = track.paletteSeed ?: listenFallbackSeed(track.id),
                modifier = Modifier.fillMaxSize(),
                cornerRadius = 14.dp,
                monogram = track.title,
            )
            OverlayActionButton(
                icon = if (track.liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                contentDescription = if (track.liked) "Remove like from ${track.title}" else "Like ${track.title}",
                onClick = onToggleLike,
                tint = if (track.liked) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.align(Alignment.TopEnd),
            )
            if (isCurrent) {
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.align(Alignment.BottomStart).padding(6.dp),
                ) {
                    Icon(
                        imageVector = if (isPlaying) Icons.Rounded.GraphicEq else Icons.Rounded.Pause,
                        contentDescription = if (isPlaying) "Now playing" else "Paused",
                        modifier = Modifier.padding(6.dp).size(16.dp),
                    )
                }
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = track.title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            color = if (isCurrent) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = track.artistName.trim().ifBlank { "Unknown Artist" },
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(4.dp))
    }
}

/**
 * Dense track row used by Home, Library, Album, Artist, Likes and History.
 * Rows are tonal surfaces with an outline; the row itself plays the queue and
 * the nested 48dp heart toggles the like without triggering playback.
 */
@Composable
internal fun ListenTrackRow(
    track: ListenTrackCard,
    subtitle: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    leading: (@Composable () -> Unit)? = null,
    trailingText: String? = formatDuration(track.durationMs).takeIf { track.durationMs > 0L },
    isCurrent: Boolean = false,
    isPlaying: Boolean = false,
    showArtwork: Boolean = true,
    onToggleLike: (() -> Unit)? = null,
) {
    val interactions = remember { MutableInteractionSource() }
    val shape = ListenCardShape
    val container = if (isCurrent) {
        MaterialTheme.colorScheme.surfaceContainerHigh
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow
    }
    val borderColor = if (isCurrent) {
        MaterialTheme.colorScheme.primary.copy(alpha = 0.55f)
    } else {
        listenOutlineColor()
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(container, shape)
            .border(1.dp, borderColor, shape)
            .focusHighlight(shape, matchDescendants = false)
            .clip(shape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClickLabel = "Play track",
                onClick = onClick,
            )
            .semantics {
                contentDescription = if (isCurrent) {
                    "Play ${track.title} by ${track.artistName}, now playing"
                } else {
                    "Play ${track.title} by ${track.artistName}"
                }
            }
            .heightIn(min = 56.dp)
            .padding(start = 8.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leading != null) {
            Box(modifier = Modifier.width(26.dp), contentAlignment = Alignment.Center) {
                leading()
            }
        }
        if (showArtwork) {
            Box(modifier = Modifier.size(48.dp).clip(RoundedCornerShape(10.dp))) {
                ArtworkImage(
                    path = track.coverUrl,
                    contentDescription = "",
                    seed = track.paletteSeed ?: listenFallbackSeed(track.id),
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = 10.dp,
                    monogram = track.title,
                )
                if (isCurrent) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.align(Alignment.BottomEnd).padding(2.dp),
                    ) {
                        Icon(
                            imageVector = if (isPlaying) Icons.Rounded.GraphicEq else Icons.Rounded.Pause,
                            contentDescription = null,
                            modifier = Modifier.padding(3.dp).size(12.dp),
                        )
                    }
                }
            }
            Spacer(Modifier.width(10.dp))
        }
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = track.title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = if (isCurrent) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (!trailingText.isNullOrBlank()) {
            Spacer(Modifier.width(6.dp))
            Text(
                text = trailingText,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        if (onToggleLike != null) {
            ListenLikeButton(liked = track.liked, title = track.title, onToggleLike = onToggleLike)
        }
    }
}

/** Circular artist tile used by the Library Artists tab. */
@Composable
internal fun ListenArtistTile(
    artist: ListenArtistCard,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val interactions = remember { MutableInteractionSource() }
    Column(
        modifier = modifier
            .background(MaterialTheme.colorScheme.surfaceContainerLow, ListenCardShape)
            .border(1.dp, listenOutlineColor(), ListenCardShape)
            .focusHighlight(ListenCardShape, matchDescendants = false)
            .clip(ListenCardShape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClickLabel = "Open artist",
                onClick = onClick,
            )
            .semantics { contentDescription = "Open artist ${artist.name}" }
            .padding(horizontal = 10.dp, vertical = 14.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        CircularArtwork(
            path = artist.coverUrl,
            contentDescription = "",
            seed = artist.paletteSeed ?: listenFallbackSeed(artist.id),
            size = 88.dp,
        )
        Spacer(Modifier.height(8.dp))
        Text(
            text = artist.name.trim().ifBlank { "Unknown Artist" },
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = listenArtistMeta(artist),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Tonal row for Years and Genres facet lists. */
@Composable
internal fun ListenFacetRow(
    facet: ListenFacetItem,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val interactions = remember { MutableInteractionSource() }
    val countText = "${facet.albumCount} album${if (facet.albumCount == 1L) "" else "s"} · " +
        "${facet.trackCount} song${if (facet.trackCount == 1L) "" else "s"}"
    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerLow, ListenCardShape)
            .border(1.dp, listenOutlineColor(), ListenCardShape)
            .focusHighlight(ListenCardShape, matchDescendants = false)
            .clip(ListenCardShape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClick = onClick,
            )
            .heightIn(min = 56.dp)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = facet.label.ifBlank { facet.value },
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.weight(1f),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.width(8.dp))
        Text(
            text = countText,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
        )
        Icon(
            imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Tonal "Artist" link row used on Album and Track detail. */
@Composable
internal fun ListenArtistLink(
    name: String,
    artworkPath: String?,
    seed: Long?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
) {
    val interactions = remember { MutableInteractionSource() }
    val shape = ListenCardShape
    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerLow, shape)
            .border(1.dp, listenOutlineColor(), shape)
            .focusHighlight(shape, matchDescendants = false)
            .clip(shape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                role = Role.Button,
                onClickLabel = "Open artist",
                onClick = onClick,
            )
            .semantics { contentDescription = "Open artist $name" }
            .heightIn(min = 64.dp)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularArtwork(
            path = artworkPath,
            contentDescription = "",
            seed = seed,
            size = 44.dp,
        )
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = "Artist",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(
                text = name.trim().ifBlank { "Unknown Artist" },
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        Icon(
            imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * Keyset-pagination auto-loader for `LazyColumn` screens, mirroring the
 * existing grid [dev.vundabar.mobile.ui.components.AutoLoadMoreEffect]. It
 * guards on `page.error == null` so a failed page never spins into an
 * automatic retry storm (the footer's Retry button stays manual).
 */
@Composable
internal fun <T> AutoLoadMoreListEffect(
    listState: LazyListState,
    page: PagedUiState<T>,
    enabled: Boolean = true,
    prefetchThreshold: Int = 6,
    onLoadMore: () -> Unit,
) {
    val currentOnLoadMore by rememberUpdatedState(onLoadMore)
    val shouldLoadMore by remember(listState, prefetchThreshold) {
        derivedStateOf {
            val total = listState.layoutInfo.totalItemsCount
            val lastVisible = listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
            total > 0 && lastVisible >= total - prefetchThreshold
        }
    }
    LaunchedEffect(enabled, shouldLoadMore, page.loadingMore, page.loading, page.nextCursor, page.error) {
        if (enabled && shouldLoadMore && page.canLoadMore && page.error == null) {
            currentOnLoadMore()
        }
    }
}
