package dev.vundabar.mobile.feature.watch.player

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.AspectRatio
import androidx.compose.material.icons.rounded.Audiotrack
import androidx.compose.material.icons.rounded.Forward10
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.LockOpen
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PictureInPictureAlt
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Replay10
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.WatchChapterDto
import dev.vundabar.mobile.ui.components.formatDuration

/**
 * Hides status and navigation bars while the player is active using transient
 * swipe reveal, restoring them cleanly on dispose.
 */
@Composable
fun PlayerImmersiveEffect(activity: ComponentActivity?) {
    val view: View = LocalView.current
    DisposableEffect(activity, view) {
        val window = activity?.window
        if (window != null) {
            val controller = WindowCompat.getInsetsController(window, view)
            controller.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.systemBars())
        }
        onDispose {
            val win = activity?.window
            if (win != null) {
                WindowCompat.getInsetsController(win, view)
                    .show(WindowInsetsCompat.Type.systemBars())
            }
        }
    }
}

/**
 * Cinema Material 3 Expressive HUD overlay for [PlayerScreen]:
 * - Localized top & bottom contrast scrims (clear center for video).
 * - Compact top bar with Back, Title/Chapter metadata, PiP, and Lock.
 * - Centered expressive transport controls (−10s, morphing Play/Pause, +10s).
 * - Slim custom timeline scrubber with buffered bar, chapter tick marks, and
 *   quick-action pills (Subtitles, Audio, Speed, Aspect, Next chapter, Settings).
 */
@Composable
fun PlayerHudOverlay(
    visible: Boolean,
    state: PlayerUiState,
    plan: PlaybackInfo,
    chapter: WatchChapterDto?,
    nextChapterStart: Long?,
    positionMs: Long,
    durationMs: Long,
    bufferedAheadMs: Long,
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
    onSeekTo: (Long) -> Unit,
    onScrubChange: (Float) -> Unit,
    onScrubFinish: () -> Unit,
    onTogglePlayback: () -> Unit,
    onOpenSettingsTab: (PlayerSettingsTab) -> Unit,
) {
    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(),
        exit = fadeOut(),
        modifier = Modifier.fillMaxSize(),
    ) {
        val topScrim = Brush.verticalGradient(
            colors = listOf(Color.Black.copy(alpha = 0.72f), Color.Transparent),
        )
        val bottomScrim = Brush.verticalGradient(
            colors = listOf(Color.Transparent, Color.Black.copy(alpha = 0.80f)),
        )
        val bufferedFraction = if (durationMs > 0L) {
            ((positionMs + bufferedAheadMs).toFloat() / durationMs.toFloat()).coerceIn(0f, 1f)
        } else {
            0f
        }
        val chapterFractions = remember(plan.chapters, durationMs) {
            if (durationMs <= 0L) {
                emptyList()
            } else {
                plan.chapters
                    .map { (it.startMs.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f) }
                    .filter { it > 0.01f && it < 0.99f }
            }
        }

        Box(modifier = Modifier.fillMaxSize()) {
            // Top contrast scrim.
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(104.dp)
                    .align(Alignment.TopCenter)
                    .background(topScrim),
            )
            // Bottom contrast scrim.
            if (!controlsLocked) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(176.dp)
                        .align(Alignment.BottomCenter)
                        .background(bottomScrim),
                )
            }

            // Centered transport controls (Play/Pause + ±10s).
            if (!controlsLocked) {
                CenterTransportCluster(
                    isPlaying = isPlaying,
                    onSeekBack = { onSeekTo(positionMs - 10_000L) },
                    onTogglePlayback = onTogglePlayback,
                    onSeekForward = { onSeekTo(positionMs + 10_000L) },
                    modifier = Modifier.align(Alignment.Center),
                )
            }

            // Safe inset container keeping buttons clear of display cutouts & edge gestures.
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .displayCutoutPadding()
                    .padding(horizontal = 24.dp, vertical = 14.dp),
            ) {
                TopPlayerBar(
                    title = state.detail?.item?.title ?: "Now playing",
                    subtitle = buildString {
                        append(state.tierLabel.ifBlank { plan.tier.label })
                        if (state.qualityCap != PlayerQualityCap.Original) append(" · ${state.qualityCap.label}")
                        chapter?.let { ch -> append(" · ${ch.label}") }
                    },
                    controlsLocked = controlsLocked,
                    tv = tv,
                    canEnterPip = canEnterPip,
                    onBack = onBack,
                    onEnterPip = onEnterPip,
                    onToggleLock = onToggleLock,
                )

                Spacer(Modifier.weight(1f))

                if (!controlsLocked) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (playerError != null) {
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = MaterialTheme.colorScheme.errorContainer,
                                contentColor = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        "Playback problem: $playerError",
                                        style = MaterialTheme.typography.bodySmall,
                                        modifier = Modifier.weight(1f),
                                    )
                                    TextButton(onClick = onRetry) { Text("Retry") }
                                }
                            }
                        }
                        if (state.message != null) {
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.92f),
                                modifier = Modifier.widthIn(max = 460.dp),
                            ) {
                                Text(
                                    state.message,
                                    style = MaterialTheme.typography.bodySmall,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                )
                            }
                        }
                        if (state.ended) {
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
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
                        if (previewPosMs != null && state.trickplay != null) {
                            Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                                TrickplayPreviewBubble(
                                    manifest = state.trickplay,
                                    positionMs = previewPosMs,
                                    baseUrl = state.baseUrl,
                                )
                            }
                        }

                        PlayerTimelineScrubber(
                            fraction = fraction,
                            bufferedFraction = bufferedFraction,
                            chapterFractions = chapterFractions,
                            onScrubChange = onScrubChange,
                            onScrubFinish = onScrubFinish,
                        )

                        BottomActionBar(
                            positionText = formatDuration(previewPosMs ?: positionMs),
                            durationText = formatDuration(durationMs),
                            playbackSpeed = state.playbackSpeed,
                            aspectLabel = state.aspectMode.label,
                            hasSubtitles = state.selectedSubtitle != null,
                            nextChapterStart = if (!state.ended) nextChapterStart else null,
                            onSeekTo = onSeekTo,
                            onOpenSettingsTab = onOpenSettingsTab,
                        )
                    }
                }
            }
        }
    }
}

