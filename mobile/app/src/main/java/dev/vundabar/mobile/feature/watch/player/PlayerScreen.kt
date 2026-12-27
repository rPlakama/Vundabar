package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.media.AudioManager
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.util.Rational
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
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
import androidx.compose.runtime.mutableFloatStateOf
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
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import dev.vundabar.mobile.PipStateHolder
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.network.dto.PlaybackTier
import dev.vundabar.mobile.core.rust.RustPlayerBridge
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.PlayerRemoteAction
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive

/**
 * NativeMaxxing Watch player surface:
 * - Drives the in-house native Rust player ([RustPlayerBridge]) when its NDK
 *   shared library is bundled, with a tuned Media3 [ExoPlayer] fallback
 *   (`DefaultLoadControl` 20s/60s, Direct Play MKV + embedded audio tracks,
 *   offline `file://` playback, and deterministic fallback ladder).
 * - Picture-in-Picture via [PipStateHolder] + platform [MediaSession].
 * - Pauses cleanly on background/screen-lock when not in PiP (no background audio).
 * - Touch gestures (brightness/volume drags, double-tap ±10s, HUD lock),
 *   Trickplay scrub preview, Stats-for-Nerds, speed/quality/aspect controls,
 *   and TV D-pad remote support.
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
    var rootFocused by remember { mutableStateOf(false) }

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

    LaunchedEffect(controlsVisible, isPlaying, showSettingsSheet, scrubFraction, tv) {
        if (controlsVisible && isPlaying && !showSettingsSheet && scrubFraction == null && !tv) {
            delay(4_000)
            controlsVisible = false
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
            RustPlayerBridge.nativeSeek(rustHandle, clamped)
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
            RustPlayerBridge.nativePause(rustHandle)
        } else {
            exoPlayer?.pause()
        }
        val pos = currentAbsolutePos()
        if (durationMs > 0L) currentVm.reportProgress(pos, durationMs, force = true)
    }

    fun resumePlayback() {
        if (useRustNative && rustHandle > 0L) {
            RustPlayerBridge.nativePlay(rustHandle)
        } else {
            val exo = exoPlayer ?: return
            if (exo.playbackState == Player.STATE_ENDED) exo.seekTo(0L)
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
                RustPlayerBridge.nativeDestroy(rustHandle)
                rustHandle = 0L
            }
        }
    }

    // Tuned Media3 ExoPlayer fallback lifecycle.
    DisposableEffect(useRustNative, state.authHeaders, state.baseUrl) {
        if (useRustNative) {
            onDispose { }
        } else {
            val headers = mapOf("User-Agent" to AuthHeaders.USER_AGENT) + state.authHeaders
            val httpFactory = DefaultHttpDataSource.Factory()
                .setDefaultRequestProperties(headers)
                .setConnectTimeoutMs(10_000)
                .setReadTimeoutMs(120_000)
                .setAllowCrossProtocolRedirects(true)
            val dataSourceFactory = DefaultDataSource.Factory(context, httpFactory)
            val audioAttrs = AudioAttributes.Builder()
                .setUsage(C.USAGE_MEDIA)
                .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                .build()
            val exo = ExoPlayer.Builder(context)
                .setLoadControl(PlayerMediaFactory.buildLoadControl())
                .setMediaSourceFactory(DefaultMediaSourceFactory(dataSourceFactory))
                .setAudioAttributes(audioAttrs, /* handleAudioFocus = */ true)
                .setHandleAudioBecomingNoisy(true)
                .build()
            exo.addListener(object : Player.Listener {
                override fun onPlayerError(error: PlaybackException) {
                    val msg = error.errorCodeName + (error.message?.let { ": $it" } ?: "")
                    val recovered = currentVm.onPlaybackFailure(currentAbsolutePos(), msg)
                    if (!recovered) {
                        playerError = msg
                    }
                }

                override fun onTracksChanged(tracks: Tracks) {
                    if (!currentState.isOfflinePlayback) PlayerTrackSelection.applySubtitle(exo, currentState.selectedSubtitle, tracks)
                }
            })
            exoPlayer = exo
            onDispose {
                runCatching { exo.release() }
                if (exoPlayer === exo) exoPlayer = null
            }
        }
    }

    // Platform MediaSession for Bluetooth / lock-screen controls.
    val mediaSession = remember(context) {
        MediaSession(context, "VundabarWatchPlayer").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = resumePlayback()
                override fun onPause() = pausePlayback()
                override fun onSeekTo(pos: Long) = seekToAbsolute(pos)
                override fun onFastForward() = seekToAbsolute(currentAbsolutePos() + 10_000L)
                override fun onRewind() = seekToAbsolute(currentAbsolutePos() - 10_000L)
            })
            isActive = true
        }
    }
    DisposableEffect(mediaSession) {
        onDispose {
            mediaSession.isActive = false
            mediaSession.release()
        }
    }

    // Update PiP eligibility and MediaSession playback state.
    LaunchedEffect(isPlaying, state.ended, positionMs, state.playbackSpeed, activity) {
        val videoStream = state.playback?.videoStreams?.firstOrNull()
        val ratio = if (videoStream?.width != null && videoStream.height != null && videoStream.width > 0 && videoStream.height > 0) {
            Rational(videoStream.width, videoStream.height)
        } else {
            Rational(16, 9)
        }
        PipStateHolder.updateActivityPipParams(activity, enabled = isPlaying && !state.ended, ratio = ratio)
        val actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_SEEK_TO or
            PlaybackState.ACTION_FAST_FORWARD or PlaybackState.ACTION_REWIND
        val pbState = if (isPlaying) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        mediaSession.setPlaybackState(
            PlaybackState.Builder()
                .setActions(actions)
                .setState(pbState, positionMs, state.playbackSpeed)
                .build(),
        )
    }
    DisposableEffect(activity) {
        onDispose {
            PipStateHolder.updateActivityPipParams(activity, enabled = false)
        }
    }

    // Pause cleanly on screen-lock / app background when NOT in PiP (NO background audio).
    DisposableEffect(lifecycleOwner, inPipMode) {
        val observer = LifecycleEventObserver { _, event ->
            if ((event == Lifecycle.Event.ON_PAUSE || event == Lifecycle.Event.ON_STOP) && !PipStateHolder.inPipMode.value) {
                pausePlayback()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    // Load/reload media source whenever loadGeneration changes.
    var lastLoadGen by remember { mutableStateOf(-1) }
    LaunchedEffect(state.loadGeneration, exoPlayer, rustHandle) {
        val plan = state.playback ?: return@LaunchedEffect
        val isNewPlan = lastLoadGen != state.loadGeneration
        lastLoadGen = state.loadGeneration
        playerError = null
        if (isNewPlan) endedReported = false

        if (useRustNative && rustHandle > 0L) {
            val req = PlayerMediaFactory.buildRustOpenRequest(
                itemId = viewModel.itemId,
                playback = plan,
                localFilePath = state.localFilePath,
                credentials = state.credentials,
                startPositionMs = if (isNewPlan) state.startPositionMs else positionMs,
                preferSoftwareDecode = state.preferSoftwareDecode,
            ) ?: return@LaunchedEffect
            if (isNewPlan) {
                RustPlayerBridge.openSafe(rustHandle, req)
                RustPlayerBridge.nativeSetRate(rustHandle, state.playbackSpeed)
                RustPlayerBridge.nativePlay(rustHandle)
            }
            return@LaunchedEffect
        }

        val exo = exoPlayer ?: return@LaunchedEffect
        val item = if (state.isOfflinePlayback) {
            state.localFilePath?.let { PlayerMediaFactory.buildLocalMediaItem(File(it)) }
        } else {
            PlayerMediaFactory.buildMediaItem(plan, plan.subtitleTracks, state.baseUrl)
        } ?: return@LaunchedEffect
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
            RustPlayerBridge.nativeSetRate(rustHandle, state.playbackSpeed)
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
                    positionMs = snap.positionMs.coerceAtLeast(0L)
                    durationMs = snap.durationMs.takeIf { it > 0L } ?: currentState.playback?.durationMs ?: 0L
                    bufferedAheadMs = snap.bufferedAheadMs.coerceAtLeast(0L)
                    isPlaying = snap.state == "playing"
                    isBuffering = snap.state == "buffering" || snap.state == "opening"
                    if (isPlaying) currentVm.noteHealthyPosition(positionMs)
                    if (snap.state == "ended" && !endedReported) {
                        endedReported = true
                        currentVm.reportEnded(positionMs, durationMs)
                    }
                    if (!snap.error.isNullOrBlank()) {
                        val recovered = currentVm.onPlaybackFailure(positionMs, snap.error)
                        if (!recovered) playerError = snap.error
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

    // Throttled progress sync while playing.
    LaunchedEffect(exoPlayer, rustHandle) {
        while (isActive) {
            delay(5_000)
            if (isPlaying && durationMs > 0L) {
                currentVm.reportProgress(positionMs, durationMs)
            }
        }
    }

    LaunchedEffect(tv, exoPlayer, rustHandle) {
        if (tv) {
            delay(150)
            runCatching { rootFocus.requestFocus() }
        }
    }

    val onRemoteKey: (KeyEvent) -> Boolean = { event ->
        if (!tv || !rootFocused || event.type != KeyEventType.KeyDown) {
            false
        } else {
            when (TvKeyMapper.playerAction(event.key.toRemoteKey())) {
                PlayerRemoteAction.SEEK_BACK -> { seekToAbsolute(positionMs - 10_000L); true }
                PlayerRemoteAction.SEEK_FORWARD -> { seekToAbsolute(positionMs + 10_000L); true }
                PlayerRemoteAction.TOGGLE_PLAY -> { togglePlayback(); true }
                null -> false
            }
        }
    }

    PlayerImmersiveEffect(activity = activity)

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

    val playback = state.playback
    when {
        state.loading && playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Player", onBack = leave)
            LoadingState("Preparing playback…")
        }
        state.error != null && playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Player", onBack = leave)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = "Couldn't start playback")
        }
        playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Player", onBack = leave)
            LoadingState("Preparing playback…")
        }
        else -> {
            val plan = playback
            val intro = PlayerMediaFactory.activeIntroSegment(plan, positionMs)
            val chapter = PlayerMediaFactory.currentChapter(plan, positionMs)
            val nextChapterStart = PlayerMediaFactory.nextChapterStart(plan, positionMs)
            val fraction = scrubFraction ?: if (durationMs > 0L) (positionMs.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f) else 0f
            val previewPosMs = scrubFraction?.let { (it * durationMs).toLong() }

            var brightnessFraction by remember { mutableFloatStateOf(0.5f) }
            val audioManager = remember(context) { context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager }
            var dragStartX by remember { mutableFloatStateOf(0f) }

            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black)
                    .onSizeChanged { viewportSize = it }
                    .onPreviewKeyEvent(onRemoteKey)
                    .onFocusChanged { rootFocused = it.isFocused }
                    .focusRequester(rootFocus)
                    .focusable()
                    .pointerInput(controlsLocked, tv, viewportSize) {
                        if (tv) return@pointerInput
                        detectTapGestures(
                            onTap = { controlsVisible = !controlsVisible },
                            onDoubleTap = { offset ->
                                if (controlsLocked) return@detectTapGestures
                                val w = viewportSize.width.coerceAtLeast(1)
                                when {
                                    offset.x < w * 0.35f -> {
                                        seekToAbsolute(positionMs - 10_000L)
                                        showOsd("−10s")
                                    }
                                    offset.x > w * 0.65f -> {
                                        seekToAbsolute(positionMs + 10_000L)
                                        showOsd("+10s")
                                    }
                                    else -> {
                                        togglePlayback()
                                        showOsd(if (isPlaying) "Paused" else "Playing")
                                    }
                                }
                            },
                        )
                    }
                    .pointerInput(controlsLocked, tv, viewportSize) {
                        if (tv || controlsLocked) return@pointerInput
                        detectVerticalDragGestures(
                            onDragStart = { start -> dragStartX = start.x },
                            onVerticalDrag = { _, dragAmount ->
                                val h = viewportSize.height.coerceAtLeast(1).toFloat()
                                val delta = -dragAmount / (h * 0.7f)
                                val w = viewportSize.width.coerceAtLeast(1)
                                if (dragStartX < w * 0.5f) {
                                    brightnessFraction = (brightnessFraction + delta).coerceIn(0.05f, 1f)
                                    activity?.window?.let { win ->
                                        val lp = win.attributes
                                        lp.screenBrightness = brightnessFraction
                                        win.attributes = lp
                                    }
                                    showOsd("Brightness ${(brightnessFraction * 100).toInt()}%", brightnessFraction)
                                } else {
                                    val am = audioManager ?: return@detectVerticalDragGestures
                                    val maxVol = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                                    val curVol = am.getStreamVolume(AudioManager.STREAM_MUSIC)
                                    val nextVol = (curVol + (delta * maxVol * 1.4f)).toInt().coerceIn(0, maxVol)
                                    am.setStreamVolume(AudioManager.STREAM_MUSIC, nextVol, 0)
                                    val volFrac = nextVol.toFloat() / maxVol.toFloat()
                                    showOsd("Volume ${(volFrac * 100).toInt()}%", volFrac)
                                }
                            },
                        )
                    },
            ) {
                if (useRustNative) {
                    AndroidView(
                        factory = { ctx ->
                            SurfaceView(ctx).apply {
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
                    val resizeMode = when (state.aspectMode) {
                        PlayerAspectMode.Fit -> AspectRatioFrameLayout.RESIZE_MODE_FIT
                        PlayerAspectMode.Zoom -> AspectRatioFrameLayout.RESIZE_MODE_ZOOM
                        PlayerAspectMode.Fill -> AspectRatioFrameLayout.RESIZE_MODE_FILL
                    }
                    AndroidView(
                        factory = { ctx ->
                            PlayerView(ctx).apply {
                                useController = false
                                this.resizeMode = resizeMode
                                setShutterBackgroundColor(android.graphics.Color.BLACK)
                                state.subtitlePrefs.applyTo(subtitleView)
                                player = exoPlayer
                            }
                        },
                        update = { view ->
                            view.player = exoPlayer
                            view.resizeMode = resizeMode
                            state.subtitlePrefs.applyTo(view.subtitleView)
                        },
                        modifier = Modifier.fillMaxSize(),
                    )
                }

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
                    val video = plan.videoStreams.firstOrNull()
                    val audio = plan.audioStreams.firstOrNull { it.index == state.selectedAudioIndex } ?: plan.audioStreams.firstOrNull()
                    val snap = rustSnapshot
                    val pipeline = plan.pipeline
                    val hdrSummary = buildList {
                        pipeline?.effectiveHdrFormat?.takeIf { it.isNotBlank() }?.let { eff ->
                            val src = pipeline.sourceHdrFormat?.takeIf { it.isNotBlank() && it != eff }
                            add(if (src != null) "$src → $eff" else eff)
                        }
                        pipeline?.dvProfile?.let { add("DV P$it") }
                        if (pipeline?.requiresToneMapping == true) add("Tone-map")
                    }.joinToString(" · ").takeIf { it.isNotBlank() }
                    PlayerStatsOverlay(
                        stats = PlayerStatsInfo(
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
                        ),
                        onClose = viewModel::toggleStats,
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .displayCutoutPadding()
                            .statusBarsPadding()
                            .padding(top = 64.dp, end = 12.dp),
                    )
                }

                if (!inPipMode) {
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
                        onBack = leave,
                        onEnterPip = { PipStateHolder.requestEnterPip(activity) },
                        onToggleLock = { controlsLocked = !controlsLocked },
                        onRetry = { playerError = null; viewModel.load() },
                        onOpenNext = { nextId ->
                            if (durationMs > 0L) viewModel.reportProgress(durationMs, durationMs, force = true)
                            onOpenNext(nextId)
                        },
                        onReplay = {
                            viewModel.dismissEnded()
                            endedReported = false
                            seekToAbsolute(0L)
                            resumePlayback()
                        },
                        onSeekTo = ::seekToAbsolute,
                        onScrubChange = { scrubFraction = it },
                        onScrubFinish = {
                            val target = scrubFraction
                            if (target != null && durationMs > 0L) {
                                seekToAbsolute((target * durationMs).toLong())
                            }
                            scrubFraction = null
                        },
                        onTogglePlayback = ::togglePlayback,
                        onOpenSettingsTab = { tab ->
                            settingsInitialTab = tab
                            showSettingsSheet = true
                        },
                    )

                    FloatingSkipIntroPill(
                        visible = intro != null && !controlsLocked && !state.ended,
                        hudVisible = controlsVisible,
                        onSkip = {
                            intro?.let { seg ->
                                seekToAbsolute(seg.endMs)
                                viewModel.reportProgress(seg.endMs, durationMs, force = true)
                            }
                        },
                        modifier = Modifier.align(Alignment.BottomEnd),
                    )
                }
            }

            if (showSettingsSheet) {
                TrackAndSettingsSheet(
                    playback = plan,
                    isOffline = state.isOfflinePlayback,
                    initialTab = settingsInitialTab,
                    selectedAudio = state.selectedAudioIndex,
                    selectedSubtitleIndex = state.selectedSubtitle?.index,
                    qualityCap = state.qualityCap,
                    audioDecodePreference = state.audioDecodePreference,
                    audioNightMode = state.audioNightMode,
                    playbackSpeed = state.playbackSpeed,
                    aspectMode = state.aspectMode,
                    showStats = state.showStats,
                    onSelectAudio = { idx -> viewModel.chooseAudio(idx, positionMs); showSettingsSheet = false },
                    onSelectSubtitle = { track -> viewModel.chooseSubtitle(track, positionMs); showSettingsSheet = false },
                    onSelectQuality = { cap -> viewModel.setQualityCap(cap, positionMs); showSettingsSheet = false },
                    onSelectAudioDecode = { pref -> viewModel.setAudioDecodePreference(pref, positionMs) },
                    onToggleAudioNightMode = { enabled -> viewModel.setAudioNightMode(enabled, positionMs) },
                    onSelectSpeed = { spd -> viewModel.setPlaybackSpeed(spd) },
                    onCycleAspect = viewModel::cycleAspectMode,
                    onToggleStats = viewModel::toggleStats,
                    onDismiss = { showSettingsSheet = false },
                )
            }
        }
    }
}
