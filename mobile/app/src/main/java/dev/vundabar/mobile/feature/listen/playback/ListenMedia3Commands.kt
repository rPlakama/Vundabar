package dev.vundabar.mobile.feature.listen.playback

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player

/**
 * Narrow command surface of [ListenPlaybackController] that the Media3 player
 * adapter drives.
 *
 * Keeping this as an interface makes the Media3 command -> controller
 * translation pure-JVM testable: tests exercise [ListenMedia3Commands] against
 * an in-memory fake, while production wires the app-singleton controller in.
 * Every method is asynchronous on the controller side (serial playback
 * dispatcher), so commands only enqueue work and never block the Media3 main
 * thread.
 */
interface ListenMedia3Target {
    /** Latest controller snapshot; read on the Media3 application thread. */
    fun currentState(): ListenPlaybackState

    fun play()

    fun pause()

    fun seekTo(ms: Long)

    fun next()

    fun previous()

    fun playIndex(index: Int)

    /** Replace the queue; [autoplay] mirrors Media3 `playWhenReady` at the time of `setMediaItems`. */
    fun replaceQueue(
        tracks: List<ListenQueueTrack>,
        startIndex: Int = 0,
        contextLabel: String? = null,
        autoplay: Boolean = true,
        startPositionMs: Long = 0L,
    )

    fun enqueue(track: ListenQueueTrack)

    fun removeAt(index: Int)

    fun move(from: Int, to: Int)

    fun setRepeat(mode: String)

    fun setShuffle(enabled: Boolean)

    fun clear()
}

/**
 * Translates Media3 `Player` / `SimpleBasePlayer` commands into calls on a
 * [ListenMedia3Target].
 *
 * Media3 owns the public command surface (play/pause, seek incl. next/previous,
 * queue edits, repeat/shuffle, stop) and this class maps it onto the in-house
 * engine contract:
 *  - **next/previous** always go through `controller.next()/previous()` so the
 *    engine's own shuffle order and repeat rules win. Media3's `BasePlayer`
 *    computes a timeline index for `seekToNext`/`seekToPrevious` but passes the
 *    original `seekCommand` to `handleSeek`, which is what we dispatch on.
 *  - **seek to another item** selects it via `playIndex` (the engine restarts
 *    it) and only then seeks within it.
 *  - **setMediaItems** maps to [replaceQueue] with `autoplay = playWhenReady`;
 *    a paused player stays paused and an external controller's
 *    `setMediaItems` + `play()` sequence still starts playback.
 *  - **add/move/remove/replace** are replayed through the single-item queue
 *    commands the native queue supports (`enqueue`, `move`, `removeAt`,
 *    `clear`), in the exact permutation Media3's `Util.moveItems` specifies.
 */
class ListenMedia3Commands(private val target: ListenMedia3Target) {
    /** `Player.setPlayWhenReady` / `play()` / `pause()`. */
    fun setPlayWhenReady(playWhenReady: Boolean) {
        if (playWhenReady) target.play() else target.pause()
    }

    /**
     * `Player.prepare()`: no-op. The controller seeds the native engine lazily
     * on `play()` / `playQueue()`; there is no separate prepared-but-idle state.
     */
    fun prepare() = Unit

    /** `Player.stop()` (notification swipe/stop key): clears the queue and stops the service. */
    fun stop() {
        target.clear()
    }