/** Floating bottom-right Skip Intro pill that appears automatically during intros. */
@Composable
fun FloatingSkipIntroPill(
    visible: Boolean,
    hudVisible: Boolean,
    onSkip: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val bottomPad by animateDpAsState(
        targetValue = if (hudVisible) 118.dp else 24.dp,
        label = "skipIntroBottom",
    )
    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(),
        exit = fadeOut(),
        modifier = modifier
            .displayCutoutPadding()
            .padding(end = 24.dp, bottom = bottomPad),
    ) {
        FilledTonalButton(
            onClick = onSkip,
            shape = RoundedCornerShape(16.dp),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
        ) {
            Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(6.dp))
            Text("Skip intro", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
        }
    }
}

@Composable
private fun TopPlayerBar(
    title: String,
    subtitle: String,
    controlsLocked: Boolean,
    tv: Boolean,
    canEnterPip: Boolean,
    onBack: () -> Unit,
    onEnterPip: () -> Unit,
    onToggleLock: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (!controlsLocked) {
            IconButton(
                onClick = onBack,
                colors = IconButtonDefaults.iconButtonColors(contentColor = Color.White),
            ) {
                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = Color.White,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.labelSmall,
                    color = Color.White.copy(alpha = 0.78f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!tv && canEnterPip) {
                IconButton(
                    onClick = onEnterPip,
                    colors = IconButtonDefaults.iconButtonColors(contentColor = Color.White),
                ) {
                    Icon(Icons.Rounded.PictureInPictureAlt, contentDescription = "Picture in picture")
                }
            }
        } else {
            Spacer(Modifier.weight(1f))
        }
        if (!tv) {
            Surface(
                shape = CircleShape,
                color = if (controlsLocked) {
                    MaterialTheme.colorScheme.secondaryContainer
                } else {
                    Color.Black.copy(alpha = 0.36f)
                },
                contentColor = if (controlsLocked) {
                    MaterialTheme.colorScheme.onSecondaryContainer
                } else {
                    Color.White
                },
            ) {
                IconButton(onClick = onToggleLock) {
                    Icon(
                        imageVector = if (controlsLocked) Icons.Rounded.Lock else Icons.Rounded.LockOpen,
                        contentDescription = if (controlsLocked) "Unlock controls" else "Lock controls",
                    )
                }
            }
        }
    }
}

