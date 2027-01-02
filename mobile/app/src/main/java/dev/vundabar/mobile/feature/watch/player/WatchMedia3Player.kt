package dev.vundabar.mobile.feature.watch.player

import android.graphics.SurfaceTexture
import android.net.Uri
import android.os.Looper
import android.util.Log
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.TextureView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot

/** Seek step used by media keys, lock-screen controls and the PlayerView commands. */
internal const val WATCH_SEEK_STEP_MS: Long = 10_000L

/** Engine-agnostic playback phase projected into Media3's `Player` state. */
internal enum class WatchEnginePhase {
    Idle,
    Buffering,
    Ready,
    Ended,
    Error,
}

/**
 * Compose-observed playback state for the current Watch item. The native
 * Rust/NDK engine (polled every 250 ms) and the ExoPlayer fallback both feed
 * these same fields, so one Media3 state projection covers both backends.
 */
internal data class WatchPlaybackObservation(
    val positionMs: Long = 0L,
    val durationMs: Long = 0L,
    val bufferedAheadMs: Long = 0L,
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val isEnded: Boolean = false,
    val errorMessage: String? = null,
    val fallbackActive: Boolean = false,
    val playbackSpeed: Float = 1f,
    val loadGeneration: Int = 0,
    val planDurationMs: Long = 0L,
    val baseUrl: String = "",
)

/**
 * Immutable, engine-agnostic snapshot of the Watch player used to build the
 * Media3 `Player` state, `MediaSession` metadata and `MediaItem`s.
 */
internal data class WatchMedia3Snapshot(
    val itemId: Long = 0L,
    val hasMedia: Boolean = false,
    val loadGeneration: Int = 0,
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val artworkUrl: String? = null,
    val durationMs: Long = 0L,
    val positionMs: Long = 0L,
    val bufferedAheadMs: Long = 0L,
    val playbackSpeed: Float = 1f,
    val phase: WatchEnginePhase = WatchEnginePhase.Idle,
    val isPlaying: Boolean = false,
    val errorMessage: String? = null,
    val videoWidth: Int = 0,
    val videoHeight: Int = 0,
    val isAudioOnly: Boolean = false,
    val surfaceAttached: Boolean = false,
    val hasPreviousEpisode: Boolean = false,
    val hasNextEpisode: Boolean = false,
) {
    /**
     * True once the native engine reports a ready video (or audio-only) stream
     * on an attached surface; used to emit Media3's one-shot
     * `onRenderedFirstFrame` event so `PlayerView` can retire its shutter.
     */
    val firstFrameReady: Boolean
        get() = phase == WatchEnginePhase.Ready &&
            surfaceAttached &&
            (videoWidth > 0 || isAudioOnly)
}

/**
 * Pure projection of the current Watch playback observation into a
 * [WatchMedia3Snapshot]. Keeps the Media3 mapping free of Android/JNI calls so
 * it can be exercised by plain JVM tests.
 */
