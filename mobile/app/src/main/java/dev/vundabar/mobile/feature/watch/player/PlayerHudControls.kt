package dev.vundabar.mobile.feature.watch.player

import android.view.ViewGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AspectRatio
import androidx.compose.material.icons.rounded.Audiotrack
import androidx.compose.material.icons.rounded.ScreenLockLandscape
import androidx.compose.material.icons.rounded.ScreenRotation
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.ui.components.MediaScrubber
import dev.vundabar.mobile.ui.components.MediaScrubberColors
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import dev.vundabar.mobile.ui.tv.PlayerAuxiliaryTarget
import dev.vundabar.mobile.ui.tv.PlayerFocusTier
import dev.vundabar.mobile.ui.tv.PlayerRemoteAction
import dev.vundabar.mobile.ui.tv.RemoteKey
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey

/** Deterministic D-pad focus targets spanning every vertical tier of [PlayerHudOverlay]. */
class PlayerFocusRefs {
    val topBack = FocusRequester()
    val centerPrevEp = FocusRequester()
    val centerBack = FocusRequester()
    val centerPlay = FocusRequester()
    val centerForward = FocusRequester()
    val centerNextEp = FocusRequester()
    val auxiliary = FocusRequester()
    val upNextStart = FocusRequester()
    val upNextDismiss = FocusRequester()
    val scrubber = FocusRequester()
    val bottomFirst = FocusRequester()

    fun requesterFor(tier: PlayerFocusTier): FocusRequester = when (tier) {
        PlayerFocusTier.TOP_BAR -> topBack
        PlayerFocusTier.CENTER_TRANSPORT -> centerPlay
        PlayerFocusTier.AUXILIARY -> auxiliary
        PlayerFocusTier.SCRUBBER -> scrubber
        PlayerFocusTier.BOTTOM_ACTIONS -> bottomFirst
    }

    fun auxiliaryRequester(
        controlsLocked: Boolean,
        hasError: Boolean,
        upNextBannerVisible: Boolean,
        hasSkipIntro: Boolean,
        ended: Boolean,
    ): FocusRequester? = when (
        TvKeyMapper.primaryPlayerAuxiliaryTarget(
            controlsLocked = controlsLocked,
            hasError = hasError,
            upNextBannerVisible = upNextBannerVisible,
            hasSkipIntro = hasSkipIntro,
            ended = ended,
        )
    ) {
        PlayerAuxiliaryTarget.ERROR_RETRY,
        PlayerAuxiliaryTarget.SKIP_INTRO,
        PlayerAuxiliaryTarget.ENDED_REPLAY -> auxiliary
        PlayerAuxiliaryTarget.UP_NEXT_START -> upNextStart
        null -> null
    }
}

/**
 * Non-focusable video surface hosting either the native Rust engine through a
 * Media3 [PlayerView] (bound to [WatchMedia3Player], which forwards its surface
 * to `RustPlayerBridge.nativeSetSurface`) or the existing ExoPlayer fallback.
 */
@Composable
internal fun BoxScope.PlayerVideoSurface(
    useRustNative: Boolean,
    rustSnapshot: RustPlayerSnapshot?,
    watchPlayer: WatchMedia3Player?,
    exoPlayer: ExoPlayer?,
    aspectMode: PlayerAspectMode,
    subtitlePrefs: SubtitlePrefs,
    controlsVisible: Boolean,
) {
    val resizeMode = aspectMode.toResizeMode()
    if (useRustNative) {
        AndroidView(
            factory = { ctx ->
                PlayerView(ctx).apply {
                    useController = false
                    isFocusable = false
                    isFocusableInTouchMode = false
                    descendantFocusability = ViewGroup.FOCUS_BLOCK_DESCENDANTS
                    this.resizeMode = resizeMode
                    // The root Box is already black; a transparent shutter
                    // guarantees a missed first-frame signal can never leave a
                    // black overlay covering the native engine's video.
                    setShutterBackgroundColor(android.graphics.Color.TRANSPARENT)
                    player = watchPlayer
                }
            },
            update = { view ->
                view.player = watchPlayer
                view.resizeMode = resizeMode
            },
            modifier = Modifier.fillMaxSize(),
        )
        RustSubtitleCueOverlay(
            cues = rustSnapshot?.activeSubtitles?.map { it.text }.orEmpty(),
            modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = if (controlsVisible) 128.dp else 28.dp),
        )
    } else {
        AndroidView(
            factory = { ctx ->
                PlayerView(ctx).apply {
                    useController = false
                    isFocusable = false
                    isFocusableInTouchMode = false
                    descendantFocusability = ViewGroup.FOCUS_BLOCK_DESCENDANTS
                    this.resizeMode = resizeMode
                    setShutterBackgroundColor(android.graphics.Color.BLACK)
                    subtitlePrefs.applyTo(subtitleView)
                    player = exoPlayer
                }
            },
            update = { view ->
                view.player = exoPlayer
                view.resizeMode = resizeMode
                subtitlePrefs.applyTo(view.subtitleView)
            },
            modifier = Modifier.fillMaxSize(),
        )
    }
}

