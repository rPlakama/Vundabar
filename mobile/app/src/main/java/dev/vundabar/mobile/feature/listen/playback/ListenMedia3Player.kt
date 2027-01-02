package dev.vundabar.mobile.feature.listen.playback

import android.os.Looper
import androidx.media3.common.MediaItem
import androidx.media3.common.SimpleBasePlayer
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Media3 [androidx.media3.common.Player] adapter in front of the in-house
 * Listen engine.
 *
 * The [ListenPlaybackController] remains the single source of truth and the
 * only backend that decodes/outputs audio (Rust/NDK). This player projects the
 * controller state into Media3's `SimpleBasePlayer.State` so that a
 * `MediaSession`, the default Media3 notification, media keys, Bluetooth/AVRCP
 * and external `MediaController`s all work on a standard Jetpack media
 * surface. No ExoPlayer is created and no second playback path exists.
 *
 * Threading:
 *  - Media3 calls every handler on the `applicationLooper` (the main looper,
 *    which is also what `MediaSession` requires).
 *  - Handlers only enqueue controller work on its serial playback dispatcher
 *    and return an already-completed future, so the main thread never blocks
 *    on JNI/engine commands.
 *  - A collector on the main dispatcher calls `invalidateState()` whenever the
 *    controller publishes a new snapshot (250 ms poll or command response),
 *    which is how async engine transitions reach `MediaSession` listeners.
 */
class ListenMedia3Player(
    private val controller: ListenPlaybackController,
    applicationLooper: Looper,
) : SimpleBasePlayer(applicationLooper) {
    private val commands = ListenMedia3Commands(controller)
    private val stateScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var stateJob: Job? = null

    init {
        stateJob = stateScope.launch {
            controller.state.collect { invalidateFromController() }
        }
    }

    override fun getState(): SimpleBasePlayer.State =
        ListenMedia3Mapping.mapState(controller.state.value)

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        commands.setPlayWhenReady(playWhenReady)
        return Futures.immediateVoidFuture()
    }

    override fun handlePrepare(): ListenableFuture<*> {
        commands.prepare()
        return Futures.immediateVoidFuture()
    }

    override fun handleStop(): ListenableFuture<*> {
        commands.stop()
        return Futures.immediateVoidFuture()
    }

    override fun handleRelease(): ListenableFuture<*> {
        stateJob?.cancel()
        stateJob = null
        stateScope.cancel()
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(
        mediaItemIndex: Int,
        positionMs: Long,
        seekCommand: Int,
    ): ListenableFuture<*> {
        commands.seek(mediaItemIndex, positionMs, seekCommand)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetMediaItems(
        mediaItems: List<MediaItem>,
        startIndex: Int,
        startPositionMs: Long,
    ): ListenableFuture<*> {
        commands.setMediaItems(mediaItems, startIndex, startPositionMs)
        return Futures.immediateVoidFuture()
    }

    override fun handleAddMediaItems(index: Int, mediaItems: List<MediaItem>): ListenableFuture<*> {
        commands.addMediaItems(index, mediaItems)
        return Futures.immediateVoidFuture()
    }

    override fun handleMoveMediaItems(fromIndex: Int, toIndex: Int, newIndex: Int): ListenableFuture<*> {
        commands.moveMediaItems(fromIndex, toIndex, newIndex)
        return Futures.immediateVoidFuture()
    }

    override fun handleReplaceMediaItems(
        fromIndex: Int,
        toIndex: Int,
        mediaItems: List<MediaItem>,
    ): ListenableFuture<*> {
        commands.replaceMediaItems(fromIndex, toIndex, mediaItems)
        return Futures.immediateVoidFuture()
    }

    override fun handleRemoveMediaItems(fromIndex: Int, toIndex: Int): ListenableFuture<*> {
        commands.removeMediaItems(fromIndex, toIndex)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetRepeatMode(repeatMode: Int): ListenableFuture<*> {
        commands.setRepeatMode(repeatMode)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetShuffleModeEnabled(shuffleModeEnabled: Boolean): ListenableFuture<*> {
        commands.setShuffleModeEnabled(shuffleModeEnabled)
        return Futures.immediateVoidFuture()
    }

    private fun invalidateFromController() {
        invalidateState()
    }
}