@Composable
private fun CenterTransportCluster(
    isPlaying: Boolean,
    onSeekBack: () -> Unit,
    onTogglePlayback: () -> Unit,
    onSeekForward: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // Expressive M3 shape morph: rounded-square while playing, full circle while paused.
    val playCorner by animateDpAsState(
        targetValue = if (isPlaying) 22.dp else 34.dp,
        label = "playButtonCorner",
    )
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(28.dp),
    ) {
        Surface(
            shape = CircleShape,
            color = Color.Black.copy(alpha = 0.42f),
            contentColor = Color.White,
        ) {
            IconButton(onClick = onSeekBack, modifier = Modifier.size(52.dp)) {
                Icon(Icons.Rounded.Replay10, contentDescription = "Back 10 seconds", modifier = Modifier.size(30.dp))
            }
        }
        FilledTonalIconButton(
            onClick = onTogglePlayback,
            shape = RoundedCornerShape(playCorner),
            modifier = Modifier.size(68.dp),
        ) {
            Icon(
                imageVector = if (isPlaying) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                contentDescription = if (isPlaying) "Pause" else "Play",
                modifier = Modifier.size(36.dp),
            )
        }
        Surface(
            shape = CircleShape,
            color = Color.Black.copy(alpha = 0.42f),
            contentColor = Color.White,
        ) {
            IconButton(onClick = onSeekForward, modifier = Modifier.size(52.dp)) {
                Icon(Icons.Rounded.Forward10, contentDescription = "Forward 10 seconds", modifier = Modifier.size(30.dp))
            }
        }
    }
}

