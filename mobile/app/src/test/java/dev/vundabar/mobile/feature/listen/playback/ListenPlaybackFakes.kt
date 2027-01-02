package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.core.rust.RustQueueCommand
import dev.vundabar.mobile.core.rust.RustQueueItem

/**
 * In-memory native-engine double for controller tests. It mimics the Rust
 * queue contract closely enough to assert command sequencing, queue mirrors,
 * snapshot-driven state and error paths without any JNI/Android dependency.
 */
internal class FakeListenEngine(override var isAvailable: Boolean = true) : ListenPlaybackEngine {
    var nextCreateHandle: Long = 5L
    var rejectCreate: Boolean = false
    var rejectCommands: Boolean = false
    /** When >= 0, commands are rejected once this many commands have already been accepted. */
    var acceptOnlyCommands: Int = -1
    var acceptedCommands: Int = 0
        private set
    var createCount: Int = 0
        private set
    var destroyCount: Int = 0
        private set
    var playCalls: Int = 0
        private set
    var pauseCalls: Int = 0
        private set
    val commands: MutableList<RustQueueCommand> = mutableListOf()
    val items: MutableList<RustQueueItem> = mutableListOf()
    val seekCalls: MutableList<Long> = mutableListOf()
    val volumeCalls: MutableList<Float> = mutableListOf()
    var snap: RustPlayerSnapshot = RustPlayerSnapshot()

    override fun create(): Long {
        createCount += 1
        return if (rejectCreate) 0L else nextCreateHandle
    }

    override fun destroy(handle: Long) {
        destroyCount += 1
        items.clear()
        snap = RustPlayerSnapshot()
    }

    override fun queueCommand(handle: Long, command: RustQueueCommand): Boolean {
        if (handle <= 0L) return false
        commands += command
        if (rejectCommands) return false
        if (acceptOnlyCommands >= 0 && acceptedCommands >= acceptOnlyCommands) return false
        acceptedCommands += 1
        applyCommand(command)
        return true
    }

    override fun play(handle: Long): Boolean {
        if (handle <= 0L) return false
        playCalls += 1
        if (items.isNotEmpty() && snap.state != "ended") {
            snap = snap.copy(state = "playing", error = null)
        }
        return true
    }

    override fun pause(handle: Long): Boolean {
        if (handle <= 0L) return false
        pauseCalls += 1
        snap = snap.copy(state = "paused")
        return true
    }

    override fun seekTo(handle: Long, positionMs: Long): Boolean {
        if (handle <= 0L) return false
        seekCalls += positionMs
        snap = snap.copy(positionMs = positionMs)
        return true
    }

    override fun setVolume(handle: Long, volume: Float): Boolean {
        if (handle <= 0L) return false
        volumeCalls += volume
        return true
    }

    override fun snapshot(handle: Long): RustPlayerSnapshot? = if (handle > 0L) snap else null