internal fun buildWatchMedia3Snapshot(
    itemId: Long,
    detail: WatchItemDetail?,
    raw: RustPlayerSnapshot?,
    observation: WatchPlaybackObservation,
): WatchMedia3Snapshot {
    val rawState = raw?.state?.trim()?.lowercase().orEmpty()
    val error = observation.errorMessage?.takeIf { it.isNotBlank() }
    val ended = observation.isEnded || rawState == "ended"
    val buffering = observation.isBuffering ||
        rawState == "loading" ||
        rawState == "opening" ||
        rawState == "buffering"
    val phase = when {
        error != null -> WatchEnginePhase.Error
        ended -> WatchEnginePhase.Ended
        buffering -> WatchEnginePhase.Buffering
        observation.fallbackActive -> WatchEnginePhase.Ready
        observation.isPlaying || rawState == "playing" || rawState == "paused" || rawState == "ready" -> WatchEnginePhase.Ready
        else -> WatchEnginePhase.Idle
    }
    val durationMs = observation.durationMs.takeIf { it > 0L }
        ?: observation.planDurationMs.takeIf { it > 0L }
        ?: raw?.durationMs?.takeIf { it > 0L }
        ?: 0L
    val positionMs = observation.positionMs.coerceAtLeast(0L).let { pos ->
        if (durationMs > 0L) pos.coerceAtMost(durationMs) else pos
    }
    val rawPlaying = rawState == "playing"
    val title = detail?.item?.title?.takeIf { it.isNotBlank() } ?: raw?.currentTitle.orEmpty()
    val artist = detail?.item?.subtitle?.takeIf { it.isNotBlank() } ?: raw?.currentArtist.orEmpty()
    val album = raw?.currentAlbum.orEmpty()
    val cover = detail?.item?.posterUrl?.takeIf { it.isNotBlank() }
        ?: raw?.currentCoverUrl?.takeIf { it.isNotBlank() }
    return WatchMedia3Snapshot(
        itemId = itemId,
        hasMedia = detail != null || raw != null || observation.fallbackActive || observation.planDurationMs > 0L,
        loadGeneration = observation.loadGeneration,
        title = title,
        artist = artist,
        album = album,
        artworkUrl = cover?.let { ServerOrigin.resolve(observation.baseUrl, it) },
        durationMs = durationMs,
        positionMs = positionMs,
        bufferedAheadMs = observation.bufferedAheadMs.coerceAtLeast(0L),
        playbackSpeed = observation.playbackSpeed.takeIf { it.isFinite() && it > 0f } ?: 1f,
        phase = phase,
        isPlaying = phase == WatchEnginePhase.Ready && (observation.isPlaying || rawPlaying),
        errorMessage = error,
        videoWidth = raw?.videoWidth ?: 0,
        videoHeight = raw?.videoHeight ?: 0,
        isAudioOnly = raw?.isAudioOnly == true,
        surfaceAttached = raw?.surfaceAttached == true,
        hasPreviousEpisode = detail?.previousEpisode != null,
        hasNextEpisode = detail?.nextEpisode != null,
    )
}

/**
 * Callbacks through which the Media3 player, [PlayerView] surface binding and
 * Media3 `MediaSession` media keys drive the existing Watch playback actions.
 * [PlayerScreen] wires these to `RustPlayerBridge`/`PlayerViewModel`; tests
 * substitute recording fakes.
 */
internal class WatchPlayerActions(
    val onPlay: () -> Unit = {},
    val onPause: () -> Unit = {},
    val onTogglePlay: () -> Unit = {},
    val onSeekTo: (Long) -> Unit = {},
    val onStepSeek: (Long) -> Unit = {},
    val onSkipPrevious: () -> Unit = {},
    val onSkipNext: () -> Unit = {},
    val onSetPlaybackSpeed: (Float) -> Unit = {},
    val onStop: () -> Unit = {},
    val onRelease: () -> Unit = {},
    val onSurfaceChanged: (Surface?) -> Unit = {},
)

/** Pure classification of the objects Media3 may pass as video output. */
internal enum class WatchVideoOutputKind {
    None,
    Surface,
    SurfaceHolder,
    SurfaceView,
    TextureView,
    Unsupported,
}

internal fun classifyWatchVideoOutput(output: Any?): WatchVideoOutputKind = when (output) {
    null -> WatchVideoOutputKind.None
    is Surface -> WatchVideoOutputKind.Surface
    is SurfaceView -> WatchVideoOutputKind.SurfaceView
    is SurfaceHolder -> WatchVideoOutputKind.SurfaceHolder
    is TextureView -> WatchVideoOutputKind.TextureView
    else -> WatchVideoOutputKind.Unsupported
}

