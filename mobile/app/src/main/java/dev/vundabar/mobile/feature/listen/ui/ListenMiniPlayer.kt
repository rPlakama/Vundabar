package dev.vundabar.mobile.feature.listen.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.focusHighlight

/**
 * Compact persistent playback bar shown above the shell chrome on every
 * non-immersive route while a queue is loaded. It is a pure M3 tonal surface
 * (no glass/blur/glow): thin progress hairline, 1:1 cover, title/artist,
 * 48dp play/pause and next targets, and a whole-row tap that opens Now Playing.
 * The whole row and each icon button carry visible D-pad focus rings so the
 * bar stays operable on TV without disturbing shell focus order.
 *
 * State is collected here (not in the shell) so 250 ms position updates only
 * recompose this compact bar, never the Scaffold/NavHost host.
 */
@Composable
fun ListenMiniPlayer(
    player: ListenPlayerViewModel,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
    applyNavigationBarInset: Boolean = false,
) {
    val state by player.state.collectAsStateWithLifecycle()
    val current = state.current ?: return
    if (state.queue.isEmpty()) return
    val durationMs = state.durationMs.takeIf { it > 0L } ?: current.durationMs.coerceAtLeast(0L)
    val fraction = if (durationMs > 0L) {
        (state.positionMs.coerceIn(0L, durationMs).toFloat() / durationMs.toFloat())
    } else {
        0f
    }
    val interactions = remember { MutableInteractionSource() }
    val playing = state.isPlaying || state.isBuffering

    Surface(
        modifier = modifier.fillMaxWidth(),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .then(if (applyNavigationBarInset) Modifier.navigationBarsPadding() else Modifier),
        ) {
            LinearProgressIndicator(
                progress = { fraction },
                modifier = Modifier.fillMaxWidth().height(2.dp),
                color = MaterialTheme.colorScheme.primary,
                trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 64.dp)
                    .padding(start = 12.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp)
                        .focusHighlight(RoundedCornerShape(10.dp), matchDescendants = false)
                        .clip(RoundedCornerShape(10.dp))
                        .clickable(
                            interactionSource = interactions,
                            indication = ripple(),
                            role = Role.Button,
                            onClickLabel = "Open Now Playing",
                            onClick = onOpen,
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ArtworkImage(
                        path = current.coverUrl,
                        contentDescription = "",
                        seed = listenFallbackSeed(current.id),
                        modifier = Modifier.size(44.dp),
                        cornerRadius = 8.dp,
                        monogram = current.title,
                    )
                    Spacer(Modifier.width(10.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                text = current.title,
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            if (state.isBuffering) {
                                Spacer(Modifier.width(6.dp))
                                CircularProgressIndicator(
                                    modifier = Modifier.size(14.dp),
                                    strokeWidth = 2.dp,
                                    color = MaterialTheme.colorScheme.primary,
                                )
                            }
                        }
                        Text(
                            text = buildString {
                                append(current.artist.trim().ifBlank { "Unknown Artist" })
                                current.album.takeIf { it.isNotBlank() }?.let { append(" · $it") }
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                IconButton(
                    onClick = player::togglePlayPause,
                    modifier = Modifier.focusHighlight(CircleShape),
                ) {
                    Icon(
                        imageVector = if (playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                        contentDescription = if (playing) "Pause ${current.title}" else "Play ${current.title}",
                    )
                }
                IconButton(
                    onClick = player::next,
                    modifier = Modifier.focusHighlight(CircleShape),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.SkipNext,
                        contentDescription = "Next track",
                    )
                }
            }
        }
    }
}