/** Slim M3 video scrubber with buffered track, chapter ticks, and 48dp touch height. */
@Composable
private fun PlayerTimelineScrubber(
    fraction: Float,
    bufferedFraction: Float,
    chapterFractions: List<Float>,
    onScrubChange: (Float) -> Unit,
    onScrubFinish: () -> Unit,
) {
    var dragging by remember { mutableStateOf(false) }
    val trackHeight by animateDpAsState(targetValue = if (dragging) 6.dp else 4.dp, label = "scrubberTrack")
    val thumbRadius by animateDpAsState(targetValue = if (dragging) 9.dp else 7.dp, label = "scrubberThumb")
    val activeColor = MaterialTheme.colorScheme.primary
    val clamped = fraction.coerceIn(0f, 1f)
    val clampedBuf = bufferedFraction.coerceIn(clamped, 1f)

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .semantics {
                contentDescription = "Playback timeline"
                progressBarRangeInfo = ProgressBarRangeInfo(clamped, 0f..1f)
            }
            .pointerInput(Unit) {
                detectTapGestures { offset ->
                    val w = size.width.coerceAtLeast(1).toFloat()
                    onScrubChange((offset.x / w).coerceIn(0f, 1f))
                    onScrubFinish()
                }
            }
            .pointerInput(Unit) {
                detectHorizontalDragGestures(
                    onDragStart = { offset ->
                        dragging = true
                        val w = size.width.coerceAtLeast(1).toFloat()
                        onScrubChange((offset.x / w).coerceIn(0f, 1f))
                    },
                    onDragEnd = {
                        dragging = false
                        onScrubFinish()
                    },
                    onDragCancel = {
                        dragging = false
                        onScrubFinish()
                    },
                    onHorizontalDrag = { change, _ ->
                        change.consume()
                        val w = size.width.coerceAtLeast(1).toFloat()
                        onScrubChange((change.position.x / w).coerceIn(0f, 1f))
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxWidth().height(20.dp)) {
            val hPx = trackHeight.toPx()
            val y = (size.height - hPx) / 2f
            val corner = CornerRadius(hPx / 2f, hPx / 2f)

            // Inactive track.
            drawRoundRect(
                color = Color.White.copy(alpha = 0.28f),
                topLeft = Offset(0f, y),
                size = Size(size.width, hPx),
                cornerRadius = corner,
            )
            // Buffered bar.
            if (clampedBuf > 0f) {
                drawRoundRect(
                    color = Color.White.copy(alpha = 0.48f),
                    topLeft = Offset(0f, y),
                    size = Size(size.width * clampedBuf, hPx),
                    cornerRadius = corner,
                )
            }
            // Active progress.
            val activeW = size.width * clamped
            if (activeW > 0f) {
                drawRoundRect(
                    color = activeColor,
                    topLeft = Offset(0f, y),
                    size = Size(activeW, hPx),
                    cornerRadius = corner,
                )
            }
            // Chapter ticks.
            chapterFractions.forEach { tick ->
                val x = size.width * tick
                drawRect(
                    color = Color.Black.copy(alpha = 0.65f),
                    topLeft = Offset(x - 1.dp.toPx(), y),
                    size = Size(2.dp.toPx(), hPx),
                )
            }
            // Thumb.
            val thumbX = activeW.coerceIn(thumbRadius.toPx(), (size.width - thumbRadius.toPx()).coerceAtLeast(thumbRadius.toPx()))
            drawCircle(
                color = activeColor,
                radius = thumbRadius.toPx(),
                center = Offset(thumbX, size.height / 2f),
            )
        }
    }
}

@Composable
private fun BottomActionBar(
    positionText: String,
    durationText: String,
    playbackSpeed: Float,
    aspectLabel: String,
    hasSubtitles: Boolean,
    nextChapterStart: Long?,
    onSeekTo: (Long) -> Unit,
    onOpenSettingsTab: (PlayerSettingsTab) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            text = "$positionText / $durationText",
            style = MaterialTheme.typography.labelMedium,
            color = Color.White,
            fontWeight = FontWeight.Medium,
        )
        Spacer(Modifier.weight(1f))
        if (nextChapterStart != null) {
            QuickHudChip(
                icon = Icons.Rounded.SkipNext,
                label = "Next ch.",
                onClick = { onSeekTo(nextChapterStart) },
            )
        }
        QuickHudChip(
            icon = Icons.Rounded.Subtitles,
            label = if (hasSubtitles) "CC" else null,
            contentDescription = "Subtitles",
            active = hasSubtitles,
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Tracks) },
        )
        QuickHudChip(
            icon = Icons.Rounded.Audiotrack,
            label = null,
            contentDescription = "Audio tracks",
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Tracks) },
        )
        QuickHudChip(
            icon = Icons.Rounded.Speed,
            label = if (kotlin.math.abs(playbackSpeed - 1f) > 0.01f) "%.2g×".format(playbackSpeed) else null,
            contentDescription = "Playback speed",
            active = kotlin.math.abs(playbackSpeed - 1f) > 0.01f,
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Playback) },
        )
        QuickHudChip(
            icon = Icons.Rounded.AspectRatio,
            label = if (aspectLabel != "Fit") aspectLabel else null,
            contentDescription = "Display and aspect ratio",
            active = aspectLabel != "Fit",
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Display) },
        )
        QuickHudChip(
            icon = Icons.Rounded.Tune,
            label = null,
            contentDescription = "Playback settings",
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Playback) },
        )
    }
}

@Composable
private fun QuickHudChip(
    icon: ImageVector,
    label: String?,
    contentDescription: String? = label,
    active: Boolean = false,
    onClick: () -> Unit,
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(12.dp),
        color = if (active) {
            MaterialTheme.colorScheme.secondaryContainer
        } else {
            Color.Black.copy(alpha = 0.36f)
        },
        contentColor = if (active) {
            MaterialTheme.colorScheme.onSecondaryContainer
        } else {
            Color.White
        },
        modifier = Modifier.heightIn(min = 48.dp),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Icon(icon, contentDescription = contentDescription, modifier = Modifier.size(18.dp))
            if (label != null) {
                Text(label, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Medium)
            }
        }
    }
}