    private fun applyCommand(command: RustQueueCommand) {
        when (command.action) {
            RustQueueCommand.ACTION_SET_QUEUE -> {
                items.clear()
                items.addAll(command.items.orEmpty())
                if (items.isEmpty()) {
                    snap = RustPlayerSnapshot()
                    return
                }
                val autoplay = command.autoplay ?: true
                val index = (command.startIndex ?: 0).coerceIn(0, items.lastIndex)
                val item = items[index]
                snap = snap.copy(
                    state = if (autoplay) "playing" else "paused",
                    positionMs = item.startPositionMs,
                    durationMs = item.durationMs,
                    queueIndex = index,
                    queueLen = items.size,
                    shuffle = command.shuffle ?: false,
                    repeat = command.repeat ?: ListenRepeat.OFF,
                    currentTitle = item.title,
                    currentArtist = item.artist,
                    currentAlbum = item.album,
                    currentCoverUrl = item.coverUrl,
                    isAudioOnly = true,
                    error = null,
                    bufferedAheadMs = 1_000L,
                )
            }
            RustQueueCommand.ACTION_ENQUEUE -> {
                command.item?.let { items += it }
                snap = snap.copy(queueLen = items.size)
            }
            RustQueueCommand.ACTION_PLAY_NEXT -> {
                val item = command.item ?: return
                val hasCurrent = snap.queueIndex in items.indices
                val insertAt = if (hasCurrent) snap.queueIndex + 1 else 0
                items.add(insertAt, item)
                if (hasCurrent) {
                    snap = snap.copy(queueLen = items.size)
                } else {
                    syncCurrent(insertAt, snap.state.ifBlank { "paused" })
                }
            }
            RustQueueCommand.ACTION_PLAY_INDEX -> {
                val index = command.index ?: return
                if (index !in items.indices) return
                syncCurrent(index, "playing")
            }
            RustQueueCommand.ACTION_NEXT -> {
                val index = snap.queueIndex
                if (index !in items.indices) return
                when {
                    index < items.lastIndex -> syncCurrent(index + 1, "playing")
                    snap.repeat == ListenRepeat.ALL || snap.repeat == ListenRepeat.ONE -> syncCurrent(0, "playing")
                    else -> snap = snap.copy(state = "ended", positionMs = snap.durationMs)
                }
            }
            RustQueueCommand.ACTION_PREVIOUS -> {
                val index = snap.queueIndex
                if (index !in items.indices) return
                when {
                    snap.positionMs > LISTEN_RESTART_THRESHOLD_MS -> snap = snap.copy(positionMs = 0L, state = "playing")
                    index > 0 -> syncCurrent(index - 1, "playing")
                    snap.repeat == ListenRepeat.ALL -> syncCurrent(items.lastIndex, "playing")
                    else -> snap = snap.copy(positionMs = 0L, state = "playing")
                }
            }
            RustQueueCommand.ACTION_REMOVE_AT -> {
                val index = command.index ?: return
                if (index !in items.indices) return
                items.removeAt(index)
                if (items.isEmpty()) {
                    snap = RustPlayerSnapshot()
                    return
                }
                val current = snap.queueIndex
                val nextIndex = when {
                    current < 0 -> 0
                    index < current -> current - 1
                    index > current -> current
                    else -> index.coerceAtMost(items.lastIndex)
                }
                syncCurrent(nextIndex, snap.state.ifBlank { "paused" }, resetPosition = index == current)
            }
            RustQueueCommand.ACTION_MOVE -> {
                val from = command.from ?: return
                val to = command.to ?: return
                if (from !in items.indices || to !in items.indices || from == to) return
                val moved = items.removeAt(from)
                items.add(to, moved)
                val current = snap.queueIndex
                val remapped = if (current in items.indices) ListenQueueMath.remapIndex(current, from, to) else current
                snap = snap.copy(queueLen = items.size, queueIndex = remapped)
            }
            RustQueueCommand.ACTION_SET_SHUFFLE -> snap = snap.copy(shuffle = command.enabled ?: snap.shuffle)
            RustQueueCommand.ACTION_CYCLE_REPEAT -> snap = snap.copy(repeat = ListenRepeat.cycle(snap.repeat))
            RustQueueCommand.ACTION_CLEAR -> {
                items.clear()
                snap = RustPlayerSnapshot()
            }
            else -> Unit
        }
    }

    private fun syncCurrent(index: Int, state: String, resetPosition: Boolean = true) {
        val item = items.getOrNull(index) ?: return
        snap = snap.copy(
            state = state,
            queueIndex = index,
            queueLen = items.size,
            currentTitle = item.title,
            currentArtist = item.artist,
            currentAlbum = item.album,
            currentCoverUrl = item.coverUrl,
            durationMs = item.durationMs,
            positionMs = if (resetPosition) 0L else snap.positionMs,
            error = null,
            isAudioOnly = true,
        )
    }
}

internal class FakeCredentialsSource(var credentials: ServerCredentials? = null) : ListenCredentialsSource {
    override fun current(): ServerCredentials? = credentials
}

internal class FakeServiceLauncher(var acceptStart: Boolean = true) : ListenPlaybackServiceLauncher {
    var starts: Int = 0
        private set
    var stops: Int = 0
        private set

    override fun start(): Boolean {
        starts += 1
        return acceptStart
    }

    override fun stop() {
        stops += 1
    }
}

/**
 * In-memory [ListenMedia3Target] for the Media3 adapter tests: records every
 * call as a readable string and applies queue edits with the same
 * [ListenQueueMath] transforms the real controller uses, so multi-step command
 * translations (enqueue + move, removeAt loops, ...) can be asserted both by
 * call sequence and by the resulting queue order / current track.
 */