/**
 * Translates Media3's `setVideoSurface`/`setVideoSurfaceView`/
 * `setVideoSurfaceHolder`/`setVideoTextureView` callbacks into engine surface
 * attach/detach events.
 *
 * `PlayerView` passes its internal `SurfaceView`; we register a
 * [SurfaceHolder.Callback] and only hand a valid [Surface] to the engine on
 * `surfaceCreated`, mirroring the previous native `SurfaceView` wiring. A
 * destroyed surface is detached immediately so the page-flipping decoder can
 * never render into a stale `ANativeWindow` (PiP transitions, activity
 * recreation, player release). Clear calls follow Media3's contract: `null`
 * clears whatever is active, a non-null argument only clears its own output.
 */
@UnstableApi
internal class WatchVideoOutputController(
    private val onSurfaceChanged: (Surface?) -> Unit,
) {
    private var activeOutput: Any? = null
    private var holderCallback: SurfaceHolder.Callback? = null
    private var textureListener: TextureView.SurfaceTextureListener? = null
    private var textureSurface: Surface? = null

    fun setOutput(videoOutput: Any) {
        if (activeOutput === videoOutput) return
        clearOutput(null)
        activeOutput = videoOutput
        when (videoOutput) {
            is SurfaceView -> attachHolderSurfaceView(videoOutput)
            is SurfaceHolder -> attachHolder(videoOutput)
            is Surface -> publishSurface(videoOutput)
            is TextureView -> attachTextureView(videoOutput)
            else -> {
                activeOutput = null
                Log.w(TAG, "Unsupported video output: ${videoOutput.javaClass.name}")
            }
        }
    }

    fun clearOutput(videoOutput: Any?) {
        val current = activeOutput
        if (videoOutput != null && current !== videoOutput) return
        when (current) {
            is SurfaceView -> detachHolderSurfaceView(current)
            is SurfaceHolder -> detachHolder(current)
            is TextureView -> detachTextureView(current)
            is Surface -> Unit
            null -> Unit
        }
        val hadSurface = current != null
        activeOutput = null
        if (hadSurface) {
            publishSurface(null)
        }
    }

    private fun attachHolderSurfaceView(view: SurfaceView) {
        val holder = runCatching { view.holder }.getOrNull()
        if (holder == null) {
            activeOutput = null
            return
        }
        attachHolder(holder)
    }

    private fun detachHolderSurfaceView(view: SurfaceView) {
        val holder = runCatching { view.holder }.getOrNull() ?: return
        detachHolder(holder)
    }

    private fun attachHolder(holder: SurfaceHolder) {
        val callback = object : SurfaceHolder.Callback {
            override fun surfaceCreated(h: SurfaceHolder) {
                if (activeOutput != null) {
                    publishSurface(runCatching { h.surface }.getOrNull())
                }
            }

            override fun surfaceChanged(h: SurfaceHolder, format: Int, width: Int, height: Int) = Unit

            override fun surfaceDestroyed(h: SurfaceHolder) {
                if (activeOutput != null) {
                    publishSurface(null)
                }
            }
        }
        holderCallback = callback
        runCatching { holder.addCallback(callback) }
        val surface = runCatching { holder.surface }.getOrNull()
        if (surface != null && runCatching { surface.isValid }.getOrDefault(false)) {
            publishSurface(surface)
        }
    }

    private fun detachHolder(holder: SurfaceHolder) {
        val callback = holderCallback ?: return
        holderCallback = null
        runCatching { holder.removeCallback(callback) }
    }

    private fun attachTextureView(view: TextureView) {
        val listener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(st: SurfaceTexture, width: Int, height: Int) {
                if (activeOutput == null) return
                val surface = Surface(st)
                textureSurface = surface
                publishSurface(surface)
            }

            override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, width: Int, height: Int) = Unit

            override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
                releaseTextureSurface()
                if (activeOutput != null) {
                    publishSurface(null)
                }
                return true
            }

            override fun onSurfaceTextureUpdated(st: SurfaceTexture) = Unit
        }
        textureListener = listener
        runCatching { view.surfaceTextureListener = listener }
        if (runCatching { view.isAvailable }.getOrDefault(false)) {
            runCatching { view.surfaceTexture }.getOrNull()?.let { st ->
                val surface = Surface(st)
                textureSurface = surface
                publishSurface(surface)
            }
        }
    }

    private fun detachTextureView(view: TextureView) {
        if (textureListener == null) return
        textureListener = null
        runCatching { view.surfaceTextureListener = null }
        releaseTextureSurface()
    }

    private fun releaseTextureSurface() {
        val surface = textureSurface ?: return
        textureSurface = null
        runCatching { surface.release() }
    }

    private fun publishSurface(surface: Surface?) {
        onSurfaceChanged(surface)
    }

    private companion object {
        const val TAG = "WatchVideoOutput"
    }
}

