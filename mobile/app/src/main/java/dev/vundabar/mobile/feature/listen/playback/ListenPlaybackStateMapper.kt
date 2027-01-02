package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.rust.RustPlayerSnapshot

/**
 * Pure mapping between the native engine snapshot / local queue mirror and the
 * UI-facing [ListenPlaybackState].
 *
 * Rules:
 *  - `playing` -> `isPlaying`; `buffering` / `loading` / `opening` -> `isBuffering`;
 *    `ended` -> `isEnded`; `paused`/`idle` -> neither playing nor buffering.
 *  - A non-blank snapshot `error` (or `state == "error"`) becomes `state.error`;
 *    healthy active states clear a previous error, while `paused`/`idle` retain
 *    it so a failed command stays visible until the next play/clear.
 *  - Metadata from `current_title/artist/album/cover_url` overrides the queue
 *    item when non-blank; `queue_index` wins when it is a valid queue index.
 *  - With `isNative == false` (or a null snapshot) the local queue mirror stays
 *    visible and playback flags drop to idle: graceful degradation.
 */
object ListenPlaybackStateMapper {
    private val BUFFERING_STATES = setOf("buffering", "loading", "opening")
    private val HEALTHY_STATES = setOf("playing", "buffering", "loading", "opening", "ended")

    fun initial(isNative: Boolean): ListenPlaybackState = ListenPlaybackState(isNative = isNative)

    /**
     * Apply a queue-mirror edit to the visible state.
     *
     * [resetPlayback] clears transport flags, position and error (used when a
     * new queue/selection starts or the queue is cleared). Otherwise current
     * track identity is preserved so in-place edits (enqueue/move/remove other)
     * do not disturb the playhead. An empty queue always resets transport.
     */
    fun applyQueue(
        previous: ListenPlaybackState,
        mirror: ListenQueueMirror,
        resetPlayback: Boolean = false,
    ): ListenPlaybackState {
        val index = if (mirror.currentIndex in mirror.queue.indices) mirror.currentIndex else -1
        val current = mirror.queue.getOrNull(index)
        val queueEmpty = mirror.queue.isEmpty()
        val sameTrack = current != null && previous.current != null &&
            current.id == previous.current.id &&
            current.url == previous.current.url &&
            current.title == previous.current.title
        val keepProgress = !resetPlayback && !queueEmpty && sameTrack
        val durationMs = when {
            queueEmpty -> 0L
            keepProgress && previous.durationMs > 0L -> previous.durationMs
            else -> current?.durationMs?.coerceAtLeast(0L) ?: 0L
        }
        val positionMs = if (keepProgress) previous.positionMs.coerceAtLeast(0L) else 0L
        return previous.copy(
            queue = mirror.queue,
            currentIndex = index,
            current = current,
            shuffle = mirror.shuffle,
            repeat = mirror.repeat,
            contextLabel = mirror.contextLabel,
            positionMs = positionMs,
            durationMs = durationMs,
            isPlaying = if (resetPlayback || queueEmpty) false else previous.isPlaying,
            isBuffering = if (resetPlayback || queueEmpty) false else previous.isBuffering,
            isEnded = if (resetPlayback || queueEmpty) false else previous.isEnded,
            error = if (resetPlayback || queueEmpty) null else previous.error,
            isAudioOnly = if (queueEmpty) false else previous.isAudioOnly,
        )
    }

    /**
     * Map one Rust snapshot onto the state. [mirror] is the controller's
     * current queue mirror (already synced from the snapshot's queue index and
     * shuffle/repeat flags when those are valid).
     */
    fun applySnapshot(
        previous: ListenPlaybackState,
        mirror: ListenQueueMirror,
        snapshot: RustPlayerSnapshot?,
        isNative: Boolean,
    ): ListenPlaybackState {
        if (!isNative || snapshot == null) {
            val base = applyQueue(previous, mirror)
            return base.copy(
                isNative = isNative,
                isPlaying = if (isNative) previous.isPlaying else false,
                isBuffering = if (isNative) previous.isBuffering else false,
                isEnded = if (isNative) previous.isEnded else false,
            )
        }

        val queue = mirror.queue
        val queueEmpty = queue.isEmpty()
        val snapIndex = snapshot.queueIndex
        val effectiveIndex = when {
            snapIndex in queue.indices -> snapIndex
            mirror.currentIndex in queue.indices -> mirror.currentIndex
            else -> -1
        }
        val current = queue.getOrNull(effectiveIndex)?.let { mergeSnapshotMetadata(it, snapshot) }
        val snapshotHasQueue = snapshot.queueLen > 0 || snapshot.queueIndex >= 0
        val shuffle = if (snapshotHasQueue || queueEmpty) snapshot.shuffle else mirror.shuffle
        val repeat = if (snapshotHasQueue || queueEmpty) ListenRepeat.normalize(snapshot.repeat) else mirror.repeat

        val engineState = snapshot.state.trim().lowercase()
        val snapError = snapshot.error?.takeIf { it.isNotBlank() }
        val mappedError = when {
            snapError != null -> snapError
            engineState == "error" -> ListenPlaybackErrors.PLAYBACK_ERROR
            engineState in HEALTHY_STATES -> null
            else -> previous.error
        }
        val isPlaying = !queueEmpty && engineState == "playing"
        val isBuffering = !queueEmpty && engineState in BUFFERING_STATES
        val isEnded = !queueEmpty && engineState == "ended"
        val positionMs = if (queueEmpty) 0L else snapshot.positionMs.coerceAtLeast(0L)
        val durationMs = when {
            queueEmpty -> 0L
            snapshot.durationMs > 0L -> snapshot.durationMs
            else -> current?.durationMs?.takeIf { it > 0L }
                ?: if (effectiveIndex == previous.currentIndex) previous.durationMs else 0L
        }
        return previous.copy(
            queue = queue,
            currentIndex = effectiveIndex,
            current = current,
            isPlaying = isPlaying,
            isBuffering = isBuffering,
            positionMs = positionMs,
            durationMs = durationMs,
            shuffle = shuffle,
            repeat = repeat,
            error = mappedError,
            isNative = isNative,
            contextLabel = mirror.contextLabel,
            isEnded = isEnded,
            isAudioOnly = if (queueEmpty) false else snapshot.isAudioOnly,
        )
    }

    /** Degraded state when the native engine is absent: queue stays visible, playback cannot run. */
    fun unavailable(
        previous: ListenPlaybackState,
        mirror: ListenQueueMirror,
        error: String = ListenPlaybackErrors.NATIVE_UNAVAILABLE,
    ): ListenPlaybackState = applyQueue(previous, mirror, resetPlayback = true).copy(
        isNative = false,
        error = error,
        isPlaying = false,
        isBuffering = false,
        isEnded = false,
    )

    private fun mergeSnapshotMetadata(track: ListenQueueTrack, snapshot: RustPlayerSnapshot): ListenQueueTrack {
        val title = snapshot.currentTitle.takeIf { it.isNotBlank() } ?: track.title
        val artist = snapshot.currentArtist.takeIf { it.isNotBlank() } ?: track.artist
        val album = snapshot.currentAlbum.takeIf { it.isNotBlank() } ?: track.album
        val cover = snapshot.currentCoverUrl?.takeIf { it.isNotBlank() } ?: track.coverUrl
        if (title == track.title && artist == track.artist && album == track.album && cover == track.coverUrl) {
            return track
        }
        return track.copy(title = title, artist = artist, album = album, coverUrl = cover)
    }
}