internal class FakeListenMedia3Target(
    initial: ListenPlaybackState = ListenPlaybackState(isNative = true),
) : ListenMedia3Target {
    var state: ListenPlaybackState = initial
        private set
    val calls: MutableList<String> = mutableListOf()
    val replaceCalls: MutableList<ReplaceCall> = mutableListOf()

    data class ReplaceCall(
        val tracks: List<ListenQueueTrack>,
        val startIndex: Int,
        val contextLabel: String?,
        val autoplay: Boolean,
        val startPositionMs: Long,
    )

    override fun currentState(): ListenPlaybackState = state

    override fun play() {
        calls += "play"
        state = state.copy(isPlaying = true, isBuffering = false, isEnded = false)
    }

    override fun pause() {
        calls += "pause"
        state = state.copy(isPlaying = false, isBuffering = false)
    }

    override fun seekTo(ms: Long) {
        calls += "seekTo($ms)"
        state = state.copy(positionMs = ms)
    }

    override fun next() {
        calls += "next"
    }

    override fun previous() {
        calls += "previous"
    }

    override fun playIndex(index: Int) {
        calls += "playIndex($index)"
        state = applyMirror(ListenQueueMath.playIndex(mirror(), index), resetPlayback = true)
            .copy(isPlaying = true, isBuffering = false, isEnded = false)
    }

    override fun replaceQueue(
        tracks: List<ListenQueueTrack>,
        startIndex: Int,
        contextLabel: String?,
        autoplay: Boolean,
        startPositionMs: Long,
    ) {
        calls += "replaceQueue(${tracks.map { it.id }}, start=$startIndex, label=$contextLabel, " +
            "autoplay=$autoplay, pos=$startPositionMs)"
        replaceCalls += ReplaceCall(tracks, startIndex, contextLabel, autoplay, startPositionMs)
        val next = ListenQueueMath.setQueue(mirror(), tracks, startIndex, contextLabel)
        state = applyMirror(next, resetPlayback = true).copy(
            isPlaying = autoplay,
            isBuffering = false,
            isEnded = false,
            positionMs = startPositionMs,
        )
    }

    override fun enqueue(track: ListenQueueTrack) {
        calls += "enqueue(${track.id})"
        state = applyMirror(ListenQueueMath.enqueue(mirror(), track))
    }

    override fun removeAt(index: Int) {
        calls += "removeAt($index)"
        val next = ListenQueueMath.removeAt(mirror(), index)
        state = applyMirror(next, resetPlayback = next.queue.isEmpty())
    }

    override fun move(from: Int, to: Int) {
        calls += "move($from,$to)"
        state = applyMirror(ListenQueueMath.move(mirror(), from, to))
    }

    override fun setRepeat(mode: String) {
        calls += "repeat($mode)"
        state = state.copy(repeat = ListenRepeat.normalize(mode))
    }

    override fun setShuffle(enabled: Boolean) {
        calls += "shuffle($enabled)"
        state = state.copy(shuffle = enabled)
    }

    override fun clear() {
        calls += "clear"
        state = applyMirror(ListenQueueMath.clear(mirror()), resetPlayback = true)
            .copy(isNative = state.isNative, error = null)
    }

    private fun mirror(): ListenQueueMirror = ListenQueueMirror(
        queue = state.queue,
        currentIndex = state.currentIndex,
        shuffle = state.shuffle,
        repeat = state.repeat,
        contextLabel = state.contextLabel,
    )

    private fun applyMirror(
        mirror: ListenQueueMirror,
        resetPlayback: Boolean = false,
    ): ListenPlaybackState = ListenPlaybackStateMapper.applyQueue(state, mirror, resetPlayback = resetPlayback)
}

internal fun testTrack(
    id: Long,
    title: String = "Track $id",
    artist: String = "Artist $id",
    album: String = "Album $id",
    coverUrl: String? = null,
    durationMs: Long = 180_000L,
    url: String = "/api/v1/listen/stream/direct/$id",
    isLocalFile: Boolean = false,
    isHls: Boolean = false,
): ListenQueueTrack = ListenQueueTrack(
    id = id,
    title = title,
    artist = artist,
    album = album,
    coverUrl = coverUrl,
    durationMs = durationMs,
    url = url,
    isLocalFile = isLocalFile,
    isHls = isHls,
)