private fun PlayerAspectMode.toResizeMode(): Int = when (this) {
    PlayerAspectMode.Fit -> AspectRatioFrameLayout.RESIZE_MODE_FIT
    PlayerAspectMode.Zoom -> AspectRatioFrameLayout.RESIZE_MODE_ZOOM
    PlayerAspectMode.Fill -> AspectRatioFrameLayout.RESIZE_MODE_FILL
}

/** Handles root-level D-pad / remote presses on [PlayerScreen] without stealing HUD button navigation. */
internal fun handlePlayerRemoteKey(
    event: KeyEvent,
    showSettingsSheet: Boolean,
    controlsVisible: Boolean,
    rootFocused: Boolean,
    isPlaying: Boolean,
    focusRefs: PlayerFocusRefs,
    onInteraction: () -> Unit,
    onRevealControls: (PlayerFocusTier) -> Unit,
    onStepSeek: (Long) -> Unit,
    onTogglePlayback: () -> Unit,
    onShowOsd: (String) -> Unit,
    upNextBannerVisible: Boolean = false,
): Boolean {
    if (event.type != KeyEventType.KeyDown || showSettingsSheet) return false
    val remote = event.key.toRemoteKey() ?: return false
    if (controlsVisible) onInteraction()
    if (remote == RemoteKey.BACK) return false
    if (!controlsVisible) {
        if (upNextBannerVisible && !rootFocused) {
            return false
        }
        when (remote) {
            RemoteKey.LEFT -> onStepSeek(-10_000L)
            RemoteKey.RIGHT -> onStepSeek(10_000L)
            RemoteKey.CENTER -> {
                onTogglePlayback()
                onShowOsd(if (isPlaying) "Paused" else "Playing")
            }
            RemoteKey.UP -> onRevealControls(PlayerFocusTier.CENTER_TRANSPORT)
            RemoteKey.DOWN -> onRevealControls(
                if (upNextBannerVisible) PlayerFocusTier.AUXILIARY else PlayerFocusTier.SCRUBBER,
            )
            RemoteKey.BACK -> Unit
        }
        return true
    }
    if (!rootFocused) return false
    return when (remote) {
        RemoteKey.LEFT -> {
            onStepSeek(-10_000L)
            true
        }
        RemoteKey.RIGHT -> {
            onStepSeek(10_000L)
            true
        }
        RemoteKey.CENTER -> {
            onTogglePlayback()
            true
        }
        RemoteKey.UP -> {
            runCatching { focusRefs.centerPlay.requestFocus() }
            true
        }
        RemoteKey.DOWN -> {
            val target = if (upNextBannerVisible) focusRefs.upNextStart else focusRefs.scrubber
            if (runCatching { target.requestFocus() }.isFailure) {
                runCatching { focusRefs.scrubber.requestFocus() }
            }
            true
        }
        RemoteKey.BACK -> false
    }
}

