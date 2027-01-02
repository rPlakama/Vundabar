package dev.vundabar.mobile.feature.watch.player

import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.C
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.exoplayer.ExoPlayer
import dev.vundabar.mobile.PipStateHolder
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.network.dto.PlaybackTier
import dev.vundabar.mobile.core.rust.RustPlayerBridge
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import dev.vundabar.mobile.ui.tv.PlayerFocusTier
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive

/**
 * NativeMaxxing Watch player surface:
 * - In-house Rust/NDK engine ([RustPlayerBridge]) exposed through Media3
 *   ([WatchMedia3Player], `PlayerView`, Media3 `MediaSession`); tuned Media3
 *   [ExoPlayer] fallback only when the NDK shared library is not bundled.
 * - Picture-in-Picture via [PipStateHolder]; Media3 session handles
 *   Bluetooth / lock-screen / TV media keys.
 * - Pauses cleanly on background/screen-lock when not in PiP (no background audio).
 * - Gestures, trickplay, stats, speed/quality/aspect controls and TV D-pad.
 */
@Composable
fun PlayerScreen(
    onBack: () -> Unit,
    onOpenNext: (Long) -> Unit,
    viewModel: PlayerViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val inPipMode by PipStateHolder.inPipMode.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val activity = remember(context) { context as? ComponentActivity }
    val lifecycleOwner = LocalLifecycleOwner.current
    val useRustNative = remember { RustPlayerBridge.isNativeLoaded }

    var exoPlayer by remember { mutableStateOf<ExoPlayer?>(null) }
    var rustHandle by remember { mutableLongStateOf(0L) }
    var rustSnapshot by remember { mutableStateOf<RustPlayerSnapshot?>(null) }

    var playerError by remember { mutableStateOf<String?>(null) }
    var positionMs by remember { mutableLongStateOf(0L) }
    var durationMs by remember { mutableLongStateOf(0L) }
    var bufferedAheadMs by remember { mutableLongStateOf(0L) }
    var isPlaying by remember { mutableStateOf(false) }
    var isBuffering by remember { mutableStateOf(false) }
    var endedReported by remember { mutableStateOf(false) }
    var upNextDismissed by remember(state.loadGeneration) { mutableStateOf(false) }

    var controlsVisible by remember { mutableStateOf(true) }
    var controlsLocked by remember { mutableStateOf(false) }
    var showSettingsSheet by remember { mutableStateOf(false) }
    var settingsInitialTab by remember { mutableStateOf(PlayerSettingsTab.Tracks) }
    var lastBackPressMs by remember { mutableLongStateOf(0L) }
    var scrubFraction by remember { mutableStateOf<Float?>(null) }
    var viewportSize by remember { mutableStateOf(IntSize.Zero) }
    var gestureOsd by remember { mutableStateOf<Pair<String, Float?>?>(null) }
    var osdCounter by remember { mutableLongStateOf(0L) }

    val currentState by rememberUpdatedState(state)
    val currentVm by rememberUpdatedState(viewModel)
    val tv = LocalIsTelevision.current
    val rootFocus = remember { FocusRequester() }
    val focusRefs = remember { PlayerFocusRefs() }
    var rootFocused by remember { mutableStateOf(false) }
    var wasSettingsOpen by remember { mutableStateOf(false) }
    var hudInteractionTick by remember { mutableLongStateOf(0L) }
    var pendingHudFocus by remember { mutableStateOf<PlayerFocusTier?>(null) }

    val playback = state.playback
    val activeIntro = playback?.let { PlayerMediaFactory.activeIntroSegment(it, positionMs) }
    val showSkipIntro = activeIntro != null && !controlsLocked && !state.ended && !inPipMode
    val upNextPreEnd = remember(positionMs, durationMs, playback?.segments, playback?.chapters, state.ended) {
        if (playback == null || state.ended) null
        else PlayerUpNextLogic.computePreEndProgress(positionMs, durationMs, playback.segments, playback.chapters)
    }
    val upNextEligible = playback != null && !inPipMode && state.detail?.nextEpisode != null &&
        !upNextDismissed && (state.ended || upNextPreEnd != null)
    val upNextBannerVisible = upNextEligible && !controlsLocked

    fun noteHudInteraction() {
        hudInteractionTick += 1L
    }

    val upNextFocusState = rememberPlayerUpNextFocusState(
        tv = tv,
        ended = state.ended,
        bannerVisible = upNextBannerVisible,
        hasError = playerError != null,
        showSettingsSheet = showSettingsSheet,
        controlsVisible = controlsVisible,
        controlsLocked = controlsLocked,
        focusRefs = focusRefs,
        rootFocus = rootFocus,
        onInteraction = ::noteHudInteraction,
    )
    val upNextFocused = upNextFocusState.isFocused

    fun dismissHud() {
        pendingHudFocus = null
        controlsVisible = false
        if (!upNextFocused) runCatching { rootFocus.requestFocus() }
    }

    fun showOsd(label: String, fraction: Float? = null) {
        gestureOsd = label to fraction
        osdCounter += 1
    }

    LaunchedEffect(osdCounter) {
        if (osdCounter > 0L) {
            delay(1_100)
            gestureOsd = null
        }
    }

    LaunchedEffect(controlsVisible, isPlaying, showSettingsSheet, scrubFraction, upNextFocused, hudInteractionTick) {
        if (controlsVisible && isPlaying && !showSettingsSheet && scrubFraction == null && !upNextFocused) {
            delay(TvKeyMapper.PLAYER_HUD_IDLE_TIMEOUT_MS)
            dismissHud()
        }
    }

    LaunchedEffect(controlsVisible, pendingHudFocus) {
        if (!controlsVisible) {
            if (!upNextFocused) runCatching { rootFocus.requestFocus() }
        } else {
            val tier = pendingHudFocus ?: return@LaunchedEffect
            delay(80)
            val target = if (tier == PlayerFocusTier.AUXILIARY) {
                focusRefs.auxiliaryRequester(controlsLocked, playerError != null, upNextBannerVisible, showSkipIntro, state.ended)
                    ?: focusRefs.centerPlay
            } else {
                focusRefs.requesterFor(tier)
            }
            if (runCatching { target.requestFocus() }.isFailure) runCatching { focusRefs.centerPlay.requestFocus() }
            pendingHudFocus = null
        }
    }

    fun currentAbsolutePos(): Long {
        if (useRustNative && rustHandle > 0L) {
            return rustSnapshot?.positionMs ?: positionMs
        }
        val exo = exoPlayer ?: return positionMs
        val plan = currentState.playback
        return PlayerMediaFactory.computeAbsolutePositionMs(
            isHls = plan?.isHls == true,
            hlsStartMs = currentState.hlsStartMs,
            playerPositionMs = exo.currentPosition,
            durationMs = durationMs,
        )
    }

    fun seekToAbsolute(targetMs: Long) {
        val clamped = targetMs.coerceIn(0L, durationMs.coerceAtLeast(targetMs).coerceAtLeast(0L))
        if (useRustNative && rustHandle > 0L) {
            RustPlayerBridge.seekSafe(rustHandle, clamped)
            positionMs = clamped
            return
        }
        val exo = exoPlayer ?: return
        val localTarget = if (currentState.playback?.isHls == true && currentState.hlsStartMs > 0L) {
            (clamped - currentState.hlsStartMs).coerceAtLeast(0L)
        } else {
            clamped
        }
        exo.seekTo(localTarget)
        positionMs = clamped
    }

    fun pausePlayback() {
        if (useRustNative && rustHandle > 0L) {
            RustPlayerBridge.pauseSafe(rustHandle)
        } else {
            exoPlayer?.pause()
        }
        val pos = currentAbsolutePos()
        if (durationMs > 0L) currentVm.reportProgress(pos, durationMs, force = true)
    }

    fun resumePlayback() {
        if (useRustNative && rustHandle > 0L) {
            // After `ended` the queue engine needs an explicit index selection to replay;
            // also clear the ended state so media-key/lock-screen play behaves like HUD replay.
            if (rustSnapshot?.state == "ended") {
                currentVm.dismissEnded()
                endedReported = false
                PlayerMediaFactory.replayNativeWatch(rustHandle)
            }
            RustPlayerBridge.playSafe(rustHandle)
        } else {
            val exo = exoPlayer ?: return
            if (exo.playbackState == Player.STATE_ENDED) {
                currentVm.dismissEnded()
                endedReported = false
                exo.seekTo(0L)
            }
            exo.play()
        }
    }

    fun togglePlayback() {
        if (isPlaying) pausePlayback() else resumePlayback()
    }

    // Native Rust player lifecycle when shared library is bundled.
    DisposableEffect(useRustNative) {
        if (useRustNative) {
            rustHandle = RustPlayerBridge.createSafe()
        }
        onDispose {
            if (rustHandle > 0L) {
                RustPlayerBridge.destroySafe(rustHandle)
                rustHandle = 0L
            }
        }
    }

    // Tuned Media3 ExoPlayer fallback lifecycle; never instantiated on the native path.
    PlayerFallbackExoEffect(
        enabled = !useRustNative,
        context = context,
        authHeaders = state.authHeaders,
        baseUrl = state.baseUrl,
        onPlayerChanged = { exo -> exoPlayer = exo },
        onPlayerError = { error ->
            val msg = error.errorCodeName + (error.message?.let { ": $it" } ?: "")
            val recovered = currentVm.onPlaybackFailure(currentAbsolutePos(), msg)
            if (!recovered) {
                playerError = msg
            }
        },
        onTracksChanged = { exo, tracks ->
            if (!currentState.isOfflinePlayback) {
                PlayerTrackSelection.applySubtitle(exo, currentState.selectedSubtitle, tracks)
            }
        },
    )

    // Media3 MediaSession + PiP eligibility through the shared Watch actions.
    val currentOnOpenNext by rememberUpdatedState(onOpenNext)
    val openEpisodeMidway: (Long) -> Unit = { targetId ->
        if (durationMs > 0L) currentVm.reportProgress(currentAbsolutePos(), durationMs, force = true)
        currentVm.stopSession()
        currentOnOpenNext(targetId)
    }
    val openEpisodeCompleted: (Long) -> Unit = { nextId ->
        if (durationMs > 0L) currentVm.reportProgress(durationMs, durationMs, force = true)
        currentVm.stopSession()
        currentOnOpenNext(nextId)
    }
    fun seekAndReport(targetMs: Long) {
        val clamped = targetMs.coerceIn(0L, durationMs.coerceAtLeast(targetMs).coerceAtLeast(0L))
        seekToAbsolute(clamped)
        if (durationMs > 0L) currentVm.reportProgress(clamped, durationMs, force = true)
    }

    fun stepSeek(deltaMs: Long) {
        val target = (positionMs + deltaMs).coerceIn(0L, durationMs.coerceAtLeast(0L))
        seekAndReport(target)
        showOsd(if (deltaMs < 0L) "−${-deltaMs / 1000L}s" else "+${deltaMs / 1000L}s")
    }

    // Media3 Player/PlayerView/MediaSession facade over the in-house Watch backend.
    // RustPlayerBridge stays the only native playback backend; on the ExoPlayer
    // fallback branch the Media3 session still routes media keys and state
    // through these same actions.
    val watchActions = remember {
        WatchPlayerActions(
            onPlay = { resumePlayback() },
            onPause = { pausePlayback() },
            onTogglePlay = { togglePlayback() },
            onSeekTo = { target -> seekAndReport(target) },
            onStepSeek = { delta -> stepSeek(delta) },
            onSkipPrevious = { currentState.detail?.previousEpisode?.let { openEpisodeMidway(it.id) } },
            onSkipNext = { currentState.detail?.nextEpisode?.let { openEpisodeMidway(it.id) } },
            onSetPlaybackSpeed = { speed -> currentVm.setPlaybackSpeed(speed) },
            onStop = { pausePlayback() },
            onSurfaceChanged = { surface ->
                val handle = rustHandle
                if (handle > 0L) RustPlayerBridge.nativeSetSurface(handle, surface)
            },
        )
    }
    val watchPlayer = rememberWatchMedia3Player(
        itemId = viewModel.itemId,
        detail = state.detail,
        raw = rustSnapshot,
        observation = WatchPlaybackObservation(
            positionMs = positionMs,
            durationMs = durationMs,
            bufferedAheadMs = bufferedAheadMs,
            isPlaying = isPlaying,
            isBuffering = isBuffering,
            isEnded = state.ended || endedReported,
            errorMessage = playerError,
            fallbackActive = exoPlayer != null,
            playbackSpeed = state.playbackSpeed,
            loadGeneration = state.loadGeneration,
            planDurationMs = state.playback?.durationMs ?: 0L,
            baseUrl = state.baseUrl,
        ),
        actions = watchActions,
    )

    PlayerMediaSessionEffect(
        context = context,
        activity = activity,
        player = watchPlayer,
        state = state,
        isPlaying = isPlaying,
        actions = watchActions,
    )

    // Pause cleanly on screen-lock / app background when NOT in PiP (NO background audio).
    DisposableEffect(lifecycleOwner, inPipMode) {
        val observer = LifecycleEventObserver { _, event ->
            if ((event == Lifecycle.Event.ON_PAUSE || event == Lifecycle.Event.ON_STOP) && !PipStateHolder.inPipMode.value) {
                pausePlayback()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
        }
    }

    // On final dispose (including dismissing a PiP window), flush latest progress once.
    DisposableEffect(Unit) {
        onDispose {
            if (durationMs > 0L && !endedReported) {
                currentVm.reportProgress(currentAbsolutePos(), durationMs, force = true)
            }
        }
    }

    // Load/reload media source whenever loadGeneration changes.
    var lastLoadGen by remember { mutableStateOf(-1) }
    LaunchedEffect(state.loadGeneration, exoPlayer, rustHandle) {
        val plan = state.playback ?: return@LaunchedEffect
        val isNewPlan = lastLoadGen != state.loadGeneration
        playerError = null

        if (useRustNative && rustHandle > 0L) {
            lastLoadGen = state.loadGeneration
            if (isNewPlan) {
                endedReported = false
                PlayerMediaFactory.openNativeWatch(
                    rustHandle, viewModel.itemId, plan, state.localFilePath, state.credentials,
                    state.startPositionMs, state.preferSoftwareDecode, state.playbackSpeed,
                    title = state.detail?.item?.title.orEmpty(), artist = state.detail?.item?.subtitle.orEmpty(),
                    coverUrl = state.detail?.item?.posterUrl,
                )
            }
            return@LaunchedEffect
        }

        val exo = exoPlayer ?: return@LaunchedEffect
        val item = if (state.isOfflinePlayback) {
            state.localFilePath?.let { PlayerMediaFactory.buildLocalMediaItem(File(it)) }
        } else {
            PlayerMediaFactory.buildMediaItem(plan, plan.subtitleTracks, state.baseUrl)
        } ?: return@LaunchedEffect
        lastLoadGen = state.loadGeneration
        if (isNewPlan) endedReported = false
        val target = if (isNewPlan) {
            if (plan.isHls && state.hlsStartMs > 0L) 0L else state.startPositionMs
        } else {
            exo.currentPosition
        }
        PlayerTrackSelection.prepareForMediaLoad(exo, manageTextTracks = !state.isOfflinePlayback)
        exo.setMediaItem(item, target.coerceAtLeast(0L))
        exo.playbackParameters = PlaybackParameters(state.playbackSpeed)
        exo.prepare()
        exo.playWhenReady = true
    }

    // Switch side-loaded subtitles without reloading the whole media source.
    LaunchedEffect(state.selectedSubtitle?.index, state.loadGeneration, exoPlayer) {
        if (!useRustNative && !state.isOfflinePlayback) {
            exoPlayer?.let { PlayerTrackSelection.applySubtitle(it, state.selectedSubtitle) }
        }
    }

    // Apply playback speed dynamically.
    LaunchedEffect(state.playbackSpeed, exoPlayer, rustHandle) {
        if (useRustNative && rustHandle > 0L) {
            RustPlayerBridge.setRateSafe(rustHandle, state.playbackSpeed)
        } else {
            exoPlayer?.playbackParameters = PlaybackParameters(state.playbackSpeed)
        }
    }

    // Apply native Direct Play audio stream selection without restarting the stream.
    LaunchedEffect(state.selectedAudioIndex, state.playback?.tier, exoPlayer, rustHandle) {
        val idx = state.selectedAudioIndex ?: return@LaunchedEffect
        val plan = state.playback ?: return@LaunchedEffect
        if (plan.tier != PlaybackTier.DirectPlay && !state.isOfflinePlayback) return@LaunchedEffect
        if (useRustNative && rustHandle > 0L) {
            RustPlayerBridge.nativeSelectAudioTrack(rustHandle, idx)
            return@LaunchedEffect
        }
        val exo = exoPlayer ?: return@LaunchedEffect
        val audioOrdinal = plan.audioStreams.indexOfFirst { it.index == idx }
        if (audioOrdinal >= 0) {
            val audioGroups = exo.currentTracks.groups.filter { it.type == C.TRACK_TYPE_AUDIO }
            audioGroups.getOrNull(audioOrdinal)?.let { group ->
                exo.trackSelectionParameters = exo.trackSelectionParameters
                    .buildUpon()
                    .setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, 0))
                    .build()
            }
        }
    }

    // Poll playhead, buffering, and end-of-media state.
    LaunchedEffect(exoPlayer, rustHandle, useRustNative) {
        while (isActive) {
            if (useRustNative && rustHandle > 0L) {
                val snap = RustPlayerBridge.snapshotSafe(rustHandle)
                rustSnapshot = snap
                if (snap != null) {
                    val view = PlayerMediaFactory.nativeWatchSnapshot(snap, currentState.playback?.durationMs ?: 0L)
                    positionMs = view.positionMs
                    durationMs = view.durationMs
                    bufferedAheadMs = view.bufferedAheadMs
                    isPlaying = view.isPlaying
                    isBuffering = view.isBuffering
                    if (isPlaying) currentVm.noteHealthyPosition(positionMs)
                    if (view.isEnded && !endedReported) {
                        endedReported = true
                        currentVm.reportEnded(positionMs, durationMs)
                    }
                    if (view.error != null) {
                        val recovered = currentVm.onPlaybackFailure(positionMs, view.error)
                        if (!recovered) playerError = view.error
                    }
                }
            } else {
                val exo = exoPlayer
                if (exo != null) {
                    val d = exo.duration.takeIf { it != C.TIME_UNSET && it > 0L }
                        ?: currentState.playback?.durationMs
                        ?: 0L
                    durationMs = d
                    positionMs = PlayerMediaFactory.computeAbsolutePositionMs(
                        isHls = currentState.playback?.isHls == true,
                        hlsStartMs = currentState.hlsStartMs,
                        playerPositionMs = exo.currentPosition,
                        durationMs = d,
                    )
                    bufferedAheadMs = (exo.bufferedPosition - exo.currentPosition).coerceAtLeast(0L)
                    isPlaying = exo.isPlaying
                    isBuffering = exo.playbackState == Player.STATE_BUFFERING
                    if (exo.isPlaying) currentVm.noteHealthyPosition(positionMs)
                    if (exo.playbackState == Player.STATE_ENDED && !endedReported) {
                        endedReported = true
                        currentVm.reportEnded(positionMs, d)
                    }
                }
            }
            delay(250)
        }
    }

    // Throttled progress sync while playing (strictly 15s cap enforced by ProgressBatchPolicy).
    LaunchedEffect(exoPlayer, rustHandle) {
        while (isActive) {
            delay(1_000)
            if (isPlaying && durationMs > 0L) {
                currentVm.reportProgress(positionMs, durationMs)
            }
        }
    }

    // Server won conflict resolution: force-jump immediately without echoing progress back.
    LaunchedEffect(viewModel, exoPlayer, rustHandle) {
        viewModel.serverSeekEvents.collect { targetMs ->
            seekToAbsolute(targetMs)
        }
    }

    LaunchedEffect(tv, state.playback != null, exoPlayer, rustHandle) {
        if (tv && state.playback != null && !showSettingsSheet) {
            delay(160)
            val target = if (controlsVisible && !controlsLocked) focusRefs.centerPlay else rootFocus
            if (runCatching { target.requestFocus() }.isFailure) runCatching { rootFocus.requestFocus() }
        }
    }

    LaunchedEffect(showSettingsSheet) {
        if (showSettingsSheet) {
            wasSettingsOpen = true
        } else if (wasSettingsOpen) {
            wasSettingsOpen = false
            noteHudInteraction()
            delay(120)
            if (tv && state.ended && upNextBannerVisible && playerError == null) {
                return@LaunchedEffect
            }
            if (controlsVisible) {
                if (runCatching { focusRefs.bottomFirst.requestFocus() }.isFailure) runCatching { focusRefs.centerPlay.requestFocus() }
            }
        }
    }

    val onRemoteKey: (KeyEvent) -> Boolean = { event ->
        handlePlayerRemoteKey(
            event = event,
            showSettingsSheet = showSettingsSheet,
            controlsVisible = controlsVisible,
            rootFocused = rootFocused,
            isPlaying = isPlaying,
            focusRefs = focusRefs,
            onInteraction = ::noteHudInteraction,
            onRevealControls = { tier ->
                pendingHudFocus = tier
                controlsVisible = true
                noteHudInteraction()
            },
            onStepSeek = { delta ->
                noteHudInteraction()
                stepSeek(delta)
            },
            onTogglePlayback = {
                noteHudInteraction()
                togglePlayback()
            },
            onShowOsd = { showOsd(it) },
            upNextBannerVisible = upNextBannerVisible,
        )
    }

    PlayerImmersiveEffect(activity = activity)
    PlayerOrientationEffect(activity = activity, mode = state.orientationMode, isTv = tv, inPipMode = inPipMode)

    val toggleOrientation: () -> Unit = {
        val next = state.orientationMode.toggled()
        viewModel.toggleOrientationMode()
        showOsd(context.getString(if (next == PlayerOrientationMode.Landscape) R.string.player_orientation_osd_landscape else R.string.player_orientation_osd_auto))
    }

    val leave: () -> Unit = {
        if (durationMs > 0L) {
            viewModel.reportProgress(currentAbsolutePos(), durationMs, force = true)
        }
        viewModel.stopSession()
        onBack()
    }
    BackHandler {
        when {
            showSettingsSheet -> showSettingsSheet = false
            controlsLocked -> showOsd("Controls locked — tap lock icon to unlock")
            isPlaying && !state.ended -> {
                val now = android.os.SystemClock.elapsedRealtime()
                if (now - lastBackPressMs <= 2_000L) {
                    leave()
                } else {
                    lastBackPressMs = now
                    showOsd("Back again to exit")
                }
            }
            else -> leave()
        }
    }

    when {
        state.loading && playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = stringResource(R.string.player_title), onBack = leave)
            LoadingState(stringResource(R.string.player_preparing))
        }
        state.error != null && playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = stringResource(R.string.player_title), onBack = leave)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = stringResource(R.string.player_start_failed))
        }
        playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = stringResource(R.string.player_title), onBack = leave)
            LoadingState(stringResource(R.string.player_preparing))
        }
        else -> {
            val plan = playback
            val chapter = PlayerMediaFactory.currentChapter(plan, positionMs)
            val nextChapterStart = PlayerMediaFactory.nextChapterStart(plan, positionMs)
            val fraction = scrubFraction ?: if (durationMs > 0L) (positionMs.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f) else 0f
            val previewPosMs = scrubFraction?.let { (it * durationMs).toLong() }

            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black)
                    .onSizeChanged { viewportSize = it }
                    .onPreviewKeyEvent(onRemoteKey)
                    .onFocusChanged { rootFocused = it.isFocused }
                    .focusRequester(rootFocus)
                    .focusable()
                    .playerTouchGestures(
                        controlsLocked = controlsLocked,
                        tv = tv,
                        viewportSize = viewportSize,
                        context = context,
                        activity = activity,
                        isPlaying = isPlaying,
                        onToggleControls = {
                            controlsVisible = !controlsVisible
                            if (controlsVisible) noteHudInteraction()
                        },
                        onStepSeek = ::stepSeek,
                        onTogglePlayback = ::togglePlayback,
                        onShowOsd = ::showOsd,
                    ),
            ) {
                PlayerVideoSurface(
                    useRustNative = useRustNative,
                    rustSnapshot = rustSnapshot,
                    watchPlayer = watchPlayer,
                    exoPlayer = exoPlayer,
                    aspectMode = state.aspectMode,
                    subtitlePrefs = state.subtitlePrefs,
                    controlsVisible = controlsVisible,
                )

                if (isBuffering && !inPipMode) {
                    CircularProgressIndicator(
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.align(Alignment.Center).size(44.dp),
                    )
                }

                gestureOsd?.let { (label, frac) ->
                    if (!inPipMode) {
                        PlayerGestureOsd(label = label, valueFraction = frac, modifier = Modifier.align(Alignment.Center))
                    }
                }

                if (state.showStats && !inPipMode) {
                    PlayerStatsOverlay(
                        stats = buildPlayerStatsInfo(plan, state, rustSnapshot, useRustNative, bufferedAheadMs),
                        onClose = viewModel::toggleStats,
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .displayCutoutPadding()
                            .statusBarsPadding()
                            .padding(top = 64.dp, end = 12.dp),
                    )
                }

                if (!inPipMode) {
                    val upNextRightTarget = if (playerError == null && (showSkipIntro || (controlsVisible && state.ended))) {
                        focusRefs.auxiliary
                    } else {
                        FocusRequester.Cancel
                    }
                    PlayerHudOverlay(
                        visible = controlsVisible,
                        state = state,
                        plan = plan,
                        chapter = chapter,
                        nextChapterStart = nextChapterStart,
                        positionMs = positionMs,
                        durationMs = durationMs,
                        bufferedAheadMs = bufferedAheadMs,
                        fraction = fraction,
                        previewPosMs = previewPosMs,
                        isPlaying = isPlaying,
                        controlsLocked = controlsLocked,
                        tv = tv,
                        canEnterPip = activity != null,
                        playerError = playerError,
                        hasSkipIntro = showSkipIntro,
                        upNextBannerActive = upNextBannerVisible,
                        focusRefs = focusRefs,
                        onBack = leave,
                        onEnterPip = { PipStateHolder.requestEnterPip(activity) },
                        onToggleLock = { controlsLocked = !controlsLocked },
                        onRetry = { playerError = null; viewModel.load() },
                        onOpenEpisode = openEpisodeMidway,
                        onOpenNext = openEpisodeCompleted,
                        onReplay = {
                            viewModel.dismissEnded()
                            endedReported = false
                            upNextDismissed = false
                            seekToAbsolute(0L)
                            resumePlayback()
                        },
                        onSeekTo = { target -> noteHudInteraction(); seekAndReport(target) },
                        onStepSeek = { delta -> noteHudInteraction(); stepSeek(delta) },
                        onScrubChange = { noteHudInteraction(); scrubFraction = it },
                        onScrubFinish = {
                            noteHudInteraction()
                            val target = scrubFraction
                            if (target != null && durationMs > 0L) {
                                val targetMs = (target * durationMs).toLong()
                                seekToAbsolute(targetMs)
                                currentVm.reportProgress(targetMs, durationMs, force = true)
                            }
                            scrubFraction = null
                        },
                        onTogglePlayback = { noteHudInteraction(); togglePlayback() },
                        onToggleOrientation = { noteHudInteraction(); toggleOrientation() },
                        onOpenSettingsTab = { tab -> noteHudInteraction(); settingsInitialTab = tab; showSettingsSheet = true },
                        onDismissHud = ::dismissHud,
                    )

                    FloatingUpNextBanner(
                        nextEpisode = state.detail?.nextEpisode,
                        preEndProgress = upNextPreEnd,
                        ended = state.ended,
                        dismissed = upNextDismissed,
                        hudVisible = controlsVisible,
                        visible = upNextBannerVisible,
                        startFocusRequester = focusRefs.upNextStart,
                        dismissFocusRequester = focusRefs.upNextDismiss,
                        upTarget = focusRefs.centerPlay,
                        downTarget = focusRefs.scrubber,
                        rightTarget = upNextRightTarget,
                        onFocusStateChanged = upNextFocusState.onFocusChanged,
                        onStartEpisode = openEpisodeCompleted,
                        onDismiss = { upNextDismissed = true },
                        modifier = Modifier.align(Alignment.BottomStart),
                    )

                    FloatingSkipIntroPill(
                        visible = showSkipIntro,
                        hudVisible = controlsVisible,
                        focusRequester = if (showSkipIntro && playerError == null && !state.ended) focusRefs.auxiliary else null,
                        upTarget = focusRefs.centerPlay,
                        downTarget = focusRefs.scrubber,
                        leftTarget = if (upNextBannerVisible) focusRefs.upNextDismiss else null,
                        onSkip = { activeIntro?.let { seg -> seekToAbsolute(seg.endMs); viewModel.reportProgress(seg.endMs, durationMs, force = true) } },
                        modifier = Modifier.align(Alignment.BottomEnd),
                    )
                }
            }

            if (showSettingsSheet) {
                PlayerTrackSettingsSheetHost(
                    state = state,
                    plan = plan,
                    positionMs = positionMs,
                    initialTab = settingsInitialTab,
                    showOrientationOption = !tv,
                    viewModel = viewModel,
                    onToggleOrientation = toggleOrientation,
                    onDismiss = { showSettingsSheet = false },
                )
            }
        }
    }
}
