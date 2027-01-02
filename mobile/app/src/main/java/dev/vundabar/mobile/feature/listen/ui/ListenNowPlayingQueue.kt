package dev.vundabar.mobile.feature.listen.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackState
import dev.vundabar.mobile.feature.listen.playback.ListenQueueTrack
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatDuration

/**
 * Queue section of Now Playing: header with Clear, empty state and rows that
 * support selecting (tap), removing, moving up/down (overflow menu) and a
 * confirmed Clear action. Extracted from `ListenNowPlayingScreen.kt` to keep
 * each source file under the 800-LOC modularity cap.
 */

internal fun LazyListScope.nowPlayingQueueItems(
    state: ListenPlaybackState,
    onPlayIndex: (Int) -> Unit,
    onRemoveAt: (Int) -> Unit,
    onMove: (Int, Int) -> Unit,
    onRequestClear: () -> Unit,
) {
    item(key = "queue-header") {
        SectionHeader(
            title = "Queue",
            subtitle = if (state.queue.isEmpty()) {
                "Empty"
            } else {
                "${state.queue.size} track${if (state.queue.size == 1) "" else "s"}"
            },
            actionLabel = if (state.queue.isNotEmpty()) "Clear queue" else null,
            onAction = if (state.queue.isNotEmpty()) onRequestClear else null,
        )
    }
    if (state.queue.isEmpty()) {
        item(key = "queue-empty") {
            EmptyState(
                title = "Queue is empty",
                message = "Play an album, artist or track from your library to build the queue.",
                icon = Icons.AutoMirrored.Rounded.QueueMusic,
            )
        }
    } else {
        itemsIndexed(
            state.queue,
            key = { index, _ -> listenQueueItemKey(state.queue, index) },
        ) { index, track ->
            QueueRow(
                track = track,
                isCurrent = index == state.currentIndex,
                isPlaying = state.isPlaying && index == state.currentIndex,
                canMoveUp = index > 0,
                canMoveDown = index < state.queue.lastIndex,
                onPlay = { onPlayIndex(index) },
                onRemove = { onRemoveAt(index) },
                onMoveUp = { nextQueueMoveIndex(index, -1, state.queue.size)?.let { onMove(index, it) } },
                onMoveDown = { nextQueueMoveIndex(index, 1, state.queue.size)?.let { onMove(index, it) } },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
            )
        }
    }
}

@Composable
private fun QueueRow(
    track: ListenQueueTrack,
    isCurrent: Boolean,
    isPlaying: Boolean,
    canMoveUp: Boolean,
    canMoveDown: Boolean,
    onPlay: () -> Unit,
    onRemove: () -> Unit,
    onMoveUp: () -> Unit,
    onMoveDown: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = ListenCardShape
    val interactions = remember { MutableInteractionSource() }
    var menuOpen by remember { mutableStateOf(false) }
    val container = if (isCurrent) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.surfaceContainerLow
    val borderColor = if (isCurrent) {
        MaterialTheme.colorScheme.primary.copy(alpha = 0.55f)
    } else {
        listenOutlineColor()
    }
    Row(
        modifier = modifier
            .background(container, shape)
            .border(1.dp, borderColor, shape),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 56.dp)
                .focusHighlight(shape, matchDescendants = false)
                .clip(shape)
                .clickable(
                    interactionSource = interactions,
                    indication = ripple(),
                    role = Role.Button,
                    onClickLabel = if (isCurrent) "Replay track" else "Play track",
                    onClick = onPlay,
                )
                .semantics {
                    selected = isCurrent
                    contentDescription = if (isCurrent) {
                        "Play ${track.title} by ${track.artist.ifBlank { "Unknown Artist" }}, now playing"
                    } else {
                        "Play ${track.title} by ${track.artist.ifBlank { "Unknown Artist" }}"
                    }
                }
                .padding(start = 8.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(modifier = Modifier.size(40.dp)) {
                ArtworkImage(
                    path = track.coverUrl,
                    contentDescription = "",
                    seed = listenFallbackSeed(track.id),
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = 8.dp,
                    monogram = track.title,
                )
                if (isCurrent) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.align(Alignment.BottomEnd).padding(1.dp),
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
                    text = buildString {
                        if (isCurrent) append("Now playing · ")
                        append(track.artist.trim().ifBlank { "Unknown Artist" })
                        if (track.durationMs > 0L) append(" · ${formatDuration(track.durationMs)}")
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        IconButton(
            onClick = onRemove,
            modifier = Modifier.focusHighlight(CircleShape),
        ) {
            Icon(
                imageVector = Icons.Rounded.DeleteOutline,
                contentDescription = "Remove ${track.title} from queue",
            )
        }
        Box {
            IconButton(
                onClick = { menuOpen = true },
                modifier = Modifier.focusHighlight(CircleShape),
            ) {
                Icon(
                    imageVector = Icons.Rounded.MoreVert,
                    contentDescription = "Queue options for ${track.title}",
                )
            }
            DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                DropdownMenuItem(
                    text = { Text("Move up") },
                    enabled = canMoveUp,
                    leadingIcon = { Icon(Icons.Rounded.KeyboardArrowUp, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        onMoveUp()
                    },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                )
                DropdownMenuItem(
                    text = { Text("Move down") },
                    enabled = canMoveDown,
                    leadingIcon = { Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        onMoveDown()
                    },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                )
                DropdownMenuItem(
                    text = { Text("Play now") },
                    enabled = !isCurrent,
                    leadingIcon = { Icon(Icons.Rounded.PlayArrow, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        onPlay()
                    },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                )
                DropdownMenuItem(
                    text = { Text("Remove from queue") },
                    leadingIcon = { Icon(Icons.Rounded.Close, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        onRemove()
                    },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                )
            }
        }
    }
}

@Composable
internal fun ClearQueueDialog(
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Clear queue?") },
        text = { Text("Playback will stop and the queue will be emptied. Progress so far is saved.") },
        confirmButton = {
            TextButton(
                onClick = onConfirm,
                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) { Text("Clear queue") }
        },
        dismissButton = {
            TextButton(
                onClick = onDismiss,
                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) { Text("Cancel") }
        },
    )
}