/**
 * Pure routing of Media3 `Player` commands to [WatchPlayerActions]. Kept
 * separate from [WatchMedia3Player] so the command -> action mapping is
 * unit-testable on the JVM without constructing `SimpleBasePlayer`.
 */
@UnstableApi
internal class WatchPlayerCommandRouter(
    private val actionsProvider: () -> WatchPlayerActions,
) {
    fun setPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        val actions = actionsProvider()
        if (playWhenReady) actions.onPlay() else actions.onPause()
        return Futures.immediateVoidFuture()
    }

    fun seek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        val actions = actionsProvider()
        when (seekCommand) {
            Player.COMMAND_SEEK_BACK -> actions.onStepSeek(-WATCH_SEEK_STEP_MS)
            Player.COMMAND_SEEK_FORWARD -> actions.onStepSeek(WATCH_SEEK_STEP_MS)
            Player.COMMAND_SEEK_TO_PREVIOUS,
            Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> actions.onSkipPrevious()
            Player.COMMAND_SEEK_TO_NEXT,
            Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> actions.onSkipNext()
            else -> when {
                positionMs == C.TIME_UNSET -> {
                    if (mediaItemIndex != C.INDEX_UNSET && mediaItemIndex >= 0) {
                        actions.onSeekTo(0L)
                    }
                }
                positionMs >= 0L -> actions.onSeekTo(positionMs)
                else -> Unit
            }
        }
        return Futures.immediateVoidFuture()
    }

    fun setPlaybackParameters(parameters: PlaybackParameters): ListenableFuture<*> {
        val speed = parameters.speed
        if (speed.isFinite() && speed > 0f) {
            actionsProvider().onSetPlaybackSpeed(speed)
        }
        return Futures.immediateVoidFuture()
    }

    fun stop(): ListenableFuture<*> {
        actionsProvider().onStop()
        return Futures.immediateVoidFuture()
    }

    fun release(): ListenableFuture<*> {
        actionsProvider().onRelease()
        return Futures.immediateVoidFuture()
    }
}

/**
 * Pure Media3 state projection + adapter helpers for the Watch player.
 *
 * The Watch playback backend stays the in-house Rust/NDK engine (or, when the
 * native library is absent, the existing ExoPlayer fallback); this factory only
 * describes that state to Media3 (`PlayerView`, `MediaSession`, controllers).
 */
@UnstableApi
internal object WatchMedia3StateFactory {
    private const val MEDIA_ID_PREFIX = "watch:"

    fun mediaId(itemId: Long): String = "$MEDIA_ID_PREFIX$itemId"

    fun mediaUid(itemId: Long): String = "watch-uid:$itemId"

