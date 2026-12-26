package dev.vundabar.mobile.ui.components

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.dto.CollectionDto
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

private val PosterArtShape = RoundedCornerShape(14.dp)
private val PosterCardShape = RoundedCornerShape(topStart = 14.dp, topEnd = 14.dp, bottomStart = 6.dp, bottomEnd = 6.dp)

/** Poster-style shelf card for a Watch item (film/episode). */
@Composable
fun WatchCard(
    item: WatchItemCard,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    onFavorite: (() -> Unit)? = null,
) {
    val tv = LocalIsTelevision.current
    var focused by remember { mutableStateOf(false) }
    Column(
        modifier = modifier
            .width(if (tv) 160.dp else 136.dp)
            .onFocusChanged { focused = it.isFocused }
            .clip(PosterCardShape)
            .clickable(role = Role.Button, onClick = onClick)
            .then(if (tv && focused) Modifier.border(2.dp, MaterialTheme.colorScheme.primary, PosterCardShape) else Modifier)
            .semantics { contentDescription = "Open ${item.title}" },
    ) {
        Box(modifier = Modifier.fillMaxWidth().aspectRatio(2f / 3f).clip(PosterArtShape)) {
            ArtworkImage(
                path = item.posterUrl,
                contentDescription = item.title,
                seed = item.paletteSeed,
                modifier = Modifier.fillMaxSize(),
                cornerRadius = 14.dp,
            )
            if (item.favorite) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.align(Alignment.TopStart).padding(6.dp),
                ) {
                    Icon(
                        Icons.Rounded.Favorite,
                        contentDescription = "Favorite",
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(4.dp).size(14.dp),
                    )
                }
            }
            if (onFavorite != null) {
                OverlayActionButton(
                    icon = if (item.favorite) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                    contentDescription = if (item.favorite) "Remove from favorites" else "Add to favorites",
                    onClick = onFavorite,
                    tint = if (item.favorite) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.align(Alignment.TopEnd),
                )
            }
            if (item.kind == dev.vundabar.mobile.core.network.dto.WatchItemKind.Film) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.align(Alignment.BottomStart).padding(6.dp),
                ) {
                    Icon(
                        Icons.Rounded.PlayArrow,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.padding(4.dp).size(16.dp),
                    )
                }
            }
            CardProgressBar(
                progressPct = item.progressPct,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = item.title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        val meta = item.episodeLabel ?: item.subtitle ?: item.year?.toString()
        if (!meta.isNullOrBlank()) {
            Text(
                text = meta,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.height(6.dp))
    }
}