    /**
     * `SimpleBasePlayer.handleSeek(mediaItemIndex, positionMs, seekCommand)`.
     *
     * `seekCommand` is the `Player.COMMAND_SEEK_*` the public player method was
     * called with (Media3 passes it through even for `ignoreSeek`, where the
     * index is `C.INDEX_UNSET`).
     */
    fun seek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int) {
        when (seekCommand) {
            Player.COMMAND_SEEK_TO_NEXT,
            Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> target.next()

            Player.COMMAND_SEEK_TO_PREVIOUS,
            Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> target.previous()

            Player.COMMAND_SEEK_BACK,
            Player.COMMAND_SEEK_FORWARD -> {
                if (positionMs != C.TIME_UNSET) target.seekTo(positionMs.coerceAtLeast(0L))
            }

            else -> seekInTimeline(mediaItemIndex, positionMs, seekCommand)
        }
    }

    /** `Player.setMediaItems(...)`: replaces the queue, keeping the current source label when the queue is unchanged. */
    fun setMediaItems(mediaItems: List<MediaItem>, startIndex: Int, startPositionMs: Long) {
        val state = target.currentState()
        val tracks = ListenMedia3Mapping.toQueueTracks(mediaItems, state.queue)
        if (tracks.isEmpty()) {
            target.clear()
            return
        }
        val autoplay = playerWantsToPlay(state)
        val index = when {
            startIndex == C.INDEX_UNSET -> 0
            else -> startIndex.coerceIn(0, tracks.lastIndex)
        }
        val positionMs = if (startPositionMs == C.TIME_UNSET || startPositionMs < 0L) 0L else startPositionMs
        val sameQueue = sameTrackOrder(tracks, state.queue)
        target.replaceQueue(
            tracks = tracks,
            startIndex = index,
            contextLabel = if (sameQueue) state.contextLabel else null,
            autoplay = autoplay,
            startPositionMs = positionMs,
        )
    }

    /** `Player.addMediaItems(index, items)`: appends then moves the new block into place. */
    fun addMediaItems(index: Int, mediaItems: List<MediaItem>) {
        val state = target.currentState()
        if (mediaItems.isEmpty()) return
        val tracks = ListenMedia3Mapping.toQueueTracks(mediaItems, state.queue)
        if (state.queue.isEmpty()) {
            target.replaceQueue(
                tracks = tracks,
                startIndex = 0,
                contextLabel = null,
                autoplay = playerWantsToPlay(state),
                startPositionMs = 0L,
            )
            return
        }
        val oldSize = state.queue.size
        val insertAt = index.coerceIn(0, oldSize)
        tracks.forEach { target.enqueue(it) }
        for (offset in tracks.indices) {
            val current = oldSize + offset
            val destination = insertAt + offset
            if (current != destination) target.move(current, destination)
        }
    }

    /** `Player.moveMediaItems(from, to, newIndex)`: replayed as single-item moves. */
    fun moveMediaItems(fromIndex: Int, toIndex: Int, newIndex: Int) {
        val state = target.currentState()
        val size = state.queue.size
        if (size == 0) return
        val from = fromIndex.coerceIn(0, size)
        val to = toIndex.coerceIn(from, size)
        val steps = ListenMedia3Mapping.rangeMoveSteps(size, from, to, newIndex)
        steps.forEach { (current, destination) -> target.move(current, destination) }
    }

    /** `Player.removeMediaItems(from, to)`: removes the range front-to-back; clearing everything calls `clear()`. */
    fun removeMediaItems(fromIndex: Int, toIndex: Int) {
        val state = target.currentState()
        val size = state.queue.size
        if (size == 0) return
        val from = fromIndex.coerceIn(0, size)
        val to = toIndex.coerceIn(from, size)
        if (to <= from) return
        if (from == 0 && to >= size) {
            target.clear()
            return
        }
        repeat(to - from) { target.removeAt(from) }
    }

    /**
     * `Player.replaceMediaItems(from, to, items)`: replaces a range in place.
     * A whole-queue replacement resets to the first new item like Media3's
     * `setMediaItems(..., resetPosition = true)`; partial replacements remove
     * the old range and move the appended new items into the gap.
     */
    fun replaceMediaItems(fromIndex: Int, toIndex: Int, mediaItems: List<MediaItem>) {
        val state = target.currentState()
        val queue = state.queue
        val from = fromIndex.coerceIn(0, queue.size)
        val to = toIndex.coerceIn(from, queue.size)
        val tracks = ListenMedia3Mapping.toQueueTracks(mediaItems, queue)
        if (from == 0 && to == queue.size) {
            if (tracks.isEmpty()) {
                target.clear()
                return
            }
            val autoplay = playerWantsToPlay(state)
            val sameQueue = sameTrackOrder(tracks, queue)
            target.replaceQueue(
                tracks = tracks,
                startIndex = 0,
                contextLabel = if (sameQueue) state.contextLabel else null,
                autoplay = autoplay,
                startPositionMs = 0L,
            )
            return
        }
        repeat(to - from) { target.removeAt(from) }
        if (tracks.isEmpty()) return
        val remaining = queue.size - (to - from)
        val insertAt = from.coerceIn(0, remaining)
        tracks.forEach { target.enqueue(it) }
        for (offset in tracks.indices) {
            val current = remaining + offset
            val destination = insertAt + offset
            if (current != destination) target.move(current, destination)
        }
    }

    /** `Player.setRepeatMode(...)` -> engine repeat string (`off`/`all`/`one`). */
    fun setRepeatMode(repeatMode: Int) {
        target.setRepeat(ListenMedia3Mapping.repeatString(repeatMode))
    }

    /** `Player.setShuffleModeEnabled(...)`. */
    fun setShuffleModeEnabled(enabled: Boolean) {
        target.setShuffle(enabled)
    }

    // ---------------------------------------------------------------------
    // Internal helpers
    // ---------------------------------------------------------------------

    private fun seekInTimeline(mediaItemIndex: Int, positionMs: Long, seekCommand: Int) {
        val state = target.currentState()
        val queue = state.queue
        if (queue.isEmpty()) return
        val currentIndex = state.currentIndex.takeIf { it in queue.indices } ?: 0
        val index = if (mediaItemIndex == C.INDEX_UNSET) currentIndex else mediaItemIndex
        if (index !in queue.indices) return
        val wantsRestart = seekCommand == Player.COMMAND_SEEK_TO_DEFAULT_POSITION && index == currentIndex
        val position = when {
            wantsRestart -> 0L
            positionMs == C.TIME_UNSET || positionMs < 0L -> 0L
            else -> positionMs
        }
        if (index != currentIndex) {
            // Selecting another item restarts it in the native queue; seek after it starts.
            target.playIndex(index)
            if (position > 0L) target.seekTo(position)
        } else {
            target.seekTo(position)
        }
    }

    /**
     * Whether Media3's `playWhenReady` is currently set: a playing or buffering
     * player keeps playing after `setMediaItems`; a paused/ended/idle player
     * only replaces the mirrored queue (the next `play()` seeds the engine).
     */
    private fun playerWantsToPlay(state: ListenPlaybackState): Boolean =
        state.isPlaying || state.isBuffering

    private fun sameTrackOrder(tracks: List<ListenQueueTrack>, queue: List<ListenQueueTrack>): Boolean =
        tracks.size == queue.size && tracks.indices.all { tracks[it].id == queue[it].id }
}