    /**
     * Command codes exposed to `PlayerView` and `MediaSession`, in a pure list
     * so the gating contract is JVM-testable (`Player.Commands` relies on
     * Android's `SparseBooleanArray`, which is stubbed in local unit tests).
     * Skip-to-next/previous are only advertised when the episode actually has
     * a neighbour, mirroring the old `PlaybackState.ACTION_SKIP_TO_*` gating.
     */
    fun commandCodesFor(snapshot: WatchMedia3Snapshot): List<Int> = buildList {
        add(Player.COMMAND_PLAY_PAUSE)
        add(Player.COMMAND_STOP)
        add(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
        add(Player.COMMAND_SEEK_BACK)
        add(Player.COMMAND_SEEK_FORWARD)
        add(Player.COMMAND_SET_SPEED_AND_PITCH)
        add(Player.COMMAND_SET_VIDEO_SURFACE)
        add(Player.COMMAND_GET_TIMELINE)
        add(Player.COMMAND_GET_CURRENT_MEDIA_ITEM)
        add(Player.COMMAND_GET_METADATA)
        add(Player.COMMAND_RELEASE)
        if (snapshot.hasPreviousEpisode) {
            add(Player.COMMAND_SEEK_TO_PREVIOUS)
            add(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
        }
        if (snapshot.hasNextEpisode) {
            add(Player.COMMAND_SEEK_TO_NEXT)
            add(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
        }
    }

    /** Builds the Media3 [Player.Commands] set advertised for [snapshot]. */
    fun commandsFor(snapshot: WatchMedia3Snapshot): Player.Commands {
        val builder = Player.Commands.Builder()
        commandCodesFor(snapshot).forEach { command -> builder.add(command) }
        return builder.build()
    }

    fun buildMediaMetadata(snapshot: WatchMedia3Snapshot): MediaMetadata {
        val builder = MediaMetadata.Builder()
            .setTitle(snapshot.title.takeIf { it.isNotBlank() })
            .setArtist(snapshot.artist.takeIf { it.isNotBlank() })
            .setAlbumTitle(snapshot.album.takeIf { it.isNotBlank() })
            .setDurationMs(snapshot.durationMs.takeIf { it > 0L })
            .setMediaType(MediaMetadata.MEDIA_TYPE_VIDEO)
            .setIsPlayable(true)
        snapshot.artworkUrl?.takeIf { it.isNotBlank() }?.let { url ->
            builder.setArtworkUri(Uri.parse(url))
        }
        return builder.build()
    }

    fun buildMediaItem(snapshot: WatchMedia3Snapshot): MediaItem =
        buildMediaItem(snapshot, buildMediaMetadata(snapshot))

    private fun buildMediaItem(snapshot: WatchMedia3Snapshot, metadata: MediaMetadata): MediaItem =
        MediaItem.Builder()
            .setMediaId(mediaId(snapshot.itemId))
            .setMediaMetadata(metadata)
            .build()

    /**
     * Builds the Media3 [SimpleBasePlayer.State] for [snapshot].
     *
     * @param emitFirstFrame one-shot `onRenderedFirstFrame` signal; only
     *   honored when [WatchMedia3Snapshot.firstFrameReady] is true.
     */
    fun buildState(
        snapshot: WatchMedia3Snapshot,
        emitFirstFrame: Boolean = false,
    ): SimpleBasePlayer.State {
        val builder = SimpleBasePlayer.State.Builder()
            .setAvailableCommands(commandsFor(snapshot))
            .setRepeatMode(Player.REPEAT_MODE_OFF)
            .setShuffleModeEnabled(false)
            .setSeekBackIncrementMs(WATCH_SEEK_STEP_MS)
            .setSeekForwardIncrementMs(WATCH_SEEK_STEP_MS)
            .setMaxSeekToPreviousPositionMs(WATCH_SEEK_STEP_MS)
            .setPlaybackParameters(PlaybackParameters(snapshot.playbackSpeed))
            .setNewlyRenderedFirstFrame(emitFirstFrame && snapshot.firstFrameReady)
        if (!snapshot.hasMedia) {
            return builder
                .setPlaybackState(Player.STATE_IDLE)
                .setPlayWhenReady(false, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
                .build()
        }
        val metadata = buildMediaMetadata(snapshot)
        builder.setPlaylistMetadata(metadata)
        val durationMs = snapshot.durationMs.coerceAtLeast(0L)
        val mediaItemData = SimpleBasePlayer.MediaItemData.Builder(mediaUid(snapshot.itemId))
            .setMediaItem(buildMediaItem(snapshot, metadata))
            .setMediaMetadata(metadata)
            .setDurationUs(if (durationMs > 0L) durationMs * 1_000L else C.TIME_UNSET)
            .setIsSeekable(true)
            .setIsDynamic(false)
            .setDefaultPositionUs(0L)
            .build()
        val playbackState = when (snapshot.phase) {
            WatchEnginePhase.Buffering -> Player.STATE_BUFFERING
            WatchEnginePhase.Ready -> Player.STATE_READY
            WatchEnginePhase.Ended -> Player.STATE_ENDED
            WatchEnginePhase.Error, WatchEnginePhase.Idle -> Player.STATE_IDLE
        }
        val playWhenReady = when (snapshot.phase) {
            WatchEnginePhase.Buffering -> true
            WatchEnginePhase.Ready -> snapshot.isPlaying
            WatchEnginePhase.Idle, WatchEnginePhase.Ended, WatchEnginePhase.Error -> false
        }
        val rawPositionMs = snapshot.positionMs.coerceAtLeast(0L)
        val positionMs = if (durationMs > 0L) rawPositionMs.coerceAtMost(durationMs) else rawPositionMs
        val bufferedPositionMs = (positionMs + snapshot.bufferedAheadMs.coerceAtLeast(0L)).let { buffered ->
            if (durationMs > 0L) buffered.coerceAtMost(durationMs) else buffered
        }
        val bufferedAheadMs = (bufferedPositionMs - positionMs).coerceAtLeast(0L)
        val error = snapshot.errorMessage?.takeIf { it.isNotBlank() }
        return builder
            .setPlaylist(listOf(mediaItemData))
            .setPlaybackState(playbackState)
            .setPlayWhenReady(playWhenReady, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setIsLoading(playbackState == Player.STATE_BUFFERING)
            .setPlayerError(error?.let { PlaybackException(it, null, PlaybackException.ERROR_CODE_UNSPECIFIED) })
            .setContentPositionMs(positionMs)
            .setContentBufferedPositionMs(SimpleBasePlayer.PositionSupplier.getConstant(bufferedPositionMs))
            .setTotalBufferedDurationMs(SimpleBasePlayer.PositionSupplier.getConstant(bufferedAheadMs))
            .setVideoSize(if (snapshot.videoWidth > 0 && snapshot.videoHeight > 0) VideoSize(snapshot.videoWidth, snapshot.videoHeight) else VideoSize.UNKNOWN)
            .build()
    }
}

/**
 * Pure, stateful projection from Compose-observed playback snapshots to Media3
 * `SimpleBasePlayer.State`s. Owns the one-shot `onRenderedFirstFrame` gating:
 * the very first `getState()` only initializes the base state and is not
 * dispatched as an event, so first-frame signals start from the second read;
 * each signal fires once per load generation / video-output binding.
 *
 * Kept separate from [WatchMedia3Player] so the projection contract is
 * unit-testable on the JVM without constructing `SimpleBasePlayer`.
 */
internal class WatchMedia3StateProjector(
    private val snapshotProvider: () -> WatchMedia3Snapshot,
) {
    private var lastLoadGeneration: Int = Int.MIN_VALUE
    private var firstFrameEmitted: Boolean = false
    private var stateReads: Int = 0

    /** Called when PlayerView (re)binds its surface; its shutter closes again. */
    fun resetFirstFrame() {
        firstFrameEmitted = false
    }

    fun readState(): SimpleBasePlayer.State {
        stateReads += 1
        val snapshot = snapshotProvider()
        if (snapshot.loadGeneration != lastLoadGeneration) {
            lastLoadGeneration = snapshot.loadGeneration
            firstFrameEmitted = false
        }
        val emitFirstFrame = stateReads > 1 && !firstFrameEmitted && snapshot.firstFrameReady
        if (emitFirstFrame) firstFrameEmitted = true
        return WatchMedia3StateFactory.buildState(snapshot, emitFirstFrame)
    }
}

/**
 * Media3 [SimpleBasePlayer] that exposes the in-house Watch backend (or the
 * ExoPlayer fallback) to the Jetpack media layer.
 *
 * It owns no decoder: `RustPlayerBridge` remains the only native Watch playback
 * backend. Commands are routed to [WatchPlayerActions]; `getState()` projects
 * the Compose-observed playback state built by [WatchMedia3StateFactory].
 * `PlayerView` automatically hands its video surface to
 * [handleSetVideoOutput], which binds it to the native engine.
 */
@UnstableApi
internal class WatchMedia3Player(
    snapshotProvider: () -> WatchMedia3Snapshot,
    private val actionsProvider: () -> WatchPlayerActions,
) : SimpleBasePlayer(Looper.getMainLooper()) {
    private val stateProjector = WatchMedia3StateProjector(snapshotProvider)
    private val commandRouter = WatchPlayerCommandRouter(actionsProvider)
    private val videoOutput = WatchVideoOutputController { surface ->
        actionsProvider().onSurfaceChanged(surface)
    }

    override fun getState(): State = stateProjector.readState()

    /** Requests a fresh state projection (called when Compose-observed state changes). */
    fun refreshState() {
        invalidateState()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> =
        commandRouter.setPlayWhenReady(playWhenReady)

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> =
        commandRouter.seek(mediaItemIndex, positionMs, seekCommand)

    override fun handleSetPlaybackParameters(playbackParameters: PlaybackParameters): ListenableFuture<*> =
        commandRouter.setPlaybackParameters(playbackParameters)

    override fun handleStop(): ListenableFuture<*> = commandRouter.stop()

    override fun handleRelease(): ListenableFuture<*> {
        videoOutput.clearOutput(null)
        return commandRouter.release()
    }

    override fun handleSetVideoOutput(videoOutput: Any): ListenableFuture<*> {
        this.videoOutput.setOutput(videoOutput)
        // A newly bound PlayerView starts with its shutter closed; wait for the
        // next rendered-first-frame signal from the native engine.
        stateProjector.resetFirstFrame()
        return Futures.immediateVoidFuture()
    }

    override fun handleClearVideoOutput(videoOutput: Any?): ListenableFuture<*> {
        this.videoOutput.clearOutput(videoOutput)
        return Futures.immediateVoidFuture()
    }
}

/**
 * Remembers a [WatchMedia3Player] bound to the latest Compose-observed
 * playback state and actions, releases it with the composition, and forwards
 * every recomposition's state changes through `invalidateState()`.
 */
@Composable
internal fun rememberWatchMedia3Player(
    itemId: Long,
    detail: WatchItemDetail?,
    raw: RustPlayerSnapshot?,
    observation: WatchPlaybackObservation,
    actions: WatchPlayerActions,
): WatchMedia3Player {
    val currentItemId by rememberUpdatedState(itemId)
    val currentDetail by rememberUpdatedState(detail)
    val currentRaw by rememberUpdatedState(raw)
    val currentObservation by rememberUpdatedState(observation)
    val currentActions by rememberUpdatedState(actions)
    val player = remember {
        WatchMedia3Player(
            snapshotProvider = {
                buildWatchMedia3Snapshot(
                    itemId = currentItemId,
                    detail = currentDetail,
                    raw = currentRaw,
                    observation = currentObservation,
                )
            },
            actionsProvider = { currentActions },
        )
    }
    DisposableEffect(player) {
        onDispose { player.release() }
    }
    SideEffect {
        player.refreshState()
    }
    return player
}