/** Poster-style shelf card for a Read work (manga/novel/book/AO3). */
@Composable
fun ReadCard(
    work: ReadWorkCard,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    onLike: (() -> Unit)? = null,
) {
    val tv = LocalIsTelevision.current
    var focused by remember { mutableStateOf(false) }
    Column(
        modifier = modifier
            .width(if (tv) 160.dp else 136.dp)
            .onFocusChanged { focused = it.isFocused }
            .clip(PosterCardShape)
            .clickable(role = Role.Button, onClick = onClick)
            .then(if (tv && focused) Modifier.border(2.dp, MaterialTheme.colorScheme.primary, PosterCardShape) else Modifier)
            .semantics { contentDescription = "Open ${work.title}" },
    ) {
        Box(modifier = Modifier.fillMaxWidth().aspectRatio(2f / 3f).clip(PosterArtShape)) {
            ArtworkImage(
                path = work.coverUrl,
                contentDescription = work.title,
                seed = work.paletteSeed,
                modifier = Modifier.fillMaxSize(),
                cornerRadius = 14.dp,
            )
            if (work.liked) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.align(Alignment.TopStart).padding(6.dp),
                ) {
                    Icon(
                        Icons.Rounded.Favorite,
                        contentDescription = "Liked",
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(4.dp).size(14.dp),
                    )
                }
            }
            if (onLike != null) {
                OverlayActionButton(
                    icon = if (work.liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                    contentDescription = if (work.liked) "Remove like" else "Like",
                    onClick = onLike,
                    tint = if (work.liked) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.align(Alignment.TopEnd),
                )
            }
            val completed = work.progressPct >= 99.5
            if (completed || work.kind == dev.vundabar.mobile.core.network.dto.ReadWorkKind.Ao3) {
                val chipText = when {
                    completed && work.kind == dev.vundabar.mobile.core.network.dto.ReadWorkKind.Ao3 -> "AO3 · Read"
                    completed -> "Read"
                    else -> "AO3"
                }
                StatusChip(text = chipText, modifier = Modifier.align(Alignment.BottomStart).padding(6.dp))
            }
            if (!completed) {
                CardProgressBar(progressPct = work.progressPct, modifier = Modifier.align(Alignment.BottomCenter))
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = work.title,
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        val meta = work.author ?: work.seriesTitle ?: work.kind.label
        Text(
            text = meta,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(6.dp))
    }
}

/** A horizontally-scrolling shelf built on LazyRow (only rendered when non-empty by callers). */
@Composable
fun Shelf(
    title: String,
    itemCount: Int,
    modifier: Modifier = Modifier,
    seeAllLabel: String? = null,
    onSeeAll: (() -> Unit)? = null,
    onTitleClick: (() -> Unit)? = null,
    content: LazyListScope.() -> Unit,
) {
    if (itemCount <= 0) return
    Column(modifier = modifier.fillMaxWidth().padding(vertical = 6.dp)) {
        SectionHeader(title = title, actionLabel = seeAllLabel, onAction = onSeeAll, onTitleClick = onTitleClick)
        LazyRow(
            contentPadding = PaddingValues(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
        )
    }
}

/** Grid/shelf tile for a library; shows cover art when the server provides it. */
@Composable
fun LibraryTile(
    library: LibraryDto,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector = Icons.Rounded.Collections,
) {
    val tv = LocalIsTelevision.current
    val tileShape = RoundedCornerShape(16.dp)
    FocusableSurface(
        onClick = onClick,
        shape = tileShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = modifier.width(if (tv) 220.dp else 200.dp),
    ) {
        Column {
            Box(modifier = Modifier.fillMaxWidth().height(if (tv) 128.dp else 112.dp)) {
                ArtworkImage(
                    path = library.coverUrl,
                    contentDescription = library.name,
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
                Spacer(Modifier.height(2.dp))
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusChip(text = library.kind.label)
                    if (library.entryCount != null) {
                        Text(
                            text = "${library.entryCount} ${if (library.space == dev.vundabar.mobile.core.network.dto.MediaSpace.Watch) "items" else "works"}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

/** Collection card for the Collections destination. */
@Composable
fun CollectionCard(
    collection: CollectionDto,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tv = LocalIsTelevision.current
    FocusableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = modifier.width(if (tv) 190.dp else 180.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp)) {
            Icon(
                Icons.Rounded.Collections,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(28.dp),
            )
            Spacer(Modifier.height(10.dp))
            Text(
                text = collection.name,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = "${collection.entryCount} entr${if (collection.entryCount == 1L) "y" else "ies"}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** Horizontal row used for compact list entries (episodes, collection entries, search hits). */
@Composable
fun ListThumbRow(
    title: String,
    subtitle: String,
    artworkPath: String?,
    seed: Long?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null,
    leadingBadge: String? = null,
) {
    FocusableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(modifier = Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(modifier = Modifier.size(64.dp, 92.dp).clip(RoundedCornerShape(10.dp))) {
                ArtworkImage(
                    path = artworkPath,
                    contentDescription = title,
                    seed = seed,
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = 10.dp,
                )
                if (leadingBadge != null) {
                    StatusChip(text = leadingBadge, modifier = Modifier.align(Alignment.BottomStart).padding(4.dp))
                }
            }
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle.isNotBlank()) {
                    Spacer(Modifier.height(2.dp))
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (trailing != null) {
                Spacer(Modifier.width(8.dp))
                trailing()
            }
        }
    }
}

/** Small option chip row item wrapper around M3 FilterChip for consistent spacing. */
@Composable
fun ChipItems(items: List<String>, modifier: Modifier = Modifier, content: @Composable (String) -> Unit) {
    LazyRow(
        modifier = modifier.fillMaxWidth(),
        contentPadding = PaddingValues(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(items) { item -> content(item) }
    }
}
