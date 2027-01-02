package dev.vundabar.mobile.feature.listen.playback

/** Restart threshold for `previous()`: beyond 3s the current track restarts. */
const val LISTEN_RESTART_THRESHOLD_MS: Long = 3_000L

/**
 * Local mirror of the native queue's item list and selection.
 *
 * The native engine owns shuffle order and playback; this mirror mirrors the
 * *items* list (original insertion order), the selected item index, shuffle /
 * repeat flags and the optional context label so Compose can render the queue
 * immediately and so the controller can seed a fresh engine handle after the
 * service is destroyed.
 */
data class ListenQueueMirror(
    val queue: List<ListenQueueTrack> = emptyList(),
    val currentIndex: Int = -1,
    val shuffle: Boolean = false,
    val repeat: String = ListenRepeat.OFF,
    val contextLabel: String? = null,
) {
    val current: ListenQueueTrack? get() = queue.getOrNull(currentIndex)

    val isEmpty: Boolean get() = queue.isEmpty()
}

/**
 * Pure queue transforms matching the web `listen/audio_engine.js` semantics
 * where observable in the items list (indices, insert position, move mapping).
 *
 * Every operation is total: invalid indices return the mirror unchanged.
 */
object ListenQueueMath {
    /** Replace the queue and select [startIndex] (clamped). Keeps shuffle/repeat flags. */
    fun setQueue(
        mirror: ListenQueueMirror,
        tracks: List<ListenQueueTrack>,
        startIndex: Int = 0,
        contextLabel: String? = null,
    ): ListenQueueMirror {
        val items = tracks.toList()
        val base = mirror.copy(contextLabel = contextLabel)
        if (items.isEmpty()) return base.copy(queue = emptyList(), currentIndex = -1)
        return base.copy(queue = items, currentIndex = startIndex.coerceIn(0, items.lastIndex))
    }

    /** Append one track; an empty queue selects the newly added track. */
    fun enqueue(mirror: ListenQueueMirror, track: ListenQueueTrack): ListenQueueMirror {
        val items = mirror.queue + track
        val index = if (mirror.currentIndex in mirror.queue.indices) mirror.currentIndex else 0
        return mirror.copy(queue = items, currentIndex = index)
    }

    /** Insert [track] immediately after the current item (or at 0 when nothing is selected). */
    fun playNext(mirror: ListenQueueMirror, track: ListenQueueTrack): ListenQueueMirror {
        val hasCurrent = mirror.currentIndex in mirror.queue.indices
        val insertAt = if (hasCurrent) mirror.currentIndex + 1 else 0
        val items = mirror.queue.toMutableList().apply { add(insertAt, track) }
        return mirror.copy(
            queue = items,
            currentIndex = if (hasCurrent) mirror.currentIndex else insertAt,
        )
    }

    /** Select [index] as the current item (used by `play_index`). */
    fun playIndex(mirror: ListenQueueMirror, index: Int): ListenQueueMirror {
        if (index !in mirror.queue.indices) return mirror
        return mirror.copy(currentIndex = index)
    }

    /**
     * Remove the item at [index], keeping the current item selected when
     * possible. When the current item is removed the selection moves to the
     * item now occupying the same slot (or the last item); the native snapshot
     * subsequently corrects the index to the shuffled successor.
     */
    fun removeAt(mirror: ListenQueueMirror, index: Int): ListenQueueMirror {
        if (index !in mirror.queue.indices) return mirror
        val items = mirror.queue.toMutableList().apply { removeAt(index) }
        if (items.isEmpty()) return mirror.copy(queue = emptyList(), currentIndex = -1)
        val current = mirror.currentIndex
        val nextIndex = when {
            current < 0 -> -1
            index < current -> current - 1
            index > current -> current
            else -> index.coerceAtMost(items.lastIndex)
        }
        return mirror.copy(queue = items, currentIndex = nextIndex)
    }

    /** Move the item at [from] to [to], remapping the selected index. */
    fun move(mirror: ListenQueueMirror, from: Int, to: Int): ListenQueueMirror {
        if (from !in mirror.queue.indices || to !in mirror.queue.indices || from == to) return mirror
        val items = mirror.queue.toMutableList()
        val moved = items.removeAt(from)
        items.add(to, moved)
        val current = mirror.currentIndex
        val nextIndex = if (current in mirror.queue.indices) remapIndex(current, from, to) else -1
        return mirror.copy(queue = items, currentIndex = nextIndex)
    }

    /** Clear the queue; shuffle/repeat preferences are retained, the label is dropped. */
    fun clear(mirror: ListenQueueMirror): ListenQueueMirror =
        mirror.copy(queue = emptyList(), currentIndex = -1, contextLabel = null)

    fun setShuffle(mirror: ListenQueueMirror, enabled: Boolean): ListenQueueMirror =
        mirror.copy(shuffle = enabled)

    fun cycleRepeat(mirror: ListenQueueMirror): ListenQueueMirror =
        mirror.copy(repeat = ListenRepeat.cycle(mirror.repeat))

    /**
     * Local fallback for `next()` when the native engine is unavailable:
     * manual next advances, wrapping for repeat-all/one and reporting `-1`
     * (ended) at the end with repeat off. Shuffle order is engine-owned and is
     * not simulated here.
     */
    fun nextIndex(mirror: ListenQueueMirror): Int {
        val index = mirror.currentIndex
        if (index !in mirror.queue.indices) return -1
        if (index < mirror.queue.lastIndex) return index + 1
        return if (mirror.repeat == ListenRepeat.ALL || mirror.repeat == ListenRepeat.ONE) 0 else -1
    }

    /**
     * Local fallback for `previous()` when the native engine is unavailable:
     * past [LISTEN_RESTART_THRESHOLD_MS] restart the current item, otherwise
     * step back (wrapping only with repeat-all).
     */
    fun previousIndex(
        mirror: ListenQueueMirror,
        positionMs: Long,
        restartThresholdMs: Long = LISTEN_RESTART_THRESHOLD_MS,
    ): Int {
        val index = mirror.currentIndex
        if (index !in mirror.queue.indices) return -1
        if (positionMs > restartThresholdMs) return index
        if (index > 0) return index - 1
        return if (mirror.repeat == ListenRepeat.ALL) mirror.queue.lastIndex else index
    }

    /** Map an old index through `move(from, to)` (mirrors web `movedIndex`). */
    internal fun remapIndex(value: Int, from: Int, to: Int): Int = when {
        value == from -> to
        from < to && value > from && value <= to -> value - 1
        to < from && value >= to && value < from -> value + 1
        else -> value
    }
}
