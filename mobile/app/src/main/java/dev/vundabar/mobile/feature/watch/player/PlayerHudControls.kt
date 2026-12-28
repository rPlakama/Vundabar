package dev.vundabar.mobile.feature.watch.player

import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.ViewGroup
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.rust.RustPlayerBridge
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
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
    val scrubber = FocusRequester()
    val bottomFirst = FocusRequester()

    fun requesterFor(tier: PlayerFocusTier): FocusRequester = when (tier) {
        PlayerFocusTier.TOP_BAR -> topBack
        PlayerFocusTier.CENTER_TRANSPORT -> centerPlay
        PlayerFocusTier.AUXILIARY -> auxiliary
        PlayerFocusTier.SCRUBBER -> scrubber
        PlayerFocusTier.BOTTOM_ACTIONS -> bottomFirst
    }
}

/** Non-focusable video surface hosting either the native Rust SurfaceView or Media3 PlayerView. */
@Composable
internal fun BoxScope.PlayerVideoSurface(
    useRustNative: Boolean,
    rustHandle: Long,
    rustSnapshot: RustPlayerSnapshot?,
    exoPlayer: ExoPlayer?,
    aspectMode: PlayerAspectMode,
    subtitlePrefs: SubtitlePrefs,
    controlsVisible: Boolean,
) {
    if (useRustNative) {
        AndroidView(
            factory = { ctx ->
                SurfaceView(ctx).apply {
                    isFocusable = false
                    isFocusableInTouchMode = false
                    holder.addCallback(object : SurfaceHolder.Callback {
                        override fun surfaceCreated(holder: SurfaceHolder) {
                            if (rustHandle > 0L) RustPlayerBridge.nativeSetSurface(rustHandle, holder.surface)
                        }
                        override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit
                        override fun surfaceDestroyed(holder: SurfaceHolder) {
                            if (rustHandle > 0L) RustPlayerBridge.nativeSetSurface(rustHandle, null)
                        }
                    })
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
        RustSubtitleCueOverlay(
            cues = rustSnapshot?.activeSubtitles?.map { it.text }.orEmpty(),
            modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = if (controlsVisible) 128.dp else 28.dp),
        )
    } else {
        val resizeMode = when (aspectMode) {
            PlayerAspectMode.Fit -> AspectRatioFrameLayout.RESIZE_MODE_FIT
            PlayerAspectMode.Zoom -> AspectRatioFrameLayout.RESIZE_MODE_ZOOM
            PlayerAspectMode.Fill -> AspectRatioFrameLayout.RESIZE_MODE_FILL
        }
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
): Boolean {
    if (event.type != KeyEventType.KeyDown || showSettingsSheet) return false
    val remote = event.key.toRemoteKey() ?: return false
    if (controlsVisible) onInteraction()
    if (remote == RemoteKey.BACK) return false
    if (!controlsVisible) {
        when (remote) {
            RemoteKey.LEFT -> onStepSeek(-10_000L)
            RemoteKey.RIGHT -> onStepSeek(10_000L)
            RemoteKey.CENTER -> {
                onTogglePlayback()
                onShowOsd(if (isPlaying) "Paused" else "Playing")
            }
            RemoteKey.UP -> onRevealControls(PlayerFocusTier.CENTER_TRANSPORT)
            RemoteKey.DOWN -> onRevealControls(PlayerFocusTier.SCRUBBER)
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
            runCatching { focusRefs.scrubber.requestFocus() }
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
    var dragging by remember { mutableStateOf(false) }
    var focused by remember { mutableStateOf(false) }
    val active = dragging || focused
    val trackHeight by animateDpAsState(targetValue = if (active) 6.dp else 4.dp, label = "scrubberTrack")
    val thumbRadius by animateDpAsState(targetValue = if (active) 9.dp else 7.dp, label = "scrubberThumb")
    val activeColor = MaterialTheme.colorScheme.primary
    val clamped = fraction.coerceIn(0f, 1f)
    val clampedBuf = bufferedFraction.coerceIn(clamped, 1f)

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .focusRequester(focusRequester)
            .focusProperties {
                up = upTarget
                down = downTarget
            }
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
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
            }
            .onFocusChanged { focused = it.isFocused }
            .focusHighlight(shape = RoundedCornerShape(12.dp), matchDescendants = false)
            .focusable()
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
            }
            .padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxWidth().height(20.dp)) {
            val hPx = trackHeight.toPx()
            val y = (size.height - hPx) / 2f
            val corner = CornerRadius(hPx / 2f, hPx / 2f)

            drawRoundRect(
                color = Color.White.copy(alpha = 0.28f),
                topLeft = Offset(0f, y),
                size = Size(size.width, hPx),
                cornerRadius = corner,
            )
            if (clampedBuf > 0f) {
                drawRoundRect(
                    color = Color.White.copy(alpha = 0.48f),
                    topLeft = Offset(0f, y),
                    size = Size(size.width * clampedBuf, hPx),
                    cornerRadius = corner,
                )
            }
            val activeW = size.width * clamped
            if (activeW > 0f) {
                drawRoundRect(
                    color = activeColor,
                    topLeft = Offset(0f, y),
                    size = Size(activeW, hPx),
                    cornerRadius = corner,
                )
            }
            chapterFractions.forEach { tick ->
                val x = size.width * tick
                drawRect(
                    color = Color.Black.copy(alpha = 0.65f),
                    topLeft = Offset(x - 1.dp.toPx(), y),
                    size = Size(2.dp.toPx(), hPx),
                )
            }
            val thumbX = activeW.coerceIn(
                thumbRadius.toPx(),
                (size.width - thumbRadius.toPx()).coerceAtLeast(thumbRadius.toPx()),
            )
            drawCircle(
                color = activeColor,
                radius = thumbRadius.toPx(),
                center = Offset(thumbX, size.height / 2f),
            )
        }
    }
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
            label = if (kotlin.math.abs(playbackSpeed - 1f) > 0.01f) "%.2g×".format(playbackSpeed) else null,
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