/** Builds the telemetry snapshot rendered by [PlayerStatsOverlay]. */
internal fun buildPlayerStatsInfo(
    plan: PlaybackInfo,
    state: PlayerUiState,
    snap: RustPlayerSnapshot?,
    useRustNative: Boolean,
    bufferedAheadMs: Long,
): PlayerStatsInfo {
    val video = plan.videoStreams.firstOrNull()
    val audio = plan.audioStreams.firstOrNull { it.index == state.selectedAudioIndex } ?: plan.audioStreams.firstOrNull()
    val pipeline = plan.pipeline
    val hdrSummary = buildList {
        pipeline?.effectiveHdrFormat?.takeIf { it.isNotBlank() }?.let { eff ->
            val src = pipeline.sourceHdrFormat?.takeIf { it.isNotBlank() && it != eff }
            add(if (src != null) "$src → $eff" else eff)
        }
        pipeline?.dvProfile?.let { add("DV P$it") }
        if (pipeline?.requiresToneMapping == true) add("Tone-map")
    }.joinToString(" · ").takeIf { it.isNotBlank() }
    return PlayerStatsInfo(
        engine = if (useRustNative) "Rust Native (AMediaCodec/AAudio)" else "Media3 ExoPlayer",
        tier = state.tierLabel.ifBlank { plan.tier.label },
        fallbackRung = state.fallbackRung.label,
        resolution = if (snap != null && snap.videoWidth > 0) "${snap.videoWidth}×${snap.videoHeight}"
        else if (video?.width != null && video.height != null) "${video.width}×${video.height}" else "—",
        videoCodec = snap?.videoCodec?.ifBlank { video?.codec.orEmpty() } ?: video?.codec.orEmpty(),
        audioCodec = snap?.audioCodec?.ifBlank { audio?.codec.orEmpty() } ?: audio?.codec.orEmpty(),
        bufferedAheadMs = bufferedAheadMs,
        droppedFrames = snap?.droppedFrames ?: 0L,
        speed = state.playbackSpeed,
        aspectMode = state.aspectMode.label,
        hlsSessionId = plan.sessionId ?: plan.hls?.sessionId,
        hdrFormat = hdrSummary,
        videoDelivery = pipeline?.videoDelivery,
        audioDelivery = pipeline?.audioDelivery,
        audioOutputChannels = pipeline?.audioOutputChannels,
        badges = pipeline?.badges.orEmpty(),
        warning = pipeline?.warning,
    )
}

/** Slim M3 video scrubber with buffered track, chapter ticks, D-pad seeking, and 48dp touch height. */
@Composable
internal fun PlayerTimelineScrubber(
    fraction: Float,
    bufferedFraction: Float,
    chapterFractions: List<Float>,
    focusRequester: FocusRequester,
    upTarget: FocusRequester,
    downTarget: FocusRequester,
    onStepSeek: (Long) -> Unit,
    onTogglePlayback: () -> Unit,
    onScrubChange: (Float) -> Unit,
    onScrubFinish: () -> Unit,
) {
    MediaScrubber(
        fraction = fraction,
        bufferedFraction = bufferedFraction,
        chapterTicks = chapterFractions,
        contentDescription = "Playback timeline",
        focusRequester = focusRequester,
        upTarget = upTarget,
        downTarget = downTarget,
        colors = MediaScrubberColors(
            active = MaterialTheme.colorScheme.primary,
            inactive = Color.White.copy(alpha = 0.28f),
            buffered = Color.White.copy(alpha = 0.48f),
            tick = Color.Black.copy(alpha = 0.65f),
        ),
        onRemoteKey = { event ->
            if (event.type != KeyEventType.KeyDown) return@MediaScrubber false
            when (TvKeyMapper.playerAction(event.key.toRemoteKey())) {
                PlayerRemoteAction.SEEK_BACK -> {
                    onStepSeek(-10_000L)
                    true
                }
                PlayerRemoteAction.SEEK_FORWARD -> {
                    onStepSeek(10_000L)
                    true
                }
                PlayerRemoteAction.TOGGLE_PLAY -> {
                    onTogglePlayback()
                    true
                }
                null -> false
            }
        },
        onScrubFraction = onScrubChange,
        onScrubFinish = onScrubFinish,
    )
}

