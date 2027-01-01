package dev.vundabar.mobile.feature.watch.player

import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.material.icons.rounded.SkipPrevious
import androidx.compose.material3.FilledTonalButton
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
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.WatchChapterDto
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.focusHighlight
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
 * - Slim custom timeline scrubber + bottom quick-action chips in [PlayerHudControls.kt].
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
    hasSkipIntro: Boolean,
    upNextBannerActive: Boolean = false,
    focusRefs: PlayerFocusRefs,
    onBack: () -> Unit,
    onEnterPip: () -> Unit,
    onToggleLock: () -> Unit,
    onRetry: () -> Unit,
    onOpenEpisode: (Long) -> Unit,
    onOpenNext: (Long) -> Unit,
    onReplay: () -> Unit,
    onSeekTo: (Long) -> Unit,
    onStepSeek: (Long) -> Unit,
    onScrubChange: (Float) -> Unit,
    onScrubFinish: () -> Unit,
    onTogglePlayback: () -> Unit,
    onToggleOrientation: () -> Unit,
    onOpenSettingsTab: (PlayerSettingsTab) -> Unit,
    onDismissHud: () -> Unit,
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
        val hasEndedNextInHud = state.ended && state.detail?.nextEpisode != null && !upNextBannerActive
        val auxiliaryTarget = focusRefs.auxiliaryRequester(
            controlsLocked = controlsLocked,
            hasError = playerError != null,
            upNextBannerVisible = upNextBannerActive,
            hasSkipIntro = hasSkipIntro,
            ended = state.ended,
        )
        val centerDownTarget = auxiliaryTarget ?: focusRefs.scrubber
        val scrubberUpTarget = auxiliaryTarget ?: focusRefs.centerPlay

        Box(modifier = Modifier.fillMaxSize()) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(104.dp)
                    .align(Alignment.TopCenter)
                    .background(topScrim),
            )
            if (!controlsLocked) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(176.dp)
                        .align(Alignment.BottomCenter)
                        .background(bottomScrim),
                )
            }

            if (!controlsLocked) {
                val showEpisodeNav = state.detail?.item?.isEpisode == true ||
                    state.detail?.previousEpisode != null ||
                    state.detail?.nextEpisode != null
                CenterTransportCluster(
                    isPlaying = isPlaying,
                    showEpisodeNav = showEpisodeNav,
                    previousEpisode = state.detail?.previousEpisode,
                    nextEpisode = state.detail?.nextEpisode,
                    focusRefs = focusRefs,
                    downTarget = centerDownTarget,
                    onOpenEpisode = onOpenEpisode,
                    onSeekBack = { onStepSeek(-10_000L) },
                    onTogglePlayback = onTogglePlayback,
                    onSeekForward = { onStepSeek(10_000L) },
                    modifier = Modifier.align(Alignment.Center),
                )
            }

            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .displayCutoutPadding()
                    .padding(horizontal = 24.dp, vertical = 14.dp),
            ) {
                TopPlayerBar(
                    title = state.detail?.item?.title ?: stringResource(R.string.player_now_playing),
                    subtitle = buildString {
                        append(state.tierLabel.ifBlank { plan.tier.label })
                        if (state.qualityCap != PlayerQualityCap.Original) append(" · ${state.qualityCap.label}")
                        chapter?.let { ch -> append(" · ${ch.label}") }
                    },
                    controlsLocked = controlsLocked,
                    tv = tv,
                    canEnterPip = canEnterPip,
                    focusRefs = focusRefs,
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
                                        stringResource(R.string.player_problem, playerError),
                                        style = MaterialTheme.typography.bodySmall,
                                        modifier = Modifier.weight(1f),
                                    )
                                    TextButton(
                                        onClick = onRetry,
                                        modifier = Modifier
                                            .focusRequester(focusRefs.auxiliary)
                                            .focusProperties {
                                                up = focusRefs.centerPlay
                                                down = focusRefs.scrubber
                                            }
                                            .focusHighlight(FocusHighlightDefaults.ButtonShape),
                                    ) { Text(stringResource(R.string.common_retry)) }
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
                                val nextEp = state.detail?.nextEpisode?.takeIf { hasEndedNextInHud }
                                nextEp?.let { next ->
                                    FilledTonalButton(
                                        onClick = { onOpenNext(next.id) },
                                        modifier = Modifier
                                            .then(if (playerError == null) Modifier.focusRequester(focusRefs.auxiliary) else Modifier)
                                            .focusProperties {
                                                up = focusRefs.centerPlay
                                                down = focusRefs.scrubber
                                            }
                                            .focusHighlight(FocusHighlightDefaults.ButtonShape),
                                    ) {
                                        Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(18.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text(stringResource(R.string.player_next_episode))
                                    }
                                }
                                FilledTonalButton(
                                    onClick = onReplay,
                                    modifier = Modifier
                                        .then(if (playerError == null && nextEp == null) Modifier.focusRequester(focusRefs.auxiliary) else Modifier)
                                        .focusProperties {
                                            up = focusRefs.centerPlay
                                            down = focusRefs.scrubber
                                            if (upNextBannerActive && nextEp == null) left = focusRefs.upNextDismiss
                                        }
                                        .focusHighlight(FocusHighlightDefaults.ButtonShape),
                                ) { Text(stringResource(R.string.common_replay)) }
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
                            focusRequester = focusRefs.scrubber,
                            upTarget = scrubberUpTarget,
                            downTarget = focusRefs.bottomFirst,
                            onStepSeek = onStepSeek,
                            onTogglePlayback = onTogglePlayback,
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
                            showOrientationToggle = !tv,
                            orientationMode = state.orientationMode,
                            focusRefs = focusRefs,
                            onSeekTo = onSeekTo,
                            onToggleOrientation = onToggleOrientation,
                            onOpenSettingsTab = onOpenSettingsTab,
                            onDismissHud = onDismissHud,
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
    focusRequester: FocusRequester? = null,
    upTarget: FocusRequester? = null,
    downTarget: FocusRequester? = null,
    leftTarget: FocusRequester? = null,
) {
    val bottomPad by animateDpAsState(
        targetValue = if (hudVisible) 118.dp else 24.dp,
        label = "skipIntroBottom",
    )
    val pillShape = RoundedCornerShape(16.dp)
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
            shape = pillShape,
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
            modifier = Modifier
                .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                .focusProperties {
                    if (upTarget != null) up = upTarget
                    if (downTarget != null) down = downTarget
                    if (leftTarget != null) left = leftTarget
                }
                .focusHighlight(pillShape),
        ) {
            Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(6.dp))
            Text(stringResource(R.string.player_skip_intro), style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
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
    focusRefs: PlayerFocusRefs,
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
                modifier = Modifier
                    .focusRequester(focusRefs.topBack)
                    .focusProperties {
                        up = FocusRequester.Cancel
                        down = focusRefs.centerPlay
                    }
                    .focusHighlight(CircleShape),
            ) {
                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = stringResource(R.string.common_back))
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
                    modifier = Modifier
                        .focusProperties {
                            up = FocusRequester.Cancel
                            down = focusRefs.centerPlay
                        }
                        .focusHighlight(CircleShape),
                ) {
                    Icon(Icons.Rounded.PictureInPictureAlt, contentDescription = stringResource(R.string.player_pip))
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
                IconButton(
                    onClick = onToggleLock,
                    modifier = Modifier
                        .focusProperties {
                            up = FocusRequester.Cancel
                            if (!controlsLocked) down = focusRefs.centerPlay
                        }
                        .focusHighlight(CircleShape),
                ) {
                    Icon(
                        imageVector = if (controlsLocked) Icons.Rounded.Lock else Icons.Rounded.LockOpen,
                        contentDescription = stringResource(
                            if (controlsLocked) R.string.player_unlock_controls else R.string.player_lock_controls,
                        ),
                    )
                }
            }
        }
    }
}

