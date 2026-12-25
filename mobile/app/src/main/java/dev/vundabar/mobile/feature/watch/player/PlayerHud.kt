package dev.vundabar.mobile.feature.watch.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Forward10
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.LockOpen
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PictureInPictureAlt
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Replay10
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.WatchChapterDto
import dev.vundabar.mobile.core.network.dto.WatchSegmentDto
import dev.vundabar.mobile.ui.components.formatDuration

/** Top + bottom M3 HUD overlay for [PlayerScreen] (auto-hidden during playback and PiP). */
@Composable
fun PlayerHudOverlay(
    state: PlayerUiState,
    plan: PlaybackInfo,
    chapter: WatchChapterDto?,
    intro: WatchSegmentDto?,
    nextChapterStart: Long?,
    positionMs: Long,
    durationMs: Long,
    fraction: Float,
    previewPosMs: Long?,
    isPlaying: Boolean,
    controlsLocked: Boolean,
    tv: Boolean,
    canEnterPip: Boolean,
    playerError: String?,
    onBack: () -> Unit,
    onEnterPip: () -> Unit,
    onToggleLock: () -> Unit,
    onRetry: () -> Unit,
    onOpenNext: (Long) -> Unit,
    onReplay: () -> Unit,
    onSkipIntro: (Long) -> Unit,
    onSeekTo: (Long) -> Unit,
    onScrubChange: (Float) -> Unit,
    onScrubFinish: () -> Unit,
    onTogglePlayback: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 12.dp, vertical = 8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!controlsLocked) {
                Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                }
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.weight(1f),
                ) {
                    Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) {
                        Text(
                            text = state.detail?.item?.title ?: "Now playing",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = buildString {
                                append(state.tierLabel.ifBlank { plan.tier.label })
                                if (state.qualityCap != PlayerQualityCap.Original) append(" · ${state.qualityCap.label}")
                                chapter?.let { ch -> append(" · ${ch.label}") }
                            },
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (!tv && canEnterPip) {
                    Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                        IconButton(onClick = onEnterPip) {
                            Icon(Icons.Rounded.PictureInPictureAlt, contentDescription = "Picture in picture")
                        }
                    }
                }
            } else {
                Spacer(Modifier.weight(1f))
            }
            if (!tv) {
                Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                    IconButton(onClick = onToggleLock) {
                        Icon(
                            imageVector = if (controlsLocked) Icons.Rounded.Lock else Icons.Rounded.LockOpen,
                            contentDescription = if (controlsLocked) "Unlock controls" else "Lock controls",
                        )
                    }
                }
            }
        }

        Spacer(Modifier.weight(1f))

        if (!controlsLocked) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (playerError != null) {
                    Surface(
                        shape = RoundedCornerShape(12.dp),
                        color = MaterialTheme.colorScheme.errorContainer,
                        contentColor = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(modifier = Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text("Playback problem: $playerError", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                            TextButton(onClick = onRetry) { Text("Retry") }
                        }
                    }
                }
                if (state.message != null) {
                    Surface(
                        shape = RoundedCornerShape(12.dp),
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(state.message, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(10.dp))
                    }
                }
                if (state.ended) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        state.detail?.nextEpisode?.let { next ->
                            FilledTonalButton(onClick = { onOpenNext(next.id) }) {
                                Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Next episode")
                            }
                        }
                        FilledTonalButton(onClick = onReplay) { Text("Replay") }
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (intro != null) {
                        FilledTonalButton(onClick = { onSkipIntro(intro.endMs) }) {
                            Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Skip intro")
                        }
                    }
                    if (nextChapterStart != null && !state.ended) {
                        FilledTonalButton(onClick = { onSeekTo(nextChapterStart) }) {
                            Text("Next chapter")
                        }
                    }
                }
                if (previewPosMs != null && state.trickplay != null) {
                    Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        TrickplayPreviewBubble(
                            manifest = state.trickplay,
                            positionMs = previewPosMs,
                            baseUrl = state.baseUrl,
                        )
                    }
                }
                Slider(
                    value = fraction,
                    onValueChange = onScrubChange,
                    onValueChangeFinished = onScrubFinish,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(formatDuration(previewPosMs ?: positionMs), style = MaterialTheme.typography.labelMedium, color = Color.White)
                    Spacer(Modifier.weight(1f))
                    Text(formatDuration(durationMs), style = MaterialTheme.typography.labelMedium, color = Color.White)
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = { onSeekTo(positionMs - 10_000L) }) {
                        Icon(Icons.Rounded.Replay10, contentDescription = "Back 10 seconds", tint = Color.White, modifier = Modifier.size(30.dp))
                    }
                    FilledTonalIconButton(onClick = onTogglePlayback, modifier = Modifier.size(60.dp)) {
                        Icon(
                            imageVector = if (isPlaying) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                            contentDescription = if (isPlaying) "Pause" else "Play",
                            modifier = Modifier.size(32.dp),
                        )
                    }
                    IconButton(onClick = { onSeekTo(positionMs + 10_000L) }) {
                        Icon(Icons.Rounded.Forward10, contentDescription = "Forward 10 seconds", tint = Color.White, modifier = Modifier.size(30.dp))
                    }
                    IconButton(onClick = onOpenSettings) {
                        Icon(Icons.Rounded.Tune, contentDescription = "Tracks and playback settings", tint = Color.White, modifier = Modifier.size(28.dp))
                    }
                }
            }
        }
    }
}