@Composable
internal fun BottomActionBar(
    positionText: String,
    durationText: String,
    playbackSpeed: Float,
    aspectLabel: String,
    hasSubtitles: Boolean,
    nextChapterStart: Long?,
    showOrientationToggle: Boolean,
    orientationMode: PlayerOrientationMode,
    focusRefs: PlayerFocusRefs,
    onSeekTo: (Long) -> Unit,
    onToggleOrientation: () -> Unit,
    onOpenSettingsTab: (PlayerSettingsTab) -> Unit,
    onDismissHud: () -> Unit,
) {
    val subtitlesFocus = remember { FocusRequester() }
    val audioFocus = remember { FocusRequester() }
    val speedFocus = remember { FocusRequester() }
    val aspectFocus = remember { FocusRequester() }
    val orientationFocus = remember { FocusRequester() }
    val settingsFocus = remember { FocusRequester() }
    val firstSubtitles = nextChapterStart == null
    val effectiveSubtitlesFocus = if (firstSubtitles) focusRefs.bottomFirst else subtitlesFocus
    val aspectRightTarget = if (showOrientationToggle) orientationFocus else settingsFocus
    val settingsLeftTarget = if (showOrientationToggle) orientationFocus else aspectFocus

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .onPreviewKeyEvent { event ->
                if (
                    event.type == KeyEventType.KeyDown &&
                    TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.BOTTOM_ACTIONS, event.key.toRemoteKey())
                ) {
                    onDismissHud()
                    true
                } else {
                    false
                }
            },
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
                label = stringResource(R.string.player_next_chapter),
                onClick = { onSeekTo(nextChapterStart) },
                modifier = Modifier
                    .focusRequester(focusRefs.bottomFirst)
                    .focusProperties {
                        up = focusRefs.scrubber
                        down = FocusRequester.Cancel
                        left = FocusRequester.Cancel
                        right = effectiveSubtitlesFocus
                    },
            )
        }
        QuickHudChip(
            icon = Icons.Rounded.Subtitles,
            label = if (hasSubtitles) "CC" else null,
            contentDescription = stringResource(R.string.player_subtitles),
            active = hasSubtitles,
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Tracks) },
            modifier = Modifier
                .focusRequester(effectiveSubtitlesFocus)
                .focusProperties {
                    up = focusRefs.scrubber
                    down = FocusRequester.Cancel
                    left = if (firstSubtitles) FocusRequester.Cancel else focusRefs.bottomFirst
                    right = audioFocus
                },
        )
        QuickHudChip(
            icon = Icons.Rounded.Audiotrack,
            label = null,
            contentDescription = stringResource(R.string.player_audio_tracks),
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Tracks) },
            modifier = Modifier
                .focusRequester(audioFocus)
                .focusProperties {
                    up = focusRefs.scrubber
                    down = FocusRequester.Cancel
                    left = effectiveSubtitlesFocus
                    right = speedFocus
                },
        )
        QuickHudChip(
            icon = Icons.Rounded.Speed,
            label = if (kotlin.math.abs(playbackSpeed - 1f) > 0.01f) String.format(java.util.Locale.US, "%.2g×", playbackSpeed) else null,
            contentDescription = stringResource(R.string.player_speed),
            active = kotlin.math.abs(playbackSpeed - 1f) > 0.01f,
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Playback) },
            modifier = Modifier
                .focusRequester(speedFocus)
                .focusProperties {
                    up = focusRefs.scrubber
                    down = FocusRequester.Cancel
                    left = audioFocus
                    right = aspectFocus
                },
        )
        QuickHudChip(
            icon = Icons.Rounded.AspectRatio,
            label = if (aspectLabel != "Fit") aspectLabel else null,
            contentDescription = stringResource(R.string.player_display_aspect),
            active = aspectLabel != "Fit",
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Display) },
            modifier = Modifier
                .focusRequester(aspectFocus)
                .focusProperties {
                    up = focusRefs.scrubber
                    down = FocusRequester.Cancel
                    left = speedFocus
                    right = aspectRightTarget
                },
        )
        if (showOrientationToggle) {
            val isForcedLandscape = orientationMode == PlayerOrientationMode.Landscape
            QuickHudChip(
                icon = if (isForcedLandscape) Icons.Rounded.ScreenLockLandscape else Icons.Rounded.ScreenRotation,
                label = null,
                contentDescription = stringResource(
                    if (isForcedLandscape) R.string.player_orientation_lock else R.string.player_orientation_auto,
                ),
                active = isForcedLandscape,
                onClick = onToggleOrientation,
                modifier = Modifier
                    .focusRequester(orientationFocus)
                    .focusProperties {
                        up = focusRefs.scrubber
                        down = FocusRequester.Cancel
                        left = aspectFocus
                        right = settingsFocus
                    },
            )
        }
        QuickHudChip(
            icon = Icons.Rounded.Tune,
            label = null,
            contentDescription = stringResource(R.string.player_settings),
            onClick = { onOpenSettingsTab(PlayerSettingsTab.Playback) },
            modifier = Modifier
                .focusRequester(settingsFocus)
                .focusProperties {
                    up = focusRefs.scrubber
                    down = FocusRequester.Cancel
                    left = settingsLeftTarget
                    right = FocusRequester.Cancel
                },
        )
    }
}

@Composable
private fun QuickHudChip(
    icon: ImageVector,
    label: String?,
    contentDescription: String? = label,
    active: Boolean = false,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val chipShape = RoundedCornerShape(12.dp)
    Surface(
        onClick = onClick,
        shape = chipShape,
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
        modifier = modifier
            .heightIn(min = 48.dp)
            .focusHighlight(chipShape),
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