@Composable
private fun CenterTransportCluster(
    isPlaying: Boolean,
    showEpisodeNav: Boolean,
    previousEpisode: WatchItemCard?,
    nextEpisode: WatchItemCard?,
    focusRefs: PlayerFocusRefs,
    downTarget: FocusRequester,
    onOpenEpisode: (Long) -> Unit,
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
    val playShape = RoundedCornerShape(playCorner)
    val hasPrev = previousEpisode != null
    val hasNext = nextEpisode != null
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(if (showEpisodeNav) 18.dp else 28.dp),
    ) {
        if (showEpisodeNav) {
            Surface(
                shape = CircleShape,
                color = Color.Black.copy(alpha = if (hasPrev) 0.42f else 0.22f),
                contentColor = Color.White.copy(alpha = if (hasPrev) 1f else 0.38f),
            ) {
                IconButton(
                    onClick = { previousEpisode?.let { onOpenEpisode(it.id) } },
                    enabled = hasPrev,
                    modifier = Modifier
                        .size(48.dp)
                        .focusRequester(focusRefs.centerPrevEp)
                        .focusProperties {
                            up = focusRefs.topBack
                            down = downTarget
                            left = FocusRequester.Cancel
                            right = focusRefs.centerBack
                        }
                        .focusHighlight(CircleShape),
                ) {
                    Icon(
                        Icons.Rounded.SkipPrevious,
                        contentDescription = stringResource(R.string.player_prev_episode),
                        modifier = Modifier.size(28.dp),
                    )
                }
            }
        }
        Surface(
            shape = CircleShape,
            color = Color.Black.copy(alpha = 0.42f),
            contentColor = Color.White,
        ) {
            IconButton(
                onClick = onSeekBack,
                modifier = Modifier
                    .size(52.dp)
                    .focusRequester(focusRefs.centerBack)
                    .focusProperties {
                        up = focusRefs.topBack
                        down = downTarget
                        left = if (showEpisodeNav && hasPrev) focusRefs.centerPrevEp else FocusRequester.Cancel
                        right = focusRefs.centerPlay
                    }
                    .focusHighlight(CircleShape),
            ) {
                Icon(Icons.Rounded.Replay10, contentDescription = stringResource(R.string.player_seek_back_10), modifier = Modifier.size(30.dp))
            }
        }
        IconButton(
            onClick = onTogglePlayback,
            colors = IconButtonDefaults.iconButtonColors(contentColor = Color.White),
            modifier = Modifier
                .size(68.dp)
                .focusRequester(focusRefs.centerPlay)
                .focusProperties {
                    up = focusRefs.topBack
                    down = downTarget
                    left = focusRefs.centerBack
                    right = focusRefs.centerForward
                }
                .focusHighlight(playShape),
        ) {
            Icon(
                imageVector = if (isPlaying) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                contentDescription = stringResource(if (isPlaying) R.string.common_pause else R.string.common_play),
                modifier = Modifier.size(48.dp),
            )
        }
        Surface(
            shape = CircleShape,
            color = Color.Black.copy(alpha = 0.42f),
            contentColor = Color.White,
        ) {
            IconButton(
                onClick = onSeekForward,
                modifier = Modifier
                    .size(52.dp)
                    .focusRequester(focusRefs.centerForward)
                    .focusProperties {
                        up = focusRefs.topBack
                        down = downTarget
                        left = focusRefs.centerPlay
                        right = if (showEpisodeNav && hasNext) focusRefs.centerNextEp else FocusRequester.Cancel
                    }
                    .focusHighlight(CircleShape),
            ) {
                Icon(Icons.Rounded.Forward10, contentDescription = stringResource(R.string.player_seek_forward_10), modifier = Modifier.size(30.dp))
            }
        }
        if (showEpisodeNav) {
            Surface(
                shape = CircleShape,
                color = Color.Black.copy(alpha = if (hasNext) 0.42f else 0.22f),
                contentColor = Color.White.copy(alpha = if (hasNext) 1f else 0.38f),
            ) {
                IconButton(
                    onClick = { nextEpisode?.let { onOpenEpisode(it.id) } },
                    enabled = hasNext,
                    modifier = Modifier
                        .size(48.dp)
                        .focusRequester(focusRefs.centerNextEp)
                        .focusProperties {
                            up = focusRefs.topBack
                            down = downTarget
                            left = focusRefs.centerForward
                            right = FocusRequester.Cancel
                        }
                        .focusHighlight(CircleShape),
                ) {
                    Icon(
                        Icons.Rounded.SkipNext,
                        contentDescription = stringResource(R.string.player_next_episode),
                        modifier = Modifier.size(28.dp),
                    )
                }
            }
        }
    }
}
